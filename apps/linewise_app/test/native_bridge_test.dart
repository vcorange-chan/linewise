import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/bridge/bridge.dart';
import 'package:linewise_app/src/rust/api/echo.dart' as echo;
import 'package:linewise_app/src/rust/api/handshake.dart' as handshake;
import 'package:linewise_app/src/rust/api/session.dart' as session;
import 'package:linewise_app/src/rust/frb_generated.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final headless = Platform.environment['LINEWISE_HEADLESS_EXE'];

  test(
    'native DLL: Unicode/precision roundtrip and persisted command replay',
    () async {
      final root = Directory(
        'build/native-bridge-${DateTime.now().microsecondsSinceEpoch}',
      ).absolute;
      await root.create(recursive: true);
      final db = '${root.path}/state.sqlite';
      final source = utf8.encode(
        '1\n00:00:00,000 --> 00:00:02,000\nhello world',
      );
      const key = '019a0000-0000-7000-8000-000000000001';
      final request = {
        'idempotency_key': key,
        'source': source,
        'format': 'srt',
        'language': 'en',
        'media_duration_ms': null,
      };
      final script = File('${root.path}/ops.jsonl');
      await script.writeAsString(
        '${jsonEncode({'jsonrpc': '2.0', 'id': 1, 'method': 'process_subtitle', 'params': request})}\n',
      );
      // Both roots use the exact same non-secret service identity. Replaying a
      // completed request must not accidentally test a switch to Unconfigured.
      final fixture = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
      addTearDown(() => fixture.close(force: true));
      var fixtureCalls = 0;
      fixture.listen((request) async {
        await request.drain<void>();
        fixtureCalls++;
        request.response.headers.contentType = ContentType.json;
        request.response.write(
          jsonEncode({
            'choices': [
              {
                'finish_reason': 'stop',
                'message': {'content': '{"groups":[[0]]}'},
              },
            ],
          }),
        );
        await request.response.close();
      });
      const credentialRef = 'LINEWISE_NATIVE_BRIDGE_FIXTURE';
      const fixtureCredential = 'synthetic-loopback-fixture';
      final services = {
        'profiles': [
          {
            'id': 'bridge-fixture',
            'endpoint': 'http://127.0.0.1:${fixture.port}/chat/completions',
            'model': 'explicit-fixture',
            'credential_ref': credentialRef,
            'timeout_ms': 10000,
          },
        ],
        'routes': {'group_fragments': 'bridge-fixture'},
      };
      final config = File('${root.path}/services.json');
      await config.writeAsString(jsonEncode(services));
      final seeded = await Process.run(
        headless!,
        ['--db', db, '--script', script.path, '--config', config.path],
        environment: {credentialRef: fixtureCredential},
      );
      expect(seeded.exitCode, 0, reason: '${seeded.stderr}');
      final seededResponse =
          jsonDecode((seeded.stdout as String).trim()) as Map<String, dynamic>;
      expect(
        seededResponse['error'],
        isNull,
        reason: seededResponse.toString(),
      );
      expect(seededResponse['result'], isA<Map<String, dynamic>>());
      final seededResult = seededResponse['result'] as Map<String, dynamic>;
      expect(seededResult['sentence_count'], 1);
      expect(fixtureCalls, 1);

      await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
      try {
        final init = await handshake.init(
          req: handshake.InitRequest(apiVersion: kClientApiVersion),
        );
        expect(init.apiVersion, kClientApiVersion);
        const text = 'أهلاً कि 中文 ＡＢＣ 👩‍💻 e\u0301';
        final result = await echo.echoSubtitle(
          req: echo.EchoSubtitleRequest(
            subtitle: echo.Subtitle(
              lang: 'und',
              cues: [
                echo.SubtitleCue(
                  id: BigInt.one,
                  startMs: BigInt.zero,
                  endMs: BigInt.from(4000),
                  endEstimated: true,
                  text: text,
                  words: [],
                ),
              ],
            ),
          ),
        );
        expect(utf8.encode(result.cues.single.text), utf8.encode(text));
        expect(result.cues.single.endEstimated, isTrue);
        await session.openSession(dbPath: db);
        await session.openSession(dbPath: db);
        await session.configureServices(
          configJson: jsonEncode(services),
          secretsJson: jsonEncode({credentialRef: fixtureCredential}),
        );
        final material = await session.getMaterial(
          materialId: seededResult['material_id'] as String,
        );
        expect(material!.sentenceCount, BigInt.one);
        final replayed = await session.processSubtitle(
          request: session.ProcessSubtitleRequest(
            idempotencyKey: key,
            source: Uint8List.fromList(source),
            format: session.SubtitleFormat.srt,
            language: 'en',
          ),
          nowMs: PlatformInt64Util.from(0),
        );
        expect(replayed.materialId, seededResult['material_id']);
        expect(replayed.sentenceCount, BigInt.one);
        expect(fixtureCalls, 1, reason: 'Completed replay must not send again');
        await session.closeSession();
        await expectLater(
          session.getMaterial(materialId: material.materialId),
          throwsA(anything),
        );
        await File(db).rename('$db.closed');
      } finally {
        await session.closeSession();
        RustLib.dispose();
      }
    },
    skip: dll == null || headless == null
        ? 'Set LINEWISE_FFI_LIBRARY and LINEWISE_HEADLESS_EXE for native integration'
        : false,
  );
}
