//! 会话 DTO 单源：headless JSON-RPC 与 FFI 均引用本模块。
use linewise_core::{Stage, SubtitleFormat};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessSubtitleRequest {
    pub idempotency_key: String,
    pub source: Vec<u8>,
    pub format: SubtitleFormat,
    pub language: String,
    pub media_duration_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandResult {
    pub material_id: String,
    pub sentence_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    ImportStarted,
    TaskStageChanged {
        stage: Stage,
        percent: u8,
    },
    MaterialReady {
        material_id: String,
    },
    TextTailDeferred {
        request_fingerprint: String,
        coverage: linewise_core::processed_text_batch::TailCoverageRecovery,
    },
}

impl<'de> Deserialize<'de> for Event {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let mut fields = serde_json::Value::deserialize(deserializer)?;
        let object = fields
            .as_object_mut()
            .ok_or_else(|| D::Error::custom("event object required"))?;
        let kind = object
            .remove("kind")
            .and_then(|v| v.as_str().map(str::to_owned))
            .ok_or_else(|| D::Error::custom("event kind required"))?;
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Progress {
            stage: Stage,
            percent: u8,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Ready {
            material_id: String,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct TailDeferred {
            request_fingerprint: String,
            coverage: linewise_core::processed_text_batch::TailCoverageRecovery,
        }
        match kind.as_str() {
            "import_started" if object.is_empty() => Ok(Self::ImportStarted),
            "task_stage_changed" => {
                let f: Progress = serde_json::from_value(fields).map_err(D::Error::custom)?;
                if f.percent > 100 {
                    return Err(D::Error::custom("percent out of range"));
                }
                Ok(Self::TaskStageChanged {
                    stage: f.stage,
                    percent: f.percent,
                })
            }
            "material_ready" => {
                let f: Ready = serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::MaterialReady {
                    material_id: f.material_id,
                })
            }
            "text_tail_deferred" => {
                let f: TailDeferred = serde_json::from_value(fields).map_err(D::Error::custom)?;
                if f.request_fingerprint.len() != 64
                    || !f.request_fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
                    || !f.coverage.valid()
                {
                    return Err(D::Error::custom("invalid deferred source coverage"));
                }
                Ok(Self::TextTailDeferred {
                    request_fingerprint: f.request_fingerprint,
                    coverage: f.coverage,
                })
            }
            _ => Err(D::Error::custom("unknown event or extra fields")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn event_contract_rejects_unknown_fields_including_unit_variants() {
        for event in [
            Event::ImportStarted,
            Event::TaskStageChanged {
                stage: Stage::Segment,
                percent: 0,
            },
            Event::MaterialReady {
                material_id: "m".into(),
            },
        ] {
            let value = serde_json::to_value(&event).unwrap();
            assert_eq!(
                serde_json::from_value::<Event>(value.clone()).unwrap(),
                event
            );
            let mut mutant = value;
            mutant["extra"] = serde_json::json!(true);
            assert!(serde_json::from_value::<Event>(mutant).is_err());
        }
    }

    #[test]
    fn tail_deferred_event_is_small_typed_and_rejects_unknown_or_invalid_coverage() {
        use linewise_core::processed_text_batch::{TailCoverageRecovery, TailRecoveryReason};
        let event = Event::TextTailDeferred {
            request_fingerprint: "a".repeat(64),
            coverage: TailCoverageRecovery {
                source_binding: "b".repeat(64),
                verified_units: 10,
                total_units: 12,
                model_pending_tail: None,
                source_complete: false,
                reason: TailRecoveryReason::MissingTail,
            },
        };
        let value = serde_json::to_value(&event).unwrap();
        assert_eq!(
            serde_json::from_value::<Event>(value.clone()).unwrap(),
            event
        );
        let mut bad = value.clone();
        bad["extra"] = serde_json::json!(true);
        assert!(serde_json::from_value::<Event>(bad).is_err());
        let mut bad = value.clone();
        bad["coverage"]["extra"] = serde_json::json!(true);
        assert!(serde_json::from_value::<Event>(bad).is_err());
        let mut bad = value.clone();
        bad["coverage"]["verified_units"] = serde_json::json!(13);
        assert!(serde_json::from_value::<Event>(bad).is_err());
        let mut bad = value;
        bad["request_fingerprint"] = serde_json::json!("not-a-fingerprint");
        assert!(serde_json::from_value::<Event>(bad).is_err());
    }
    #[test]
    fn event_wait_subscription_emit_race_never_loses_the_event() {
        use std::sync::{mpsc, Arc};
        use std::time::Duration;
        // Exercise both sides of the check/sleep boundary without inserting a
        // sleep that would hide an emit between an unlocked check and wait.
        for n in 0..32 {
            let log = Arc::new(EventLog::default());
            let reader = log.clone();
            let (ready_tx, ready_rx) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                ready_tx.send(()).unwrap();
                reader.wait_since(0, Duration::from_secs(5))
            });
            ready_rx.recv().unwrap();
            let event = Event::MaterialReady {
                material_id: format!("material-{n}"),
            };
            log.emit(event.clone());
            assert_eq!(worker.join().unwrap(), vec![AppEvent { seq: 1, event }]);
        }
    }

    #[test]
    fn event_wait_returns_existing_backlog_without_waiting_for_another_emit() {
        use std::sync::{mpsc, Arc};
        use std::time::Duration;
        let log = Arc::new(EventLog::default());
        log.emit(Event::ImportStarted);
        log.emit(Event::MaterialReady {
            material_id: "m".into(),
        });
        let (tx, rx) = mpsc::channel();
        let reader = log.clone();
        let worker = std::thread::spawn(move || {
            tx.send(reader.wait_since(1, Duration::from_secs(30)))
                .unwrap();
        });
        let batch = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(batch, log.since(1));
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].seq, 2);
        worker.join().unwrap();
    }

    #[test]
    fn event_wait_timeout_and_spurious_notify_do_not_create_events_or_sequences() {
        use std::sync::Arc;
        use std::time::Duration;
        let log = Arc::new(EventLog::default());
        let reader = log.clone();
        let worker = std::thread::spawn(move || reader.wait_since(0, Duration::from_millis(30)));
        log.1.notify_all(); // A notification by itself is not an event.
        assert!(worker.join().unwrap().is_empty());
        assert!(log.since(0).is_empty());
        log.emit(Event::ImportStarted);
        assert_eq!(
            log.wait_since(0, Duration::ZERO),
            vec![AppEvent {
                seq: 1,
                event: Event::ImportStarted
            }]
        );
        assert!(log.wait_since(1, Duration::ZERO).is_empty());
    }

    #[test]
    fn event_wait_two_consumers_each_receive_the_same_sequence() {
        use std::sync::{mpsc, Arc, Barrier};
        use std::time::Duration;
        let log = Arc::new(EventLog::default());
        let start = Arc::new(Barrier::new(3));
        let (tx, rx) = mpsc::channel();
        let mut workers = Vec::new();
        for _ in 0..2 {
            let log = log.clone();
            let start = start.clone();
            let tx = tx.clone();
            workers.push(std::thread::spawn(move || {
                start.wait();
                tx.send(log.wait_since(0, Duration::from_secs(30))).unwrap();
            }));
        }
        start.wait();
        log.emit(Event::ImportStarted);
        let a = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let b = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(a, b);
        assert_eq!(a, log.since(0));
        for worker in workers {
            worker.join().unwrap();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppEvent {
    pub seq: u64,
    pub event: Event,
}
/// 会话查询可克隆读取端，不必等待长处理命令释放 app 会话锁。
#[derive(Default)]
pub struct EventLog(std::sync::Mutex<Vec<AppEvent>>, std::sync::Condvar);
impl EventLog {
    pub fn emit(&self, event: Event) {
        let mut events = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let seq = events.len() as u64 + 1;
        events.push(AppEvent { seq, event });
        drop(events);
        self.1.notify_all();
    }
    pub fn since(&self, seq: u64) -> Vec<AppEvent> {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|e| e.seq > seq)
            .cloned()
            .collect()
    }
    /// Blocking reader for a transport-owned thread. The backlog predicate and
    /// Condvar wait use the emit mutex, so an event cannot fall between them.
    /// A wakeup only prompts another check; timeout never invents an event.
    pub fn wait_since(&self, seq: u64, timeout: std::time::Duration) -> Vec<AppEvent> {
        let events = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let (events, _) = self
            .1
            .wait_timeout_while(events, timeout, |events| {
                events.last().is_none_or(|event| event.seq <= seq)
            })
            .unwrap_or_else(|p| p.into_inner());
        events
            .iter()
            .filter(|event| event.seq > seq)
            .cloned()
            .collect()
    }
}

/// LLM 仅能提供碎片索引，不携带替代文本或自造时间。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceGrouping {
    pub groups: Vec<Vec<usize>>,
}
