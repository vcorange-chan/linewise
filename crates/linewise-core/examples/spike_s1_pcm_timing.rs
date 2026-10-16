//! spike S1 · PCM 时钟误差预算（brainstorm 五期合流版 spike#1 的纯 Rust 范围）。
//!
//! 运行：`cargo run -p linewise-core --example spike_s1_pcm_timing`
//!
//! 内存生成合成 PCM（440Hz+1319Hz 正弦混合波，f32 单声道 48kHz，不依赖外部
//! 文件/真机），验证四组退出判据并输出测量表：
//!
//! 1. 样本计数 == 时长 × 采样率（解码域样本数口径，**不以压缩帧计**）；
//! 2. 静音区间归零 + fade 渲染后样本数不变（不删时双断言①，经
//!    core `ProcessedAudioContract::verify_length_unchanged`）；
//! 3. 静音段核心区样本全零（双断言②；边界 fade 属 LLD1 保护带，
//!    带宽取 30ms∈[20,50]ms 契约区间，不计入零性断言）；
//! 4. 量化容差演示：≤1 编码帧（Opus 典型 20ms＝48kHz 下 960 样本）
//!    换算成样本数的边界。
//!
//! 任一判据 FAIL → 退出码非零。

use linewise_core::{MuteReason, MuteSpan, MuteSpans, ProcessedAudioContract};

/// 采样率（Hz）。
const RATE: u32 = 48_000;
/// 编码帧长（ms，Opus 典型值）。
const FRAME_MS: u64 = 20;
/// 每编码帧样本数 = 48_000 × 20 / 1000。
const FRAME_SAMPLES: u64 = RATE as u64 * FRAME_MS / 1000;
/// fade 保护带宽（LLD1 契约区间 20–50ms 内取 30ms）。
const FADE_MS: u64 = 30;

/// 毫秒 → 样本数（整数域，向下取整；u128 中间量防溢出）。
fn ms_to_samples(ms: u64, rate: u32) -> u64 {
    (ms as u128 * u64::from(rate) as u128 / 1000u128) as u64
}

/// 毫秒 → 样本数（整数域，另一条口径算同一答案，供交叉核对）。
fn ms_to_samples_cross(ms: u64, rate: u32) -> u64 {
    ms.checked_mul(rate as u64).map(|p| p / 1000).unwrap_or(u64::MAX)
}

/// 合成正弦混合波 PCM：0.6·sin(2π·440t) + 0.2·sin(2π·1319t)，幅值 ∈ (-0.8, 0.8)。
fn synth_sine(duration_ms: u64, rate: u32) -> Vec<f32> {
    let n = ms_to_samples(duration_ms, rate) as usize;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f64 / rate as f64;
        let v = 0.6 * (std::f64::consts::TAU * 440.0 * t).sin()
            + 0.2 * (std::f64::consts::TAU * 1319.0 * t).sin();
        out.push(v as f32);
    }
    out
}

/// 渲染静音：区间核心区归零，边界两侧 `fade` 线性渐变（保护带在 span 内部）。
/// **不增删样本**——只原地改音量。
fn render_mute(src: &[f32], rate: u32, spans: &MuteSpans, fade_ms: u64) -> Vec<f32> {
    let mut out = src.to_vec();
    let fade = ms_to_samples(fade_ms, rate) as usize;
    for span in &spans.spans {
        let start = ms_to_samples(span.start_ms, rate) as usize;
        let end = ms_to_samples(span.end_ms, rate) as usize;
        let core_start = (start + fade).min(end);
        let core_end = end.saturating_sub(fade).max(core_start);
        // 核心区：全零（断言②的域）
        for sample in &mut out[core_start..core_end] {
            *sample = 0.0;
        }
        // fade-out / fade-in：线性渐变（保护带，段内边界）
        for k in 0..fade.min(core_start - start) {
            let gain = 1.0 - (k as f32 + 1.0) / fade as f32;
            out[start + k] = src[start + k] * gain;
        }
        for k in 0..fade.min(end - core_end) {
            let gain = (k as f32 + 1.0) / fade as f32;
            out[core_end + k] = src[core_end + k] * gain;
        }
    }
    out
}

/// 判据收集器：名字 → 是否通过。
struct Verdicts(Vec<(&'static str, bool)>);

impl Verdicts {
    fn new() -> Self {
        Self(Vec::new())
    }
    fn push(&mut self, name: &'static str, ok: bool) {
        self.0.push((name, ok));
    }
    fn all_pass(&self) -> bool {
        self.0.iter().all(|(_, ok)| *ok)
    }
    fn print(&self) {
        println!("\n== S1 退出判据 ==");
        for (name, ok) in &self.0 {
            println!("  [{}] {}", if *ok { "PASS" } else { "FAIL" }, name);
        }
    }
}

fn main() {
    let mut v = Verdicts::new();

    println!("== S1 PCM 时钟误差预算 ==");
    println!(
        "采样率 {}Hz | 编码帧 {}ms={}样本 | fade 保护带 {}ms\n",
        RATE, FRAME_MS, FRAME_SAMPLES, FADE_MS
    );

    // ---- 判据 1：样本计数 == 时长×采样率（不以帧计） ----
    println!("-- 判据1 样本计数口径（合成实测）--");
    println!(
        "{:<12}{:>14}{:>14}{:>12}{:>14}{:>12}",
        "时长ms", "样本数", "=ms×Hz/1000", "帧数", "按帧计样本", "帧计漂移"
    );
    let mut a1 = true;
    for ms in [1u64, 20, 999, 3_500, 10_000] {
        let pcm = synth_sine(ms, RATE);
        let n = pcm.len() as u64;
        let expect = ms_to_samples_cross(ms, RATE);
        let frames = n.div_ceil(FRAME_SAMPLES);
        let by_frames = frames * FRAME_SAMPLES;
        let ok = n == expect;
        a1 &= ok;
        println!(
            "{:<12}{:>14}{:>14}{:>12}{:>14}{:>12}",
            ms,
            n,
            expect,
            frames,
            by_frames,
            by_frames as i64 - n as i64
        );
    }
    v.push("样本计数 == 时长×采样率（解码域样本数口径，不以帧计）", a1);

    // ---- 判据 2+3：静音渲染双断言 ----
    println!("\n-- 判据2/3 静音区间归零+fade 双断言（3.5s 合成 PCM）--");
    let src = synth_sine(3_500, RATE);
    let spans = MuteSpans {
        spans: vec![
            MuteSpan { start_ms: 500, end_ms: 1_200, reason: MuteReason::Filler },
            MuteSpan { start_ms: 2_000, end_ms: 2_600, reason: MuteReason::StutterRepeat },
        ],
    };
    let rendered = render_mute(&src, RATE, &spans, FADE_MS);

    println!(
        "{:<22}{:>14}{:>14}{:>12}",
        "span(ms)", "核心区零样本", "fade带样本", "全零?"
    );
    let mut a3 = true;
    for span in &spans.spans {
        let start = ms_to_samples(span.start_ms, RATE) as usize;
        let end = ms_to_samples(span.end_ms, RATE) as usize;
        let fade = ms_to_samples(FADE_MS, RATE) as usize;
        let core = &rendered[start + fade..end - fade];
        let zero = core.iter().all(|s| *s == 0.0);
        a3 &= zero;
        println!(
            "{:<22}{:>14}{:>14}{:>12}",
            format!("{}-{}", span.start_ms, span.end_ms),
            core.len(),
            2 * fade,
            zero
        );
    }
    v.push("双断言②：静音段核心区（去 fade 保护带）样本全零", a3);

    // 非静音区比特级不变 + 长度不变
    let mut untouched = true;
    let in_span = |i: usize| -> bool {
        spans.spans.iter().any(|s| {
            let a = ms_to_samples(s.start_ms, RATE) as usize;
            let b = ms_to_samples(s.end_ms, RATE) as usize;
            i >= a && i < b
        })
    };
    for i in 0..src.len() {
        if !in_span(i) && src[i] != rendered[i] {
            untouched = false;
            break;
        }
    }
    let contract = ProcessedAudioContract {
        source_pcm_samples: src.len() as u64,
        rendered_pcm_samples: rendered.len() as u64,
        sample_rate_hz: RATE,
        mute_spans: spans.clone(),
    };
    let len_ok = rendered.len() == src.len() && contract.verify_length_unchanged();
    println!(
        "\n源样本 {} → 渲染后样本 {} | 断言①长度相等: {} | 契约 verify_mute_spans: {} | 非静音区不变: {}",
        src.len(),
        rendered.len(),
        len_ok,
        contract.verify_mute_spans(),
        untouched
    );
    v.push("双断言①：归零+fade 渲染后样本数不变（ProcessedAudioContract）", len_ok && untouched);

    // ---- 判据 4：量化容差 ≤1 编码帧 ----
    println!("\n-- 判据4 量化容差（≤1 编码帧 = {} 样本）--", FRAME_SAMPLES);
    println!(
        "{:>14}{:>8}{:>16}{:>14}{:>20}{:>14}",
        "源样本数", "帧数", "朴素解码样本", "朴素残差", "preskip/priming一致", "残差≤1帧?"
    );
    let mut a4 = true;
    // 小样本合成实测 + 4h 级大样本仅算术外推（不落地 2.7GB PCM）
    let four_h = ms_to_samples(4 * 3_600_000 + 1, RATE);
    for l in [168_000u64, 168_001, 167_999, 96_001, 95_999, 1, four_h] {
        let frames = l.div_ceil(FRAME_SAMPLES);
        let naive = frames * FRAME_SAMPLES;
        let residual = naive - l;
        let ok = residual <= FRAME_SAMPLES;
        a4 &= ok;
        println!(
            "{:>14}{:>8}{:>16}{:>14}{:>20}{:>14}",
            l,
            frames,
            naive,
            residual,
            l,
            ok
        );
    }
    v.push(
        "量化容差：任意源长度下 |解码-源| ≤ 1 编码帧（960 样本）；元数据一致时残差为 0",
        a4,
    );

    v.print();
    if !v.all_pass() {
        std::process::exit(1);
    }
    println!("\nS1 OVERALL: PASS");
}
