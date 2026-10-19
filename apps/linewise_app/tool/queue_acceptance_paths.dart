// Development-only fixture IO. Not imported by the production entry point.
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

Future<void> appendReceipt(File file, Map<String, dynamic> receipt) async {
  await file.writeAsString(
    '${jsonEncode({'utc': DateTime.now().toUtc().toIso8601String(), ...receipt})}\n',
    mode: FileMode.append,
    flush: true,
  );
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
