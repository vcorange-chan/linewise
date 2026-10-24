import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/pages/study_page.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/source_coverage_view.dart';
import 'package:linewise_app/src/workspace/ui.dart';

const _coverage = {
  'source_reading_id': 'complete-original',
  'source_sentence_count': 7,
  'playable_source_sentence_count': 3,
  'playable_unit_count': 2,
  'coarse_unit_count': 1,
  'complete_source_coverage': false,
  'word_timing_verified': false,
};

class _Api implements WorkspaceApi {
  final queries = <Map<String, dynamic>>[];
  @override
  Future<void> open(String path) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {}
  @override
  Future<dynamic> write(PendingWrite request) async =>
      throw StateError('Read original must never submit work');
  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    queries.add(command);
    if (command['course'] case final Map value) {
      expect(value['material_id'], 'complete-original');
      return {
        'material_id': 'complete-original',
        'reading_only': true,
        'reading_notice': '完整原文保留；可播放片段在派生课程中。',
        'sentences': [
          {
            'sentence_id': 'original',
            'raw_text': 'The complete original includes unresolved content.',
            'clean_text': 'The complete original includes unresolved content.',
          },
        ],
      };
    }
    throw StateError('Unexpected query ${command.keys.single}');
  }
}

class _Device implements PlaybackDevice {
  final applied = <Map<String, dynamic>>[];
  @override
  Future<void> apply(Map<String, dynamic> view) async => applied.add(view);
  @override
  Widget buildVideo() => const SizedBox();
  @override
  Future<void> dispose() async {}
}

void main() {
  testWidgets(
    'coverage renders Rust sentence counts instead of playback-unit counts at 320px',
    (tester) async {
      tester.view.physicalSize = const Size(320, 640);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: SourceCoverageView(
              course: {'material_id': 'derived', 'source_coverage': _coverage},
            ),
          ),
        ),
      );
      expect(find.textContaining('3/7句可播放'), findsOneWidget);
      expect(find.textContaining('2/7'), findsNothing);
      expect(find.textContaining('含1个粗块（整段播放）'), findsOneWidget);
      expect(find.textContaining('部分内容待对齐'), findsOneWidget);
      expect(find.textContaining('逐词时间未核定'), findsOneWidget);
      expect(find.byKey(const ValueKey('open-source-reading')), findsNothing);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'saved Rust coverage notice stays unchanged and ordinary courses gain no claims',
    (tester) async {
      const notice = '3/7句可播放，含1个粗块；4句待对齐。逐词时间未核定。';
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: SourceCoverageView(
              course: {
                'material_id': 'derived',
                'source_coverage': _coverage,
                'reading_notice': notice,
              },
            ),
          ),
        ),
      );
      expect(find.text(notice), findsOneWidget);
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: SourceCoverageView(course: {'material_id': 'old-course'}),
          ),
        ),
      );
      expect(
        find.byKey(const ValueKey('source-coverage-summary')),
        findsNothing,
      );
      expect(find.byKey(const ValueKey('open-source-reading')), findsNothing);
    },
  );

  testWidgets(
    'study opens the complete original through the existing course path and detaches playback',
    (tester) async {
      final api = _Api();
      final device = _Device();
      final workspace =
          WorkspaceController(
              api: api,
              root: Directory('build/unused-source-coverage'),
              outbox: RequestOutbox(
                Directory('build/unused-source-coverage/outbox'),
                newId: () => throw StateError('Read original has no UUID'),
              ),
              device: device,
            )
            ..ready = true
            ..course = {
              'material_id': 'derived',
              'source_coverage': _coverage,
              'reading_notice': '3/7句可播放，含1个粗块；4句待对齐。完整原稿保留。',
              'sentences': [
                {
                  'sentence_id': 'playable',
                  'raw_text': 'Playable content.',
                  'clean_text': 'Playable content.',
                  'start_ms': 100,
                  'end_ms': 500,
                },
              ],
            }
            ..playback = {
              'sentence_id': 'playable',
              'playing': true,
              'mode': 'intensive',
            };
      addTearDown(workspace.dispose);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: WorkspaceScope(notifier: workspace, child: const StudyPage()),
          ),
        ),
      );
      await tester.tap(find.byKey(const ValueKey('open-source-reading')));
      await tester.pumpAndSettle();
      expect(api.queries, [
        {
          'course': {'material_id': 'complete-original'},
        },
      ]);
      expect(workspace.materialId, 'complete-original');
      expect(workspace.readingOnly, isTrue);
      expect(workspace.playback, isNull);
      expect(device.applied.single, {'audio_path': null, 'playing': false});
      expect(
        find.text('The complete original includes unresolved content.'),
        findsOneWidget,
      );
      expect(find.byKey(const ValueKey('play-pause')), findsNothing);
      await tester.pumpWidget(const SizedBox());
    },
  );
}
