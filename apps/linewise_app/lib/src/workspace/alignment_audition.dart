import 'dart:async';

import 'package:flutter/foundation.dart';

import 'controller.dart';
import 'playback_events.dart';
import 'session_lifetime.dart';

typedef AlignmentAuditionDeviceFactory = PlaybackDevice Function(
  Future<void> Function(PlaybackDeviceEvent) onEvent,
  void Function(Object) onError,
);

/// Owns only preview transport. Ranges, generations and end decisions come
/// from Rust; this owner never writes the current course's playback progress.
class AlignmentAudition extends ChangeNotifier {
  AlignmentAudition({
    required this.binding,
    required this.query,
    required this.pauseMain,
    required this.isCurrent,
    required this.createDevice,
    this.initialCommand,
  });

  final Map<String, dynamic> binding;
  final Map<String, dynamic>? initialCommand;
  final Future<dynamic> Function(Map<String, dynamic>) query;
  final Future<void> Function() pauseMain;
  final bool Function() isCurrent;
  final AlignmentAuditionDeviceFactory createDevice;
  PlaybackDevice? _device;
  Map<String, dynamic>? view;
  Map<String, dynamic>? candidate;
  Object? error;
  bool busy = false;
  bool _closed = false;
  bool _notifierDisposed = false;
  int _revision = 0;
  String? _id;
  Future<void>? _opening;
  Future<void>? _closing;
  final Set<Future<void>> _pending = {};
  bool get closed => _closed;
  String? get auditionId => _id;
  bool get playing => !_closed && view?['playing'] == true;
  bool _current(int revision) =>
      !_closed && isCurrent() && revision == _revision;

  void _notify() {
    if (!_notifierDisposed) notifyListeners();
  }

  Future<T> _track<T>(Future<T> Function() action) {
    final result = Future<T>.sync(action);
    late final Future<void> joined;
    joined = result.then<void>(
      (_) => _pending.remove(joined),
      onError: (Object _, StackTrace _) => _pending.remove(joined),
    );
    _pending.add(joined);
    return result;
  }

  Future<void> open(int sentenceIndex) =>
      _opening ??= _track(() => _open(sentenceIndex));

  Future<void> _open(int sentenceIndex) async {
    final revision = ++_revision;
    busy = true;
    _notify();
    try {
      await pauseMain();
      if (!_current(revision)) return;
      final result = Map<String, dynamic>.from(
        await query(
          initialCommand ??
              {
                'queue_alignment_audition_open': {
                  'binding': binding,
                  'sentence_index': sentenceIndex,
                },
              },
        ) as Map,
      );
      final initial = Map<String, dynamic>.from(result['view'] as Map);
      _id = initial['material_id'] as String;
      if (!_current(revision)) return;
      candidate = Map<String, dynamic>.from(result['candidate'] as Map);
      _device = createDevice(_event, _failure);
      await _apply(initial, revision);
    } catch (failure) {
      if (_current(revision)) error = failure;
      rethrow;
    } finally {
      if (_current(revision)) {
        busy = false;
        _notify();
      }
    }
  }

  Future<void> select(int sentenceIndex) => _track(() async {
    await _opening;
    final revision = ++_revision;
    busy = true;
    error = null;
    _notify();
    try {
      if (!_current(revision) || _id == null) return;
      // Silence the prior range before waiting for the new shared projection.
      final previous = view;
      if (previous != null) {
        await _device?.apply({...previous, 'playing': false});
      }
      if (!_current(revision)) return;
      final result = Map<String, dynamic>.from(
        await query({
          'queue_alignment_audition_select': {
            'audition_id': _id,
            'sentence_index': sentenceIndex,
          },
        }) as Map,
      );
      await _apply(result, revision);
    } catch (failure) {
      if (_current(revision)) error = failure;
      rethrow;
    } finally {
      if (_current(revision)) {
        busy = false;
        _notify();
      }
    }
  });

  Future<void> intent(Map<String, dynamic> intent) => _track(() async {
    final revision = ++_revision;
    if (!_current(revision) || _id == null) return;
    error = null;
    try {
      final result = Map<String, dynamic>.from(
        await query({
          'queue_alignment_audition_intent': {
            'audition_id': _id,
            'intent': intent,
          },
        }) as Map,
      );
      await _apply(result, revision);
    } catch (failure) {
      if (_current(revision)) {
        error = failure;
        _notify();
      }
      rethrow;
    }
  });

  Future<void> _event(PlaybackDeviceEvent event) => _track(() async {
    final revision = _revision;
    final current = view;
    if (!_current(revision) ||
        current == null ||
        !event.binding.sameGeneration(PlaybackBinding.fromView(current)) ||
        current['playing'] != true) {
      return;
    }
    try {
      final result = Map<String, dynamic>.from(
        await query({
          'queue_alignment_audition_intent': {
            'audition_id': _id,
            'intent': event.intent,
          },
        }) as Map,
      );
      if (!event.binding.sameGeneration(PlaybackBinding.fromView(view!))) {
        return;
      }
      await _apply(result, revision);
      // EOF pauses through the existing projection. Disposing here would wait
      // for this device callback to drain itself.
    } catch (failure) {
      if (_current(revision)) _failure(failure);
    }
  });

  Future<void> _apply(Map<String, dynamic> value, int revision) async {
    if (!_current(revision)) return;
    if (value['material_id'] != _id || value['progress_dirty'] != false) {
      throw const FormatException('Invalid audition playback identity');
    }
    view = value;
    await _device?.apply(value);
    if (_current(revision)) _notify();
  }

  void _failure(Object failure) {
    if (_closed || !isCurrent()) return;
    error = failure;
    _notify();
  }

  Future<void> close() {
    if (_closing case final previous?) return previous;
    _closed = true;
    _revision++;
    busy = false;
    _notify();
    // dispose synchronously invalidates the existing native command broker.
    final deviceClose = _device?.dispose() ?? Future<void>.value();
    return _closing = _finishClose(deviceClose);
  }

  Future<void> _finishClose(Future<void> deviceClose) async {
    try {
      await Future.wait<void>([
        deviceClose,
        Future<void>(() async {
          while (_pending.isNotEmpty) {
            await Future.wait(_pending.toList());
          }
          final id = _id;
          if (id != null) {
            try {
              await query({
                'queue_alignment_audition_close': {'audition_id': id},
              });
            } on WorkspaceClosing {
              // The enclosing native session owns all remaining cached previews.
            }
          }
        }),
      ]);
    } catch (_) {
      _closing = null;
      rethrow;
    }
  }

  @override
  void dispose() {
    unawaited(close());
    _notifierDisposed = true;
    super.dispose();
  }
}
