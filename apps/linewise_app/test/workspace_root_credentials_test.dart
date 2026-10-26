import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/main.dart' as entry;
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:linewise_app/src/workspace/settings_store.dart';

Map<String, dynamic> config(String reference) => {
  'profiles': [
    {
      'id': 'selected',
      'endpoint': 'https://fixture.invalid/chat/completions',
      'model': 'fixture-model',
      'credential_ref': reference,
      'timeout_ms': 1000,
    },
  ],
  'routes': {'text_processing': 'selected'},
};

void main() {
  test(
    'Windows ENV lookup preserves published chat and speech reference names',
    () {
      final services = config('Kimi_API_KEY');
      services['speech'] = {
        'profiles': [
          {
            'id': 'speech',
            'credential_refs': {'app_id': 'Doubao_App_ID'},
          },
        ],
      };
      expect(
        resolveRuntimeServiceSecrets(services, const {}, const {
          'KIMI_API_KEY': 'synthetic-chat',
          'DOUBAO_APP_ID': 'synthetic-speech',
          'UNSELECTED': 'unused',
        }, windowsEnvironment: true),
        {'Kimi_API_KEY': 'synthetic-chat', 'Doubao_App_ID': 'synthetic-speech'},
      );
      expect(services['profiles'][0]['credential_ref'], 'Kimi_API_KEY');
    },
  );

  test('Vault stays exact and takes precedence over case-insensitive ENV', () {
    final services = config('Kimi_API_KEY');
    final vault = {'Kimi_API_KEY': 'synthetic-vault', 'KIMI_API_KEY': 'other'};
    final environment = {'KIMI_API_KEY': 'synthetic-env'};
    expect(
      resolveRuntimeServiceSecrets(
        services,
        vault,
        environment,
        windowsEnvironment: true,
      ),
      {'Kimi_API_KEY': 'synthetic-vault'},
    );
    expect(
      resolveRuntimeServiceSecrets(
        services,
        const {'KIMI_API_KEY': 'other'},
        const {},
        windowsEnvironment: true,
      ),
      isEmpty,
    );
    expect(vault, {'Kimi_API_KEY': 'synthetic-vault', 'KIMI_API_KEY': 'other'});
    expect(environment, {'KIMI_API_KEY': 'synthetic-env'});
  });

  test(
    'Windows ENV cannot case-fold an immutable Vault credential version',
    () {
      const reference = 'local-v1-Mixed';
      final services = config(reference);
      expect(
        resolveRuntimeServiceSecrets(services, const {}, const {
          'LOCAL-V1-MIXED': 'synthetic-env',
        }, windowsEnvironment: true),
        isEmpty,
      );
      expect(
        resolveRuntimeServiceSecrets(
          services,
          const {reference: 'synthetic-vault'},
          const {'LOCAL-V1-MIXED': 'synthetic-env'},
          windowsEnvironment: true,
        ),
        {reference: 'synthetic-vault'},
      );
    },
  );

  test('non-Windows ENV lookup remains case-sensitive', () {
    final services = config('Kimi_API_KEY');
    expect(
      resolveRuntimeServiceSecrets(services, const {}, const {
        'KIMI_API_KEY': 'synthetic-upper',
      }, windowsEnvironment: false),
      isEmpty,
    );
    expect(
      resolveRuntimeServiceSecrets(services, const {}, const {
        'KIMI_API_KEY': 'synthetic-upper',
        'Kimi_API_KEY': 'synthetic-exact',
      }, windowsEnvironment: false),
      {'Kimi_API_KEY': 'synthetic-exact'},
    );
  });
  test(
    'ordinary data-root selection never enables agent or ENV fallback',
    () async {
      expect(entry.workspaceRootFromArguments([]), isNull);
      if (!Platform.isWindows) return;
      expect(
        entry
            .workspaceRootFromArguments([
              '--workspace-root=D:/acceptance/workspace',
            ])!
            .path
            .replaceAll('\\', '/'),
        'D:/acceptance/workspace',
      );
      for (final args in [
        ['--workspace-root=relative'],
        ['--workspace-root=//server/share'],
        ['--workspace-root=D:/one', '--workspace-root=D:/two'],
      ]) {
        expect(
          () => entry.workspaceRootFromArguments(args),
          throwsFormatException,
        );
      }
      final directory = await Directory.systemTemp.createTemp(
        'linewise-normal-root-',
      );
      final controller = await createLocalWorkspace(rootOverride: directory);
      expect(controller.root.path, directory.path);
      expect(
        (controller.api as NativeWorkspaceApi).environmentSecrets,
        isEmpty,
      );
      expect(await Directory('${directory.path}/requests').exists(), isFalse);
      controller.dispose();
      await directory.delete(recursive: true);
    },
  );

  test(
    'native runtime resolves only current refs, with Vault taking precedence',
    () async {
      Map<String, dynamic>? sent;
      final api = NativeWorkspaceApi(
        environmentSecrets: {
          'CURRENT': 'env-value',
          'OTHER': 'not-selected',
          'KIMI_API_KEY': 'synthetic-native-env',
        },
        configureNativeServices:
            ({required String configJson, required String secretsJson}) async {
              sent = jsonDecode(secretsJson) as Map<String, dynamic>;
            },
      );
      await api.configure(config('CURRENT'), {
        'CURRENT': 'vault-value',
        'HISTORICAL': 'old',
      });
      expect(sent, {'CURRENT': 'vault-value'});
      await api.configure(config('CURRENT'), {});
      expect(sent, {'CURRENT': 'env-value'});
      if (Platform.isWindows) {
        await api.configure(config('Kimi_API_KEY'), {});
        expect(sent, {'Kimi_API_KEY': 'synthetic-native-env'});
      }
    },
  );

  test('environment-only key becomes a normal immutable Vault version on explicit save', () async {
    final directory = await Directory.systemTemp.createTemp(
      'linewise-env-vault-',
    );
    final settings = File('${directory.path}/settings.json');
    final services = config('ENV_REF');
    await settings.writeAsString(
      jsonEncode({'services': services, 'preferences': {}}),
    );
    var vault = <String, String>{};
    final store = SettingsStore(
      file: settings,
      newId: () => '019a0000-0000-7000-8000-000000000999',
      loadSecrets: () async => Map<String, String>.from(vault),
      saveSecrets: (values) async {
        vault = Map<String, String>.from(values);
      },
      configure: (config, keys) async {
        expect(
          resolveRuntimeServiceSecrets(config, keys, const {}).values,
          contains('fixture-secret-value'),
        );
      },
    );
    final publication = await store.save(
      previousServices: services,
      services: services,
      secrets: resolveRuntimeServiceSecrets(services, vault, {
        'ENV_REF': 'fixture-secret-value',
      }),
      preferences: {},
    );
    final reference =
        (publication.services['profiles'] as List).single['credential_ref']
            as String;
    expect(reference, startsWith('local-v1-'));
    expect(reference, isNot('ENV_REF'));
    expect(vault[reference], 'fixture-secret-value');
    expect(
      resolveRuntimeServiceSecrets(publication.services, vault, const {}),
      {reference: 'fixture-secret-value'},
    );
    expect(
      await settings.readAsString(),
      isNot(contains('fixture-secret-value')),
    );
    await directory.delete(recursive: true);
  });
}
