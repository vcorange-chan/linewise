import 'dart:async';

import 'package:flutter/material.dart';

import '../bridge/bridge.dart';
import '../bridge/events.dart';
import '../mock/demo_data.dart';
import '../shell/nav_model.dart';
import '../shell/widgets.dart';
import '../theme.dart';

/// 进度页骨架：阶段列表占位，消费事件流中的 TaskStageChanged。
///
/// 本批事件由演示驱动 mock 产生（真实工序事件随核心管线接入），
/// 壳只折叠与渲染，不判断任何工序规则。
class ProgressPage extends StatefulWidget {
  const ProgressPage({super.key, required this.bridge, this.nav});

  final BridgeController bridge;
  final ShellNav? nav;

  @override
  State<ProgressPage> createState() => _ProgressPageState();
}

class _ProgressPageState extends State<ProgressPage> {
  late final _DemoStageDriver _driver;

  @override
  void initState() {
    super.initState();
    _driver = _DemoStageDriver(widget.bridge.publish);
    // 首帧后再注入事件，避免构建期内通知监听者。
    WidgetsBinding.instance.addPostFrameCallback((_) => mounted ? _driver.start() : null);
  }

  @override
  void dispose() {
    _driver.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final bridge = widget.bridge;
    final done = demoStages
        .where((s) => bridge.stageById[s.id]?.status == StageStatus.done)
        .length;
    final running = demoStages
        .where((s) => bridge.stageById[s.id]?.status == StageStatus.running)
        .length;
    // TODO(R2)：壳侧合成进度为演示占位——接线时删，改事件 percent
    // （单调非减）下发。
    final overall = ((done + (running > 0 ? 0.5 : 0)) / demoStages.length * 100)
        .round()
        .clamp(0, 100);
    final finished = done == demoStages.length;

    return ListView(
      padding: const EdgeInsets.all(18),
      children: [
        Row(
          crossAxisAlignment: CrossAxisAlignment.baseline,
          textBaseline: TextBaseline.alphabetic,
          children: [
            const Text('处理进度',
                style: TextStyle(fontSize: 18, fontWeight: FontWeight.w600)),
            const SizedBox(width: 10),
            Expanded(child: Text(demoMaterialName, style: mono(12, ShellColors.fg1))),
          ],
        ),
        const SizedBox(height: 2),
        Text('① 选择文件 → ② 处理设置 → ③ 处理进度 → ④ 审查文稿 → ⑤ 学习',
            style: mono(11)),
        const SizedBox(height: 14),
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 480),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Panel(
                    title: '工序阶段',
                    trailing: AppChip(
                      finished ? '全部完成' : (running > 0 ? '演示进行中' : '等待开始'),
                      color: finished ? ShellColors.ok : ShellColors.accent,
                    ),
                    child: Column(
                      children: [
                        Row(
                          children: [
                            Text('$overall%',
                                style: mono(20, ShellColors.fg).copyWith(
                                    fontWeight: FontWeight.w700)),
                            const SizedBox(width: 10),
                            Expanded(
                              child: ClipRRect(
                                borderRadius: BorderRadius.circular(3),
                                child: LinearProgressIndicator(
                                  value: overall / 100,
                                  minHeight: 6,
                                  backgroundColor: ShellColors.bg3,
                                  valueColor: AlwaysStoppedAnimation(
                                      finished ? ShellColors.ok : ShellColors.accent),
                                ),
                              ),
                            ),
                          ],
                        ),
                        const SizedBox(height: 10),
                        for (final stage in demoStages)
                          _StageRow(
                            stage: stage,
                            ev: bridge.stageById[stage.id],
                          ),
                      ],
                    ),
                  ),
                  const SizedBox(height: 10),
                  Row(
                    children: [
                      OutlinedButton(
                        onPressed: _driver.restart,
                        child: const Text('重新演示'),
                      ),
                      if (finished && widget.nav != null) ...[
                        const SizedBox(width: 10),
                        FilledButton(
                          onPressed: () => widget.nav!.push(ShellPageId.review),
                          child: const Text('去审查文稿 →'),
                        ),
                      ],
                    ],
                  ),
                  const SizedBox(height: 10),
                  const NoticeBox('真实任务可随时关闭应用：进度保存在本机，重新打开后继续；完成时发送系统通知。'),
                ],
              ),
            ),
            const SizedBox(width: 14),
            Expanded(
              child: SizedBox(
                height: 420,
                child: Panel(
                  title: '阶段事件',
                  trailing: const Text('演示', style: TextStyle(fontSize: 11, color: ShellColors.fg2)),
                  child: bridge.stageLog.isEmpty
                      ? const Text('等待事件…', style: TextStyle(color: ShellColors.fg2))
                      : ListView(
                          children: [
                            for (final line in bridge.stageLog)
                              Padding(
                                padding: const EdgeInsets.symmetric(vertical: 2),
                                child: Text(line, style: mono(11.5, ShellColors.fg1)),
                              ),
                          ],
                        ),
                ),
              ),
            ),
          ],
        ),
      ],
    );
  }
}

class _StageRow extends StatelessWidget {
  const _StageRow({required this.stage, this.ev});

  final StageDef stage;
  final TaskStageChanged? ev;

  @override
  Widget build(BuildContext context) {
    final status = ev?.status ?? StageStatus.waiting;
    final (mark, color) = switch (status) {
      StageStatus.done => ('✓', ShellColors.ok),
      StageStatus.running => ('●', ShellColors.accent),
      StageStatus.waiting => ('○', ShellColors.fg2),
    };
    final strong = status != StageStatus.waiting;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
      margin: const EdgeInsets.symmetric(vertical: 1),
      decoration: BoxDecoration(
        color: status == StageStatus.running ? ShellColors.bg2 : Colors.transparent,
        borderRadius: BorderRadius.circular(6),
      ),
      child: Row(
        children: [
          SizedBox(
            width: 18,
            child: Text(mark, style: mono(11, color)),
          ),
          SizedBox(
            width: 110,
            child: Text(
              stage.name,
              style: TextStyle(
                fontSize: 12.5,
                color: strong ? ShellColors.fg : ShellColors.fg2,
              ),
            ),
          ),
          Expanded(
            child: Text(stage.note, style: const TextStyle(fontSize: 11.5, color: ShellColors.fg2)),
          ),
          SizedBox(
            width: 64,
            child: Text(
              status == StageStatus.done
                  ? '完成'
                  : status == StageStatus.running
                      ? '${ev?.percent ?? 0}%'
                      : '',
              style: mono(11, color),
            ),
          ),
        ],
      ),
    );
  }
}

/// 演示驱动：按固定节奏把 TaskStageChanged 事件注入事件通道（mock）。
///
/// 只做演示计时，无工序语义；真实事件由核心经 FFI 事件流下发。
class _DemoStageDriver {
  _DemoStageDriver(this.emit);

  final void Function(ShellEvent) emit;
  Timer? _timer;
  int _stageIdx = 0;
  int _pct = 0;

  static const _tick = Duration(milliseconds: 120);
  static const _step = 14;

  void start() {
    _reset();
    _emitCurrent();
    _timer = Timer.periodic(_tick, (_) => _tickOnce());
  }

  void restart() {
    _timer?.cancel();
    start();
  }

  void _reset() {
    _stageIdx = 0;
    _pct = 0;
    for (final s in demoStages) {
      emit(TaskStageChanged(stageId: s.id, status: StageStatus.waiting, percent: 0));
    }
  }

  void _emitCurrent() {
    emit(TaskStageChanged(
      stageId: demoStages[_stageIdx].id,
      status: StageStatus.running,
      percent: _pct,
    ));
  }

  void _tickOnce() {
    _pct += _step;
    if (_pct >= 100) {
      emit(TaskStageChanged(
        stageId: demoStages[_stageIdx].id,
        status: StageStatus.done,
        percent: 100,
      ));
      _stageIdx += 1;
      _pct = 0;
      if (_stageIdx >= demoStages.length) {
        _timer?.cancel();
        _timer = null;
        return;
      }
    }
    _emitCurrent();
  }

  void dispose() {
    _timer?.cancel();
  }
}
