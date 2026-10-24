//! Post-save syntax compatibility only; never repair JSON or reserialize it.
pub(super) fn unwrap_single_json_fence(content: &[u8]) -> Result<Vec<u8>, String> {
    if serde_json::from_slice::<serde_json::Value>(content).is_ok() {
        return Ok(content.to_vec());
    }
    let text = std::str::from_utf8(content).map_err(|_| "saved JSON content is not UTF-8")?;
    let framed = text.trim_matches([' ', '\t', '\r', '\n']);
    let rest = framed
        .strip_prefix("```json\r\n")
        .or_else(|| framed.strip_prefix("```json\n"))
        .ok_or("saved content is neither JSON nor a complete single JSON fence")?;
    let body = rest
        .strip_suffix("\r\n```")
        .or_else(|| rest.strip_suffix("\n```"))
        .ok_or("saved JSON fence is incomplete or has trailing content")?;
    // Parsing the entire body rejects multiple frames, trailing prose, broken
    // JSON and multiple JSON values. Quoted backticks remain ordinary data.
    serde_json::from_str::<serde_json::Value>(body)
        .map_err(|_| "saved fenced content is not one complete JSON value")?;
    Ok(body.as_bytes().to_vec())
}
