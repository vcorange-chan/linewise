import 'dart:async';

import 'package:flutter/foundation.dart';

import '../rust/api/events.dart' as ffi_events;
import '../rust/api/handshake.dart' as ffi_handshake;
import 'commands.dart';
import 'events.dart';

/// 壳侧自持的传输面版本号（06 §3.4「握手各报各号」；不 import Rust
/// 生成常量，保证握手互验不是同义反复）。
const int kClientApiVersion = 2;

/// 引擎（Rust 核心）连接状态。
enum EngineStatus { connecting, ready, degraded }

/// FFI 对接层唯一入口：握手 → 订阅事件流 → 命令探针。
///
/// 职责边界：只做转发与折叠（事件 → 展示状态），不驻留任何业务规则；
/// 桥不可用时降级为「仅浏览」，不阻塞界面（ADR-U0-06 红线 1：不验证
/// 密钥、不查余额、无配置可进应用浏览导入）。
class BridgeController extends ChangeNotifier {
  BridgeController({
    Future<ffi_handshake.InitResponse> Function()? handshake,
    Stream<ffi_events.AppEvent> Function()? subscribe,
    Future<void> Function()? probe,
  }) : _handshakeCall =
           handshake ??
           (() => ffi_handshake.init(
             req: ffi_handshake.InitRequest(apiVersion: kClientApiVersion),
           )),
       _subscribeCall = subscribe ?? ffi_events.subscribeEvents,
       _probeCall = probe;

  final Future<ffi_handshake.InitResponse> Function() _handshakeCall;
  final Stream<ffi_events.AppEvent> Function() _subscribeCall;
  final Future<void> Function()? _probeCall;
  bool _disposed = false;
  bool _started = false;
  EngineStatus engine = EngineStatus.connecting;
  String? serverVersion;

  /// 降级提示文案（语义化，无技术术语——红线 3）。
  String degradeNotice = '';

  /// 工序阶段状态（stageId → 最新事件）。
  final Map<String, TaskStageChanged> stageById = {};

  /// 阶段事件尾部日志（最近 12 条，最新在前）。
  final List<String> stageLog = [];

  /// 命令发送出口（壳内组件经此发命令，不直连生成代码）。
  final CommandGateway commands = CommandGateway();

  StreamSubscription<ffi_events.AppEvent>? _ffiEvents;
  Timer? _pingTimer;

  /// 启动：握手 + 订阅。失败只降级，绝不阻塞 UI。
  Future<void> start() async {
    if (_disposed || _started) return;
    _started = true;
    await _handshake();
    // 探针与事件订阅仅在握手成功后启动（测试环境握手失败
    // → 零定时器、零订阅）。
    if (!_disposed && engine == EngineStatus.ready) {
      _subscribe();
      _pingTimer = Timer.periodic(const Duration(seconds: 5), (_) => _ping());
      await _ping();
    }
  }

  Future<void> _handshake() async {
    try {
      final resp = await _handshakeCall();
      if (_disposed) return;
      engine = EngineStatus.ready;
      serverVersion = resp.serverVersion;
      debugPrint(
        'SMOKE|init|ok|server=${resp.serverVersion}'
        '|api_version=${resp.apiVersion}|caps=${resp.capabilities.join(',')}',
      );
    } catch (e) {
      if (_disposed) return;
      engine = EngineStatus.degraded;
      degradeNotice =
          '部分处理功能暂不可用：界面可正常浏览。'
          '请重启应用或更新到最新版本。';
      debugPrint('SMOKE|init|fail|$e');
    }
    notifyListeners();
  }

  void _subscribe() {
    try {
      if (_disposed) return;
      _ffiEvents = _subscribeCall().listen((event) {
        switch (event) {
          case ffi_events.AppEvent_Echo(:final seq, :final payload):
            publish(EchoHeartbeat(seq, payload));
        }
      }, onError: (Object e) => debugPrint('SMOKE|event|error|$e'));
    } catch (e) {
      // RustLib 未初始化（如纯 widget 测试）——只记录，不崩壳。
      debugPrint('SMOKE|event|error|$e');
    }
  }

  Future<void> _ping() async {
    if (_disposed) return;
    try {
      if (_probeCall != null) {
        await _probeCall();
        return;
      }
      final pong = await commands.send(const PingCommand());
      final seq = (pong as ffi_handshake.Pong).seq;
      debugPrint('SMOKE|ping|seq=$seq');
    } catch (e) {
      debugPrint('SMOKE|ping|fail|$e');
    }
  }

  /// 事件折叠入口：FFI 事件与演示驱动共用同一通道（壳只渲染与转发）。
  void publish(ShellEvent event) {
    if (_disposed) return;
    switch (event) {
      // 心跳无 UI 状态：仅诊断日志，不驱动任何帧。
      case EchoHeartbeat(:final seq, :final payload):
        debugPrint('SMOKE|event|seq=$seq|payload=$payload');
      case TaskStageChanged():
        stageById[event.stageId] = event;
        stageLog.insert(
          0,
          '${stageName(event.stageId)} · ${switch (event.status) {
            StageStatus.waiting => '等待',
            StageStatus.running => '进行中',
            StageStatus.done => '完成',
          }} · ${event.percent}%',
        );
        if (stageLog.length > 12) stageLog.removeLast();
        debugPrint(
          'SMOKE|stage|${event.stageId}|${event.status.name}|${event.percent}',
        );
        notifyListeners();
    }
  }

  @override
  void dispose() {
    if (_disposed) return;
    _disposed = true;
    _ffiEvents?.cancel();
    _pingTimer?.cancel();
    super.dispose();
  }
}
