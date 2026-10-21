// Development-only complete-shell worker-failure probe. Never a product entry.
// Host owns SQL injection/removal and the existing independent loopback peer.
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' show AppExitType;

import 'package:crypto/crypto.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/pages/progress_page.dart';
import 'package:linewise_app/src/pages/settings_page.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/shell/shell_scaffold.dart';
import 'package:linewise_app/src/theme.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:uuid/uuid.dart';

import 'native_validation.dart' show frame, invokeActualButton;
import 'processing_action_wait.dart';
import 'queue_acceptance_paths.dart';

const _root = String.fromEnvironment('LINEWISE_WORKER_FAILURE_ROOT');
const _dll = String.fromEnvironment('LINEWISE_WORKER_FAILURE_DLL');
const _sourceSha = String.fromEnvironment('LINEWISE_WORKER_FAILURE_SOURCE_SHA');
const _port = int.fromEnvironment('LINEWISE_WORKER_FAILURE_PORT');
const _expectedDllSha =
    '1ea5de34140c59762ac293d094f3e29159f9aec093650200793466b9ce6fbb95';
const _trigger =
    "CREATE TRIGGER fail_queue_ack BEFORE UPDATE OF result ON processing_jobs WHEN NEW.state='completed' BEGIN SELECT RAISE(ABORT,'injected'); END;";
const _fatalNotice = '处理引擎已停止，原任务保留；请关闭并重新打开应用。';

Map<String, dynamic> _map(dynamic value) =>
    Map<String, dynamic>.from(value as Map);
void _check(bool value, String message) {
  if (!value) throw StateError(message);
}

Future<String> _sha(File file) async =>
    '${await sha256.bind(file.openRead()).first}';
Future<Map<String, dynamic>> _read(File file) async =>
    _map(jsonDecode(await file.readAsString()));

Future<void> main(List<String> args) async {
  WidgetsFlutterBinding.ensureInitialized();
  _check(Platform.isWindows, 'Windows diagnostic only');
  _check(
    args.isEmpty || (args.length == 1 && args.single == '--reopen'),
    'Only optional --reopen is supported',
  );
  _check(
    RegExp(r'^[0-9a-f]{64}$').hasMatch(_sourceSha),
    'Explicit source SHA required',
  );
  _check(_port >= 1024 && _port <= 65535, 'Explicit loopback port required');
  final reopening = args.isNotEmpty;
  final root = await acceptanceDirectory(_root);
  final dll = await acceptanceLibrary(_dll, root);
  _check(await _sha(dll) == _expectedDllSha, 'Unexpected packaged cloud DLL');
  final receipts = File('${root.path}/worker-gui-receipts.jsonl');
  final peer = await _read(File('${root.path}/peer-ready.json'));
  _check(
    peer['root'] == root.path && peer['port'] == _port,
    'Peer must belong to this explicit private root and port',
  );
  _check(
    peer['mode'] == (reopening ? 'success' : 'hold-first'),
    'Initial hold-first / cold-reopen success peer required',
  );
  final started = File('${root.path}/worker-probe-started.json');
  final settings = File('${root.path}/settings.json');
  final config = jsonEncode({
    'services': fixtureServices(_port),
    'preferences': <String, dynamic>{},
  });
  if (reopening) {
    _check(
      await started.exists() &&
          await File('${root.path}/ready-to-reopen.json').exists() &&
          await File('${root.path}/trigger-removed.json').exists(),
      'Completed first pass and host trigger-removal proof required',
    );
    _check(
      await settings.readAsString() == config,
      'Original service identity must remain unchanged',
    );
  } else {
    _check(
      !await started.exists() &&
          !await File('${root.path}/linewise.sqlite').exists(),
      'Fresh private workspace required; interrupted runs are never reseeded',
    );
    await settings.writeAsString(config, flush: true);
    await started.writeAsString(
      jsonEncode({
        'pid': pid,
        'root': root.path,
        'source_sha256': _sourceSha,
        'dll_sha256': _expectedDllSha,
      }),
      flush: true,
    );
  }
  await appendReceipt(receipts, {
    'event': 'probe_started',
    'pid': pid,
    'reopening': reopening,
    'root': root.path,
    'source_sha256': _sourceSha,
    'dll': dll.path,
    'dll_sha256': await _sha(dll),
    'executable': Platform.resolvedExecutable,
    'executable_sha256': await _sha(File(Platform.resolvedExecutable)),
    'peer': peer,
    'scope': 'Private SQL fault injection; synthetic loopback; not the historical formal-session hang root cause',
  });
  await RustLib.init(externalLibrary: ExternalLibrary.open(dll.path));
  final api = NativeWorkspaceApi(
    platformIsAndroid: false,
    closeNativeSession: () async {
      await appendReceipt(receipts, {
        'event': 'native_close_begin',
        'pid': pid,
      });
      try {
        await native.closeSession();
        await appendReceipt(receipts, {
          'event': 'native_close_succeeded',
          'pid': pid,
        });
      } catch (error) {
        await appendReceipt(receipts, {
          'event': 'native_close_failed',
          'pid': pid,
          'error': '$error',
        });
        rethrow;
      }
    },
  );
  final controller = WorkspaceController(
    api: api,
    root: root,
    queueProcessing: true,
    loadSecrets: () async => {fixtureCredentialReference: fixtureCredential},
    outbox: RequestOutbox(
      Directory('${root.path}/outbox'),
      newId: const Uuid().v7,
    ),
  );
  final nav = ShellNav()..selectRoot(ShellPageId.progress);
  final capture = GlobalKey();
  String? previous;
  controller.addListener(() {
    final projection = {
      'queue_depth': controller.queueDepth,
      'jobs': controller.processingJobs,
      'queue_notice': controller.queueNotice,
      'notice': controller.notice,
      'ready': controller.ready,
      'closing': controller.closing,
    };
    final encoded = jsonEncode(projection);
    if (encoded == previous) return;
    previous = encoded;
    unawaited(
      appendReceipt(receipts, {
        'event': 'projection',
        'pid': pid,
        ...projection,
      }),
    );
  });
  runApp(
    MaterialApp(
      title: 'OMP worker failure - isolated fixture',
      debugShowCheckedModeBanner: false,
      theme: ShellTheme.dark(),
      home: KeyedSubtree(
        key: capture,
        child: ShellPage(workspace: controller, nav: nav),
      ),
    ),
  );
  final run = _WorkerRun(root, controller, nav, capture, receipts);
  unawaited(() async {
    try {
      await controller.start();
      _check(
        controller.ready && controller.serviceSettingsLoaded,
        'Private complete workspace did not start',
      );
      await frame();
      if (reopening) {
        await run.reopen();
      } else {
        await run.first();
      }
    } catch (error, stack) {
      await run.mark('probe_failed', {'error': '$error', 'stack': '$stack'});
      // Keep the real shell visible for host inspection; do not force exit,
      // retry business, release the peer, remove a trigger or mutate the DB.
    }
  }());
}

class _WorkerRun {
  _WorkerRun(this.root, this.c, this.nav, this.capture, this.receipts);
  final Directory root;
  final WorkspaceController c;
  final ShellNav nav;
  final GlobalKey capture;
  final File receipts;

  Future<void> mark(String event, Map<String, dynamic> facts) async {
    final value = {'event': event, 'pid': pid, ...facts};
    await appendReceipt(receipts, value);
    await File('${root.path}/$event.json').writeAsString(
      jsonEncode({'utc': DateTime.now().toUtc().toIso8601String(), ...value}),
      flush: true,
    );
  }

  Future<void> until(Future<bool> Function() check, String description) async {
    final clock = Stopwatch()..start();
    while (!await check()) {
      if (clock.elapsed > const Duration(minutes: 3)) {
        throw StateError(
          'Host/probe observation did not complete: $description',
        );
      }
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
  }

  Future<void> hostMarker(String name) => until(() async {
    final f = File('${root.path}/$name.json');
    if (!await f.exists()) return false;
    try {
      await _read(f);
      return true;
    } on FormatException {
      return false;
    }
  }, 'host marker $name');

  Future<Map<String, dynamic>> job(String id) async => _map(
    await c.api.query({
      'queue_get': {'request_id': id},
    }),
  );

  List<Element> elements(bool Function(Widget) predicate) {
    final found = <Element>[];
    void visit(Element e) {
      if (predicate(e.widget)) found.add(e);
      e.visitChildren(visit);
    }

    final context = capture.currentContext;
    _check(context != null && context.mounted, 'Actual shell is not mounted');
    visit(context! as Element);
    return found;
  }

  Future<void> navigate(ShellPageId page, Type expected) async {
    nav.selectRoot(page);
    await frame();
    _check(
      elements((w) => w.runtimeType == expected).length == 1,
      'Actual requested shell page not present: $page',
    );
    await mark('navigation_${page.name}', {
      'actual_page_type': expected.toString(),
      'queue_notice': c.queueNotice,
    });
  }

  Future<int> requestCount() async {
    final lines = await File('${root.path}/peer-receipts.jsonl').readAsLines();
    return lines
        .where((line) => line.isNotEmpty)
        .map((line) => _map(jsonDecode(line)))
        .where((row) => row['event'] == 'request_received')
        .length;
  }

  Future<void> stopPeerBarrier() async {
    await mark('ready-to-stop-peer', {
      'requests': await requestCount(),
      'instruction': 'Host must normally stop and await the independent peer, then write peer-stopped.json before GUI exit',
    });
    // The previous process's marker remains on cold reopen. Wait for a new
    // acknowledgement bound to this GUI PID rather than accepting stale proof.
    Map<String, dynamic>? stopped;
    await until(() async {
      final marker = File('${root.path}/peer-stopped.json');
      if (!await marker.exists()) return false;
      try {
        final value = await _read(marker);
        if (value['gui_pid'] != pid) return false;
        _check(value['actual_exit'] == 0, 'Peer did not normally exit0');
        stopped = value;
        return true;
      } on FormatException {
        return false;
      }
    }, 'normal peer exit acknowledgement bound to current GUI PID');
    await mark('peer-stop-confirmed', stopped!);
  }

  Future<void> first() async {
    await mark('ready-to-inject', {
      'database': '${root.path}/linewise.sqlite',
      'trigger_sql': _trigger,
      'instruction': 'Host installs exactly this trigger in the private DB, then writes injected.json; no job is admitted before the marker',
    });
    await hostMarker('injected');
    final ids = <String>[];
    for (final label in ['first', 'second']) {
      final input = File('${root.path}/$label.srt');
      _check(!await input.exists(), 'Fresh SRT fixture path required');
      await input.writeAsString(
        '1\n00:00:00,000 --> 00:00:02,000\n$label lesson has enough ordinary words for the real shared grouping operation today.\n\n',
        flush: true,
      );
      final previous = c.lastSubmittedJobId;
      await c.importSubtitle(input.path, 'en', displayName: '$label.srt');
      final id = c.lastSubmittedJobId;
      _check(
        id != null && id != previous,
        'New admission was not acknowledged',
      );
      ids.add(id!);
      await mark('admitted_$label', {
        'request_id': id,
        'input': input.path,
        'input_sha256': await _sha(input),
      });
    }
    await until(
      () async => await requestCount() == 1,
      'first held HTTP request',
    );
    _check(
      (await job(ids[1]))['state'] == 'queued',
      'Second task must remain queued behind held first task',
    );
    await mark('admissions-ready', {
      'request_ids': ids,
      'requests': await requestCount(),
      'instruction': 'Host may now release the independent hold-first peer',
    });
    await until(() async {
      await c.refreshProcessing();
      return c.queueNotice == _fatalNotice;
    }, 'runtime worker fatal projection');
    final first = await job(ids[0]);
    final second = await job(ids[1]);
    _check(second['state'] == 'queued', 'Fatal worker consumed the next task');
    _check(
      c.processingJobs.every(
        (j) => (j['allowed_actions'] as List? ?? []).isEmpty,
      ),
      'Fatal worker must not offer queue actions',
    );
    _check(await requestCount() == 1, 'Unexpected synthetic HTTP dispatch');
    await mark('worker-fatal-observed', {
      'runtime_notice': c.queueNotice,
      'first': first,
      'second': second,
      'requests': await requestCount(),
    });
    await navigate(ShellPageId.settings, SettingsPage);
    await navigate(ShellPageId.progress, ProgressPage);
    await stopPeerBarrier();
    final response = await ServicesBinding.instance.exitApplication(
      AppExitType.cancelable,
    );
    await mark('first-exit-response', {
      'platform_response': response.name,
      'authority': 'Diagnostic only; actual failed close and retained button checked below',
    });
    await until(() async {
      await frame();
      return elements(
            (w) =>
                w is ButtonStyleButton &&
                w.key == const ValueKey('retry-workspace-close') &&
                w.onPressed != null,
          ).length ==
          1;
    }, 'real failed-close retry button');
    _check(
      c.notice?.contains('关闭尚未完成') == true,
      'First real native close must report failure and retain the window',
    );
    await mark('first-close-failed-visible', {'notice': c.notice});
    await mark('ready-to-reopen', {
      'request_ids': ids,
      'requests': await requestCount(),
      'instruction': 'After OS exit0, host drops only fail_queue_ack, writes trigger-removed.json, starts success peer at original port, then launches --reopen',
    });
    await invokeActualButton(capture, const ValueKey('retry-workspace-close'));
    await mark('retry-close-invoked', {
      'authority': 'Actual Shell retry button; host must independently confirm bound PID exit0',
    });
  }

  Future<void> reopen() async {
    final previous = await _read(File('${root.path}/ready-to-reopen.json'));
    final ids = (previous['request_ids'] as List).cast<String>();
    _check(ids.length == 2, 'Exactly two original tasks required');
    final countBefore = await requestCount();
    _check(
      countBefore == previous['requests'] && countBefore == 1,
      'Cold open must not redispatch either original task',
    );
    final first = await job(ids[0]);
    final second = await job(ids[1]);
    _check(
      first['state'] == 'interrupted' && second['state'] == 'queued',
      'Cold reopen must preserve interrupted first task and queued follower',
    );
    await mark('cold-reopen-preserved', {
      'first': first,
      'second': second,
      'requests': countBefore,
    });
    await navigate(ShellPageId.progress, ProgressPage);
    await invokeActualButton(capture, ValueKey('resume-job-${ids[0]}'));
    await waitProcessingAction(c, ids[0]);
    await until(() async {
      await c.refreshProcessing();
      return (await job(ids[0]))['state'] == 'completed' &&
          (await job(ids[1]))['state'] == 'completed';
    }, 'original committed result replay and follower completion');
    _check(
      c.queueNotice == null && c.queueDepth == 0,
      'Recovered queue must be healthy and empty',
    );
    final after = await requestCount();
    _check(
      after == countBefore + 1,
      'Only the previously undispatched follower may make a new HTTP request',
    );
    await mark('recovery-passed', {
      'first': await job(ids[0]),
      'second': await job(ids[1]),
      'requests_before_resume': countBefore,
      'requests_after_completion': after,
      'original_uuid_reused': true,
      'scope': 'Host SQLite/raw audit must confirm original business receipt reused; no model/vendor claim',
    });
    await stopPeerBarrier();
    final response = await ServicesBinding.instance.exitApplication(
      AppExitType.cancelable,
    );
    await mark('reopen-exit-response', {
      'platform_response': response.name,
      'authority': 'Host verifies actual process exit code; platform response alone is not OS exit evidence',
    });
  }
}
