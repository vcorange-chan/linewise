//! Removing the caller's course. Local storage deletes owned data; a future
//! hosted implementation may detach an association without deleting shared content.
use crate::{
    cachekey::content_hash,
    execution::valid_request_id,
    processing_queue::{JobCleanupFile, JobPurgePlan},
};
use serde::{Deserialize, Serialize};

pub const REMOVAL_RECIPE: &str = "remove-my-course-local-v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveMyCourseRequest {
    pub request_id: String,
    pub material_id: String,
    pub now_ms: i64,
}
impl RemoveMyCourseRequest {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !valid_request_id(&self.request_id)
            || self.material_id.is_empty()
            || self.material_id.len() > 1024
            || self.material_id.chars().any(char::is_control)
            || !(0..=253_402_214_400_000).contains(&self.now_ms)
        {
            return Err("invalid remove-course request");
        }
        Ok(())
    }
    pub fn fingerprint(&self) -> Result<String, &'static str> {
        self.validate()?;
        serde_json::to_vec(&(REMOVAL_RECIPE, self))
            .map(|bytes| content_hash(&bytes))
            .map_err(|_| "invalid remove-course encoding")
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CourseRemovalJob {
    pub request_id: String,
    pub revision: u64,
}
/// Trusted composition-root inputs, never accepted as public JSON assertions.
/// Related jobs come from typed commands; roots come from known app-owned paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CourseRemovalMutation {
    pub request: RemoveMyCourseRequest,
    pub related_jobs: Vec<CourseRemovalJob>,
    pub owned_files: Vec<JobCleanupFile>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CourseRemovalEffect {
    DeletedLocal,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseRemovalReceipt {
    pub request: RemoveMyCourseRequest,
    pub effect: CourseRemovalEffect,
    pub retained_shared_evidence: bool,
    pub retained_unowned_files: u64,
    /// Exact retired command UUIDs let every shell remove stale local outboxes.
    pub retired_request_ids: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseRemovalOutcome {
    pub receipt: CourseRemovalReceipt,
    pub cleanup: JobPurgePlan,
    /// A replay describes an earlier deletion; it must not touch a later import.
    pub replayed: bool,
}
#[cfg(test)]
mod tests {
    use super::*;
    fn request() -> RemoveMyCourseRequest {
        RemoveMyCourseRequest {
            request_id: "019a0000-0000-7000-8000-000000009001".into(),
            material_id: "legacy-course-id".into(),
            now_ms: 123,
        }
    }
    #[test]
    fn request_identity_includes_course_uuid_and_clock_without_requiring_hashed_legacy_ids() {
        let first = request();
        assert!(first.validate().is_ok());
        let expected=content_hash(br#"["remove-my-course-local-v1",{"request_id":"019a0000-0000-7000-8000-000000009001","material_id":"legacy-course-id","now_ms":123}]"#);
        assert_eq!(first.fingerprint().unwrap(), expected);
        for changed in [
            RemoveMyCourseRequest {
                request_id: "019a0000-0000-7000-8000-000000009002".into(),
                ..first.clone()
            },
            RemoveMyCourseRequest {
                material_id: "other-course".into(),
                ..first.clone()
            },
            RemoveMyCourseRequest {
                now_ms: 124,
                ..first.clone()
            },
        ] {
            assert_ne!(first.fingerprint(), changed.fingerprint());
        }
    }
    #[test]
    fn malformed_public_requests_are_rejected_without_inventing_a_course_identity() {
        let first = request();
        for changed in [
            RemoveMyCourseRequest {
                request_id: "not-uuid".into(),
                ..first.clone()
            },
            RemoveMyCourseRequest {
                material_id: "".into(),
                ..first.clone()
            },
            RemoveMyCourseRequest {
                material_id: "bad\ncourse".into(),
                ..first.clone()
            },
            RemoveMyCourseRequest {
                now_ms: -1,
                ..first.clone()
            },
        ] {
            assert!(changed.fingerprint().is_err());
        }
        let mut json = serde_json::to_value(first).unwrap();
        json["delete_server_content"] = true.into();
        assert!(serde_json::from_value::<RemoveMyCourseRequest>(json).is_err());
    }
}
