import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/service_availability.dart';

class _CheckingSettingsApi extends _SettingsApi
    implements ServiceAvailabilityCheck {
  int checks = 0;
  Map<String, dynamic>? checkedConfig;
  Map<String, String>? checkedKeys;
  Future<List<Map<String, dynamic>>> Function()? checkReply;

  @override
  Future<List<Map<String, dynamic>>> checkServices(
    Map<String, dynamic> config,
    Map<String, String> keys,
  ) async {
    checks++;
    checkedConfig = config;
    checkedKeys = keys;
    return checkReply == null ? [] : await checkReply!();
  }
}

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

Future<void> _deleteOwned(Directory root, Directory parent) async {
  final ownerPath = await parent.resolveSymbolicLinks();
  final targetPath = await root.resolveSymbolicLinks();
  if (!targetPath.startsWith('$ownerPath${Platform.pathSeparator}')) {
    throw StateError('Test cleanup escaped its own parent');
  }
  await root.delete(recursive: true);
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
      expect(first.notice, contains('设置已保存在这台设备'));
      expect(first.serviceAvailabilityNotice, contains('尚未检查'));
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

  for (final throwing in [false, true]) {
    test('explicit availability failure still publishes immutable settings; '
        'restart and business calls do not check again (throw=$throwing)', () async {
      final parent = await Directory('build/test-settings')
          .create(recursive: true);
      final root = await parent.createTemp('availability-');
      var keys = <String, String>{'unrelated-history': 'invalid\nold-key'};
      var serial = 0;
      WorkspaceController controller(_SettingsApi api) => WorkspaceController(
        api: api,
        root: root,
        outbox: RequestOutbox(
          Directory('${root.path}/outbox'),
          newId: () => 'check-${++serial}',
        ),
        loadSecrets: () async => Map.from(keys),
        saveSecrets: (value) async {
          keys = Map.from(value);
        },
      );
      final api = _CheckingSettingsApi()..failing = false;
      api.checkReply = () async {
        expect(await File('${root.path}/settings.json').exists(), isTrue);
        if (throwing) throw StateError('synthetic-secret-never-display');
        return [
          {
            'domain': 'chat',
            'profile_id': 'chat',
            'model': 'fixture-model',
            'uses': ['translate'],
            'status': 'failed',
            'code': 'service.authentication_failed',
            'message': 'Synthetic credential rejected',
            'http_status': 401,
            'provider_code': 'invalid_api_key',
          },
        ];
      };
      final first = controller(api);
      WorkspaceController? reopened;
      try {
        await first.saveSettings(
          {
            'profiles': [
              {
                'id': 'chat',
                'model': 'fixture-model',
                'endpoint': 'https://fixture.invalid/chat/completions',
                'credential_ref': 'draft-chat',
              },
            ],
            'routes': {'translate': 'chat'},
            'speech': {
              'schema_version': 1,
              'profiles': [
                {
                  'id': 'speech',
                  'provider_id': 'fixture',
                  'model': 'fixture-asr',
                  'credential_refs': {'api_key': 'draft-speech'},
                  'options': {},
                },
              ],
              'routes': {
                'file_asr': {'kind': 'cloud', 'profile_id': 'speech'},
              },
            },
          },
          {
            'draft-chat': 'new-chat-secret',
            'draft-speech': 'new-speech-secret',
          },
          {},
        );
        expect(api.checks, 1);
        final chatRef =
            first.serviceConfig['profiles'][0]['credential_ref'] as String;
        final speechRef =
            first.serviceConfig['speech']['profiles'][0]['credential_refs']['api_key']
                as String;
        expect(chatRef, startsWith('local-v1-'));
        expect(speechRef, startsWith('local-v1-'));
        expect(api.checkedKeys, {
          chatRef: 'new-chat-secret',
          speechRef: 'new-speech-secret',
        });
        expect(api.checkedConfig, first.serviceConfig);
        expect(first.notice, contains('已保存'));
        expect(first.notice, isNot(contains('synthetic-secret')));
        expect(first.serviceAvailabilityChecking, isFalse);
        expect(await first.outbox.pending(), isEmpty);
        if (throwing) {
          expect(first.serviceAvailabilityNotice, contains('联网检查未完成'));
        } else {
          expect(first.serviceAvailabilityResults.single['http_status'], 401);
        }
        await first.importSubtitle('after-failed-check.srt', 'en');
        expect(
          api.calls,
          1,
          reason: 'Failed check must not make configuration uncertain',
        );
        expect(api.checks, 1);
        final body = await File('${root.path}/settings.json').readAsString();
        expect(body, isNot(contains('new-chat-secret')));
        final nextApi = _CheckingSettingsApi()..failing = false;
        reopened = controller(nextApi);
        await reopened.start();
        expect(nextApi.checks, 0);
        expect(reopened.serviceConfig, first.serviceConfig);
        await reopened.importSubtitle('cold-start.srt', 'en');
        expect(nextApi.calls, 1);
        expect(nextApi.checks, 0);
        expect(await File('${root.path}/settings.json').readAsString(), body);
      } finally {
        first.dispose();
        reopened?.dispose();
        await _deleteOwned(root, parent);
      }
    });
  }

  for (final close in [false, true]) {
    test(
      'late check cannot repopulate results after ${close ? 'close' : 'leaving settings'}',
      () async {
        final parent = await Directory('build/test-settings')
            .create(recursive: true);
        final root = await parent.createTemp('check-epoch-');
        final reply = Completer<List<Map<String, dynamic>>>();
        final api = _CheckingSettingsApi()
          ..failing = false
          ..checkReply = () => reply.future;
        final workspace = WorkspaceController(
          api: api,
          root: root,
          outbox: RequestOutbox(
            Directory('${root.path}/outbox'),
            newId: () => 'unused',
          ),
        );
        try {
          final save = workspace.saveSettings(
            {'profiles': [], 'routes': {}},
            {},
            {},
          );
          for (var attempt = 0; attempt < 100 && api.checks == 0; attempt++) {
            await Future<void>.delayed(const Duration(milliseconds: 2));
          }
          expect(api.checks, 1);
          expect(workspace.serviceAvailabilityChecking, isTrue);
          expect(workspace.notice, contains('设置已保存'));
          await workspace.saveSettings({'profiles': [], 'routes': {}}, {}, {});
          expect(
            api.checks,
            1,
            reason: 'Busy duplicate save must not launch another check',
          );
          Future<void>? closing;
          if (close) {
            closing = workspace.close();
          } else {
            workspace.invalidateServiceAvailabilityCheck();
          }
          reply.complete([
            {'status': 'available', 'model': 'late-old-model'},
          ]);
          await save;
          await closing;
          expect(workspace.serviceAvailabilityChecking, isFalse);
          expect(workspace.serviceAvailabilityResults, isEmpty);
          if (!close) {
            api.checkReply = () async => [
              {'status': 'failed', 'model': 'new-model'},
            ];
            await workspace.saveSettings(
              {'profiles': [], 'routes': {}},
              {},
              {},
            );
            expect(api.checks, 2);
            expect(
              workspace.serviceAvailabilityResults.single['model'],
              'new-model',
            );
          }
        } finally {
          workspace.dispose();
          await _deleteOwned(root, parent);
        }
      },
    );
  }
}
