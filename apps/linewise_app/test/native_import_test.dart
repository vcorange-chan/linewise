import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:uuid/uuid.dart';

void main() {
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  test(
    'actual FFI import dispatches the configured local HTTP grouping route',
    () async {
      final parent = await Directory('build/native-import')
          .create(recursive: true);
      final root = await parent.createTemp('http-');
      final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
      var calls = 0;
      server.listen((request) async {
        await utf8.decoder.bind(request).join();
        calls++;
        request.response.headers.contentType = ContentType.json;
        request.response.write(
          jsonEncode({
            'choices': [
              {
                'finish_reason': 'stop',
                'message': {'content': '{"groups":[[0],[1]]}'},
              },
            ],
          }),
        );
        await request.response.close();
      });
      await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
      try {
        final api = NativeWorkspaceApi();
        await api.open('${root.path}/state.sqlite');
        await api.configure(
          {
            'profiles': [
              {
                'id': 'fixture',
                'endpoint': 'http://127.0.0.1:${server.port}/chat/completions',
                'model': 'offline-fixture-only',
                'credential_ref': 'fixture',
                'timeout_ms': 10000,
              },
            ],
            'routes': {'group_fragments': 'fixture'},
          },
          {'fixture': 'synthetic-fixture-key'},
        );
        final source = File('${root.path}/source.srt');
        await source.writeAsString(
          '1\n00:00:00,000 --> 00:00:00,400\nhello world\n\n2\n00:00:00,400 --> 00:00:00,800\ngood morning\n',
        );
        final result = await api.write(
          PendingWrite(const Uuid().v7(), 'import', {
            'source_path': source.path,
            'language': 'en',
            'format': 'srt',
          }, DateTime.now().millisecondsSinceEpoch),
        );
        expect(result['material_id'], isA<String>());
        expect(calls, 1);
        final client = WorkspaceController(
          api: api,
          root: root,
          outbox: RequestOutbox(
            Directory('${root.path}/outbox'),
            newId: const Uuid().v7,
          ),
        );
        try {
          client.course = Map<String, dynamic>.from(
            await api.query({
              'course': {'material_id': result['material_id']},
            }) as Map,
          );
          final exported = await client.exportCourse();
          final data = jsonDecode(await exported.readAsString()) as Map;
          expect(data['material_id'], result['material_id']);
          expect((data['sentences'] as List).length, 2);
          expect((data['sentences'] as List).first['raw_text'], 'hello world');
        } finally {
          client.dispose();
        }
      } finally {
        await native.closeSession();
        RustLib.dispose();
        await server.close(force: true);
        if (root.parent.absolute.path != parent.absolute.path) {
          throw StateError('Invalid cleanup path');
        }
        await root.delete(recursive: true);
      }
    },
    skip: dll == null ? 'Set LINEWISE_FFI_LIBRARY for real FFI import' : false,
  );
}
