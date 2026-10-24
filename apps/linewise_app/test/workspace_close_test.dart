import 'dart:async';
import 'dart:io';
import 'dart:ui' show AppExitResponse, AppExitType;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/bridge/bridge.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:linewise_app/src/workspace/session_lifetime.dart';

class _ExitTestBinding extends AutomatedTestWidgetsFlutterBinding {
  Future<AppExitResponse> Function(AppExitType type, int exitCode)? requestExit;

  @override
  Future<AppExitResponse> exitApplication(
    AppExitType type, [
    int exitCode = 0,
  ]) =>
      requestExit?.call(type, exitCode) ??
      super.exitApplication(type, exitCode);
}

class _Api implements WorkspaceApi, WorkspaceSessionOwner {
  int closes = 0;
  int opens = 0;
  int configures = 0;
  final writes = <PendingWrite>[];
  final queries = <Map<String, dynamic>>[];
  final opened = Completer<void>();
  final configured = Completer<void>();
  Completer<void>? openReply;
  Completer<void>? configureReply;
  Future<void> Function()? closeBody;
  Future<dynamic> Function(PendingWrite)? writeBody;
  Future<dynamic> Function(Map<String, dynamic>)? queryBody;

  @override
  Future<void> open(String path) async {
    opens++;
    if (!opened.isCompleted) opened.complete();
    await openReply?.future;
  }

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> keys,
  ) async {
    configures++;
    if (!configured.isCompleted) configured.complete();
    await configureReply?.future;
  }

  @override
  Future<void> closeSession() async {
    closes++;
    await closeBody?.call();
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    queries.add(command);
    if (queryBody != null) return queryBody!(command);
    if (command.containsKey('learning_settings')) {
      return {'desired_retention': 0.9};
    }
    if (command.containsKey('review_queue_summary')) return {'entries': []};
    if (command.containsKey('queue_snapshot')) {
      return {'jobs': <dynamic>[], 'queue_depth': 0};
    }
    return <dynamic>[];
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    writes.add(request);
    return writeBody?.call(request) ?? {'request_id': request.id};
  }
}

class _Device implements PlaybackDevice {
  int disposals = 0;
  Completer<void>? reply;
  final entered = Completer<void>();
  bool failFirstDispose = false;
  @override
  Future<void> apply(Map<String, dynamic> view) async {}
  @override
  Widget buildVideo() => const SizedBox();
  @override
  Future<void> dispose() async {
    disposals++;
    if (!entered.isCompleted) entered.complete();
    if (failFirstDispose && disposals == 1) {
      throw StateError('synthetic pre-release cleanup failure');
    }
    await reply?.future;
  }
}

class _FailingProgressOutbox extends RequestOutbox {
  _FailingProgressOutbox(super.directory)
    : super(newId: () => 'durable-on-retry');
  bool failing = true;
  @override
  Future<PendingWrite> begin(
    String route,
    Map<String, dynamic> payload, {
    WriteReceiptKind receiptKind = WriteReceiptKind.businessResult,
    String? displayName,
    String? defaultDisplayName,
  }) {
    if (failing && route == 'save_playback') {
      return Future.error(const FileSystemException('synthetic flush failure'));
    }
    return super.begin(
      route,
      payload,
      receiptKind: receiptKind,
      displayName: displayName,
      defaultDisplayName: defaultDisplayName,
    );
  }
}

Future<Directory> _directory() async {
  final parent = await Directory('build/test-workspace-close')
      .create(recursive: true);
  return parent.createTemp('case-');
}

WorkspaceController _controller(
  Directory root,
  _Api api, {
  _Device? device,
  Future<void> Function(File)? deleteIntent,
  Future<Map<String, String>> Function()? loadSecrets,
}) {
  var id = 0;
  return WorkspaceController(
    api: api,
    root: root,
    device: device,
    queueProcessing: true,
    loadSecrets: loadSecrets,
    outbox: RequestOutbox(
      Directory('${root.path}/outbox'),
      newId: () =>
          '019a0000-0000-7000-8000-${(++id).toString().padLeft(12, '0')}',
      deleteIntent: deleteIntent,
    ),
  );
}

Future<Map<String, dynamic>> _requestExit(WidgetTester tester) async {
  final bytes = await TestDefaultBinaryMessengerBinding
      .instance
      .defaultBinaryMessenger
      .handlePlatformMessage(
        'flutter/platform',
        const JSONMethodCodec().encodeMethodCall(
          const MethodCall('System.requestAppExit'),
        ),
        null,
      );
  return Map<String, dynamic>.from(
    const JSONMethodCodec().decodeEnvelope(bytes!) as Map,
  );
}

// The cached Shell creation Future belongs to pumpWidget's fake zone. Real IO
// alone cannot settle its newly-added listeners; the test must also pump it.
class _ExitReply {
  _ExitReply(Future<Map<String, dynamic>> response) {
    response.then<void>(
      (value) {
        result = value;
        done = true;
      },
      onError: (Object value, StackTrace trace) {
        error = value;
        stack = trace;
        done = true;
      },
    );
  }
  bool done = false;
  Map<String, dynamic>? result;
  Object? error;
  StackTrace? stack;
}

Future<_ExitReply> _beginExit(WidgetTester tester) async =>
    (await tester.runAsync(() async => _ExitReply(_requestExit(tester))))!;

Future<void> _advanceExit(WidgetTester tester) async {
  await tester.pump();
  await tester.runAsync(
    () => Future<void>.delayed(const Duration(milliseconds: 1)),
  );
  await tester.pump();
}

Future<Map<String, dynamic>> _receiveExit(
  WidgetTester tester,
  _ExitReply reply,
) async {
  final wait = Stopwatch()..start();
  while (!reply.done && wait.elapsed < const Duration(seconds: 10)) {
    await _advanceExit(tester);
  }
  if (!reply.done) {
    throw TimeoutException(
      'No actual platform exit response',
      const Duration(seconds: 10),
    );
  }
  if (reply.error != null) {
    Error.throwWithStackTrace(reply.error!, reply.stack!);
  }
  return reply.result!;
}

void _windowsTest(String name, WidgetTesterCallback callback) => testWidgets(
  name,
  callback,
  variant: TargetPlatformVariant.only(TargetPlatform.windows),
);

void _androidTest(String name, WidgetTesterCallback callback) => testWidgets(
  name,
  callback,
  variant: TargetPlatformVariant.only(TargetPlatform.android),
);

void main() {
  final binding = _ExitTestBinding();
  test(
    'dispatch seal joins accepted calls without replacing successful results',
    () async {
      final gate = SessionDispatchGate();
      final response = Completer<String>();
      final accepted = gate.run(() => response.future);
      gate.seal();
      expect(
        () => gate.run(() async => 'new dispatch'),
        throwsA(isA<WorkspaceClosing>()),
      );
      var drained = false;
      final drain = gate.drain().then((_) => drained = true);
      await Future<void>.delayed(Duration.zero);
      expect(drained, false);
      response.complete('actual successful original response');
      expect(await accepted, 'actual successful original response');
      await drain;
      expect(drained, true);
    },
  );

  test(
    'native owner waits only for open before issuing close, and cannot reopen',
    () async {
      final open = Completer<void>();
      final stop = Completer<void>();
      var stops = 0;
      final api = NativeWorkspaceApi(
        platformIsAndroid: false,
        openNativeSession: ({required dbPath}) => open.future,
        closeNativeSession: () {
          stops++;
          return stop.future;
        },
      );
      final opening = api.open('synthetic.sqlite');
      final closing = api.closeSession();
      expect(identical(closing, api.closeSession()), true);
      await Future<void>.delayed(Duration.zero);
      expect(stops, 0);
      open.complete();
      await opening;
      await Future<void>.delayed(Duration.zero);
      expect(stops, 1);
      expect(
        () => api.open('another.sqlite'),
        throwsA(isA<WorkspaceClosing>()),
      );
      stop.complete();
      await closing;
      expect(
        () => api.query({'library': {}}),
        throwsA(isA<WorkspaceClosing>()),
      );
    },
  );

  test(
    'unopened native owner never closes a different global session',
    () async {
      var stops = 0;
      final api = NativeWorkspaceApi(
        closeNativeSession: () async {
          stops++;
        },
      );
      await api.closeSession();
      expect(stops, 0);
      expect(() => api.open('late.sqlite'), throwsA(isA<WorkspaceClosing>()));
    },
  );

  test(
    'failed open never acquires permission to close another owner',
    () async {
      var closes = 0;
      final api = NativeWorkspaceApi(
        openNativeSession: ({required dbPath}) async =>
            throw StateError('another owner is open'),
        closeNativeSession: () async {
          closes++;
        },
      );
      await expectLater(
        api.open('different-workspace.sqlite'),
        throwsStateError,
      );
      await api.closeSession();
      expect(closes, 0);
    },
  );

  test(
    'native cleanup failure is retryable without unsealing dispatch',
    () async {
      var attempts = 0;
      final api = NativeWorkspaceApi(
        openNativeSession: ({required dbPath}) async {},
        closeNativeSession: () async {
          if (++attempts == 1) {
            throw StateError('synthetic native wait failure');
          }
        },
      );
      await api.open('retry-close.sqlite');
      await expectLater(api.closeSession(), throwsStateError);
      expect(
        () => api.query({'library': {}}),
        throwsA(isA<WorkspaceClosing>()),
      );
      await api.closeSession();
      expect(attempts, 2);
    },
  );

  test(
    'legacy continuation cannot dispatch after its begin-operation reply',
    () async {
      final begin = Completer<void>();
      final entered = Completer<void>();
      final api = NativeWorkspaceApi(
        platformIsAndroid: false,
        openNativeSession: ({required dbPath}) async {},
        closeNativeSession: () async {},
        beginNativeOperation: ({required requestId}) {
          entered.complete();
          return begin.future;
        },
      );
      await api.open('legacy.sqlite');
      final write = api.write(
        const PendingWrite('legacy-uuid', 'attach', {}, 1),
      );
      final refused = expectLater(write, throwsA(isA<WorkspaceClosing>()));
      await entered.future;
      final close = api.closeSession();
      begin.complete();
      await refused;
      await close;
      // An actual native.attachAudio would require FFI; reaching it would fail
      // differently. The original continuation instead stops at its lifetime gate.
    },
  );

  test(
    'unknown queue ACK cannot turn into a new submit after session close',
    () async {
      final lookup = Completer<dynamic>();
      final commands = <String>[];
      final api = NativeWorkspaceApi(
        platformIsAndroid: false,
        openNativeSession: ({required dbPath}) async {},
        closeNativeSession: () async {},
        readCommand: (command) async {
          commands.add(command.keys.single);
          return lookup.future;
        },
      );
      await api.open('queued.sqlite');
      final write = api.write(
        const PendingWrite('same-original-uuid', 'queue_prepare', {}, 1),
      );
      final refused = expectLater(write, throwsA(isA<WorkspaceClosing>()));
      final close = api.closeSession();
      lookup.complete(null);
      await refused;
      await close;
      expect(commands, ['queue_get']);
    },
  );

  test(
    'close sends native stop before ASR join, preserves original pending UUID',
    () async {
      final root = await _directory();
      final api = _Api();
      final writeEntered = Completer<void>();
      final unfinished = Completer<dynamic>();
      api.writeBody = (_) {
        writeEntered.complete();
        return unfinished.future;
      };
      api.closeBody = () async =>
          unfinished.completeError(const WorkspaceClosing());
      final controller = _controller(root, api);
      try {
        await controller.start();
        final run = controller.importSubtitle('synthetic.srt', 'en');
        await writeEntered.future;
        await controller.close();
        await run;
        expect(api.closes, 1);
        final pending = await controller.outbox.pending();
        expect(pending.single.id, api.writes.single.id);
        expect(api.writes.single.route, 'queue_import');
        await controller.retry(pending.single);
        await controller.importSubtitle('not-admitted.srt', 'en');
        expect(api.writes.length, 1);
      } finally {
        controller.dispose();
        await root.delete(recursive: true);
      }
    },
  );

  test('accepted successful response finishes durable receipt before close completes', () async {
    final root = await _directory();
    final api = _Api();
    final device = _Device();
    final entered = Completer<void>();
    final response = Completer<dynamic>();
    final receiptEntered = Completer<void>();
    final receiptRelease = Completer<void>();
    api.writeBody = (_) {
      entered.complete();
      return response.future;
    };
    final controller = _controller(
      root,
      api,
      device: device,
      deleteIntent: (file) async {
        receiptEntered.complete();
        await receiptRelease.future;
        await file.delete();
      },
    );
    try {
      await controller.start();
      final run = controller.importSubtitle('synthetic.srt', 'en');
      await entered.future;
      var closed = false;
      final close = controller.close().then((_) => closed = true);
      expect(controller.closing, true);
      expect(controller.notice, '正在保存并关闭，请稍候。');
      expect(identical(controller.close(), controller.close()), true);
      response.complete({'request_id': api.writes.single.id});
      await receiptEntered.future;
      expect(
        await File('${root.path}/outbox/${api.writes.single.id}.ack').exists(),
        true,
      );
      expect(closed, false);
      receiptRelease.complete();
      await run;
      await close;
      expect(await controller.outbox.pending(), isEmpty);
      expect(api.writes.length, 1);
      controller.dispose();
      expect(device.disposals, 1);
    } finally {
      if (!receiptRelease.isCompleted) receiptRelease.complete();
      await root.delete(recursive: true);
    }
  });

  test('settings action already reading secrets settles before closing, no late configure', () async {
    final root = await _directory();
    final api = _Api();
    final secretsEntered = Completer<void>();
    final secrets = Completer<Map<String, String>>();
    final controller = _controller(
      root,
      api,
      loadSecrets: () {
        secretsEntered.complete();
        return secrets.future;
      },
    );
    try {
      await controller.start();
      final save = controller.saveSettings(
        {'profiles': [], 'routes': {}},
        {},
        {},
      );
      await secretsEntered.future;
      var closed = false;
      final close = controller.close().then((_) => closed = true);
      await Future<void>.delayed(Duration.zero);
      expect(api.closes, 1);
      expect(closed, false);
      secrets.complete({});
      await save;
      await close;
      expect(
        api.configures,
        1,
      ); // Startup only, no publication/rollback to a new session.
      expect(await File('${root.path}/settings.json').exists(), false);
    } finally {
      controller.dispose();
      await root.delete(recursive: true);
    }
  });

  test('bookmark queued before close becomes durable Pending without late dispatch', () async {
    final root = await _directory();
    final api = _Api();
    final firstEntered = Completer<void>();
    final firstReply = Completer<dynamic>();
    api.writeBody = (_) {
      firstEntered.complete();
      return firstReply.future;
    };
    api.closeBody = () async => firstReply.complete({});
    final controller = _controller(root, api);
    try {
      await controller.start();
      controller.course = {'material_id': 'bookmark-course', 'sentences': []};
      var position = 100;
      api.queryBody = (_) async => {
        'material_id': 'bookmark-course',
        'sentence_id': 'sentence',
        'generation': 1,
        'mode': 'continuous',
        'pending_mode': null,
        'playing': false,
        'rate': 1.0,
        'position_ms': position,
        'audio_path': null,
        'source_path': null,
        'progress_dirty': true,
      };
      await controller.playbackIntent({'snapshot': {}});
      await firstEntered.future;
      position = 200;
      await controller.playbackIntent({'snapshot': {}});
      await controller.close();
      final pending = await controller.outbox.pending();
      expect(api.writes.length, 1);
      expect(pending.single.id, isNot(api.writes.single.id));
      expect(pending.single.route, 'save_playback');
      expect(pending.single.payload['position_ms'], 200);
      expect(pending.single.payload['material_id'], 'bookmark-course');
    } finally {
      controller.dispose();
      await root.delete(recursive: true);
    }
  });

  _windowsTest('bookmark persistence failure vetoes real platform exit', (
    tester,
  ) async {
    final root = (await tester.runAsync(_directory))!;
    final api = _Api();
    late _FailingProgressOutbox outbox;
    final controller = (await tester.runAsync(() async {
      outbox = _FailingProgressOutbox(Directory('${root.path}/outbox'));
      final controller = WorkspaceController(
        api: api,
        root: root,
        queueProcessing: true,
        outbox: outbox,
      );
      await controller.start();
      await controller.refresh();
      controller.course = {'material_id': 'bookmark-course', 'sentences': []};
      api.queryBody = (_) async => {
        'material_id': 'bookmark-course',
        'sentence_id': 'sentence',
        'mode': 'continuous',
        'rate': 1.0,
        'position_ms': 200,
        'audio_path': null,
        'source_path': null,
        'progress_dirty': true,
      };
      await controller.playbackIntent({'snapshot': {}});
      await controller.flushPlaybackProgress();
      return controller;
    }))!;
    final bridge = BridgeController(
      handshake: () async => throw StateError('synthetic offline'),
    );
    await tester.pumpWidget(
      MaterialApp(
        home: ShellPage(workspace: controller, bridge: bridge),
      ),
    );
    expect(await _receiveExit(tester, await _beginExit(tester)), {
      'response': 'cancel',
    });
    expect(controller.notice, contains('关闭尚未完成'));
    outbox.failing = false;
    expect(await _receiveExit(tester, await _beginExit(tester)), {
      'response': 'exit',
    });
    final pending = (await tester.runAsync(outbox.pending))!;
    expect(pending.single.id, 'durable-on-retry');
    expect(pending.single.payload['position_ms'], 200);
    expect(api.writes, isEmpty);
    await tester.pumpWidget(const SizedBox());
    controller.dispose();
    bridge.dispose();
    await tester.runAsync(() => root.delete(recursive: true));
  });

  _windowsTest('factory failure before native open does not trap the window', (
    tester,
  ) async {
    final bridge = BridgeController(
      handshake: () async => throw StateError('synthetic offline'),
    );
    await tester.pumpWidget(
      MaterialApp(
        home: ShellPage(
          workspaceFactory: () async =>
              throw const FileSystemException('support directory unavailable'),
          bridge: bridge,
        ),
      ),
    );
    expect(await _receiveExit(tester, await _beginExit(tester)), {
      'response': 'exit',
    });
    await tester.pumpWidget(const SizedBox());
    bridge.dispose();
  });

  _windowsTest('real exit message waits for cleanup, repeated X joins once', (
    tester,
  ) async {
    final root = (await tester.runAsync(_directory))!;
    final api = _Api();
    final stop = Completer<void>();
    api.closeBody = () => stop.future;
    final device = _Device()..reply = Completer<void>();
    final controller = _controller(root, api, device: device);
    await tester.runAsync(() async {
      await controller.start();
      await controller.refresh();
    });
    final bridge = BridgeController(
      handshake: () async => throw StateError('synthetic offline'),
    );
    await tester.pumpWidget(
      MaterialApp(
        home: ShellPage(workspace: controller, bridge: bridge),
      ),
    );
    final a = await _beginExit(tester);
    final b = await _beginExit(tester);
    await _advanceExit(tester);
    expect(api.closes, 1);
    expect(a.done, false);
    final closePanel = find.byKey(const ValueKey('workspace-close-status'));
    expect(closePanel, findsOneWidget);
    expect(
      find.descendant(of: closePanel, matching: find.text('正在关闭')),
      findsOneWidget,
    );
    expect(
      find.descendant(
        of: closePanel,
        matching: find.byType(LinearProgressIndicator),
      ),
      findsOneWidget,
    );
    expect(find.byKey(const ValueKey('retry-workspace-close')), findsNothing);
    await tester.runAsync(() async {
      stop.complete();
    });
    await _advanceExit(tester);
    expect(a.done, false);
    await tester.runAsync(() async {
      device.reply!.complete();
    });
    expect(await _receiveExit(tester, a), {'response': 'exit'});
    expect(await _receiveExit(tester, b), {'response': 'exit'});
    expect(device.disposals, 1);
    await tester.pumpWidget(const SizedBox());
    controller.dispose();
    bridge.dispose();
    await tester.runAsync(() => root.delete(recursive: true));
  });

  _windowsTest(
    'exit failure shows global notice and retries through normal platform exit',
    (tester) async {
      final root = (await tester.runAsync(_directory))!;
      final api = _Api()
        ..closeBody = () async => throw StateError('synthetic cleanup failure');
      final controller = _controller(root, api);
      await tester.runAsync(() async {
        await controller.start();
        await controller.refresh();
        api.queryBody = (_) async => {
          'jobs': <dynamic>[],
          'queue_depth': 0,
          'runtime_notice': '处理引擎已停止，原任务保留。',
          'runtime_failure': {
            'code': 'runtime.fixture_future_code',
            'message': '保存队列结果失败。',
          },
        };
        await controller.refreshProcessing();
        api.queryBody = (_) async => throw StateError('private SQL/path/key');
        await controller.refreshProcessing();
      });
      final queriesBeforeClose = api.queries.length;
      final bridge = BridgeController(
        handshake: () async => throw StateError('synthetic offline'),
      );
      await tester.pumpWidget(
        MaterialApp(
          home: ShellPage(workspace: controller, bridge: bridge),
        ),
      );
      expect(await _receiveExit(tester, await _beginExit(tester)), {
        'response': 'cancel',
      });
      await tester.pump();
      final closePanel = find.byKey(const ValueKey('workspace-close-status'));
      expect(closePanel, findsOneWidget);
      expect(
        find.descendant(of: closePanel, matching: find.text('关闭尚未完成')),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: closePanel,
          matching: find.text(controller.notice!),
        ),
        findsOneWidget,
      );
      expect(controller.notice, contains('保存队列结果失败。'));
      expect(controller.notice, contains('诊断码：runtime.fixture_future_code'));
      expect(controller.notice, isNot(contains('private SQL/path/key')));
      expect(api.queries.length, queriesBeforeClose);
      expect(
        find.descendant(
          of: closePanel,
          matching: find.byType(LinearProgressIndicator),
        ),
        findsNothing,
      );
      _ExitReply? retry;
      var exitRequests = 0;
      // Flutter's test binding otherwise returns cancel before sending any
      // platform message. Record the real button's exit request, then emulate
      // the engine's response through the actual incoming platform channel so
      // every normal exit observer still runs.
      binding.requestExit = (type, exitCode) {
        exitRequests++;
        expect(type, AppExitType.cancelable);
        expect(exitCode, 0);
        final response = _requestExit(tester);
        retry = _ExitReply(response);
        return response.then(
          (value) => value['response'] == 'exit'
              ? AppExitResponse.exit
              : AppExitResponse.cancel,
        );
      };
      addTearDown(() => binding.requestExit = null);
      final queriesBeforeRetry = api.queries.length;
      await tester.tap(find.byKey(const ValueKey('retry-workspace-close')));
      await _advanceExit(tester);
      expect(exitRequests, 1);
      expect(retry, isNotNull);
      expect(await _receiveExit(tester, retry!), {'response': 'cancel'});
      await tester.pump();
      expect(controller.notice, contains('保存队列结果失败。'));
      expect(controller.notice, contains('诊断码：runtime.fixture_future_code'));
      expect(
        find.descendant(
          of: closePanel,
          matching: find.text(controller.notice!),
        ),
        findsOneWidget,
      );
      expect(api.queries.length, queriesBeforeRetry);
      api.closeBody = () async {};
      await tester.tap(find.byKey(const ValueKey('retry-workspace-close')));
      await _advanceExit(tester);
      expect(exitRequests, 2);
      expect(await _receiveExit(tester, retry!), {'response': 'exit'});
      expect(api.closes, 3);
      expect(api.queries.length, queriesBeforeRetry);
      expect(api.writes, isEmpty);
      await tester.pumpWidget(const SizedBox());
      controller.dispose();
      bridge.dispose();
      await tester.runAsync(() => root.delete(recursive: true));
    },
  );

  test('startup configure never delays sending native close', () async {
    final root = await _directory();
    final api = _Api()..configureReply = Completer<void>();
    api.closeBody = () async =>
        api.configureReply!.completeError(const WorkspaceClosing());
    final controller = _controller(root, api);
    try {
      final start = controller.start();
      await api.configured.future;
      await controller.close();
      await start;
      expect(api.closes, 1);
      expect(controller.ready, false);
    } finally {
      controller.dispose();
      await root.delete(recursive: true);
    }
  });

  test('device cleanup failure may retry while business admission stays sealed', () async {
    final root = await _directory();
    final api = _Api();
    final device = _Device()..failFirstDispose = true;
    final controller = _controller(root, api, device: device);
    try {
      await controller.start();
      await expectLater(controller.close(), throwsStateError);
      expect(controller.closing, true);
      await controller.close();
      expect(device.disposals, 2);
      // The transport owner is idempotent in production; this fake deliberately
      // records attempts. Controller never reopens or dispatches a business call.
      expect(api.opens, 1);
      expect(api.writes, isEmpty);
    } finally {
      controller.dispose();
      await root.delete(recursive: true);
    }
  });

  _windowsTest(
    'late already-open factory owner closes after shell is unmounted',
    (tester) async {
      final root = (await tester.runAsync(_directory))!;
      final api = _Api();
      final controller = _controller(root, api);
      await tester.runAsync(() async {
        await controller.start();
        await controller.refresh();
      });
      final creation = Completer<WorkspaceController>();
      final bridge = BridgeController(
        handshake: () async => throw StateError('synthetic offline'),
      );
      await tester.pumpWidget(
        MaterialApp(
          home: ShellPage(
            workspaceFactory: () => creation.future,
            bridge: bridge,
          ),
        ),
      );
      // Isolate this owner's deliberate unmount from Flutter's copied global
      // observer list, which also contains the disposable EditableText listener.
      // Actual platform-message exit coverage remains in the preceding controls.
      final shell =
          tester.state(find.byType(ShellPage)) as WidgetsBindingObserver;
      final reply = (await tester.runAsync(
        () async => _ExitReply(
          shell.didRequestAppExit().then(
            (response) => {'response': response.name},
          ),
        ),
      ))!;
      await tester.pumpWidget(const SizedBox());
      creation.complete(controller);
      expect(await _receiveExit(tester, reply), {'response': 'exit'});
      expect(api.closes, 1);
      expect(api.opens, 1);
      bridge.dispose();
      await tester.runAsync(() => root.delete(recursive: true));
    },
  );

  _androidTest(
    'Android paused and request-exit never close process-owned workspace',
    (tester) async {
      final root = (await tester.runAsync(_directory))!;
      final api = _Api();
      final controller = _controller(root, api);
      await tester.runAsync(() async {
        await controller.start();
        await controller.refresh();
      });
      final bridge = BridgeController(
        handshake: () async => throw StateError('synthetic offline'),
      );
      await tester.pumpWidget(
        MaterialApp(
          home: ShellPage(workspace: controller, bridge: bridge),
        ),
      );
      Future<void> lifecycle(AppLifecycleState state) async {
        await tester.runAsync(() async {
          await TestDefaultBinaryMessengerBinding
              .instance
              .defaultBinaryMessenger
              .handlePlatformMessage(
                'flutter/lifecycle',
                const StringCodec().encodeMessage(state.toString()),
                null,
              );
        });
        await tester.pump();
      }

      await lifecycle(AppLifecycleState.paused);
      expect(tester.binding.lifecycleState, AppLifecycleState.paused);
      expect(await _receiveExit(tester, await _beginExit(tester)), {
        'response': 'exit',
      });
      expect(api.closes, 0);
      expect(controller.closing, isFalse);
      await lifecycle(AppLifecycleState.resumed);
      expect(tester.binding.lifecycleState, AppLifecycleState.resumed);
      expect(api.closes, 0);
      await tester.pumpWidget(const SizedBox());
      await tester.runAsync(controller.close);
      controller.dispose();
      bridge.dispose();
      await tester.runAsync(() => root.delete(recursive: true));
    },
  );
}
