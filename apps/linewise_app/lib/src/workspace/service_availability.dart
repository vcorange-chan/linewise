/// Explicit settings-save capability. Startup and business requests never use
/// this interface; shared Rust decides what and how to check for each provider.
abstract interface class ServiceAvailabilityCheck {
  Future<List<Map<String, dynamic>>> checkServices(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  );
}

/// Select immutable credential versions from the published configuration, not
/// the page's draft references or unrelated historical secure-storage entries.
Map<String, String> referencedServiceSecrets(
  Map<String, dynamic> config,
  Map<String, String> secrets,
) {
  final references = <String>{
    for (final profile in config['profiles'] as List? ?? [])
      if (profile['credential_ref'] case final String reference) reference,
    for (final profile
        in (config['speech'] as Map?)?['profiles'] as List? ?? [])
      for (final reference in (profile['credential_refs'] as Map? ?? {}).values)
        if (reference is String) reference,
  };
  return {
    for (final reference in references)
      if (secrets.containsKey(reference)) reference: secrets[reference]!,
  };
}
