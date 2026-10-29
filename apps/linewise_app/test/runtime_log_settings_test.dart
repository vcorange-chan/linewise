import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/pages/settings_page.dart';
import 'package:linewise_app/src/workspace/client_runtime_log.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/processing_jobs.dart';
import 'package:linewise_app/src/workspace/ui.dart';

const _contents =
    '{"event":"runtime_failure","code":"processing.worker_exited"}\n'
    '{"event":"session_closed"}\n';
const _private = 'private exception and key must not reach the page';

class _Log implements ClientRuntimeLog {
  int reads = 0;
  bool failRead = false;
  @override
  bool get enabled => true;
  @override
  void record(
    ClientLogEvent event, {
    String? code,
    String? requestId,
    int? httpStatus,
    String? vendorRequestId,
    String? vendorCode,
    int? wsCloseCode,
    String? wsMessageType,
    String? pausePhase,
    int? pauseElapsedMs,
    String? pauseFailureKind,
  }) {}
  @override
  Future<String> read() async {
    reads++;
    if (failRead) throw StateError(_private);
    return _contents;
  }
}

class _Api implements WorkspaceApi {
  int queries = 0, writes = 0;
  @override
  Future<void> open(String _) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {}
  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    queries++;
    return [];
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    writes++;
    return {};
  }
}

class _Picker extends FilePickerPlatform {
  String? fileName, mimeType;
  Uint8List? bytes;
  Uri? destination;
  bool failing = false;
  int saves = 0;
  @override
  Future<Uri?> saveFile({
    required String fileName,
    required Uint8List bytes,
    required String mimeType,
    String? dialogTitle,
    String? initialDirectory,
    Function(FilePickerStatus)? onFileSaving,
    WindowsOptions windowsOptions = const WindowsOptions(),
    LinuxOptions linuxOptions = const LinuxOptions(),
    WebOptions webOptions = const WebOptions(),
  }) async {
    saves++;
    this.fileName = fileName;
    this.bytes = bytes;
    this.mimeType = mimeType;
    if (failing) throw StateError(_private);
    return destination;
  }
}

void main() {
  late Directory directory;
  late WorkspaceController controller;
  late _Api api;
  late _Log log;
  late _Picker picker;
  late FilePickerPlatform previous;
  setUp(() async {
    directory = await Directory('build/test-runtime-log-settings')
        .create(recursive: true);
    directory = await directory.createTemp('case-');
    api = _Api();
    log = _Log();
    picker = _Picker();
    previous = FilePickerPlatform.instance;
    FilePickerPlatform.instance = picker;
    controller =
        WorkspaceController(
            api: api,
            root: directory,
            runtimeLog: log,
            outbox: RequestOutbox(
              Directory('${directory.path}/outbox'),
              newId: () => 'unused',
            ),
          )
          ..ready = true
          ..serviceSettingsLoaded = true
          ..learningSettingsLoaded = true;
  });
  tearDown(() async {
    FilePickerPlatform.instance = previous;
    controller.dispose();
    final parent = await Directory('build/test-runtime-log-settings')
        .resolveSymbolicLinks();
    final target = await directory.resolveSymbolicLinks();
    if (!target.startsWith('$parent${Platform.pathSeparator}')) {
      throw StateError('Test cleanup escaped');
    }
    await directory.delete(recursive: true);
  });
  Future<void> show(WidgetTester tester) async {
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(1400, 5000);
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: WorkspaceScope(
            notifier: controller,
            child: const SettingsPage(),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
  }

  Finder button(String key) => find.byKey(ValueKey(key));

  testWidgets(
    'view is explicit, read-only and shows the local log without dispatch',
    (tester) async {
      await show(tester);
      expect(log.reads, 0);
      await tester.tap(button('view-runtime-log'));
      await tester.pumpAndSettle();
      expect(
        find.byKey(const ValueKey('runtime-log-contents')),
        findsOneWidget,
      );
      expect(
        find.text(
          '{"event":"runtime_failure","code":"processing.worker_exited"}',
        ),
        findsOneWidget,
      );
      expect(find.text('{"event":"session_closed"}'), findsOneWidget);
      expect(log.reads, 1);
      expect(api.queries, 0);
      expect(api.writes, 0);
      expect(picker.saves, 0);
      await tester.tap(find.text('关闭'));
      await tester.pumpAndSettle();
      await tester.pumpWidget(const SizedBox());
    },
  );
  for (final destination in [
    Uri.file('D:/selected/log.jsonl'),
    Uri.parse('content://documents/chosen-log'),
  ]) {
    testWidgets(
      'export passes exact bytes to the shared save picker for ${destination.scheme}',
      (tester) async {
        picker.destination = destination;
        await show(tester);
        await tester.tap(button('export-runtime-log'));
        await tester.pumpAndSettle();
        expect(picker.saves, 1);
        expect(picker.fileName, 'linewise-runtime-log.jsonl');
        expect(utf8.decode(picker.bytes!), _contents);
        expect(picker.mimeType, 'text/plain');
        expect(find.text('运行日志已保存到所选位置。'), findsOneWidget);
        expect(api.queries, 0);
        expect(api.writes, 0);
        await tester.pumpWidget(const SizedBox());
      },
    );
  }
  testWidgets('failed reads show a fixed notice and never invoke export', (
    tester,
  ) async {
    log.failRead = true;
    await show(tester);
    await tester.tap(button('export-runtime-log'));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('runtime-log-notice')), findsOneWidget);
    expect(find.textContaining(_private), findsNothing);
    expect(picker.saves, 0);
    expect(controller.notice, '运行日志暂时无法读取，请稍后重试。');
    await tester.pumpWidget(const SizedBox());
  });
  testWidgets(
    'cancel and picker failure do not report a false export success',
    (tester) async {
      await show(tester);
      await tester.tap(button('export-runtime-log'));
      await tester.pumpAndSettle();
      expect(find.text('已取消导出。'), findsOneWidget);
      picker.failing = true;
      await tester.tap(button('export-runtime-log'));
      await tester.pumpAndSettle();
      expect(find.text('运行日志未能导出，请稍后重试。'), findsOneWidget);
      expect(find.textContaining(_private), findsNothing);
      expect(api.writes, 0);
      await tester.pumpWidget(const SizedBox());
    },
  );
  testWidgets(
    'friendly presentation keeps explicit view and export available',
    (tester) async {
      controller.dispose();
      controller =
          WorkspaceController(
              api: api,
              root: directory,
              runtimeLog: log,
              technicalDetails: false,
              outbox: RequestOutbox(
                Directory('${directory.path}/outbox'),
                newId: () => 'unused',
              ),
            )
            ..ready = true
            ..serviceSettingsLoaded = true
            ..learningSettingsLoaded = true;
      controller.serviceAvailabilityResults = [
        {
          'domain': 'chat',
          'profile_id': 'fixture',
          'model': 'fixture',
          'uses': <dynamic>[],
          'status': 'failed',
          'message': _private,
          'code': 'asr.invalid_response',
        },
      ];
      await show(tester);
      expect(find.textContaining('asr.invalid_response'), findsNothing);
      expect(find.textContaining(_private), findsNothing);
      expect(find.textContaining('服务验证失败，请检查设置后重试。'), findsOneWidget);
      expect(
        tester.widget<OutlinedButton>(button('view-runtime-log')).onPressed,
        isNotNull,
      );
      expect(
        tester.widget<OutlinedButton>(button('export-runtime-log')).onPressed,
        isNotNull,
      );
      expect(log.reads, 0);
      await tester.pumpWidget(const SizedBox());
    },
  );
  testWidgets(
    'friendly task cards hide vendor text while retaining fixed recovery guidance',
    (tester) async {
      controller.dispose();
      controller = WorkspaceController(
        api: api,
        root: directory,
        runtimeLog: log,
        technicalDetails: false,
        outbox: RequestOutbox(
          Directory('${directory.path}/outbox'),
          newId: () => 'unused',
        ),
      );
      controller.processingJobs = [
        {
          'request_id': '019a0000-0000-7000-8000-000000000001',
          'operation': 'audio_source',
          'enqueue_seq': 1,
          'state': 'needs_manual',
          'stage': 'asr',
          'failure': {
            'kind': 'provider',
            'code': 'asr.invalid_response',
            'details': {
              'http_status': 429,
              'vendor_code': '45000081',
              'ws_message_type': '15',
              'ws_close_code': 1011,
              'request_id': '20261019122259BD4768E5D47463603BB2',
              'message': _private,
            },
          },
          'allowed_actions': <dynamic>[],
        },
      ];
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: ProcessingJobsPanel(workspace: controller),
            ),
          ),
        ),
      );
      expect(find.textContaining('制课未完成。原任务与已保存结果保留'), findsOneWidget);
      expect(find.textContaining(_private), findsNothing);
      expect(find.textContaining('45000081'), findsNothing);
      expect(
        find.textContaining('20261019122259BD4768E5D47463603BB2'),
        findsNothing,
      );
      expect(find.textContaining('HTTP 429'), findsNothing);
      expect(find.textContaining('WS 消息：15'), findsNothing);
      expect(find.textContaining('asr.invalid_response'), findsNothing);
      await tester.pumpWidget(const SizedBox());
    },
  );
}
