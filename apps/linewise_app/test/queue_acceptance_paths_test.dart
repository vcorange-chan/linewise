import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import '../tool/queue_acceptance_paths.dart';

void main() {
  late Directory owned;
  late Directory parent;

  setUp(() async {
    parent = await Directory('build/test-queue-acceptance-paths')
        .create(recursive: true);
    owned = await parent.createTemp('case-');
  });
  tearDown(() async {
    final base = await parent.resolveSymbolicLinks();
    final path = await owned.resolveSymbolicLinks();
    if (!path.startsWith('$base${Platform.pathSeparator}')) {
      throw StateError('Fixture cleanup escaped its parent');
    }
    await owned.delete(recursive: true);
  });

  Future<Directory> project(String name) async {
    final repo = Directory('${owned.path}/$name');
    for (final marker in [
      'Cargo.toml',
      'apps/linewise_app/pubspec.yaml',
      'crates/linewise-ffi/Cargo.toml',
    ]) {
      final file = File('${repo.path}/$marker');
      await file.parent.create(recursive: true);
      await file.writeAsString('explicit test fixture');
    }
    return Directory('${repo.path}/target/windows-visible-queue-proof')
        .create(recursive: true);
  }

  test(
    'renamed repository retains private queue fixture and explicit fixed DLL',
    () async {
      final fixture = await project('renamed Linewise checkout');
      expect(
        (await acceptanceDirectory(fixture.path)).path,
        await fixture.resolveSymbolicLinks(),
      );
      final library = File(
        '${fixture.parent.path}/fixed-source/linewise_ffi.dll',
      );
      await library.parent.create();
      await library.writeAsString('path fixture only; not a native library');
      expect(
        (await acceptanceLibrary(library.path, fixture)).path,
        await library.resolveSymbolicLinks(),
      );
    },
  );

  test(
    'a folder name alone cannot authorize an unrelated data directory',
    () async {
      final fake = await Directory(
        '${owned.path}/user-data/target/windows-visible-queue-proof',
      ).create(recursive: true);
      await expectLater(acceptanceDirectory(fake.path), throwsArgumentError);
      final fixture = await project('renamed');
      await File('${fixture.parent.parent.path}/crates/linewise-ffi/Cargo.toml')
          .delete();
      await expectLater(acceptanceDirectory(fixture.path), throwsArgumentError);
    },
  );

  test('ordinary and nested target folders are not acceptance roots', () async {
    final fixture = await project('renamed');
    final ordinary = await Directory('${fixture.parent.path}/ordinary')
        .create();
    final nested = await Directory(
      '${fixture.path}/target/windows-visible-queue-nested',
    ).create(recursive: true);
    await expectLater(acceptanceDirectory(ordinary.path), throwsArgumentError);
    await expectLater(acceptanceDirectory(nested.path), throwsArgumentError);
  });

  test(
    'fixed DLL from another checkout or outside target is rejected',
    () async {
      final fixture = await project('first');
      final other = await project('second');
      final otherDll = File('${other.parent.path}/linewise_ffi.dll');
      await otherDll.writeAsString('other checkout');
      await expectLater(
        acceptanceLibrary(otherDll.path, fixture),
        throwsArgumentError,
      );
      final outside = File('${fixture.parent.parent.path}/linewise_ffi.dll');
      await outside.writeAsString('outside target');
      await expectLater(
        acceptanceLibrary(
          '${fixture.parent.path}/../linewise_ffi.dll',
          fixture,
        ),
        throwsArgumentError,
      );
    },
  );

  test(
    'a different library basename is rejected inside the allowed target',
    () async {
      final fixture = await project('renamed');
      final wrong = File('${fixture.parent.path}/another.dll');
      await wrong.writeAsString('wrong library');
      await expectLater(
        acceptanceLibrary(wrong.path, fixture),
        throwsArgumentError,
      );
    },
  );
}
