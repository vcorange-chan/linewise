import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/processing_jobs.dart';

class UnusedApi implements WorkspaceApi {
  @override
  Future<void> open(String path) async {
    throw StateError('No native calls in presentation test');
  }

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {
    throw StateError('No configure');
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    throw StateError('No query');
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    throw StateError('No write');
  }
}

void main() {
  testWidgets(
    'semantic field diagnostics are shown as local validation detail, not invented provider status',
    (tester) async {
      final controller = WorkspaceController(
        api: UnusedApi(),
        root: Directory('unused'),
        outbox: RequestOutbox(Directory('unused'), newId: () => ''),
      );
      const message =
          'grouping coverage: groups[0][1]：预期索引 1，实际为 18；缺少索引 1..17。';
      controller.processingJobs = [
        {
          'request_id': 'fixture',
          'display_name': 'Lesson.wav',
          'state': 'needs_manual',
          'operation': 'audio_source',
          'stage': 'segment',
          'allowed_actions': <String>[],
          'failure': {
            'kind': 'manual',
            'code': 'semantic_grouping.semantic_invalid_response',
            'details': {
              'message': message,
              'http_status': null,
              'ws_message_type': null,
              'vendor_code': null,
              'request_id': null,
            },
          },
        },
      ];
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: ProcessingJobsPanel(workspace: controller),
            ),
          ),
        ),
      );
      expect(find.text(message), findsOneWidget);
      expect(find.text('Lesson.wav · 响应校验详情'), findsOneWidget);
      expect(find.textContaining('HTTP'), findsNothing);
      expect(find.textContaining('服务请求编号'), findsNothing);
      await tester.pumpWidget(const SizedBox.shrink());
      controller.dispose();
    },
  );
}
