import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/frb_generated.dart';

import '../tool/android_bridge_contract.dart' show probeBridgeEntrypoints;

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  test(
    'actual library startup entrypoints return typed values and original errors',
    () async {
      final root = await Directory('build/native-bridge-startup').absolute
          .create(recursive: true);
      final owned = await root.createTemp('actual-');
      await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
      try {
        final report = await probeBridgeEntrypoints(
          '${owned.path}/startup.sqlite',
        );
        await File('${owned.path}/proof.json')
            .writeAsString(jsonEncode(report));
        expect(report['status'], 'passed');
        expect(report['entrypoints'], hasLength(24));
        expect(report['metadata_loopback_calls'], 1);
        // ignore: avoid_print
        print('STARTUP_ENTRYPOINT_PROOF|${owned.path}');
      } finally {
        RustLib.dispose();
      }
    },
    skip: dll == null
        ? 'Set LINEWISE_FFI_LIBRARY to the actual native library'
        : false,
  );
}
