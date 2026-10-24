import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/media_configuration_failure.dart';

void main() {
  test('exact legacy local speech admission rejection explains the bin model and setup', () {
    for (final message in [
      'invalid local speech configuration',
      'invalid local speech configuration\n\nStack backtrace:\nprivate/path/key',
    ]) {
      final failure = MediaConfigurationFailure.fromNativeMessage(message)!;
      expect(failure.code, 'speech.local_configuration_invalid');
      expect(failure.message, contains('Whisper .bin'));
      expect(failure.message, contains('重新确认制课'));
      expect(failure.message, contains('原请求记录保留'));
      expect(failure.message, isNot(contains('private/path/key')));
    }
    for (final message in [
      'failed: invalid local speech configuration',
      'invalid local speech configuration\nprivate/path/key',
    ]) {
      expect(MediaConfigurationFailure.fromNativeMessage(message), isNull);
    }
  });
  test(
    'media tail and missing playback keep their public actionable scope',
    () {
      final missing = MediaConfigurationFailure.fromNativeMessage(
        'Invalid("media.not_prepared")\n\nStack backtrace:\nprivate/path',
      )!;
      expect(missing.message, contains('课程音频尚未准备好'));
      expect(missing.message, contains('文稿会保留'));
      final failed = MediaConfigurationFailure.fromNativeMessage(
        'media.preparation_failed\n\nStack backtrace:\nprivate/path',
      )!;
      expect(failed.message, contains('继续原任务'));
      expect(failed.message, contains('无需重新识别或整理'));
      expect(failed.message, isNot(contains('private')));
      expect(
        MediaConfigurationFailure.fromNativeMessage(
          'failed: media.preparation_failed',
        ),
        isNull,
      );
    },
  );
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
      'speech.file_not_configured: private/path/secret',
      'request failed: speech.file_not_configured',
    ]) {
      expect(MediaConfigurationFailure.fromNativeMessage(message), isNull);
    }
  });

  test('file speech admission recognizes only the public code or its fixed Rust explanation', () {
    for (final value in [
      'speech.file_not_configured',
      'speech.file_not_configured: select a cloud service or configure local Whisper',
      'speech.file_not_configured: select a cloud service or configure local Whisper\n\nStack backtrace:\nprivate/path/key',
    ]) {
      final failure = MediaConfigurationFailure.fromNativeMessage(value)!;
      expect(failure.code, 'speech.file_not_configured');
      expect(failure.message, '请在设置中选择文件制课识别服务；使用离线引擎时需先配置本地工具和模型。');
      expect(failure.message, isNot(contains('private')));
      expect(failure.toString(), isNot(contains('key')));
    }
  });
  test('GPU failure wording follows only exact Rust probe codes', () {
    for (final code in [
      'native.cuda_unavailable',
      'native.cuda_worker_unsupported',
      'native.cuda_worker_unavailable',
      'native.cuda_probe_timeout',
      'native.cuda_probe_failed',
      'native.cuda_probe_io_failed',
      'native.cuda_probe_response_invalid',
    ]) {
      final failure = MediaConfigurationFailure.fromNativeMessage(
        '$code\n\nStack backtrace:\nprivate/model/key',
      )!;
      expect(failure.code, code);
      expect(failure.message, contains('GPU'));
      expect(failure.message, contains('设置'));
      expect(failure.message, isNot(contains('private')));
    }
    for (final text in [
      'GPU unavailable: private/model/key',
      'failed: native.cuda_unavailable',
      'native.cuda_unavailable\nprivate/model/key',
    ]) {
      expect(MediaConfigurationFailure.fromNativeMessage(text), isNull);
    }
  });
}
