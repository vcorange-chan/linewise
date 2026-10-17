import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

class Api implements WorkspaceApi {
  final configured = <Map<String, dynamic>>[];
  final keys = <Map<String, String>>[];
  var writes = 0;
  @override
  Future<void> open(String path) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {
    configured.add(jsonDecode(jsonEncode(config)) as Map<String, dynamic>);
    keys.add(Map.of(secrets));
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    if (command.containsKey('learning_settings')) {
      return {'desired_retention': 0.9};
    }
    if (command.containsKey('review_queue_summary')) {
      return {'entries': <dynamic>[]};
    }
    return <Map<String, dynamic>>[];
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    writes++;
    return {};
  }
}

void main() {
  late Directory root;
  late WorkspaceController controller;
  late Api api;
  var secretLoads = 0;
  setUp(() async {
    root = await Directory('build/test-workspace-start')
        .create(recursive: true);
    root = await root.createTemp('start-');
    api = Api();
    secretLoads = 0;
    controller = WorkspaceController(
      api: api,
      root: root,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () => 'unused',
      ),
      loadSecrets: () async {
        secretLoads++;
        return {'key-ref': 'synthetic-key'};
      },
    );
  });
  tearDown(() async {
    controller.dispose();
    await root.delete(recursive: true);
  });

  test('new workspace explicitly completes empty configuration before worker activation', () async {
    await controller.start();
    expect(controller.ready, true);
    expect(api.configured, [
      {'profiles': <dynamic>[], 'routes': <String, dynamic>{}},
    ]);
    expect(api.keys, [<String, String>{}]);
    expect(secretLoads, 0);
    expect(controller.notice, isNull);
    expect(await File('${root.path}/settings.json').exists(), false);
  });

  test('existing settings configure only their saved value and load referenced secrets', () async {
    final saved = {
      'profiles': [
        {'id': 'saved', 'credential_ref': 'key-ref'},
      ],
      'routes': {'group_fragments': 'saved'},
    };
    await File('${root.path}/settings.json').writeAsString(
      jsonEncode({
        'services': saved,
        'preferences': {'local': true},
      }),
    );
    await controller.start();
    expect(api.configured, [saved]);
    expect(api.keys, [
      {'key-ref': 'synthetic-key'},
    ]);
    expect(secretLoads, 1);
    expect(controller.preferences, {'local': true});
    expect(controller.ready, true);
  });

  test('corrupt settings never publish defaults; browsing remains open and new dispatch waits for repair', () async {
    final file = File('${root.path}/settings.json');
    await file.writeAsString('{broken');
    await controller.start();
    expect(api.configured, isEmpty);
    expect(secretLoads, 0);
    expect(controller.ready, true);
    expect(controller.notice, contains('本地资料仍可浏览'));
    expect(await file.readAsString(), '{broken');
    await controller.importSubtitle('unopened.srt', 'en');
    expect(api.writes, 0);
    expect(await controller.outbox.pending(), isEmpty);
  });
}
