//! Unpublished cloud text input reconstructed from existing ASR originals.
//! No dispatch/queue state: publication alone advances the consumer position.
use super::*;
use linewise_core::course_batch_publication::CourseBatchRawEvidence;

struct SourceBand {
    first: usize,
    end: usize,
    evidence: CourseBatchRawEvidence,
}
pub(super) struct SourceBuffer {
    pub raw: Subtitle,
    pub degraded_ranges: Vec<std::ops::Range<u64>>,
    bands: Vec<SourceBand>,
}
pub(super) fn same_cues(
    left: &[linewise_core::SubtitleCue],
    right: &[linewise_core::SubtitleCue],
) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(a, b)| {
            a.start_ms == b.start_ms
                && a.end_ms == b.end_ms
                && a.end_estimated == b.end_estimated
                && a.text == b.text
                && a.words == b.words
        })
}
impl SourceBuffer {
    pub fn new(language: String) -> Self {
        Self {
            raw: Subtitle {
                lang: language,
                cues: vec![],
            },
            degraded_ranges: vec![],
            bands: vec![],
        }
    }
    pub fn append(&mut self, next: RecordedAudioBatch) -> Result<(), AppError> {
        if self.raw.lang != next.subtitle.lang
            || self
                .raw
                .cues
                .last()
                .zip(next.subtitle.cues.first())
                .is_some_and(|(a, b)| a.end_ms > b.start_ms)
        {
            return Err(AppError::Invalid(
                "semantic source delivery timeline changed".into(),
            ));
        }
        let first = self.raw.cues.len();
        self.raw.cues.extend(next.subtitle.cues);
        let end = self.raw.cues.len();
        self.degraded_ranges.extend(next.degraded_ranges);
        if end > first {
            self.bands.push(SourceBand {
                first,
                end,
                evidence: next.evidence,
            });
        }
        Ok(())
    }
    /// Keep one bounded delivery available to the legacy empty-input path while
    /// accumulating its exact cues/provenance into a larger business window.
    pub fn append_borrowed(&mut self, next: &RecordedAudioBatch) -> Result<(), AppError> {
        self.append(RecordedAudioBatch {
            subtitle: next.subtitle.clone(),
            degraded_ranges: next.degraded_ranges.clone(),
            evidence: next.evidence.clone(),
        })
    }
    pub fn publication_evidence(
        &self,
        consumed: usize,
    ) -> Result<Vec<CourseBatchRawEvidence>, AppError> {
        if consumed > self.raw.cues.len() {
            return Err(AppError::Invalid(
                "semantic consumer exceeds received source".into(),
            ));
        }
        let mut output: Vec<CourseBatchRawEvidence> = vec![];
        for band in self.bands.iter().filter(|b| b.first < consumed) {
            if let Some(old) = output.iter().find(|e| e.task_id == band.evidence.task_id) {
                if old != &band.evidence {
                    return Err(AppError::Invalid(
                        "semantic source original reference changed".into(),
                    ));
                }
            } else {
                output.push(band.evidence.clone());
            }
        }
        Ok(output)
    }
    pub fn commit_consumed(
        &mut self,
        consumed: usize,
        retained: &Subtitle,
    ) -> Result<(), AppError> {
        if consumed > self.raw.cues.len()
            || retained.lang != self.raw.lang
            || !same_cues(&self.raw.cues[consumed..], &retained.cues)
        {
            return Err(AppError::Invalid(
                "semantic retained source differs from original".into(),
            ));
        }
        self.discard(consumed)
    }
    pub fn restore_published(
        &mut self,
        prefix: &[linewise_core::SubtitleCue],
    ) -> Result<(), AppError> {
        if prefix.len() > self.raw.cues.len() || !same_cues(prefix, &self.raw.cues[..prefix.len()])
        {
            return Err(AppError::Invalid(
                "semantic published prefix differs from original ASR".into(),
            ));
        }
        self.discard(prefix.len())
    }
    fn discard(&mut self, consumed: usize) -> Result<(), AppError> {
        if consumed > self.raw.cues.len() {
            return Err(AppError::Invalid(
                "semantic consumer exceeds received source".into(),
            ));
        }
        self.raw.cues.drain(..consumed);
        self.bands.retain_mut(|band| {
            if band.end <= consumed {
                return false;
            }
            band.first = band.first.saturating_sub(consumed);
            band.end -= consumed;
            true
        });
        self.degraded_ranges.retain(|range| {
            self.raw
                .cues
                .iter()
                .any(|c| c.start_ms < range.end && range.start < c.end_ms)
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cue(id: u64, text: &str) -> linewise_core::SubtitleCue {
        linewise_core::SubtitleCue {
            id,
            start_ms: id * 1000,
            end_ms: (id + 1) * 1000,
            end_estimated: false,
            text: text.into(),
            words: vec![],
        }
    }
    fn batch(task: &str, cues: Vec<linewise_core::SubtitleCue>) -> RecordedAudioBatch {
        RecordedAudioBatch {
            subtitle: Subtitle {
                lang: "en".into(),
                cues,
            },
            degraded_ranges: vec![],
            evidence: CourseBatchRawEvidence {
                task_id: task.into(),
                request_hash: "a".repeat(64),
                response_hash: "b".repeat(64),
            },
        }
    }
    #[test]
    fn carried_cloud_cues_keep_both_original_references_and_original_degradation() {
        let mut buffer = SourceBuffer::new("en".into());
        let mut first = batch("first", vec![cue(0, "Opening."), cue(1, "Pending.")]);
        first.degraded_ranges = std::iter::once(1500..1800).collect();
        buffer.append(first).unwrap();
        assert_eq!(
            buffer
                .publication_evidence(1)
                .unwrap()
                .iter()
                .map(|e| e.task_id.as_str())
                .collect::<Vec<_>>(),
            ["first"]
        );
        let retained = Subtitle {
            lang: "en".into(),
            cues: buffer.raw.cues[1..].to_vec(),
        };
        buffer.commit_consumed(1, &retained).unwrap();
        buffer
            .append(batch("second", vec![cue(2, "continued.")]))
            .unwrap();
        assert_eq!(buffer.degraded_ranges, vec![1500..1800]);
        assert_eq!(
            buffer
                .publication_evidence(2)
                .unwrap()
                .iter()
                .map(|e| e.task_id.as_str())
                .collect::<Vec<_>>(),
            ["first", "second"]
        );
        buffer
            .commit_consumed(
                2,
                &Subtitle {
                    lang: "en".into(),
                    cues: vec![],
                },
            )
            .unwrap();
        assert!(buffer.raw.cues.is_empty());
        assert!(buffer.bands.is_empty());
        assert!(buffer.degraded_ranges.is_empty());
    }
    #[test]
    fn resume_reconstructs_tail_from_saved_delivery_and_actual_published_source_prefix() {
        let opening = cue(0, "Opening.");
        let pending = cue(1, "Pending.");
        let mut buffer = SourceBuffer::new("en".into());
        buffer
            .append(batch("saved-first", vec![opening.clone(), pending.clone()]))
            .unwrap();
        buffer.restore_published(&[opening]).unwrap();
        assert_eq!(buffer.raw.cues, vec![pending]);
        buffer
            .append(batch("next", vec![cue(2, "continued.")]))
            .unwrap();
        assert_eq!(buffer.publication_evidence(2).unwrap().len(), 2);
        let mut retained = buffer.raw.clone();
        retained.cues.remove(0);
        retained.cues[0].id = 0; // App reindexes local original cues; content is exact.
        buffer.commit_consumed(1, &retained).unwrap();
        assert_eq!(buffer.raw.cues[0].text, "continued.");
        assert_eq!(buffer.publication_evidence(1).unwrap()[0].task_id, "next");
    }
    #[test]
    fn changed_published_text_or_retained_source_is_rejected_without_advancing() {
        let mut buffer = SourceBuffer::new("en".into());
        buffer
            .append(batch("saved", vec![cue(0, "Original.")]))
            .unwrap();
        assert!(buffer.restore_published(&[cue(0, "Changed.")]).is_err());
        assert!(buffer
            .commit_consumed(
                0,
                &Subtitle {
                    lang: "en".into(),
                    cues: vec![cue(0, "Changed.")]
                }
            )
            .is_err());
        assert_eq!(buffer.raw.cues[0].text, "Original.");
        assert_eq!(buffer.publication_evidence(1).unwrap().len(), 1);
    }
}
