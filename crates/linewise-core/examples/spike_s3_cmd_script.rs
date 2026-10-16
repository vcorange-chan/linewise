//! spike S3 · Command·Event JSON 操作脚本驱动器（headless 验收公式的最小前身）。
//!
//! 运行（默认内置脚本）：
//! `cargo run -p linewise-core --example spike_s3_cmd_script`
//! 运行（外部脚本文件）：
//! `cargo run -p linewise-core --example spike_s3_cmd_script -- path/to/script.json`
//!
//! 脚本文件（JSON）= 命令序列 + 每步期望事件断言，其中音轨载荷直接复用
//! core DTO（`Subtitle`/`SubtitleCue`/`WordSpan`，serde 反序列化进引擎）。
//! 驱动流程：脚本 → mock 引擎 → 实际事件序列 vs 期望序列逐条 diff。
//!
//! 退出判据：
//! 1. 默认脚本（含 back/回退边界、双 pause、越界 seek、raw↔cleaned 换轨、
//!    未加载即操作等负例）diff == 0；
//! 2. 负向对照：对脚本做一处变异（删一条期望事件）后 diff > 0——
//!    证明驱动器真能捕获漂移，而不是恒过。
//!
//! 任一判据 FAIL → 退出码非零。

use linewise_core::Subtitle;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const DEFAULT_SCRIPT: &str = include_str!("spike_s3_script.json");

/// 播放轨模式（脚本命令入参；snake_case JSON）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TrackMode {
    Raw,
    Cleaned,
}

/// 脚本命令（内部 tag `kind`；最小命令目录）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Command {
    LoadTrack { track: TrackMode },
    PlayFrom { cue_index: usize },
    Seek { to_ms: u64 },
    Pause { at_ms: u64 },
    NextCue,
    Back,
}

/// 引擎事件（内部 tag `kind`；期望断言按此 JSON 形态书写）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Event {
    TrackLoaded { mode: TrackMode, lang: String, cue_count: usize },
    PlaybackStarted { cue_id: u64, at_ms: u64 },
    CueEntered { cue_id: u64, start_ms: u64, end_ms: u64 },
    CueAdvanced { from_index: usize, to_index: usize, cue_id: u64, at_ms: u64 },
    BackApplied { from_index: usize, to_index: usize },
    Seeked { from_ms: u64, to_ms: u64 },
    PlaybackPaused { at_ms: u64, cue_index: usize },
    CommandRejected { code: String, detail: String },
}

/// 脚本文件形态：轨清单（core DTO）+ 步骤（命令+期望事件）。
#[derive(Debug, Deserialize)]
struct Script {
    name: String,
    #[serde(default)]
    tracks: HashMap<TrackMode, Subtitle>,
    steps: Vec<Step>,
}

#[derive(Debug, Deserialize)]
struct Step {
    command: Command,
    #[serde(default)]
    expect: Vec<serde_json::Value>,
}

/// mock 精听引擎：纯内存、确定性；音轨载荷为 core `Subtitle` DTO。
/// 状态分两层：`loaded`（已加载轨）与 `current`（cue 定位，播放后才有）。
struct Engine {
    tracks: HashMap<TrackMode, Subtitle>,
    loaded: Option<TrackMode>,
    current: Option<(usize, u64)>, // (cue 下标, at_ms)
    playing: bool,
}

impl Engine {
    fn new(script: &Script) -> Self {
        Self { tracks: script.tracks.clone(), loaded: None, current: None, playing: false }
    }

    fn reject(code: &str, detail: &str) -> Vec<Event> {
        vec![Event::CommandRejected { code: code.to_string(), detail: detail.to_string() }]
    }

    fn handle(&mut self, cmd: Command) -> Vec<Event> {
        match cmd {
            Command::LoadTrack { track } => {
                let Some(sub) = self.tracks.get(&track) else {
                    return Self::reject("LW-S3-UNKNOWN-TRACK", "track not in script");
                };
                let event = Event::TrackLoaded {
                    mode: track,
                    lang: sub.lang.clone(),
                    cue_count: sub.cues.len(),
                };
                self.loaded = Some(track);
                self.current = None;
                self.playing = false;
                vec![event]
            }
            Command::PlayFrom { cue_index } => {
                let Some(mode) = self.loaded else {
                    return Self::reject("LW-S3-NO-TRACK", "no track loaded");
                };
                let sub = &self.tracks[&mode];
                let Some(cue) = sub.cues.get(cue_index) else {
                    return Self::reject("LW-S3-OUT-OF-RANGE", "cue_index out of range");
                };
                let started = Event::PlaybackStarted { cue_id: cue.id, at_ms: cue.start_ms };
                let entered = Event::CueEntered {
                    cue_id: cue.id,
                    start_ms: cue.start_ms,
                    end_ms: cue.end_ms,
                };
                self.current = Some((cue_index, cue.start_ms));
                self.playing = true;
                vec![started, entered]
            }
            Command::Seek { to_ms } => {
                let Some(mode) = self.loaded else {
                    return Self::reject("LW-S3-NO-TRACK", "no track loaded");
                };
                let sub = &self.tracks[&mode];
                let last_end = sub.cues.last().map(|c| c.end_ms).unwrap_or(0);
                if to_ms > last_end {
                    return Self::reject("LW-S3-OUT-OF-RANGE", "seek out of range");
                }
                let from_ms = self.current.as_ref().map(|(_, at)| *at).unwrap_or(0);
                // cue 定位：第一条 end > to_ms 的 cue（间隙归属后继 cue）
                let idx = sub.cues.iter().position(|c| c.end_ms > to_ms).unwrap_or(0);
                self.current = Some((idx, to_ms));
                vec![Event::Seeked { from_ms, to_ms }]
            }
            Command::Pause { at_ms } => {
                if !self.playing {
                    return Self::reject("LW-S3-NOT-PLAYING", "not playing");
                }
                let cue_index = self.current.as_ref().map(|(i, _)| *i).unwrap_or(0);
                self.playing = false;
                if let Some(current) = self.current.as_mut() {
                    current.1 = at_ms;
                }
                vec![Event::PlaybackPaused { at_ms, cue_index }]
            }
            Command::NextCue => {
                let Some(mode) = self.loaded else {
                    return Self::reject("LW-S3-NO-TRACK", "no track loaded");
                };
                let Some((idx, _)) = self.current else {
                    return Self::reject("LW-S3-NO-POSITION", "no cue position");
                };
                let sub = &self.tracks[&mode];
                let to = idx + 1;
                let Some(cue) = sub.cues.get(to) else {
                    return Self::reject("LW-S3-AT-END", "already at last cue");
                };
                self.current = Some((to, cue.start_ms));
                vec![Event::CueAdvanced {
                    from_index: idx,
                    to_index: to,
                    cue_id: cue.id,
                    at_ms: cue.start_ms,
                }]
            }
            Command::Back => {
                let Some(mode) = self.loaded else {
                    return Self::reject("LW-S3-NO-TRACK", "no track loaded");
                };
                let Some((idx, at_ms)) = self.current else {
                    return Self::reject("LW-S3-NO-POSITION", "no cue position");
                };
                // 回退用例：上一 cue 起点；已在首 cue 则回本 cue 起点（边界）
                let to = idx.saturating_sub(1);
                let cue_start = self.tracks[&mode].cues[to].start_ms;
                self.current = Some((to, cue_start));
                vec![
                    Event::BackApplied { from_index: idx, to_index: to },
                    Event::Seeked { from_ms: at_ms, to_ms: cue_start },
                ]
            }
        }
    }
}

/// 驱动脚本：执行全部步骤，返回 (每步命中表, 总 diff 数)。
fn drive(script: &Script) -> (Vec<(usize, String, bool, String)>, usize) {
    let mut engine = Engine::new(script);
    let mut report = Vec::new();
    let mut diff_total = 0;
    for (i, step) in script.steps.iter().enumerate() {
        let events = engine.handle(step.command.clone());
        let actual: Vec<serde_json::Value> =
            events.iter().map(|e| serde_json::to_value(e).unwrap()).collect();
        let cmd_name = serde_json::to_value(&step.command).unwrap()["kind"]
            .as_str()
            .unwrap()
            .to_string();
        let same_len = actual.len() == step.expect.len();
        let mut diffs = Vec::new();
        if !same_len {
            diffs.push(format!(
                "事件数 期望={} 实际={}",
                step.expect.len(),
                actual.len()
            ));
        }
        for (pos, (exp, act)) in step.expect.iter().zip(actual.iter()).enumerate() {
            if exp != act {
                diffs.push(format!(
                    "事件[{pos}] 期望 {exp} 实际 {act}"
                ));
            }
        }
        diff_total += diffs.len() + usize::from(!same_len);
        let note = if diffs.is_empty() {
            String::new()
        } else {
            diffs.join("; ")
        };
        report.push((i + 1, cmd_name, diffs.is_empty(), note));
    }
    (report, diff_total)
}

fn main() {
    let script_text = match std::env::args().nth(1) {
        Some(path) => std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("读取脚本 {path} 失败: {e}")),
        None => DEFAULT_SCRIPT.to_string(),
    };
    let script: Script = serde_json::from_str(&script_text).expect("脚本反序列化");

    println!("== S3 Command·Event 脚本驱动 ==\n脚本: {}", script.name);
    println!(
        "轨清单: {}（core Subtitle DTO: {}）\n",
        script
            .tracks
            .iter()
            .map(|(m, s)| format!(
                "{:?} lang={} cues={}",
                m,
                s.lang,
                s.cues.len()
            ))
            .collect::<Vec<_>>()
            .join(", "),
        script
            .tracks
            .values()
            .map(|s| s.cues.iter().map(|c| c.words.len()).sum::<usize>())
            .sum::<usize>()
    );

    let header_diff = "差异";
    println!("{:<6}{:<16}{:<8}{}", "#", "命令", "命中", header_diff);
    println!("{}", "-".repeat(88));
    let (report, diff_total) = drive(&script);
    for (idx, cmd, ok, note) in &report {
        println!(
            "{:<6}{:<16}{:<8}{}",
            idx,
            cmd,
            if *ok { "OK" } else { "DIFF" },
            note
        );
    }
    println!("\n事件序列 diff = {}", diff_total);
    let c1 = diff_total == 0;

    // 负向对照：删去某步一条期望事件 → 必须被驱动器捕获（diff > 0）
    let mut mutated = serde_json::from_str::<Script>(&script_text).unwrap();
    let victim = mutated
        .steps
        .iter_mut()
        .enumerate()
        .rev()
        .find(|(_, s)| !s.expect.is_empty())
        .map(|(_, s)| s)
        .unwrap();
    let removed = victim.expect.pop().unwrap();
    let (_, mutated_diff) = drive(&mutated);
    let c2 = mutated_diff > 0;
    println!(
        "负向对照：删去期望事件 {} → diff = {}（{}）",
        serde_json::to_string(&removed).unwrap(),
        mutated_diff,
        if c2 { "漂移被捕获" } else { "未捕获！" }
    );

    println!("\n== S3 退出判据 ==");
    let verdicts = [
        ("默认脚本全步骤事件序列 diff == 0（含 back/回退、负例与换轨用例）", c1),
        ("负向对照：单事件变异即 diff > 0（驱动器可捕获漂移）", c2),
    ];
    let all = verdicts.iter().all(|(_, ok)| *ok);
    for (name, ok) in &verdicts {
        println!("  [{}] {}", if *ok { "PASS" } else { "FAIL" }, name);
    }
    if !all {
        std::process::exit(1);
    }
    println!("\nS3 OVERALL: PASS");
}
