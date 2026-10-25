import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/local_agent_control.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

class _Api implements WorkspaceApi {
  final queries = <Map<String, dynamic>>[];
  bool fail = false;
  @override
  Future<void> open(String databasePath) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {
    throw StateError('unexpected service configure');
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    throw StateError('unexpected write');
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    queries.add(command);
    if (fail) throw StateError('sensitive-value-must-never-be-logged');
    return {'fixture_only': true};
  }
}

class _Controller extends WorkspaceController {
  _Controller(Directory directory, _Api api)
    : super(
        api: api,
        root: directory,
        outbox: RequestOutbox(
          Directory('${directory.path}/outbox'),
          newId: () => 'test-only',
        ),
      ) {
    ready = true;
    serviceSettingsLoaded = true;
  }
  int imports = 0;
  int restores = 0;
  bool admit = true;
  @override
  Future<void> refreshProcessing() async {}
  @override
  Future<void> reloadServiceSettings() async {
    restores++;
  }

  @override
  Future<void> importAudio(
    String path,
    String language, {
    String? displayName,
    String? defaultDisplayName,
    String? preparationTargetLanguage,
  }) async {
    imports++;
    if (admit) lastSubmittedJobId = 'test-job-$imports';
  }
}

void main() {
  test('normal launch stays off; agent root cannot escape selected local directory', () {
    expect(LocalAgentOptions.parse([]), isNull);
    expect(LocalAgentOptions.parse(['unrelated']), isNull);
    if (!Platform.isWindows) return;
    expect(
      LocalAgentOptions.parse(['--agent-control-dir=D:/proof'])!.workspace.path
          .replaceAll('\\', '/'),
      'D:/proof/workspace',
    );
    for (final args in [
      ['--agent-workspace-root=D:/proof/workspace'],
      ['--agent-control-dir=relative'],
      ['--agent-control-dir=//server/share'],
      ['--agent-control-dir=D:/proof', '--agent-workspace-root=D:/other'],
      [
        '--agent-control-dir=D:/proof',
        '--agent-workspace-root=D:/proof/../other',
      ],
      ['--agent-control-dir=D:/proof', '--agent-control-dir=D:/other'],
    ]) {
      expect(() => LocalAgentOptions.parse(args), throwsFormatException);
    }
  });

  late Directory directory;
  late _Api api;
  late _Controller controller;
  late LocalAgentControl bridge;
  setUp(() async {
    directory = await Directory.systemTemp.createTemp('linewise-agent-test-');
    api = _Api();
    controller = _Controller(directory, api);
    bridge = LocalAgentControl(directory, controller, ShellNav(), {
      'approved.mp4',
    });
  });
  tearDown(() async {
    await bridge.close();
    controller.dispose();
    await directory.delete(recursive: true);
  });

  test(
    'approved import delegates once and shows the actual progress page',
    () async {
      final result = await bridge.execute('import_audio', {
        'source_path': 'approved.mp4',
      }) as Map;
      expect(controller.imports, 1);
      expect(result['request_id'], 'test-job-1');
      expect(bridge.nav.current, ShellPageId.progress);
      expect(api.queries, isEmpty);
    },
  );

  test(
    'unsettled course blocks the next import and configuration change',
    () async {
      controller.processingJobs = [
        {'state': 'awaiting_retry', 'request_id': 'old'},
      ];
      await expectLater(
        bridge.execute('import_audio', {'source_path': 'approved.mp4'}),
        throwsFormatException,
      );
      await expectLater(
        bridge.execute('reload_configuration', {}),
        throwsFormatException,
      );
      expect(controller.imports, 0);
      expect(controller.restores, 0);
      controller.processingJobs = [
        {'state': 'completed', 'request_id': 'old'},
      ];
      await bridge.execute('reload_configuration', {});
      expect(controller.restores, 1);
      expect(api.queries, isEmpty);
    },
  );

  test('missing admission receipt cannot be reported as submitted', () async {
    controller.admit = false;
    await expectLater(
      bridge.execute('import_audio', {'source_path': 'approved.mp4'}),
      throwsFormatException,
    );
    expect(controller.lastSubmittedJobId, isNull);
  });

  test(
    'only explicit sources and read commands can reach the shared API',
    () async {
      await expectLater(
        bridge.execute('import_audio', {'source_path': 'other.mp4'}),
        throwsFormatException,
      );
      await expectLater(
        bridge.execute('queue_submit', {'command': {}}),
        throwsFormatException,
      );
      await expectLater(
        bridge.execute('course', {'material_id': 'x', 'extra': true}),
        throwsFormatException,
      );
      await bridge.execute('queue_get', {'request_id': 'job'});
      expect(api.queries, [
        {
          'queue_get': {'request_id': 'job'},
        },
      ]);
      expect(controller.imports, 0);
    },
  );

  test(
    'claimed file never repeats dispatch and exceptions are sanitized',
    () async {
      await bridge.start();
      final request = File('${directory.path}/requests/once.json');
      final body = jsonEncode({
        'action': 'import_audio',
        'params': {'source_path': 'approved.mp4'},
      });
      await request.writeAsString(body);
      await bridge.poll();
      final response = File('${directory.path}/responses/once.json');
      expect((jsonDecode(await response.readAsString()) as Map)['ok'], true);
      await request.writeAsString(body);
      await bridge.poll();
      expect(controller.imports, 1);
      api.fail = true;
      await File('${directory.path}/requests/error.json').writeAsString(
        jsonEncode({
          'action': 'course',
          'params': {'material_id': 'x'},
        }),
      );
      await bridge.poll();
      final error = await File('${directory.path}/responses/error.json')
          .readAsString();
      expect(error, contains('agent.action_failed'));
      expect(error, isNot(contains('sensitive-value')));
      await bridge.close();
      // A new application process can advertise readiness in the same control root.
      await bridge.start();
      await bridge.poll();
      expect(controller.imports, 1);
    },
  );
}
