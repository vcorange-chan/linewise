//! Typed business push and incremental polling read the same session EventLog.
//! The legacy Echo stream is a transport health probe, not business progress.

use crate::frb_generated::StreamSink;
pub use linewise_app::contract::{AppEvent as WorkspaceEvent, Event as WorkspaceEventKind};
pub use linewise_core::processed_text_batch::{
    SourceUnitRange, TailCoverageRecovery, TailRecoveryReason,
};
pub use linewise_core::Stage as ProcessingStage;

#[flutter_rust_bridge::frb(mirror(WorkspaceEvent))]
pub struct _WorkspaceEventMirror {
    pub seq: u64,
    pub event: WorkspaceEventKind,
}

#[flutter_rust_bridge::frb(mirror(WorkspaceEventKind))]
pub enum _WorkspaceEventKindMirror {
    ImportStarted,
    TaskStageChanged {
        stage: ProcessingStage,
        percent: u8,
    },
    MaterialReady {
        material_id: String,
    },
    TextTailDeferred {
        request_fingerprint: String,
        coverage: TailCoverageRecovery,
    },
}

#[flutter_rust_bridge::frb(mirror(TailCoverageRecovery))]
pub struct _TailCoverageRecoveryMirror {
    pub source_binding: String,
    pub verified_units: usize,
    pub total_units: usize,
    pub model_pending_tail: Option<SourceUnitRange>,
    pub source_complete: bool,
    pub reason: TailRecoveryReason,
}

#[flutter_rust_bridge::frb(mirror(TailRecoveryReason))]
pub enum _TailRecoveryReasonMirror {
    MissingTail,
    ShortDeclaredTail,
    UnfinishedEofSuffix,
}

#[flutter_rust_bridge::frb(mirror(SourceUnitRange))]
pub struct _SourceUnitRangeMirror {
    pub start: usize,
    pub end: usize,
}

#[flutter_rust_bridge::frb(mirror(ProcessingStage))]
pub enum _ProcessingStageMirror {
    Asr,
    Segment,
    Refill,
    Resegment,
    Rewrite,
    Mute,
    Translate,
    Export,
}

/// Subscribe after opening a workspace. Backlog and live events retain their
/// original sequence. Empty idle batches only detect a closed Dart receiver;
/// they carry no event, progress or new sequence. Closing/replacing the session
/// closes this stream instead of attaching it to the next session.
pub fn subscribe_workspace_events(
    after_seq: u64,
    sink: StreamSink<Vec<WorkspaceEvent>>,
) -> anyhow::Result<()> {
    let log = crate::bootstrap::workspace_event_log()?;
    std::thread::spawn(move || {
        let mut sequence = after_seq;
        loop {
            let batch = log.wait_since(sequence, std::time::Duration::from_secs(1));
            let next = batch.last().map(|event| event.seq).unwrap_or(sequence);
            let sent = crate::bootstrap::with_current_event_log(&log, || sink.add(batch));
            if !matches!(sent, Some(Ok(()))) {
                break;
            }
            sequence = next;
        }
    });
    Ok(())
}
