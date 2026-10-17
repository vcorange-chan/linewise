//! Platform smoke driver for the shared renderer. Mute plans are supplied by the test.
use linewise_media::{process::ProcessControl, wav::PcmWavRenderer};
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 4 {
        return Err("usage: render_pcm source.wav target.wav mute-plan.json".into());
    }
    let spans = serde_json::from_slice(&std::fs::read(&args[3])?)?;
    let report = PcmWavRenderer::render(
        Path::new(&args[1]),
        Path::new(&args[2]),
        &spans,
        30,
        &ProcessControl::default(),
    )?;
    println!(
        "{}",
        serde_json::json!({
            "sample_rate_hz": report.contract.sample_rate_hz,
            "source_pcm_samples": report.contract.source_pcm_samples,
            "rendered_pcm_samples": report.contract.rendered_pcm_samples,
            "channels": report.channels,
            "verified_zero_frames": report.verified_zero_frames,
            "file_sha256": report.file_sha256,
        })
    );
    Ok(())
}
