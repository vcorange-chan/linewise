import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

class _ModelsApi implements WorkspaceApi {
  final queries = <Map<String, dynamic>>[];
  bool cancelled = false;
  @override
  Future<void> open(String _) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {}
  @override
  Future<dynamic> write(PendingWrite _) async =>
      throw StateError('No writes expected');
  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    queries.add(command);
    if (command.containsKey('prepare_local_models')) {
      return {'running': true, 'defaults': {}, 'progress': []};
    }
    if (command.containsKey('cancel_local_model_preparation')) {
      cancelled = true;
      return {
        'running': false,
        'cancelled': true,
        'defaults': {},
        'progress': [],
      };
    }
    return {
      'running': false,
      'defaults': {'local_alignment_model_path': 'D:/models/ready.onnx'},
      'progress': [
        {'purpose': '英文文稿对齐', 'state': 'ready'},
      ],
    };
  }
}

void main() {
  late Directory root;
  late _ModelsApi api;
  late WorkspaceController controller;
  setUp(() async {
    final base = Directory(
      Platform.environment['LINEWISE_TEST_ROOT'] ?? Directory.systemTemp.path,
    );
    await base.create(recursive: true);
    root = await base.createTemp('linewise-local-models-');
    api = _ModelsApi();
    controller = WorkspaceController(
      api: api,
      root: root,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () => 'test-id',
      ),
    );
    controller.runtimePaths = {
      'model_defaults': {
        'local_whisper_model_path': 'D:/managed/whisper.bin',
        'local_alignment_model_path': 'D:/managed/ctc.onnx',
        'local_acoustic_model_path': 'D:/managed/silero.onnx',
      },
    };
  });
  tearDown(() async {
    controller.dispose();
    final resolved = await root.resolveSymbolicLinks();
    final owner = await root.parent.resolveSymbolicLinks();
    if (!resolved.startsWith('$owner${Platform.pathSeparator}')) {
      throw StateError('Test cleanup escaped its parent');
    }
    await root.delete(recursive: true);
  });
  test('installed defaults require no query and explicit user values or clearing win', () {
    expect(controller.localWhisperModelPath, 'D:/managed/whisper.bin');
    expect(controller.localAlignmentModelPath, 'D:/managed/ctc.onnx');
    expect(controller.localAcousticModelPath, 'D:/managed/silero.onnx');
    controller.preferences = {
      'local_whisper_model_path': 'D:/user/custom.bin',
      'local_alignment_model_path': '',
      'local_acoustic_model_path': '',
      'local_model_explicit_clear_v1': {
        'local_alignment_model_path': true,
        'local_acoustic_model_path': true,
      },
    };
    expect(controller.localWhisperModelPath, 'D:/user/custom.bin');
    expect(controller.localAlignmentModelPath, '');
    expect(controller.localAcousticModelPath, '');
    expect(api.queries, isEmpty);
  });
  test('historical empty settings adopt prepared defaults without rewriting preferences', () {
    controller.preferences = {
      'local_alignment_model_path': '',
      'local_acoustic_model_path': '',
    };
    expect(controller.localAlignmentModelPath, 'D:/managed/ctc.onnx');
    expect(controller.localAcousticModelPath, 'D:/managed/silero.onnx');
    expect(controller.preferences['local_alignment_model_path'], '');
    expect(api.queries, isEmpty);
  });
  test('native audio forwards the same prepared CTC and Silero paths', () {
    expect(controller.nativeAudioConfiguration['offline_alignment'], {
      'model_path': 'D:/managed/ctc.onnx',
      'job_root': '${root.path}/offline-alignment',
      'acoustic': {'model_path': 'D:/managed/silero.onnx'},
    });
  });
  test('explicit preparation reports shared results without changing preferences or routes', () async {
    controller.preferences = {'local_alignment_model_path': ''};
    final serviceBefore = controller.serviceConfig;
    controller.runtimePaths['model_root'] = 'D:/Apps/Linewise/models';
    await controller.prepareLocalModels(download: false);
    expect(api.queries.first['prepare_local_models']['download'], false);
    expect(
      api.queries.first['prepare_local_models']['model_root'],
      'D:/Apps/Linewise/models',
    );
    expect(controller.preferences['local_alignment_model_path'], '');
    expect(identical(controller.serviceConfig, serviceBefore), isTrue);
    expect(
      controller.installedModelDefaults['local_alignment_model_path'],
      'D:/models/ready.onnx',
    );
  }, skip: !Platform.isWindows);
  test(
    'cancel uses shared preparation command and preserves explicit settings',
    () async {
      controller.preferences = {
        'local_alignment_model_path': 'D:/user/keep.onnx',
      };
      controller.localModelPreparation = {'running': true};
      await controller.cancelLocalModelPreparation();
      expect(api.cancelled, isTrue);
      expect(controller.localAlignmentModelPath, 'D:/user/keep.onnx');
      expect(controller.localModelPreparation['cancelled'], true);
    },
  );
}
