import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

class _SettingsApi implements WorkspaceApi {
  var failing = true;
  var calls = 0;
  var configureCalls = 0;
  Map<String, String> configuredKeys = {};
  Map<String, dynamic> configuredConfig = {};
  @override
  Future<void> open(String _) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {
    configureCalls++;
    configuredConfig = Map.from(config);
    configuredKeys = Map.from(secrets);
    if (failing) throw StateError('injected runtime failure');
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    if (command.containsKey('learning_settings')) {
      return {'desired_retention': .9, 'study_limits': {}};
    }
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
  test(
    'cold start combines optional speech without rewriting either saved domain',
    () async {
      final parent = await Directory('build/test-settings')
          .create(recursive: true);
      final root = await parent.createTemp('speech-start-');
      final file = File('${root.path}/settings.json');
      final speech = {
        'schema_version': 1,
        'profiles': [
          {
            'id': 'speech-saved',
            'provider_id': 'fixture-provider',
            'model': 'fixture-file',
            'credential_refs': {'api_key': 'speech-version'},
            'options': <String, dynamic>{},
          },
        ],
        'routes': {
          'file_asr': {'kind': 'cloud', 'profile_id': 'speech-saved'},
          'dictation_asr': {'kind': 'disabled'},
        },
      };
      final body = jsonEncode({
        'services': {'profiles': [], 'routes': {}},
        'preferences': {'whisper_model': 'old-local'},
        'speech': speech,
      });
      await file.writeAsString(body, flush: true);
      final api = _SettingsApi()..failing = false;
      final workspace = WorkspaceController(
        api: api,
        root: root,
        outbox: RequestOutbox(
          Directory('${root.path}/outbox'),
          newId: () => 'unused',
        ),
        loadSecrets: () async => {'speech-version': 'synthetic-speech-secret'},
      );
      try {
        await workspace.start();
        expect(workspace.serviceConfig['speech'], speech);
        expect(api.configuredConfig['speech'], speech);
        expect(api.configuredConfig['profiles'], isEmpty);
        expect(api.configuredKeys['speech-version'], 'synthetic-speech-secret');
        expect(workspace.preferences['whisper_model'], 'old-local');
        expect(await file.readAsString(), body);
        expect(api.configureCalls, 1);
      } finally {
        workspace.dispose();
        await file.delete();
        final outbox = Directory('${root.path}/outbox');
        if (await outbox.exists()) await outbox.delete();
        await root.delete();
      }
    },
  );
  test('saved service settings and immutable key reference survive a fresh controller', () async {
    final parent = await Directory('build/test-settings')
        .create(recursive: true);
    final root = await parent.createTemp('cold-start-');
    var keys = <String, String>{};
    var serial = 0;
    WorkspaceController controller(_SettingsApi api) => WorkspaceController(
      api: api,
      root: root,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () => 'id-${++serial}',
      ),
      loadSecrets: () async => Map.from(keys),
      saveSecrets: (value) async {
        keys = Map.from(value);
      },
    );
    final firstApi = _SettingsApi()..failing = false;
    final first = controller(firstApi);
    var firstDisposed = false;
    WorkspaceController? reopened;
    try {
      await first.saveSettings(
        {
          'profiles': [
            {
              'id': 'chosen',
              'endpoint': 'https://example.invalid/v1/chat/completions',
              'model': 'selected-model',
              'credential_ref': 'draft-key',
              'timeout_ms': 120000,
            },
          ],
          'routes': {'group_fragments': 'chosen', 'translate': 'chosen'},
        },
        {'draft-key': 'synthetic-api-key'},
        {
          'whisper_model': 'saved-small',
          'local_alignment_model_path': 'private/ctc.onnx',
          'local_acoustic_model_path': 'private/silero.onnx',
          'alignment_model_path': 'legacy/ctc.pth',
        },
      );
      expect(first.notice, contains('服务配置校验通过'));
      final body = await File('${root.path}/settings.json').readAsString();
      final saved = jsonDecode(body) as Map;
      expect(body, isNot(contains('synthetic-api-key')));
      final reference =
          saved['services']['profiles'][0]['credential_ref'] as String;
      expect(reference, isNot('draft-key'));
      first.dispose();
      firstDisposed = true;

      final nextApi = _SettingsApi()..failing = false;
      reopened = controller(nextApi);
      await reopened.start();
      expect(reopened.serviceSettingsLoaded, isTrue);
      expect(reopened.serviceConfig['profiles'][0]['model'], 'selected-model');
      expect(reopened.serviceConfig['routes']['group_fragments'], 'chosen');
      expect(reopened.serviceConfig['routes']['translate'], 'chosen');
      expect(reopened.preferences['whisper_model'], 'saved-small');
      expect(reopened.localAlignmentModelPath, 'private/ctc.onnx');
      expect(reopened.localAcousticModelPath, 'private/silero.onnx');
      expect(reopened.preferences['alignment_model_path'], 'legacy/ctc.pth');
      expect(nextApi.configuredKeys[reference], 'synthetic-api-key');
      expect(nextApi.configureCalls, 1);
      final configured = nextApi.configureCalls;
      await reopened.importSubtitle('next.srt', 'en');
      expect(nextApi.calls, 1);
      expect(
        nextApi.configureCalls,
        configured,
        reason: 'After cold-start configuration, business calls reuse it',
      );
    } finally {
      if (!firstDisposed) first.dispose();
      reopened?.dispose();
      final parentPath = await parent.resolveSymbolicLinks();
      final rootPath = await root.resolveSymbolicLinks();
      if (!rootPath.startsWith('$parentPath${Platform.pathSeparator}')) {
        throw StateError('Test cleanup escaped its own parent');
      }
      await root.delete(recursive: true);
    }
  });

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
