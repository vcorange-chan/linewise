/// Diagnostic inputs only. Production core owns all edit/mute/render decisions.
library;

import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:uuid/uuid.dart';

Map<String, dynamic> mediaMap(dynamic value) =>
    Map<String, dynamic>.from(value as Map);

void mediaCheck(bool condition, String message) {
  if (!condition) throw StateError(message);
}

/// Hash children finish before returning; neither a shell nor a model is run.
Future<String> mediaSha(File file) async {
  final result = Platform.isAndroid
      ? await Process.run('/system/bin/toybox', ['sha256sum', file.path])
      : await Process.run(r'C:\Windows\System32\certutil.exe', [
          '-hashfile',
          file.path,
          'SHA256',
        ]);
  mediaCheck(result.exitCode == 0, 'File identity command failed');
  return parseMediaSha(result.stdout.toString(), android: Platform.isAndroid);
}

String parseMediaSha(String output, {required bool android}) {
  final matches = const LineSplitter()
      .convert(output)
      .map((line) {
        // certutil's title contains the input path, which may itself be a hash.
        // toybox emits one digest token followed by two spaces and that path.
        return (android
                ? RegExp(r'^([0-9a-fA-F]{64})  .+$')
                : RegExp(r'^([0-9a-fA-F]{64})$'))
            .firstMatch(line.trim());
      })
      .whereType<RegExpMatch>()
      .map((m) => m.group(1)!.toLowerCase())
      .toList();
  mediaCheck(matches.length == 1, 'Ambiguous file identity');
  return matches.single;
}

Future<void> mediaAtomicJson(File target, Object data) async {
  final part = File('${target.path}.part');
  await part.writeAsString(jsonEncode(data), flush: true);
  await part.rename(target.path);
}

class DeclaredMediaSpec {
  DeclaredMediaSpec(this.json) {
    mediaCheck(
      jsonEncode(json) == jsonEncode(expected),
      'Unknown declared fixture',
    );
  }
  final Map<String, dynamic> json;
  static const expected = <String, dynamic>{
    'schema_version': 1,
    'scope': 'declared_word_times_and_loopback_semantics_not_model_inference',
    'sample_rate_hz': 16000,
    'channels': 1,
    'bits_per_sample': 16,
    'frequency_hz': 880,
    'amplitude': 12000,
    'short_duration_ms': 1000,
    'long_duration_ms': 61000,
    'first_text': 'um we can go home now',
    'first_word_edges_ms': [0, 300, 440, 580, 720, 860, 1000],
    'tail_text': 'we can go home again now',
    'delete_scalar_range': [0, 3],
    'declared_deleted_words': [0, 1],
    'protection_ms': 50,
    'fade_ms': 30,
  };

  Uint8List wav({required bool long}) {
    final frames = long ? 976000 : 16000;
    final data = ByteData(44 + frames * 2);
    void text(int at, String value) {
      for (var i = 0; i < value.length; i++) {
        data.setUint8(at + i, value.codeUnitAt(i));
      }
    }

    text(0, 'RIFF');
    data.setUint32(4, data.lengthInBytes - 8, Endian.little);
    text(8, 'WAVEfmt ');
    data.setUint32(16, 16, Endian.little);
    data.setUint16(20, 1, Endian.little);
    data.setUint16(22, 1, Endian.little);
    data.setUint32(24, 16000, Endian.little);
    data.setUint32(28, 32000, Endian.little);
    data.setUint16(32, 2, Endian.little);
    data.setUint16(34, 16, Endian.little);
    text(36, 'data');
    data.setUint32(40, frames * 2, Endian.little);
    for (var i = 0; i < frames; i++) {
      data.setInt16(
        44 + i * 2,
        (12000 * math.sin(2 * math.pi * 880 * i / 16000)).round(),
        Endian.little,
      );
    }
    return data.buffer.asUint8List();
  }

  Map<String, dynamic> response({required bool long}) {
    Map<String, dynamic> segment(
      String text,
      int start,
      int end,
      List<int> edges,
    ) => {
      'start': start / 1000,
      'end': end / 1000,
      'text': text,
      'words': [
        for (var i = 0; i < text.split(' ').length; i++)
          {
            'start': edges[i] / 1000,
            'end': edges[i + 1] / 1000,
            'word': text.split(' ')[i],
            'probability': 0.99,
          },
      ],
    };
    return {
      'language': 'en',
      'segments': [
        segment(
          expected['first_text'] as String,
          0,
          1000,
          List<int>.from(expected['first_word_edges_ms'] as List),
        ),
        if (long)
          for (var j = 0; j < 12; j++)
            segment(
              expected['tail_text'] as String,
              1000 + j * 5000,
              6000 + j * 5000,
              [for (var i = 0; i <= 6; i++) 1000 + j * 5000 + i * 800],
            ),
      ],
    };
  }
}

/// Explicit local HTTP fixture, with independent verifier identity. No ASR.
class DeclaredMediaServer {
  DeclaredMediaServer._(this.server) {
    server.listen((request) async {
      try {
        final wire = mediaMap(
          jsonDecode(await utf8.decoder.bind(request).join()),
        );
        final input = mediaMap(
          jsonDecode((wire['messages'] as List).last['content'] as String),
        );
        final op = input['operation'];
        calls.add({'operation': op, 'path': request.uri.path});
        dynamic reply;
        switch (op) {
          case 'group_fragments':
            reply = input['mode'] == 'grouping_seam'
                ? {'decision': 'keep'}
                : {
                    'groups': [
                      for (var i = 0; i < (input['cues'] as List).length; i++)
                        [i],
                    ],
                  };
          case 'rewrite_sentence':
            final text = input['sentence']['raw_text'] as String;
            final remove = text == DeclaredMediaSpec.expected['first_text'];
            reply = {
              'schema_version': 2,
              'ops': [
                if (remove)
                  {
                    'op': 'delete',
                    'src_span': {'start': 0, 'end': 3},
                    'new_text': null,
                    'ts': {'from_word': 0, 'to_word': 1},
                    'grounded': true,
                    'reason': 'filler',
                  },
                {
                  'op': 'keep',
                  'src_span': {
                    'start': remove ? 3 : 0,
                    'end': text.runes.length,
                  },
                  'new_text': null,
                  'ts': null,
                  'grounded': null,
                  'reason': null,
                },
              ],
            };
          case 'verify_equivalence':
            reply = {'verdict': 'pass'};
          case 'translate':
            reply = {'translation': '声明词戳诊断夹具，不表示模型质量。'};
          default:
            throw StateError('Unexpected fixture operation');
        }
        request.response.headers.contentType = ContentType.json;
        request.response.write(
          jsonEncode({
            'choices': [
              {
                'finish_reason': 'stop',
                'message': {'content': jsonEncode(reply)},
              },
            ],
          }),
        );
      } catch (error) {
        errors.add(error.toString());
        request.response.statusCode = 500;
      } finally {
        await request.response.close();
      }
    });
  }
  static Future<DeclaredMediaServer> start() async => DeclaredMediaServer._(
    await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
  );
  final HttpServer server;
  final calls = <Map<String, dynamic>>[];
  final errors = <String>[];
  Map<String, dynamic> get config => {
    'profiles': [
      for (final id in ['declared-primary', 'declared-independent'])
        {
          'id': id,
          'endpoint': 'http://127.0.0.1:${server.port}/$id/chat/completions',
          'model': 'explicit-$id-fixture',
          'credential_ref': 'declared-only',
          'timeout_ms': 10000,
        },
    ],
    'routes': {
      'group_fragments': 'declared-primary',
      'rewrite_sentence': 'declared-primary',
      'verify_equivalence': 'declared-independent',
      'translate': 'declared-primary',
    },
  };
  Map<String, String> get secrets => {
    'declared-only': 'synthetic-loopback-only',
  };
}

/// Runs actual import/preparation. Times/semantics are declared, not recognized.
Future<String> prepareDeclaredMedia(
  Directory root,
  DeclaredMediaSpec spec, {
  required bool long,
  Map<String, String>? requestIds,
}) async {
  await root.create(recursive: true);
  final pcm = File('${root.path}/source.wav');
  final raw = File('${root.path}/declared-response.json');
  final model = File('${root.path}/declared-identity-NOT-A-MODEL.txt');
  for (final file in [pcm, raw, model]) {
    mediaCheck(!await file.exists(), 'Declared input already exists');
  }
  await pcm.writeAsBytes(spec.wav(long: long), flush: true);
  await raw.writeAsString(jsonEncode(spec.response(long: long)), flush: true);
  await model.writeAsString(
    'Declared timing fixture identity; NEVER load for inference.\n',
    flush: true,
  );
  final importId = const Uuid().v7();
  requestIds?['local_transcript'] = importId;
  final imported = await native.importLocalTranscript(
    requestJson: jsonEncode({
      'idempotency_key': importId,
      'pcm_path': pcm.path,
      'source_path': null,
      'language': 'en',
      'raw_response_path': raw.path,
      'model_path': model.path,
    }),
    nowMs: PlatformInt64Util.from(DateTime.now().millisecondsSinceEpoch),
  );
  final prepareId = const Uuid().v7();
  requestIds?['prepare'] = prepareId;
  final prepared = mediaMap(
    jsonDecode(
      await native.prepareCourse(
        requestJson: jsonEncode({
          'request_id': prepareId,
          'material_id': imported.materialId,
          'target_language': 'zh',
        }),
        nowMs: PlatformInt64Util.from(DateTime.now().millisecondsSinceEpoch),
      ),
    ),
  );
  final first = (prepared['sentences'] as List).first as Map;
  mediaCheck(
    first['clean_text'] == 'we can go home now',
    'Declared deletion did not pass real guards',
  );
  return imported.materialId;
}

Future<Map<String, dynamic>> attachDeclaredMedia(
  Directory root,
  String id,
  File pcm,
  File video,
) async => mediaMap(
  jsonDecode(
    await native.attachAudio(
      requestJson: jsonEncode({
        'request_id': const Uuid().v7(),
        'material_id': id,
        'source_path': pcm.path,
        'source_media_path': video.path,
        'workspace_dir': '${root.path}/media',
        'ffmpeg_path': null,
        'ffprobe_path': null,
      }),
      nowMs: PlatformInt64Util.from(DateTime.now().millisecondsSinceEpoch),
    ),
  ),
);

/// Independent sample oracle; consumes Rust spans rather than planning edits.
Map<String, dynamic> verifyDeclaredPcm(
  Uint8List raw,
  Uint8List clean,
  Map<String, dynamic> contract,
) {
  ByteData pcm(Uint8List bytes) {
    mediaCheck(
      bytes.length >= 44 &&
          ascii.decode(bytes.sublist(0, 4)) == 'RIFF' &&
          ascii.decode(bytes.sublist(8, 12)) == 'WAVE',
      'Invalid WAV',
    );
    final d = ByteData.sublistView(bytes);
    int? at;
    int? size;
    var offset = 12;
    var fmt = false;
    while (offset + 8 <= bytes.length) {
      final n = d.getUint32(offset + 4, Endian.little);
      mediaCheck(offset + 8 + n <= bytes.length, 'Truncated WAV chunk');
      final tag = ascii.decode(bytes.sublist(offset, offset + 4));
      if (tag == 'fmt ') {
        mediaCheck(
          n >= 16 &&
              d.getUint16(offset + 8, Endian.little) == 1 &&
              d.getUint16(offset + 10, Endian.little) == 1 &&
              d.getUint32(offset + 12, Endian.little) == 16000 &&
              d.getUint16(offset + 22, Endian.little) == 16,
          'Unexpected WAV format',
        );
        fmt = true;
      }
      if (tag == 'data') {
        mediaCheck(at == null, 'Multiple data chunks');
        at = offset + 8;
        size = n;
      }
      offset += 8 + n + (n % 2);
    }
    mediaCheck(
      fmt && at != null && size != null && size.isEven,
      'Missing PCM data',
    );
    return ByteData.sublistView(bytes, at!, at + size!);
  }

  final a = pcm(raw), b = pcm(clean), frames = a.lengthInBytes ~/ 2;
  mediaCheck(
    a.lengthInBytes == b.lengthInBytes &&
        frames == contract['source_pcm_samples'] &&
        frames == contract['rendered_pcm_samples'] &&
        contract['sample_rate_hz'] == 16000,
    'Frame contract mismatch',
  );
  final spans = (contract['mute_spans']['spans'] as List).cast<Map>();
  mediaCheck(spans.isNotEmpty, 'No actual shared mute span');
  final edges = [
    for (final span in spans)
      (
        ((span['start_ms'] as int) * 16000 + 999) ~/ 1000,
        ((span['end_ms'] as int) * 16000 + 999) ~/ 1000,
      ),
  ];
  var previous = 0;
  for (final (start, end) in edges) {
    mediaCheck(
      previous <= start && start < end && end <= frames,
      'Invalid mute interval',
    );
    previous = end;
  }
  var changed = 0, zeros = 0, outside = 0;
  for (var i = 0; i < frames; i++) {
    final before = a.getInt16(i * 2, Endian.little),
        after = b.getInt16(i * 2, Endian.little);
    var muted = false, fade = false;
    for (final (start, end) in edges) {
      muted |= i >= start && i < end;
      fade |= i >= math.max(0, start - 480) && i < math.min(frames, end + 480);
    }
    if (muted) {
      mediaCheck(after == 0, 'Nonzero mute payload');
      zeros++;
    }
    if (!fade) {
      mediaCheck(before == after, 'Outside fade payload changed');
      outside++;
    }
    if (before != after) changed++;
  }
  mediaCheck(
    changed > 0 && zeros > 0 && outside > 0,
    'No meaningful raw/clean difference',
  );
  return {
    'frames': frames,
    'changed_samples': changed,
    'zero_samples': zeros,
    'outside_fade_equal_samples': outside,
    'mute_spans': spans,
    'declared_word_timing_not_asr_quality': true,
  };
}

/// ACK only binds host observation to exact bytes. It confers no business proof.
void verifyMediaAck(
  Map<String, dynamic> ack,
  Map<String, dynamic> request,
  String hash,
) {
  final identities = mediaMap(request['identities']);
  final actual = mediaMap(ack['identities']);
  mediaCheck(
    ack['schema_version'] == 1 &&
        ack['status'] == 'captured' &&
        ack['run_id'] == request['run_id'] &&
        ack['run_nonce'] == request['run_nonce'] &&
        ack['seq'] == request['seq'] &&
        ack['nonce'] == request['nonce'] &&
        ack['request_sha256'] == hash &&
        actual.length == identities.length &&
        identities.entries.every((entry) => actual[entry.key] == entry.value) &&
        ack['host_observation_id'] ==
            '${(request['seq'] as int).toString().padLeft(3, '0')}-${request['phase']}',
    'Stale/mismatched host capture ACK',
  );
}
