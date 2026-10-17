//! 字幕解析（SRT/VTT/ASS/LRC/TXT）＋编码探测（04-业务逻辑 §0 素材录入；
//! 06-技术架构 §2.2 L1 职责「parse」）。
//!
//! 流水线：`字节 → [`decode_bytes`] → 文本 → [`parse_cues`] → cue 序列 →
//! [`crate::linearize::linearize`] → [`crate::validate::validate_subtitle`]`。
//!
//! 职责边界（解析不改写数据，清洗归 linearize/validate）：
//! - **非法时间码整块跳过**：秒 >59、小数空/含非数字/超 3 位等规范外
//!   形状一律拒绝（不钳制、不进位、不静默清零——钳制/清零是发生在
//!   linearize/validate 可见域之外的静默改写）；分/小时不设上限，按字段
//!   字面取值（VTT `mm:ss` 分钟可多位、LRC 歌曲可超 59 分钟）。时间码
//!   口径单源：SRT/VTT/ASS/LRC 共用 [`parse_timecode`]。start > end 的
//!   倒挂区间原样透传，由 linearize 按 04 §1「空区间去除」处置；
//! - **空 cue 丢弃**：文本（剥离格式标签后）为空白的 cue 不产出；
//! - **重叠/乱序 cue 保留原序**：按文件序输出，排序与去重叠归
//!   [`crate::linearize::linearize`]。
//!
//! 编码探测（BOM → UTF-16 LE/BE 零字节奇偶猜测 → UTF-8 验证 → lossy 兜底）
//! 零依赖实现；已知假阴：无 BOM 的 CJK 主导 UTF-16 静默乱码（三形态，
//! ADR-L1-P5／02-用户决策记录 #71，零依赖不修）；
//! GBK 等旧编码经 [`LegacyCharset`] trait 由装配层注入（ADR-L1-P4，
//! 02-用户决策记录 #70：core 不引编码表重依赖）。
//!
//! TXT 无时间轴：整段单 cue（start=end=0、无 words），即
//! [`crate::subtitle::TrackAlignment::None`]（未对齐）语义——供划句工序
//! 消费后由 forced alignment 反填时间轴（04 §0「TXT 无时间轴」：成功 →
//! `TrackAlignment::Word`、失败 → `Degraded` 降级阅读稿并明确提示，
//! 07 验收 #22），**不进 linearize**（空区间会被去除），也不猜测任何时间。

use crate::subtitle::SubtitleCue;
use serde::{Deserialize, Serialize};

#[path = "webvtt_entities.rs"]
mod webvtt_entities;

/// 探测结果编码名：UTF-8（BOM 已剥离）。
pub const ENC_UTF_8: &str = "UTF-8";
/// 探测结果编码名：UTF-16 小端（BOM 剥离或零字节奇偶猜测）。
pub const ENC_UTF_16LE: &str = "UTF-16LE";
/// 探测结果编码名：UTF-16 大端（BOM 剥离或零字节奇偶猜测）。
pub const ENC_UTF_16BE: &str = "UTF-16BE";

/// 字幕格式（02-用户决策记录 #10：SRT/VTT/ASS/LRC/TXT；PGS 位图不支持）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleFormat {
    /// SubRip：序号 + `hh:mm:ss,mmm --> hh:mm:ss,mmm` + 文本块。
    Srt,
    /// WebVTT：`WEBVTT` 头 + `hh:mm:ss.mmm --> hh:mm:ss.mmm`（小时可省），
    /// cue id 可选，NOTE/STYLE/REGION 块忽略。
    Vtt,
    /// Advanced SubStation Alpha：`[Events]` 的 Dialogue 行，
    /// 时间码 `h:mm:ss.cc`（厘秒），`{\...}` 覆盖标签剥离。
    Ass,
    /// LRC 歌词：`[mm:ss.xx]` 行标签，元数据标签忽略，多时间戳行展开。
    Lrc,
    /// 纯文本：无时间码，整段单 cue（不猜时间，见模块文档）。
    Txt,
}

/// 旧编码（如 GBK）解码挂点（ADR-L1-P4，02-用户决策记录 #70）。
///
/// core 零编码表依赖，探测链不含 GBK；需要 GBK 支持的装配层实现本 trait
/// 注入 [`decode_bytes_with`]。实现方须自行判断字节流是否属于该编码
/// （GBK 字节面覆盖极广，实现应在解码失败或产出不合理时返回 `None`，
/// 让探测继续走 lossy 兜底，避免把坏 UTF-8 静默转成乱码）。
pub trait LegacyCharset {
    /// 编码名（探测结果回执，如 `"GBK"`）。
    fn name(&self) -> &'static str;
    /// 尝试解码：`None`＝字节流不属于该编码，探测链继续。
    fn decode(&self, bytes: &[u8]) -> Option<String>;
}

/// 编码探测＋解码（无旧编码挂点）。
///
/// 探测顺序：UTF-8/UTF-16 BOM → UTF-16 LE/BE 零字节奇偶猜测 → UTF-8
/// 严格验证 → **UTF-8 lossy 兜底**（坏字节替换 U+FFFD，永不失败——
/// 脏输入容错，与 [`parse_cues`] 同一原则）。猜测先于验证：无 BOM 的
/// 拉丁文本 UTF-16 含 NUL 字节、字节面是合法 UTF-8，顺序反了会把整轨
/// 解成带 NUL 的乱文本（猜测门槛见 [`guess_utf16`]）。
pub fn decode_bytes(bytes: &[u8]) -> (String, &'static str) {
    decode_bytes_with(bytes, &[])
}

/// 编码探测＋解码（带旧编码挂点，挂点按序在 UTF-16 猜测与 UTF-8 验证
/// 均未命中后尝试）。
///
/// 已知假阴（ADR-L1-P5／02-用户决策记录 #71，零依赖接受、风险登记
/// 10-R5）：无 BOM 的 CJK 主导 UTF-16 两个字节位均非零、奇偶猜测不认，
/// 按链序落到 UTF-8 严格验证——低字节恰为合法 ASCII（CJK BMP 常见）时
/// 会**验证成功**产出无信号乱码（非 lossy 兜底）；同族变体：零字节过阈
/// 但端别判反（错端乱码）、字节面非法 UTF-8 时落挂点/lossy（U+FFFD）。
/// 注意挂点排在 UTF-8 严格验证之后——恰好合法 UTF-8 的旧编码字节流
/// 同样到不了挂点（挂点先后属装配层设计题，core 契约 #70 不动）。
pub fn decode_bytes_with(bytes: &[u8], legacy: &[&dyn LegacyCharset]) -> (String, &'static str) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        // UTF-8 BOM：剥离后仍走 lossy（BOM 之后也可能有坏字节）
        return (String::from_utf8_lossy(&bytes[3..]).into_owned(), ENC_UTF_8);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return (decode_utf16(&bytes[2..], true), ENC_UTF_16LE);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return (decode_utf16(&bytes[2..], false), ENC_UTF_16BE);
    }
    if let Some(little_endian) = guess_utf16(bytes) {
        let name = if little_endian {
            ENC_UTF_16LE
        } else {
            ENC_UTF_16BE
        };
        return (decode_utf16(bytes, little_endian), name);
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return (s.to_string(), ENC_UTF_8);
    }
    for decoder in legacy {
        if let Some(text) = decoder.decode(bytes) {
            return (text, decoder.name());
        }
    }
    (String::from_utf8_lossy(bytes).into_owned(), ENC_UTF_8)
}

/// 无 BOM 的 UTF-16 猜测：偶数长度且某一奇偶位零字节占比 ≥1/4 才认定。
///
/// 拉丁文本的 UTF-16 零字节集中在一个奇偶位（LE=奇数位、BE=偶数位）；
/// CJK 主导的 UTF-16 两个字节位都非零，与 GBK 无法零依赖区分——此时
/// 不猜（返回 `None`），探测按链序落到 UTF-8 严格验证：低字节恰为合法
/// ASCII 时会**验证成功**产出无信号乱码（而非 lossy 兜底），其余落旧
/// 编码挂点或 lossy（U+FFFD）——三种坏结局均无失败信号，已知假阴
/// （ADR-L1-P5／02-用户决策记录 #71，零依赖不修）。
fn guess_utf16(bytes: &[u8]) -> Option<bool> {
    if bytes.len() < 2 || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let zeros_odd = bytes.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
    let zeros_even = bytes.iter().step_by(2).filter(|&&b| b == 0).count();
    let threshold = bytes.len() / 4;
    if zeros_odd > zeros_even && zeros_odd >= threshold {
        Some(true)
    } else if zeros_even > zeros_odd && zeros_even >= threshold {
        Some(false)
    } else {
        None
    }
}

/// UTF-16 → String（孤立代理替换 U+FFFD；尾部奇数字节丢弃——lossy 容错）。
fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        })
        .collect();
    std::char::decode_utf16(units)
        .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// 解析指定格式的字幕文本 → cue 序列（id 按 0,1,2… 顺序分配）。
///
/// 输入须为已解码文本（BOM 已由 [`decode_bytes`] 剥离）。容错原则见
/// 模块文档：非法时间码块跳过、空 cue 丢弃、重叠/乱序保留原序。
pub fn parse_cues(format: SubtitleFormat, text: &str) -> Vec<SubtitleCue> {
    match format {
        SubtitleFormat::Srt => parse_srt(text),
        SubtitleFormat::Vtt => parse_vtt(text),
        SubtitleFormat::Ass => parse_ass(text),
        SubtitleFormat::Lrc => parse_lrc(text),
        SubtitleFormat::Txt => parse_txt(text),
    }
}

/// (start_ms, end_ms, text) → cue 序列，id 按输出顺序分配。
fn to_cues(items: Vec<(u64, u64, String)>) -> Vec<SubtitleCue> {
    items
        .into_iter()
        .enumerate()
        .map(|(id, (start_ms, end_ms, text))| SubtitleCue {
            end_estimated: false,
            id: id as u64,
            start_ms,
            end_ms,
            text,
            words: Vec::new(),
        })
        .collect()
}

/// 按空行分块，行尾 `\r` 剥离，块内与块周围的空行不产出。
fn blocks(text: &str) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
        } else {
            current.push(line.to_string());
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// 在块内找 `-->` 时间码行，返回 (行号, start_ms, end_ms)。
/// 行内其余 token（VTT cue 设置如 `align:start`）忽略。
fn find_arrow_line(block: &[String]) -> Option<(usize, u64, u64)> {
    for (idx, line) in block.iter().enumerate() {
        if let Some((lhs, rhs)) = line.split_once("-->") {
            let start = parse_timecode(lhs)?;
            let end = rhs.split_whitespace().next().and_then(parse_timecode)?;
            return Some((idx, start, end));
        }
    }
    None
}

/// 时间码解析：`[h:]mm:ss[,|.fff]`（小时可省；小数分隔 `,` 或 `.`）。
/// 非法形状（返回 `None`，所在 cue/块跳过，不钳制、不进位、不清零）：
/// 秒 >59；小数空、含非数字或超 3 位；字段非数字或字段数不为 2–3。
/// 分/小时不设上限，按字段字面取值（VTT `mm:ss` 分钟可为多位、LRC 歌曲
/// 可超 59 分钟）。LRC 时间戳 `mm:ss.xx` 即本函数小时省略的特例——
/// SRT/VTT/ASS/LRC 共用本实现，口径单源。
/// 返回毫秒（饱和运算，防 4h 级溢出翻转）。
fn parse_timecode(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    let (int_part, frac_part) = match raw.find([',', '.']) {
        Some(dot) => (&raw[..dot], Some(&raw[dot + 1..])),
        None => (raw, None),
    };
    let fields: Vec<&str> = int_part.split(':').collect();
    if fields.len() < 2 || fields.len() > 3 {
        return None;
    }
    let mut parts = [0u64; 3]; // [h, m, s]
    for (slot, field) in parts.iter_mut().rev().zip(fields.iter().rev()) {
        *slot = field.parse::<u64>().ok()?;
    }
    if parts[2] > 59 {
        return None; // 秒域 0–59：规范外形状整块跳过，不进位不钳制
    }
    let ms = match frac_part {
        None => 0,
        Some(digits) if digits.len() <= 3 && digits.bytes().all(|b| b.is_ascii_digit()) => {
            let value: u64 = digits.parse().ok()?;
            match digits.len() {
                1 => value * 100,
                2 => value * 10,
                _ => value,
            }
        }
        Some(_) => return None, // 空／含非数字／超 3 位：非法形状
    };
    Some(
        parts[0]
            .saturating_mul(3_600_000)
            .saturating_add(parts[1].saturating_mul(60_000))
            .saturating_add(parts[2].saturating_mul(1_000))
            .saturating_add(ms),
    )
}

/// SRT：块＝可选序号行＋时间码行＋文本行。序号行忽略（ cue id 由
/// 输出顺序统一分配）；无时间码行或文本为空的块跳过。
fn parse_srt(text: &str) -> Vec<SubtitleCue> {
    let mut items = Vec::new();
    for block in blocks(text) {
        if let Some((arrow_idx, start, end)) = find_arrow_line(&block) {
            let cue_text = block[arrow_idx + 1..].join("\n");
            if !cue_text.trim().is_empty() {
                items.push((start, end, cue_text));
            }
        }
    }
    to_cues(items)
}

/// VTT：首行必须以 `WEBVTT` 开头（否则整体视为非法，返回空）；
/// NOTE/STYLE/REGION 块忽略；时间码行前的首行是 cue id（忽略），
/// 行尾 cue 设置忽略（[`find_arrow_line`] 已处理）。已知 WebVTT cue
/// 组件/字符引用投影为可见正文；原文件字节由调用方保留，不改 source hash。
fn parse_vtt(text: &str) -> Vec<SubtitleCue> {
    parse_vtt_version(text, false)
}

/// Exact pre-visible-text projection, only for resuming an already accepted
/// processing-v1 command. New imports must use parse_cues instead.
#[doc(hidden)]
pub fn parse_vtt_legacy_v1(text: &str) -> Vec<SubtitleCue> {
    parse_vtt_version(text, true)
}

fn parse_vtt_version(text: &str, legacy: bool) -> Vec<SubtitleCue> {
    let mut lines = text.lines();
    let header_ok = lines
        .next()
        .is_some_and(|first| first.trim_end_matches('\r').starts_with("WEBVTT"));
    if !header_ok {
        return Vec::new();
    }
    let mut items = Vec::new();
    let body: String = lines.collect::<Vec<&str>>().join("\n");
    for block in blocks(&body) {
        let first = block.first().map(String::as_str).unwrap_or_default();
        let ignore = if legacy {
            first.starts_with("NOTE") || first.starts_with("STYLE") || first.starts_with("REGION")
        } else {
            first == "NOTE"
                || first.starts_with("NOTE ")
                || first.starts_with("NOTE\t")
                || matches!(first, "STYLE" | "REGION")
        };
        if ignore {
            continue;
        }
        if let Some((arrow_idx, start, end)) = find_arrow_line(&block) {
            let payload = block[arrow_idx + 1..].join("\n");
            let cue_text = if legacy {
                payload
            } else {
                vtt_visible_text(&payload)
            };
            if !cue_text.trim().is_empty() {
                items.push((start, end, cue_text));
            }
        }
    }
    to_cues(items)
}

/// W3C WebVTT 2026 sections 6.4/6.5: flatten text nodes in source order.
/// Voice/language/class annotations and timestamp processing instructions are
/// not text. Ruby annotation text IS retained (DOM textContent, not the separate
/// chapter-title algorithm that excludes rt). No inferred spaces or word times.
/// This is deliberately not an HTML sanitizer: unknown/malformed <math>, HTML
/// elements and literal angle brackets remain literal. Escapes decode once,
/// so an escaped <b> is text and cannot become markup in a second pass.
fn vtt_visible_text(text: &str) -> String {
    let mut visible = String::with_capacity(text.len());
    let mut offset = 0;
    while offset < text.len() {
        let rest = &text[offset..];
        if let Some(candidate) = rest.strip_prefix('<') {
            let end = candidate.find(['>', '<', '\n', '\r']).map(|n| n + 1);
            if let Some(end) = end {
                if rest.as_bytes()[end] == b'>' {
                    if !vtt_component(&rest[1..end]) {
                        visible.push_str(&rest[..=end]);
                    }
                    offset += end + 1;
                    continue;
                }
                // Consume this entire failed candidate once, not a repeated
                // scan of the suffix for every unmatched '<'.
                visible.push_str(&rest[..end]);
                offset += end;
                continue;
            }
            visible.push_str(rest);
            break;
        }
        if let Some(reference) = rest.strip_prefix('&') {
            if let Some((bytes, codepoint)) = vtt_numeric_reference(reference) {
                visible.push(codepoint);
                offset += bytes + 1;
                continue;
            }
            let length = reference
                .bytes()
                .take(webvtt_entities::MAX_NAME_BYTES)
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b';')
                .count();
            let mut decoded = None;
            for length in (1..=length).rev() {
                if let Ok(index) = webvtt_entities::NAMED
                    .binary_search_by_key(&&reference[..length], |(name, _)| name)
                {
                    decoded = Some((length, webvtt_entities::NAMED[index].1));
                    break;
                }
            }
            if let Some((length, value)) = decoded {
                visible.push_str(value);
                offset += length + 1;
                continue;
            }
        }
        let character = rest.chars().next().unwrap();
        visible.push(character);
        offset += character.len_utf8();
    }
    visible
}

fn vtt_component(token: &str) -> bool {
    if let Some(name) = token.strip_prefix('/') {
        return matches!(name, "b" | "i" | "u" | "c" | "v" | "lang" | "ruby" | "rt");
    }
    if token.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        let fields: Vec<_> = token.split(':').collect();
        let (seconds, hours_ok) = match fields.as_slice() {
            [minutes, seconds] => (
                *seconds,
                minutes.len() == 2
                    && minutes.bytes().all(|b| b.is_ascii_digit())
                    && minutes.parse::<u8>().is_ok_and(|n| n < 60),
            ),
            [hours, minutes, seconds] => (
                *seconds,
                hours.len() >= 2
                    && hours.bytes().all(|b| b.is_ascii_digit())
                    && minutes.len() == 2
                    && minutes.bytes().all(|b| b.is_ascii_digit())
                    && minutes.parse::<u8>().is_ok_and(|n| n < 60),
            ),
            _ => return false,
        };
        return hours_ok
            && seconds.len() == 6
            && seconds.is_ascii()
            && seconds.as_bytes()[2] == b'.'
            && seconds[..2].bytes().all(|b| b.is_ascii_digit())
            && seconds[3..].bytes().all(|b| b.is_ascii_digit())
            && parse_timecode(token).is_some();
    }
    let name_end = token
        .find(|c: char| c == '.' || c.is_ascii_whitespace())
        .unwrap_or(token.len());
    let name = &token[..name_end];
    if !matches!(name, "b" | "i" | "u" | "c" | "v" | "lang" | "ruby" | "rt") {
        return false;
    }
    let suffix = &token[name_end..];
    let class_end = suffix
        .find(|c: char| c.is_ascii_whitespace())
        .unwrap_or(suffix.len());
    let classes = &suffix[..class_end];
    if !classes.is_empty()
        && (!classes.starts_with('.') || classes[1..].split('.').any(str::is_empty))
    {
        return false;
    }
    // Only voice/language use annotations; do not mistake a literal <b = c>
    // for an HTML-style formatting element with arbitrary attributes.
    class_end == suffix.len() || matches!(name, "v" | "lang")
}

/// HTML numeric references in data state (also used by current WebVTT).
/// Missing semicolon is accepted; invalid scalar values map to U+FFFD and the
/// specified legacy C1 range maps to its Windows-1252 replacement. Other valid
/// controls/noncharacters remain characters, without Unicode normalization.
fn vtt_numeric_reference(text: &str) -> Option<(usize, char)> {
    let mut offset = usize::from(text.starts_with('#'));
    if offset == 0 {
        return None;
    }
    let hexadecimal = matches!(text.as_bytes().get(offset), Some(b'x' | b'X'));
    offset += usize::from(hexadecimal);
    let start = offset;
    let radix = if hexadecimal { 16 } else { 10 };
    let mut value = 0u32;
    for byte in text[offset..].bytes() {
        let Some(digit) = char::from(byte).to_digit(radix) else {
            break;
        };
        value = value.saturating_mul(radix).saturating_add(digit);
        offset += 1;
    }
    if offset == start {
        return None;
    }
    offset += usize::from(text.as_bytes().get(offset) == Some(&b';'));
    let value = match value {
        0 | 0xd800..=0xdfff | 0x110000.. => 0xfffd,
        0x80 => 0x20ac,
        0x82 => 0x201a,
        0x83 => 0x0192,
        0x84 => 0x201e,
        0x85 => 0x2026,
        0x86 => 0x2020,
        0x87 => 0x2021,
        0x88 => 0x02c6,
        0x89 => 0x2030,
        0x8a => 0x0160,
        0x8b => 0x2039,
        0x8c => 0x0152,
        0x8e => 0x017d,
        0x91 => 0x2018,
        0x92 => 0x2019,
        0x93 => 0x201c,
        0x94 => 0x201d,
        0x95 => 0x2022,
        0x96 => 0x2013,
        0x97 => 0x2014,
        0x98 => 0x02dc,
        0x99 => 0x2122,
        0x9a => 0x0161,
        0x9b => 0x203a,
        0x9c => 0x0153,
        0x9e => 0x017e,
        0x9f => 0x0178,
        other => other,
    };
    Some((
        offset,
        char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER),
    ))
}

/// ASS 默认字段序（无 `Format:` 行时按 Aegisub 标准序解析）。
const ASS_DEFAULT_FIELDS: [&str; 10] = [
    "layer", "start", "end", "style", "name", "marginl", "marginr", "marginv", "effect", "text",
];

/// ASS：只认 `[Events]` 节的 `Dialogue:` 行；`Format:` 行可自定义字段序
/// （Text 字段按序取余——文本中的逗号不拆散）；`Comment:` 行忽略。
/// 文本清洗：`{\...}` 覆盖标签剥离、`\N`/`\n` → 换行、`\h` → 空格。
fn parse_ass(text: &str) -> Vec<SubtitleCue> {
    let mut fields: Vec<String> = ASS_DEFAULT_FIELDS.iter().map(|f| f.to_string()).collect();
    let mut in_events = false;
    let mut items = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r').trim_start();
        if line.starts_with('[') {
            in_events = line.eq_ignore_ascii_case("[Events]");
            continue;
        }
        if !in_events {
            continue;
        }
        let (kind, rest) = match line.split_once(':') {
            Some(pair) => pair,
            None => continue,
        };
        let kind = kind.trim().to_ascii_lowercase();
        if kind == "format" {
            fields = rest
                .split(',')
                .map(|f| f.trim().to_ascii_lowercase())
                .collect();
        } else if kind == "dialogue" {
            if let Some(item) = parse_ass_dialogue(rest, &fields) {
                items.push(item);
            }
        }
        // Comment/其他类型行忽略
    }
    to_cues(items)
}

/// 解析单条 Dialogue：按字段数 `splitn` 保证 Text 字段含逗号不拆散。
fn parse_ass_dialogue(rest: &str, fields: &[String]) -> Option<(u64, u64, String)> {
    let parts: Vec<&str> = rest.splitn(fields.len(), ',').collect();
    let index = |name: &str| fields.iter().position(|f| f == name);
    let start = parse_timecode(parts.get(index("start")?)?.trim())?;
    let end = parse_timecode(parts.get(index("end")?)?.trim())?;
    let text = clean_ass_text(parts.get(index("text")?)?);
    if text.trim().is_empty() {
        return None; // 空 cue 丢弃（如仅剩覆盖标签）
    }
    Some((start, end, text))
}

/// ASS 文本清洗：`{\...}` 剥离（未闭合 `{` 吞到行尾）、`\N`/`\n` → 换行、
/// `\h` → 空格；其余转义按字面保留。
fn clean_ass_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    let mut in_tag = false;
    while let Some(c) = chars.next() {
        if in_tag {
            if c == '}' {
                in_tag = false;
            }
            continue;
        }
        match c {
            '{' => in_tag = true,
            '\\' => match chars.peek() {
                Some('N') | Some('n') => {
                    out.push('\n');
                    chars.next();
                }
                Some('h') => {
                    out.push(' ');
                    chars.next();
                }
                _ => out.push('\\'),
            },
            _ => out.push(c),
        }
    }
    out
}

/// LRC 末行（文件序最后一条 entry）名义尾部时长：LRC 不携带末行结束信息
/// （ffmpeg lrcdec 同样置 duration=-1 留播放端处理），而本管线 cue 须为
/// 非空区间才能通过 linearize/validate——此前 end=start 空区间使**任何
/// LRC 文件末句恒丢失**，故以名义值兜底；装配层抽轨得到媒体总时长后
/// 可覆写。5s＝一句歌词的典型量级（句长二次切分阈值 25s 之内）。
pub const LRC_LAST_CUE_TAIL_MS: u64 = 5_000;

/// LRC：`[mm:ss.xx]…`（可多个）标签行展开为多条 cue；`[ti:]` 等元数据
/// 标签与 `<mm:ss.xx>` 行内词戳忽略；无时间戳的行忽略。
/// 结束时间＝文件序下一行起点（LRC 语义＝唱到下一句为止）；末行无下文
/// → 名义尾部 [`LRC_LAST_CUE_TAIL_MS`] 兜底（末句不丢失，07 验收 #22
/// 逐句播放；无尾换行同此——`lines()` 末行必有产出）。
/// 乱序时间戳保留文件序，排序归 linearize。
fn parse_lrc(text: &str) -> Vec<SubtitleCue> {
    let mut entries: Vec<(u64, String)> = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r').trim();
        let (stamps, cue_text) = split_lrc_tags(line);
        let cue_text = strip_inline_stamps(cue_text);
        if stamps.is_empty() || cue_text.trim().is_empty() {
            continue;
        }
        for start in stamps {
            entries.push((start, cue_text.clone()));
        }
    }
    let items: Vec<(u64, u64, String)> = entries
        .iter()
        .enumerate()
        .map(|(i, (start, cue_text))| {
            let end = entries
                .get(i + 1)
                .map_or(start.saturating_add(LRC_LAST_CUE_TAIL_MS), |next| next.0);
            (*start, end, cue_text.clone())
        })
        .collect();
    let mut cues = to_cues(items);
    if let Some(last) = cues.last_mut() {
        last.end_estimated = true;
    }
    cues
}

/// 使用真实媒体终点确认 LRC 末句；无时长时保留估计标记。
/// 媒体终点必须晚于末句起点，否则显式拒绝，不删除正文。
pub fn resolve_lrc_tail(
    cues: &mut [SubtitleCue],
    duration_ms: Option<u64>,
) -> Result<(), &'static str> {
    let Some(last) = cues.last_mut() else {
        return Ok(());
    };
    if !last.end_estimated {
        return Ok(());
    }
    if let Some(duration) = duration_ms {
        if duration <= last.start_ms {
            return Err("media ends before last LRC cue");
        }
        last.end_ms = duration;
        last.end_estimated = false;
    }
    Ok(())
}

/// 剥离行首全部 `[...]` 标签：时间戳标签（形状由 [`parse_timecode`]
/// 认定，`mm:ss.xx` 即其小时省略特例）收集为起点，其余（`[ti:]` 等
/// 元数据）忽略；返回 (时间戳列表, 剩余文本)。
fn split_lrc_tags(line: &str) -> (Vec<u64>, &str) {
    let mut stamps = Vec::new();
    let mut rest = line;
    while let Some(tag) = rest.strip_prefix('[') {
        let Some(close) = tag.find(']') else { break };
        let inside = &tag[..close];
        if let Some(ms) = parse_timecode(inside) {
            stamps.push(ms);
        }
        rest = &tag[close + 1..];
    }
    (stamps, rest)
}
/// 剥离行内 `<mm:ss.xx>` 词级时间戳（增强型 LRC；形状由 [`parse_timecode`]
/// 认定）；非时间戳形状的尖括号内容按字面保留。
fn strip_inline_stamps(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('>') {
            Some(close) if parse_timecode(&after[..close]).is_some() => {
                rest = &after[close + 1..];
            }
            _ => {
                out.push('<');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// TXT：整段单 cue（start=end=0、无 words）＝
/// [`crate::subtitle::TrackAlignment::None`]（未对齐）语义，供划句工序
/// 消费（见模块文档）；空/全空白文件产出空序列。
fn parse_txt(text: &str) -> Vec<SubtitleCue> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    to_cues(vec![(0, 0, trimmed.to_string())])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linearize::linearize;
    use crate::subtitle::Subtitle;

    fn cue(id: u64, start_ms: u64, end_ms: u64, text: &str) -> SubtitleCue {
        SubtitleCue {
            end_estimated: false,
            id,
            start_ms,
            end_ms,
            text: text.to_string(),
            words: Vec::new(),
        }
    }

    // ---------- SRT ----------

    #[test]
    fn srt_two_cues_with_multiline_text_and_ms_conversion() {
        let srt = "1\n00:01:05,500 --> 00:01:07,250\nHello\nworld\n\n2\n00:02:00,000 --> 00:02:02,000\n第二句";
        let cues = parse_cues(SubtitleFormat::Srt, srt);
        assert_eq!(
            cues,
            vec![
                cue(0, 65_500, 67_250, "Hello\nworld"),
                cue(1, 120_000, 122_000, "第二句"),
            ]
        );
    }

    #[test]
    fn srt_missing_index_line_still_parses() {
        let srt = "00:00:01,000 --> 00:00:02,000\nno index here";
        let cues = parse_cues(SubtitleFormat::Srt, srt);
        assert_eq!(cues, vec![cue(0, 1_000, 2_000, "no index here")]);
    }

    #[test]
    fn srt_dot_milliseconds_tolerated() {
        let srt = "1\n00:00:01.250 --> 00:00:02.750\nhi";
        let cues = parse_cues(SubtitleFormat::Srt, srt);
        assert_eq!(cues, vec![cue(0, 1_250, 2_750, "hi")]);
    }

    #[test]
    fn srt_crlf_line_endings() {
        let srt = "1\r\n00:00:01,000 --> 00:00:02,000\r\nline one\r\nline two\r\n";
        let cues = parse_cues(SubtitleFormat::Srt, srt);
        assert_eq!(cues, vec![cue(0, 1_000, 2_000, "line one\nline two")]);
    }

    #[test]
    fn srt_out_of_range_components_skip_block() {
        // 秒 >59、小数含非数字、小数超 3 位：规范外形状 → 整块跳过
        // （不钳 59、不清零、不钳 999），后续块 id 顺序重排
        let srt = "1\n00:00:65,000 --> 00:01:05,000\nbad seconds\n\n2\n00:00:01,5a --> 00:00:02,000\nbad frac\n\n3\n00:00:01,1234 --> 00:00:02,000\nlong frac\n\n4\n00:00:03,000 --> 00:00:04,000\ngood";
        let cues = parse_cues(SubtitleFormat::Srt, srt);
        assert_eq!(cues, vec![cue(0, 3_000, 4_000, "good")]);
    }

    #[test]
    fn srt_minutes_unbounded_taken_literally() {
        // 分不设上限（口径与 LRC 单源：歌曲可超 59 分钟）：75 分按字段
        // 字面取值＝1h15m，不钳 59、不进位
        let srt = "1\n00:75:00,000 --> 00:76:30,000\nlong";
        let cues = parse_cues(SubtitleFormat::Srt, srt);
        assert_eq!(cues, vec![cue(0, 4_500_000, 4_590_000, "long")]);
    }

    #[test]
    fn srt_malformed_timecode_block_skipped_and_ids_stay_sequential() {
        let srt = "1\n00:00:0x,000 --> 00:00:02,000\nbad\n\n2\n00:00:03,000 --> 00:00:04,000\ngood";
        let cues = parse_cues(SubtitleFormat::Srt, srt);
        assert_eq!(cues, vec![cue(0, 3_000, 4_000, "good")]);
    }

    #[test]
    fn srt_empty_text_cue_dropped() {
        let srt = "1\n00:00:01,000 --> 00:00:02,000\n\n2\n00:00:03,000 --> 00:00:04,000\n   \n";
        let cues = parse_cues(SubtitleFormat::Srt, srt);
        assert!(cues.is_empty());
    }

    #[test]
    fn srt_overlapping_cues_kept_in_file_order() {
        let srt =
            "1\n00:00:10,000 --> 00:00:20,000\nfirst\n\n2\n00:00:12,000 --> 00:00:22,000\noverlap";
        let cues = parse_cues(SubtitleFormat::Srt, srt);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text, "first");
        assert_eq!(cues[1].start_ms, 12_000);
    }

    // ---------- VTT ----------

    #[test]
    fn vtt_cue_id_settings_and_multiline_text() {
        let vtt = "WEBVTT\n\nintro-cue\n00:00:01.000 --> 00:00:04.000 align:start position:10%\nHello\nVTT world\n";
        let cues = parse_cues(SubtitleFormat::Vtt, vtt);
        assert_eq!(cues, vec![cue(0, 1_000, 4_000, "Hello\nVTT world")]);
    }

    #[test]
    fn vtt_hours_optional_timecode() {
        let vtt = "WEBVTT\n\n01:02.500 --> 01:05.250\nshort form";
        let cues = parse_cues(SubtitleFormat::Vtt, vtt);
        assert_eq!(cues, vec![cue(0, 62_500, 65_250, "short form")]);
    }

    #[test]
    fn vtt_multi_digit_minutes_accepted_in_short_form() {
        // WebVTT `mm:ss` 规范允许分钟为多位（≥2 位任意值）：字面取值
        let vtt = "WEBVTT\n\n75:02.500 --> 75:03.000\nlong";
        let cues = parse_cues(SubtitleFormat::Vtt, vtt);
        assert_eq!(cues, vec![cue(0, 4_502_500, 4_503_000, "long")]);
    }

    #[test]
    fn vtt_note_and_style_blocks_skipped() {
        let vtt = "WEBVTT\n\nSTYLE\n::cue { color: red }\n\nNOTE\nthis is a note\n\n00:00:01.000 --> 00:00:02.000\nreal cue";
        let cues = parse_cues(SubtitleFormat::Vtt, vtt);
        assert_eq!(cues, vec![cue(0, 1_000, 2_000, "real cue")]);
    }

    #[test]
    fn vtt_missing_header_yields_nothing() {
        assert!(parse_cues(
            SubtitleFormat::Vtt,
            "00:00:01.000 --> 00:00:02.000\nno header"
        )
        .is_empty());
    }

    #[test]
    fn vtt_malformed_timing_block_skipped() {
        let vtt = "WEBVTT\n\nbroken\n00:00:xx.000 --> 00:00:02.000\nbad\n\n00:00:03.000 --> 00:00:04.000\nfine";
        let cues = parse_cues(SubtitleFormat::Vtt, vtt);
        assert_eq!(cues, vec![cue(0, 3_000, 4_000, "fine")]);
    }

    // ---------- ASS ----------

    #[test]
    fn ass_default_format_dialogue_with_tags_and_hard_break() {
        let ass = "[Script Info]\nTitle: demo\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:05.12,0:00:08.00,Default,,0,0,0,,{\\i1}Hello{\\i0}, world\\Nsecond line\nComment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,ignored";
        let cues = parse_cues(SubtitleFormat::Ass, ass);
        // 厘秒：0:00:05.12 → 5120ms
        assert_eq!(
            cues,
            vec![cue(0, 5_120, 8_000, "Hello, world\nsecond line")]
        );
    }

    #[test]
    fn ass_custom_format_order_and_commas_in_text() {
        let ass =
            "[Events]\nFormat: Start, End, Text\nDialogue: 0:00:01.00,0:00:02.00,Hi, there, friend";
        let cues = parse_cues(SubtitleFormat::Ass, ass);
        assert_eq!(cues, vec![cue(0, 1_000, 2_000, "Hi, there, friend")]);
    }

    #[test]
    fn ass_tag_only_text_is_dropped() {
        let ass = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(1,2)}";
        assert!(parse_cues(SubtitleFormat::Ass, ass).is_empty());
    }

    #[test]
    fn ass_soft_break_and_hard_space() {
        let ass = "[Events]\nFormat: Start, End, Text\nDialogue: 0:00:01.00,0:00:02.00,a\\nb soft\\hbreak";
        let cues = parse_cues(SubtitleFormat::Ass, ass);
        assert_eq!(cues, vec![cue(0, 1_000, 2_000, "a\nb soft break")]);
    }

    #[test]
    fn ass_no_format_line_uses_default_order() {
        let ass = "[Events]\nDialogue: 0,0:00:01.50,0:00:03.00,Default,,0,0,0,,plain";
        let cues = parse_cues(SubtitleFormat::Ass, ass);
        assert_eq!(cues, vec![cue(0, 1_500, 3_000, "plain")]);
    }

    #[test]
    fn ass_dialogue_outside_events_ignored() {
        let ass = "[Script Info]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,not an event";
        assert!(parse_cues(SubtitleFormat::Ass, ass).is_empty());
    }

    fn estimated_cue(id: u64, start_ms: u64, end_ms: u64, text: &str) -> SubtitleCue {
        let mut c = cue(id, start_ms, end_ms, text);
        c.end_estimated = true;
        c
    }

    // ---------- LRC ----------

    #[test]
    fn lrc_basic_lines_end_at_next_start() {
        let lrc = "[00:10.00]first\n[00:20.50]second";
        let cues = parse_cues(SubtitleFormat::Lrc, lrc);
        assert_eq!(
            cues,
            vec![
                cue(0, 10_000, 20_500, "first"),
                estimated_cue(1, 20_500, 25_500, "second"), // 末行名义尾部兜底
            ]
        );
    }

    #[test]
    fn lrc_multiple_timestamps_expand_to_repeated_cues() {
        let lrc = "[00:12.00][00:17.20]chorus";
        let cues = parse_cues(SubtitleFormat::Lrc, lrc);
        assert_eq!(
            cues,
            vec![
                cue(0, 12_000, 17_200, "chorus"),
                estimated_cue(1, 17_200, 22_200, "chorus"), // 末条＝名义尾部
            ]
        );
    }

    #[test]
    fn lrc_metadata_tags_and_plain_lines_ignored() {
        let lrc = "[ti:song]\n[offset:+500]\nplain line no stamp\n[00:05.00]kept";
        let cues = parse_cues(SubtitleFormat::Lrc, lrc);
        assert_eq!(cues, vec![estimated_cue(0, 5_000, 10_000, "kept")]);
    }

    #[test]
    fn lrc_inline_word_stamps_stripped() {
        let lrc = "[00:01.00]Sing <00:01.50>along <00:02.00>now";
        let cues = parse_cues(SubtitleFormat::Lrc, lrc);
        assert_eq!(cues, vec![estimated_cue(0, 1_000, 6_000, "Sing along now")]);
    }

    #[test]
    fn lrc_fraction_digits_scale() {
        let one = parse_cues(SubtitleFormat::Lrc, "[00:12.5]x");
        assert_eq!(one[0].start_ms, 12_500);
        let three = parse_cues(SubtitleFormat::Lrc, "[00:12.345]x");
        assert_eq!(three[0].start_ms, 12_345);
    }

    #[test]
    fn lrc_malformed_fraction_and_seconds_skip_line() {
        // 与 SRT 同口径（共用 parse_timecode）：小数含非数字/超 3 位、
        // 秒 >59 → 非时间戳形状，该行按无时间戳忽略（此前小数被静默清零）
        let lrc = "[00:12.5a]dropped\n[00:13.1234]dropped\n[00:65.00]dropped\n[00:20.00]kept";
        let cues = parse_cues(SubtitleFormat::Lrc, lrc);
        assert_eq!(cues, vec![estimated_cue(0, 20_000, 25_000, "kept")]);
    }

    #[test]
    fn lrc_out_of_order_stamps_keep_file_order() {
        let lrc = "[00:30.00]later\n[00:10.00]earlier";
        let cues = parse_cues(SubtitleFormat::Lrc, lrc);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text, "later");
        // 倒挂区间原样透传（end < start），清洗归 linearize
        assert_eq!(cues[0], cue(0, 30_000, 10_000, "later"));
        // 文件序末条按名义尾部兜底（时间上最早 ≠ 文件序末行）
        assert_eq!(cues[1], estimated_cue(1, 10_000, 15_000, "earlier"));
    }

    #[test]
    fn lrc_last_line_survives_linearize_with_tail() {
        // 末行（无尾换行同此——lines() 末行必有产出）不再产出空区间 cue：
        // 名义尾部兜底，末句进精听（07 #22）；此前 end=start 被 linearize
        // 去除，任何 LRC 文件末句恒丢失
        let lrc = "[00:10.00]a\n[00:20.00]b\n[00:30.00]c";
        let subtitle = Subtitle {
            cues: parse_cues(SubtitleFormat::Lrc, lrc),
            lang: "en".to_string(),
        };
        let linear = linearize(&subtitle).unwrap();
        assert_eq!(
            linear.cues,
            vec![
                cue(0, 10_000, 20_000, "a"),
                cue(1, 20_000, 30_000, "b"),
                estimated_cue(2, 30_000, 35_000, "c"),
            ]
        );
    }

    // ---------- TXT ----------

    #[test]
    fn txt_whole_text_single_unaligned_cue() {
        let cues = parse_cues(SubtitleFormat::Txt, "\n  Line one\nLine two\n\n");
        assert_eq!(
            cues,
            vec![SubtitleCue {
                end_estimated: false,
                id: 0,
                start_ms: 0,
                end_ms: 0,
                text: "Line one\nLine two".to_string(),
                words: Vec::new(),
            }]
        );
    }

    #[test]
    fn txt_empty_and_blank_files_yield_nothing() {
        assert!(parse_cues(SubtitleFormat::Txt, "").is_empty());
        assert!(parse_cues(SubtitleFormat::Txt, "  \n \n ").is_empty());
    }

    // ---------- 编码探测 ----------

    #[test]
    fn plain_utf8_detected_without_bom() {
        let (text, name) = decode_bytes("héllo 世界".as_bytes());
        assert_eq!(name, ENC_UTF_8);
        assert_eq!(text, "héllo 世界");
    }

    #[test]
    fn utf8_bom_stripped() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice("héllo".as_bytes());
        let (text, name) = decode_bytes(&bytes);
        assert_eq!(name, ENC_UTF_8);
        assert_eq!(text, "héllo");
    }

    #[test]
    fn utf16le_bom_decoded_with_cjk() {
        // "你A" LE + BOM
        let bytes = [0xFF, 0xFE, 0x60, 0x4F, 0x41, 0x00];
        let (text, name) = decode_bytes(&bytes);
        assert_eq!(name, ENC_UTF_16LE);
        assert_eq!(text, "你A");
    }

    #[test]
    fn utf16be_bom_decoded() {
        // "你A" BE + BOM
        let bytes = [0xFE, 0xFF, 0x4F, 0x60, 0x00, 0x41];
        let (text, name) = decode_bytes(&bytes);
        assert_eq!(name, ENC_UTF_16BE);
        assert_eq!(text, "你A");
    }

    #[test]
    fn utf16_lone_surrogate_replaced() {
        // LE + 孤立高代理 D800
        let bytes = [0xFF, 0xFE, 0x00, 0xD8];
        let (text, name) = decode_bytes(&bytes);
        assert_eq!(name, ENC_UTF_16LE);
        assert_eq!(text, "\u{FFFD}");
    }

    #[test]
    fn bomless_utf16le_ascii_guessed_by_zero_parity() {
        let units: [u16; 5] = ['H' as u16, 'e' as u16, 'l' as u16, 'l' as u16, 'o' as u16];
        let mut bytes = Vec::new();
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let (text, name) = decode_bytes(&bytes);
        assert_eq!(name, ENC_UTF_16LE);
        assert_eq!(text, "Hello");
    }

    #[test]
    fn bomless_utf16be_ascii_guessed_by_zero_parity() {
        let units: [u16; 5] = ['W' as u16, 'o' as u16, 'r' as u16, 'l' as u16, 'd' as u16];
        let mut bytes = Vec::new();
        for unit in units {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        let (text, name) = decode_bytes(&bytes);
        assert_eq!(name, ENC_UTF_16BE);
        assert_eq!(text, "World");
    }

    #[test]
    fn invalid_bytes_fall_back_to_lossy_utf8() {
        // 0xC4 0xE3 是 GBK「你」的高概率字节，但无挂点时只能 lossy
        let (text, name) = decode_bytes(&[0xC4, 0xE3, 0xBA, 0xC3]);
        assert_eq!(name, ENC_UTF_8);
        assert!(text.contains(char::REPLACEMENT_CHARACTER));
    }

    #[test]
    fn empty_bytes_decode_to_empty_utf8() {
        let (text, name) = decode_bytes(&[]);
        assert_eq!(name, ENC_UTF_8);
        assert!(text.is_empty());
    }

    struct FakeGbk;

    impl LegacyCharset for FakeGbk {
        fn name(&self) -> &'static str {
            "GBK"
        }
        fn decode(&self, bytes: &[u8]) -> Option<String> {
            match bytes {
                [0xC4, 0xE3, 0xBA, 0xC3] => Some("你好".to_string()),
                _ => None,
            }
        }
    }

    #[test]
    fn legacy_charset_hook_decodes_gbk() {
        let fake = FakeGbk;
        let (text, name) = decode_bytes_with(&[0xC4, 0xE3, 0xBA, 0xC3], &[&fake]);
        assert_eq!(name, "GBK");
        assert_eq!(text, "你好");
    }

    #[test]
    fn legacy_charset_decline_falls_through_to_lossy() {
        let fake = FakeGbk;
        let (text, name) = decode_bytes_with(&[0xC3, 0x28], &[&fake]);
        assert_eq!(name, ENC_UTF_8); // 非法 UTF-8（C3 后须接续字节）→ lossy
        assert!(text.contains(char::REPLACEMENT_CHARACTER));
    }

    // ---------- 流水线衔接 ----------

    #[test]
    fn parse_output_feeds_linearize_and_validate() {
        // 脏 SRT（乱序+重叠）→ parse 保留原序 → linearize 重建线性序列
        let srt = "1\n00:00:10,000 --> 00:00:20,000\nfirst\n\n2\n00:00:05,000 --> 00:00:12,000\noverlapping";
        let subtitle = Subtitle {
            cues: parse_cues(SubtitleFormat::Srt, srt),
            lang: "en".to_string(),
        };
        let linear = linearize(&subtitle).unwrap();
        assert_eq!(linear.cues.len(), 1);
        assert_eq!(linear.cues[0].text, "overlapping\nfirst");
        assert_eq!(linear.cues[0].start_ms, 5_000);
        assert_eq!(linear.cues[0].end_ms, 20_000); // 合并粗区间，正文完整
        assert!(crate::validate::validate_subtitle(&linear).is_ok());
    }
}
