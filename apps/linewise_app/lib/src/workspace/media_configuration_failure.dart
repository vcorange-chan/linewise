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
      _ => null,
    };
  }

  @override
  String toString() => 'Media processing configuration requires attention.';
}
