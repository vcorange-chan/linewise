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
  }) : endpoint = TextEditingController(text: endpoint),
       model = TextEditingController(text: model),
       key = TextEditingController(text: key);
  final String id;
  final String credential;
  final TextEditingController endpoint;
  final TextEditingController model;
  final TextEditingController key;
  bool keyEdited = false;
  void dispose() {
    endpoint.dispose();
    model.dispose();
    key.dispose();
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
  final _profiles = <_Profile>[];
  final _routes = <String, String?>{};
  final _paths = <String, TextEditingController>{};
  final _retention = TextEditingController();
  final _newPerDay = TextEditingController();
  final _reviewPerDay = TextEditingController();
  static const _operations = {
    'group_fragments': '整理句子',
    'rewrite_sentence': '文稿整理',
    'verify_equivalence': '独立核对',
    'translate': '翻译',
  };
  static const _pathNames = {
    'ffmpeg_path': 'FFmpeg 程序',
    'ffprobe_path': 'FFprobe 程序',
    'whisper_executable': 'Whisper 程序',
    'whisper_model_dir': 'Whisper 模型目录',
    'whisper_model': 'Whisper 模型名称',
    'android_whisper_model_path': 'Android Whisper 模型文件',
    'alignment_python': '英文文稿对齐 Python 程序',
    'alignment_model_path': '英文 CTC 模型文件',
    'android_alignment_model_path': 'Android 英文文稿对齐模型（OMP 格式）',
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
    for (final value in workspace.serviceConfig['profiles'] as List? ?? []) {
      _profiles.add(
        _Profile(
          value['id'] as String,
          value['credential_ref'] as String,
          endpoint: value['endpoint'] as String,
          model: value['model'] as String,
        ),
      );
    }
    for (final operation in _operations.keys) {
      _routes[operation] =
          (workspace.serviceConfig['routes'] as Map?)?[operation] as String?;
    }
    for (final path in _pathNames.keys) {
      _paths[path] = TextEditingController(
        text: workspace.preferences[path] as String? ?? '',
      );
    }
    Future<void>(() => _loadSecrets(workspace));
  }

  Future<void> _loadSecrets(WorkspaceController workspace) {
    return _secretsRead ??= _readSecrets(workspace);
  }

  Future<void> _readSecrets(WorkspaceController workspace) async {
    final profiles = List<_Profile>.of(_profiles);
    try {
      final secrets = await workspace.loadSecrets?.call() ?? {};
      if (!mounted) return;
      for (final profile in profiles) {
        if (_profiles.contains(profile) && !profile.keyEdited) {
          profile.key.text = secrets[profile.credential] ?? '';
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
              'timeout_ms': 120000,
            },
        ],
        'routes': _routes,
      },
      {
        for (final profile in _profiles)
          profile.credential: profile.key.text.trim(),
      },
      {for (final path in _paths.entries) path.key: path.value.text.trim()},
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

  @override
  void dispose() {
    _retention.dispose();
    _newPerDay.dispose();
    _reviewPerDay.dispose();
    for (final profile in _profiles) {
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
        const Text('服务配置', style: TextStyle(fontSize: 17)),
        const Text('使用你自己的兼容服务和密钥。密钥保存在系统安全存储，视频不会发往这些服务。'),
        const Text('服务、用途和本地工具填写后，请点击下方“保存服务与工具设置”；看到保存成功提示后再关闭应用。'),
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
                                profile.dispose();
                              }),
                        icon: const Icon(Icons.delete_outline),
                      ),
                    ],
                  ),
                  TextField(
                    controller: profile.endpoint,
                    enabled: !_savingSettings,
                    decoration: const InputDecoration(
                      labelText: '完整 chat/completions 地址',
                    ),
                  ),
                  TextField(
                    controller: profile.model,
                    enabled: !_savingSettings,
                    decoration: const InputDecoration(labelText: '模型名称'),
                  ),
                  TextField(
                    key: ValueKey('api-key-${profile.id}'),
                    controller: profile.key,
                    enabled: !_savingSettings,
                    onChanged: (_) => profile.keyEdited = true,
                    obscureText: true,
                    enableSuggestions: false,
                    autocorrect: false,
                    decoration: const InputDecoration(labelText: 'API 密钥'),
                  ),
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
                    _profiles.add(_Profile(id, id));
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
        const Text('独立核对请选择与文稿整理不同的模型。'),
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
        const Text('本地工具', style: TextStyle(fontSize: 17)),
        Text(
          Platform.isAndroid
              ? '音视频处理由 App 提供，无需另装 FFmpeg、FFprobe 或 Python。先导入本地 Whisper 模型用于语音识别；启动不会下载或加载模型。'
              : '仅在处理时使用已安装的工具；启动不会下载或加载模型。英文 TXT 可先选择音频再导入进行本地对齐；没有配置或对齐失败时保存为阅读稿。',
        ),
        if (Platform.isAndroid)
          const Text(
            'Whisper 模型用于无字幕识别；英文对齐模型用于给已有文稿添加时间。两种模型分别导入，对齐模型须兼容 OMP 格式。',
          ),
        if (_importingModel)
          const Padding(
            padding: EdgeInsets.only(top: 10),
            child: Text('正在导入并检查模型，请稍候。'),
          ),
        for (final path in _paths.entries.where(
          (entry) => entry.key.startsWith('android_') == Platform.isAndroid,
        ))
          Padding(
            padding: const EdgeInsets.only(top: 10),
            child: Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: path.value,
                    enabled: !_savingSettings,
                    decoration: InputDecoration(
                      labelText: _pathNames[path.key],
                    ),
                  ),
                ),
                if (path.key.endsWith('_path') ||
                    path.key == 'whisper_executable' ||
                    path.key == 'alignment_python')
                  IconButton(
                    tooltip:
                        path.key == 'android_whisper_model_path' ||
                            path.key == 'android_alignment_model_path'
                        ? '导入本地模型'
                        : path.key == 'alignment_model_path'
                        ? '选择模型文件'
                        : '选择程序',
                    onPressed: !available
                        ? null
                        : () => showActionError(
                            context,
                            () async {
                              setState(() => _importingModel = true);
                              try {
                                final selected = switch (path.key) {
                                  'android_whisper_model_path' =>
                                    await pickPrivateModel(workspace!),
                                  'android_alignment_model_path' =>
                                    await pickPrivateAlignmentModel(workspace!),
                                  _ => await pickExecutable(),
                                };
                                if (mounted && selected != null) {
                                  path.value.text = selected;
                                }
                              } finally {
                                if (mounted) {
                                  setState(() => _importingModel = false);
                                }
                              }
                            },
                            failureMessage:
                                path.key == 'android_whisper_model_path' ||
                                    path.key == 'android_alignment_model_path'
                                ? '模型无法导入，请检查模型格式、文件完整性和可用存储空间。'
                                : '文件无法读取或保存，请重新选择。',
                          ),
                    icon: const Icon(Icons.folder_open),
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
            child: Text(_savingSettings ? '正在保存…' : '保存服务与工具设置'),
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
        const Text('保存失败时请检查服务地址、模型名称和用途配置；独立核对须选择与文稿整理不同的模型。'),
        const SizedBox(height: 24),
        const Text('数据与隐私', style: TextStyle(fontSize: 17)),
        const Text('无账号、无云同步。导入文件、课程、听写和复习记录仅保存在这台设备。'),
      ],
    );
  }
}
