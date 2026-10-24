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
      'invalid local speech configuration' => const MediaConfigurationFailure._(
        'speech.local_configuration_invalid',
        '本地语音识别配置不完整。请在设置中导入 Whisper .bin 模型，并确认离线组件与 FFmpeg 已就绪，再从导入页重新确认制课。原请求记录保留。',
      ),
      'native.cuda_unavailable' => const MediaConfigurationFailure._(
        'native.cuda_unavailable',
        '处理引擎未检测到可用 GPU。原任务与素材保留；可在设置中选择云识别，再重新确认制课。',
      ),
      'native.cuda_worker_unsupported' ||
      'native.cuda_worker_unavailable' => MediaConfigurationFailure._(
        code,
        'GPU 离线识别组件尚未准备好，请检查安装与设置；也可选择云识别后重新确认制课。',
      ),
      'native.cuda_probe_timeout' ||
      'native.cuda_probe_failed' ||
      'native.cuda_probe_io_failed' ||
      'native.cuda_probe_response_invalid' => MediaConfigurationFailure._(
        code,
        '处理引擎未能确认 GPU 可用，原任务保留。请检查 GPU 驱动与离线组件，或在设置中选择云识别。',
      ),
      _ => null,
    };
  }

  @override
  String toString() => 'Media processing configuration requires attention.';
}
