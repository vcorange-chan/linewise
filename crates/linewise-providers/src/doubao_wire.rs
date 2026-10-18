//! Shared v3 Doubao frame codec for live microphone and paced file input.
use flate2::read::GzDecoder;
use std::io::Read;

pub(crate) fn frame(kind: u8, flags: u8, json: bool, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x11, kind << 4 | flags, u8::from(json) << 4, 0];
    bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}
pub(crate) struct Response<'a> {
    pub(crate) terminal: bool,
    pub(crate) error_code: Option<u32>,
    pub(crate) compression: u8,
    pub(crate) payload: &'a [u8],
}
pub(crate) fn response(raw: &[u8], max_bytes: usize) -> Result<Response<'_>, String> {
    if raw.len() < 8 || raw.len() > max_bytes || raw[0] >> 4 != 1 {
        return Err("asr.invalid_response".into());
    }
    let header = usize::from(raw[0] & 15) * 4;
    let kind = raw[1] >> 4;
    let flags = raw[1] & 15;
    let compression = raw[2] & 15;
    if header < 4 || header > raw.len() || compression > 1 || flags > 3 || !matches!(kind, 9 | 15) {
        return Err("asr.invalid_response".into());
    }
    let mut offset = header;
    let error_code = if kind == 15 {
        let code = raw.get(offset..offset + 4).ok_or("asr.invalid_response")?;
        offset += 4;
        Some(u32::from_be_bytes(
            code.try_into().map_err(|_| "asr.invalid_response")?,
        ))
    } else {
        if flags & 1 != 0 {
            offset += 4;
        }
        None
    };
    let size = raw.get(offset..offset + 4).ok_or("asr.invalid_response")?;
    let size = u32::from_be_bytes(size.try_into().map_err(|_| "asr.invalid_response")?) as usize;
    offset += 4;
    if size != raw.len().saturating_sub(offset) {
        return Err("asr.invalid_response".into());
    }
    Ok(Response {
        terminal: flags & 2 != 0 || kind == 15,
        error_code,
        compression,
        payload: &raw[offset..],
    })
}

pub(crate) fn payload(frame: &Response<'_>, max_bytes: usize) -> Result<Vec<u8>, String> {
    let output = if frame.compression == 1 {
        let mut output = Vec::new();
        GzDecoder::new(frame.payload)
            .take(max_bytes as u64 + 1)
            .read_to_end(&mut output)
            .map_err(|_| "asr.invalid_response")?;
        output
    } else {
        frame.payload.to_vec()
    };
    if output.len() > max_bytes {
        return Err("asr.response_too_large".into());
    }
    Ok(output)
}
