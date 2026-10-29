import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/processing_jobs.dart';

class _SilentApi implements WorkspaceApi {
  int calls = 0;

  @override
  Future<void> open(String databasePath) async {
    calls++;
    throw StateError('Display must not open a workspace');
  }

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {
    calls++;
    throw StateError('Display must not configure services');
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    calls++;
    throw StateError('Display must not query or control processing');
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    calls++;
    throw StateError('Display must not dispatch work');
  }
}

Map<String, dynamic> _job({
  String id = 'original',
  String state = 'active',
  String? stage = 'asr',
  Map<String, dynamic>? failure,
  List<String> actions = const [],
}) => {
  'request_id': id,
  'operation': 'audio_source',
  'enqueue_seq': 1,
  'display_name': '自然英语素材',
  'state': state,
  'stage': stage,
  'revision': 7,
  'generation': 1,
  'cancel_requested': false,
  'failure': failure,
  'allowed_actions': actions,
};

void main() {
  late _SilentApi api;
  late WorkspaceController workspace;

  setUp(() {
    api = _SilentApi();
    workspace = WorkspaceController(
      api: api,
      root: Directory('unused-progress-workspace'),
      outbox: RequestOutbox(
        Directory('unused-progress-workspace/outbox'),
        newId: () => 'unused',
      ),
      queueProcessing: true,
    );
  });

  tearDown(() {
    expect(api.calls, 0);
    workspace.dispose();
  });

  Future<void> show(WidgetTester tester) => tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: SingleChildScrollView(
          child: ProcessingJobsPanel(workspace: workspace),
        ),
      ),
    ),
  );

  Map<String, dynamic> measured(
    String stage, {
    required int completed,
    int? total,
    int? percent,
    String status = 'running',
    String unit = 'items',
    String basis = 'received_input',
  }) => {
    'stage': stage,
    'status': status,
    'completed': completed,
    'total': total,
    'percent': percent,
    'unit': unit,
    'basis': basis,
    'batch': {'index': 0, 'total': 8},
  };

  testWidgets(
    'shared text stage stays visible after ASR completes while waiting for text service',
    (tester) async {
      workspace.processingJobs = [
        {
          ..._job(stage: 'segment'),
          'stage_progress': [
            measured(
              'asr',
              completed: 4607675,
              total: 4607675,
              percent: 100,
              status: 'completed',
              unit: 'audio_ms',
              basis: 'whole_source',
            ),
            measured(
              'text',
              completed: 0,
              total: 1372,
              percent: 0,
              status: 'waiting_for_provider',
            ),
          ],
        },
      ];
      await show(tester);
      expect(find.text('正在整理句子'), findsOneWidget);
      expect(find.text('工序：整理句子'), findsOneWidget);
      expect(find.text('正在语音识别'), findsNothing);
      expect(find.text('文本处理 · 0%'), findsOneWidget);
      expect(find.text('等待服务返回 · 第 1 / 8 批'), findsOneWidget);
      expect(find.text('已处理 0 / 已收到 1372项'), findsOneWidget);
      expect(api.calls, 0);
    },
  );

  testWidgets(
    'preparation counts text units including coarse blocks without claiming sentence quality',
    (tester) async {
      workspace.processingJobs = [
        {
          ..._job(stage: 'translate'),
          'stage_progress': [
            measured('cleanup', completed: 12, total: 20, percent: 60),
            measured('translation', completed: 10, total: 12, percent: 83),
          ],
        },
      ];
      await show(tester);
      expect(find.text('清洗文稿 · 60%'), findsOneWidget);
      expect(find.text('已处理 12 / 已收到 20段文本'), findsOneWidget);
      expect(find.text('翻译 · 83%'), findsOneWidget);
      expect(find.text('已处理 10 / 已收到 12段文本'), findsOneWidget);
      expect(api.calls, 0);
    },
  );

  testWidgets(
    'each shared stage displays its own measured count and denominator',
    (tester) async {
      workspace.processingJobs = [
        {
          ..._job(),
          'stage_progress': [
            measured(
              'upload',
              completed: 1390000,
              total: 4607000,
              percent: 30,
              unit: 'audio_ms',
              basis: 'whole_source',
            ),
            measured('text', completed: 9, total: 10, percent: 90),
          ],
        },
      ];
      await show(tester);
      expect(find.text('上传音频 · 30%'), findsOneWidget);
      expect(find.text('已上传 23:10 / 全课 76:47'), findsOneWidget);
      expect(find.text('文本处理 · 90%'), findsOneWidget);
      expect(find.text('已处理 9 / 已收到 10项'), findsOneWidget);
      expect(find.text('处理中 · 第 1 / 8 批'), findsNWidgets(2));
      expect(
        tester
            .widget<LinearProgressIndicator>(
              find.byKey(
                const ValueKey('stage-progress-bar-original-upload-0'),
              ),
            )
            .value,
        .3,
      );
      expect(find.byKey(const ValueKey('job-progress-original')), findsNothing);
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets(
    'received input percentage may decrease when the shared denominator grows',
    (tester) async {
      workspace.processingJobs = [
        {
          ..._job(),
          'stage_progress': [
            measured('text', completed: 9, total: 10, percent: 90),
          ],
        },
      ];
      await show(tester);
      expect(find.text('文本处理 · 90%'), findsOneWidget);
      workspace.processingJobs = [
        {
          ..._job(),
          'stage_progress': [
            measured('text', completed: 9, total: 45, percent: 20),
          ],
        },
      ];
      await show(tester);
      expect(find.text('文本处理 · 20%'), findsOneWidget);
      expect(find.text('已处理 9 / 已收到 45项'), findsOneWidget);
      expect(find.text('按当前已收到的内容计算；收到下一批后比例可能变化。'), findsOneWidget);
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets('completed upload never becomes a fabricated ASR percentage', (
    tester,
  ) async {
    workspace.processingJobs = [
      {
        ..._job(),
        'stage_progress': [
          measured(
            'upload',
            completed: 9300,
            total: 9300,
            percent: 100,
            status: 'completed',
            unit: 'audio_ms',
            basis: 'whole_source',
          ),
          measured(
            'asr',
            completed: 0,
            total: 9300,
            status: 'waiting_for_provider',
            unit: 'audio_ms',
            basis: 'whole_source',
          ),
        ],
      },
    ];
    await show(tester);
    expect(find.text('上传音频 · 100%'), findsOneWidget);
    expect(find.text('语音识别 · 进度待确认'), findsOneWidget);
    expect(find.text('等待服务返回 · 第 1 / 8 批'), findsOneWidget);
    expect(
      tester
          .widget<LinearProgressIndicator>(
            find.byKey(const ValueKey('stage-progress-bar-original-asr-0')),
          )
          .value,
      isNull,
    );
    expect(find.text('语音识别 · 100%'), findsNothing);
    await tester.pumpWidget(const SizedBox.shrink());
  });

  testWidgets('stage counts and batch labels wrap at a narrow viewport', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(320, 900);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    workspace.processingJobs = [
      {
        ..._job(),
        'stage_progress': [
          measured(
            'upload',
            completed: 1390000,
            total: 4607000,
            percent: 30,
            unit: 'audio_ms',
            basis: 'whole_source',
          ),
          measured('translation', completed: 9, total: 10, percent: 90),
        ],
      },
    ];
    await show(tester);
    expect(tester.takeException(), isNull);
    expect(find.text('已上传 23:10 / 全课 76:47'), findsOneWidget);
    await tester.pumpWidget(const SizedBox.shrink());
  });
  testWidgets('batch save failure does not blame completed recognition', (
    tester,
  ) async {
    workspace.processingJobs = [
      {
        ..._job(
          state: 'needs_manual',
          failure: {
            'kind': 'manual',
            'code': 'course_batch.audio_boundary_conflict',
          },
        ),
        'stage_progress': [
          measured(
            'asr',
            completed: 7198733,
            total: 7198733,
            percent: 100,
            status: 'completed',
            unit: 'audio_ms',
            basis: 'whole_source',
          ),
        ],
      },
    ];
    await show(tester);
    expect(find.textContaining('批次声音衔接'), findsWidgets);
    expect(find.textContaining('语音识别未完成'), findsNothing);
    expect(find.text('语音识别 · 100%'), findsOneWidget);
  });

  const activeStages = {
    'asr': '正在语音识别',
    'segment': '正在整理句子',
    'refill': '正在核对词语时间',
    'resegment': '正在整理句子',
    'rewrite': '正在清洗文稿',
    'mute': '正在准备学习音频',
    'translate': '正在翻译',
    'export': '正在导出学习数据',
  };

  testWidgets(
    'job names identify cards blockers and provider errors without queue numbers',
    (tester) async {
      final failure = {
        'kind': 'manual',
        'code': 'processing_requires_review',
        'details': {
          'http_status': 429,
          'vendor_code': 'rate_limit',
          'message': 'Original vendor reason',
          'request_id': 'vendor-evidence-42',
        },
      };
      final job = {
        ..._job(state: 'needs_manual', failure: failure),
        'enqueue_seq': 123,
        'display_name': '我的英语课.mp4',
      };
      workspace.processingJobs = [job];
      workspace.queueBlocker = job;
      await show(tester);
      expect(find.text('我的英语课.mp4'), findsOneWidget);
      expect(find.text('语音识别'), findsOneWidget);
      expect(find.textContaining('「我的英语课.mp4」需要处理'), findsOneWidget);
      expect(find.text('我的英语课.mp4 · 服务返回'), findsOneWidget);
      expect(find.textContaining('123'), findsNothing);
      expect(find.textContaining(RegExp(r'任务\s+\d')), findsNothing);
      expect(find.text('HTTP 429 · rate_limit'), findsOneWidget);
      expect(find.text('Original vendor reason'), findsOneWidget);
      expect(find.text('服务请求编号：vendor-evidence-42'), findsOneWidget);
      expect(job['request_id'], 'original');
      expect(job['enqueue_seq'], 123);
      expect(job['failure'], same(failure));
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets(
    'legacy unnamed error uses service return instead of a queue number',
    (tester) async {
      for (final name in [null, '']) {
        final job = {
          ..._job(
            state: 'needs_manual',
            failure: {
              'kind': 'manual',
              'code': 'processing_requires_review',
              'details': {'message': 'Unchanged error evidence'},
            },
          ),
          'enqueue_seq': 456,
          'display_name': name,
        };
        workspace.processingJobs = [job];
        workspace.queueBlocker = job;
        await show(tester);
        expect(find.text('服务返回'), findsOneWidget);
        expect(find.textContaining('「待处理素材」需要处理'), findsOneWidget);
        expect(find.text('Unchanged error evidence'), findsOneWidget);
        expect(find.textContaining('456'), findsNothing);
        expect(job['enqueue_seq'], 456);
        await tester.pumpWidget(const SizedBox.shrink());
      }
    },
  );

  for (final entry in activeStages.entries) {
    testWidgets(
      'active ${entry.key} shows its own stage without a percentage',
      (tester) async {
        workspace.processingJobs = [_job(stage: entry.key)];
        await show(tester);
        expect(find.text(entry.value), findsOneWidget);
        final indicator = tester.widget<LinearProgressIndicator>(
          find.byKey(const ValueKey('job-progress-original')),
        );
        expect(indicator.value, isNull);
        expect(indicator.semanticsLabel, entry.value);
        expect(find.textContaining('%'), findsNothing);
        expect(find.textContaining('识别完成'), findsNothing);
        expect(find.text('正在保存'), findsNothing);
        await tester.pumpWidget(const SizedBox.shrink());
      },
    );
  }

  testWidgets(
    'no stage or unknown stage does not invent recognition or saving',
    (tester) async {
      for (final stage in [null, 'future_stage']) {
        workspace.processingJobs = [_job(stage: stage)];
        await show(tester);
        expect(find.text('正在处理，等待工序记录'), findsOneWidget);
        expect(find.text('正在语音识别'), findsNothing);
        expect(find.text('正在保存'), findsNothing);
        expect(
          tester
              .widget<LinearProgressIndicator>(
                find.byKey(const ValueKey('job-progress-original')),
              )
              .value,
          isNull,
        );
      }
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets(
    'global event percent and completion cannot describe another job',
    (tester) async {
      workspace.processingJobs = [
        _job(),
        _job(id: 'waiting', state: 'queued', stage: null),
      ];
      workspace.events.addAll([
        {
          'seq': 123,
          'event': {
            'kind': 'task_stage_changed',
            'stage': 'asr',
            'percent': 100,
          },
        },
        {
          'seq': 124,
          'event': {
            'kind': 'task_stage_changed',
            'stage': 'translate',
            'percent': 99,
          },
        },
      ]);
      await show(tester);
      expect(find.text('正在语音识别'), findsOneWidget);
      expect(find.text('等待开始处理'), findsOneWidget);
      expect(find.textContaining('识别完成'), findsNothing);
      expect(find.textContaining('%'), findsNothing);
      expect(find.byType(LinearProgressIndicator), findsOneWidget);
      expect(
        tester
            .widget<LinearProgressIndicator>(
              find.byType(LinearProgressIndicator),
            )
            .value,
        isNull,
      );
      expect(find.byKey(const ValueKey('job-progress-waiting')), findsNothing);
      expect(find.text('工序：识别语音'), findsOneWidget);
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets(
    'failure names its last recorded stage and retains native guidance',
    (tester) async {
      workspace.processingJobs = [
        _job(
          state: 'needs_manual',
          stage: 'asr',
          failure: {'kind': 'manual', 'code': 'native.cuda_unavailable'},
          actions: ['resume'],
        ),
      ];
      await show(tester);
      expect(find.text('处理未完成 · 最后记录工序：识别语音'), findsOneWidget);
      expect(find.textContaining('未检测到可用 GPU'), findsOneWidget);
      expect(find.text('继续原任务'), findsOneWidget);
      expect(find.byType(LinearProgressIndicator), findsNothing);
      expect(find.text('正在语音识别'), findsNothing);
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets(
    'a media tail failure keeps detailed stages without blaming history',
    (tester) async {
      for (final hasMeasuredStages in [false, true]) {
        workspace.processingJobs = [
          {
            ..._job(
              state: 'needs_manual',
              stage: hasMeasuredStages ? 'asr' : 'translate',
              failure: {'kind': 'manual', 'code': 'media.preparation_failed'},
            ),
            if (hasMeasuredStages)
              'stage_progress': [
                measured(
                  'asr',
                  completed: 10114473,
                  total: 10114473,
                  percent: 100,
                  status: 'completed',
                  unit: 'audio_ms',
                  basis: 'whole_source',
                ),
                measured(
                  'translation',
                  completed: 248,
                  total: 248,
                  percent: 100,
                  status: 'completed',
                ),
                measured(
                  'publish',
                  completed: 1,
                  total: 9,
                  percent: 11,
                  status: 'stopped',
                  unit: 'batches',
                ),
              ],
          },
        ];
        await show(tester);
        expect(
          find.text(hasMeasuredStages ? '处理未完成，请查看阶段与原因' : '处理未完成 · 最后记录工序：翻译'),
          findsOneWidget,
        );
        expect(find.text('处理未完成 · 最后记录工序：识别语音'), findsNothing);
        expect(find.textContaining('文稿已保存，但音频准备失败'), findsOneWidget);
        expect(find.textContaining('翻译失败'), findsNothing);
        expect(find.textContaining('识别失败'), findsNothing);
        expect(find.textContaining('无需重新识别或整理'), findsOneWidget);
        if (hasMeasuredStages) {
          expect(
            find.byKey(const ValueKey('stage-progress-row-original-asr-0')),
            findsOneWidget,
          );
          expect(
            find.byKey(
              const ValueKey('stage-progress-row-original-translation-0'),
            ),
            findsOneWidget,
          );
          expect(
            find.byKey(const ValueKey('stage-progress-row-original-publish-0')),
            findsOneWidget,
          );
        }
        await tester.pumpWidget(const SizedBox.shrink());
      }
    },
  );

  testWidgets('failed task without stage does not guess where it stopped', (
    tester,
  ) async {
    workspace.processingJobs = [
      _job(
        state: 'needs_manual',
        stage: null,
        failure: {'kind': 'manual', 'code': 'invalid_payload'},
      ),
    ];
    await show(tester);
    expect(find.text('处理未完成 · 尚无工序记录'), findsOneWidget);
    expect(find.text('正在语音识别'), findsNothing);
    expect(find.byType(LinearProgressIndicator), findsNothing);
    await tester.pumpWidget(const SizedBox.shrink());
  });

  const stoppedStates = {
    'awaiting_retry': '等待继续 · 最后记录工序：整理句子',
    'interrupted': '任务已中断 · 最后记录工序：整理句子',
    'cancelled': '任务已停止 · 最后记录工序：整理句子',
  };
  for (final entry in stoppedStates.entries) {
    testWidgets('${entry.key} preserves stage without implying active work', (
      tester,
    ) async {
      workspace.processingJobs = [_job(state: entry.key, stage: 'segment')];
      await show(tester);
      expect(find.text(entry.value), findsOneWidget);
      expect(find.text('正在整理句子'), findsNothing);
      expect(find.byType(LinearProgressIndicator), findsNothing);
      await tester.pumpWidget(const SizedBox.shrink());
    });
  }

  for (final state in ['restoring', 'cancelling']) {
    testWidgets(
      '$state waits with an indeterminate bar and last recorded stage',
      (tester) async {
        workspace.processingJobs = [_job(state: state, stage: 'rewrite')];
        await show(tester);
        final expected = state == 'restoring'
            ? '正在恢复任务 · 最后记录工序：整理文稿'
            : '正在停止任务 · 最后记录工序：整理文稿';
        expect(find.text(expected), findsOneWidget);
        expect(find.text('正在清洗文稿'), findsNothing);
        expect(
          tester
              .widget<LinearProgressIndicator>(
                find.byType(LinearProgressIndicator),
              )
              .value,
          isNull,
        );
        await tester.pumpWidget(const SizedBox.shrink());
      },
    );
  }

  testWidgets(
    'completed result is saved without inventing prior stage records',
    (tester) async {
      workspace.processingJobs = [_job(state: 'completed', stage: null)];
      await show(tester);
      expect(find.text('处理完成，结果已保存'), findsOneWidget);
      expect(find.text('尚无工序记录'), findsOneWidget);
      expect(find.text('打开结果'), findsOneWidget);
      expect(find.textContaining('识别完成'), findsNothing);
      expect(find.byType(LinearProgressIndicator), findsNothing);
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets(
    'unknown lifecycle remains unquantified and does not offer actions',
    (tester) async {
      workspace.processingJobs = [_job(state: 'future_state', stage: null)];
      await show(tester);
      expect(find.text('进度待确认'), findsOneWidget);
      expect(find.byType(LinearProgressIndicator), findsNothing);
      expect(find.text('继续原任务'), findsNothing);
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets(
    'database corruption shows local recovery guidance only for exact public code',
    (tester) async {
      const actions = ['rename', 'cancel'];
      workspace.processingJobs = [
        _job(
          state: 'needs_manual',
          stage: null,
          failure: {
            'kind': 'manual',
            'code': 'storage.database_corrupt',
            'details': {
              'http_status': 500,
              'message': 'unrelated transport detail',
            },
          },
          actions: actions,
        ),
      ];
      await show(tester);
      expect(find.text('本地任务资料无法读取，素材仍保留。请先恢复本地资料，再查看原任务。'), findsOneWidget);
      expect(find.text('处理未完成 · 尚无工序记录'), findsOneWidget);
      expect(find.byType(LinearProgressIndicator), findsNothing);
      expect(find.textContaining('核对服务设置'), findsNothing);
      expect(find.textContaining('识别服务'), findsNothing);
      expect(find.textContaining('服务返回'), findsNothing);
      expect(find.textContaining('unrelated transport detail'), findsNothing);
      expect(find.textContaining('重发'), findsNothing);
      expect(find.text('修改名称'), findsOneWidget);
      expect(find.text('停止此任务'), findsOneWidget);
      expect(find.text('继续原任务'), findsNothing);
      expect(find.text('从列表删除'), findsNothing);
      expect(workspace.processingJobs.single['allowed_actions'], same(actions));
      for (final code in [
        'provider_not_sent',
        'storage.database_corrupt: extra prose',
      ]) {
        workspace.processingJobs = [
          _job(
            state: 'needs_manual',
            stage: null,
            failure: {
              'kind': 'manual',
              'code': code,
              'message': 'storage.database_corrupt',
            },
            actions: actions,
          ),
        ];
        await show(tester);
        expect(find.textContaining('本地任务资料无法读取'), findsNothing);
        expect(find.textContaining('核对服务设置'), findsOneWidget);
        expect(
          workspace.processingJobs.single['allowed_actions'],
          same(actions),
        );
      }
      expect(api.calls, 0);
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets('progress and retained failure fit a narrow viewport', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(320, 820);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    workspace.processingJobs = [
      _job(stage: 'rewrite'),
      _job(
        id: 'retained-failure',
        state: 'needs_manual',
        stage: 'segment',
        failure: {'kind': 'ambiguous', 'code': 'provider_unknown'},
        actions: ['resume', 'cancel'],
      ),
    ];
    await show(tester);
    await tester.pump(const Duration(milliseconds: 100));
    expect(find.text('正在清洗文稿'), findsOneWidget);
    expect(find.text('处理未完成 · 最后记录工序：整理句子'), findsOneWidget);
    expect(tester.takeException(), isNull);
    expect(find.byType(LinearProgressIndicator), findsOneWidget);
    await tester.pumpWidget(const SizedBox.shrink());
  });
  testWidgets(
    'active review owns the headline while the next text batch is prefetched',
    (tester) async {
      for (final status in ['running', 'waiting_for_provider']) {
        workspace.processingJobs = [
          {
            ..._job(stage: 'rewrite'),
            'stage_progress': [
              {
                ...measured('text', completed: 0, total: 300, percent: 0),
                'batch': {'index': 0, 'total': 3},
                'text_stream': {
                  'stage': 'text',
                  'model': 'Claude primary',
                  'phase': 'thinking',
                  'elapsed_ms': 1000,
                  'received_sentences': 0,
                  'batch': {'index': 1, 'total': 3},
                },
              },
              measured(
                'verification',
                completed: 0,
                total: 127,
                percent: 0,
                status: status,
              ),
            ],
          },
        ];
        await show(tester);
        expect(
          tester
              .widget<Text>(
                find.byKey(const ValueKey('job-progress-status-original')),
              )
              .data,
          '正在独立核对',
        );
        expect(find.text('正在清洗文稿'), findsNothing);
        expect(find.textContaining('本次请求第2/3批'), findsOneWidget);
        expect(find.text('已处理 0 / 已收到 300项'), findsOneWidget);
        expect(tester.takeException(), isNull);
      }
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );
  testWidgets(
    'native work replaces completed text in the primary status label',
    (tester) async {
      for (final native in ['alignment', 'acoustic']) {
        workspace.processingJobs = [
          {
            ..._job(stage: 'segment'),
            'stage_progress': [
              measured(
                'text',
                completed: 20,
                total: 20,
                percent: 100,
                status: 'completed',
              ),
              measured(
                'verification',
                completed: 0,
                total: 127,
                status: 'waiting_for_provider',
              ),
              measured(native, completed: 0, total: null, status: 'running'),
            ],
          },
        ];
        await show(tester);
        final title = tester.widget<Text>(
          find.byKey(const ValueKey('job-progress-status-original')),
        );
        expect(title.data, native == 'alignment' ? '正在对齐文字与声音' : '正在校正声音边界');
        expect(find.text('正在整理句子'), findsNothing);
      }
    },
  );
}
