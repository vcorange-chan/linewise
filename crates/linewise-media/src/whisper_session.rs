//! Windows persistent, single-process Whisper IO. No repository or stop proof.
//! The caller commits the returned process identity BEFORE calling `load`.
use crate::{checksum::file_sha256, process::ProcessControl, wav};
use linewise_core::{
    asr_chunks::{AsrChunkPlan, AsrChunkWindow},
    cachekey::content_hash,
    native_stage::{
        NativeFileRef, NativeStageKey, NativeStageOperation, NativeStageRecord, ProcessIncarnation,
    },
};
use linewise_windows_process::{OwnedJobChild, ProcessCancellation, SpawnSpec};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
    thread::JoinHandle,
};

const WORKER: &[u8] = include_bytes!("whisper_chunk_worker.py");
const MAX_FRAME: usize = 128 * 1024;
pub const RESAMPLING_RECIPE: &str = "pcm16-mix-f64-sinc256-radius16-cutoff095-v1";

#[derive(Debug, Clone)]
pub struct WhisperChunkConfig {
    pub python_executable: PathBuf,
    pub model_path: PathBuf,
    pub threads: u16,
    pub packages: WhisperPythonPackages,
    pub python_version: String,
    pub python_machine: String,
}
/// Installed package versions are explicit recipe inputs, never startup probes.
#[derive(Debug, Clone, serde::Serialize)]
pub struct WhisperPythonPackages {
    pub whisper: String,
    pub torch: String,
    pub numpy: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionError {
    Cancelled,
    Failed(&'static str),
    Uncertain,
}
pub type SessionResult<T> = std::result::Result<T, SessionError>;

/// Failed prepare may still OWN an exact suspended process. It is not evidence
/// of exit; retain this value and retry cleanup on local OS errors, never spawn.
#[derive(Debug)]
pub struct SessionPrepareFailure {
    pub error: SessionError,
    child: Option<Box<OwnedJobChild>>,
    exit: Option<PrepareExit>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepareExit {
    NeverCreated,
    ActuallyExited { exit_code: u32 },
}
impl From<SessionError> for SessionPrepareFailure {
    fn from(error: SessionError) -> Self {
        Self {
            error,
            child: None,
            exit: None,
        }
    }
}
impl SessionPrepareFailure {
    pub fn has_pending_process(&self) -> bool {
        self.child.is_some()
    }
    pub fn cleanup(&mut self) -> SessionResult<PrepareExit> {
        self.cleanup_with(OwnedJobChild::terminate_and_wait)
    }
    fn cleanup_with(
        &mut self,
        wait: fn(&mut OwnedJobChild) -> std::io::Result<u32>,
    ) -> SessionResult<PrepareExit> {
        if let Some(exit) = self.exit {
            return Ok(exit);
        }
        let exit = if let Some(child) = self.child.as_mut() {
            // Keep the owned child on ANY failed wait. Drop is not a receipt.
            let exit_code = wait(child).map_err(|_| SessionError::Uncertain)?;
            self.child.take();
            PrepareExit::ActuallyExited { exit_code }
        } else {
            PrepareExit::NeverCreated
        };
        self.exit = Some(exit);
        Ok(exit)
    }
}

/// Actual liveness facts only. The bootstrap adapter must separately join its
/// cancellation watcher before it can construct the outer NativeStopProof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionExit {
    pub identity: ProcessIncarnation,
    pub exit_code: u32,
    /// The reader has already joined. Protocol/IO failure is diagnostic, not
    /// a claim that this exited process or joined reader remains alive.
    pub reader_failed: bool,
}

#[derive(Debug, Clone)]
pub struct WhisperChunkRuntime {
    config: WhisperChunkConfig,
}
impl WhisperChunkRuntime {
    /// No filesystem access, process, Python import, model load or network.
    pub fn new(config: WhisperChunkConfig) -> Self {
        Self { config }
    }
    pub fn recipe_hash(&self) -> String {
        content_hash(
            &serde_json::to_vec(&json!({
                "engine":"openai-whisper-python-local-v1", "worker_sha256":content_hash(WORKER),
                "resampling":RESAMPLING_RECIPE,"threads":self.config.threads,
                "packages":self.config.packages,
                "python_version":self.config.python_version,"python_machine":self.config.python_machine,
                "device":"cpu","fp16":false,"temperature":0,
                "condition_on_previous_text":false,"word_timestamps":true
            }))
            .expect("static recipe JSON"),
        )
    }
    /// Input snapshots/model hashes are checked once per session, never once
    /// per chunk. The new runner is suspended and cannot import Python yet.
    pub fn prepare(
        &self,
        record: &NativeStageRecord,
        plan: &AsrChunkPlan,
        resume_start_frame: u64,
    ) -> std::result::Result<WhisperChunkSession, SessionPrepareFailure> {
        self.prepare_with_worker(record, plan, resume_start_frame, WORKER)
    }
    fn prepare_with_worker(
        &self,
        record: &NativeStageRecord,
        plan: &AsrChunkPlan,
        resume_start_frame: u64,
        worker: &[u8],
    ) -> std::result::Result<WhisperChunkSession, SessionPrepareFailure> {
        record.validate().map_err(SessionError::Failed)?;
        plan.validate().map_err(SessionError::Failed)?;
        if !(1..=4).contains(&self.config.threads)
            || [
                &self.config.python_version,
                &self.config.python_machine,
                &self.config.packages.whisper,
                &self.config.packages.torch,
                &self.config.packages.numpy,
            ]
            .into_iter()
            .any(|v| v.is_empty() || v.len() > 128 || v.chars().any(char::is_control))
            || !self.config.python_executable.is_absolute()
            || !self.config.model_path.is_absolute()
            || self.config.model_path.extension().is_none_or(|v| v != "pt")
            || plan.engine_recipe_hash != self.recipe_hash()
            || resume_start_frame > plan.total_frames
            || (resume_start_frame != plan.total_frames
                && !resume_start_frame.is_multiple_of(plan.chunk_frames))
        {
            return Err(SessionError::Failed("invalid chunk session recipe").into());
        }
        let NativeStageOperation::Transcribe {
            pcm,
            model,
            language,
        } = &record.request.operation
        else {
            return Err(SessionError::Failed("transcribe operation required").into());
        };
        if record.key.request_id != plan.request_id
            || pcm.sha256 != plan.source_pcm_hash
            || model.sha256 != plan.model_hash
            || language != &plan.language
        {
            return Err(SessionError::Failed("chunk plan input mismatch").into());
        }
        let control = ProcessControl::default();
        let pcm_path = Path::new(&pcm.path)
            .canonicalize()
            .map_err(|_| SessionError::Failed("PCM snapshot unavailable"))?;
        let model_path = self
            .config
            .model_path
            .canonicalize()
            .map_err(|_| SessionError::Failed("installed model unavailable"))?;
        // Keep exact snapshots readable but deny writes/deletes while hashing,
        // loading and inferring. These non-inherited handles do not read audio
        // into RAM; the worker separately opens the same immutable paths.
        let inputs = [&pcm_path, &model_path]
            .into_iter()
            .map(|path| {
                OpenOptions::new()
                    .read(true)
                    .share_mode(1 /* FILE_SHARE_READ */)
                    .open(path)
                    .map_err(|_| SessionError::Failed("input snapshot cannot be locked"))
            })
            .collect::<SessionResult<Vec<_>>>()?;
        if model_path
            != Path::new(&model.path)
                .canonicalize()
                .map_err(|_| SessionError::Failed("model snapshot unavailable"))?
            || std::fs::metadata(&pcm_path)
                .map_err(|_| SessionError::Failed("PCM unavailable"))?
                .len()
                != pcm.byte_len
            || std::fs::metadata(&model_path)
                .map_err(|_| SessionError::Failed("model unavailable"))?
                .len()
                != model.byte_len
            || file_sha256(&pcm_path, &control)
                .map_err(|_| SessionError::Failed("PCM hash unavailable"))?
                != pcm.sha256
            || file_sha256(&model_path, &control)
                .map_err(|_| SessionError::Failed("model hash unavailable"))?
                != model.sha256
        {
            return Err(SessionError::Failed("chunk session hash mismatch").into());
        }
        let info =
            wav::inspect(&pcm_path).map_err(|_| SessionError::Failed("invalid source PCM"))?;
        if info.sample_rate_hz != plan.sample_rate
            || info.channels != plan.channels
            || info.frames != plan.total_frames
        {
            return Err(SessionError::Failed("chunk source frame mismatch").into());
        }
        let directory = Path::new(&record.output_path)
            .parent()
            .ok_or(SessionError::Failed("attempt directory required"))?
            .canonicalize()
            .map_err(|_| SessionError::Failed("attempt directory unavailable"))?;
        if directory == pcm_path.parent().unwrap_or(Path::new(""))
            || directory == model_path.parent().unwrap_or(Path::new(""))
        {
            return Err(SessionError::Failed("attempt must not own source/model directory").into());
        }
        let script_path = directory.join("whisper-chunk-worker.py");
        publish_new(&script_path, worker)?;
        let load = json!({"pcm_path":pcm_path.to_str().ok_or(SessionError::Failed("non Unicode PCM path"))?,
            "model_path":model_path.to_str().ok_or(SessionError::Failed("non Unicode model path"))?,
            "threads":self.config.threads,"packages":self.config.packages,
            "python_version":self.config.python_version,"python_machine":self.config.python_machine,
            "plan":plan,"resume_start_frame":resume_start_frame});
        let mut spec = SpawnSpec::new(self.config.python_executable.clone());
        spec.args(["-I", "-u"])
            .arg(script_path)
            .current_dir(directory.clone())
            .single_process_job();
        let mut child = OwnedJobChild::spawn_suspended_tracked(&spec).map_err(|failure| {
            let (_, child) = failure.into_parts();
            SessionPrepareFailure {
                error: SessionError::Failed("Python spawn failed"),
                child,
                exit: None,
            }
        })?;
        let (Some(input), Some(output)) = (child.take_stdin(), child.take_stdout()) else {
            return Err(SessionPrepareFailure {
                error: SessionError::Uncertain,
                child: Some(Box::new(child)),
                exit: None,
            });
        };
        let (sender, replies) = mpsc::sync_channel(2);
        let reader = std::thread::Builder::new()
            .name("whisper-control-reader".into())
            .spawn(move || {
                let mut output = BufReader::new(output);
                loop {
                    let mut bytes = Vec::new();
                    let read = output
                        .by_ref()
                        .take((MAX_FRAME + 1) as u64)
                        .read_until(b'\n', &mut bytes);
                    match read {
                        Ok(0) => return true,
                        Ok(_) if bytes.len() <= MAX_FRAME && bytes.last() == Some(&b'\n') => {
                            if sender.send(Ok(bytes)).is_err() {
                                return true;
                            }
                        }
                        _ => {
                            let _ = sender.send(Err(SessionError::Uncertain));
                            return false;
                        }
                    }
                }
            });
        let reader = match reader {
            Ok(reader) => reader,
            Err(_) => {
                return Err(SessionPrepareFailure {
                    error: SessionError::Uncertain,
                    child: Some(Box::new(child)),
                    exit: None,
                })
            }
        };
        Ok(WhisperChunkSession {
            child,
            inputs,
            input: Some(input),
            reader: Some(reader),
            replies: Some(replies),
            key: record.key.clone(),
            plan: plan.clone(),
            directory,
            sequence: 0,
            loaded: false,
            poisoned: false,
            next_frame: resume_start_frame,
            exit: None,
            load,
        })
    }
}

pub struct WhisperChunkSession {
    child: OwnedJobChild,
    inputs: Vec<File>,
    input: Option<File>,
    reader: Option<JoinHandle<bool>>,
    replies: Option<Receiver<SessionResult<Vec<u8>>>>,
    key: NativeStageKey,
    plan: AsrChunkPlan,
    directory: PathBuf,
    sequence: u64,
    loaded: bool,
    poisoned: bool,
    next_frame: u64,
    load: Value,
    exit: Option<SessionExit>,
}
impl std::fmt::Debug for WhisperChunkSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WhisperChunkSession")
            .field("pid", &self.identity().pid)
            .field("loaded", &self.loaded)
            .finish_non_exhaustive()
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    version: u32,
    execution: NativeStageKey,
    plan_id: String,
    sequence: u64,
    operation: String,
    status: String,
    code: Value,
}
impl WhisperChunkSession {
    pub fn identity(&self) -> &ProcessIncarnation {
        self.child.identity()
    }
    pub fn cancel_handle(&self) -> ProcessCancellation {
        self.child.cancellation_handle()
    }
    pub fn load(&mut self) -> SessionResult<()> {
        if self.loaded || self.poisoned || self.exit.is_some() {
            return Err(SessionError::Failed("session already started"));
        }
        self.child.resume().map_err(|_| SessionError::Uncertain)?;
        self.exchange("load", self.load.clone())?;
        self.loaded = true;
        Ok(())
    }
    pub fn next(
        &mut self,
        window: &AsrChunkWindow,
        final_path: &Path,
    ) -> SessionResult<NativeFileRef> {
        if !self.loaded
            || self.poisoned
            || self.exit.is_some()
            || window.start_frame != self.next_frame
            || self.plan.window(window.index).ok().as_ref() != Some(window)
        {
            return Err(SessionError::Failed("unauthorized chunk window"));
        }
        let expected = self
            .directory
            .join(format!("chunk-{:06}.json", window.index));
        if final_path.file_name() != expected.file_name()
            || final_path
                .parent()
                .and_then(|p| p.canonicalize().ok())
                .as_ref()
                != Some(&self.directory)
            || expected.try_exists().map_err(|_| SessionError::Uncertain)?
        {
            return Err(SessionError::Failed("chunk final path unavailable"));
        }
        self.exchange("next", json!({"window":window,"final_path":expected}))?;
        self.next_frame = window.end_frame;
        let byte_len = std::fs::metadata(&expected)
            .map_err(|_| SessionError::Uncertain)?
            .len();
        let sha256 = file_sha256(&expected, &ProcessControl::default())
            .map_err(|_| SessionError::Uncertain)?;
        Ok(NativeFileRef {
            path: expected.to_string_lossy().into_owned(),
            sha256,
            byte_len,
        })
    }
    fn exchange(&mut self, operation: &str, body: Value) -> SessionResult<()> {
        self.sequence += 1;
        let frame = json!({"version":1,"execution":self.key,"plan_id":self.plan.id().map_err(SessionError::Failed)?,
            "sequence":self.sequence,"operation":operation,"body":body});
        let mut bytes = serde_json::to_vec(&frame).map_err(|_| SessionError::Uncertain)?;
        if bytes.len() >= MAX_FRAME {
            return Err(SessionError::Failed("control frame too large"));
        }
        bytes.push(b'\n');
        self.poisoned = true; // No retry after any partial write or missing ACK.
        self.input
            .as_mut()
            .ok_or(SessionError::Uncertain)?
            .write_all(&bytes)
            .map_err(|_| SessionError::Uncertain)?;
        let bytes = self
            .replies
            .as_ref()
            .ok_or(SessionError::Uncertain)?
            .recv()
            .map_err(|_| SessionError::Uncertain)??;
        let reply: Reply = serde_json::from_slice(&bytes).map_err(|_| SessionError::Uncertain)?;
        if reply.version != 1
            || reply.execution != self.key
            || reply.plan_id != self.plan.id().map_err(SessionError::Failed)?
            || reply.sequence != self.sequence
            || reply.operation != operation
        {
            return Err(SessionError::Uncertain);
        }
        if reply.status != "ok" || !reply.code.is_null() {
            return Err(SessionError::Failed("local worker rejected request"));
        }
        self.poisoned = false;
        Ok(())
    }
    /// May be called after a failed exchange. It never reissues model work.
    /// The returned fact requires process/job wait AND reader thread join.
    pub fn close(&mut self) -> SessionResult<SessionExit> {
        if let Some(exit) = &self.exit {
            return Ok(exit.clone());
        }
        let exit_code = self
            .child
            .terminate_and_wait()
            .map_err(|_| SessionError::Uncertain)?;
        self.input.take();
        self.replies.take();
        let reader_failed = self
            .reader
            .take()
            .is_some_and(|r| !matches!(r.join(), Ok(true)));
        let exit = SessionExit {
            identity: self.identity().clone(),
            exit_code,
            reader_failed,
        };
        self.exit = Some(exit.clone());
        self.inputs.clear();
        Ok(exit)
    }
}
impl Drop for WhisperChunkSession {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

/// Bounded metadata/script publication. A final is immutable; an existing final
/// can only be read by the collector, never silently replaced by this helper.
pub fn publish_new(path: &Path, bytes: &[u8]) -> SessionResult<()> {
    if bytes.len() > linewise_core::asr_chunks::MAX_CHUNK_RAW_BYTES {
        return Err(SessionError::Failed("publication too large"));
    }
    let part = path.with_extension("part");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part)
        .map_err(|_| SessionError::Failed("publication part exists"))?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| SessionError::Uncertain)?;
    drop(file);
    std::fs::hard_link(&part, path)
        .map_err(|_| SessionError::Failed("publication final exists or unavailable"))?;
    std::fs::remove_file(part).map_err(|_| SessionError::Uncertain)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use linewise_core::{
        asr_chunks::AsrContextPolicy,
        native_stage::{NativeStageRequest, NativeStageState},
        processing_queue::WorkerLease,
    };
    use std::time::{Duration, Instant};
    const FAKE: &str = r#"import sys,json,pathlib,hashlib,time
root=pathlib.Path.cwd()
for line in sys.stdin:
 f=json.loads(line)
 if f['operation']=='load':
  (root/'loaded').write_text('one load',encoding='utf-8')
 else:
  response=json.dumps({'language':'en','segments':[]},separators=(',',':')).encode()
  metadata={'version':2,'plan_id':f['plan_id'],'execution':f['execution'],'window':f['body']['window'],'complete':True,'response_sha256':hashlib.sha256(response).hexdigest()}
  raw=json.dumps(metadata,separators=(',',':')).encode()[:-1]+b',"response":'+response+b'}'
  with pathlib.Path(f['body']['final_path']).open('xb') as out:out.write(raw);out.flush()
  if BLOCK:
   (root/'published').write_text('before missing ack')
   while True:time.sleep(.01)
 reply={'version':1,'execution':f['execution'],'plan_id':f['plan_id'],'sequence':f['sequence'],'operation':f['operation'],'status':'ok','code':None}
 if WRONG:reply['execution']['generation']+=1
 for _ in range(1000 if FLOOD else 1):print(json.dumps(reply),flush=True)
"#;
    fn directory() -> PathBuf {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/whisper-session-proof")
            .join(format!(
                "{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&p).unwrap();
        p.canonicalize().unwrap()
    }
    fn fixture() -> (WhisperChunkRuntime, NativeStageRecord, AsrChunkPlan) {
        let root = directory();
        let pcm_path = root.join("pcm.wav");
        let model_path = root.join("fake.pt");
        std::fs::write(&model_path, b"protocol fixture, not a model").unwrap();
        let frames = 240005u32;
        let data = frames * 2;
        let mut wav = b"RIFF".to_vec();
        wav.extend((data + 36).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(8000u32.to_le_bytes());
        wav.extend(16000u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(data.to_le_bytes());
        wav.resize(44 + data as usize, 0);
        std::fs::write(&pcm_path, wav).unwrap();
        let file = |path: PathBuf| NativeFileRef {
            byte_len: std::fs::metadata(&path).unwrap().len(),
            sha256: file_sha256(&path, &ProcessControl::default()).unwrap(),
            path: path.to_str().unwrap().into(),
        };
        let pcm = file(pcm_path);
        let model = file(model_path.clone());
        let request = NativeStageRequest::new(
            content_hash(b"asr"),
            NativeStageOperation::Transcribe {
                pcm: pcm.clone(),
                model: model.clone(),
                language: "en".into(),
            },
        )
        .unwrap();
        let attempt = root.join("attempt");
        std::fs::create_dir(&attempt).unwrap();
        let key = NativeStageKey {
            request_id: "019a0000-0000-7000-8000-000000000999".into(),
            worker: WorkerLease {
                owner_id: "fixture".into(),
                term: 1,
            },
            generation: 1,
            stage_id: request.stage_id.clone(),
            attempt: 1,
            request_hash: request.request_hash.clone(),
            broker_session: "fixture".into(),
        };
        let record = NativeStageRecord {
            key: key.clone(),
            request,
            output_path: attempt.join("manifest.json").to_str().unwrap().into(),
            state: NativeStageState::Permitted,
            revision: 0,
            cancel_requested: false,
            artifact: None,
            stop: None,
        };
        let runtime = WhisperChunkRuntime::new(WhisperChunkConfig {
            python_executable: std::env::var_os("LINEWISE_CHUNK_TEST_PYTHON")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("C:/linewise-test-unconfigured/python.exe")),
            model_path,
            threads: 1,
            packages: WhisperPythonPackages {
                whisper: "fixture".into(),
                torch: "fixture".into(),
                numpy: "fixture".into(),
            },
            python_version: "3.12.4".into(),
            python_machine: "AMD64".into(),
        });
        let plan = AsrChunkPlan {
            version: 1,
            request_id: key.request_id,
            parent_task_id: content_hash(b"parent"),
            parent_request_hash: content_hash(b"parent-input"),
            source_pcm_hash: pcm.sha256,
            model_hash: model.sha256,
            engine_recipe_hash: runtime.recipe_hash(),
            language: "en".into(),
            sample_rate: 8000,
            channels: 1,
            total_frames: u64::from(frames),
            chunk_frames: 240000,
            context_policy: AsrContextPolicy::Independent,
        };
        (runtime, record, plan)
    }
    fn script(block: bool, wrong: bool, flood: bool) -> Vec<u8> {
        format!(
            "BLOCK={}\nWRONG={}\nFLOOD={}\n{}",
            if block { "True" } else { "False" },
            if wrong { "True" } else { "False" },
            if flood { "True" } else { "False" },
            FAKE
        )
        .into_bytes()
    }
    fn wait_file(p: &Path) {
        let start = Instant::now();
        while !p.exists() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    #[ignore = "requires explicit LINEWISE_CHUNK_TEST_PYTHON; protocol fixture only, no model"]
    fn suspended_prepare_load_once_resume_cursor_and_immutable_final() {
        let (runtime, record, plan) = fixture();
        let root = Path::new(&record.output_path).parent().unwrap();
        let mut session = runtime
            .prepare_with_worker(&record, &plan, 240000, &script(false, false, false))
            .unwrap();
        assert!(!root.join("loaded").exists());
        assert!(OpenOptions::new()
            .write(true)
            .open(&runtime.config.model_path)
            .is_err());
        assert_ne!(session.identity().pid, std::process::id());
        session.load().unwrap();
        assert!(session.load().is_err());
        assert!(session
            .next(&plan.window(0).unwrap(), &root.join("chunk-000000.json"))
            .is_err());
        let final_path = root.join("chunk-000001.json");
        let file = session.next(&plan.window(1).unwrap(), &final_path).unwrap();
        let raw = std::fs::read(&final_path).unwrap();
        assert_eq!(file.sha256, content_hash(&raw));
        let wire: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(
            wire["execution"],
            serde_json::to_value(&record.key).unwrap()
        );
        assert_eq!(wire["window"]["start_frame"], 240000);
        assert!(!root.join("chunk-000000.json").exists());
        assert!(session.next(&plan.window(1).unwrap(), &final_path).is_err());
        assert_eq!(std::fs::read(&final_path).unwrap(), raw);
        let exit = session.close().unwrap();
        assert!(!exit.reader_failed);
        assert_eq!(session.close().unwrap(), exit);
        assert!(OpenOptions::new()
            .write(true)
            .open(&runtime.config.model_path)
            .is_ok());
    }
    #[test]
    #[ignore = "requires explicit LINEWISE_CHUNK_TEST_PYTHON; protocol fixture only, no model"]
    fn published_raw_survives_missing_ack_and_cancellation_joins_actual_reader() {
        let (runtime, record, plan) = fixture();
        let root = Path::new(&record.output_path).parent().unwrap().to_owned();
        let mut session = runtime
            .prepare_with_worker(&record, &plan, 0, &script(true, false, false))
            .unwrap();
        session.load().unwrap();
        let cancel = session.cancel_handle();
        let final_path = root.join("chunk-000000.json");
        let final_copy = final_path.clone();
        let running = std::thread::spawn(move || {
            let result = session.next(&plan.window(0).unwrap(), &final_copy);
            let exit = session.close().unwrap();
            (result, exit)
        });
        wait_file(&root.join("published"));
        let raw = std::fs::read(&final_path).unwrap();
        cancel.request_termination().unwrap();
        let (result, exit) = running.join().unwrap();
        assert!(matches!(result, Err(SessionError::Uncertain)));
        assert_ne!(exit.exit_code, 0);
        assert_eq!(std::fs::read(final_path).unwrap(), raw);
    }
    #[test]
    #[ignore = "requires explicit LINEWISE_CHUNK_TEST_PYTHON; protocol fixture only, no model"]
    fn wrong_key_poison_and_flooded_reader_close_never_repeat_work_or_deadlock() {
        for (wrong, flood) in [(true, false), (false, true)] {
            let (runtime, record, plan) = fixture();
            let mut session = runtime
                .prepare_with_worker(&record, &plan, 0, &script(false, wrong, flood))
                .unwrap();
            let result = session.load();
            assert_eq!(result.is_ok(), !wrong);
            let start = Instant::now();
            let exit = session.close().unwrap();
            assert!(!exit.reader_failed);
            assert!(start.elapsed() < Duration::from_secs(10));
            assert!(session.load().is_err());
        }
    }
    #[test]
    fn constructor_zero_io_and_changed_recipe_or_hash_fails_before_spawn() {
        let (mut runtime, record, plan) = fixture();
        runtime.config.python_executable = PathBuf::from("Z:/not-installed/python.exe");
        runtime.config.python_machine = "other".into();
        assert!(matches!(
            runtime.prepare(&record, &plan, 0),
            Err(SessionPrepareFailure {
                error: SessionError::Failed("invalid chunk session recipe"),
                ..
            })
        ));
        let root = Path::new(&record.output_path).parent().unwrap();
        assert!(!root.join("whisper-chunk-worker.py").exists());
        let (runtime, record, plan) = fixture();
        std::fs::write(&runtime.config.model_path, b"mutated model").unwrap();
        assert!(matches!(
            runtime.prepare(&record, &plan, 0),
            Err(SessionPrepareFailure {
                error: SessionError::Failed("chunk session hash mismatch"),
                ..
            })
        ));
        assert!(!Path::new(&record.output_path)
            .parent()
            .unwrap()
            .join("whisper-chunk-worker.py")
            .exists());
    }
    #[test]
    #[ignore = "requires explicit LINEWISE_CHUNK_TEST_PYTHON; protocol fixture only, no model"]
    fn oversized_ack_is_bounded_and_joined_protocol_error_does_not_erase_actual_exit() {
        let (runtime, record, plan) = fixture();
        let script=b"import sys,time\nsys.stdin.readline()\nprint('x'*131073,flush=True)\nwhile True: time.sleep(.01)\n";
        let mut session = runtime
            .prepare_with_worker(&record, &plan, 0, script)
            .unwrap();
        assert_eq!(session.load(), Err(SessionError::Uncertain));
        let exit = session.close().unwrap();
        assert!(exit.reader_failed);
        assert!(matches!(
            linewise_windows_process::observe_incarnation(&exit.identity),
            linewise_windows_process::ProcessObservation::Dead(_)
        ));
    }
    #[test]
    #[ignore = "explicit local Python/model/hello WAV and serial model window required"]
    fn actual_installed_whisper_worker_preserves_v2_raw_word_evidence() {
        let (mut runtime, mut record, mut plan) = fixture();
        runtime.config.python_executable = std::env::var_os("LINEWISE_CHUNK_PYTHON")
            .expect("explicit Python required")
            .into();
        runtime.config.model_path = std::env::var_os("LINEWISE_CHUNK_MODEL")
            .expect("explicit installed .pt required")
            .into();
        runtime.config.packages = WhisperPythonPackages {
            whisper: std::env::var("LINEWISE_CHUNK_WHISPER_VERSION")
                .expect("explicit package version"),
            torch: std::env::var("LINEWISE_CHUNK_TORCH_VERSION").expect("explicit package version"),
            numpy: std::env::var("LINEWISE_CHUNK_NUMPY_VERSION").expect("explicit package version"),
        };
        runtime.config.python_version =
            std::env::var("LINEWISE_CHUNK_PYTHON_VERSION").expect("explicit interpreter version");
        runtime.config.python_machine =
            std::env::var("LINEWISE_CHUNK_MACHINE").expect("explicit interpreter architecture");
        let pcm_path = PathBuf::from(
            std::env::var_os("LINEWISE_CHUNK_WAV").expect("explicit hello speech required"),
        );
        let info = wav::inspect(&pcm_path).unwrap();
        assert!(info.frames <= u64::from(info.sample_rate_hz) * 30);
        let file = |path: &Path| NativeFileRef {
            path: path.to_str().unwrap().into(),
            sha256: file_sha256(path, &ProcessControl::default()).unwrap(),
            byte_len: std::fs::metadata(path).unwrap().len(),
        };
        let pcm = file(&pcm_path);
        let model = file(&runtime.config.model_path);
        record.request = NativeStageRequest::new(
            record.key.stage_id.clone(),
            NativeStageOperation::Transcribe {
                pcm: pcm.clone(),
                model: model.clone(),
                language: "en".into(),
            },
        )
        .unwrap();
        record.key.request_hash = record.request.request_hash.clone();
        plan.source_pcm_hash = pcm.sha256;
        plan.model_hash = model.sha256;
        plan.engine_recipe_hash = runtime.recipe_hash();
        plan.sample_rate = info.sample_rate_hz;
        plan.channels = info.channels;
        plan.total_frames = info.frames;
        plan.chunk_frames = u64::from(info.sample_rate_hz) * 30;
        let root = Path::new(&record.output_path).parent().unwrap();
        let mut session = runtime.prepare(&record, &plan, 0).unwrap();
        // This low-level smoke has no repository. Persist the actual suspended
        // incarnation before load, without calling it a shared DB binding test.
        publish_new(
            &root.join("prepared-identity.json"),
            &serde_json::to_vec(session.identity()).unwrap(),
        )
        .unwrap();
        session.load().unwrap();
        let final_path = root.join("chunk-000000.json");
        session.next(&plan.window(0).unwrap(), &final_path).unwrap();
        let exit = session.close().unwrap();
        assert!(!exit.reader_failed);
        let raw = std::fs::read(&final_path).unwrap();
        let wire: Value = serde_json::from_slice(&raw).unwrap();
        let marker = b",\"response\":";
        let offset = raw.windows(marker.len()).position(|v| v == marker).unwrap() + marker.len();
        let response = &raw[offset..raw.len() - 1];
        assert_eq!(wire["response_sha256"], content_hash(response));
        let subtitle = crate::speech::parse_whisper_response(response).unwrap();
        assert!(subtitle
            .cues
            .iter()
            .any(|cue| cue.text.to_lowercase().contains("hello")));
        assert!(subtitle.cues.iter().any(|cue| !cue.words.is_empty()));
        println!("actual v2 raw: {}", final_path.display());
    }
    #[test]
    fn post_spawn_prepare_failure_keeps_process_on_failed_wait_until_actual_cleanup() {
        let child =
            OwnedJobChild::spawn_suspended(&SpawnSpec::new(std::env::current_exe().unwrap()))
                .unwrap();
        let identity = child.identity().clone();
        let mut failure = SessionPrepareFailure {
            error: SessionError::Uncertain,
            child: Some(Box::new(child)),
            exit: None,
        };
        assert_eq!(
            failure.cleanup_with(|_| Err(std::io::Error::other("controlled wait failure"))),
            Err(SessionError::Uncertain)
        );
        assert!(failure.has_pending_process());
        assert!(failure
            .child
            .as_ref()
            .unwrap()
            .try_wait()
            .unwrap()
            .is_none());
        assert!(matches!(
            failure.cleanup(),
            Ok(PrepareExit::ActuallyExited { .. })
        ));
        assert!(!failure.has_pending_process());
        assert!(matches!(
            linewise_windows_process::observe_incarnation(&identity),
            linewise_windows_process::ProcessObservation::Dead(_)
        ));
        assert!(matches!(
            failure.cleanup(),
            Ok(PrepareExit::ActuallyExited { .. })
        ));
        let mut before: SessionPrepareFailure = SessionError::Failed("before create").into();
        assert_eq!(before.cleanup(), Ok(PrepareExit::NeverCreated));
    }
}
