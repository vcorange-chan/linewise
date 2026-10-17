import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/main.dart' as product;
import 'package:linewise_app/src/bridge/bridge.dart';
import 'package:linewise_app/src/rust/api/handshake.dart' as handshake;
import 'package:linewise_app/src/rust/api/session.dart' as session;
import 'package:linewise_app/src/rust/frb_generated.dart';

void main() {
  final ready =
      Platform.isWindows &&
      Platform.environment['LINEWISE_DEFAULT_LOADER_NATIVE'] == '1' &&
      Platform.environment['FRB_DART_LOAD_EXTERNAL_LIBRARY_NATIVE_LIB_DIR'] !=
          null;

  testWidgets(
    'production launch loads the packaged library with its default name',
    (tester) async {
      // Only the directory is supplied for this nonpackaged test process.
      // The default stem and product RustLib.init() are deliberately exercised.
      await tester.runAsync(() async {
        await product.launch(app: const SizedBox());
        final response = await handshake.init(
          req: const handshake.InitRequest(apiVersion: kClientApiVersion),
        );
        expect(response.apiVersion, kClientApiVersion);
        try {
          final root = await Directory('build/default-native-startup')
              .create(recursive: true);
          final owned = await root.createTemp('actual-');
          await session.openSession(
            dbPath: '${owned.absolute.path}/state.sqlite',
          );
          expect(await session.getMaterial(materialId: 'missing'), isNull);
        } finally {
          await session.closeSession();
          RustLib.dispose();
        }
      });
      await tester.pumpAndSettle();
    },
    skip: !ready,
  );
}
