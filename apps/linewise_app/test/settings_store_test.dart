import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/settings_store.dart';

Map<String, dynamic> config(String endpoint, [String reference = 'key']) => {
  'profiles': [
    {
      'id': 'primary',
      'endpoint': endpoint,
      'model': 'model',
      'credential_ref': reference,
    },
  ],
  'routes': {'group_fragments': 'primary'},
};
String reference(Map<String, dynamic> config) =>
    (config['profiles'] as List).single['credential_ref'] as String;

Map<String, dynamic> speech() => {
  'schema_version': 1,
  'profiles': [
    {
      'id': 'primary', // Deliberately the same ID as the chat profile.
      'provider_id': 'fixture-provider',
      'model': 'fixture-speech',
      'credential_refs': {'api_key': 'speech-key', 'client_key': 'client-key'},
      'options': {'resource': 'preserved'},
    },
  ],
  'routes': {
    'file_asr': {'kind': 'cloud', 'profile_id': 'primary'},
    'dictation_asr': {'kind': 'disabled'},
  },
};

void main() {
  test('FRB backtrace preserves known public codes but never exposes unknown errors', () {
    final failure = SettingsValidationFailure.fromNativeMessage(
      'settings.independent_model_required\n\nStack backtrace:\n0: native stack',
    );
    expect(failure?.message, '可选批次核对配置后须选择与文稿整理不同的模型。');
    expect(
      SettingsValidationFailure.fromNativeMessage(
        'unknown synthetic-secret settings.independent_model_required',
      ),
      isNull,
    );
    expect(
      SettingsValidationFailure.fromNativeMessage(
        'settings.independent_model_required extra synthetic-secret\n\nStack backtrace:\n0: native stack',
      ),
      isNull,
    );
  });
  late Directory root;
  late File file;
  late Map<String, String> secure;
  late Map<String, dynamic> runtime;
  late Map<String, String> runtimeKeys;
  late Map<String, dynamic> old;
  var serial = 0;
  SettingsStore store({
    ConfigureServices? configure,
    PublishSettingsFile? publish,
    Future<void> Function(Map<String, String>)? save,
  }) => SettingsStore(
    file: file,
    newId: () => 'version-${++serial}',
    loadSecrets: () async => Map.from(secure),
    saveSecrets:
        save ??
        (keys) async {
          secure = Map.from(keys);
        },
    configure:
        configure ??
        (value, keys) async {
          runtime = value;
          runtimeKeys = Map.from(keys);
        },
    publishFile: publish,
  );
  Future<SettingsPublication> change(SettingsStore store) => store.save(
    previousServices: old,
    services: config('https://new.example'),
    secrets: {'key': 'new-secret'},
    preferences: {'model_path': 'new-model'},
  );
  setUp(() async {
    root = await Directory('build/test-settings').create(recursive: true);
    root = await root.createTemp('publication-');
    file = File('${root.path}/settings.json');
    old = config('https://old.example');
    runtime = old;
    secure = {'key': 'old-secret'};
    runtimeKeys = Map.from(secure);
    await file.writeAsString(jsonEncode({'services': old, 'preferences': {}}));
  });
  tearDown(() async {
    // Delete only files created by this test. No recursive workspace cleanup.
    await for (final item in root.list()) {
      if (item is File) await item.delete();
    }
    await root.delete();
  });
  test(
    'unchanged legacy save keeps the original two-field JSON bytes',
    () async {
      final before = await file.readAsBytes();
      final saved = await store().save(
        previousServices: old,
        services: old,
        secrets: {},
        preferences: {},
      );
      expect(await file.readAsBytes(), before);
      expect(saved.services.containsKey('speech'), isFalse);
      expect(reference(saved.services), 'key');
    },
  );
  test('speech roles rotate immutably in the same publication and reopen separately from chat', () async {
    old = {...old, 'speech': speech()};
    secure.addAll({'speech-key': 'old-speech', 'client-key': 'old-client'});
    final chat = Map<String, dynamic>.from(old)..remove('speech');
    await file.writeAsString(
      jsonEncode({
        'services': chat,
        'preferences': {},
        'speech': old['speech'],
      }),
    );
    final input = jsonDecode(jsonEncode(old)) as Map<String, dynamic>;
    final saved = await store().save(
      previousServices: old,
      services: input,
      secrets: {'speech-key': 'new-speech'},
      preferences: {},
    );
    final refs =
        saved.services['speech']['profiles'][0]['credential_refs'] as Map;
    expect(reference(saved.services), 'key');
    expect(refs['api_key'], isNot('speech-key'));
    expect(refs['client_key'], 'client-key');
    expect(secure['speech-key'], 'old-speech');
    expect(secure['key'], 'old-secret');
    expect(secure[refs['api_key']], 'new-speech');
    expect(runtime['speech'], saved.services['speech']);
    expect(
      input,
      old,
      reason: 'Publication must not mutate caller configuration',
    );
    final body = await file.readAsString();
    final disk = jsonDecode(body) as Map<String, dynamic>;
    expect((disk['services'] as Map).containsKey('speech'), isFalse);
    expect(disk['speech'], saved.services['speech']);
    expect(body, isNot(contains('old-speech')));
    expect(body, isNot(contains('new-speech')));
    final reopened = {
      ...Map<String, dynamic>.from(disk['services'] as Map),
      'speech': disk['speech'],
    };
    final again = await store().save(
      previousServices: reopened,
      services: reopened,
      secrets: {},
      preferences: {},
    );
    expect(again.services, reopened);
    expect(await file.readAsString(), body);
  });
  test(
    'failed combined publication preserves both old domains and their keys',
    () async {
      old = {...old, 'speech': speech()};
      runtime = old;
      secure.addAll({'speech-key': 'old-speech', 'client-key': 'old-client'});
      runtimeKeys = Map.from(secure);
      final chat = Map<String, dynamic>.from(old)..remove('speech');
      await file.writeAsString(
        jsonEncode({
          'services': chat,
          'preferences': {},
          'speech': old['speech'],
        }),
      );
      final before = await file.readAsBytes();
      await expectLater(
        store(
          publish: (_, _) async {
            throw const FileSystemException('controlled publication failure');
          },
        ).save(
          previousServices: old,
          services: old,
          secrets: {'key': 'new-chat', 'speech-key': 'new-speech'},
          preferences: {},
        ),
        throwsA(
          isA<SettingsPublicationFailure>().having(
            (e) => e.runtimeUncertain,
            'old registry restored',
            false,
          ),
        ),
      );
      expect(await file.readAsBytes(), before);
      expect(runtime, old);
      expect(runtimeKeys['key'], 'old-secret');
      expect(runtimeKeys['speech-key'], 'old-speech');
      expect(secure['key'], 'old-secret');
      expect(secure['speech-key'], 'old-speech');
      expect(secure.values, containsAll(['new-chat', 'new-speech']));
    },
  );
  test(
    'success publishes an immutable credential version and survives reopen',
    () async {
      final saved = await change(store());
      final nextRef = reference(saved.services);
      expect(nextRef, isNot('key'));
      expect(secure['key'], 'old-secret');
      expect(secure[nextRef], 'new-secret');
      expect(runtimeKeys[reference(runtime)], 'new-secret');
      final persisted = jsonDecode(await file.readAsString()) as Map;
      expect(persisted['services'], saved.services);
      expect((await file.readAsString()).contains('new-secret'), false);
      expect((await file.readAsString()).contains('old-secret'), false);
      final reopenedRef = reference(
        Map<String, dynamic>.from(persisted['services'] as Map),
      );
      expect(secure[reopenedRef], 'new-secret');
      expect(await root.list().length, 1);
    },
  );
  test(
    'known configuration rejection keeps its public reason and the saved file',
    () async {
      final before = await file.readAsString();
      await expectLater(
        change(
          store(
            configure: (value, keys) async {
              if (value['profiles'][0]['endpoint'] == 'https://new.example') {
                throw const SettingsValidationFailure(
                  'settings.independent_model_required',
                );
              }
              runtime = value;
              runtimeKeys = Map.from(keys);
            },
          ),
        ),
        throwsA(
          isA<SettingsPublicationFailure>()
              .having(
                (e) => e.validationMessage,
                'public reason',
                '可选批次核对配置后须选择与文稿整理不同的模型。',
              )
              .having((e) => e.runtimeUncertain, 'old runtime restored', false),
        ),
      );
      expect(await file.readAsString(), before);
      expect(runtime, old);
      expect(runtimeKeys['key'], 'old-secret');
    },
  );
  test(
    'failed rename retains old endpoint/key and restores the runtime',
    () async {
      final before = await file.readAsString();
      await expectLater(
        change(
          store(
            publish: (_, _) async {
              throw const FileSystemException('injected');
            },
          ),
        ),
        throwsA(
          isA<SettingsPublicationFailure>().having(
            (e) => e.runtimeUncertain,
            'runtime restored',
            false,
          ),
        ),
      );
      expect(await file.readAsString(), before);
      expect(runtime, old);
      expect(runtimeKeys['key'], 'old-secret');
      expect(secure['key'], 'old-secret');
      expect(
        secure.values,
        contains('new-secret'),
      ); // Orphan safe version, never old-ref overwrite.
      expect(await root.list().length, 1);
    },
  );
  test(
    'secure storage failure cannot switch runtime or publish settings',
    () async {
      final before = await file.readAsString();
      await expectLater(
        change(
          store(
            save: (_) async {
              throw StateError('injected');
            },
          ),
        ),
        throwsA(isA<SettingsPublicationFailure>()),
      );
      expect(await file.readAsString(), before);
      expect(runtime, old);
      expect(secure, {'key': 'old-secret'});
    },
  );
  test(
    'configure can fail after switching and is explicitly rolled back',
    () async {
      final before = await file.readAsString();
      await expectLater(
        change(
          store(
            configure: (value, keys) async {
              runtime = value;
              runtimeKeys = Map.from(keys);
              if (value['profiles'][0]['endpoint'] == 'https://new.example') {
                throw StateError('injected');
              }
            },
          ),
        ),
        throwsA(
          isA<SettingsPublicationFailure>().having(
            (e) => e.runtimeUncertain,
            'restored',
            false,
          ),
        ),
      );
      expect(await file.readAsString(), before);
      expect(runtime, old);
      expect(runtimeKeys['key'], 'old-secret');
    },
  );
  test(
    'unknown rename result reads the committed bytes instead of reverting',
    () async {
      final saved = await change(
        store(
          publish: (staged, current) async {
            await staged.rename(current.path);
            throw const FileSystemException('lost acknowledgement');
          },
        ),
      );
      expect(runtime, saved.services);
      expect(
        (jsonDecode(await file.readAsString()) as Map)['services'],
        saved.services,
      );
      expect(runtimeKeys[reference(runtime)], 'new-secret');
    },
  );
  test(
    'rollback failure is explicit and never overwrites old credential',
    () async {
      await expectLater(
        change(
          store(
            configure: (value, keys) async {
              runtime = value;
              runtimeKeys = Map.from(keys);
              throw StateError('injected');
            },
          ),
        ),
        throwsA(
          isA<SettingsPublicationFailure>().having(
            (e) => e.runtimeUncertain,
            'unsafe runtime',
            true,
          ),
        ),
      );
      expect(
        reference((jsonDecode(await file.readAsString()) as Map)['services']),
        'key',
      );
      expect(secure['key'], 'old-secret');
    },
  );
  test(
    'unchanged credentials retain service identity even with a stale form ref',
    () async {
      final instance = store();
      final first = await change(instance);
      final currentRef = reference(first.services);
      final second = await instance.save(
        previousServices: first.services,
        services: config('https://new.example'),
        secrets: {'key': 'new-secret'},
        preferences: {},
      );
      expect(reference(second.services), currentRef);
      final withoutReenteringKey = await instance.save(
        previousServices: second.services,
        services: config('https://new.example'),
        secrets: {},
        preferences: {'only': 'preferences'},
      );
      expect(reference(withoutReenteringKey.services), currentRef);
    },
  );
  test(
    'caller mutations during secure IO do not alter the published snapshot',
    () async {
      final input = config('https://new.example');
      final prefs = {'path': 'original'};
      final secrets = {'key': 'new-secret'};
      final saved =
          await store(
            save: (keys) async {
              input['profiles'][0]['endpoint'] = 'https://changed.example';
              prefs['path'] = 'changed';
              secrets['key'] = 'changed';
              secure = Map.from(keys);
            },
          ).save(
            previousServices: old,
            services: input,
            secrets: secrets,
            preferences: prefs,
          );
      expect(saved.services['profiles'][0]['endpoint'], 'https://new.example');
      expect(saved.preferences['path'], 'original');
      expect(secure[reference(saved.services)], 'new-secret');
    },
  );
  test('missing old secret stays missing when publication fails and settings reopen', () async {
    secure = {};
    final before = await file.readAsString();
    await expectLater(
      change(
        store(
          publish: (_, _) async {
            throw const FileSystemException('injected');
          },
        ),
      ),
      throwsA(isA<SettingsPublicationFailure>()),
    );
    final reopened = jsonDecode(await file.readAsString()) as Map;
    expect(await file.readAsString(), before);
    expect(
      reopened['services']['profiles'][0]['endpoint'],
      'https://old.example',
    );
    expect(secure[reference(reopened['services'])], isNull);
    expect(runtimeKeys['key'], isNull);
    expect(secure.values, contains('new-secret'));
  });
  test('new reference cannot reuse a missing old reference even if generator collides', () async {
    old = config('https://old.example', 'local-v1-collision');
    secure = {};
    await file.writeAsString(jsonEncode({'services': old, 'preferences': {}}));
    var attempts = 0;
    final instance = SettingsStore(
      file: file,
      newId: () => attempts++ == 0 ? 'collision' : 'fresh',
      loadSecrets: () async => Map.from(secure),
      saveSecrets: (keys) async {
        secure = Map.from(keys);
      },
      configure: (value, keys) async {
        runtime = value;
        runtimeKeys = Map.from(keys);
      },
    );
    final saved = await change(instance);
    expect(reference(saved.services), 'local-v1-fresh');
    expect(secure['local-v1-collision'], isNull);
  });
  test(
    'unreadable publication outcome is explicit even after runtime rollback',
    () async {
      await expectLater(
        change(
          store(
            publish: (staged, current) async {
              await staged.rename(current.path);
              await current.delete(); // Simulate an outcome that can no longer be inspected.
              throw const FileSystemException('unknown publication');
            },
          ),
        ),
        throwsA(
          isA<SettingsPublicationFailure>()
              .having((e) => e.runtimeUncertain, 'runtime restored', false)
              .having(
                (e) => e.publicationUncertain,
                'disk pointer unknown',
                true,
              ),
        ),
      );
      expect(runtime, old);
      expect(secure['key'], 'old-secret');
    },
  );
}
