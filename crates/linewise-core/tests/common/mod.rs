//! tests/ 下各 golden 集成测试共享的快照断言工具（06 §4.2 L0）。
//!
//! 约定：golden 快照落 `tests/fixtures/golden/<name>.json`（pretty JSON＋末尾换行）。
//! 再生成入口：`UPDATE_GOLDEN=1 cargo test -p linewise-core`（写入后本轮通过）；
//! 平时（CI）严格全文比对，任何契约漂移（字段名/枚举字面量/Option 形态）即红，
//! 并输出行级 diff 定位首处漂移。

#![allow(dead_code)]

use std::fs;
use std::path::PathBuf;

use serde_json::Value;

/// golden 快照目录：`crates/linewise-core/tests/fixtures/golden/`。
pub fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("golden")
}

/// 序列化为 canonical pretty JSON 文本（末尾单换行；serde_json Map 键序确定）。
pub fn to_pretty(value: &Value) -> String {
    let mut text = serde_json::to_string_pretty(value).expect("pretty serialize");
    text.push('\n');
    text
}

/// 序列化任意 `Serialize` 值为 `serde_json::Value`。
pub fn json_of<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("serialize to value")
}

/// 断言契约 golden 快照：生成 JSON 与 `fixtures/golden/<name>.json` 全文相等。
///
/// `UPDATE_GOLDEN=1` 时重写快照文件并放行（唯一的再生成通道）；
/// 否则逐字符比对，不等即 panic（附行级 diff）。
pub fn assert_golden(name: &str, value: &Value) {
    let path = golden_dir().join(format!("{name}.json"));
    let actual = to_pretty(value);
    if std::env::var_os("UPDATE_GOLDEN").is_some_and(|v| v == "1") {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).expect("创建 golden 快照目录");
        }
        fs::write(&path, actual).unwrap_or_else(|e| panic!("重写 golden 快照 {path:?} 失败: {e}"));
        return;
    }
    let expected = fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "golden 快照 {path:?} 读取失败（首次生成：UPDATE_GOLDEN=1 cargo test -p linewise-core）: {e}"
        )
    });
    if expected != actual {
        panic!(
            "golden 快照 {name} 漂移（契约破坏即红；确认预期后 UPDATE_GOLDEN=1 再生成）：\n{}",
            line_diff(&expected, &actual)
        );
    }
}

/// 读取 golden 快照为 `Value`（变异生成器以 golden 输出为底的入口）。
pub fn load_golden(name: &str) -> Value {
    let path = golden_dir().join(format!("{name}.json"));
    let text =
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("golden 快照 {path:?} 读取失败: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("golden 快照 {path:?} 解析失败: {e}"))
}

/// 简易行级 diff：掐掉公共首尾行，中间区段按 `-expected`/`+actual` 标注。
fn line_diff(expected: &str, actual: &str) -> String {
    let e: Vec<&str> = expected.lines().collect();
    let a: Vec<&str> = actual.lines().collect();
    let mut pre = 0;
    while pre < e.len() && pre < a.len() && e[pre] == a[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < e.len() - pre && suf < a.len() - pre && e[e.len() - 1 - suf] == a[a.len() - 1 - suf]
    {
        suf += 1;
    }
    let mut out = format!("  （公共前缀 {pre} 行省略；公共后缀 {suf} 行省略；漂移区段如下）\n");
    for line in &e[pre..e.len() - suf] {
        out.push_str(&format!("- {line}\n"));
    }
    for line in &a[pre..a.len() - suf] {
        out.push_str(&format!("+ {line}\n"));
    }
    out
}
