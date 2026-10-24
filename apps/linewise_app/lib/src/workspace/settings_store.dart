import 'dart:convert';
import 'dart:io';

typedef ConfigureServices = Future<void> Function(
  Map<String, dynamic>,
  Map<String, String>,
);
typedef PublishSettingsFile = Future<void> Function(File staged, File current);

typedef _CredentialIdentity = ({String group, String id, String role});
typedef _CredentialSlot = ({
  _CredentialIdentity identity,
  Map<String, dynamic> values,
  String field,
});

/// Both service domains use the same immutable credential publication. The
/// identity includes the domain and role; matching profile IDs cannot rotate
/// a different provider's old credential.
Iterable<_CredentialSlot> _credentialSlots(Map<String, dynamic> config) sync* {
  for (final value in config['profiles'] as List? ?? []) {
    final profile = value as Map<String, dynamic>;
    yield (
      identity: (group: 'chat', id: profile['id'] as String, role: 'api_key'),
      values: profile,
      field: 'credential_ref',
    );
  }
  final speech = config['speech'] as Map?;
  for (final value in speech?['profiles'] as List? ?? []) {
    final profile = value as Map<String, dynamic>;
    final references = profile['credential_refs'] as Map<String, dynamic>;
    for (final role in references.keys) {
      yield (
        identity: (group: 'speech', id: profile['id'] as String, role: role),
        values: references,
        field: role,
      );
    }
  }
}

/// Public Rust validation codes only; never display arbitrary native errors,
/// endpoints or credential values as a settings failure.
class SettingsValidationFailure implements Exception {
  const SettingsValidationFailure(this.code);
  static SettingsValidationFailure? fromNativeMessage(String message) {
    // FRB serializes anyhow with Debug, which may append this backtrace.
    // Match the complete public code only, never arbitrary error substrings.
    final code = message.split('\n\nStack backtrace:\n').first;
    final failure = SettingsValidationFailure(code);
    return failure.message == null ? null : failure;
  }

  final String code;
  String? get message => switch (code) {
    'settings.invalid_profile' => '请填写模型名称，检查服务资料和超时设置。',
    'settings.duplicate_profile' => '服务编号重复，请移除重复服务后重新添加。',
    'settings.missing_route_profile' => '某个用途选择的服务已不存在，请重新选择。',
    'settings.independent_model_required' => '独立核对须选择与文字处理不同的模型。',
    'settings.conflicting_text_processing_routes' => '文字处理配置存在冲突，请重新选择统一文字服务并保存。',
    'settings.invalid_endpoint' => '请输入完整的 chat/completions 服务地址。',
    'settings.endpoint_has_extra_parts' => '服务地址不能包含用户名、密码、查询参数或片段。',
    'settings.https_required' => '远程服务地址须使用 HTTPS；本机服务可使用 HTTP。',
    'settings.invalid_configuration' => '服务配置格式不正确，请检查后重新保存。',
    'settings.invalid_credential' => '密钥格式不正确，请检查是否为空或包含换行等控制字符。',
    _ => null,
  };
  @override
  String toString() => 'Service settings validation failed.';
}

class SettingsPublication {
  const SettingsPublication(this.services, this.preferences);
  final Map<String, dynamic> services;
  final Map<String, dynamic> preferences;
}

class SettingsPublicationFailure implements Exception {
  const SettingsPublicationFailure({
    required this.runtimeUncertain,
    this.publicationUncertain = false,
    this.validationMessage,
  });
  final bool runtimeUncertain;
  final bool publicationUncertain;
  final String? validationMessage;
  @override
  String toString() => 'Settings could not be published safely.';
}

/// References are immutable: a failed settings publication can never leave an
/// old endpoint referring to a newly overwritten credential. Unreferenced
/// versions remain in secure storage for evidence recovery; no keys go to disk.
class SettingsStore {
  SettingsStore({
    required this.file,
    required this.configure,
    required this.newId,
    this.loadSecrets,
    this.saveSecrets,
    PublishSettingsFile? publishFile,
  }) : publishFile = publishFile ?? _rename;

  final File file;
  final ConfigureServices configure;
  final String Function() newId;
  final Future<Map<String, String>> Function()? loadSecrets;
  final Future<void> Function(Map<String, String>)? saveSecrets;
  final PublishSettingsFile publishFile;

  static Future<void> _rename(File staged, File current) async {
    // Same-volume replacement; never delete the old settings before rename.
    await staged.rename(current.path);
  }

  Future<SettingsPublication> save({
    required Map<String, dynamic> previousServices,
    required Map<String, dynamic> services,
    required Map<String, String> secrets,
    required Map<String, dynamic> preferences,
  }) async {
    Directory? staging;
    var runtimeTouched = false;
    var publishing = false;
    String? body;
    String? previousBody;
    late Map<String, dynamic> next;
    late Map<String, dynamic> prefs;
    late Map<String, dynamic> previous;
    Map<String, String>? oldSecrets;
    try {
      // Capture mutable page inputs before the first await.
      next = Map<String, dynamic>.from(jsonDecode(jsonEncode(services)) as Map);
      prefs = Map<String, dynamic>.from(
        jsonDecode(jsonEncode(preferences)) as Map,
      );
      previous = Map<String, dynamic>.from(
        jsonDecode(jsonEncode(previousServices)) as Map,
      );
      final supplied = Map<String, String>.from(secrets);
      if (await file.exists()) previousBody = await file.readAsString();
      oldSecrets = Map<String, String>.from(await loadSecrets?.call() ?? {});
      final retained = Map<String, String>.from(oldSecrets);
      final previousReferences = {
        for (final slot in _credentialSlots(previous))
          slot.identity: slot.values[slot.field] as String,
      };
      // A missing old credential must stay missing. Filling its old reference
      // with a new key would expose that key to the old endpoint after a crash.
      final reservedReferences = <String>{
        ...oldSecrets.keys,
        ...previousReferences.values,
        for (final slot in _credentialSlots(next))
          slot.values[slot.field] as String,
      };
      for (final slot in _credentialSlots(next)) {
        final reference = slot.values[slot.field] as String;
        final priorReference = previousReferences[slot.identity];
        final key =
            supplied[reference] ??
            (priorReference == null ? null : oldSecrets[priorReference]) ??
            oldSecrets[reference];
        if (key == null) {
          continue; // Missing keys still fail only on explicit use.
        }
        if (priorReference != null && oldSecrets[priorReference] == key) {
          slot.values[slot.field] = priorReference;
        } else if (oldSecrets[reference] == key) {
          slot.values[slot.field] = reference;
        } else {
          String? version;
          for (var attempt = 0; attempt < 16; attempt++) {
            final candidate = 'local-v1-${newId()}';
            if (reservedReferences.add(candidate)) {
              version = candidate;
              break;
            }
          }
          if (version == null) {
            throw StateError('Credential reference collision');
          }
          retained[version] = key;
          slot.values[slot.field] = version;
        }
      }
      final changed =
          retained.length != oldSecrets.length ||
          retained.entries.any(
            (entry) => oldSecrets![entry.key] != entry.value,
          );
      if (changed) {
        if (saveSecrets == null) throw StateError('Secure storage unavailable');
        await saveSecrets!(retained);
      }
      // configure validates without network. It may switch the in-memory
      // registry, so every later failure restores the previous registry.
      runtimeTouched = true;
      await configure(next, retained);
      final chat = Map<String, dynamic>.from(next)..remove('speech');
      body = jsonEncode({
        'services': chat,
        'preferences': prefs,
        if (next.containsKey('speech')) 'speech': next['speech'],
      });
      staging = await file.parent.createTemp('.settings-');
      final staged = File('${staging.path}/settings.json');
      await staged.writeAsString(body, flush: true);
      publishing = true;
      await publishFile(staged, file);
      return SettingsPublication(next, prefs);
    } catch (error) {
      // A rename may commit before an IO error is returned. Inspect the exact
      // published bytes instead of rolling back a configuration already on disk.
      var publicationUncertain = publishing;
      if (publishing && body != null) {
        try {
          final published = await file.readAsString();
          if (published == body) {
            return SettingsPublication(next, prefs);
          }
          if (previousBody != null && published == previousBody) {
            publicationUncertain = false;
          }
        } catch (_) {}
      }
      var uncertain = false;
      if (runtimeTouched) {
        try {
          await configure(previous, oldSecrets!);
        } catch (_) {
          uncertain = true;
        }
      }
      throw SettingsPublicationFailure(
        runtimeUncertain: uncertain,
        publicationUncertain: publicationUncertain,
        validationMessage: error is SettingsValidationFailure
            ? error.message
            : null,
      );
    } finally {
      if (staging != null) {
        try {
          final staged = File('${staging.path}/settings.json');
          if (await staged.exists()) await staged.delete();
          await staging.delete(); // Nonrecursive; never remove unrelated files.
        } catch (_) {}
      }
    }
  }
}
