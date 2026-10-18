import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

class _SettingsApi implements WorkspaceApi {
  var failing = true;
  var calls = 0;
  var configureCalls = 0;
  @override
  Future<void> open(String _) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {
    configureCalls++;
    if (failing) throw StateError('injected runtime failure');
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    if (command.containsKey('course')) {
      return {'material_id': 'material', 'reading_only': true, 'sentences': []};
    }
    if (command.containsKey('review_queue_summary')) {
      return {
        'entries': [],
        'completed': {'new_cards': 0, 'review_cards': 0},
      };
    }
    return <dynamic>[];
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    calls++;
    return {'material_id': 'material'};
  }
}

void main() {
  test('uncertain service rollback blocks new and retried dispatch until settings save succeeds', () async {
    final parent = await Directory('build/test-settings')
        .create(recursive: true);
    final root = await parent.createTemp('controller-');
    final api = _SettingsApi();
    var serial = 0;
    var secrets = <String, String>{};
    final workspace = WorkspaceController(
      api: api,
      root: root,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () => 'id-${++serial}',
      ),
      loadSecrets: () async => Map.from(secrets),
      saveSecrets: (keys) async {
        secrets = Map.from(keys);
      },
    );
    final config = <String, dynamic>{'profiles': [], 'routes': {}};
    try {
      await workspace.saveSettings(config, {}, {});
      expect(workspace.notice, contains('重新保存服务设置'));
      await workspace.importSubtitle('pending.srt', 'en');
      await workspace.retry(const PendingWrite('existing', 'prepare', {}, 1));
      expect(api.calls, 0);
      expect(await workspace.outbox.pending(), isEmpty);
      api.failing = false;
      await workspace.saveSettings(config, {}, {});
      expect(workspace.notice, contains('已保存'));
      final configured = api.configureCalls;
      await workspace.importSubtitle('pending.srt', 'en');
      expect(api.calls, 1);
      await workspace.importSubtitle('next.srt', 'en');
      expect(api.calls, 2);
      expect(
        api.configureCalls,
        configured,
        reason: 'Business calls reuse the published configuration without configuring or validating it again',
      );
    } finally {
      workspace.dispose();
      final outbox = Directory('${root.path}/outbox');
      if (await outbox.exists()) await outbox.delete();
      final settings = File('${root.path}/settings.json');
      if (await settings.exists()) await settings.delete();
      await root.delete();
    }
  });
}
