import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import '../tool/windows_gpu_offline_validation.dart' show gpuGuiRoot;

void main() {
  late Directory owned;
  late Directory root;
  late File source;
  setUp(() async {
    owned = await Directory.systemTemp.createTemp('linewise-gpu-gui-paths-');
    for (final marker in ['Cargo.toml', 'apps/linewise_app/pubspec.yaml']) {
      final file = File('${owned.path}/$marker');
      await file.parent.create(recursive: true);
      await file.writeAsString('path fixture');
    }
    root = await Directory(
      '${owned.path}/target/windows-gpu-offline-gui-private',
    ).create(recursive: true);
    source = File(
      '${owned.path}/target/windows-offline-real-course-original/case/state.sqlite',
    );
    await source.parent.create(recursive: true);
    await source.writeAsString(
      'closed copy path fixture, not a SQLite database',
    );
    await source.copy('${root.path}/linewise.sqlite');
  });
  tearDown(() async {
    await owned.delete(recursive: true);
  });
  test(
    'only an explicit staged private copy is eligible for the GUI entry',
    () async {
      expect(
        (await gpuGuiRoot(root.path, source.path)).path,
        await root.resolveSymbolicLinks(),
      );
      await expectLater(gpuGuiRoot('', source.path), throwsArgumentError);
      final ordinary = await Directory('${owned.path}/workspace').create();
      await expectLater(
        gpuGuiRoot(ordinary.path, source.path),
        throwsStateError,
      );
      await File('${root.path}/linewise.sqlite').delete();
      await expectLater(gpuGuiRoot(root.path, source.path), throwsStateError);
    },
  );
  test('nonempty WAL, settings or outbox work stop before FFI', () async {
    final wal = await File('${source.path}-wal')
        .writeAsString('not checkpointed');
    await expectLater(gpuGuiRoot(root.path, source.path), throwsStateError);
    await wal.delete();
    final settings = await File('${root.path}/settings.json')
        .writeAsString('{}');
    await expectLater(gpuGuiRoot(root.path, source.path), throwsStateError);
    await settings.delete();
    await Directory('${root.path}/outbox').create();
    await File('${root.path}/outbox/pending.json').writeAsString('{}');
    await expectLater(gpuGuiRoot(root.path, source.path), throwsStateError);
  });
}
