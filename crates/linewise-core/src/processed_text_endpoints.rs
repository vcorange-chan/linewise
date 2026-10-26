//! V7 wire decoding only. Original response bytes and V6 decoding stay unchanged.
use super::*;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EndpointResponse {
    schema_version: u32,
    source_binding: String,
    sentences: Vec<Value>,
    pending_tail: bool,
}

/// Derive starts from strictly increasing half-open ends, never sort or clip
/// model commands. An unusable endpoint has no reliable local boundary: reject it.
pub fn decode_endpoint_text_response(
    plan: &ReferencedTextPlan,
    value: Value,
    source_complete: bool,
    binding: &str,
) -> Result<ReferencedTextBatchResponse, String> {
    let wire: EndpointResponse =
        serde_json::from_value(value).map_err(|_| "invalid V7 endpoint response schema")?;
    if wire.schema_version != 2
        || binding.is_empty()
        || wire.source_binding != binding
        || plan.units.is_empty()
    {
        return Err("invalid or differently bound V7 endpoint response".into());
    }
    let mut cursor = 0;
    let mut sentences = Vec::with_capacity(wire.sentences.len());
    for value in wire.sentences {
        let mut object = value
            .as_object()
            .cloned()
            .ok_or("V7 sentence must be an object")?;
        let end = object
            .remove("source_end")
            .and_then(|v| v.as_u64())
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("V7 source_end must be an unsigned integer")?;
        if end <= cursor || end > plan.units.len() || object.contains_key("source_range") {
            return Err(
                "V7 source_end is non-increasing, outside source or has a redundant range".into(),
            );
        }
        object.insert("source_range".into(), json!({"start":cursor,"end":end}));
        let sentence: ProcessedTextSentence = serde_json::from_value(Value::Object(object))
            .map_err(|_| "invalid V7 sentence fields")?;
        sentences.push(sentence);
        cursor = end;
    }
    let pending_tail = if wire.pending_tail {
        if source_complete || cursor >= plan.units.len() {
            return Err("V7 pending tail requires a nonempty non-EOF suffix".into());
        }
        Some(SourceUnitRange {
            start: cursor,
            end: plan.units.len(),
        })
    } else {
        if cursor != plan.units.len() {
            return Err("V7 complete response leaves unclaimed source".into());
        }
        None
    };
    Ok(ReferencedTextBatchResponse {
        schema_version: 1,
        source_binding: wire.source_binding,
        sentences,
        pending_tail,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plan() -> ReferencedTextPlan {
        ReferencedTextPlan::from_source_plan(&SourceTextPlan::from_text("Alpha beta. Gamma delta."))
    }
    fn row(plan: &ReferencedTextPlan, start: usize, end: usize) -> Value {
        json!({"source_end":end,"processed_text":plan.span(SourceUnitRange{start,end}).unwrap().source_text,"deleted_ranges":[],"translation":"matching MT"})
    }
    #[test]
    fn endpoint_v7_derives_only_contiguous_ranges_and_keeps_deletions_and_mt() {
        let p = plan();
        let n = p.units.len();
        let value = json!({"schema_version":2,"source_binding":"bound","sentences":[row(&p,0,2),row(&p,2,n)],"pending_tail":false});
        let r = decode_endpoint_text_response(&p, value.clone(), true, "bound").unwrap();
        assert_eq!(r.schema_version, 1);
        assert_eq!(
            r.sentences[1].source_range,
            SourceUnitRange { start: 2, end: n }
        );
        assert_eq!(r.sentences[0].translation.as_deref(), Some("matching MT"));
        assert_eq!(value["schema_version"], 2);
        assert!(value["sentences"][0].get("source_range").is_none());
        assert!(validate_referenced_text_response(&p, &r, true, "zh", "bound", "en").is_ok());
    }
    #[test]
    fn endpoint_v7_tail_bool_has_strict_complete_and_non_eof_meaning() {
        let p = plan();
        let value = json!({"schema_version":2,"source_binding":"bound","sentences":[row(&p,0,2)],"pending_tail":true});
        let r = decode_endpoint_text_response(&p, value.clone(), false, "bound").unwrap();
        assert_eq!(
            r.pending_tail,
            Some(SourceUnitRange {
                start: 2,
                end: p.units.len()
            })
        );
        assert!(decode_endpoint_text_response(&p, value.clone(), true, "bound").is_err());
        let mut wrong = value;
        wrong["pending_tail"] = json!(false);
        assert!(decode_endpoint_text_response(&p, wrong, false, "bound").is_err());
    }
    #[test]
    fn endpoint_v7_request_pair_is_versioned_without_changing_v6_binding_or_serialization() {
        let p = plan();
        let parent = "parent";
        let request = ReferencedTextBatchRequest {
            operation: TextBatchOperation::ProcessReferencedTextBatchV1,
            recipe: BatchTextRecipe::ReferencedProcessedTextV6,
            schema_version: 1,
            language: "en".into(),
            target_language: "zh".into(),
            window: SourceTextWindow {
                parent_request_hash: parent.into(),
                source_complete: true,
                budget_recipe: None,
            },
            context_before: vec![],
            context_after: vec![],
            source_binding: p.source_binding(parent),
            source_units: p.units.clone(),
        };
        let old = serde_json::to_vec(&request).unwrap();
        assert!(request.validate(old.len()).is_ok());
        let mut v7 = request.clone();
        v7.recipe = BatchTextRecipe::EndpointProcessedTextV7;
        v7.schema_version = 2;
        assert!(v7.validate(serde_json::to_vec(&v7).unwrap().len()).is_ok());
        assert_ne!(serde_json::to_vec(&v7).unwrap(), old);
        assert_eq!(request.source_binding, v7.source_binding);
        v7.schema_version = 1;
        assert!(v7.validate(old.len()).is_err());
        let mut old_bad = request.clone();
        old_bad.schema_version = 2;
        assert!(old_bad.validate(old.len()).is_err());
        assert_eq!(serde_json::to_vec(&request).unwrap(), old);
    }
    #[test]
    fn endpoint_v7_rejects_bad_ends_schema_binding_and_redundant_ranges() {
        let p = plan();
        let base = json!({"schema_version":2,"source_binding":"bound","sentences":[row(&p,0,2),row(&p,2,p.units.len())],"pending_tail":false});
        for end in [
            json!(0),
            json!(1),
            json!(2),
            json!(999),
            json!(-1),
            json!(2.5),
            json!("4"),
        ] {
            let mut v = base.clone();
            v["sentences"][1]["source_end"] = end;
            assert!(decode_endpoint_text_response(&p, v, true, "bound").is_err());
        }
        for field in ["source_range", "start"] {
            let mut v = base.clone();
            v["sentences"][0][field] = json!({"start":0,"end":2});
            assert!(decode_endpoint_text_response(&p, v, true, "bound").is_err());
        }
        let mut old = base.clone();
        old["schema_version"] = json!(1);
        assert!(decode_endpoint_text_response(&p, old, true, "bound").is_err());
        assert!(decode_endpoint_text_response(&p, base, true, "another-binding").is_err());
    }
}
