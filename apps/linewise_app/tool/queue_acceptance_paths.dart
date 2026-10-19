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
  final normalized = directory.path.replaceAll('\\', '/').toLowerCase();
  if (!normalized.contains('/zhuju-step/target/') ||
      !normalized.split('/').last.startsWith('windows-visible-queue-')) {
    throw ArgumentError('Directory must be target/windows-visible-queue-*');
  }
  return directory;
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
