// Independent Dart process: its receipt counter survives GUI close/reopen.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'queue_acceptance_paths.dart';

Future<void> main(List<String> args) async {
  if (args.length != 3) {
    throw ArgumentError('Usage: queue_acceptance_peer.dart ROOT PORT MODE');
  }
  final root = await acceptanceDirectory(args[0]);
  final port = int.parse(args[1]);
  final mode = args[2];
  if (port < 1024 ||
      port > 65535 ||
      ![
        'hold-first',
        'drop-after-body',
        'reject-400',
        'success',
      ].contains(mode)) {
    throw ArgumentError(
      'Explicit unprivileged port and known fixture mode required',
    );
  }
  final receipts = File('${root.path}/peer-receipts.jsonl');
  var ordinal = 0;
  if (await receipts.exists()) {
    for (final line in await receipts.readAsLines()) {
      if (line.isEmpty) continue;
      final value = jsonDecode(line) as Map;
      if (value['event'] == 'request_received') ordinal++;
    }
  }
  final server = await HttpServer.bind(InternetAddress.loopbackIPv4, port);
  final holds = <Completer<void>>{};
  final holdTimers = <Timer>{};
  var stopping = false;
  int releaseHolds() {
    final released = holds.length;
    for (final hold in holds.toList()) {
      if (!hold.isCompleted) hold.complete();
    }
    for (final timer in holdTimers.toList()) {
      timer.cancel();
    }
    return released;
  }

  Future<void> stop() async {
    if (stopping) return;
    stopping = true;
    releaseHolds();
    await server.close(force: true);
  }

  Future<void> controlWrites = Future.value();
  final controls = stdin
      .transform(utf8.decoder)
      .transform(const LineSplitter())
      .listen((line) {
        if (line.trim() == 'release') {
          final released = releaseHolds();
          controlWrites = controlWrites.then(
            (_) => appendReceipt(receipts, {
              'event': 'holds_released',
              'pid': pid,
              'count': released,
            }),
          );
        }
        if (line.trim() == 'stop') unawaited(stop());
      });
  await File('${root.path}/peer-ready.json').writeAsString(
    jsonEncode({
      'pid': pid,
      'mode': mode,
      'port': port,
      'root': root.path,
      'prior_received': ordinal,
      'services': fixtureServices(port),
    }),
    flush: true,
  );
  await appendReceipt(receipts, {
    'event': 'peer_started',
    'pid': pid,
    'mode': mode,
  });
  final handlers = <Future<void>>{};
  await for (final request in server) {
    late final Future<void> handler;
    handler = () async {
      var current = 0;
      try {
        if (request.method != 'POST' ||
            ![
              '/primary/chat/completions',
              '/independent/chat/completions',
            ].contains(request.uri.path)) {
          request.response.statusCode = HttpStatus.notFound;
          await request.response.close();
          return;
        }
        final body = await utf8.decoder.bind(request).join();
        final wire = jsonDecode(body) as Map;
        final input =
            jsonDecode(wire['messages'][1]['content'] as String) as Map;
        current = ++ordinal;
        await appendReceipt(receipts, {
          'event': 'request_received',
          'ordinal': current,
          'pid': pid,
          'path': request.uri.path,
          'operation': input['operation'],
          'body_byte_length': utf8.encode(body).length,
          'input': input,
        });
        if (mode == 'drop-after-body') {
          final socket = await request.response.detachSocket(
            writeHeaders: false,
          );
          socket.destroy();
          await appendReceipt(receipts, {
            'event': 'connection_dropped_after_complete_body',
            'ordinal': current,
          });
          return;
        }
        if (mode == 'hold-first' && current == 1) {
          // stdin release ends the synthetic wait without closing the server.
          // Cancellation need not abort an already dispatched blocking HTTP.
          final hold = Completer<void>();
          holds.add(hold);
          void releaseHold() {
            if (!hold.isCompleted) hold.complete();
          }

          final timer = Timer(const Duration(minutes: 15), releaseHold);
          holdTimers.add(timer);
          unawaited(
            request.response.done.then<void>(
              (_) => releaseHold(),
              onError: (Object error, StackTrace stack) => releaseHold(),
            ),
          );
          try {
            if (stopping) releaseHold();
            await hold.future;
          } finally {
            timer.cancel();
            holdTimers.remove(timer);
            holds.remove(hold);
          }
          await appendReceipt(receipts, {
            'event': 'hold_finished',
            'ordinal': current,
          });
        }
        if (mode == 'reject-400') {
          request.response.statusCode = HttpStatus.badRequest;
          request.response.headers.contentType = ContentType.json;
          request.response.write(
            jsonEncode({
              'error': {
                'code': 'fixture_invalid_input',
                'type': 'invalid_request_error',
                'message': 'Synthetic loopback fixture rejected this request intentionally.',
              },
            }),
          );
        } else {
          if (input['operation'] != 'group_fragments') {
            throw StateError(
              'Unexpected fixture operation ${input['operation']}',
            );
          }
          final response = input['mode'] == 'grouping_seam'
              ? {'decision': 'keep'}
              : {
                  'groups': [
                    for (var i = 0; i < (input['cues'] as List).length; i++)
                      [i],
                  ],
                };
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
        }
        await request.response.close();
        await appendReceipt(receipts, {
          'event': 'response_closed',
          'ordinal': current,
          'status': request.response.statusCode,
        });
      } catch (error) {
        await appendReceipt(receipts, {
          'event': 'wire_error',
          'ordinal': current,
          'error': '$error',
        });
      }
    }();
    handlers.add(handler);
    unawaited(handler.whenComplete(() => handlers.remove(handler)));
  }
  await Future.wait(handlers.toList());
  await controls.cancel();
  await controlWrites;
  for (final timer in holdTimers) {
    timer.cancel();
  }
  await appendReceipt(receipts, {'event': 'peer_stopped', 'pid': pid});
}
