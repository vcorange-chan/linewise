import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final futurePath = Platform.environment['LINEWISE_OWNED_FUTURE_DATABASE'];
  final rootPath = Platform.environment['LINEWISE_RELEASE_SCHEMA_PROOF_DIR'];
  test(
    'actual release DLL rejects the isolated future database then opens its own current store',
    () async {
      final root = await Directory(rootPath!).createTemp('schema-');
      final source = File(futurePath!);
      final before = await source.readAsBytes();
      expect(
        ByteData.sublistView(before).getUint32(60, Endian.big),
        20,
        reason: 'Explicit owned integration database is schema20',
      );
      final copy = await source.copy('${root.path}/future.sqlite');
      final current = File('${root.path}/current.sqlite');
      late String refusal;
      await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
      try {
        try {
          await native.openSession(dbPath: copy.path);
          fail('Current schema19 release must not accept schema20');
        } on AnyhowException catch (error) {
          refusal = error.message.split('\n\nStack backtrace:\n').first;
          expect(refusal, contains('database version newer than supported'));
        }
        await native.openSession(dbPath: current.path);
        try {
          await native.configureServices(
            configJson: '{"profiles":[],"routes":{}}',
            secretsJson: '{}',
          );
          expect(await native.getMaterial(materialId: 'missing'), isNull);
          final queue = jsonDecode(
            await native.workspaceCommand(commandJson: '{"queue_snapshot":{}}'),
          ) as Map;
          expect(queue['runtime_notice'], isNull);
          expect(queue['jobs'], isEmpty);
        } finally {
          await native.closeSession();
        }
        expect(
          ByteData.sublistView(await current.readAsBytes())
              .getUint32(60, Endian.big),
          19,
        );
        await native.openSession(dbPath: current.path);
        try {
          expect(await native.getMaterial(materialId: 'missing'), isNull);
        } finally {
          await native.closeSession();
        }
        expect(await copy.readAsBytes(), before);
        expect(await source.readAsBytes(), before);
        await File('${root.path}/proof.json').writeAsString(
          const JsonEncoder.withIndent('  ').convert({
            'status': 'passed',
            'dll': dll,
            'owned_future_source': source.path,
            'future_copy': copy.path,
            'future_version': 20,
            'refusal': refusal,
            'source_and_future_copy_unchanged': true,
            'current_database': current.path,
            'current_version': 19,
            'failed_initialization_then_valid_session_and_close_reopen': true,
            'scope': 'Actual packaged current release DLL and owned database copies only; no formal workspace, model, provider or GUI operation.',
          }),
        );
        // ignore: avoid_print
        print('RELEASE_SCHEMA_BOUNDARY_PROOF|${root.path}');
      } finally {
        await native.closeSession();
        RustLib.dispose();
      }
    },
    skip: dll == null || futurePath == null || rootPath == null
        ? 'Explicit packaged library, owned schema20 source and proof root required'
        : false,
    timeout: const Timeout(Duration(minutes: 1)),
  );
}
