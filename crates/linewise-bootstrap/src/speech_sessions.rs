//! Runtime-owned dictation sessions shared by native UI and headless transports.
//! Vendor framing and transcript assembly remain in linewise-providers.
use crate::speech_services::SpeechRuntime;
use linewise_providers::realtime_asr::{RealtimeAsrEvent, RealtimeAsrSession};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

#[derive(Default)]
struct State {
    closed: bool,
    sessions: BTreeMap<String, Arc<RealtimeAsrSession>>,
}
#[derive(Default)]
pub(crate) struct DictationSessions(Mutex<State>);
impl DictationSessions {
    pub(crate) fn start(&self, speech: &SpeechRuntime) -> Result<String, String> {
        let config = speech
            .realtime_config
            .clone()
            .ok_or("speech.dictation_not_configured")?;
        let mut state = self.0.lock().map_err(|_| "speech.session_unavailable")?;
        if state.closed {
            return Err("speech.session_closed".into());
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = format!("dictation-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let session = RealtimeAsrSession::connect(config, speech.secrets.clone())?;
        state.sessions.insert(id.clone(), Arc::new(session));
        Ok(id)
    }
    fn get(&self, id: &str) -> Result<Arc<RealtimeAsrSession>, String> {
        self.0
            .lock()
            .map_err(|_| "speech.session_unavailable")?
            .sessions
            .get(id)
            .cloned()
            .ok_or_else(|| "speech.session_closed".into())
    }
    pub(crate) fn append(&self, id: &str, pcm: Vec<u8>) -> Result<(), String> {
        self.get(id)?.append_pcm(pcm)
    }
    pub(crate) fn finish(&self, id: &str) -> Result<(), String> {
        self.get(id)?.finish_input()
    }
    pub(crate) fn events(&self, id: &str) -> Result<Vec<RealtimeAsrEvent>, String> {
        self.get(id)?.drain_events()
    }
    pub(crate) fn cancel(&self, id: &str) -> Result<(), String> {
        let session = self
            .0
            .lock()
            .map_err(|_| "speech.session_unavailable")?
            .sessions
            .remove(id);
        if let Some(session) = session {
            session.cancel()?;
            session.wait_closed()?;
        }
        Ok(())
    }
    pub(crate) fn close(&self) {
        let sessions = {
            let mut state = self.0.lock().unwrap_or_else(|p| p.into_inner());
            state.closed = true;
            std::mem::take(&mut state.sessions)
        };
        // Signal all sockets before joining any actor. No map mutex spans IO.
        for session in sessions.values() {
            let _ = session.cancel();
        }
        for session in sessions.values() {
            let _ = session.wait_closed();
        }
    }
}
impl Drop for DictationSessions {
    fn drop(&mut self) {
        self.close();
    }
}
