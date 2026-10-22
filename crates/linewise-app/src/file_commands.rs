//! The same accepted command envelope is used by every local file transport.
use crate::{App, AppError};
use linewise_core::{
    execution::valid_request_id,
    file_command::{FileCommandReceipt, FileInputManifest},
    ports::IdempotencyStore,
    processing_queue::ProcessingOperation,
};
use std::sync::{Arc, Mutex};

/// One dependency rule for admission, file envelopes and business receipts.
/// Saved transcripts already carry their ASR evidence; only executing file ASR
/// depends on the currently admitted speech service.
#[derive(Clone, Copy)]
pub enum ProcessingServiceScope {
    Text,
    FileSpeech,
}
impl ProcessingServiceScope {
    pub fn for_operation(operation: ProcessingOperation) -> Self {
        match operation {
            ProcessingOperation::AudioSource | ProcessingOperation::AudioPcm => Self::FileSpeech,
            ProcessingOperation::Subtitle
            | ProcessingOperation::TextMemory
            | ProcessingOperation::TextFile
            | ProcessingOperation::LocalTranscript
            | ProcessingOperation::Prepare => Self::Text,
        }
    }
    pub fn identity<'a>(self, text: &'a str, file_speech: &'a str) -> &'a str {
        match self {
            Self::Text => text,
            Self::FileSpeech => file_speech,
        }
    }
}

#[derive(Clone)]
pub(crate) struct FileContext {
    pub key: String,
    pub envelope: String,
    pub generation: u64,
}
pub(crate) type FileContextSlot = Arc<Mutex<Option<FileContext>>>;
pub struct FileCommandGuard {
    slot: FileContextSlot,
    generation: u64,
}
impl Drop for FileCommandGuard {
    fn drop(&mut self) {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if slot
            .as_ref()
            .is_some_and(|c| c.generation == self.generation)
        {
            *slot = None;
        }
    }
}

#[derive(Clone)]
pub struct FileCommandReader(Arc<dyn IdempotencyStore>);
impl FileCommandReader {
    /// Receive and seal owned inputs without acquiring the long-lived App lock.
    pub fn from_store(store: Arc<dyn IdempotencyStore>) -> Self {
        Self(store)
    }
    pub fn accept(
        &self,
        key: &str,
        envelope_hash: &str,
        now_ms: i64,
    ) -> Result<FileCommandReceipt, AppError> {
        if !valid_request_id(key)
            || !(0..=253_402_214_400_000).contains(&now_ms)
            || envelope_hash.len() != 64
            || !envelope_hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(AppError::Invalid(
                "valid file command UUID, hash and clock required".into(),
            ));
        }
        Ok(self.0.begin_file_command(key, envelope_hash, now_ms)?)
    }
    pub fn save_inputs(
        &self,
        key: &str,
        envelope_hash: &str,
        expected: Option<&FileInputManifest>,
        next: &FileInputManifest,
    ) -> Result<(), AppError> {
        Ok(self
            .0
            .save_file_inputs(key, envelope_hash, expected, next)?)
    }
}
impl App {
    pub fn processing_provider_identity(&self) -> &str {
        &self.service_identity
    }
    pub fn processing_identity_for(&self, operation: ProcessingOperation) -> &str {
        ProcessingServiceScope::for_operation(operation).identity(
            self.provider.identity(),
            self.processing_provider_identity(),
        )
    }
    pub fn enter_file_command(
        &self,
        key: &str,
        envelope: &str,
    ) -> Result<FileCommandGuard, AppError> {
        let mut slot = self
            .file_context
            .lock()
            .map_err(|_| AppError::Invalid("file command context unavailable".into()))?;
        if slot.is_some() {
            return Err(AppError::Invalid("a file command is already active".into()));
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let generation = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        *slot = Some(FileContext {
            key: key.into(),
            envelope: envelope.into(),
            generation,
        });
        Ok(FileCommandGuard {
            slot: self.file_context.clone(),
            generation,
        })
    }
    pub(crate) fn begin_import_command(
        &self,
        key: &str,
        fingerprint: &str,
        operation: ProcessingOperation,
        now: i64,
    ) -> Result<linewise_core::ports::IdemBegin, AppError> {
        self.begin_import_command_with_service_identity(
            key,
            fingerprint,
            self.processing_identity_for(operation),
            now,
        )
    }
    /// Offline execution supplies its admitted local recipe identity while
    /// retaining the same envelope, replay and receipt protocol.
    pub(crate) fn begin_import_command_with_service_identity(
        &self,
        key: &str,
        fingerprint: &str,
        service_identity: &str,
        now: i64,
    ) -> Result<linewise_core::ports::IdemBegin, AppError> {
        let context = self
            .file_context
            .lock()
            .map_err(|_| AppError::Invalid("file command context unavailable".into()))?
            .clone();
        Ok(match context {
            Some(context) if context.key == key => self.stores.idempotency.begin_processing(
                key,
                fingerprint,
                service_identity,
                Some(&context.envelope),
                now,
            )?,
            Some(_) => {
                return Err(AppError::Invalid(
                    "file command UUID does not match its active envelope".into(),
                ))
            }
            None => self.stores.idempotency.begin_processing(
                key,
                fingerprint,
                service_identity,
                None,
                now,
            )?,
        })
    }
    pub fn file_command_reader(&self) -> FileCommandReader {
        FileCommandReader::from_store(self.stores.idempotency.clone())
    }
}
