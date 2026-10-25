//! Explicit one-shot diagnostic. Credentials arrive through an environment
//! variable, never arguments/config files/output. Not part of client runtime.
use linewise_core::{
    course_batches::{MeasuredStageProgress, StageProgressSink},
    text_stream::TextStreamUpdate,
};
use linewise_providers::{
    config::{MemorySecrets, ProviderConfig},
    http::HttpRegistry,
    transport::{ProviderExecutionContext, RawProvider},
};
use serde_json::json;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc, Mutex},
};
struct Sink {
    dir: PathBuf,
    last: Mutex<(String, u64)>,
}
impl StageProgressSink for Sink {
    fn report(&self, _: MeasuredStageProgress) {}
    fn report_text_stream(&self, u: TextStreamUpdate) {
        let append = |name: &str, bytes: &[u8]| {
            let mut f = OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.dir.join(name))
                .unwrap();
            f.write_all(bytes).unwrap();
        };
        append(
            "progress.jsonl",
            format!("{}\n", serde_json::to_string(&u.snapshot).unwrap()).as_bytes(),
        );
        append("partial-wire.sse", &u.raw);
        for sentence in &u.sentences {
            append(
                "candidate-sentences.jsonl",
                format!("{sentence}\n").as_bytes(),
            );
        }
        let phase = format!("{:?}", u.snapshot.phase);
        let mut last = self.last.lock().unwrap();
        if *last != (phase.clone(), u.snapshot.received_sentences) {
            eprintln!(
                "phase={} elapsed_ms={} received_sentences={} received_bytes={}",
                phase,
                u.snapshot.elapsed_ms,
                u.snapshot.received_sentences,
                u.snapshot.received_bytes
            );
            *last = (phase, u.snapshot.received_sentences);
        }
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() != 4 {
        return Err("usage: text_stream_probe CONFIG INPUT OUTPUT_DIRECTORY".into());
    }
    let config: ProviderConfig = serde_json::from_slice(&fs::read(&args[1])?)?;
    let input = fs::read(&args[2])?;
    let dir = PathBuf::from(&args[3]);
    fs::create_dir_all(&dir)?;
    let key = std::env::var("LINEWISE_PROBE_KEY")
        .map_err(|_| "missing diagnostic credential environment")?;
    let secrets = Arc::new(MemorySecrets::default());
    secrets.insert("probe-key".into(), key)?;
    let provider = HttpRegistry::new(config, secrets)?;
    let task = linewise_core::cachekey::content_hash(&input);
    let mut guard = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("request-started.json"))?;
    guard.write_all(json!({"task":task,"request_count":1,"automatic_retry":false,"input_hash":linewise_core::cachekey::content_hash(&input)}).to_string().as_bytes())?;
    guard.sync_all()?;
    let sink = Arc::new(Sink {
        dir: dir.clone(),
        last: Mutex::new((String::new(), 0)),
    });
    let result = futures::executor::block_on(provider.send_detailed_with_context(
        &task,
        &input,
        ProviderExecutionContext {
            cancelled: Arc::new(AtomicBool::new(false)),
            progress: Some(sink),
        },
    ));
    let summary = match result {
        Ok(raw) => {
            fs::write(dir.join("response-original.sse"), &raw)?;
            match provider.decode_response_for(&input, &raw) {
                Ok(content) => {
                    fs::write(dir.join("response-content.json"), &content)?;
                    let request: linewise_core::source_text_batch::SourceTextBatchRequest =
                        serde_json::from_slice(&input)?;
                    let parsed = serde_json::from_slice::<
                        linewise_core::source_text_batch::SourceTextBatchResponse,
                    >(&content);
                    let (valid, count, error) = match parsed {
                        Ok(response) => {
                            match linewise_core::source_text_batch::validate_source_text_response(
                                &linewise_core::source_text_batch::SourceTextPlan::from_text(
                                    &request.source_text,
                                ),
                                &response,
                            ) {
                                Ok(_) => (true, response.sentences.len(), None),
                                Err(e) => (false, response.sentences.len(), Some(e)),
                            }
                        }
                        Err(e) => (false, 0, Some(e.to_string())),
                    };
                    json!({"request_count":1,"wire_bytes":raw.len(),"wire_hash":linewise_core::cachekey::content_hash(&raw),"decoded":true,"source_coverage_valid":valid,"sentences":count,"validation_error":error})
                }
                Err(error) => json!({"request_count":1,"decoded":false,"error":error}),
            }
        }
        Err(error) => {
            json!({"request_count":1,"transport_failed":true,"error":format!("{:?}",error.error),"details":error.details})
        }
    };
    fs::write(
        dir.join("result.json"),
        serde_json::to_vec_pretty(&summary)?,
    )?;
    println!("{summary}");
    Ok(())
}
