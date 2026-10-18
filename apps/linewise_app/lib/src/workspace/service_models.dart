/// Metadata only. Opening settings reads the offline preset catalog; only an
/// explicit user action may fetch a service's model list. Never configures or
/// replaces the active processing provider.
abstract interface class ServiceModelDiscovery {
  Future<List<Map<String, dynamic>>> servicePresets();
  Future<Map<String, dynamic>> discoverServiceModels({
    required String chatEndpoint,
    required String apiKey,
  });
}

class ServiceModelDiscoveryFailure implements Exception {
  const ServiceModelDiscoveryFailure(this.message);
  final String message;
  @override
  String toString() => 'Service model discovery failed.';

  factory ServiceModelDiscoveryFailure.fromNativeMessage(String message) {
    final code = message.split('\n\nStack backtrace:\n').first;
    return ServiceModelDiscoveryFailure(switch (code) {
      'models.authentication_failed' => '密钥未通过认证，请核对服务商、站点和密钥。',
      'models.permission_denied' => '当前密钥没有读取模型列表的权限，可手动填写模型。',
      'models.rate_limited' => '服务暂时限制了请求，请稍后重新获取。',
      'models.not_supported' => '此地址未提供可确认的模型列表接口，请手动填写模型或 EP ID。',
      'models.invalid_endpoint' => '服务地址格式不正确，请检查完整的聊天接口地址。',
      'models.invalid_credential' => '请填写密钥，并去掉换行等控制字符。',
      'models.invalid_response' ||
      'models.response_too_large' => '服务返回的模型列表无法读取，可手动填写模型。',
      _ => '模型列表暂时无法获取，请检查连接；已填写的模型仍保留。',
    });
  }
}
