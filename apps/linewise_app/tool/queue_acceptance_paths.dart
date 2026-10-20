// Development-only fixture IO. Not imported by the production entry point.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

const fixtureCredentialReference = 'LINEWISE_VISIBLE_QUEUE_SYNTHETIC';
const fixtureCredential = 'synthetic-loopback-only-no-real-credential';

/// Require an existing, explicitly named directory below this repository's
/// target/. Resolve links before checking; never fall back to user app storage.
Future<Directory> acceptanceDirectory(String path) async {
  if (path.isEmpty || !FileSystemEntity.isDirectorySync(path)) {
    throw ArgumentError(
      'Explicit existing acceptance target directory required',
    );
  }
  final directory = Directory(await Directory(path).resolveSymbolicLinks());
  final target = directory.parent;
  final repo = target.parent;
  if (_normalizedPath(target.path).split('/').last != 'target' ||
      !_normalizedPath(directory.path)
          .split('/')
          .last
          .startsWith('windows-visible-queue-') ||
      !await File('${repo.path}/Cargo.toml').exists() ||
      !await File('${repo.path}/apps/linewise_app/pubspec.yaml').exists() ||
      !await File('${repo.path}/crates/linewise-ffi/Cargo.toml').exists()) {
    throw ArgumentError('Directory must be target/windows-visible-queue-*');
  }
  return directory;
}

String _normalizedPath(String value) {
  final slashes = value.replaceAll('\\', '/');
  return Platform.isWindows ? slashes.toLowerCase() : slashes;
}

/// The explicit fixed DLL must be inside the same repository target/ as the
/// fixture, after resolving links. A renamed checkout is still the same layout.
Future<File> acceptanceLibrary(String path, Directory fixture) async {
  final file = File(await File(path).resolveSymbolicLinks());
  final target = _normalizedPath(await fixture.parent.resolveSymbolicLinks());
  final resolved = _normalizedPath(file.path);
  if (!resolved.startsWith('$target/') ||
      resolved.split('/').last != 'linewise_ffi.dll') {
    throw ArgumentError(
      'Fixed linewise_ffi.dll must be inside the fixture repository target/',
    );
  }
  return file;
}

final _receiptWrites = <String, Future<void>>{};

Future<void> appendReceipt(File file, Map<String, dynamic> receipt) {
  final line =
      '${jsonEncode({'utc': DateTime.now().toUtc().toIso8601String(), ...receipt})}\n';
  final absolute = file.absolute.path;
  final key = Platform.isWindows ? absolute.toLowerCase() : absolute;
  // Concurrent open/append handles can overwrite each other's EOF on Windows.
  // Queue only this fixture file; each caller still observes its write failure.
  final write = (_receiptWrites[key] ?? Future<void>.value()).then(
    (_) => file.writeAsString(line, mode: FileMode.append, flush: true),
  );
  final completion = write.then<void>((_) {});
  _receiptWrites[key] = completion;
  void forget() {
    if (identical(_receiptWrites[key], completion)) _receiptWrites.remove(key);
  }

  unawaited(
    completion.then<void>(
      (_) => forget(),
      onError: (Object error, StackTrace stack) => forget(),
    ),
  );
  return completion;
}

Map<String, dynamic> fixtureServices(int port) => {
  'profiles': [
    for (final id in ['primary', 'independent'])
      {
        'id': id,
        'endpoint': 'http://127.0.0.1:$port/$id/chat/completions',
        'model': 'explicit-$id-visible-loopback-fixture',
        'credential_ref': fixtureCredentialReference,
        'timeout_ms': 900000,
      },
  ],
  'routes': {
    'group_fragments': 'primary',
    'rewrite_sentence': 'primary',
    'verify_equivalence': 'independent',
    'translate': 'primary',
  },
};
