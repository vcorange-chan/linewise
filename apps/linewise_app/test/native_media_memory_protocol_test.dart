import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import '../tool/android_media_fixture.dart';
import '../tool/android_media_memory.dart' show MediaMilestones;

Future<Map<String, dynamic>> _publishedRequest(
  File mailbox,
  int sequence,
) async {
  final clock = Stopwatch()..start();
  while (clock.elapsed < const Duration(seconds: 10)) {
    try {
      if (await mailbox.exists()) {
        final request = mediaMap(jsonDecode(await mailbox.readAsString()));
        if (request['seq'] == sequence) return request;
      }
    } on PathAccessException catch (error) {
      // The writer flushes and closes .part before rename. A Windows replacement
      // can briefly deny this simulated host reader's open; it is not an ACK.
      // Malformed JSON and every other IO failure still fail this test.
      if (!Platform.isWindows || error.osError?.errorCode != 32) rethrow;
    }
    await Future<void>.delayed(const Duration(milliseconds: 10));
  }
  throw TimeoutException('No published request for sequence $sequence');
}

void main() {
  test('actual mailbox waits for complete ACK and forbids repeated phase', () async {
    final root = await Directory.systemTemp.createTemp('omp-media-capture-');
    final identities = {'entry_sha256': List.filled(64, 'a').join()};
    final capture = MediaMilestones(root, 'run', 'fresh', identities);
    final requested = Completer<Map<String, dynamic>>();
    final call = capture.capture('baseline', {'native_stop_proof': false});
    try {
      final mailbox = File('${root.path}/milestone-request.json');
      final request = await _publishedRequest(mailbox, 1);
      requested.complete(request);
      expect(request['seq'], 1);
      expect(request['facts'], {'native_stop_proof': false});
      final immutable = File(
        '${root.path}/milestone-1-${request['nonce']}.json',
      );
      expect(await immutable.readAsString(), await mailbox.readAsString());
      final ack = File('${root.path}/milestone-ack-1-${request['nonce']}.json');
      await ack.writeAsString('{', flush: true);
      // An incomplete no-replace host write is not a failed business response.
      await Future<void>.delayed(const Duration(milliseconds: 120));
      expect(capture.phases, isEmpty);
      await ack.writeAsString(
        jsonEncode({
          'schema_version': 1,
          'run_id': 'run',
          'run_nonce': 'fresh',
          'seq': 1,
          'nonce': request['nonce'],
          'identities': identities,
          'request_sha256': await mediaSha(immutable),
          'host_observation_id': '001-baseline',
          'status': 'captured',
        }),
        flush: true,
      );
      await call;
      expect(capture.phases, ['baseline']);
      await expectLater(capture.capture('baseline', {}), throwsStateError);
      expect((await requested.future)['facts'], {'native_stop_proof': false});
      final negative = capture.capture('asr_next_observed', {
        'original_request_id': 'captured-before-await',
      });
      final next = await _publishedRequest(mailbox, 2);
      final secondImmutable = File(
        '${root.path}/milestone-2-${next['nonce']}.json',
      );
      final negativeAck = File(
        '${root.path}/milestone-ack-2-${next['nonce']}.json',
      );
      // Attach the failure expectation before delivering the negative ACK.
      final failed = expectLater(
        negative,
        throwsA(
          isA<StateError>().having(
            (e) => e.message,
            'explicit unavailable',
            contains('observation unavailable'),
          ),
        ),
      );
      await negativeAck.writeAsString(
        jsonEncode({
          'schema_version': 1,
          'run_id': 'run',
          'run_nonce': 'fresh',
          'seq': 2,
          'nonce': next['nonce'],
          'identities': identities,
          'request_sha256': await mediaSha(secondImmutable),
          'host_observation_id': '002-asr_next_observed',
          'status': 'unavailable',
          'reason': 'next_start_not_observed',
        }),
        flush: true,
      );
      await failed;
      expect(capture.phases, ['baseline']);
    } finally {
      // The outstanding call is completed above before removing its own root.
      if (capture.phases.isNotEmpty) await root.delete(recursive: true);
    }
  }, timeout: const Timeout(Duration(seconds: 30)));
}
