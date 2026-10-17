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
    TaskStageChanged { stage: Stage, percent: u8 },
    MaterialReady { material_id: String },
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppEvent {
    pub seq: u64,
    pub event: Event,
}
/// 会话查询可克隆读取端，不必等待长处理命令释放 app 会话锁。
#[derive(Default)]
pub struct EventLog(std::sync::Mutex<Vec<AppEvent>>);
impl EventLog {
    pub fn emit(&self, event: Event) {
        let mut events = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let seq = events.len() as u64 + 1;
        events.push(AppEvent { seq, event });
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
}

/// LLM 仅能提供碎片索引，不携带替代文本或自造时间。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceGrouping {
    pub groups: Vec<Vec<usize>>,
}
