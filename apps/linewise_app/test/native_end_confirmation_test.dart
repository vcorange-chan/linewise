import 'dart:ffi';

import 'package:media_kit/media_kit.dart';
import 'package:media_kit/generated/libmpv/bindings.dart' as mpv_bindings;
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/native_end_confirmation.dart';

class _Bindings extends Fake implements mpv_bindings.MPV {
  _Bindings(this.status);
  final int status;
  @override
  // ignore: non_constant_identifier_names
  int mpv_set_property_string(
    Pointer<mpv_bindings.mpv_handle> context,
    Pointer<Int8> key,
    Pointer<Int8> value,
  ) => status;
}

class _Native extends Fake implements NativePlayer {
  _Native(int status, this.readback) : mpv = _Bindings(status);
  @override
  final mpv_bindings.MPV mpv;
  final String readback;
  var reads = 0;
  @override
  Future<int> get handle async => 1;
  @override
  bool get disposed => false;
  @override
  Pointer<mpv_bindings.mpv_handle> get ctx => Pointer.fromAddress(1);
  @override
  Future<String> getProperty(
    String name, {
    bool waitForInitialization = true,
  }) async {
    reads++;
    return readback;
  }
}

void main() {
  test(
    'a negative native setter result cannot create a successful confirmation',
    () async {
      final native = _Native(-9, '4607.68');
      await expectLater(writeNativeEnd(native, 4607675), throwsStateError);
      expect(native.reads, 0);
    },
  );
  test(
    'an unreadable native result cannot create a successful confirmation',
    () async {
      for (final readback in ['', 'none', 'NaN', 'Infinity']) {
        await expectLater(
          writeNativeEnd(_Native(0, readback), 4607675),
          throwsStateError,
        );
      }
    },
  );

  test(
    'native end confirms its own rendering and the exact issued integer',
    () {
      const ordinary = NativeEndConfirmation(4607675, '4607.68');
      expect(ordinary.matches(4607675, '4607.68'), isTrue);
      expect(ordinary.matches(4607676, '4607.68'), isFalse);
      expect(ordinary.matches(4607675, '4607.69'), isFalse);
      const binaryTie = NativeEndConfirmation(4607125, '4607.12');
      expect(binaryTie.matches(4607125, '4607.12'), isTrue);
      expect(binaryTie.matches(4607125, '4607.13'), isFalse);
      const fourHours = NativeEndConfirmation(14400001, '14400');
      expect(fourHours.matches(14400001, '14400'), isTrue);
      expect(fourHours.matches(14400000, '14400'), isFalse);
      for (final invalid in ['none', '', 'NaN', 'Infinity']) {
        expect(
          NativeEndConfirmation(1000, invalid).matches(1000, invalid),
          isFalse,
        );
      }
    },
  );
}
