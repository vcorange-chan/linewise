/// Offline capabilities supplied by shared Rust. The settings page never
/// derives speech endpoints, authentication fields or model support itself.
abstract interface class SpeechServiceCatalog {
  Future<List<Map<String, dynamic>>> speechServicePresets();
}
