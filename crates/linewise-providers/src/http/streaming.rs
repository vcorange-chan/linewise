//! Shared OpenAI-compatible SSE transport. Raw bytes remain the saved evidence;
//! complete sentence objects are private candidates until normal batch review.
use super::*;
use futures_util::future::{select, Either};
use linewise_core::{
    course_batches::{CourseBatchStage, StageProgressSink},
    text_stream::{TextStreamPhase as Phase, TextStreamSnapshot, TextStreamUpdate},
};
// SSE repeats envelope metadata per event; its wire budget is separate from
// the unchanged decoded JSON budget enforced after original-response storage.
const MAX_STREAM_WIRE_BYTES: u64 = 64 * 1024 * 1024;
use std::{
    future::Future,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Default)]
struct SentenceObjects {
    /// Selected only by the frozen V8 request, never by response shape/model.
    allow_text_only: bool,
    bytes: Vec<u8>,
    cursor: usize,
    depth: usize,
    quoted: bool,
    escaped: bool,
    string_start: usize,
    key: String,
    array: bool,
    object_start: Option<usize>,
    complete: Vec<Value>,
}
impl SentenceObjects {
    fn push(&mut self, text: &str) -> Result<(), String> {
        self.bytes.extend_from_slice(text.as_bytes());
        if self.bytes.len() > 1024 * 1024 {
            return Err("stream text exceeds JSON budget".into());
        }
        while self.cursor < self.bytes.len() {
            let i = self.cursor;
            let b = self.bytes[i];
            self.cursor += 1;
            if self.quoted {
                if self.escaped {
                    self.escaped = false;
                } else if b == b'\\' {
                    self.escaped = true;
                } else if b == b'"' {
                    self.quoted = false;
                    if self.depth == 1 {
                        self.key =
                            serde_json::from_slice::<String>(&self.bytes[self.string_start..=i])
                                .unwrap_or_default();
                    }
                }
                continue;
            }
            match b {
                b'"' => {
                    self.quoted = true;
                    self.string_start = i;
                }
                b'{' => {
                    if self.array && self.depth == 2 {
                        self.object_start = Some(i);
                    }
                    self.depth += 1;
                }
                b'[' => {
                    if self.depth == 1 && self.key == "sentences" {
                        self.array = true;
                    }
                    self.depth += 1;
                }
                b'}' | b']' => {
                    if self.depth == 0 {
                        return Err("invalid JSON nesting in stream".into());
                    }
                    self.depth -= 1;
                    if self.array && self.depth == 2 && b == b'}' {
                        if let Some(start) = self.object_start.take() {
                            let object: Value = serde_json::from_slice(&self.bytes[start..=i])
                                .map_err(|_| "invalid complete sentence JSON")?;
                            let legacy = object
                                .get("source_text")
                                .and_then(Value::as_str)
                                .is_some_and(|s| !s.trim().is_empty());
                            let referenced = object
                                .get("processed_text")
                                .and_then(Value::as_str)
                                .is_some_and(|s| !s.trim().is_empty())
                                && (self.allow_text_only
                                    || object.get("source_range").is_some_and(Value::is_object)
                                    || object
                                        .get("source_end")
                                        .and_then(Value::as_u64)
                                        .is_some_and(|end| end > 0));
                            if legacy || referenced {
                                self.complete.push(object);
                            }
                        }
                    }
                    if self.array && self.depth == 1 && b == b']' {
                        self.array = false;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Sse {
    pending: Vec<u8>,
    lines_seen: u64,
    data: Vec<Vec<u8>>,
    content: String,
    objects: SentenceObjects,
    phase: Option<Phase>,
    finish: Option<String>,
    done: bool,
    error: Option<Value>,
    model: Option<String>,
    usage: Option<Value>,
}
impl Sse {
    fn feed(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.pending.extend_from_slice(bytes);
        let mut consumed = 0;
        while let Some(end) = self.pending[consumed..].iter().position(|b| *b == b'\n') {
            let end = consumed + end;
            let mut line = self.pending[consumed..end].to_vec();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            consumed = end + 1;
            if self.lines_seen == 0 && line.starts_with(&[0xef, 0xbb, 0xbf]) {
                line.drain(..3);
            }
            self.lines_seen += 1;
            if line.is_empty() {
                self.event()?;
            } else if let Some(value) = line.strip_prefix(b"data:") {
                self.data
                    .push(value.strip_prefix(b" ").unwrap_or(value).to_vec());
            }
        }
        self.pending.drain(..consumed);
        if self.pending.len() > 1024 * 1024 {
            return Err("SSE event exceeds budget".into());
        }
        Ok(())
    }
    fn event(&mut self) -> Result<(), String> {
        if self.data.is_empty() {
            return Ok(());
        }
        let data = std::mem::take(&mut self.data).join(&b'\n');
        if self.done {
            return Err("SSE data after completion".into());
        }
        if data == b"[DONE]" {
            self.done = true;
            return Ok(());
        }
        let value: Value = serde_json::from_slice(&data).map_err(|_| "malformed SSE JSON event")?;
        if let Some(error) = value.get("error") {
            self.error = Some(error.clone());
            return Ok(());
        }
        if let Some(model) = value.get("model").and_then(Value::as_str) {
            self.model = Some(model.to_owned());
        }
        if value.get("usage").is_some_and(|v| !v.is_null()) {
            self.usage = value.get("usage").cloned();
        }
        let Some(choices) = value.get("choices").and_then(Value::as_array) else {
            return Ok(());
        };
        if choices.len() > 1 {
            return Err("stream requires one choice".into());
        }
        let Some(choice) = choices.first() else {
            return Ok(());
        };
        if choice
            .get("index")
            .and_then(Value::as_u64)
            .is_some_and(|i| i != 0)
        {
            return Err("invalid stream choice index".into());
        }
        if choice.get("finish_reason").is_some_and(|v| !v.is_null()) {
            self.finish = choice
                .get("finish_reason")
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
        let delta = &choice["delta"];
        if delta.get("refusal").is_some_and(|v| !v.is_null()) {
            return Err("provider refused streamed content".into());
        }
        if delta
            .get("reasoning_content")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
        {
            self.phase = Some(Phase::Thinking);
        }
        if let Some(text) = delta
            .get("content")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            self.content.push_str(text);
            self.objects.push(text)?;
            self.phase = Some(Phase::Writing);
        }
        Ok(())
    }
    fn envelope(&self) -> Result<Vec<u8>, String> {
        if self.error.is_some() {
            return Err("saved stream contains a provider error".into());
        }
        if !self.done || !self.pending.is_empty() || !self.data.is_empty() {
            return Err("saved provider stream is incomplete".into());
        }
        let finish = self
            .finish
            .as_deref()
            .ok_or("saved stream has no finish reason")?;
        serde_json::to_vec(&json!({"model":self.model,"usage":self.usage,
            "choices":[{"finish_reason":finish,"message":{"content":self.content}}]}))
        .map_err(|_| "cannot decode saved stream envelope".into())
    }
}

pub(super) fn looks_like_sse(raw: &[u8]) -> bool {
    let start = raw
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(raw.len());
    let raw = &raw[start..];
    let raw = raw.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(raw);
    raw.starts_with(b"data:") || raw.starts_with(b"event:") || raw.starts_with(b":")
}
pub(super) fn saved_envelope(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut stream = Sse::default();
    stream.feed(raw)?;
    stream.envelope()
}

pub(super) struct Reporter {
    sink: Option<Arc<dyn StageProgressSink>>,
    snapshot: TextStreamSnapshot,
    began: Instant,
    last: Instant,
    raw: Vec<u8>,
    objects: Vec<Value>,
}
impl Reporter {
    fn new(profile: &ChatProfile, task: &str, sink: Option<Arc<dyn StageProgressSink>>) -> Self {
        Self::for_stage(profile, task, sink, CourseBatchStage::Text)
    }
    pub(super) fn for_stage(
        profile: &ChatProfile,
        task: &str,
        sink: Option<Arc<dyn StageProgressSink>>,
        stage: CourseBatchStage,
    ) -> Self {
        let began = Instant::now();
        let batch = sink.as_ref().and_then(|s| {
            s.current_batch(stage)
                .or_else(|| s.current_batch(CourseBatchStage::Text))
        });
        let mut result = Self {
            sink,
            began,
            last: began,
            raw: Vec::new(),
            objects: Vec::new(),
            snapshot: TextStreamSnapshot {
                call_id: task.into(),
                sequence: 0,
                started_at_ms: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis()
                    .try_into()
                    .unwrap_or(u64::MAX),
                model: crate::catalog::service_presets()
                    .iter()
                    .find(|p| p.chat_endpoint == profile.endpoint)
                    .map(|p| format!("{} · {}", p.label, profile.model))
                    .unwrap_or_else(|| profile.model.clone())
                    .chars()
                    .take(120)
                    .collect(),
                stage,
                batch,
                phase: Phase::Queued,
                elapsed_ms: 0,
                received_bytes: 0,
                received_sentences: 0,
                error: None,
            },
        };
        result.emit(true);
        result
    }
    fn emit(&mut self, force: bool) {
        if !force && self.last.elapsed() < Duration::from_secs(2) && self.raw.len() < 16384 {
            return;
        }
        self.snapshot.sequence += 1;
        self.snapshot.elapsed_ms = self
            .began
            .elapsed()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX);
        if let Some(sink) = &self.sink {
            sink.report_text_stream(TextStreamUpdate {
                snapshot: self.snapshot.clone(),
                raw: std::mem::take(&mut self.raw),
                sentences: std::mem::take(&mut self.objects),
            });
        } else {
            self.raw.clear();
            self.objects.clear();
        }
        self.last = Instant::now();
    }
    pub(super) fn phase(&mut self, phase: Phase) {
        if self.snapshot.phase != phase {
            self.snapshot.phase = phase;
            self.emit(true);
        }
    }
    fn ingest(&mut self, raw: &[u8], stream: &mut Sse) -> Result<(), String> {
        self.snapshot.received_bytes += raw.len() as u64;
        self.raw.extend_from_slice(raw);
        let parsed = stream.feed(raw);
        let objects = std::mem::take(&mut stream.objects.complete);
        let any = !objects.is_empty();
        self.snapshot.received_sentences += objects.len() as u64;
        self.objects.extend(objects);
        if let Some(phase) = stream.phase.take() {
            self.phase(phase);
        }
        self.emit(any);
        parsed
    }
    pub(super) fn finish(&mut self, phase: Phase, error: Option<&str>) {
        self.snapshot.phase = phase;
        self.snapshot.error = error.map(|s| s.chars().take(400).collect());
        self.emit(true);
    }
}
struct WaitClock {
    began: Instant,
    active: Instant,
    idle: Duration,
    total: Duration,
}
async fn observed<T>(
    future: impl Future<Output = Result<T, reqwest::Error>>,
    cancelled: &AtomicBool,
    reporter: &mut Reporter,
    clock: &WaitClock,
) -> Result<T, ProviderFailure> {
    let mut future = Box::pin(future);
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Err(ProviderError::Cancelled.into());
        }
        if clock.active.elapsed() >= clock.idle {
            return Err(unknown_transport_failure(
                &reporter.snapshot.call_id,
                None,
                "文字服务流式等待超时；请求结果未知。",
            ));
        }
        if clock.began.elapsed() >= clock.total {
            return Err(unknown_transport_failure(
                &reporter.snapshot.call_id,
                None,
                "文字服务流式请求达到总时限；请求结果未知。",
            ));
        }
        match select(
            future,
            Box::pin(tokio::time::sleep(Duration::from_millis(250))),
        )
        .await
        {
            Either::Left((result, _)) => {
                return result.map_err(|e| {
                    if e.is_connect() {
                        ProviderError::NotSent {
                            cause: NotSentCause::TransportBeforeSend {
                                detail: "provider connection failed before sending".into(),
                            },
                        }
                        .into()
                    } else {
                        unknown_transport_failure(
                            &reporter.snapshot.call_id,
                            None,
                            "文字服务流式连接中断；请求结果未知。",
                        )
                    }
                })
            }
            Either::Right((_, remaining)) => {
                future = remaining;
                reporter.emit(false);
            }
        }
    }
}

pub(super) fn send(
    profile: &ChatProfile,
    limit: u16,
    secret: Secret,
    payload: &Value,
    task: &str,
    cancelled: &AtomicBool,
    progress: Option<Arc<dyn StageProgressSink>>,
) -> Result<Vec<u8>, ProviderFailure> {
    let mut reporter = Reporter::new(profile, task, progress);
    let permit = schedule::shared().acquire(
        (profile.endpoint.clone(), profile.credential_ref.clone()),
        limit,
        cancelled,
    )?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| invalid("cannot initialize stream runtime"))?;
    let result = runtime.block_on(run(
        profile,
        &secret,
        payload,
        task,
        cancelled,
        &mut reporter,
    ));
    match &result {
        Ok(_) if reporter.snapshot.phase != Phase::Failed => reporter.finish(Phase::Received, None),
        Ok(_) => {}
        Err(failure) => {
            let phase = if matches!(failure.error, ProviderError::Cancelled) {
                Phase::Stopped
            } else {
                Phase::Failed
            };
            let message = failure
                .details
                .as_ref()
                .map(|d| d.message.as_str())
                .unwrap_or("文字服务流式请求未完成。");
            reporter.finish(phase, Some(message));
            if let ProviderError::RateLimited { retry_after } = failure.error {
                permit.rate_limited(retry_after);
            }
        }
    }
    result
}
async fn run(
    profile: &ChatProfile,
    secret: &Secret,
    payload: &Value,
    task: &str,
    cancelled: &AtomicBool,
    reporter: &mut Reporter,
) -> Result<Vec<u8>, ProviderFailure> {
    // The existing configured timeout is now the first-data/idle bound for this
    // explicitly versioned stream recipe. Active generation is not cut at 120s.
    let began = Instant::now();
    let mut clock = WaitClock {
        began,
        active: began,
        idle: Duration::from_millis(profile.timeout_ms),
        total: Duration::from_millis(profile.timeout_ms.max(900_000)),
    };
    let client = reqwest::Client::builder()
        .redirect(Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_millis(profile.timeout_ms.min(30_000)))
        .build()
        .map_err(|_| invalid("cannot initialize HTTP stream"))?;
    reporter.phase(Phase::Waiting);
    let mut response = observed(
        client
            .post(&profile.endpoint)
            .bearer_auth(secret.expose())
            .json(payload)
            .send(),
        cancelled,
        reporter,
        &clock,
    )
    .await?;
    clock.active = Instant::now();
    let status = response.status().as_u16();
    let retry = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| retry_after_ms(v, SystemTime::now()));
    let headers = crate::cloud_asr::ErrorResponseHeaders::capture(|name| {
        response.headers().get(name).and_then(|v| v.to_str().ok())
    });
    let is_stream = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("text/event-stream"))
        });
    let mut raw = Vec::new();
    let mut stream = Sse::default();
    let allow_text_only = payload["messages"][1]["content"]
        .as_str()
        .and_then(|input| serde_json::from_str::<Value>(input).ok())
        .is_some_and(|input| {
            input["recipe"] == "endpoint_processed_text_v8"
                && input["schema_version"] == 2
                && input["operation"] == "process_referenced_text_batch_v1"
        });
    stream.objects.allow_text_only = allow_text_only;
    while let Some(chunk) = observed(response.chunk(), cancelled, reporter, &clock).await? {
        clock.active = Instant::now();
        raw.extend_from_slice(&chunk);
        if raw.len() as u64
            > if is_stream {
                MAX_STREAM_WIRE_BYTES
            } else {
                MAX_RESPONSE_BYTES
            }
        {
            return Err(unknown_transport_failure(
                task,
                Some(status),
                "文字服务流式响应超出保存上限。",
            ));
        }
        if is_stream && (200..300).contains(&status) {
            reporter.ingest(&chunk, &mut stream).map_err(|_| {
                unknown_transport_failure(
                    task,
                    Some(status),
                    "文字服务返回了无法读取的流式消息；已收到片段保留。",
                )
            })?;
            if stream.error.is_some() || stream.done {
                break;
            }
        } else {
            reporter.raw.extend_from_slice(&chunk);
            reporter.snapshot.received_bytes += chunk.len() as u64;
            reporter.emit(false);
        }
    }
    if !(200..300).contains(&status) || headers.reports_failure() || stream.error.is_some() {
        let error_raw = if let Some(error) = stream.error {
            serde_json::to_vec(&json!({"error":error})).unwrap_or_default()
        } else {
            raw.clone()
        };
        let details = crate::cloud_asr::extract_error_with_headers(
            status,
            &error_raw,
            &headers,
            &[secret.expose()],
        );
        let error = crate::cloud_asr::classify_http_failure(
            status, &error_raw, &details, retry, task, false,
        );
        return Err(ProviderFailure {
            error,
            details: Some(Box::new(details)),
        });
    }
    if is_stream {
        stream.envelope().map_err(|_| {
            unknown_transport_failure(
                task,
                Some(status),
                "文字服务流式响应未完整结束；已收到句对象保留，结果未知。",
            )
        })?;
        if stream.finish.as_deref() != Some("stop") {
            reporter.finish(
                Phase::Failed,
                Some("模型输出未正常结束，已收到对象未作为整批成功结果。"),
            );
        }
    } else if let Ok(content) = super::decode_chat_response(&raw) {
        // Some compatible servers ignore stream=true. Keep the same one request.
        let mut objects = SentenceObjects { allow_text_only, ..Default::default() };
        if objects
            .push(std::str::from_utf8(&content).unwrap_or(""))
            .is_ok()
        {
            reporter.snapshot.received_sentences += objects.complete.len() as u64;
            reporter.objects.extend(objects.complete);
        }
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoint_v8_body_only_candidates_are_explicit_and_wait_for_complete_objects() {
        let head = r#"{"sentences":[{"processed_text":"Complete."#;
        let tail = r#"","translation":"译文"}]}"#;
        let mut legacy = SentenceObjects::default();
        legacy.push(&format!("{head}{tail}")).unwrap();
        assert!(legacy.complete.is_empty(), "old recipes still require ownership fields");
        let mut v8 = SentenceObjects { allow_text_only:true, ..Default::default() };
        v8.push(head).unwrap();
        assert!(v8.complete.is_empty());
        v8.push(tail).unwrap();
        assert_eq!(v8.complete.len(), 1);
        assert_eq!(v8.complete[0]["processed_text"], "Complete.");
        assert!(v8.complete[0].get("source_end").is_none());
    }
    #[test]
    fn referenced_objects_count_only_after_complete_object_and_include_nested_deletions() {
        let body = json!({"schema_version":1,"source_binding":"b","sentences":[
            {"source_range":{"start":0,"end":3},"processed_text":r#"Case { and "" quotes."#,
             "deleted_ranges":[{"source_range":{"start":0,"end":1},"reason":"filler"}],"translation":"译文"},
            {"source_range":{"start":3,"end":5},"processed_text":"Last.","deleted_ranges":[],"translation":null}
        ],"pending_tail":null}).to_string();
        let mut objects = SentenceObjects::default();
        for ch in body.chars() {
            objects.push(&ch.to_string()).unwrap();
        }
        assert_eq!(objects.complete.len(), 2);
        assert_eq!(objects.complete[0]["source_range"]["end"], 3);
        assert_eq!(objects.complete[1]["processed_text"], "Last.");
    }
    #[test]
    fn endpoint_v7_objects_wait_for_close_and_keep_explicit_nested_deletion_ranges() {
        let body=json!({"schema_version":2,"source_binding":"b","sentences":[
            {"source_end":4,"processed_text":"中文 { } quotes.","deleted_ranges":[{"source_range":{"start":0,"end":1},"reason":"filler"}],"translation":null},
            {"source_end":8,"processed_text":"Final.","deleted_ranges":[],"translation":{"bad":"MT shape is checked later"}}
        ],"pending_tail":false}).to_string();
        let mut objects = SentenceObjects::default();
        for ch in body.chars() {
            objects.push(&ch.to_string()).unwrap();
        }
        assert_eq!(objects.complete.len(), 2);
        assert_eq!(objects.complete[0]["source_end"], 4);
        assert!(objects.complete[0].get("source_range").is_none());
        assert_eq!(
            objects.complete[0]["deleted_ranges"][0]["source_range"],
            json!({"start":0,"end":1})
        );
        let mut partial = SentenceObjects::default();
        partial
            .push(r#"{"sentences":[{"source_end":4,"processed_text":"unfinished"#)
            .unwrap();
        assert!(partial.complete.is_empty());
    }
    #[test]
    fn endpoint_v7_malformed_endpoint_is_not_a_complete_candidate_and_old_ranges_still_work() {
        let body=json!({"sentences":[
            {"source_end":0,"processed_text":"Zero."}, {"source_end":-1,"processed_text":"Negative."},
            {"source_end":"4","processed_text":"String."},{"source_end":1.5,"processed_text":"Fraction."},
            {"source_range":{"start":0,"end":4},"processed_text":"Legacy."}
        ]}).to_string();
        let mut objects = SentenceObjects::default();
        objects.push(&body).unwrap();
        assert_eq!(objects.complete.len(), 1);
        assert_eq!(objects.complete[0]["processed_text"], "Legacy.");
    }
    #[test]
    fn sentence_parser_accepts_chunk_boundaries_but_never_counts_partial_objects() {
        let body=json!({"schema_version":1,"sentences":[{"source_text":"中文 { } \"quoted\"","edit_script":{"ops":[]}},{"source_text":"Last."}]}).to_string();
        let mut parser = SentenceObjects::default();
        for c in body.chars() {
            parser.push(&c.to_string()).unwrap();
        }
        assert_eq!(parser.complete.len(), 2);
        let mut partial = SentenceObjects::default();
        partial
            .push(r#"{"sentences":[{"source_text":"Half"#)
            .unwrap();
        assert!(partial.complete.is_empty());
    }
    #[test]
    fn sse_utf8_byte_boundaries_keepalive_and_usage_do_not_generate_sentences() {
        let content = r#"{"sentences":[{"source_text":"中 文."}]}"#;
        let wire = format!(
            ": ping\r\nevent: message\r\ndata: {}\r\n\r\ndata: {}\r\n\r\ndata: [DONE]\r\n\r\n",
            json!({"choices":[{"index":0,"delta":{"content":content},"finish_reason":null}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"completion_tokens":12}})
        );
        let mut stream = Sse::default();
        for b in wire.bytes() {
            stream.feed(&[b]).unwrap();
        }
        assert_eq!(stream.content, content);
        assert_eq!(stream.objects.complete.len(), 1);
        assert!(stream.envelope().is_ok());
    }
}
