import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/alignment_audition.dart';
import 'package:linewise_app/src/workspace/sentence_structure_review.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

class _Preview extends AlignmentAudition {
  _Preview()
    : super(
        binding: const {},
        query: (_) async => throw StateError('No native IO'),
        pauseMain: () async {},
        isCurrent: () => true,
        createDevice: (_, _) => throw StateError('No device'),
      );
  @override
  bool get closed => false;
  @override
  Future<void> close() async {}
}

Map<String, dynamic> _view(bool merge, {int point = 1500}) => {
  'draft': {
    'reference': {
      'material_id': 'course',
      'sentence_id': 'sentence',
      'action': merge ? 'merge_next' : 'split',
      'split_char': merge ? null : 6,
    },
    'binding_hash': 'opaque',
    'split_ms': merge ? null : point,
  },
  'raw_parts': merge
      ? ['First sentence.Second sentence.']
      : ['First ', 'sentence.'],
  'translation_references': ['整句旧译文，不能按长度拆开'],
  'ranges': merge
      ? [
          {'start_ms': 1000, 'end_ms': 3000},
        ]
      : [
          {'start_ms': 1000, 'end_ms': point},
          {'start_ms': point, 'end_ms': 2000},
        ],
  'can_adjust_earlier': true,
  'can_adjust_later': true,
  'step_ms': 300,
  'notice': '声音切点未自动对齐，请试听确认。',
};
Future<void> _tap(WidgetTester t, Finder finder) async {
  await t.ensureVisible(finder);
  await t.tap(finder);
  await t.pumpAndSettle();
}

void main() {
  test('UTF16 selection becomes Unicode scalar coordinate without dividing a surrogate', () {
    expect(structureSplitCoordinate('A😀 B', 3), 2);
    expect(structureSplitCoordinate('A😀 B', 2), isNull);
    expect(structureSplitCoordinate('text', 0), isNull);
    expect(structureSplitCoordinate('text', 4), isNull);
  });
  testWidgets(
    'split requires original cursor then both listening previews and confirmation; adjust resets confirmation',
    (t) async {
      t.view.physicalSize = const Size(1000, 1400);
      t.view.devicePixelRatio = 1;
      addTearDown(t.view.resetPhysicalSize);
      addTearDown(t.view.resetDevicePixelRatio);
      final chosen = <int?>[];
      final heard = <int>[];
      final adjustments = <String>[];
      List<String>? saved;
      await t.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SentenceStructureReviewDialog(
              rawText: 'First sentence.',
              merge: false,
              load: (position) async {
                chosen.add(position);
                return _view(false);
              },
              adjust: (draft, direction) async {
                adjustments.add(direction);
                return _view(false, point: 1731);
              },
              listen: (draft, part) async {
                heard.add(part);
                return _Preview();
              },
              save: (draft, translations) async {
                saved = translations;
              },
              closePreview: () async {},
              isCurrent: () => true,
            ),
          ),
        ),
      );
      expect(chosen, isEmpty);
      final source = t.widget<TextField>(
        find.byKey(const ValueKey('structure-original-cursor')),
      );
      source.controller!.selection = const TextSelection.collapsed(offset: 6);
      await t.pump();
      await _tap(t, find.byKey(const ValueKey('structure-choose-position')));
      expect(chosen, [6]);
      expect(
        t
            .widget<FilledButton>(find.byKey(const ValueKey('structure-save')))
            .onPressed,
        isNull,
      );
      await _tap(t, find.byKey(const ValueKey('structure-listen-0')));
      await _tap(t, find.byKey(const ValueKey('structure-listen-1')));
      await _tap(t, find.byKey(const ValueKey('structure-confirm')));
      expect(
        t
            .widget<FilledButton>(find.byKey(const ValueKey('structure-save')))
            .onPressed,
        isNotNull,
      );
      await _tap(t, find.text('切点延后 300ms'));
      expect(adjustments, ['later']);
      expect(find.textContaining('1731 毫秒'), findsOneWidget);
      expect(
        t
            .widget<FilledButton>(find.byKey(const ValueKey('structure-save')))
            .onPressed,
        isNull,
      );
      await _tap(t, find.byKey(const ValueKey('structure-listen-0')));
      await _tap(t, find.byKey(const ValueKey('structure-listen-1')));
      await t.enterText(
        find.byKey(const ValueKey('structure-translation-0')),
        '独立匹配左句',
      );
      await _tap(t, find.byKey(const ValueKey('structure-confirm')));
      await _tap(t, find.byKey(const ValueKey('structure-save')));
      expect(saved, ['独立匹配左句', '']);
      expect(heard, [0, 1, 0, 1]);
    },
  );
  test('manual structure saves forward frozen UUID/time on Windows and Android without starting runtime', () async {
    for (final android in [false, true]) {
      final calls = <Map<String, dynamic>>[];
      final api = NativeWorkspaceApi(
        platformIsAndroid: android,
        prepareNativeRuntime: () async => throw StateError('No model runtime'),
        beginNativeOperation: ({required requestId}) async =>
            throw StateError('No operation gate'),
        readCommand: (value) async {
          calls.add(value);
          return {'saved': true};
        },
      );
      final request = PendingWrite('frozen-uuid', 'sentence_structure_save', {
        'material_id': 'course',
        'draft': _view(false)['draft'],
        'translations': ['left', 'right'],
        'confirmed': true,
      }, 123);
      await api.write(request);
      expect(calls, [
        {
          'sentence_structure_save': {
            'request_id': 'frozen-uuid',
            'draft': request.payload['draft'],
            'translations': ['left', 'right'],
            'confirmed': true,
            'now_ms': 123,
          },
        },
      ]);
    }
  });
}
