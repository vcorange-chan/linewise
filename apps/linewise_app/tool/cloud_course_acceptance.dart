// Explicit development-only complete GUI. Never imported by lib/main.dart.
// No task is seeded: the normal Import/Review/Study pages own every action.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:uuid/uuid.dart';

import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/theme.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';

import 'queue_acceptance_paths.dart';

const _root = String.fromEnvironment('LINEWISE_CLOUD_ACCEPTANCE_ROOT');
const _dll = String.fromEnvironment('LINEWISE_CLOUD_ACCEPTANCE_DLL');
const _settingsFile = String.fromEnvironment(
  'LINEWISE_CLOUD_ACCEPTANCE_SETTINGS',
);
const _allowedReferences = {
  'DEEPSEEK_API_KEY',
  'VOLCENGINE_ARK_API_KEY',
  'VOLCENGINE_SPEECH_API_KEY',
  'ELEVENLABS_API_KEY',
  'Kimi_API_KEY',
  'KIMI_API_KEY',
};

Future<Map<String, String>> _credentials(Map<String, dynamic> services) async {
  final references = <String>{
    for (final profile in services['profiles'] as List)
      (profile as Map)['credential_ref'] as String,
    for (final profile
        in (services['speech'] as Map?)?['profiles'] as List? ?? [])
      for (final reference
          in ((profile as Map)['credential_refs'] as Map).values)
        reference as String,
  };
  if (!references.every(_allowedReferences.contains)) {
    throw StateError(
      'Acceptance configuration uses unapproved credential references',
    );
  }
  // Only the selected user-approved references enter transient process memory.
  // No key is copied into fixture settings, receipts or compilation defines.
  final values = <String, String>{};
  final expression = RegExp(
    r'^\s*(?:export\s+)?([A-Za-z_][A-Za-z_0-9]*)\s*=\s*(.*)$',
  );
  for (final line in await File(
    r'C:\Users\1\Documents\OMP\api-keys.env',
  ).readAsLines()) {
    final match = expression.firstMatch(line);
    if (match == null || !references.contains(match[1])) continue;
    var value = match[2]!.trim();
    if (value.length >= 2 &&
        ((value.startsWith('"') && value.endsWith('"')) ||
            (value.startsWith("'") && value.endsWith("'")))) {
      value = value.substring(1, value.length - 1);
    }
    values[match[1]!] = value;
  }
  if (references.any((name) => values[name]?.isNotEmpty != true)) {
    throw StateError('Approved credential references are unavailable');
  }
  return values;
}

Map<String, dynamic>? _externalSettings() => _settingsFile.isEmpty
    ? null
    : Map<String, dynamic>.from(
        jsonDecode(File(_settingsFile).readAsStringSync()) as Map,
      );

Map<String, dynamic> _services() => _settingsFile.isEmpty
    ? _legacyServices()
    : Map<String, dynamic>.from(_externalSettings()!['services'] as Map);

Map<String, dynamic> _legacyServices() => {
  'profiles': [
    {
      'id': 'actual-cloud-main',
      'endpoint': 'https://api.deepseek.com/chat/completions',
      'model': 'deepseek-flash',
      'credential_ref': 'DEEPSEEK_API_KEY',
      'timeout_ms': 180000,
    },
    {
      'id': 'actual-cloud-independent',
      'endpoint': 'https://ark.cn-beijing.volces.com/api/v3/chat/completions',
      'model': 'doubao-seed-2-1-pro-260915',
      'credential_ref': 'VOLCENGINE_ARK_API_KEY',
      'timeout_ms': 180000,
    },
  ],
  'routes': {
    'group_fragments': 'actual-cloud-main',
    'rewrite_sentence': 'actual-cloud-main',
    'verify_equivalence': 'actual-cloud-independent',
    'translate': 'actual-cloud-main',
  },
  'speech': {
    'schema_version': 1,
    'profiles': [
      {
        'id': 'actual-cloud-file',
        'provider_id': 'doubao',
        'model': 'bigmodel',
        'credential_refs': {'api_key': 'VOLCENGINE_SPEECH_API_KEY'},
        'options': <String, dynamic>{},
      },
    ],
    'routes': {
      'file_asr': {'kind': 'cloud', 'profile_id': 'actual-cloud-file'},
      'dictation_asr': {'kind': 'disabled'},
    },
  },
};

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  if (!Platform.isWindows) throw StateError('Explicit Windows acceptance only');
  final root = await acceptanceDirectory(_root);
  final dll = await acceptanceLibrary(_dll, root);
  final provenance = File('${root.path}/prepared-inputs.json');
  if (!await provenance.exists()) {
    throw StateError('Approved fixture receipt required');
  }
  await RustLib.init(externalLibrary: ExternalLibrary.open(dll.path));
  final receipts = File('${root.path}/gui-receipts.jsonl');
  await appendReceipt(receipts, {
    'event': 'ffi_loaded',
    'pid': pid,
    'root': root.path,
    'dll': dll.path,
    'scope': 'Real approved course services; complete normal pages in an isolated workspace; no seeded course',
  });
  runApp(
    MaterialApp(
      title: 'OMP actual cloud acceptance - isolated',
      debugShowCheckedModeBanner: false,
      theme: ShellTheme.dark(),
      home: ShellPage(
        nav: ShellNav(),
        workspaceFactory: () async {
          final settings = File('${root.path}/settings.json');
          final services = _services();
          if (!await settings.exists()) {
            await settings.writeAsString(
              jsonEncode({
                'services': services,
                'preferences':
                    _externalSettings()?['preferences'] ??
                    {
                      'ffmpeg_path': r'C:\Users\1\AppData\Local\Programs\ffmpeg\bin\ffmpeg.exe',
                      'ffprobe_path': r'C:\Users\1\AppData\Local\Programs\ffmpeg\bin\ffprobe.exe',
                    },
              }),
              flush: true,
            );
          } else {
            final stored = jsonDecode(await settings.readAsString()) as Map;
            if (jsonEncode(stored['services']) != jsonEncode(services)) {
              throw StateError(
                'Existing acceptance services differ; do not overwrite or resend',
              );
            }
          }
          final api = NativeWorkspaceApi(platformIsAndroid: false);
          late WorkspaceController controller;
          final output = MediaKitDevice(
            onEvent: (event) => controller.playbackEvent(event),
            onError: (message) => controller.playbackFailure(message),
            onInvalidate: () => controller.invalidateDevicePlayback(),
          );
          controller = WorkspaceController(
            api: api,
            root: root,
            device: output,
            createAuditionDevice: (onEvent, onError) => MediaKitDevice(
              onEvent: onEvent,
              onError: onError,
              onDiagnostic: () => controller.playbackDiagnostic(),
            ),
            queueProcessing: true,
            cancelCurrent: api.cancel,
            loadSecrets: () => _credentials(services),
            outbox: RequestOutbox(
              Directory('${root.path}/outbox'),
              newId: const Uuid().v7,
            ),
          );
          await controller.start();
          String? last;
          controller.addListener(() {
            final projection = {
              'ready': controller.ready,
              'busy': controller.busy,
              'queue_depth': controller.queueDepth,
              'jobs': controller.processingJobs,
              'notice': controller.notice,
              'queue_notice': controller.queueNotice,
              'course_id': controller.course?['material_id'],
              'sentence_count':
                  (controller.course?['sentences'] as List?)?.length,
              'playback': controller.playback,
            };
            final encoded = jsonEncode(projection);
            if (encoded == last) return;
            last = encoded;
            unawaited(
              appendReceipt(receipts, {
                'event': 'controller_projection',
                'pid': pid,
                ...projection,
              }),
            );
          });
          await appendReceipt(receipts, {
            'event': 'workspace_ready',
            'pid': pid,
            'ready': controller.ready,
            'service_settings_loaded': controller.serviceSettingsLoaded,
            'runtime_paths_loaded': controller.runtimePaths.isNotEmpty,
            'seeded_jobs': 0,
            'vendor_probe_requested': false,
          });
          return controller;
        },
      ),
    ),
  );
}
