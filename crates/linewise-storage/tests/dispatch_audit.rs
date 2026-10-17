use linewise_core::{
    cachekey::content_hash,
    dispatch_audit::{DispatchAuditEntry, DispatchAuditEvent, NotSentProof},
    execution::Checkpoint,
    DispatchStep,
};
use linewise_storage::SqliteStores;

#[test]
fn dispatch_audit_is_append_only_and_cannot_invent_response_proof() {
    let stores = SqliteStores::memory().unwrap();
    let journal = &stores.checkpoints;
    let hash = content_hash(b"request");
    let mut cp = Checkpoint {
        task_id: "t".into(),
        request_hash: hash.clone(),
        step: DispatchStep::Dispatched,
        response_hash: None,
    };
    journal.save(&cp).unwrap();
    cp.step = DispatchStep::Sent;
    journal.save(&cp).unwrap();
    let make = |attempt, event| DispatchAuditEntry {
        task_id: "t".into(),
        request_hash: hash.clone(),
        attempt,
        event,
    };
    let intent = make(1, DispatchAuditEvent::Intent);
    journal.append_dispatch_audit(&intent).unwrap();
    assert!(journal.append_dispatch_audit(&intent).is_err()); // 意图不幂等回写，不能放行两个并发sender。
    assert!(journal
        .append_dispatch_audit(&make(
            1,
            DispatchAuditEvent::ResponsePersisted {
                response_hash: content_hash(b"fake")
            }
        ))
        .is_err());
    assert_eq!(journal.dispatch_audit("t").unwrap(), vec![intent]);
    journal
        .append_dispatch_audit(&make(
            1,
            DispatchAuditEvent::NotSent {
                proof: NotSentProof::TransportBeforeSend,
            },
        ))
        .unwrap();
    assert!(journal
        .append_dispatch_audit(&make(1, DispatchAuditEvent::Ambiguous))
        .is_err());
    journal
        .append_dispatch_audit(&make(2, DispatchAuditEvent::Intent))
        .unwrap();
    cp.step = DispatchStep::ResponsePersisted;
    cp.response_hash = Some(content_hash(b"actual"));
    journal.save_response(&cp, b"actual").unwrap();
    assert!(journal
        .append_dispatch_audit(&make(
            2,
            DispatchAuditEvent::NotSent {
                proof: NotSentProof::InvalidInput
            }
        ))
        .is_err());
    journal
        .append_dispatch_audit(&make(
            2,
            DispatchAuditEvent::ResponsePersisted {
                response_hash: content_hash(b"actual"),
            },
        ))
        .unwrap();
    assert_eq!(journal.dispatch_audit("t").unwrap().len(), 4);
}
