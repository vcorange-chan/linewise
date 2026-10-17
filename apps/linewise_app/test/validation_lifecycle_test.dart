import 'dart:async';
import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

import '../tool/windows_short_flow.dart' show AudioDiagnosticDevice;

class _Device implements PlaybackDevice {
  final exit = Completer<void>();
  int disposeCalls = 0;
  @override
  Future<void> apply(Map<String, dynamic> view) async {}
  @override
  Widget buildVideo() => const SizedBox();
  @override
  Future<void> dispose() {
    disposeCalls++;
    if (disposeCalls != 1) throw StateError('Native player disposed twice');
    return exit.future;
  }
}

class _UnusedApi implements WorkspaceApi {
  Never unexpected() => throw StateError('Lifecycle test must do no native IO');
  @override
  Future<void> open(String path) async => unexpected();
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async => unexpected();
  @override
  Future<dynamic> query(Map<String, dynamic> command) async => unexpected();
  @override
  Future<dynamic> write(PendingWrite request) async => unexpected();
}

void main() {
  test('real controller disposal and explicit diagnostic wait share one device exit', () async {
    final native = _Device();
    final device = AudioDiagnosticDevice(native);
    final controller = WorkspaceController(
      api: _UnusedApi(),
      root: Directory('build/unused-lifecycle'),
      outbox: RequestOutbox(
        Directory('build/unused-lifecycle/outbox'),
        newId: () => 'unused',
      ),
      device: device,
    );
    controller.dispose();
    final wait = device.dispose();
    final repeatedWait = device.dispose();
    expect(native.disposeCalls, 1);
    expect(identical(wait, repeatedWait), true);
    var finished = false;
    unawaited(wait.then((_) => finished = true));
    await Future<void>.delayed(Duration.zero);
    expect(
      finished,
      false,
      reason: 'Closing the UI cannot claim native exit early',
    );
    native.exit.complete();
    await wait;
    expect(finished, true);
    await device.dispose();
    expect(native.disposeCalls, 1);
  });
}
