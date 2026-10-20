// Explicit independent loopback peer. No Flutter, native model or real key.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:mime/mime.dart';
import 'package:crypto/crypto.dart';

import 'queue_acceptance_paths.dart';

const cloudMemoryFileBytes = 460800044;
const cloudMemoryCredential = 'synthetic-cloud-memory-only';
const cloudMemoryFollowerText =
    'This is a declared reading-only follower. No audio alignment.';

/// Fixed diagnostic semantics only; production Rust still owns grouping.
Map<String, dynamic> cloudMemoryGroupingReply(Map<String, dynamic> input) {
  if (input['operation'] != 'group_fragments') {
    throw const FormatException('Unexpected grouping fixture operation');
  }
  if (input['mode'] == 'untimed_text') {
    if (input['text'] != cloudMemoryFollowerText) {
      throw const FormatException('Unexpected reading follower');
    }
    return {
      'sentences': [cloudMemoryFollowerText],
    };
  }
  if (input['mode'] == 'grouping_seam') return {'decision': 'keep'};
  final cues = input['cues'] as List;
  return {
    'groups': [
      for (var i = 0; i < cues.length; i++) [i],
    ],
  };
}

class _DigestSink implements Sink<Digest> {
  Digest? value;
  @override
  void add(Digest data) {
    value = data;
  }

  @override
  void close() {}
}

/// Consume multipart incrementally, retaining small fields and the WAV header.
Future<Map<String, dynamic>> consumeCloudMemoryUpload(
  HttpRequest request, {
  required int expectedFileBytes,
  Duration perChunkDelay = const Duration(milliseconds: 4),
}) async {
  final boundary = request.headers.contentType?.parameters['boundary'];
  if (boundary == null || boundary.isEmpty) {
    throw const FormatException('Multipart boundary required');
  }
  var bodyBytes = 0, fileBytes = 0, chunks = 0, files = 0;
  final digest = _DigestSink();
  final hash = sha256.startChunkedConversion(digest);
  final header = <int>[];
  final fields = <String, String>{};
  final counted = request.map((bytes) {
    bodyBytes += bytes.length;
    return bytes;
  });
  await for (final part in MimeMultipartTransformer(boundary).bind(counted)) {
    final disposition = part.headers['content-disposition'] ?? '';
    final name = RegExp(r'(?:^|;)\s*name="([^"]+)"')
        .firstMatch(disposition)
        ?.group(1);
    if (name == 'file') {
      files++;
      await for (final chunk in part) {
        fileBytes += chunk.length;
        chunks++;
        hash.add(chunk);
        if (fileBytes > expectedFileBytes) {
          throw const FormatException('Unexpected upload length');
        }
        for (final byte in chunk.take(44 - header.length)) {
          header.add(byte);
        }
        if (perChunkDelay != Duration.zero) {
          await Future<void>.delayed(perChunkDelay);
        }
      }
    } else {
      final value = <int>[];
      await for (final chunk in part) {
        if (value.length + chunk.length > 8192) {
          throw const FormatException('Unexpected large form field');
        }
        value.addAll(chunk);
      }
      if (name == null || fields.containsKey(name)) {
        throw const FormatException('Unexpected multipart form field');
      }
      fields[name] = utf8.decode(value);
    }
  }
  hash.close();
  if (files != 1 ||
      fileBytes != expectedFileBytes ||
      header.length != 44 ||
      ascii.decode(header.take(4).toList()) != 'RIFF' ||
      ascii.decode(header.sublist(8, 12)) != 'WAVE' ||
      (request.contentLength >= 0 && request.contentLength != bodyBytes)) {
    throw const FormatException('Incomplete WAV upload');
  }
  if (fields['model_id'] != 'scribe_v2' ||
      fields['timestamps_granularity'] != 'word' ||
      fields['webhook'] != 'false') {
    throw const FormatException('Unexpected ElevenLabs request fields');
  }
  return {
    'body_bytes': bodyBytes,
    'file_bytes': fileBytes,
    'file_sha256': digest.value.toString(),
    'file_chunks': chunks,
    'retained_audio_bytes': header.length,
    'fields': fields,
    'scope': 'Streamed byte count and WAV header, not an ASR quality result',
  };
}

Future<void> main(List<String> args) async {
  if (args.length != 2) {
    throw ArgumentError('Usage: windows_cloud_memory_peer.dart ROOT PORT');
  }
  final root = await acceptanceDirectory(args[0]);
  final port = int.parse(args[1]);
  if (port < 1024 || port > 65535) {
    throw ArgumentError('Explicit unprivileged loopback port required');
  }
  final release = File('${root.path}/release-first-response');
  if (await release.exists() ||
      await File('${root.path}/peer-ready.json').exists()) {
    throw StateError('Fresh peer fixture directory required');
  }
  final receipts = File('${root.path}/peer-receipts.jsonl');
  final server = await HttpServer.bind(InternetAddress.loopbackIPv4, port);
  final gate = Completer<void>();
  final handlers = <Future<void>>{};
  var received = 0, semanticReceived = 0;
  var stopping = false;
  final releasePoll = Timer.periodic(const Duration(milliseconds: 100), (_) {
    if (release.existsSync() && !gate.isCompleted) gate.complete();
  });
  final commands = stdin
      .transform(utf8.decoder)
      .transform(const LineSplitter())
      .listen((line) {
        if (line.trim() == 'stop' && !stopping) {
          stopping = true;
          if (!gate.isCompleted) gate.complete();
          unawaited(server.close(force: false));
        }
      });
  await File('${root.path}/peer-ready.json').writeAsString(
    jsonEncode({
      'pid': pid,
      'port': port,
      'expected_file_bytes': cloudMemoryFileBytes,
      'endpoint': 'http://127.0.0.1:$port/eleven/file',
      'scope': 'Synthetic loopback file ASR; no real supplier',
    }),
    flush: true,
  );
  try {
    await for (final request in server) {
      late final Future<void> handler;
      handler = () async {
        var ordinal = 0;
        try {
          if (request.method == 'POST' &&
              request.uri.path == '/follower/chat/completions') {
            final wire =
                jsonDecode(await utf8.decoder.bind(request).join()) as Map;
            final input = Map<String, dynamic>.from(
              jsonDecode((wire['messages'] as List).last['content'] as String)
                  as Map,
            );
            final response = cloudMemoryGroupingReply(input);
            await appendReceipt(receipts, {
              'event': 'semantic_request_entered',
              'ordinal': ++semanticReceived,
              'operation': input['operation'],
              'mode': input['mode'],
              'path': request.uri.path,
            });
            request.response.headers.contentType = ContentType.json;
            request.response.write(
              jsonEncode({
                'choices': [
                  {
                    'finish_reason': 'stop',
                    'message': {'content': jsonEncode(response)},
                  },
                ],
              }),
            );
            await request.response.close();
            return;
          }
          ordinal = ++received;
          await appendReceipt(receipts, {
            'event': 'request_entered',
            'ordinal': ordinal,
            'pid': pid,
            'path': request.uri.path,
            'content_length': request.contentLength,
          });
          if (ordinal != 1 ||
              request.method != 'POST' ||
              request.uri.path != '/eleven/file' ||
              request.headers.value('xi-api-key') != cloudMemoryCredential) {
            throw const FormatException('Unexpected fixture request');
          }
          final upload = await consumeCloudMemoryUpload(
            request,
            expectedFileBytes: cloudMemoryFileBytes,
          );
          await File('${root.path}/upload-complete.json').writeAsString(
            jsonEncode({'ordinal': ordinal, ...upload}),
            flush: true,
          );
          await appendReceipt(receipts, {
            'event': 'body_complete_response_held',
            'ordinal': ordinal,
            ...upload,
          });
          await gate.future;
          request.response.headers.contentType = ContentType.json;
          request.response.write(
            jsonEncode({
              'language_code': 'eng',
              'text': 'Declared upload fixture.',
              'words': [
                {'type': 'word', 'text': 'Declared', 'start': 0.0, 'end': 0.2},
                {'type': 'word', 'text': 'upload', 'start': 0.2, 'end': 0.5},
                {'type': 'word', 'text': 'fixture.', 'start': 0.5, 'end': 0.9},
              ],
            }),
          );
          await request.response.close();
          await appendReceipt(receipts, {
            'event': 'response_closed',
            'ordinal': ordinal,
            'status': 200,
          });
        } catch (error) {
          await appendReceipt(receipts, {
            'event': 'peer_error',
            'ordinal': ordinal,
            'error': '$error',
          });
          try {
            request.response.statusCode = 400;
            await request.response.close();
          } catch (_) {
            /* Preserve the first peer error. */
          }
        }
      }();
      handlers.add(handler);
      unawaited(handler.whenComplete(() => handlers.remove(handler)));
    }
  } finally {
    releasePoll.cancel();
    await commands.cancel();
    await Future.wait(handlers);
    await appendReceipt(receipts, {
      'event': 'peer_stopped',
      'pid': pid,
      'received_requests': received,
      'semantic_requests': semanticReceived,
    });
  }
}
