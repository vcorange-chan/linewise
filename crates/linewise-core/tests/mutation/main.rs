//! 变异生成器负例夹具（06 §4.3）：以五套 golden 输出为底施加规则化变异集，
//! 断言 U0 边界校验器（严格 serde 反序列化＋`validate_edit_script`／
//! `validate_dispatch_order`）杀死每个变异体，并打印 kill-rate 报告。
//!
//! 七规则：字段改名／删必填／枚举换值／grounded 翻转／ts 乱序／加未知字段／
//! span 越界。任何存活变异体＝契约漏洞，本测试即红。
//! 报告输出：`cargo test --test mutation -- --nocapture`（失败时必然可见）。

#[path = "../common/mod.rs"]
mod common;

mod harness;
mod rules;
mod suites;

use std::collections::BTreeMap;

use harness::{execute, Verdict};

/// 底本前置：golden 变异底本本身必须全绿（否则 kill 断言失去意义）。
#[test]
fn mutation_baselines_are_green() {
    suites::assert_baselines_green();
}

/// 全量变异体执行＋kill-rate 报告＋零存活断言。
#[test]
fn mutation_generator_kills_every_mutant() {
    let mutants = suites::all_mutants();
    assert!(!mutants.is_empty(), "变异集不得为空");

    let mut survivors: Vec<String> = Vec::new();
    let mut stats: BTreeMap<(&'static str, &'static str), [usize; 2]> = BTreeMap::new();
    // kill 渠道分布（serde 拒绝 vs 各 validate 规则）——死因字符串的消费侧
    let mut channels: BTreeMap<String, usize> = BTreeMap::new();
    for mutant in &mutants {
        let entry = stats.entry((mutant.suite, mutant.rule)).or_insert([0, 0]);
        entry[1] += 1;
        match execute(mutant) {
            Verdict::Killed(reason) => {
                entry[0] += 1;
                let channel = reason.split(':').next().unwrap_or("?").to_string();
                *channels.entry(channel).or_insert(0) += 1;
            }
            Verdict::Survived => {
                survivors.push(format!(
                    "{}/{}: 解析与校验双双放行",
                    mutant.suite, mutant.id
                ));
            }
        }
    }

    let mut total = 0;
    let mut killed = 0;
    println!("\n=== 变异生成器 kill-rate 报告（06 §4.3；底本＝五套 golden 输出）===");
    println!(
        "{:<14} {:<18} {:>8} {:>8} {:>9}",
        "suite", "rule", "mutants", "killed", "survived"
    );
    for ((suite, rule), [k, t]) in &stats {
        println!("{suite:<14} {rule:<18} {t:>8} {k:>8} {:>9}", t - k);
        total += t;
        killed += k;
    }
    println!(
        "{:<14} {:<18} {total:>8} {killed:>8} {:>9}",
        "TOTAL",
        "",
        total - killed
    );
    println!(
        "kill-rate: {killed}/{total} = {:.1}%",
        killed as f64 / total as f64 * 100.0
    );
    let channel_summary = channels
        .iter()
        .map(|(name, count)| format!("{name}={count}"))
        .collect::<Vec<_>>()
        .join(", ");
    println!("kill 渠道: {channel_summary}");

    assert!(
        survivors.is_empty(),
        "存活变异体（契约漏洞，必须杀）:\n{}",
        survivors.join("\n")
    );
}
