import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/media_configuration_failure.dart';

void main() {
  test('known shared admission codes have specific settings guidance', () {
    for (final (code, tool) in [
      ('media.ffmpeg_not_configured', 'FFmpeg'),
      ('media.ffprobe_not_configured', 'FFprobe'),
    ]) {
      final failure = MediaConfigurationFailure.fromNativeMessage(
        '$code\n\nStack backtrace:\nprivate/path/token',
      );
      expect(failure, isNotNull);
      expect(failure!.code, code);
      expect(failure.message, contains('设置'));
      expect(failure.message, contains(tool));
      expect(failure.message, contains('重新导入'));
      expect(failure.message, isNot(contains('private')));
      expect(failure.toString(), isNot(contains('token')));
    }
  });

  test('arbitrary native prose and unrelated failures are not interpreted', () {
    for (final message in [
      'OS error with secret/path',
      'request failed: media.ffprobe_not_configured',
      'media.ffmpeg_not_configured\nsecret/path',
      'speech.file_not_configured',
    ]) {
      expect(MediaConfigurationFailure.fromNativeMessage(message), isNull);
    }
  });
}
