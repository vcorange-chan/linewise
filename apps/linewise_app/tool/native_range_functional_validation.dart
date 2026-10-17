/// Shared, explicitly enabled native-range diagnostic. This is functional
/// evidence only: it does not measure milliseconds or replace human listening.
library;

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/platform.dart';

import 'native_validation.dart'
    show frame, invokeActualButton, require, waitIdle;

class _EndedReplyLost implements Exception {
  const _EndedReplyLost();
  @override
  String toString() => 'diagnostic_ended_reply_lost_after_shared_commit';
}

/// Only the opt-in range diagnostic loses a reply, after the real Rust call.
class _RangeProofApi extends NativeWorkspaceApi {
  _RangeProofApi(this.observeEnded);
  final Future<void> Function(Map request, Map response, bool dropped)
  observeEnded;
  bool loseNextEnded = false;
  int droppedReplies = 0;

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    final response = await super.query(command);
    final playback = command['playback'];
    if (playback is Map &&
        playback['intent'] is Map &&
        (playback['intent'] as Map)['ended'] is Map) {
      final dropped = loseNextEnded;
      if (dropped) {
        loseNextEnded = false;
        droppedReplies++;
      }
      await observeEnded(playback, response as Map, dropped);
      if (dropped) {
        throw const _EndedReplyLost();
      }
    }
    return response;
  }
}

/// Both native clients use this same fault injection and functional sequence.
class NativeRangeFunctionalValidation {
  NativeRangeFunctionalValidation({required this.report, required this.save}) {
    report['native_range_functional'] = proof;
  }

  final Map<String, dynamic> report;
  final void Function() save;
  final proof = <String, dynamic>{
    'ended_deliveries': <dynamic>[],
    'restarts': <dynamic>[],
    'expected_faults': <String>[],
    'mode_rate_trigger': 'shared_playback_intent',
    'loop_play_pause_trigger': 'actual_study_page_buttons',
    'human_listening': false,
  };
  _RangeProofApi? _api;

  NativeWorkspaceApi createApi(MediaKitDevice rawPlayer) {
    require(_api == null, 'Range diagnostic API already exists');
    return _api = _RangeProofApi((request, response, dropped) async {
      (proof['ended_deliveries'] as List).add({
        'issued': request,
        'shared_result': response,
        'reply_deliberately_lost': dropped,
        'native_eof': await rawPlayer.readPlaybackProperty('eof-reached'),
        'native_position': await rawPlayer.readPlaybackProperty('time-pos'),
      });
      save();
    });
  }

  bool recordExpectedError(Object error) {
    if (error is! _EndedReplyLost) {
      return false;
    }
    (proof['expected_faults'] as List).add(error.toString());
    return true;
  }

  /// Resolve the actual current Element again after scrolling/frame awaits.
  Future<void> _invokeLabel(GlobalKey capture, String label) async {
    Element? findCurrent() {
      final matches = <Element>[];
      void visit(Element element) {
        final widget = element.widget;
        if (widget is ButtonStyleButton &&
            widget.child is Text &&
            (widget.child as Text).data == label) {
          matches.add(element);
        }
        element.visitChildren(visit);
      }

      final context = capture.currentContext;
      if (context == null || !context.mounted) {
        return null;
      }
      visit(context as Element);
      require(matches.length <= 1, 'Actual label button is ambiguous: $label');
      return matches.firstOrNull;
    }

    await frame();
    final target = findCurrent();
    require(target != null, 'Actual label button missing: $label');
    await Scrollable.ensureVisible(target!, duration: Duration.zero);
    await frame();
    final current = findCurrent();
    require(current != null, 'Actual label button disappeared: $label');
    final button = current!.widget as ButtonStyleButton;
    require(button.onPressed != null, 'Actual label button disabled: $label');
    button.onPressed!();
  }

  Future<void> run({
    required WorkspaceController controller,
    required MediaKitDevice rawPlayer,
    required GlobalKey capture,
  }) async {
    report['phase'] = 'native_range_functional';
    await controller.playbackIntent({
      'mode': {'mode': 'intensive'},
    });
    await frame();
    final sentence = controller.currentSentence!;
    final start = sentence['start_ms'] as int;
    final end = sentence['end_ms'] as int;
    require(end > start, 'Current sentence has no nonempty native range');
    final rangeDuration = Duration(milliseconds: end - start);
    await _invokeLabel(capture, '循环本句');
    await waitIdle(controller);
    require(
      controller.playback?['play_until_ms'] == end,
      'Shared state did not issue the whole current sentence',
    );
    final rangeApi = _api;
    require(rangeApi != null, 'Create the shared range diagnostic API first');
    rangeApi!.loseNextEnded = true;
    final initialGeneration = controller.playback!['generation'] as int;
    await invokeActualButton(capture, const ValueKey('play-pause'));
    await waitIdle(controller);
    final observedGenerations = <int>{};
    final loopDeadline = Stopwatch()..start();
    while (observedGenerations.length < 3 &&
        loopDeadline.elapsed <
            rangeDuration * 6 + const Duration(seconds: 30)) {
      final view = Map<String, dynamic>.from(controller.playback!);
      final generation = view['generation'] as int;
      final position = double.tryParse(
        await rawPlayer.readPlaybackProperty('time-pos') ?? '',
      );
      final eof = await rawPlayer.readPlaybackProperty('eof-reached');
      final pause = await rawPlayer.readPlaybackProperty('pause');
      // A real EOF must have reached Rust for this generation to count as a
      // completed loop. Select/mode/play generations do not prove a rewind.
      final deliveries = proof['ended_deliveries'] as List;
      final fromEnd = deliveries.any(
        (dynamic item) =>
            item['shared_result']['generation'] == generation &&
            item['shared_result']['playing'] == true &&
            item['native_eof'] == 'yes' &&
            position != null &&
            position <
                (double.tryParse(item['native_position'] as String? ?? '') ??
                    -1),
      );
      if (generation > initialGeneration &&
          fromEnd &&
          view['playing'] == true &&
          eof == 'no' &&
          pause == 'no' &&
          position != null &&
          position * 1000 >= start &&
          position * 1000 < end &&
          observedGenerations.add(generation)) {
        (proof['restarts'] as List).add({
          'generation': generation,
          'shared_position_ms': view['position_ms'],
          'native_position_seconds': position,
          'native_eof': eof,
          'native_pause': pause,
          'issued_start_ms': start,
          'issued_end_ms': end,
        });
        save();
      }
      await Future<void>.delayed(const Duration(milliseconds: 40));
    }
    require(
      observedGenerations.length >= 3,
      'Three real native EOF/restart generations were not observed',
    );
    require(
      rangeApi.droppedReplies == 1 &&
          (proof['expected_faults'] as List).length == 1,
      'Exactly one committed Ended reply was not lost/recovered as intended',
    );
    require(
      controller.playback?['playing'] == true,
      'Loop stopped before the actual pause action',
    );
    await invokeActualButton(capture, const ValueKey('play-pause'));
    await waitIdle(controller);
    await rawPlayer.flushCommands();
    final paused = Map<String, dynamic>.from(controller.playback!);
    final pausedPosition = await rawPlayer.readPlaybackProperty('time-pos');
    final pausedGeneration = paused['generation'];
    final pauseDeadline = Stopwatch()..start();
    while (pauseDeadline.elapsed <
        rangeDuration + const Duration(milliseconds: 100)) {
      require(
        controller.playback?['playing'] == false &&
            controller.playback?['generation'] == pausedGeneration &&
            await rawPlayer.readPlaybackProperty('pause') == 'yes',
        'Paused native loop restarted or changed generation',
      );
      await Future<void>.delayed(const Duration(milliseconds: 80));
    }
    proof['pause_holds_for_whole_issued_range'] = true;
    proof['paused_projection'] = paused;
    proof['paused_native_position_before'] = pausedPosition;
    proof['paused_native_position_after'] = await rawPlayer
        .readPlaybackProperty('time-pos');
    await frame();
    await _invokeLabel(capture, '取消循环');
    await waitIdle(controller);
    await controller.playbackIntent({
      'mode': {'mode': 'continuous'},
    });
    await controller.playbackIntent({
      'rate': {'rate': 1.25},
    });
    require(
      controller.playback?['mode'] == 'continuous' &&
          controller.playback?['play_until_ms'] ==
              controller.sentences.last['end_ms'] &&
          controller.playback?['rate'] == 1.25,
      'Shared cancel-loop/continuous/rate state was not applied',
    );
    await frame();
    await invokeActualButton(capture, const ValueKey('play-pause'));
    await waitIdle(controller);
    final nativeEnd = double.tryParse(
      await rawPlayer.readPlaybackProperty('end') ?? '',
    );
    require(
      nativeEnd != null &&
          (nativeEnd * 1000).round() == controller.playback?['play_until_ms'],
      'Native full-course range was not restored after cancelling loop',
    );
    require(
      await rawPlayer.readPlaybackProperty('speed') == '1.250000' ||
          double.tryParse(
                await rawPlayer.readPlaybackProperty('speed') ?? '',
              ) ==
              1.25,
      'Native speed was not changed to the issued rate',
    );
    await invokeActualButton(capture, const ValueKey('play-pause'));
    await waitIdle(controller);
    require(
      controller.playback?['playing'] == false &&
          await rawPlayer.readPlaybackProperty('pause') == 'yes',
      'Continuous playback did not remain paused',
    );
    proof['continuous_after_cancel_loop'] = controller.playback;
    proof['scope_completed'] = true;
    save();
  }
}
