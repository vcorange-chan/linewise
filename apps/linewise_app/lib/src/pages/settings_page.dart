import 'dart:io';

import 'package:flutter/material.dart';

import '../workspace/controller.dart';
import '../workspace/platform.dart';
import '../workspace/ui.dart';

class SettingsPage extends StatefulWidget {
  const SettingsPage({super.key});
  @override
  State<SettingsPage> createState() => _SettingsPageState();
}

class _Profile {
  _Profile(
    this.id,
    this.credential, {
    String endpoint = '',
    String model = '',
    String key = '',
    this.requestOptions,
    this.isNew = false,
    this.timeoutMs = 120000,
    this.maxConcurrency = 1,
  }) : endpoint = TextEditingController(text: endpoint),
       model = TextEditingController(text: model),
       key = TextEditingController(text: key),
       _lastEndpoint = endpoint,
       _lastKey = key {
    reasoningLevelExplicit =
        requestOptions?['dialect'] == 'relative_reasoning_v1';
    this.endpoint.addListener(_invalidateModels);
    this.key.addListener(_invalidateModels);
  }
  final String id;
  final String credential;
  Map<String, dynamic>? requestOptions;
  final bool isNew;
  bool reasoningLevelExplicit = false;
  final int timeoutMs;
  int? maxConcurrency;
  final TextEditingController endpoint;
  final TextEditingController model;
  final TextEditingController key;
  String _lastEndpoint;
  String _lastKey;
  bool keyEdited = false;
  bool customEndpoint = false;
  int modelEpoch = 0;
  bool modelsLoading = false;
  List<Map<String, dynamic>> models = [];
  String? modelsNotice;
  String? modelsSource;
  String? modelSelectionNotice;

  void _invalidateModels() {
    if (endpoint.text == _lastEndpoint && key.text == _lastKey) return;
    _lastEndpoint = endpoint.text;
    _lastKey = key.text;
    modelEpoch++;
    models = [];
    modelsNotice = null;
    modelsSource = null;
  }

  void dispose() {
    endpoint.dispose();
    model.dispose();
    key.dispose();
  }
}

class _SpeechKey {
  _SpeechKey(this.reference) : text = TextEditingController();
  final String reference;
  final TextEditingController text;
  bool edited = false;
}

class _SpeechOption {
  _SpeechOption(this.original)
    : text = TextEditingController(text: original?.toString() ?? '');
  final dynamic original;
  final TextEditingController text;
  bool edited = false;
  bool? toggle;

  dynamic get value {
    if (!edited) return original;
    if (original is bool) return toggle ?? original;
    if (original is int) return int.tryParse(text.text) ?? text.text;
    if (original is double) return double.tryParse(text.text) ?? text.text;
    return text.text;
  }
}

class _SpeechProfile {
  _SpeechProfile(Map<String, dynamic> value)
    : original = Map<String, dynamic>.from(value),
      id = value['id'] as String,
      providerId = value['provider_id'] as String,
      model = TextEditingController(text: value['model'] as String? ?? ''),
      endpoint = TextEditingController(
        text: value['endpoint'] as String? ?? '',
      ) {
    for (final entry in (value['credential_refs'] as Map? ?? {}).entries) {
      credentials[entry.key as String] = _SpeechKey(entry.value as String);
    }
    for (final entry in (value['options'] as Map? ?? {}).entries) {
      options[entry.key as String] = _SpeechOption(entry.value);
    }
  }

  final Map<String, dynamic> original;
  final String id;
  String providerId;
  final TextEditingController model;
  final TextEditingController endpoint;
  final credentials = <String, _SpeechKey>{};
  final options = <String, _SpeechOption>{};

  Map<String, dynamic> toJson() => {
    ...original,
    'id': id,
    'provider_id': providerId,
    'model': model.text.trim(),
    if (endpoint.text.trim().isNotEmpty) 'endpoint': endpoint.text.trim(),
    'credential_refs': {
      for (final entry in credentials.entries) entry.key: entry.value.reference,
    },
    'options': {
      for (final entry in options.entries) entry.key: entry.value.value,
    },
  }..removeWhere((key, _) => key == 'endpoint' && endpoint.text.trim().isEmpty);

  void dispose() {
    model.dispose();
    endpoint.dispose();
    for (final key in credentials.values) {
      key.text.dispose();
    }
    for (final option in options.values) {
      option.text.dispose();
    }
  }
}

class _SettingsPageState extends State<SettingsPage> {
  bool _servicesInitialized = false;
  bool _learningInitialized = false;
  bool _secretsLoaded = false;
  String? _secretsReadError;
  Future<void>? _secretsRead;
  bool _importingModel = false;
  bool _savingSettings = false;
  String? _saveNotice;
  bool _runtimeLogBusy = false;
  String? _runtimeLogNotice;
  WorkspaceController? _availabilityWorkspace;
  bool _presetsRequested = false;
  List<Map<String, dynamic>> _servicePresets = [];
  String? _presetsError;
  bool _speechCatalogRequested = false;
  bool _speechCatalogLoading = false;
  String? _speechCatalogError;
  List<Map<String, dynamic>> _speechPresets = [];
  final _speechProfiles = <_SpeechProfile>[];
  Map<String, dynamic>? _originalSpeech;
  bool _speechPresent = false;
  bool _windowsGpuOfflineConfirmed = false;
  bool _windowsLocalTextServices = false;
  final _speechRoutes = <String, Map<String, dynamic>>{
    'file_asr': {'kind': 'local_whisper'},
    'dictation_asr': {'kind': 'disabled'},
  };
  final _profiles = <_Profile>[];
  final _routes = <String, String?>{};
  Map<String, String?>? _legacyTextRoutes;
  static const _legacyTextSelection = '__legacy_text_routes__';
  final _paths = <String, TextEditingController>{};
  final _explicitClearedModelPaths = <String>{};
  final _retention = TextEditingController();
  final _newPerDay = TextEditingController();
  final _reviewPerDay = TextEditingController();
  static const _operations = {
    'text_processing': '文字处理（划句、清洗、翻译）',
    'verify_equivalence': '独立核对（可选）',
  };
  static const _legacyPrimaryOperations = [
    'group_fragments',
    'rewrite_sentence',
    'translate',
  ];

  Map<String, String?> _savedRoutes() {
    if (_routes['text_processing'] == _legacyTextSelection) {
      return {
        ...?_legacyTextRoutes,
        'verify_equivalence': _routes['verify_equivalence'],
      };
    }
    return Map<String, String?>.from(_routes);
  }

  String _useLabel(dynamic use) {
    if (_legacyPrimaryOperations.contains(use)) return '文字处理';
    if (use == 'text_processing') return '文字处理';
    return _operations[use] ??
        switch (use) {
          'file_asr' => '文件制课识别',
          'dictation_asr' => '听写答题语音输入',
          _ => '$use',
        };
  }

  static const _pathNames = {
    'local_whisper_model_path': '本地语音识别模型（GGML .bin）',
    'local_alignment_model_path': '英文文稿对齐模型（OMP ONNX）',
    'local_acoustic_model_path': '句子音频边界模型（Silero ONNX，可选）',
  };
  void _loadLearning(WorkspaceController workspace) {
    _learningInitialized = true;
    _retention.text = (workspace.desiredRetention * 100).round().toString();
    _newPerDay.text = workspace.studyLimits['new_per_day']?.toString() ?? '';
    _reviewPerDay.text =
        workspace.studyLimits['review_per_day']?.toString() ?? '';
  }

  void _loadServices(WorkspaceController workspace) {
    _servicesInitialized = true;
    _windowsGpuOfflineConfirmed =
        workspace.preferences['windows_gpu_offline_v1'] == true;
    _windowsLocalTextServices =
        workspace.preferences['windows_local_text_services_v1'] == true;
    for (final value in workspace.serviceConfig['profiles'] as List? ?? []) {
      _profiles.add(
        _Profile(
          value['id'] as String,
          value['credential_ref'] as String,
          endpoint: value['endpoint'] as String,
          model: value['model'] as String,
          requestOptions: value['request_options'] is Map
              ? Map<String, dynamic>.from(value['request_options'] as Map)
              : null,
          timeoutMs: value['timeout_ms'] as int? ?? 120000,
          maxConcurrency: value['max_concurrency'] as int?,
        ),
      );
    }
    for (final operation in _operations.keys) {
      _routes[operation] =
          (workspace.serviceConfig['routes'] as Map?)?[operation] as String?;
    }
    if (_routes['text_processing'] == null) {
      final previous = workspace.serviceConfig['routes'] as Map? ?? {};
      final primaryIds = {
        for (final operation in _legacyPrimaryOperations)
          if (previous[operation] case final String id) id,
      };
      if (primaryIds.length == 1) {
        _routes['text_processing'] = primaryIds.single;
      } else if (primaryIds.length > 1) {
        _legacyTextRoutes = {
          for (final operation in _legacyPrimaryOperations)
            operation: previous[operation] as String?,
        };
        _routes['text_processing'] = _legacyTextSelection;
      }
    }
    if (workspace.serviceConfig['speech'] case final Map speech) {
      _speechPresent = true;
      _originalSpeech = Map<String, dynamic>.from(speech);
      for (final value in speech['profiles'] as List? ?? []) {
        final profile = _SpeechProfile(Map<String, dynamic>.from(value as Map));
        _ensureSpeechFields(profile);
        _speechProfiles.add(profile);
      }
      for (final entry in (speech['routes'] as Map? ?? {}).entries) {
        _speechRoutes[entry.key as String] = Map<String, dynamic>.from(
          entry.value as Map,
        );
      }
    }
    final clearedPaths = workspace.preferences['local_model_explicit_clear_v1'];
    if (clearedPaths is Map) {
      for (final entry in clearedPaths.entries) {
        if (entry.value == true && entry.key is String) {
          _explicitClearedModelPaths.add(entry.key as String);
        }
      }
    }
    for (final path in _pathNames.keys) {
      _paths[path] = TextEditingController(
        text: switch (path) {
          'local_whisper_model_path' => workspace.localWhisperModelPath,
          'local_alignment_model_path' => workspace.localAlignmentModelPath,
          _ => workspace.localAcousticModelPath,
        },
      );
    }
    Future<void>(() => _loadSecrets(workspace));
  }

  Future<void> _prepareModels(
    WorkspaceController workspace, {
    required bool download,
  }) => showActionError(context, () async {
    await workspace.prepareLocalModels(download: download);
    if (!mounted) return;
    final defaults = workspace.localModelPreparation['defaults'] as Map? ?? {};
    setState(() {
      for (final entry in _paths.entries) {
        if (entry.value.text.isEmpty && defaults[entry.key] is String) {
          entry.value.text = defaults[entry.key] as String;
        }
      }
    });
  }, failureMessage: '本地模型准备暂时无法启动，请稍后重试；云服务仍可使用。');

  Widget _modelPreparationProgress(Map<String, dynamic> value) {
    final received = (value['downloaded'] as num? ?? 0).toDouble();
    final total = (value['total'] as num? ?? 0).toDouble();
    final state = value['state'] as String? ?? '';
    final label = switch (state) {
      'discovering' => '正在查找兼容的本机文件',
      'downloading' =>
        '正在下载 ${(received / 1048576).toStringAsFixed(1)} / ${(total / 1048576).toStringAsFixed(1)} MB',
      'verifying' => '正在检查完整性与兼容格式',
      'ready' => '已就绪',
      'unavailable' => '兼容模型分发地址尚未提供，请导入本机模型',
      'missing' => '尚未找到，可选择联网准备或导入文件',
      'cancelled' => '已取消',
      _ => '准备失败，可稍后重试或导入文件',
    };
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text('${value['purpose']}：$label'),
          if (state == 'downloading' || state == 'verifying')
            LinearProgressIndicator(
              value: total > 0 ? (received / total).clamp(0.0, 1.0) : null,
            ),
        ],
      ),
    );
  }

  Future<void> _loadSecrets(WorkspaceController workspace) {
    return _secretsRead ??= _readSecrets(workspace);
  }

  Future<void> _readSecrets(WorkspaceController workspace) async {
    final profiles = List<_Profile>.of(_profiles);
    final speechKeys = [
      for (final profile in _speechProfiles)
        for (final key in profile.credentials.values) (profile, key),
    ];
    try {
      final secrets = await workspace.loadSecrets?.call() ?? {};
      if (!mounted) return;
      for (final profile in profiles) {
        if (_profiles.contains(profile) && !profile.keyEdited) {
          profile.key.text = secrets[profile.credential] ?? '';
        }
      }
      for (final (profile, key) in speechKeys) {
        if (_speechProfiles.contains(profile) &&
            profile.credentials.containsValue(key) &&
            !key.edited) {
          key.text.text = secrets[key.reference] ?? '';
        }
      }
      setState(() {
        _secretsLoaded = true;
        _secretsReadError = null;
      });
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _secretsReadError = '密钥暂时无法读取，请重试；服务设置尚不能保存。';
      });
    } finally {
      if (mounted) setState(() => _secretsRead = null);
    }
  }

  Future<void> _saveSettings(WorkspaceController workspace) async {
    setState(() {
      _savingSettings = true;
      _saveNotice = null;
    });
    await workspace.saveSettings(
      {
        'profiles': [
          for (final profile in _profiles)
            {
              'id': profile.id,
              'endpoint': profile.endpoint.text.trim(),
              'model': profile.model.text.trim(),
              'credential_ref': profile.credential,
              'timeout_ms': profile.timeoutMs,
              if (profile.maxConcurrency != null)
                'max_concurrency': profile.maxConcurrency,
              'request_options': ?_savedRequestOptions(profile),
            },
        ],
        'routes': _savedRoutes(),
        if (_speechPresent)
          'speech': {
            ...?_originalSpeech,
            'schema_version': _originalSpeech?['schema_version'] ?? 1,
            'profiles': [
              for (final profile in _speechProfiles) profile.toJson(),
            ],
            'routes': _speechRoutes,
          },
      },
      {
        for (final profile in _profiles)
          profile.credential: profile.key.text.trim(),
        for (final profile in _speechProfiles)
          for (final key in profile.credentials.values)
            key.reference: key.text.text.trim(),
      },
      {
        ...workspace.preferences,
        if (Platform.isWindows) ...{
          'windows_gpu_offline_v1': _windowsGpuOfflineConfirmed,
          'windows_local_text_services_v1': _windowsLocalTextServices,
        },
        for (final path in _paths.entries) path.key: path.value.text.trim(),
        'local_model_explicit_clear_v1': {
          for (final path in _paths.entries)
            if (path.value.text.trim().isEmpty &&
                _explicitClearedModelPaths.contains(path.key))
              path.key: true,
        },
      },
    );
    if (!mounted) return;
    final message = workspace.notice ?? '设置尚未确认保存，请重试。';
    setState(() {
      _savingSettings = false;
      _saveNotice = message;
    });
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(message)));
  }

  Future<void> _openRuntimeLog(
    WorkspaceController workspace, {
    required bool export,
  }) async {
    if (_runtimeLogBusy) return;
    setState(() {
      _runtimeLogBusy = true;
      _runtimeLogNotice = null;
    });
    try {
      final contents = await workspace.readRuntimeLog();
      if (!mounted) return;
      if (contents == null) {
        setState(() => _runtimeLogNotice = '运行日志暂时无法读取，请稍后重试。');
        return;
      }
      if (export) {
        final destination = await saveRuntimeLogToUser(contents);
        if (!mounted) return;
        setState(
          () => _runtimeLogNotice = destination == null
              ? '已取消导出。'
              : '运行日志已保存到所选位置。',
        );
      } else {
        final lines = contents.trimRight().split('\n');
        await showDialog<void>(
          context: context,
          builder: (context) => AlertDialog(
            title: const Text('运行日志'),
            content: SizedBox(
              width: 640,
              height: MediaQuery.sizeOf(context).height * 0.45,
              child: contents.isEmpty
                  ? const Text('暂时没有运行记录。')
                  : ListView.builder(
                      key: const ValueKey('runtime-log-contents'),
                      itemCount: lines.length,
                      itemBuilder: (context, index) =>
                          SelectableText(lines[index]),
                    ),
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.pop(context),
                child: const Text('关闭'),
              ),
            ],
          ),
        );
      }
    } catch (_) {
      if (mounted) setState(() => _runtimeLogNotice = '运行日志未能导出，请稍后重试。');
    } finally {
      if (mounted) setState(() => _runtimeLogBusy = false);
    }
  }

  Future<void> _loadServicePresets(ServiceModelDiscovery discovery) async {
    try {
      final presets = await discovery.servicePresets();
      if (!mounted) return;
      setState(() => _servicePresets = presets);
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _presetsError = '服务商目录暂时无法读取，可以继续手填地址和模型。';
      });
    }
  }

  Map<String, dynamic>? _speechPreset(_SpeechProfile profile) {
    for (final preset in _speechPresets) {
      if (preset['id'] == profile.providerId) return preset;
    }
    return null;
  }

  List<String> _speechModels(
    Map<String, dynamic>? preset,
    String operation,
  ) => [
    for (final value
        in preset?[operation == 'file_asr' ? 'file_models' : 'realtime_models']
                as List? ??
            [])
      value as String,
  ];

  String _speechModelLabel(Map<String, dynamic>? preset, String model) {
    final labels = preset?['model_labels'];
    return labels is Map && labels[model] is String
        ? labels[model] as String
        : model;
  }

  String _speechModelChoiceLabel(Map<String, dynamic>? preset, String model) {
    final uses = [
      if (_speechModels(preset, 'file_asr').contains(model)) '文件识别',
      if (_speechModels(preset, 'dictation_asr').contains(model)) '实时听写',
    ];
    final label = _speechModelLabel(preset, model);
    return uses.isEmpty ? label : '$label（${uses.join('／')}）';
  }

  void _ensureSpeechFields(_SpeechProfile profile) {
    final preset = _speechPreset(profile);
    for (final field in preset?['credential_fields'] as List? ?? []) {
      final id = field['id'] as String;
      profile.credentials.putIfAbsent(
        id,
        () => _SpeechKey('${profile.id}-$id'),
      );
    }
    for (final field in preset?['option_fields'] as List? ?? []) {
      profile.options.putIfAbsent(
        field['id'] as String,
        () => _SpeechOption(field['default_value']),
      );
    }
  }

  Future<void> _loadSpeechPresets(SpeechServiceCatalog catalog) async {
    if (_speechCatalogLoading) return;
    setState(() {
      _speechCatalogLoading = true;
      _speechCatalogError = null;
    });
    try {
      final values = await catalog.speechServicePresets();
      if (!mounted) return;
      setState(() {
        _speechPresets = values;
        for (final profile in _speechProfiles) {
          _ensureSpeechFields(profile);
        }
      });
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _speechCatalogError = '语音服务目录暂时无法读取；已保存的语音配置仍会保留，文字设置可继续保存。';
      });
    } finally {
      if (mounted) setState(() => _speechCatalogLoading = false);
    }
  }

  String _speechFieldLabel(
    Map<String, dynamic>? preset,
    String group,
    String id,
  ) {
    for (final field in preset?[group] as List? ?? []) {
      if (field['id'] == id) return field['label'] as String;
    }
    return id;
  }

  String _speechRouteValue(String operation) {
    final route = _speechRoutes[operation]!;
    return switch (route['kind']) {
      'local_whisper' => '__local__',
      'disabled' => '__disabled__',
      'cloud' => 'profile:${route['profile_id']}',
      _ => '__saved__',
    };
  }

  List<Widget> _speechFields(SpeechServiceCatalog? catalog, bool available) => [
    const SizedBox(height: 24),
    const Text('语音服务', style: TextStyle(fontSize: 17)),
    const Text('文件制课识别与听写答题语音输入分别选择，不占用上面的文字用途。云识别由本机直接连接你选择的供应商。'),
    if (_speechCatalogLoading) const Text('正在读取语音能力目录…'),
    if (_speechCatalogError case final message?) Text(message),
    if (catalog == null) const Text('当前客户端未提供语音服务目录；原语音配置仍会保留。'),
    if (catalog != null && _speechCatalogError != null)
      TextButton(
        key: const ValueKey('retry-speech-catalog'),
        onPressed: !available || _speechCatalogLoading
            ? null
            : () => _loadSpeechPresets(catalog),
        child: const Text('重新读取语音服务目录'),
      ),
    for (final (index, profile) in _speechProfiles.indexed)
      _speechProfileCard(profile, index, available),
    Align(
      alignment: Alignment.centerLeft,
      child: OutlinedButton(
        key: const ValueKey('add-speech-profile'),
        onPressed: !available || _speechPresets.isEmpty
            ? null
            : () => setState(() {
                final preset = _speechPresets.first;
                final models = {
                  ..._speechModels(preset, 'file_asr'),
                  ..._speechModels(preset, 'dictation_asr'),
                };
                final profile = _SpeechProfile({
                  'id': 'speech-${DateTime.now().microsecondsSinceEpoch}',
                  'provider_id': preset['id'],
                  'model': models.firstOrNull ?? '',
                  'credential_refs': <String, dynamic>{},
                  'options': <String, dynamic>{},
                });
                _ensureSpeechFields(profile);
                _speechProfiles.add(profile);
                _speechPresent = true;
              }),
        child: const Text('添加语音服务'),
      ),
    ),
    for (final operation in const {
      'file_asr': '文件制课识别',
      'dictation_asr': '听写答题语音输入',
    }.entries)
      _speechRouteField(operation.key, operation.value, available),
    if (Platform.isWindows &&
        _speechRoutes['file_asr']?['kind'] == 'local_whisper') ...[
      CheckboxListTile(
        key: const ValueKey('windows-gpu-offline-confirm'),
        contentPadding: EdgeInsets.zero,
        title: const Text('确认使用 Windows GPU Whisper'),
        subtitle: Text(
          _windowsLocalTextServices
              ? '识别后使用已配置的文字服务，可选择本机 Ollama 或在线 API。'
              : '不翻译，保留原文原声；句内时间不足时使用已选英文对齐模型。',
        ),
        value: _windowsGpuOfflineConfirmed,
        onChanged: !available
            ? null
            : (value) => setState(() {
                _windowsGpuOfflineConfirmed = value ?? false;
                _speechPresent = true;
              }),
      ),
      DropdownButtonFormField<String>(
        key: const ValueKey('windows-local-text-policy'),
        initialValue: _windowsLocalTextServices ? 'services' : 'original',
        isExpanded: true,
        decoration: const InputDecoration(labelText: '本地识别后的文字处理'),
        items: const [
          DropdownMenuItem(value: 'original', child: Text('原文原声（本地规则划句，不翻译）')),
          DropdownMenuItem(
            value: 'services',
            child: Text('使用文字服务（本地 Ollama 或在线 API）'),
          ),
        ],
        onChanged: available && _windowsGpuOfflineConfirmed
            ? (value) => setState(() {
                _windowsLocalTextServices = value == 'services';
              })
            : null,
      ),
      if (!_windowsGpuOfflineConfirmed) const Text('请确认此模式并保存设置，再重新选择素材开始制课。'),
      if (_windowsLocalTextServices)
        const Text('在上方为整理句子、翻译等用途选择文字服务；语音与文字服务独立配置。'),
      if (_paths['local_whisper_model_path']?.text.isEmpty ?? true)
        const Text('尚未导入本地语音识别模型，请在下方“本地模型与运行组件”导入后保存。'),
    ] else if (!Platform.isWindows)
      const Text('文件制课可明确选择本地 Whisper 作为临时回退，不会在云请求结果未知时自动重发。'),
    const Text('本地实时识别尚未接入，当前不能选择；云端语音输入能力也不代表录音会话已经通过实机验证。'),
  ];

  Widget _speechProfileCard(_SpeechProfile profile, int index, bool available) {
    final preset = _speechPreset(profile);
    final models = {
      ..._speechModels(preset, 'file_asr'),
      ..._speechModels(preset, 'dictation_asr'),
    };
    return Card(
      key: ValueKey('speech-profile-${profile.id}'),
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Expanded(child: Text('语音服务 ${index + 1}')),
                IconButton(
                  tooltip: '移除语音服务',
                  onPressed: !available
                      ? null
                      : () => setState(() {
                          _speechProfiles.remove(profile);
                          for (final entry in _speechRoutes.entries) {
                            if (entry.value['profile_id'] == profile.id) {
                              if (entry.key == 'file_asr') {
                                _windowsGpuOfflineConfirmed = false;
                              }
                              entry.value
                                ..clear()
                                ..addAll({
                                  'kind': entry.key == 'file_asr'
                                      ? 'local_whisper'
                                      : 'disabled',
                                });
                            }
                          }
                          profile.dispose();
                          _speechPresent = true;
                        }),
                  icon: const Icon(Icons.delete_outline),
                ),
              ],
            ),
            DropdownButtonFormField<String>(
              key: ValueKey('speech-provider-${profile.id}'),
              initialValue: profile.providerId,
              isExpanded: true,
              decoration: const InputDecoration(labelText: '语音服务商'),
              items: [
                for (final item in _speechPresets)
                  DropdownMenuItem(
                    value: item['id'] as String,
                    child: Text(item['label'] as String),
                  ),
                if (preset == null)
                  DropdownMenuItem(
                    value: profile.providerId,
                    child: Text('${profile.providerId}（已保存）'),
                  ),
              ],
              onChanged: !available || _speechPresets.isEmpty
                  ? null
                  : (id) => setState(() {
                      if (id == null || id == profile.providerId) return;
                      for (final key in profile.credentials.values) {
                        key.text.dispose();
                      }
                      for (final option in profile.options.values) {
                        option.text.dispose();
                      }
                      profile.credentials.clear();
                      profile.options.clear();
                      profile.providerId = id;
                      profile.model.clear();
                      profile.endpoint.clear();
                      _ensureSpeechFields(profile);
                      _speechPresent = true;
                    }),
            ),
            if (models.isNotEmpty)
              DropdownButtonFormField<String>(
                key: ValueKey('speech-model-options-${profile.id}'),
                initialValue: models.contains(profile.model.text)
                    ? profile.model.text
                    : null,
                isExpanded: true,
                decoration: const InputDecoration(labelText: '语音模型／服务版本'),
                items: [
                  for (final model in models)
                    DropdownMenuItem(
                      value: model,
                      child: Text(_speechModelChoiceLabel(preset, model)),
                    ),
                ],
                onChanged: !available
                    ? null
                    : (value) => setState(() {
                        if (value != null) profile.model.text = value;
                        _speechPresent = true;
                      }),
              ),
            if (_speechModelLabel(preset, profile.model.text) ==
                profile.model.text)
              TextField(
                key: ValueKey('speech-model-${profile.id}'),
                controller: profile.model,
                enabled: !_savingSettings,
                decoration: const InputDecoration(labelText: '语音模型名称'),
                onChanged: (_) => setState(() => _speechPresent = true),
              ),
            TextField(
              key: ValueKey('speech-endpoint-${profile.id}'),
              controller: profile.endpoint,
              enabled: !_savingSettings,
              decoration: const InputDecoration(
                labelText: '语音服务地址（留空使用供应商默认地址）',
              ),
              onChanged: (_) => setState(() => _speechPresent = true),
            ),
            for (final entry in profile.credentials.entries)
              TextField(
                key: ValueKey('speech-key-${profile.id}-${entry.key}'),
                controller: entry.value.text,
                enabled: !_savingSettings,
                obscureText: true,
                enableSuggestions: false,
                autocorrect: false,
                decoration: InputDecoration(
                  labelText: _speechFieldLabel(
                    preset,
                    'credential_fields',
                    entry.key,
                  ),
                ),
                onChanged: (_) => setState(() {
                  entry.value.edited = true;
                  _speechPresent = true;
                }),
              ),
            for (final entry in profile.options.entries)
              if (entry.value.original is bool)
                SwitchListTile(
                  key: ValueKey('speech-option-${profile.id}-${entry.key}'),
                  title: Text(
                    _speechFieldLabel(preset, 'option_fields', entry.key),
                  ),
                  value: entry.value.value as bool,
                  onChanged: !available
                      ? null
                      : (value) => setState(() {
                          entry.value.edited = true;
                          entry.value.toggle = value;
                          _speechPresent = true;
                        }),
                )
              else
                TextField(
                  key: ValueKey('speech-option-${profile.id}-${entry.key}'),
                  controller: entry.value.text,
                  enabled: !_savingSettings,
                  decoration: InputDecoration(
                    labelText: _speechFieldLabel(
                      preset,
                      'option_fields',
                      entry.key,
                    ),
                  ),
                  onChanged: (_) => setState(() {
                    entry.value.edited = true;
                    _speechPresent = true;
                  }),
                ),
          ],
        ),
      ),
    );
  }

  Widget _speechRouteField(String operation, String label, bool available) {
    final value = _speechRouteValue(operation);
    final supported = [
      for (final profile in _speechProfiles)
        if (_speechModels(
          _speechPreset(profile),
          operation,
        ).contains(profile.model.text.trim()))
          profile,
    ];
    final choices = [
      DropdownMenuItem(
        value: operation == 'file_asr' ? '__local__' : '__disabled__',
        child: Text(
          operation == 'file_asr'
              ? Platform.isWindows
                    ? '本地 GPU Whisper'
                    : '本地 Whisper（临时回退）'
              : '不启用语音输入',
        ),
      ),
      for (final profile in supported)
        DropdownMenuItem(
          value: 'profile:${profile.id}',
          child: Text(
            '${_speechPreset(profile)?['label']} · ${_speechModelLabel(_speechPreset(profile), profile.model.text.trim())}',
          ),
        ),
    ];
    final legacyFileRoute =
        operation == 'file_asr' &&
        _speechProfiles.any((profile) {
          final legacyModels =
              _speechPreset(profile)?['legacy_file_models'] as List? ?? [];
          return value == 'profile:${profile.id}' &&
              legacyModels.contains(profile.model.text.trim());
        });
    if (!choices.any((choice) => choice.value == value)) {
      choices.add(
        DropdownMenuItem(
          value: value,
          child: Text(legacyFileRoute ? '当前选择：旧版文件流式识别' : '当前选择（能力待核对）'),
        ),
      );
    }
    final field = Padding(
      padding: const EdgeInsets.only(top: 12),
      child: DropdownButtonFormField<String>(
        key: ValueKey('speech-route-$operation'),
        initialValue: value,
        isExpanded: true,
        decoration: InputDecoration(labelText: label),
        items: choices,
        onChanged: !available
            ? null
            : (value) => setState(() {
                if (value == null || value == '__saved__') return;
                if (operation == 'file_asr' && value != '__local__') {
                  _windowsGpuOfflineConfirmed = false;
                }
                _speechRoutes[operation] = value == '__local__'
                    ? {'kind': 'local_whisper'}
                    : value == '__disabled__'
                    ? {'kind': 'disabled'}
                    : {
                        'kind': 'cloud',
                        'profile_id': value.substring('profile:'.length),
                      };
                _speechPresent = true;
              }),
      ),
    );
    if (legacyFileRoute) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          field,
          const Padding(
            padding: EdgeInsets.only(top: 6),
            child: Text('此为旧版文件流式识别，长课上传接近实时速度。新制课请添加并选择录音文件识别服务；已有任务保留原配置。'),
          ),
        ],
      );
    }
    if (operation != 'dictation_asr' || supported.isNotEmpty) return field;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        field,
        const Padding(
          padding: EdgeInsets.only(top: 6),
          child: Text('请在上方添加语音服务并选择标注“实时听写”的模型，再在这里选择。仅支持文件识别的型号不会出现在此列表中。'),
        ),
      ],
    );
  }

  Map<String, dynamic>? _savedRequestOptions(_Profile profile) {
    if (profile.requestOptions?['dialect'] == 'relative_reasoning_v1') {
      return _relativeOptions(profile);
    }
    if (profile.requestOptions != null) return profile.requestOptions;
    if (profile.isNew) return _relativeOptions(profile);
    // Provider-specific wire defaults come from the shared Rust catalog.
    // Apply on explicit save only; opening settings never mutates old jobs.
    final options = _presetFor(profile)?['request_options'];
    return options is Map ? Map<String, dynamic>.from(options) : null;
  }

  Map<String, dynamic> _relativeOptions(_Profile profile) {
    final current = profile.requestOptions;
    if (current?['dialect'] == 'relative_reasoning_v1') {
      return {
        ...current!,
        if (!profile.reasoningLevelExplicit)
          'level': _routes['verify_equivalence'] == profile.id
              ? 'medium'
              : 'low',
      };
    }
    final defaults = _presetFor(profile)?['relative_reasoning_default'];
    final options = defaults is Map
        ? Map<String, dynamic>.from(defaults)
        : <String, dynamic>{
            'dialect': 'relative_reasoning_v1',
            'mode': 'prompt',
            'json_mode':
                current?['dialect'] == 'prompt_json' ||
                    _presetFor(profile)?['request_options']?['dialect'] ==
                        'prompt_json'
                ? 'prompt_only'
                : 'json_object',
          };
    options['level'] = _routes['verify_equivalence'] == profile.id
        ? 'medium'
        : 'low';
    return options;
  }

  Widget _reasoningControls(_Profile profile, bool available) {
    final relative =
        profile.requestOptions?['dialect'] == 'relative_reasoning_v1' ||
        profile.isNew;
    final options = _relativeOptions(profile);
    final kimiK26 = options['mode'] == 'kimi_k26';
    final nativeOption = _presetFor(
      profile,
    )?['relative_reasoning_native_option'];
    final offersKimiK26 =
        nativeOption is Map && nativeOption['mode'] == 'kimi_k26';
    void update(String key, String value) => setState(() {
      profile.requestOptions = {...options, key: value};
      if (key == 'level') profile.reasoningLevelExplicit = true;
    });
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        DropdownButtonFormField<String>(
          key: ValueKey(
            'service-reasoning-level-${profile.id}-${relative ? options['level'] : 'legacy'}',
          ),
          initialValue: relative ? options['level'] as String : 'legacy',
          decoration: const InputDecoration(labelText: '文本思考强度'),
          items: [
            if (!relative)
              const DropdownMenuItem(value: 'legacy', child: Text('沿用已保存设置')),
            DropdownMenuItem(
              value: 'low',
              child: Text(kimiK26 ? 'Low（快速，不深度思考）' : 'Low（低，主处理默认）'),
            ),
            DropdownMenuItem(
              value: 'medium',
              child: Text(kimiK26 ? 'Medium（开启思考，非硬预算）' : 'Medium（中，独立核对默认）'),
            ),
          ],
          onChanged: !available
              ? null
              : (value) {
                  if (value != null && value != 'legacy') {
                    update('level', value);
                  }
                },
        ),
        if (!relative)
          const Text('旧请求选项继续保留。选择 Low 或 Medium 后，保存才会采用新版相对强度；已有任务不变。'),
        if (relative) ...[
          DropdownButtonFormField<String>(
            key: ValueKey(
              'service-reasoning-mode-${profile.id}-${options['mode']}',
            ),
            initialValue: options['mode'] as String,
            decoration: const InputDecoration(labelText: '强度控制方式'),
            items: [
              const DropdownMenuItem(
                value: 'prompt',
                child: Text('相对提示（兼容默认）'),
              ),
              const DropdownMenuItem(
                value: 'openai',
                child: Text('OpenAI 原生（需模型支持）'),
              ),
              const DropdownMenuItem(
                value: 'deepseek',
                child: Text('DeepSeek 原生（需模型支持）'),
              ),
              const DropdownMenuItem(value: 'ark', child: Text('方舟原生（需模型支持）')),
              if (offersKimiK26 || kimiK26)
                const DropdownMenuItem(
                  value: 'kimi_k26',
                  child: Text('Kimi K2.6 原生思考开关（需模型支持）'),
                ),
            ],
            onChanged: !available
                ? null
                : (value) {
                    if (value != null) update('mode', value);
                  },
          ),
          DropdownButtonFormField<String>(
            key: ValueKey(
              'service-reasoning-json-${profile.id}-${options['json_mode']}',
            ),
            initialValue: options['json_mode'] as String,
            decoration: const InputDecoration(labelText: 'JSON 兼容方式'),
            items: const [
              DropdownMenuItem(value: 'json_object', child: Text('接口 JSON 模式')),
              DropdownMenuItem(
                value: 'prompt_only',
                child: Text('仅提示 JSON（Claude 兼容接口等）'),
              ),
            ],
            onChanged: !available
                ? null
                : (value) {
                    if (value != null) update('json_mode', value);
                  },
          ),
          Text(
            kimiK26
                ? 'Kimi K2.6：Low 关闭深度思考，Medium 开启思考；不发送思考额度参数，不保证固定耗时。其他 Kimi 型号请核对支持，或改回相对提示。'
                : options['mode'] == 'deepseek'
                ? 'DeepSeek 相对 Low 发送 low，相对 Medium 发送 high，均保持思考开启。'
                : '相对提示只约束处理方式，不保证固定耗时或额度，也不关闭模型思考。原生方式请确认所选模型支持。',
          ),
          const Text('保存后仅对新任务生效。接口拒绝选项时不会自动换方式或重发；可手动改回相对提示。'),
        ],
      ],
    );
  }

  Map<String, dynamic>? _presetFor(_Profile profile) {
    if (profile.customEndpoint) return null;
    for (final preset in _servicePresets) {
      if (preset['chat_endpoint'] == profile.endpoint.text.trim()) {
        return preset;
      }
    }
    return null;
  }

  Future<void> _discoverModels(
    ServiceModelDiscovery discovery,
    _Profile profile,
  ) async {
    if (profile.modelsLoading) return;
    final epoch = profile.modelEpoch;
    final endpoint = profile.endpoint.text.trim();
    final key = profile.key.text.trim();
    bool isCurrent() =>
        mounted &&
        _profiles.contains(profile) &&
        profile.modelEpoch == epoch &&
        profile.endpoint.text.trim() == endpoint &&
        profile.key.text.trim() == key;
    setState(() {
      profile.modelsLoading = true;
      profile.modelsNotice = null;
    });
    try {
      final result = await discovery.discoverServiceModels(
        chatEndpoint: endpoint,
        apiKey: key,
      );
      if (!isCurrent()) return;
      setState(() {
        profile.models = [
          for (final model in result['models'] as List)
            Map<String, dynamic>.from(model as Map),
        ];
        profile.modelsSource = result['source'] as String;
        profile.modelsNotice = result['notice'] as String;
      });
    } on ServiceModelDiscoveryFailure catch (error) {
      if (!isCurrent()) return;
      setState(() => profile.modelsNotice = error.message);
    } catch (_) {
      if (!isCurrent()) return;
      setState(() {
        profile.modelsNotice = '模型列表暂时无法读取，请检查服务地址和密钥，或到服务商控制台查看已开通的模型 ID 后手填。';
      });
    } finally {
      if (mounted && _profiles.contains(profile)) {
        setState(() => profile.modelsLoading = false);
      }
    }
  }

  TextStyle? _serviceCheckStyle(Map<String, dynamic> result) =>
      result['status'] == 'available'
      ? null
      : TextStyle(color: Theme.of(context).colorScheme.error);

  @override
  void dispose() {
    _availabilityWorkspace?.invalidateServiceAvailabilityCheck();
    _retention.dispose();
    _newPerDay.dispose();
    _reviewPerDay.dispose();
    for (final profile in _profiles) {
      profile.dispose();
    }
    for (final profile in _speechProfiles) {
      profile.dispose();
    }
    for (final path in _paths.values) {
      path.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final workspace = WorkspaceScope.of(context);
    _availabilityWorkspace = workspace;
    final api = workspace?.api;
    final ServiceModelDiscovery? discovery = switch (api) {
      ServiceModelDiscovery value => value,
      _ => null,
    };
    final SpeechServiceCatalog? speechCatalog = switch (api) {
      SpeechServiceCatalog value => value,
      _ => null,
    };
    if (speechCatalog != null && !_speechCatalogRequested) {
      _speechCatalogRequested = true;
      Future<void>(() => _loadSpeechPresets(speechCatalog));
    }
    if (discovery != null && !_presetsRequested) {
      _presetsRequested = true;
      Future<void>(() => _loadServicePresets(discovery));
    }
    if (!_servicesInitialized && workspace?.serviceSettingsLoaded == true) {
      _loadServices(workspace!);
    }
    if (!_learningInitialized && workspace?.learningSettingsLoaded == true) {
      _loadLearning(workspace!);
    }
    final interactive =
        workspace?.ready == true &&
        workspace?.busy == false &&
        !_importingModel &&
        !_savingSettings;
    final available = interactive && _servicesInitialized;
    final learningAvailable = interactive && _learningInitialized;
    return WorkspacePage(
      title: '设置',
      children: [
        const Text('文字服务配置', style: TextStyle(fontSize: 17)),
        const Text(
          '选择一个文字处理服务，统一负责划句、清洗和翻译；独立核对可按需另选。语音服务在下方单独配置，密钥保存在系统安全存储。',
        ),
        const Text('先选服务商，服务地址会自动填写；填入对应 API 密钥，再获取模型列表选择 ID，或手填账号已开通的模型 ID。'),
        const Text('服务、用途和本地模型调整后，请点击下方“保存服务与模型设置”；看到保存成功提示后再关闭应用。'),
        const Text('保存后会联网检查所选服务；检查失败仍保留设置，并显示每项结果。启动和日常使用不会重复检查。'),
        if (_presetsError case final message?) Text(message),
        if (!_servicesInitialized &&
            workspace?.serviceSettingsReadError == null)
          const Text('正在读取已保存的服务设置…'),
        if (workspace?.serviceSettingsReadError case final error?) ...[
          Text(error),
          TextButton(
            key: const ValueKey('retry-service-settings'),
            onPressed: workspace!.serviceSettingsLoading || !interactive
                ? null
                : workspace.reloadServiceSettings,
            child: const Text('重新读取服务设置'),
          ),
        ],
        if (_secretsReadError case final error?) ...[
          Text(error),
          TextButton(
            key: const ValueKey('retry-settings-secrets'),
            onPressed: _secretsRead != null || !available
                ? null
                : () => _loadSecrets(workspace!),
            child: const Text('重新读取密钥'),
          ),
        ],
        const SizedBox(height: 14),
        for (final (index, profile) in _profiles.indexed)
          Card(
            key: ValueKey('service-profile-${profile.id}'),
            child: Padding(
              padding: const EdgeInsets.all(14),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Expanded(child: Text('服务 ${index + 1}')),
                      IconButton(
                        tooltip: '移除服务',
                        onPressed: !available
                            ? null
                            : () => setState(() {
                                _profiles.remove(profile);
                                for (final key in _routes.keys.toList()) {
                                  if (_routes[key] == profile.id) {
                                    _routes[key] = null;
                                  }
                                }
                                for (final key
                                    in _legacyTextRoutes?.keys.toList() ??
                                        <String>[]) {
                                  if (_legacyTextRoutes![key] == profile.id) {
                                    _legacyTextRoutes![key] = null;
                                  }
                                }
                                profile.dispose();
                              }),
                        icon: const Icon(Icons.delete_outline),
                      ),
                    ],
                  ),
                  if (discovery != null) ...[
                    DropdownButtonFormField<String>(
                      key: ValueKey('service-preset-${profile.id}'),
                      initialValue:
                          _presetFor(profile)?['id'] as String? ?? '__custom__',
                      isExpanded: true,
                      decoration: const InputDecoration(labelText: '服务商'),
                      items: [
                        for (final preset in _servicePresets)
                          DropdownMenuItem(
                            value: preset['id'] as String,
                            child: Text(preset['label'] as String),
                          ),
                        const DropdownMenuItem(
                          value: '__custom__',
                          child: Text('自定义兼容服务'),
                        ),
                      ],
                      onChanged: !available
                          ? null
                          : (id) => setState(() {
                              profile.customEndpoint = id == '__custom__';
                              profile.requestOptions = null;
                              profile.reasoningLevelExplicit = false;
                              if (!profile.customEndpoint) {
                                final preset = _servicePresets.firstWhere(
                                  (preset) => preset['id'] == id,
                                );
                                final endpoint =
                                    preset['chat_endpoint'] as String;
                                if (profile.endpoint.text.trim() != endpoint) {
                                  final hadModel = profile.model.text
                                      .trim()
                                      .isNotEmpty;
                                  profile.model.clear();
                                  profile.modelSelectionNotice = hadModel
                                      ? '已切换服务商，原模型 ID 已清空。请填写对应密钥，再选择或手填模型 ID。'
                                      : '服务地址已自动填写，请填写对应密钥和已开通的模型 ID。';
                                }
                                profile.endpoint.text = endpoint;
                                profile.requestOptions = _relativeOptions(
                                  profile,
                                );
                              }
                            }),
                    ),
                    if (_presetFor(profile)?['discovery_hint']
                        case final String hint when hint.isNotEmpty)
                      Text(hint),
                    if (_presetFor(profile)?['console_url']
                        case final String url when url.isNotEmpty)
                      SelectableText(
                        '控制台：$url',
                        key: ValueKey('service-console-${profile.id}'),
                      ),
                  ],
                  if (profile.modelSelectionNotice case final message?)
                    Text(
                      message,
                      key: ValueKey('service-model-change-${profile.id}'),
                    ),
                  TextField(
                    key: ValueKey('service-endpoint-${profile.id}'),
                    controller: profile.endpoint,
                    enabled: !_savingSettings,
                    onChanged: (_) => setState(() {
                      profile.customEndpoint = true;
                      profile.requestOptions = null;
                    }),
                    decoration: const InputDecoration(
                      labelText: '服务地址',
                      helperText: '选服务商后自动填写；自定义服务填完整接口地址。',
                    ),
                  ),
                  DropdownButtonFormField<int>(
                    key: ValueKey('service-concurrency-${profile.id}'),
                    initialValue: profile.maxConcurrency ?? 0,
                    decoration: const InputDecoration(
                      labelText: '同时请求数',
                      helperText: '同一地址和凭据共用额度。账号限流时选1；有更高额度可增加。保存后对新任务生效。',
                    ),
                    items: const [
                      DropdownMenuItem(value: 0, child: Text('旧配置默认（最多4个）')),
                      DropdownMenuItem(value: 1, child: Text('1个')),
                      DropdownMenuItem(value: 2, child: Text('2个')),
                      DropdownMenuItem(value: 3, child: Text('3个')),
                      DropdownMenuItem(value: 4, child: Text('4个')),
                    ],
                    onChanged: !available
                        ? null
                        : (value) => setState(() {
                            profile.maxConcurrency = value == 0 ? null : value;
                          }),
                  ),
                  _reasoningControls(profile, available),
                  TextField(
                    key: ValueKey('service-model-${profile.id}'),
                    controller: profile.model,
                    enabled: !_savingSettings,
                    onChanged: (_) => setState(() {
                      profile.modelSelectionNotice = null;
                    }),
                    decoration: const InputDecoration(
                      labelText: '模型 ID',
                      helperText: '从列表选择，或手填账号已开通的模型 ID。',
                    ),
                  ),
                  TextField(
                    key: ValueKey('api-key-${profile.id}'),
                    controller: profile.key,
                    enabled: !_savingSettings,
                    onChanged: (_) => setState(() => profile.keyEdited = true),
                    obscureText: true,
                    enableSuggestions: false,
                    autocorrect: false,
                    decoration: const InputDecoration(labelText: 'API 密钥'),
                  ),
                  if (discovery != null) ...[
                    const SizedBox(height: 10),
                    OutlinedButton(
                      key: ValueKey('discover-models-${profile.id}'),
                      onPressed:
                          !available || !_secretsLoaded || profile.modelsLoading
                          ? null
                          : () => _discoverModels(discovery, profile),
                      child: Text(profile.modelsLoading ? '正在获取模型…' : '获取模型列表'),
                    ),
                    if (profile.modelsSource == 'official_reference')
                      const Text('官方参考列表：尚未验证当前账号可用的模型。'),
                    if (profile.modelsSource == 'service')
                      const Text('列表来自当前服务的模型接口。'),
                    if (profile.modelsNotice case final message?) Text(message),
                    if (!profile.modelsLoading && profile.models.isEmpty)
                      const Text(
                        '没有列表或找不到模型？到服务商控制台查看已开通的模型 ID，再填入上方；模型不限于列表。',
                      ),
                    if (profile.models.isNotEmpty)
                      DropdownButtonFormField<String>(
                        key: ValueKey('service-model-options-${profile.id}'),
                        initialValue:
                            profile.models.any(
                              (model) => model['id'] == profile.model.text,
                            )
                            ? profile.model.text
                            : null,
                        isExpanded: true,
                        decoration: const InputDecoration(
                          labelText: '从列表选择模型 ID',
                        ),
                        items: [
                          for (final model in profile.models)
                            DropdownMenuItem(
                              value: model['id'] as String,
                              child: Text(
                                model['name'] == null ||
                                        model['name'] == model['id']
                                    ? model['id'] as String
                                    : '${model['id']} · ${model['name']}',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                        ],
                        onChanged: !available
                            ? null
                            : (id) => setState(() {
                                if (id != null) {
                                  profile.model.text = id;
                                  profile.modelSelectionNotice = null;
                                }
                              }),
                      ),
                  ],
                ],
              ),
            ),
          ),
        Align(
          alignment: Alignment.centerLeft,
          child: OutlinedButton(
            onPressed: !available
                ? null
                : () => setState(() {
                    final id =
                        'service-${DateTime.now().microsecondsSinceEpoch}';
                    _profiles.add(_Profile(id, id, isNew: true));
                  }),
            child: const Text('添加服务'),
          ),
        ),
        for (final operation in _operations.entries)
          Padding(
            padding: const EdgeInsets.only(top: 12),
            child: DropdownButtonFormField<String>(
              key: ValueKey('${operation.key}-${_routes[operation.key]}'),
              initialValue: _routes[operation.key],
              isExpanded: true,
              decoration: InputDecoration(labelText: operation.value),
              items: [
                if (operation.key == 'text_processing' &&
                    _routes['text_processing'] == _legacyTextSelection)
                  const DropdownMenuItem<String>(
                    value: _legacyTextSelection,
                    child: Text('旧配置使用多个服务，请选择统一文字服务'),
                  ),
                const DropdownMenuItem<String>(
                  value: null,
                  child: Text('暂不配置'),
                ),
                for (final (index, profile) in _profiles.indexed)
                  DropdownMenuItem(
                    value: profile.id,
                    child: Text(
                      '服务 ${index + 1} · ${profile.model.text.isEmpty ? '未命名模型' : profile.model.text}',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
              ],
              onChanged: !available
                  ? null
                  : (value) => setState(() => _routes[operation.key] = value),
            ),
          ),
        const SizedBox(height: 10),
        if (_routes['text_processing'] == _legacyTextSelection)
          const Text('旧文字配置暂时保留；选择统一文字服务并保存后，新任务使用该服务。已受理任务仍按原配置恢复。'),
        const Text(
          '独立核对可不配置，仍正常制课；配置后请选与文字处理不同的模型。新配置可分别选择文字处理和核对的相对思考强度。核对失败时保留已有处理结果，不自动重发。',
        ),
        ..._speechFields(speechCatalog, available),
        const SizedBox(height: 24),
        const Text('学习目标', style: TextStyle(fontSize: 17)),
        const Text('目标保持率用于安排之后的复习，已有学习记录会保留。'),
        if (!_learningInitialized &&
            workspace?.learningSettingsReadError == null)
          const Text('正在读取已保存的学习设置…'),
        if (workspace?.learningSettingsReadError case final error?) ...[
          Text(error),
          TextButton(
            key: const ValueKey('retry-learning-settings'),
            onPressed: !interactive
                ? null
                : () => showActionError(context, workspace!.refresh),
            child: const Text('重新读取学习设置'),
          ),
        ],
        TextField(
          key: const ValueKey('desired-retention'),
          controller: _retention,
          enabled: learningAvailable,
          keyboardType: const TextInputType.numberWithOptions(decimal: true),
          decoration: const InputDecoration(labelText: '目标保持率（%）'),
        ),
        Align(
          alignment: Alignment.centerLeft,
          child: OutlinedButton(
            key: const ValueKey('save-learning-target'),
            onPressed: !learningAvailable
                ? null
                : () => workspace!.saveLearningTarget(_retention.text),
            child: const Text('保存学习目标'),
          ),
        ),
        const SizedBox(height: 24),
        const Text('每日安排', style: TextStyle(fontSize: 17)),
        const Text('留空表示不限；只影响自动复习队列，手动练习可以继续。'),
        TextField(
          key: const ValueKey('new-per-day'),
          controller: _newPerDay,
          enabled: learningAvailable,
          keyboardType: TextInputType.number,
          decoration: const InputDecoration(labelText: '每日新句'),
        ),
        TextField(
          key: const ValueKey('review-per-day'),
          controller: _reviewPerDay,
          enabled: learningAvailable,
          keyboardType: TextInputType.number,
          decoration: const InputDecoration(labelText: '每日复习句'),
        ),
        Align(
          alignment: Alignment.centerLeft,
          child: OutlinedButton(
            key: const ValueKey('save-study-limits'),
            onPressed: !learningAvailable
                ? null
                : () => workspace!.saveStudyLimits(
                    _newPerDay.text,
                    _reviewPerDay.text,
                  ),
            child: const Text('保存每日安排'),
          ),
        ),
        const SizedBox(height: 24),
        const Text('本地模型与运行组件', style: TextStyle(fontSize: 17)),
        const Text(
          '无需安装 Python。安装时可准备模型，也可在这里查找或下载。普通启动不会扫描、下载或加载模型；缺少模型时仍可使用云服务。',
        ),
        if (Platform.isWindows) ...[
          if (workspace?.runtimePathsNotice case final message?) Text(message),
          for (final component in const {
            'ffmpeg_path': '音视频转换组件',
            'ffprobe_path': '音视频信息组件',
            'whisper_executable': '本地语音识别组件',
            'ctc_runtime_path': '本地文稿对齐组件',
          }.entries)
            Text(
              '${component.value}：${(workspace?.runtimePaths[component.key] as String? ?? '').isNotEmpty ? '已就绪' : '尚未准备'}',
            ),
          const Text('运行组件由安装程序准备，无需手动填写程序路径。'),
        ],
        if (Platform.isWindows && workspace != null) ...[
          Wrap(
            spacing: 8,
            children: [
              OutlinedButton(
                key: const ValueKey('discover-local-models'),
                onPressed: !available || workspace.localModelsPreparing
                    ? null
                    : () => _prepareModels(workspace, download: false),
                child: const Text('查找本机兼容模型'),
              ),
              OutlinedButton(
                key: const ValueKey('prepare-local-models'),
                onPressed: !available || workspace.localModelsPreparing
                    ? null
                    : () => _prepareModels(workspace, download: true),
                child: const Text('准备缺少的模型（联网）'),
              ),
              if (workspace.localModelsPreparing)
                TextButton(
                  key: const ValueKey('cancel-local-models'),
                  onPressed: workspace.cancelLocalModelPreparation,
                  child: const Text('取消准备'),
                ),
            ],
          ),
          const Text('只补充空路径，现有模型与服务选择保持不变。下载失败或取消后仍可使用云制课。'),
          for (final entry
              in workspace.localModelPreparation['progress'] as List? ?? [])
            _modelPreparationProgress(Map<String, dynamic>.from(entry as Map)),
          if (workspace.localModelPreparation['error'] != null)
            Text(
              workspace.localModelPreparation['cancelled'] == true
                  ? '模型准备已取消，原设置保留。'
                  : '模型准备未完成，请检查网络和存储位置后重试。原设置保留。',
            ),
        ],
        if (_importingModel)
          const Padding(
            padding: EdgeInsets.only(top: 10),
            child: Text('正在导入并检查模型，请稍候。'),
          ),
        for (final path in _paths.entries)
          Padding(
            padding: const EdgeInsets.only(top: 10),
            child: Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: path.value,
                    enabled: !_savingSettings,
                    readOnly: true,
                    decoration: InputDecoration(
                      labelText: _pathNames[path.key],
                    ),
                  ),
                ),
                IconButton(
                  tooltip: '导入本地模型',
                  onPressed: !available || _importingModel
                      ? null
                      : () => showActionError(context, () async {
                          setState(() => _importingModel = true);
                          try {
                            final selected = switch (path.key) {
                              'local_whisper_model_path' =>
                                await pickPrivateModel(workspace!),
                              'local_alignment_model_path' =>
                                await pickPrivateAlignmentModel(workspace!),
                              'local_acoustic_model_path' =>
                                await pickPrivateAcousticModel(workspace!),
                              _ => throw StateError('Unknown model selection'),
                            };
                            if (mounted && selected != null) {
                              path.value.text = selected;
                            }
                          } finally {
                            if (mounted) {
                              setState(() => _importingModel = false);
                            }
                          }
                        }, failureMessage: '模型无法导入，请检查模型格式、文件完整性和可用存储空间。'),
                  icon: const Icon(Icons.folder_open),
                ),
                IconButton(
                  key: ValueKey('clear-model-${path.key}'),
                  tooltip: path.key == 'local_acoustic_model_path'
                      ? '不使用边界修整'
                      : '清空模型路径',
                  onPressed: _savingSettings || _importingModel
                      ? null
                      : () => setState(() {
                          path.value.clear();
                          _explicitClearedModelPaths.add(path.key);
                        }),
                  icon: const Icon(Icons.close),
                ),
              ],
            ),
          ),
        const SizedBox(height: 20),
        Align(
          alignment: Alignment.centerLeft,
          child: FilledButton(
            key: const ValueKey('save-settings'),
            onPressed:
                !available ||
                    !_secretsLoaded ||
                    workspace!.serviceSettingsLoading
                ? null
                : () => _saveSettings(workspace),
            child: Text(
              workspace?.serviceAvailabilityChecking == true
                  ? '正在检查服务…'
                  : _savingSettings
                  ? '正在保存…'
                  : '保存服务与模型设置',
            ),
          ),
        ),
        if (workspace?.serviceAvailabilityChecking == true)
          const Padding(
            padding: EdgeInsets.only(top: 10),
            child: Text(
              '设置已保存，正在检查服务可用性…',
              key: ValueKey('settings-services-checking'),
            ),
          ),
        if (workspace?.serviceAvailabilityNotice case final message?)
          Padding(
            padding: const EdgeInsets.only(top: 10),
            child: Text(
              message,
              key: const ValueKey('settings-services-check-notice'),
            ),
          ),
        for (final (index, result)
            in (workspace?.serviceAvailabilityResults ??
                    <Map<String, dynamic>>[])
                .indexed)
          Padding(
            key: ValueKey('settings-service-check-$index'),
            padding: const EdgeInsets.only(top: 10),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  result['domain'] == 'configuration'
                      ? '用途配置'
                      : '${result['domain'] == 'chat' ? '文字服务' : '语音服务'} · ${result['profile_id']} · ${result['model']}',
                ),
                Text(
                  '用途：${(result['uses'] as List? ?? []).map(_useLabel).toSet().join('、')}',
                ),
                Text(
                  '${switch (result['status']) {
                    'available' => '检查通过',
                    'failed' => '检查失败',
                    _ => '尚未验证',
                  }}：${workspace?.technicalDetails == false ? switch (result['status']) {
                          'available' => '配置服务已响应。',
                          'failed' => '服务验证失败，请检查设置后重试。',
                          _ => '服务尚未验证。',
                        } : result['message'] ?? ''}',
                  key: ValueKey('settings-service-check-status-$index'),
                  style: _serviceCheckStyle(result),
                ),
                if (workspace?.technicalDetails != false)
                  Text(
                    [
                      if (result['code'] case final String code) code,
                      if (result['http_status'] case final num status)
                        'HTTP $status',
                      if (result['provider_code'] case final String code) code,
                      if (result['request_id'] case final String id) '请求编号 $id',
                    ].join(' · '),
                    key: ValueKey('settings-service-check-details-$index'),
                    style: _serviceCheckStyle(result),
                  ),
              ],
            ),
          ),
        if (_saveNotice case final message?)
          Padding(
            padding: const EdgeInsets.only(top: 10),
            child: Semantics(
              liveRegion: true,
              child: Text(
                '上次保存结果：$message',
                key: const ValueKey('settings-save-result'),
              ),
            ),
          ),
        const Text(
          '红色表示该项检查失败或尚未验证，设置仍会保留。请按原因核对服务地址、模型 ID 和用途；其他已通过的服务可继续使用。独立核对须选择与文字处理不同的模型。',
        ),
        const SizedBox(height: 24),
        const Text('数据与隐私', style: TextStyle(fontSize: 17)),
        const Text('无账号、无云同步。导入文件、课程、听写和复习记录仅保存在这台设备。'),
        const SizedBox(height: 12),
        const Text('运行日志保存在本机，供排查问题；仅在你选择导出时保存到指定位置。'),
        Wrap(
          spacing: 12,
          runSpacing: 8,
          children: [
            OutlinedButton.icon(
              key: const ValueKey('view-runtime-log'),
              onPressed:
                  workspace?.runtimeLog.enabled == true && !_runtimeLogBusy
                  ? () => _openRuntimeLog(workspace!, export: false)
                  : null,
              icon: const Icon(Icons.article_outlined),
              label: const Text('查看运行日志'),
            ),
            OutlinedButton.icon(
              key: const ValueKey('export-runtime-log'),
              onPressed:
                  workspace?.runtimeLog.enabled == true && !_runtimeLogBusy
                  ? () => _openRuntimeLog(workspace!, export: true)
                  : null,
              icon: const Icon(Icons.download_outlined),
              label: const Text('导出运行日志'),
            ),
          ],
        ),
        if (_runtimeLogBusy) const Text('正在读取运行日志…'),
        if (_runtimeLogNotice case final message?)
          Text(message, key: const ValueKey('runtime-log-notice')),
      ],
    );
  }
}
