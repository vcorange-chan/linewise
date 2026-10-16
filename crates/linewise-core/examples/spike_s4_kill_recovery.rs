//! spike S4 · 被杀恢复（brainstorm 五期合流版 spike#4）。
//!
//! 运行：`cargo run -p linewise-core --example spike_s4_kill_recovery`
//!
//! 模拟任务检查点 ledger（append-only JSONL 临时文件）：
//! DispatchStep 序落盘 → 中途"被杀"（内存状态 drop，只剩盘上 ledger）→
//! 重启恢复（重读检查点）→ 续跑至全工序完成。
//!
//! 验证（ledger 语义）：
//! 1. 续跑位置正确：恢复后首条追加记录正是被杀点的下一步；
//! 2. 已派发事实保留：被杀前落盘的前缀逐行不变（字节级前缀一致）；
//!    部分完成 cycle 的 Dispatched/Sent 不重发（每工序恰一次）；
//! 3. 恢复 trace 合法：`validate_dispatch_order` 对崩溃前缀与完整序均 Ok
//!    （R8-3：跳步/崩溃前缀合法）；
//! 4. 终态达成：8 工序 × 5 步全落盘，生命周期走完
//!    Active→Interrupted→Restoring→…→Completed。
//!
//! 任一判据 FAIL → 退出码非零。

use linewise_core::{validate_dispatch_order, DispatchStep, Stage, TaskLifecycle};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write as _};
use std::path::PathBuf;

/// 工序序（Stage 枚举声明序即 pipeline 序）。
const PIPELINE: &[Stage] = &[
    Stage::Asr,
    Stage::Segment,
    Stage::Refill,
    Stage::Resegment,
    Stage::Rewrite,
    Stage::Mute,
    Stage::Translate,
    Stage::Export,
];
/// 每工序一轮派发偏序（Dispatched→Sent→ResponsePersisted→Parsed→StateAdvanced）。
const CYCLE: &[DispatchStep] = &[
    DispatchStep::Dispatched,
    DispatchStep::Sent,
    DispatchStep::ResponsePersisted,
    DispatchStep::Parsed,
    DispatchStep::StateAdvanced,
];
/// 被杀点：第 17 条事件后（3 个完整 cycle + 第 4 工序 Resegment 写完 Sent）。
const KILL_AFTER: usize = 17;
const TOTAL_EVENTS: usize = PIPELINE.len() * CYCLE.len();

/// ledger 行（append-only，永不 update/overwrite）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct LedgerRecord {
    seq: u64,
    stage: Stage,
    step: DispatchStep,
}

fn record_json(seq: usize) -> String {
    let record = LedgerRecord {
        seq: seq as u64,
        stage: PIPELINE[seq / CYCLE.len()],
        step: CYCLE[seq % CYCLE.len()],
    };
    serde_json::to_string(&record).unwrap()
}

/// 进程内存态：只在运行期存活，"被杀"即消失。
struct InMemoryState {
    completed_stages: Vec<Stage>,
    in_flight: Option<(Stage, DispatchStep)>,
    lifecycle: TaskLifecycle,
}

/// 运行 1：推进 KILL_AFTER 条后进程被杀——内存态随作用域结束 drop，
/// 只有盘上 ledger 存活。返回 (落盘 JSON 行, 死亡时内存生命周期)。
fn run_until_kill(path: &std::path::Path) -> (Vec<String>, TaskLifecycle) {
    let mut file = std::fs::File::create(path).unwrap();
    let mut mem = InMemoryState {
        completed_stages: Vec::new(),
        in_flight: None,
        lifecycle: TaskLifecycle::Active,
    };
    let mut written = Vec::new();
    for seq in 0..KILL_AFTER {
        let line = record_json(seq);
        // outbox 纪律：先落盘再产生副作用（此处副作用仅为状态推进）
        writeln!(file, "{line}").unwrap();
        file.sync_all().unwrap();
        written.push(line);

        let stage = PIPELINE[seq / CYCLE.len()];
        let step = CYCLE[seq % CYCLE.len()];
        mem.in_flight = Some((stage, step));
        if step == DispatchStep::StateAdvanced {
            mem.completed_stages.push(stage);
            mem.in_flight = None;
        }
    }
    // 进程死亡：mem 到此 drop；未落盘的一切（后续工序意图）不复存在。
    let died_at = mem.lifecycle;
    drop(mem);
    drop(file);
    (written, died_at)
}

/// ledger → 派发 trace 分组：每个 `Dispatched` 开启一段新 trace。
///
/// `validate_dispatch_order` 的定义域是**单次 provider 派发 trace**（首步
/// Dispatched、秩严格递增），多 cycle ledger 必须先按 Dispatched 边界切块
/// 再逐段校验；崩溃前缀的最后一段天然是不完整 trace（R8-3：跳步/前缀合法）。
fn traces(records: &[LedgerRecord]) -> Vec<Vec<DispatchStep>> {
    let mut groups: Vec<Vec<DispatchStep>> = Vec::new();
    for record in records {
        if record.step == DispatchStep::Dispatched || groups.is_empty() {
            groups.push(vec![record.step]);
        } else {
            groups.last_mut().unwrap().push(record.step);
        }
    }
    groups
}

/// 逐段校验 ledger 偏序：任一段非法即返回 false。
fn ledger_order_ok(records: &[LedgerRecord]) -> bool {
    traces(records).iter().all(|t| validate_dispatch_order(t).is_ok())
}

/// 运行 2：仅凭盘上 ledger 重建状态并续跑至完成。
/// 返回 (恢复首条记录, 完成后全量记录, 恢复期生命周期轨迹)。
fn recover_and_finish(path: &std::path::Path) -> (Option<LedgerRecord>, Vec<LedgerRecord>, Vec<TaskLifecycle>) {
    let mut lifecycles = vec![TaskLifecycle::Interrupted];
    let recovered: Vec<LedgerRecord> = BufReader::new(std::fs::File::open(path).unwrap())
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect();
    let prefix_len = recovered.len();
    assert_eq!(prefix_len, KILL_AFTER, "ledger 行数应恰为被杀点");

    // 恢复：生命周期 Interrupted → Restoring，重放校验偏序合法性
    // （按 Dispatched 分段：崩溃前缀的最后一段是部分 trace，R8-3 合法）。
    lifecycles.push(TaskLifecycle::Restoring);
    assert!(
        ledger_order_ok(&recovered),
        "崩溃前缀必须通过偏序校验（R8-3）"
    );

    // 续跑位置：下一条 = 部分完成 cycle 的下一偏序步。
    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    let mut first_appended: Option<LedgerRecord> = None;
    for seq in prefix_len..TOTAL_EVENTS {
        let line = record_json(seq);
        writeln!(file, "{line}").unwrap();
        if first_appended.is_none() {
            first_appended = Some(serde_json::from_str(&line).unwrap());
        }
    }
    file.sync_all().unwrap();
    lifecycles.push(TaskLifecycle::Completed);

    let all: Vec<LedgerRecord> = BufReader::new(std::fs::File::open(path).unwrap())
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect();
    (first_appended, all, lifecycles)
}

fn lifecycle_name(l: TaskLifecycle) -> String {
    serde_json::to_value(l).unwrap().as_str().unwrap().to_string()
}

fn main() {
    let path: PathBuf = std::env::temp_dir().join("linewise-spike-s4-ledger.jsonl");
    let _ = std::fs::remove_file(&path);

    println!("== S4 被杀恢复 ==\n");
    println!(
        "ledger: {}\n工序 {} × 偏序步 {} = {} 事件 | 被杀点 = 第 {} 条后\n",
        path.display(),
        PIPELINE.len(),
        CYCLE.len(),
        TOTAL_EVENTS,
        KILL_AFTER
    );
    let (run1_lines, died_at) = run_until_kill(&path);
    println!(
        "运行1 被杀：落盘 {} 条后进程死亡（内存态 lifecycle={} 未持久化，随进程消失）",
        KILL_AFTER,
        lifecycle_name(died_at)
    );
    let (first_appended, final_records, lifecycles) = recover_and_finish(&path);

    // ---- 工序×步骤矩阵报告 ----
    let header_progress = "进度";
    println!("{:<10}{:<26}{:<26}{}", "工序", "运行1（被杀前）", "运行2（恢复后）", header_progress);
    println!("{}", "-".repeat(80));
    for stage in PIPELINE {
        let stage_name = serde_json::to_value(stage).unwrap().as_str().unwrap().to_string();
        let marks = |run1: bool| -> String {
            final_records
                .iter()
                .filter(|r| r.stage == *stage && ((r.seq as usize) < KILL_AFTER) == run1)
                .map(|r| match r.step {
                    DispatchStep::Dispatched => "D",
                    DispatchStep::Sent => "S",
                    DispatchStep::ResponsePersisted => "R",
                    DispatchStep::Parsed => "P",
                    DispatchStep::StateAdvanced => "A",
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        let run1 = marks(true);
        let run2 = marks(false);
        let done = final_records.iter().filter(|r| r.stage == *stage).count();
        println!(
            "{:<10}{:<26}{:<26}{}/5",
            stage_name,
            if run1.is_empty() { "—" } else { &run1 },
            if run2.is_empty() { "—" } else { &run2 },
            done
        );
    }

    // ---- 断言 ----
    // 1 续跑位置：恢复首条 = 第 17 条（Resegment · ResponsePersisted）
    let expect_resume = LedgerRecord {
        seq: KILL_AFTER as u64,
        stage: PIPELINE[KILL_AFTER / CYCLE.len()],
        step: CYCLE[KILL_AFTER % CYCLE.len()],
    };
    let c1 = first_appended.as_ref() == Some(&expect_resume);

    // 2a 前缀不变：恢复后文件前 KILL_AFTER 行与运行 1 落盘行逐行相等
    let final_lines: Vec<String> = BufReader::new(std::fs::File::open(&path).unwrap())
        .lines()
        .map(|l| l.unwrap())
        .collect();
    let c2a = final_lines[..KILL_AFTER] == run1_lines[..];

    // 2b 已派发事实保留：每工序 Dispatched/Sent 恰一次（部分 cycle 不重发）
    let mut c2b = true;
    let mut detail = String::new();
    for stage in PIPELINE {
        for step in [DispatchStep::Dispatched, DispatchStep::Sent] {
            let n = final_records
                .iter()
                .filter(|r| r.stage == *stage && r.step == step)
                .count();
            if n != 1 {
                c2b = false;
                let _ = writeln!(detail, "  {stage:?}/{step:?} 出现 {n} 次（应恰 1 次）");
            }
        }
    }
    // 3 trace 合法：完整 40 条按 Dispatched 分段逐一过偏序校验（多 cycle
    //   ledger 的正确口径：validate_dispatch_order 定义域是单次派发 trace）；
    //   生命周期轨迹 Interrupted→Restoring→Completed
    let c3 = ledger_order_ok(&final_records);
    let expect_lc = vec![
        TaskLifecycle::Interrupted,
        TaskLifecycle::Restoring,
        TaskLifecycle::Completed,
    ];
    let c4 = lifecycles == expect_lc && final_records.len() == TOTAL_EVENTS;

    println!("\n恢复轨迹: {}", lifecycles.iter().map(|l| lifecycle_name(*l)).collect::<Vec<_>>().join(" → "));
    println!(
        "恢复首条追加: {} （期望 seq={} {:?}/{:?}）",
        serde_json::to_string(&first_appended).unwrap(),
        expect_resume.seq,
        expect_resume.stage,
        expect_resume.step
    );

    println!("\n== S4 退出判据 ==");
    let verdicts = [
        ("续跑位置正确（恢复首条=被杀点下一步 Resegment/ResponsePersisted）", c1),
        ("已派发事实保留：ledger 前缀逐行不变 + Dispatched/Sent 每工序恰一次", c2a && c2b),
        ("恢复 trace 合法（崩溃前缀与完整序均过 validate_dispatch_order）", c3),
        ("终态达成（40 事件齐 + Interrupted→Restoring→Completed）", c4),
    ];
    let all = verdicts.iter().all(|(_, ok)| *ok);
    for (name, ok) in &verdicts {
        println!("  [{}] {}", if *ok { "PASS" } else { "FAIL" }, name);
    }
    if !detail.is_empty() {
        println!("{detail}");
    }

    let _ = std::fs::remove_file(&path); // 报告已含全部证据，清理临时文件
    if !all {
        std::process::exit(1);
    }
    println!("\nS4 OVERALL: PASS");
}
