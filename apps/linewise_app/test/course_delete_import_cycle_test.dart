import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/pages/courses_page.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/ui.dart';

Map<String, dynamic> _row(String id) => {
  'material_id': id,
  'display_name': id,
  'language': 'en',
  'sentence_count': 1,
  'reading_only': true,
};

class _Api implements WorkspaceApi {
  List<Map<String, dynamic>> rows = [_row('old-course')];
  final writes = <PendingWrite>[];
  String importId = 'new-course';
  @override
  Future<void> open(String path) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async => throw StateError('No service setup');
  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    if (command.containsKey('library')) return List.of(rows);
    if (command.containsKey('learning_settings')) {
      return {'desired_retention': .9};
    }
    if (command.containsKey('review_queue_summary')) {
      return {'entries': <dynamic>[]};
    }
    if (command['course'] case final Map value) {
      return {
        ..._row(value['material_id']),
        'sentences': [
          {
            'sentence_id': '${value['material_id']}-1',
            'raw_text': 'Hello.',
            'clean_text': 'Hello.',
            'translation': '你好。',
          },
        ],
      };
    }
    throw StateError('Unexpected query $command');
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    writes.add(request);
    if (request.route == 'import') {
      rows = [...rows, _row(importId)];
      return {'material_id': importId};
    }
    if (request.route == 'remove_course') {
      rows = rows
          .where((row) => row['material_id'] != request.payload['material_id'])
          .toList();
      return {
        'request': {...request.payload, 'request_id': request.id},
        'effect': 'deleted_local',
        'retired_request_ids': <String>[],
        'replayed': false,
        'cleanup_pending': 0,
        'retained_unowned_files': 0,
        'retained_shared_evidence': true,
      };
    }
    throw StateError('Unexpected write ${request.route}');
  }
}

void main() {
  testWidgets(
    'delete then import and open another course restores an enabled delete action',
    (tester) async {
      final root = (await tester.runAsync(
        () => Directory.systemTemp.createTemp('linewise-delete-import-'),
      ))!;
      final api = _Api();
      var ids = 0;
      final workspace = (await tester.runAsync(
        () async =>
            WorkspaceController(
                api: api,
                root: root,
                outbox: RequestOutbox(
                  Directory('${root.path}/outbox'),
                  newId: () =>
                      '019a0000-0000-7000-8000-${(++ids).toString().padLeft(12, '0')}',
                ),
              )
              ..ready = true
              ..library = List.of(api.rows),
      ))!;
      final nav = ShellNav();
      addTearDown(nav.dispose);
      addTearDown(() async {
        workspace.dispose();
        await root.delete(recursive: true);
      });
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: WorkspaceScope(
              notifier: workspace,
              child: CoursesPage(nav: nav),
            ),
          ),
        ),
      );
      await tester.runAsync(() => workspace.removeCourse('old-course'));
      await tester.pumpAndSettle();
      expect(
        find.byKey(const ValueKey('delete-course-old-course')),
        findsNothing,
      );
      expect(workspace.busy, false);
      await tester.runAsync(() => workspace.importSubtitle('new.srt', 'en'));
      await tester.pumpAndSettle();
      await tester.runAsync(() => workspace.openCourse('new-course'));
      await tester.pumpAndSettle();
      expect(workspace.materialId, 'new-course');
      expect(workspace.busy, false);
      final button = find.byKey(const ValueKey('delete-course-new-course'));
      expect(button, findsOneWidget);
      expect(tester.widget<IconButton>(button).onPressed, isNotNull);
      await tester.runAsync(() => workspace.removeCourse('new-course'));
      await tester.pumpAndSettle();
      expect(workspace.library, isEmpty);
      expect(workspace.course, isNull);
      expect(workspace.busy, false);
      expect(api.writes.map((request) => request.route), [
        'remove_course',
        'import',
        'remove_course',
      ]);
      expect(api.writes.first.id, isNot(api.writes.last.id));
      expect(tester.takeException(), isNull);
      await tester.pumpWidget(const SizedBox());
    },
  );
}
