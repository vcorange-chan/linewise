/// linewise 极客壳 · 占位页（FFI 桥接骨架冒烟面）。
///
/// 只做三件事，零业务规则（判分/护栏/状态机一律在 Rust 侧）：
/// 1. `init` api_version 握手结果上屏；
/// 2. `subscribe_events` 事件流序号递增上屏（单调序号 + 轮询兜底留位）；
/// 3. `echo_subtitle` core DTO（serde 单源）过桥往返校验。
/// 冒烟证据同步 `debugPrint`（前缀 `SMOKE|`），供 builder 日志采集。
library;

import 'dart:async';

import 'package:flutter/material.dart';

import 'package:linewise_app/src/rust/api/echo.dart';
import 'package:linewise_app/src/rust/api/events.dart';
import 'package:linewise_app/src/rust/api/handshake.dart';
import 'package:linewise_app/src/rust/frb_generated.dart';

/// 壳侧自持的 FFI 传输面版本号（06 §3.4「握手各报各号」；不 import
/// Rust 生成常量，保证握手互验不是同义反复）。
const int kClientApiVersion = 1;

Future<void> main() async {
  await RustLib.init();
  runApp(const LinewiseApp());
}

class LinewiseApp extends StatelessWidget {
  const LinewiseApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'linewise geek-shell',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        brightness: Brightness.dark,
        scaffoldBackgroundColor: const Color(0xFF0A0E0C),
        fontFamily: 'Consolas',
      ),
      home: const ShellPage(),
    );
  }
}

class ShellPage extends StatefulWidget {
  const ShellPage({super.key});

  @override
  State<ShellPage> createState() => _ShellPageState();
}

class _ShellPageState extends State<ShellPage> {
  static const green = Color(0xFF8CE99A);
  static const amber = Color(0xFFE7C467);
  static const dim = Color(0xFF5C7A63);

  String _handshakeLine = 'init(api_version=$kClientApiVersion) …';
  String _dtoLine = 'echo_subtitle(Subtitle) …';
  String _pingLine = 'ping() …';
  final List<String> _eventTail = <String>[]; // 最近 6 条，最新在上
  BigInt? _lastEventSeq;
  int _eventCount = 0;

  StreamSubscription<AppEvent>? _events;
  Timer? _pingTimer;

  @override
  void initState() {
    super.initState();
    _handshake();
    _subscribe();
    _pingTimer = Timer.periodic(const Duration(seconds: 1), (_) async {
      final pong = await ping();
      if (mounted) setState(() => _pingLine = 'ping() → seq=${pong.seq}');
    });
    _dtoRoundtrip();
  }

  @override
  void dispose() {
    _events?.cancel();
    _pingTimer?.cancel();
    super.dispose();
  }

  Future<void> _handshake() async {
    try {
      final resp = await init(req: InitRequest(apiVersion: kClientApiVersion));
      debugPrint(
        'SMOKE|init|ok|server=${resp.serverVersion}'
        '|api_version=${resp.apiVersion}|caps=${resp.capabilities.join(',')}',
      );
      if (mounted) {
        setState(() {
          _handshakeLine =
              'init(api_version=$kClientApiVersion) → OK'
              ' server=${resp.serverVersion} api_version=${resp.apiVersion}'
              ' caps=[${resp.capabilities.join(', ')}]';
        });
      }
    } catch (e) {
      debugPrint('SMOKE|init|fail|$e');
      if (mounted) setState(() => _handshakeLine = 'init() → FAIL: $e');
    }
  }

  void _subscribe() {
    try {
      _events = subscribeEvents().listen((event) {
        switch (event) {
          case AppEvent_Echo(:final seq, :final payload):
            debugPrint('SMOKE|event|seq=$seq|payload=$payload');
            if (mounted) {
              setState(() {
                _lastEventSeq = seq;
                _eventCount += 1;
                _eventTail.insert(0, 'Echo{seq=$seq, payload="$payload"}');
                if (_eventTail.length > 6) _eventTail.removeLast();
              });
            }
        }
      }, onError: (Object e) => debugPrint('SMOKE|event|error|$e'));
    } catch (e) {
      // RustLib 未初始化（如纯 widget 测试）——只记录，不崩壳。
      debugPrint('SMOKE|event|error|$e');
    }
  }

  Future<void> _dtoRoundtrip() async {
    // 与 core spike S3 脚本同形的样本（1 cue / 1 词级挂点）；
    // u64 → BigInt（BigInt.from 非 const），字段级比对。
    final sample = Subtitle(
      cues: [
        SubtitleCue(
          id: BigInt.from(7),
          startMs: BigInt.zero,
          endMs: BigInt.from(900),
          text: 'hello world',
          words: [
            WordSpan(
              startMs: BigInt.zero,
              endMs: BigInt.from(400),
              text: 'hello',
              confidence: 0.9,
            ),
          ],
        ),
      ],
      lang: 'en',
    );
    try {
      final back = await echoSubtitle(
        req: EchoSubtitleRequest(subtitle: sample),
      );
      final ok =
          back.lang == sample.lang &&
          back.cues.length == sample.cues.length &&
          back.cues.first.id == BigInt.from(7) &&
          back.cues.first.startMs == BigInt.zero &&
          back.cues.first.endMs == BigInt.from(900) &&
          back.cues.first.text == 'hello world' &&
          back.cues.first.words.first.text == 'hello' &&
          back.cues.first.words.first.startMs == BigInt.zero &&
          back.cues.first.words.first.endMs == BigInt.from(400) &&
          (back.cues.first.words.first.confidence - 0.9).abs() < 1e-6;
      debugPrint(
        'SMOKE|echo_subtitle|roundtrip=${ok ? 'ok' : 'MISMATCH'}'
        '|lang=${back.lang}|cues=${back.cues.length}',
      );
      if (mounted) {
        setState(() {
          _dtoLine = ok
              ? 'echo_subtitle(Subtitle) → roundtrip OK'
                    ' (lang=${back.lang}, cues=1, words=1, conf=0.9)'
              : 'echo_subtitle(Subtitle) → MISMATCH';
        });
      }
    } catch (e) {
      debugPrint('SMOKE|echo_subtitle|fail|$e');
      if (mounted) setState(() => _dtoLine = 'echo_subtitle() → FAIL: $e');
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.all(16),
          children: [
            _line('linewise · geek-shell 占位页', color: amber, size: 18),
            _line(
              'ffi bridge skeleton · flutter_rust_bridge 2.13.0',
              color: dim,
            ),
            const SizedBox(height: 16),
            _section('01 handshake'),
            _line(_handshakeLine),
            const SizedBox(height: 16),
            _section('02 event stream（单调序号递增）'),
            _line(
              _lastEventSeq == null
                  ? 'subscribe_events() → waiting…'
                  : 'subscribe_events() → last_seq=$_lastEventSeq count=$_eventCount',
            ),
            ..._eventTail.map(_line),
            const SizedBox(height: 16),
            _section('03 liveness'),
            _line(_pingLine),
            const SizedBox(height: 16),
            _section('04 core dto roundtrip（serde 单源过桥）'),
            _line(_dtoLine),
          ],
        ),
      ),
    );
  }

  Widget _section(String title) => Padding(
    padding: const EdgeInsets.only(bottom: 4),
    child: _line(title, color: amber),
  );

  Widget _line(String text, {Color color = green, double size = 13}) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 1),
    child: SelectableText(
      text,
      style: TextStyle(color: color, fontSize: size, height: 1.35),
    ),
  );
}
