import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/pages/review_page.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/workspace/alignment_audition.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:linewise_app/src/workspace/sentence_boundary_review.dart';
import 'package:linewise_app/src/workspace/ui.dart';

Map<String, dynamic> _view({
  int start = 1000,
  int end = 2500,
  bool allowEarlier = true,
}) => {
  'draft': {
    'material_id': 'course',
    'sentence_id': 'sentence',
    'binding_hash': 'opaque-binding',
    'original_start_ms': 1000,
    'original_end_ms': 2500,
    'default_start_ms': 1000,
    'default_end_ms': 2500,
    'start_ms': start,
    'end_ms': end,
    'expected_choice': {'opaque': 'unchanged'},
  },
  'step_ms': 300,
  'duration_ms': 4000,
  'can_save': true,
  'can_preview': true,
  'adjustments': {
    'start': {'earlier': allowEarlier, 'later': true},
    'end': {'earlier': true, 'later': true},
  },
  'warnings': <String>[],
};

class _Preview extends AlignmentAudition {
  _Preview()
    : super(
        binding: const {},
        query: (_) async => throw StateError('No native IO'),
        pauseMain: () async {},
        isCurrent: () => true,
        createDevice: (_, _) => throw StateError('No device'),
      );
  bool statePlaying = false;
  bool stateClosed = false;
  int closes = 0;
  final intents = <Map<String, dynamic>>[];
  @override
  bool get playing => statePlaying;
  @override
  bool get closed => stateClosed;
  void fromRust(bool value) {
    statePlaying = value;
    notifyListeners();
  }

  @override
  Future<void> intent(Map<String, dynamic> value) async {
    intents.add(value);
    fromRust(false);
  }

  @override
  Future<void> close() async {
    closes++;
    stateClosed = true;
    statePlaying = false;
  }
}

class _Actions {
  Map<String, dynamic> state = _view();
  final adjustments = <List<String>>[];
  final drafts = <Map<String, dynamic>>[];
  Map<String, dynamic>? saved;
  final preview = _Preview();
  Completer<AlignmentAudition>? opening;
  bool failSave = false;
  int previewCloses = 0;
  Future<Map<String, dynamic>> load() async => state;
  Future<Map<String, dynamic>> adjust(
    Map<String, dynamic> draft,
    String edge,
    String direction,
  ) async {
    adjustments.add([edge, direction]);
    drafts.add(draft);
    // Deliberately unlike a client-side +/-300 calculation: only Rust's projection is rendered.
    state = _view(start: 731, end: 2888);
    return state;
  }

  Future<AlignmentAudition> listen(Map<String, dynamic> draft) async {
    drafts.add(draft);
    if (opening != null) return await opening!.future;
    return preview;
  }

  Future<void> save(Map<String, dynamic> draft) async {
    if (failSave) throw StateError('synthetic save unavailable');
    saved = draft;
  }

  Future<void> close() async {
    previewCloses++;
  }
}

Future<void> _show(
  WidgetTester tester,
  _Actions actions, {
  Size size = const Size(390, 760),
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    MaterialApp(
      home: Builder(
        builder: (context) => Scaffold(
          body: TextButton(
            onPressed: () => showDialog<bool>(
              context: context,
              barrierDismissible: false,
              builder: (_) => SentenceBoundaryReviewDialog(
                load: actions.load,
                adjust: actions.adjust,
                listen: actions.listen,
                save: actions.save,
                closePreview: actions.close,
                isCurrent: () => true,
              ),
            ),
            child: const Text('open'),
          ),
        ),
      ),
    ),
  );
  await tester.tap(find.text('open'));
  await tester.pumpAndSettle();
}

Future<void> _tap(WidgetTester tester, String key) async {
  final item = find.byKey(ValueKey(key));
  await tester.ensureVisible(item);
  await tester.tap(item);
  await tester.pumpAndSettle();
}

void main() {
  testWidgets(
    'small screen shows four explicit controls and forwards intent, not computed times',
    (tester) async {
      final a = _Actions();
      await _show(tester, a);
      for (final edge in ['start', 'end']) {
        for (final direction in ['earlier', 'later']) {
          await _tap(tester, 'boundary-$edge-$direction');
        }
      }
      expect(a.adjustments, [
        ['start', 'earlier'],
        ['start', 'later'],
        ['end', 'earlier'],
        ['end', 'later'],
      ]);
      expect(find.text('句首  00:00.731'), findsOneWidget);
      expect(find.text('句尾  00:02.888'), findsOneWidget);
      expect(a.drafts.first['start_ms'], 1000);
      expect(a.drafts.first['expected_choice'], {'opaque': 'unchanged'});
      await _tap(tester, 'boundary-save');
      expect(a.saved?['start_ms'], 731);
      expect(a.saved?['end_ms'], 2888);
      expect(
        find.byKey(const ValueKey('sentence-boundary-dialog')),
        findsNothing,
      );
      expect(tester.takeException(), isNull);
    },
  );
  testWidgets(
    'Rust eligibility flags disable a boundary action without local range rules',
    (tester) async {
      final a = _Actions()..state = _view(allowEarlier: false);
      await _show(tester, a);
      final button = tester.widget<OutlinedButton>(
        find.byKey(const ValueKey('boundary-start-earlier')),
      );
      expect(button.onPressed, isNull);
      expect(a.adjustments, isEmpty);
      await _tap(tester, 'boundary-cancel');
      expect(a.saved, isNull);
    },
  );
  testWidgets(
    'preview playing comes from the shared transport and pause uses its intent',
    (tester) async {
      final a = _Actions();
      await _show(tester, a, size: const Size(1000, 800));
      await _tap(tester, 'boundary-listen');
      expect(
        tester
            .widget<OutlinedButton>(
              find.byKey(const ValueKey('boundary-pause')),
            )
            .onPressed,
        isNull,
      );
      a.preview.fromRust(true);
      await tester.pump();
      await _tap(tester, 'boundary-pause');
      expect(a.preview.intents, [
        {'pause': <String, dynamic>{}},
      ]);
      await _tap(tester, 'boundary-cancel');
    },
  );
  testWidgets(
    'late preview cannot resume after cancellation and failed save keeps the draft',
    (tester) async {
      final a = _Actions()..opening = Completer<AlignmentAudition>();
      await _show(tester, a);
      await tester.tap(find.byKey(const ValueKey('boundary-listen')));
      await tester.pump();
      await _tap(tester, 'boundary-cancel');
      a.opening!.complete(a.preview);
      await tester.pumpAndSettle();
      expect(a.preview.closes, 1);
      expect(a.saved, isNull);
      expect(tester.takeException(), isNull);
      final b = _Actions()..failSave = true;
      await _show(tester, b);
      await _tap(tester, 'boundary-start-earlier');
      await _tap(tester, 'boundary-save');
      expect(
        find.byKey(const ValueKey('sentence-boundary-dialog')),
        findsOneWidget,
      );
      expect(find.text('句首  00:00.731'), findsOneWidget);
      expect(find.byKey(const ValueKey('boundary-error')), findsOneWidget);
      b.failSave = false;
      await _tap(tester, 'boundary-save');
      expect(b.saved?['start_ms'], 731);
    },
  );
  test('native Windows and Android save forward original outbox UUID/time without runtime or service probe', () async {
    for (final android in [false, true]) {
      final calls = <Map<String, dynamic>>[];
      final api = NativeWorkspaceApi(
        platformIsAndroid: android,
        prepareNativeRuntime: () async =>
            throw StateError('No model runtime for manual boundary save'),
        beginNativeOperation: ({required requestId}) async =>
            throw StateError('No operation gate'),
        readCommand: (value) async {
          calls.add(value);
          return {'saved': true};
        },
      );
      final request = PendingWrite('frozen-uuid', 'sentence_boundary_save', {
        'material_id': 'course',
        'draft': _view()['draft'],
      }, 123);
      await api.write(request);
      expect(calls, [
        {
          'sentence_boundary_save': {
            'request_id': 'frozen-uuid',
            'draft': request.payload['draft'],
            'now_ms': 123,
          },
        },
      ]);
    }
  });
  testWidgets(
    'Review page opens the common boundary dialog only on explicit action',
    (tester) async {
      final a = _Actions();
      final workspace = _Workspace(a);
      final nav = ShellNav()..selectRoot(ShellPageId.review);
      addTearDown(workspace.dispose);
      addTearDown(nav.dispose);
      tester.view.physicalSize = const Size(1000, 1800);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: WorkspaceScope(
              notifier: workspace,
              child: ReviewPage(nav: nav),
            ),
          ),
        ),
      );
      expect(workspace.loads, 0);
      await _tap(tester, 'adjust-boundary-sentence');
      expect(workspace.loads, 1);
      expect(
        find.byKey(const ValueKey('sentence-boundary-dialog')),
        findsOneWidget,
      );
      await _tap(tester, 'boundary-cancel');
      expect(a.saved, isNull);
    },
  );
}

class _NoIo implements WorkspaceApi {
  @override
  dynamic noSuchMethod(Invocation invocation) =>
      throw StateError('No unsolicited IO');
}

class _Workspace extends WorkspaceController {
  _Workspace(this.actions)
    : super(
        api: _NoIo(),
        root: Directory('unused-boundary-widget'),
        outbox: RequestOutbox(
          Directory('unused-boundary-widget/outbox'),
          newId: () => throw StateError('No writes'),
        ),
      ) {
    ready = true;
    course = {
      'material_id': 'course',
      'sentences': [
        {
          'sentence_id': 'sentence',
          'raw_text': 'Original sentence.',
          'clean_text': 'Original sentence.',
          'start_ms': 1000,
          'end_ms': 2500,
        },
      ],
    };
  }
  final _Actions actions;
  int loads = 0;
  @override
  Future<Map<String, dynamic>> readSentenceBoundary(
    String material,
    String sentence,
  ) async {
    loads++;
    expect(material, 'course');
    expect(sentence, 'sentence');
    return actions.state;
  }

  @override
  Future<Map<String, dynamic>> adjustSentenceBoundary(
    Map<String, dynamic> draft,
    String edge,
    String direction,
  ) => actions.adjust(draft, edge, direction);
  @override
  Future<AlignmentAudition> listenSentenceBoundary(
    Map<String, dynamic> draft,
  ) => actions.listen(draft);
  @override
  Future<void> saveSentenceBoundary(Map<String, dynamic> draft) =>
      actions.save(draft);
  @override
  Future<void> closeAlignmentAudition() => actions.close();
}
