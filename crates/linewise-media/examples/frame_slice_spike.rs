//! Isolated driver: no production media module or default playback wiring.
use linewise_media::{checksum, process, wav, MediaError, Result};
#[path = "../src/frame_slice.rs"]
mod frame_slice;
use frame_slice::{AudioLayer, FrameRange, FrameSliceReport};
use std::path::Path;
fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let control = process::ProcessControl::default();
    if args.len() == 5 && args[1] == "verify" {
        let report: FrameSliceReport = serde_json::from_slice(&std::fs::read(&args[4])?)?;
        frame_slice::verify(Path::new(&args[2]), Path::new(&args[3]), &report, &control)?;
        println!("{{\"verified\":true}}");
        return Ok(());
    }
    if args.len() != 8 || !matches!(args[1].as_str(), "slice" | "slice-ms") {
        return Err("usage: frame_slice_spike slice|slice-ms source.wav clip.wav start end raw|clean source-sha256; or verify source.wav clip.wav report.json".into());
    }
    let source = Path::new(&args[2]);
    let start = args[4].parse()?;
    let end = args[5].parse()?;
    let range = if args[1] == "slice-ms" {
        FrameRange::from_ms(start, end, wav::inspect(source)?.sample_rate_hz)?
    } else {
        FrameRange {
            start_frame: start,
            end_frame: end,
        }
    };
    let layer = match args[6].as_str() {
        "raw" => AudioLayer::Raw,
        "clean" => AudioLayer::Clean,
        _ => return Err("layer must be raw or clean".into()),
    };
    let report = frame_slice::slice(
        source,
        Path::new(&args[3]),
        range,
        layer,
        &args[7],
        &control,
    )?;
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}
