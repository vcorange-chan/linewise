//! spike S2 · 默认轨+回退链（brainstorm 五期合流版 spike#2）。
//!
//! 运行：`cargo run -p linewise-core --example spike_s2_track_fallback`
//!
//! 模拟音轨选择链：默认轨 → 缺失 → 回退链（偏好语言序）→ 降级标记，
//! 以 GetCapabilities 语义（装配时注入的纯数据能力对象）+ mock 轨道清单
//! 驱动 [`select_track`] 纯函数，验证：
//!
//! 1. 回退决策是纯函数：同输入两次调用结果相等，serde JSON 往返稳定；
//! 2. 决策表：六个场景的 选择/途经/降级标记/事件序列 全部命中预期；
//! 3. 每步有事件语义：非首选路径（缺失/回退/降级/无轨）必发类型化事件。
//!
//! 任一判据 FAIL → 退出码非零。

use linewise_core::Subtitle;
use serde::{Deserialize, Serialize};

/// mock 轨道清单行（音轨；字幕载荷复用 core `Subtitle` DTO）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct MockTrack {
    id: String,
    lang: String,
    is_default: bool,
    /// 该轨携带的字幕（core DTO；选择链将其原样透传，serde 往返稳定）。
    subtitle: Option<Subtitle>,
}

/// GetCapabilities 语义的最小投影：装配时注入的纯数据，无环境读取。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Capabilities {
    /// 偏好语言链（BCP-47，按优先序）。
    preferred_langs: Vec<String>,
    /// 链穷尽后是否允许降级到任意轨。
    fallback_to_any: bool,
}

/// 选择链每步的类型化事件（snake_case JSON，golden 候选形态）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SelectionEvent {
    DefaultTrackSelected {
        track_id: String,
        lang: String,
    },
    DefaultTrackMissing {
        default_lang: Option<String>,
        wanted: Vec<String>,
    },
    FallbackChainAdvanced {
        to_lang: String,
        track_id: String,
    },
    DegradedMarkerSet {
        track_id: String,
        reason: String,
    },
    NoTrackAvailable,
}

/// 选择结果：选中轨（或无）+ 降级标记 + 事件序列。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Selection {
    chosen: Option<MockTrack>,
    degraded: bool,
    events: Vec<SelectionEvent>,
}

impl Selection {
    /// 事件 kind 序列（决策表断言用）。
    fn event_kinds(&self) -> Vec<String> {
        self.events
            .iter()
            .map(|e| {
                serde_json::to_value(e).unwrap()["kind"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect()
    }
}

/// 音轨选择链纯函数：默认轨 → 缺失 → 回退链 → 降级标记 → 无轨。
///
/// 决策只依赖入参（清单+能力），无 IO/时钟/全局态；同输入必同输出。
fn select_track(manifest: &[MockTrack], caps: &Capabilities) -> Selection {
    let mut events = Vec::new();

    // 步骤1 默认轨：存在 default 标记轨，且其语言属偏好链（链空视为可用）。
    if let Some(default) = manifest.iter().find(|t| t.is_default) {
        let usable =
            caps.preferred_langs.is_empty() || caps.preferred_langs.contains(&default.lang);
        if usable {
            events.push(SelectionEvent::DefaultTrackSelected {
                track_id: default.id.clone(),
                lang: default.lang.clone(),
            });
            return Selection {
                chosen: Some(default.clone()),
                degraded: false,
                events,
            };
        }
        events.push(SelectionEvent::DefaultTrackMissing {
            default_lang: Some(default.lang.clone()),
            wanted: caps.preferred_langs.clone(),
        });
    } else {
        events.push(SelectionEvent::DefaultTrackMissing {
            default_lang: None,
            wanted: caps.preferred_langs.clone(),
        });
    }

    // 步骤2 回退链：按偏好语言序取第一条存在的轨（仍属偏好语，不算降级）。
    for lang in &caps.preferred_langs {
        if let Some(track) = manifest.iter().find(|t| &t.lang == lang) {
            events.push(SelectionEvent::FallbackChainAdvanced {
                to_lang: lang.clone(),
                track_id: track.id.clone(),
            });
            return Selection {
                chosen: Some(track.clone()),
                degraded: false,
                events,
            };
        }
    }

    // 步骤3 降级标记：能力允许时取任意轨（id 字典序，确定性），打降级标记。
    if caps.fallback_to_any {
        if let Some(track) = manifest.iter().min_by(|a, b| a.id.cmp(&b.id)) {
            events.push(SelectionEvent::DegradedMarkerSet {
                track_id: track.id.clone(),
                reason: format!("preferred chain {:?} exhausted", caps.preferred_langs),
            });
            return Selection {
                chosen: Some(track.clone()),
                degraded: true,
                events,
            };
        }
    }

    // 步骤4 无轨可用。
    events.push(SelectionEvent::NoTrackAvailable);
    Selection {
        chosen: None,
        degraded: true,
        events,
    }
}

struct Scenario {
    name: &'static str,
    manifest: Vec<MockTrack>,
    caps: Capabilities,
    expect_track: Option<&'static str>,
    expect_degraded: bool,
    expect_events: Vec<&'static str>,
}

fn track(id: &str, lang: &str, is_default: bool, cue_count: usize) -> MockTrack {
    // 字幕载荷：core Subtitle DTO（cue_count 条空 cue，语言同轨）。
    let subtitle = (cue_count > 0).then(|| Subtitle {
        cues: (1..=cue_count as u64)
            .map(|i| linewise_core::SubtitleCue {
                end_estimated: false,
                id: i,
                start_ms: i * 1_000,
                end_ms: i * 1_000 + 900,
                text: format!("cue {i}"),
                words: Vec::new(),
            })
            .collect(),
        lang: lang.to_string(),
    });
    MockTrack {
        id: id.to_string(),
        lang: lang.to_string(),
        is_default,
        subtitle,
    }
}

fn caps(langs: &[&str], any: bool) -> Capabilities {
    Capabilities {
        preferred_langs: langs.iter().map(|s| s.to_string()).collect(),
        fallback_to_any: any,
    }
}

fn main() {
    let scenarios = vec![
        Scenario {
            name: "默认轨=首选语",
            manifest: vec![track("t1", "en", true, 3), track("t2", "ja", false, 2)],
            caps: caps(&["en", "ja"], true),
            expect_track: Some("t1"),
            expect_degraded: false,
            expect_events: vec!["default_track_selected"],
        },
        Scenario {
            name: "默认轨缺失→回退链",
            manifest: vec![track("t1", "ja", false, 2), track("t2", "en", false, 3)],
            caps: caps(&["en", "ja"], true),
            expect_track: Some("t2"),
            expect_degraded: false,
            expect_events: vec!["default_track_missing", "fallback_chain_advanced"],
        },
        Scenario {
            name: "默认轨语言越链",
            manifest: vec![track("t1", "ko", true, 2), track("t2", "en", false, 3)],
            caps: caps(&["en", "ja"], true),
            expect_track: Some("t2"),
            expect_degraded: false,
            expect_events: vec!["default_track_missing", "fallback_chain_advanced"],
        },
        Scenario {
            name: "链穷尽→降级标记",
            manifest: vec![track("t1", "fr", false, 1)],
            caps: caps(&["en", "ja"], true),
            expect_track: Some("t1"),
            expect_degraded: true,
            expect_events: vec!["default_track_missing", "degraded_marker_set"],
        },
        Scenario {
            name: "能力关闭降级",
            manifest: vec![track("t1", "fr", false, 1)],
            caps: caps(&["en"], false),
            expect_track: None,
            expect_degraded: true,
            expect_events: vec!["default_track_missing", "no_track_available"],
        },
        Scenario {
            name: "空清单",
            manifest: vec![],
            caps: caps(&["en"], true),
            expect_track: None,
            expect_degraded: true,
            expect_events: vec!["default_track_missing", "no_track_available"],
        },
    ];

    println!("== S2 默认轨+回退链 决策表 ==\n");
    let header_events = "事件序列";
    println!(
        "{:<22}{:<26}{:<10}{:<10}{}",
        "场景", "决策(轨/途经)", "降级", "命中", header_events
    );
    println!("{}", "-".repeat(110));

    let mut table_ok = true;
    let mut purity_ok = true;
    let mut event_semantics_ok = true;

    for s in &scenarios {
        let sel = select_track(&s.manifest, &s.caps);

        // 判据1 纯函数：二次调用相等 + serde 往返稳定
        let sel2 = select_track(&s.manifest, &s.caps);
        let roundtrip: Selection =
            serde_json::from_str(&serde_json::to_string(&sel).unwrap()).unwrap();
        purity_ok &= sel == sel2 && sel == roundtrip;

        // 判据2 决策表命中
        let got_track = sel.chosen.as_ref().map(|t| t.id.as_str());
        let expect_kinds: Vec<&str> = s.expect_events.clone();
        let got_kinds = sel.event_kinds();
        let hit = got_track == s.expect_track
            && sel.degraded == s.expect_degraded
            && got_kinds == expect_kinds;
        table_ok &= hit;

        // 判据3 每步有事件语义：非 primary 决策（非 default_track_selected）必有事件
        let via = if got_kinds.first().map(String::as_str) == Some("default_track_selected") {
            "默认轨"
        } else if got_kinds.iter().any(|k| k == "fallback_chain_advanced") {
            "回退链"
        } else if sel.chosen.is_some() {
            "降级"
        } else {
            "无轨"
        };
        if via != "默认轨" && sel.events.is_empty() {
            event_semantics_ok = false;
        }

        println!(
            "{:<22}{:<26}{:<10}{:<10}{}",
            s.name,
            format!(
                "{}/{} cues={}",
                got_track.unwrap_or("NONE"),
                via,
                sel.chosen
                    .as_ref()
                    .and_then(|t| t.subtitle.as_ref())
                    .map(|sub| sub.cues.len())
                    .unwrap_or(0)
            ),
            sel.degraded,
            hit,
            got_kinds.join(" → ")
        );
    }

    // 复用 core DTO 的佐证：所有场景清单都内嵌 Subtitle 载荷并随决策透传/序列化。

    println!("\n== S2 退出判据 ==");
    let verdicts = [
        (
            "回退决策为纯函数（同输入同输出 + serde 往返稳定）",
            purity_ok,
        ),
        ("决策表 6 场景全部命中（选择/途经/降级/事件序列）", table_ok),
        (
            "每步有事件语义（非首选路径必发类型化事件）",
            event_semantics_ok,
        ),
    ];
    let all = verdicts.iter().all(|(_, ok)| *ok);
    for (name, ok) in &verdicts {
        println!("  [{}] {}", if *ok { "PASS" } else { "FAIL" }, name);
    }
    if !all {
        std::process::exit(1);
    }
    println!("\nS2 OVERALL: PASS");
}
