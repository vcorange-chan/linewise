/// Public admission errors only. Tool requirements are decided in shared Rust;
/// this projection never examines files, settings or provider configuration.
class MediaConfigurationFailure implements Exception {
  const MediaConfigurationFailure._(this.code, this.message);

  final String code;
  final String message;

  static MediaConfigurationFailure? fromNativeMessage(String message) {
    // FRB can append a native backtrace. Do not match arbitrary error prose or
    // display the original exception, which may contain paths or credentials.
    final code = message.split('\n\nStack backtrace:\n').first;
    return switch (code) {
      'media.ffmpeg_not_configured' => const MediaConfigurationFailure._(
        'media.ffmpeg_not_configured',
        '请先在设置中选择 FFmpeg 程序并保存，再重新导入素材。',
      ),
      'media.ffprobe_not_configured' => const MediaConfigurationFailure._(
        'media.ffprobe_not_configured',
        '请先在设置中选择 FFprobe 程序并保存，再重新导入素材。',
      ),
      'media.not_prepared' ||
      'Invalid("media.not_prepared")' => const MediaConfigurationFailure._(
        'media.not_prepared',
        '课程音频尚未准备好，请在审查页准备对应音视频；已完成的识别与文稿会保留。',
      ),
      'media.preparation_failed' || 'Invalid("media.preparation_failed")' =>
        const MediaConfigurationFailure._(
          'media.preparation_failed',
          '文稿已保存，但音频准备失败。请在进度页继续原任务以补齐音频，无需重新识别或整理。',
        ),
      'speech.file_not_configured' ||
      'speech.file_not_configured: select a cloud service or configure local Whisper' =>
        const MediaConfigurationFailure._(
          'speech.file_not_configured',
          '请在设置中选择文件制课识别服务；使用离线引擎时需先配置本地工具和模型。',
        ),
      _ => null,
    };
  }

  @override
  String toString() => 'Media processing configuration requires attention.';
}
