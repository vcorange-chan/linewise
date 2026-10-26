//! One owned sequential producer; bounded slots contain identities, never subtitles.
//! The journal is the only handoff of transcript bytes. This is not another queue.
use super::*;
use futures::StreamExt;
use futures_channel::{mpsc, oneshot};
use std::future::Future;

pub(super) struct SavedDelivery {
    index: u64,
    start_ms: u64,
    end_ms: u64,
    logical: LocalAsrRequest,
    evidence: linewise_core::course_batch_publication::CourseBatchRawEvidence,
    next_start_ms: u64,
    coarse_tail: bool,
}
type Receipts = Arc<futures::lock::Mutex<mpsc::UnboundedReceiver<Result<SavedDelivery, AppError>>>>;
pub(super) enum InputPrefetch {
    Legacy(Prefetch),
    Saved {
        receiver: Receipts,
        spec: Box<InputSpec>,
    },
}
impl InputPrefetch {
    pub(super) async fn receive(self) -> Result<BatchInput, AppError> {
        match self {
            Self::Legacy(prefetch) => prefetch.receive().await,
            Self::Saved { receiver, mut spec } => {
                let saved = receiver.lock().await.next().await.ok_or_else(|| {
                    AppError::Invalid("sealed ASR producer exited before delivery".into())
                })??;
                if (saved.index, saved.start_ms, saved.end_ms)
                    != (spec.index, spec.start_ms, spec.end_ms)
                    || saved.logical.language != spec.language
                {
                    return Err(AppError::Invalid("sealed ASR receipt scope changed".into()));
                }
                spec.replay_only = true;
                spec.progress = None;
                spec.transcriber = spec.transcriber.with_progress(None);
                let input = recognize_input(&spec, saved.logical, false).await?;
                if input.recorded.evidence != saved.evidence
                    || input.next_start_ms != saved.next_start_ms
                    || input.coarse_tail != saved.coarse_tail
                {
                    return Err(AppError::Invalid(
                        "saved ASR receipt changed on replay".into(),
                    ));
                }
                Ok(input)
            }
        }
    }
}
fn report_delivery_failure(spec: &InputSpec, error: &AppError) {
    let cancelled = matches!(
        error,
        AppError::Cancelled | AppError::Provider(linewise_providers::ProviderError::Cancelled)
    ) || matches!(error, AppError::ProviderDetailed(failure)
        if matches!(failure.error, linewise_providers::ProviderError::Cancelled));
    report_committed(
        &spec.progress,
        CourseBatchStage::Asr,
        if cancelled || spec.cancel.is_cancelled() {
            StageActivity::Stopped
        } else {
            StageActivity::Failed
        },
        spec.counters.recognized.load(Ordering::Acquire),
        spec.source_ms,
        ProgressBasis::WholeSource,
        ProgressUnit::AudioMs,
        spec.index,
        spec.count,
    );
}

struct ExitSignal(Option<oneshot::Sender<()>>);
impl Drop for ExitSignal {
    fn drop(&mut self) {
        if let Some(send) = self.0.take() {
            let _ = send.send(());
        }
    }
}
pub(super) struct SealedInputProducer {
    receipts: Receipts,
    exit: Option<oneshot::Receiver<()>>,
    thread: Option<JoinHandle<()>>,
    cancel: CancellationToken,
}
impl SealedInputProducer {
    pub(super) fn start(
        template: InputSpec,
        schedule: CloudDeliverySchedule,
        replay_until_ms: u64,
    ) -> Result<Self, AppError> {
        let count = schedule.count();
        // No allocation by a count read from an envelope: metadata grows only as
        // the validated source produces receipts, bounded by its frozen schedule.
        usize::try_from(count).map_err(|_| {
            AppError::Invalid("ASR schedule count exceeds platform capacity".into())
        })?;
        if !template.complete_delivery || count == 0 || template.count != count {
            return Err(AppError::Invalid(
                "independent ASR delivery schedule invalid".into(),
            ));
        }
        let cancel = template.cancel.clone();
        let (send, receipts) = mpsc::unbounded();
        let (exit_send, exit) = oneshot::channel();
        let thread = std::thread::Builder::new()
            .name("linewise-sealed-asr-producer".into())
            .spawn(move || {
                let _exited = ExitSignal(Some(exit_send));
                futures::executor::block_on(async move {
                    let mut start_ms = 0;
                    for index in 0..count {
                        let mut spec = template.clone();
                        spec.index = index;
                        spec.start_ms = start_ms;
                        let end_ms = match schedule.end_ms(index) {
                            Ok(end) => end,
                            Err(error) => {
                                let _ = send.unbounded_send(Err(error));
                                return;
                            }
                        };
                        spec.end_ms = end_ms;
                        spec.replay_only = end_ms <= replay_until_ms;
                        spec.transcriber =
                            template
                                .transcriber
                                .with_progress(spec.progress.as_ref().map(|target| {
                                    Arc::new(BatchSink {
                                        target: target.clone(),
                                        counters: spec.counters.clone(),
                                        start_ms,
                                        end_ms,
                                        source_ms: spec.source_ms,
                                        batch: BatchPosition {
                                            index,
                                            total: count,
                                        },
                                    })
                                        as Arc<dyn StageProgressSink>
                                }));
                        if spec.cancel.is_cancelled() {
                            report_delivery_failure(&spec, &AppError::Cancelled);
                            let _ = send.unbounded_send(Err(AppError::Cancelled));
                            return;
                        }
                        let result = async {
                            let logical = sealed_request(&spec)?;
                            let input = recognize_input(&spec, logical.clone(), true).await?;
                            Ok(SavedDelivery {
                                index: spec.index,
                                start_ms: spec.start_ms,
                                end_ms: spec.end_ms,
                                logical,
                                evidence: input.recorded.evidence,
                                next_start_ms: input.next_start_ms,
                                coarse_tail: input.coarse_tail,
                            })
                            // `input` (including Subtitle) dies here; only metadata is queued.
                        }
                        .await;
                        let failed = result.is_err();
                        if let Err(error) = &result {
                            // The text consumer may still be waiting on usable
                            // earlier input. Publish this observation now; keep
                            // ownership, cancellation and receipt handling intact.
                            report_delivery_failure(&spec, error);
                        }
                        if send.unbounded_send(result).is_err() || failed {
                            return;
                        }
                        start_ms = end_ms;
                    }
                });
            })
            .map_err(|_| AppError::Invalid("cannot start sealed ASR producer".into()))?;
        Ok(Self {
            receipts: Arc::new(futures::lock::Mutex::new(receipts)),
            exit: Some(exit),
            thread: Some(thread),
            cancel,
        })
    }
    pub(super) fn prefetch(&self, spec: InputSpec) -> InputPrefetch {
        InputPrefetch::Saved {
            receiver: self.receipts.clone(),
            spec: Box::new(spec),
        }
    }
    /// Never block the async executor on an in-flight producer's thread join.
    /// All success/error/cancel and caught consumer panic paths come through here.
    pub(super) async fn finish(mut self, cancel: bool) -> Result<(), AppError> {
        if cancel {
            self.cancel.cancel();
        }
        let exited = self.exit.take().expect("owned producer exit").await;
        let joined = self.thread.take().expect("owned producer thread").join();
        if exited.is_err() || joined.is_err() {
            return Err(AppError::Invalid(
                "sealed ASR producer exited unexpectedly".into(),
            ));
        }
        Ok(())
    }
}
impl Drop for SealedInputProducer {
    fn drop(&mut self) {
        // Emergency only if the whole owning future itself is dropped. Ordinary
        // failures/panics are caught and asynchronously drained above. Never let
        // a dropped owner release its lease while an ASR sender is still alive.
        if let Some(thread) = self.thread.take() {
            self.cancel.cancel();
            let _ = thread.join();
        }
    }
}
pub(super) async fn cancel_on_error<T>(
    future: impl Future<Output = Result<T, AppError>>,
    cancel: Option<&CancellationToken>,
) -> Result<T, AppError> {
    let result = future.await;
    if result.is_err() {
        if let Some(cancel) = cancel {
            cancel.cancel();
        }
    }
    result
}
