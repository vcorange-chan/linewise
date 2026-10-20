import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:crypto/crypto.dart';

import '../tool/windows_cloud_memory_peer.dart';

Future<({Map<String, dynamic>? result, Object? error})> upload({
  required int actualBytes,
  required int expectedBytes,
  String model = 'scribe_v2',
}) async {
  final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
  final result = Completer<({Map<String, dynamic>? result, Object? error})>();
  final subscription = server.listen((request) async {
    try {
      final value = await consumeCloudMemoryUpload(
        request,
        expectedFileBytes: expectedBytes,
        perChunkDelay: Duration.zero,
      );
      result.complete((result: value, error: null));
    } catch (error) {
      result.complete((result: null, error: error));
    } finally {
      request.response.write('fixture');
      await request.response.close();
    }
  });
  final client = HttpClient();
  try {
    final request = await client.postUrl(
      Uri.parse('http://127.0.0.1:${server.port}/transcribe'),
    );
    request.headers.contentType = ContentType(
      'multipart',
      'form-data',
      parameters: {'boundary': 'fixture-boundary'},
    );
    for (final field in {
      'model_id': model,
      'timestamps_granularity': 'word',
      'webhook': 'false',
    }.entries) {
      request.add(
        utf8.encode(
          '--fixture-boundary\r\n'
          'Content-Disposition: form-data; name="${field.key}"\r\n\r\n'
          '${field.value}\r\n',
        ),
      );
    }
    request.add(
      utf8.encode(
        '--fixture-boundary\r\n'
        'Content-Disposition: form-data; name="file"; filename="audio.wav"\r\n'
        'Content-Type: audio/wav\r\n\r\n',
      ),
    );
    final header = Uint8List(44);
    header.setRange(0, 4, ascii.encode('RIFF'));
    header.setRange(8, 12, ascii.encode('WAVE'));
    request.add(header);
    var remaining = actualBytes - 44;
    final block = List<int>.filled(257, 23);
    while (remaining > 0) {
      final count = remaining < block.length ? remaining : block.length;
      request.add(block.sublist(0, count));
      remaining -= count;
    }
    request.add(utf8.encode('\r\n--fixture-boundary--\r\n'));
    final response = await request.close();
    await response.drain<void>();
    return await result.future;
  } finally {
    client.close(force: true);
    await subscription.cancel();
    await server.close(force: true);
  }
}

void main() {
  test(
    'reading follower and timed seed use distinct declared grouping shapes',
    () {
      expect(
        cloudMemoryGroupingReply({
          'operation': 'group_fragments',
          'mode': 'untimed_text',
          'text': cloudMemoryFollowerText,
        }),
        {
          'sentences': [cloudMemoryFollowerText],
        },
      );
      expect(
        cloudMemoryGroupingReply({
          'operation': 'group_fragments',
          'mode': 'cue_groups',
          'cues': [{}, {}],
        }),
        {
          'groups': [
            [0],
            [1],
          ],
        },
      );
    },
  );
  test(
    'multipart audio is consumed over chunks with only header retained',
    () async {
      const size = 1024 * 1024 + 44;
      final value = await upload(actualBytes: size, expectedBytes: size);
      expect(value.error, isNull);
      expect(value.result!['file_bytes'], size);
      final expected = Uint8List(size)..fillRange(44, size, 23);
      expected.setRange(0, 4, ascii.encode('RIFF'));
      expected.setRange(8, 12, ascii.encode('WAVE'));
      expect(value.result!['file_sha256'], sha256.convert(expected).toString());
      expect(value.result!['retained_audio_bytes'], 44);
      expect(value.result!['file_chunks'], greaterThan(1));
      expect(value.result!['body_bytes'], greaterThan(size));
      expect(value.result!['fields']['model_id'], 'scribe_v2');
    },
  );
  test(
    'incomplete upload cannot produce a successful upload receipt',
    () async {
      final value = await upload(actualBytes: 2048, expectedBytes: 4096);
      expect(value.result, isNull);
      expect(value.error, isA<FormatException>());
    },
  );
  test('wrong provider request fields are rejected after the body', () async {
    final value = await upload(
      actualBytes: 2048,
      expectedBytes: 2048,
      model: 'unexpected-model',
    );
    expect(value.result, isNull);
    expect(value.error, isA<FormatException>());
  });
}
