// Development-only visible, complete shell. Never imported by lib/main.dart.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/theme.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:uuid/uuid.dart';

import 'queue_acceptance_paths.dart';

const _root = String.fromEnvironment('LINEWISE_QUEUE_ACCEPTANCE_ROOT');
const _dll = String.fromEnvironment('LINEWISE_QUEUE_ACCEPTANCE_DLL');
const _port = int.fromEnvironment('LINEWISE_QUEUE_ACCEPTANCE_PORT');
const _inputsJson = String.fromEnvironment('LINEWISE_QUEUE_ACCEPTANCE_INPUTS');

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  final root = await acceptanceDirectory(_root);
  if (_port < 1024 || _port > 65535) {
    throw ArgumentError('Explicit unprivileged loopback port required');
  }
  final dll = await File(_dll).resolveSymbolicLinks();
  final dllNormalized = dll.replaceAll('\\', '/').toLowerCase();
  if (!dllNormalized.contains('/zhuju-step/target/') ||
      !dllNormalized.endsWith('/linewise_ffi.dll')) {
    throw ArgumentError('Explicit fixed target/ linewise_ffi.dll required');
  }
  final inputPaths = (jsonDecode(_inputsJson) as List).cast<String>();
  if (inputPaths.isEmpty) throw ArgumentError('Explicit SRT inputs required');
  final inputs = <File>[];
  for (final path in inputPaths) {
    final file = File(await File(path).resolveSymbolicLinks());
    final normalized = file.path.replaceAll('\\', '/').toLowerCase();
    final prefix = '${root.path.replaceAll('\\', '/').toLowerCase()}/';
    if (!normalized.startsWith(prefix) || !normalized.endsWith('.srt')) {
      throw ArgumentError('Every input must be a fixture-root SRT');
    }
    inputs.add(file);
  }
  final receipts = File('${root.path}/gui-receipts.jsonl');
  await RustLib.init(externalLibrary: ExternalLibrary.open(dll));
  await appendReceipt(receipts, {
    'event': 'ffi_loaded',
    'pid': pid,
    'root': root.path,
    'dll': dll,
    'port': _port,
    'inputs': inputs.map((file) => file.path).toList(),
    'scope': 'Complete visible shell, real controller/FFI/SQLite, synthetic loopback services',
  });
  final nav = ShellNav()..selectRoot(ShellPageId.progress);
  runApp(
    MaterialApp(
      title: 'OMP queue acceptance - isolated fixture',
      debugShowCheckedModeBanner: false,
      theme: ShellTheme.dark(),
      home: ShellPage(
        nav: nav,
        workspaceFactory: () async {
          final settings = File('${root.path}/settings.json');
          final expected = jsonEncode({
            'services': fixtureServices(_port),
            'preferences': <String, dynamic>{},
          });
          if (!await settings.exists()) {
            await settings.writeAsString(expected, flush: true);
          } else if (await settings.readAsString() != expected) {
            throw StateError(
              'Existing fixture settings differ; refusing overwrite',
            );
          }
          final controller = WorkspaceController(
            api: NativeWorkspaceApi(platformIsAndroid: false),
            root: root,
            queueProcessing: true,
            loadSecrets: () async => {
              fixtureCredentialReference: fixtureCredential,
            },
            outbox: RequestOutbox(
              Directory('${root.path}/outbox'),
              newId: const Uuid().v7,
            ),
          );
          // Shell still owns start()/close()/dispose(); its repeated start is
          // idempotent. Seeding uses exactly the existing controller import path.
          await controller.start();
          await appendReceipt(receipts, {
            'event': 'workspace_ready',
            'pid': pid,
            'ready': controller.ready,
            'service_settings_loaded': controller.serviceSettingsLoaded,
            'notice': controller.notice,
          });
          if (!controller.ready || !controller.serviceSettingsLoaded) {
            await controller.close();
            controller.dispose();
            throw StateError('Fixture workspace did not start');
          }
          String? lastProjection;
          Future<void> receiptWrites = Future.value();
          controller.addListener(() {
            final projection = {
              'queue_depth': controller.queueDepth,
              'jobs': controller.processingJobs,
              'queue_notice': controller.queueNotice,
              'notice': controller.notice,
            };
            final encoded = jsonEncode(projection);
            if (encoded == lastProjection) return;
            lastProjection = encoded;
            final snapshot = Map<String, dynamic>.from(
              jsonDecode(encoded) as Map,
            );
            receiptWrites = receiptWrites.then(
              (_) => appendReceipt(receipts, {
                'event': 'controller_projection',
                'pid': pid,
                ...snapshot,
              }),
            );
          });
          // A marker precedes each attempted admission. If the OS dies in the
          // handoff gap, reopening never blindly imports that material again.
          unawaited(() async {
            try {
              final markers = <Map<String, dynamic>>[];
              for (var i = 0; i < inputs.length; i++) {
                final marker = File('${root.path}/seed-$i.json');
                if (await marker.exists()) {
                  final previous = Map<String, dynamic>.from(
                    jsonDecode(await marker.readAsString()) as Map,
                  );
                  if (previous['input'] != inputs[i].path) {
                    throw StateError(
                      'Existing seed marker belongs to another input',
                    );
                  }
                  markers.add(previous);
                  continue;
                }
                await marker.writeAsString(
                  jsonEncode({
                    'input': inputs[i].path,
                    'status': 'admission_started',
                  }),
                  flush: true,
                );
                final previousId = controller.lastSubmittedJobId;
                await controller.importSubtitle(
                  inputs[i].path,
                  'en',
                  displayName: inputs[i].uri.pathSegments.last,
                );
                if (controller.lastSubmittedJobId == null ||
                    controller.lastSubmittedJobId == previousId) {
                  throw StateError(
                    'Fixture admission did not return a new job: '
                    '${controller.notice}',
                  );
                }
                final receipt = {
                  'input': inputs[i].path,
                  'request_id': controller.lastSubmittedJobId,
                  'notice': controller.notice,
                  'status': 'admission_returned',
                };
                await marker.writeAsString(jsonEncode(receipt), flush: true);
                markers.add(receipt);
                await appendReceipt(receipts, {
                  'event': 'seed_admission',
                  ...receipt,
                });
              }
              await appendReceipt(receipts, {
                'event': 'seed_complete',
                'pid': pid,
                'all_admissions_returned': markers.every(
                  (value) =>
                      value['status'] == 'admission_returned' &&
                      value['request_id'] is String,
                ),
                'markers': markers,
              });
            } catch (error) {
              await appendReceipt(receipts, {
                'event': 'seed_failed',
                'error': '$error',
              });
            }
          }());
          return controller;
        },
      ),
    ),
  );
}
