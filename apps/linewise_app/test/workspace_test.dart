import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/bridge/bridge.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

class _Api implements WorkspaceApi {
  bool reading = false;
  final writes = <PendingWrite>[];
  final queries = <Map<String, dynamic>>[];
  @override
  Future<void> open(String path) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {}
  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    queries.add(command);
    if (command.containsKey('library') ||
        command.containsKey('review_queue') ||
        command.containsKey('events_since')) {
      return <Map<String, dynamic>>[];
    }
    if (command.containsKey('course')) {
      return {
        'material_id': 'course',
        'language': 'en',
        'reading_only': reading,
        'reading_notice': reading ? '没有音频时间轴，仅供阅读。' : null,
        'sentences': [
          {
            'sentence_id': 'sentence',
            'raw_text': 'Original source',
            'clean_text': 'Rust reference',
            'translation': '来自核心的译文',
            'start_ms': reading ? null : 100,
            'end_ms': reading ? null : 900,
          },
        ],
      };
    }
    if (command.containsKey('playback')) {
      return {
        'material_id': 'course',
        'sentence_id': 'sentence',
        'mode': 'continuous',
        'playing': false,
        'rate': 1.0,
        'position_ms': 100,
        'audio_path': null,
        'source_path': null,
        'seek_ms': null,
      };
    }
    throw StateError('Unexpected query');
  }

  @override
  Future<dynamic> write(PendingWrite write) async {
    writes.add(write);
    return {
      'outcome': 'scored',
      'sentence_id': 'sentence',
      'tokens': [
        {
          'verdict': 'wrong',
          'expected': 'Rust reference',
          'actual': '123456',
          'span': {'start': 0, 'end': 14},
        },
      ],
    };
  }
}

void main() {
  test('background pause bypasses an in-flight user command', () async {
    final api = _Api();
    final workspace = WorkspaceController(
      api: api,
      root: Directory('unused'),
      outbox: RequestOutbox(Directory('unused/outbox'), newId: () => 'unused'),
    );
    workspace.course = {'material_id': 'course'};
    workspace.playback = {'playing': true};
    workspace.busy = true;
    await workspace.pauseForLifecycle();
    expect(api.queries.single['playback']['intent'], {
      'pause': <String, dynamic>{},
    });
    expect(workspace.playback?['playing'], false);
    expect(workspace.busy, true);
    workspace.dispose();
  });
  testWidgets(
    'reading projection hides playback and dictation without time inference',
    (tester) async {
      late Directory directory;
      await tester.runAsync(() async {
        final parent = await Directory('build/test-workspace')
            .create(recursive: true);
        directory = await parent.createTemp('reading-');
      });
      final api = _Api()..reading = true;
      final workspace = WorkspaceController(
        api: api,
        root: directory,
        outbox: RequestOutbox(
          Directory('${directory.path}/outbox'),
          newId: () => 'unused',
        ),
      );
      await tester.runAsync(() async {
        await workspace.start();
        await workspace.openCourse('course');
        await workspace.submit('answer', false);
        await workspace.rate('good');
        await workspace.attachMedia('source');
      });
      final nav = ShellNav()..selectRoot(ShellPageId.study);
      final bridge = BridgeController(
        handshake: () async => throw StateError('offline'),
      );
      await tester.pumpWidget(
        MaterialApp(
          home: ShellPage(workspace: workspace, nav: nav, bridge: bridge),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('没有音频时间轴，仅供阅读。'), findsOneWidget);
      expect(find.byKey(const ValueKey('dictation-input')), findsNothing);
      expect(find.byKey(const ValueKey('play-pause')), findsNothing);
      expect(api.writes, isEmpty);
      expect(
        api.queries.any((query) => query.containsKey('playback')),
        isFalse,
      );
      await tester.pumpWidget(const SizedBox());
      workspace.dispose();
      bridge.dispose();
      nav.dispose();
      await tester.runAsync(() async {
        await directory.delete(recursive: true);
      });
    },
  );
  testWidgets(
    'shared Rust projection, IME gate, number input and persisted write dispatch',
    (tester) async {
      late Directory parent;
      late Directory directory;
      await tester.runAsync(() async {
        parent = await Directory('build/test-workspace')
            .create(recursive: true);
        directory = await parent.createTemp('ui-');
      });
      final api = _Api();
      final workspace = WorkspaceController(
        api: api,
        root: directory,
        outbox: RequestOutbox(
          Directory('${directory.path}/outbox'),
          newId: () => '0199eb00-0000-7000-8000-000000000001',
        ),
      );
      final nav = ShellNav()..selectRoot(ShellPageId.study);
      final bridge = BridgeController(
        handshake: () async => throw StateError('offline'),
      );
      await tester.runAsync(() async {
        await workspace.start();
        await workspace.openCourse('course');
      });
      await tester.pumpWidget(
        MaterialApp(
          home: ShellPage(workspace: workspace, nav: nav, bridge: bridge),
        ),
      );
      await tester.pumpAndSettle();
      expect(workspace.currentSentence?['clean_text'], 'Rust reference');
      await tester.scrollUntilVisible(
        find.byKey(const ValueKey('sentence-sentence')),
        200,
        scrollable: find
            .descendant(
              of: find.byKey(const ValueKey('workspace-scroll')),
              matching: find.byType(Scrollable),
            )
            .first,
      );
      expect(find.text('Rust reference'), findsWidgets);
      expect(find.text('来自核心的译文'), findsOneWidget);
      final input = find.byKey(const ValueKey('dictation-input'));
      await tester.scrollUntilVisible(
        input,
        200,
        scrollable: find
            .descendant(
              of: find.byKey(const ValueKey('workspace-scroll')),
              matching: find.byType(Scrollable),
            )
            .first,
      );
      await tester.tap(input);
      await tester.pump();
      for (final key in [
        LogicalKeyboardKey.digit1,
        LogicalKeyboardKey.digit2,
        LogicalKeyboardKey.digit6,
      ]) {
        await tester.sendKeyEvent(key);
        await tester.pump();
        expect(nav.current, ShellPageId.study);
      }
      tester.testTextInput.updateEditingValue(
        const TextEditingValue(
          text: '123456',
          selection: TextSelection.collapsed(offset: 6),
          composing: TextRange(start: 0, end: 6),
        ),
      );
      await tester.pump();
      expect(
        tester
            .widget<FilledButton>(
              find.byKey(const ValueKey('submit-dictation')),
            )
            .onPressed,
        isNull,
      );
      expect(api.writes, isEmpty);
      tester.testTextInput.updateEditingValue(
        const TextEditingValue(
          text: '123456',
          selection: TextSelection.collapsed(offset: 6),
        ),
      );
      await tester.pump();
      final submit = find.byKey(const ValueKey('submit-dictation'));
      await tester.ensureVisible(submit);
      await tester.runAsync(() async {
        await tester.tap(submit);
        for (var attempt = 0; attempt < 100 && workspace.busy; attempt++) {
          await Future<void>.delayed(const Duration(milliseconds: 20));
        }
      });
      await tester.pumpAndSettle();
      expect(api.writes, hasLength(1));
      expect(api.writes.single.payload['input'], '123456');
      expect(api.writes.single.payload['composition_active'], false);
      expect(await tester.runAsync(workspace.outbox.pending), isEmpty);
      expect(find.text('核对完成，记录已保存在本机。'), findsOneWidget);
      await tester.pumpWidget(const SizedBox());
      workspace.dispose();
      nav.dispose();
      bridge.dispose();
      await tester.runAsync(() async {
        if (directory.parent.absolute.path != parent.absolute.path) {
          throw StateError('Invalid test cleanup path');
        }
        await directory.delete(recursive: true);
      });
    },
  );
}
