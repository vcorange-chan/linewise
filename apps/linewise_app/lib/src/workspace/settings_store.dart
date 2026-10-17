import 'dart:convert';
import 'dart:io';

typedef ConfigureServices = Future<void> Function(
  Map<String, dynamic>,
  Map<String, String>,
);
typedef PublishSettingsFile = Future<void> Function(File staged, File current);

class SettingsPublication {
  const SettingsPublication(this.services, this.preferences);
  final Map<String, dynamic> services;
  final Map<String, dynamic> preferences;
}

class SettingsPublicationFailure implements Exception {
  const SettingsPublicationFailure({
    required this.runtimeUncertain,
    this.publicationUncertain = false,
  });
  final bool runtimeUncertain;
  final bool publicationUncertain;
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
      final previousProfiles = {
        for (final value in previous['profiles'] as List? ?? [])
          (value as Map)['id'] as String: value,
      };
      // A missing old credential must stay missing. Filling its old reference
      // with a new key would expose that key to the old endpoint after a crash.
      final reservedReferences = <String>{
        ...oldSecrets.keys,
        for (final value in previousProfiles.values)
          value['credential_ref'] as String,
        for (final value in next['profiles'] as List? ?? [])
          (value as Map)['credential_ref'] as String,
      };
      for (final value in next['profiles'] as List? ?? []) {
        final profile = value as Map<String, dynamic>;
        final reference = profile['credential_ref'] as String;
        final prior = previousProfiles[profile['id']];
        final priorReference = prior?['credential_ref'] as String?;
        final key =
            supplied[reference] ??
            (priorReference == null ? null : oldSecrets[priorReference]) ??
            oldSecrets[reference];
        if (key == null) {
          continue; // Missing keys still fail only on explicit use.
        }
        if (priorReference != null && oldSecrets[priorReference] == key) {
          profile['credential_ref'] = priorReference;
        } else if (oldSecrets[reference] == key) {
          profile['credential_ref'] = reference;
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
          profile['credential_ref'] = version;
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
      body = jsonEncode({'services': next, 'preferences': prefs});
      staging = await file.parent.createTemp('.settings-');
      final staged = File('${staging.path}/settings.json');
      await staged.writeAsString(body, flush: true);
      publishing = true;
      await publishFile(staged, file);
      return SettingsPublication(next, prefs);
    } catch (_) {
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
