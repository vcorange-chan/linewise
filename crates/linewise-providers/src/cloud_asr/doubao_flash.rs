//! Direct recording-file HTTP upload. This transport never paces audio in real
//! time and never falls back to the historical streaming-file adapter.
//! Successful response bytes are returned intact for save-before-decode.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::{
    future::{select, Either},
    stream,
};
use linewise_media::process::ProcessControl;
use std::{io, sync::Arc};

const RESOURCE: &str = "volc.bigasr.auc_turbo";
pub(super) const MAX_FILE_BYTES: u64 = 100_000_000;
pub(super) const MAX_DURATION_MS: u64 = 7_200_000;
// A multiple of three: interior chunks do not introduce base64 padding.
const RAW_CHUNK_BYTES: usize = 48 * 1024;
type UploadProgress = Arc<dyn Fn(u64, u64) + Send + Sync>;

pub(super) fn send_file(
    config: &CloudAsrConfig,
    secret: Secret,
    input: &AudioRequest,
    task: &str,
    control: &ProcessControl,
) -> Result<Vec<u8>, ProviderFailure> {
    send_file_with_progress(config, secret, input, task, control, None)
}

/// Progress counts original audio bytes handed to the HTTP body, not server
/// acknowledgements or recognized words. It never enters request identity.
pub(super) fn send_file_with_progress(
    config: &CloudAsrConfig,
    secret: Secret,
    input: &AudioRequest,
    task: &str,
    control: &ProcessControl,
    progress: Option<UploadProgress>,
) -> Result<Vec<u8>, ProviderFailure> {
    let upload = verified_upload(input, control)?;
    let (prefix, suffix) = envelope(upload.format, &input.language, &config.model)?;
    let length = prefix.len() as u64 + upload.length.div_ceil(3) * 4 + suffix.len() as u64;
    if control.is_cancelled() {
        return Err(ProviderError::Cancelled.into());
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| before_send("asr.transport_unavailable"))?;
    let result = runtime.block_on(async {
        let client = reqwest::Client::builder()
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_millis(config.timeout_ms.min(30_000)))
            .timeout(Duration::from_millis(config.timeout_ms))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|_| before_send("asr.transport_unavailable"))?;
        let total = upload.length;
        let body = stream::unfold(
            UploadBody {
                prefix: Some(prefix),
                suffix: Some(suffix),
                file: upload.file,
                left: total,
                ended_with_error: false,
                total,
                control: control.clone(),
                progress,
            },
            |mut state| async move {
                if state.ended_with_error {
                    return None;
                }
                if state.control.is_cancelled() {
                    state.ended_with_error = true;
                    return Some((Err(io::Error::from(io::ErrorKind::Interrupted)), state));
                }
                if let Some(prefix) = state.prefix.take() {
                    notify(&state.progress, 0, state.total);
                    return Some((Ok(prefix), state));
                }
                if state.left > 0 {
                    let count = state.left.min(RAW_CHUNK_BYTES as u64) as usize;
                    let mut raw = vec![0; count];
                    if let Err(error) = state.file.read_exact(&mut raw) {
                        state.ended_with_error = true;
                        state.left = 0;
                        state.suffix = None;
                        return Some((Err(error), state));
                    }
                    state.left -= count as u64;
                    let encoded = STANDARD.encode(raw).into_bytes();
                    notify(&state.progress, state.total - state.left, state.total);
                    return Some((Ok(encoded), state));
                }
                state.suffix.take().map(|suffix| (Ok(suffix), state))
            },
        );
        let request = client
            .post(&config.endpoint)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::CONTENT_LENGTH, length)
            .header("X-Api-Key", secret.expose())
            .header("X-Api-Resource-Id", RESOURCE)
            .header("X-Api-Request-Id", task)
            .header("X-Api-Sequence", "-1")
            .body(reqwest::Body::wrap_stream(body))
            .build()
            .map_err(|_| invalid("asr.invalid_credential_or_request"))?;
        // The left future is polled first: if complete response bytes are
        // already available, a simultaneous stop must not discard them.
        let operation = Box::pin(async move {
            let mut response = client.execute(request).await.map_err(|error| {
                if error.is_connect() {
                    before_send("asr.connection_failed")
                } else {
                    ambiguous(task)
                }
            })?;
            let status = response.status().as_u16();
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
                .map(|seconds| seconds.saturating_mul(1000));
            let headers = ErrorResponseHeaders::capture(|name| {
                response.headers().get(name).and_then(|v| v.to_str().ok())
            });
            let mut raw = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| ambiguous(task))? {
                if raw.len() as u64 + chunk.len() as u64 > MAX_RESPONSE_BYTES {
                    return Err(ambiguous(task).into());
                }
                raw.extend_from_slice(&chunk);
            }
            if !(200..300).contains(&status)
                || headers.reports_failure()
                || headers.status_code.as_deref() != Some("20000000")
            {
                let detail = extract_error_with_headers(status, &raw, &headers, &[secret.expose()]);
                let error = classify_http_failure(status, &raw, &detail, retry_after, task, false);
                return Err(ProviderFailure {
                    error,
                    details: Some(Box::new(detail)),
                });
            }
            Ok(raw)
        });
        let cancelled = Box::pin(async {
            loop {
                if control.is_cancelled() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        match select(operation, cancelled).await {
            Either::Left((result, pending_cancel)) => {
                drop(pending_cancel);
                result
            }
            Either::Right(((), pending_request)) => {
                // Drop the actual request/body future, not just its waiter.
                drop(pending_request);
                Err(ambiguous(task).into())
            }
        }
    });
    // Joins the current-thread runtime's IO lifetime before claiming exit.
    // There is no detached upload thread or background request after return.
    drop(runtime);
    result
}

fn notify(progress: &Option<UploadProgress>, sent: u64, total: u64) {
    if let Some(progress) = progress {
        // Observability must not alter provider dispatch or destroy its raw.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| progress(sent, total)));
    }
}

struct VerifiedUpload {
    file: File,
    length: u64,
    format: &'static str,
}
struct UploadBody {
    prefix: Option<Vec<u8>>,
    suffix: Option<Vec<u8>>,
    file: File,
    left: u64,
    ended_with_error: bool,
    total: u64,
    control: ProcessControl,
    progress: Option<UploadProgress>,
}

fn verified_upload(
    input: &AudioRequest,
    control: &ProcessControl,
) -> Result<VerifiedUpload, ProviderError> {
    if control.is_cancelled() {
        return Err(ProviderError::Cancelled);
    }
    let mut file = File::open(&input.audio_path).map_err(|_| invalid("asr.audio_unavailable"))?;
    let length = file
        .metadata()
        .map_err(|_| invalid("asr.audio_unavailable"))?
        .len();
    if length == 0 || length > MAX_FILE_BYTES {
        return Err(invalid("asr.file_exceeds_upload_limit"));
    }
    let extension = Path::new(&input.audio_path)
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let format = match extension.as_str() {
        "wav" => {
            inspect_pcm_duration(&mut file, control)?;
            "wav"
        }
        "mp3" | "ogg" => {
            let mut signature = [0; 4];
            file.read_exact(&mut signature)
                .map_err(|_| invalid("asr.unsupported_audio_format"))?;
            match extension.as_str() {
                "mp3"
                    if &signature[..3] == b"ID3"
                        || signature[0] == 0xff && signature[1] & 0xe0 == 0xe0 =>
                {
                    "mp3"
                }
                "ogg" if &signature == b"OggS" => "ogg",
                _ => return Err(invalid("asr.unsupported_audio_format")),
            }
        }
        _ => return Err(invalid("asr.unsupported_audio_format")),
    };
    // MP3/OGG duration is already bound by the outer verified-media plan.
    // This adapter does not spawn ffprobe or infer duration from byte length.
    file.seek(SeekFrom::Start(0))
        .map_err(|_| invalid("asr.audio_unavailable"))?;
    let mut hash = Sha256::new();
    let mut buffer = [0; RAW_CHUNK_BYTES];
    let mut count = 0u64;
    loop {
        if control.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        let size = file
            .read(&mut buffer)
            .map_err(|_| invalid("asr.audio_unavailable"))?;
        if size == 0 {
            break;
        }
        count += size as u64;
        if count > length {
            return Err(invalid("asr.source_changed"));
        }
        hash.update(&buffer[..size]);
    }
    if count != length || format!("{:x}", hash.finalize()) != input.source_hash.to_ascii_lowercase()
    {
        return Err(invalid("asr.source_changed"));
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|_| invalid("asr.audio_unavailable"))?;
    Ok(VerifiedUpload {
        file,
        length,
        format,
    })
}

fn inspect_pcm_duration(file: &mut File, control: &ProcessControl) -> Result<(), ProviderError> {
    let bad = || invalid("asr.requires_pcm16_wav_supported_rate");
    let length = file.metadata().map_err(|_| bad())?.len();
    let mut header = [0; 12];
    file.read_exact(&mut header).map_err(|_| bad())?;
    if &header[..4] != b"RIFF"
        || &header[8..] != b"WAVE"
        || u64::from(u32::from_le_bytes(
            header[4..8].try_into().map_err(|_| bad())?,
        )) + 8
            != length
    {
        return Err(bad());
    }
    let mut format = None;
    let mut data = None;
    while file.stream_position().map_err(|_| bad())?.saturating_add(8) <= length {
        if control.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        let mut header = [0; 8];
        file.read_exact(&mut header).map_err(|_| bad())?;
        let bytes = u64::from(u32::from_le_bytes(
            header[4..].try_into().map_err(|_| bad())?,
        ));
        let offset = file.stream_position().map_err(|_| bad())?;
        let end = offset
            .checked_add(bytes)
            .filter(|end| *end <= length)
            .ok_or_else(bad)?;
        if &header[..4] == b"fmt " {
            if bytes < 16 || format.is_some() {
                return Err(bad());
            }
            let mut fmt = [0; 16];
            file.read_exact(&mut fmt).map_err(|_| bad())?;
            let encoding = u16::from_le_bytes([fmt[0], fmt[1]]);
            let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
            let rate = u32::from_le_bytes(fmt[4..8].try_into().map_err(|_| bad())?);
            let byte_rate = u32::from_le_bytes(fmt[8..12].try_into().map_err(|_| bad())?);
            let block = u16::from_le_bytes([fmt[12], fmt[13]]);
            let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
            if encoding != 1
                || bits != 16
                || !matches!(channels, 1 | 2)
                || !(8000..=192000).contains(&rate)
                || block != channels * 2
                || byte_rate != rate * u32::from(block)
            {
                return Err(bad());
            }
            format = Some((rate, block));
        } else if &header[..4] == b"data" && data.replace(bytes).is_some() {
            return Err(bad());
        }
        file.seek(SeekFrom::Start(end + bytes % 2))
            .map_err(|_| bad())?;
    }
    let (rate, block) = format.ok_or_else(bad)?;
    let bytes = data.ok_or_else(bad)?;
    if bytes == 0 || bytes % u64::from(block) != 0 {
        return Err(bad());
    }
    if (bytes / u64::from(block)).saturating_mul(1000) > u64::from(rate) * MAX_DURATION_MS {
        return Err(invalid("asr.file_exceeds_duration_limit"));
    }
    Ok(())
}

fn envelope(
    format: &str,
    language: &str,
    model: &str,
) -> Result<(Vec<u8>, Vec<u8>), ProviderError> {
    let language = match language {
        "en" => "en-US",
        "zh" => "zh-CN",
        "ja" => "ja-JP",
        "id" => "id-ID",
        "es" => "es-MX",
        "pt" => "pt-BR",
        "de" => "de-DE",
        "fr" => "fr-FR",
        "ko" => "ko-KR",
        "fil" => "fil-PH",
        "ms" => "ms-MY",
        "th" => "th-TH",
        "ar" => "ar-SA",
        "it" => "it-IT",
        "bn" => "bn-BD",
        "el" => "el-GR",
        "nl" => "nl-NL",
        "ru" => "ru-RU",
        "tr" => "tr-TR",
        "vi" => "vi-VN",
        "pl" => "pl-PL",
        "ro" => "ro-RO",
        "ne" => "ne-NP",
        "uk" => "uk-UA",
        "yue" => "yue-CN",
        other => other,
    };
    let mut prefix = br#"{"user":{"uid":"linewise-client"},"audio":{"format":"#.to_vec();
    prefix.extend(serde_json::to_vec(format).map_err(|_| invalid("asr.invalid_request"))?);
    prefix.extend(br#","language":"#);
    prefix.extend(serde_json::to_vec(language).map_err(|_| invalid("asr.invalid_request"))?);
    prefix.extend(br#","data":""#);
    let mut suffix = br#""},"request":"#.to_vec();
    suffix.extend(serde_json::to_vec(&serde_json::json!({"model_name":model,"show_utterances":true,"enable_itn":true,"enable_punc":true})).map_err(|_| invalid("asr.invalid_request"))?);
    suffix.push(b'}');
    Ok((prefix, suffix))
}

#[cfg(test)]
#[path = "../../tests/support/doubao_flash_http.rs"]
mod tests;
