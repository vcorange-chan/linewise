import 'dart:async';
import 'dart:ui' show AppExitResponse, AppExitType;

import 'package:flutter/foundation.dart' show defaultTargetPlatform;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../bridge/commands.dart';
import '../bridge/bridge.dart';
import '../pages/courses_page.dart';
import '../pages/import_page.dart';
import '../pages/progress_page.dart';
import '../pages/recall_page.dart';
import '../pages/review_page.dart';
import '../pages/settings_page.dart';
import '../pages/study_page.dart';
import '../theme.dart';
import '../workspace/controller.dart';
import '../workspace/platform.dart';
import '../workspace/ui.dart';
import 'command_palette.dart';
import 'nav_model.dart';
import 'widgets.dart';

/// 壳骨架：左轨 + 面包屑顶栏 + 视图区 + 状态栏。
///
/// 导航红线 2：栈深 ≤ 2——一级页互为平级，跨页跳转（演示路径）只入
/// 一层；Android 返回键（PopScope）与 Esc 同效，至多一次回到上级。
class ShellPage extends StatefulWidget {
  const ShellPage({
    super.key,
    this.bridge,
    this.nav,
    this.workspace,
    this.workspaceFactory,
  });
  final BridgeController? bridge;
  final ShellNav? nav;
  final WorkspaceController? workspace;

  /// Factory-created workspaces have the same ownership as the default one.
  final Future<WorkspaceController> Function()? workspaceFactory;

  @override
  State<ShellPage> createState() => _ShellPageState();
}

class _ShellPageState extends State<ShellPage> with WidgetsBindingObserver {
  late final BridgeController _bridge;
  late final ShellNav _nav;
  bool _paletteOpen = false;
  WorkspaceController? _workspace;
  late final Future<WorkspaceController> _workspaceCreation;
  Future<AppExitResponse>? _exitFuture;
  bool _exitRequested = false;
  bool _exitFailed = false;

  @override
  void initState() {
    super.initState();
    _bridge = widget.bridge ?? BridgeController();
    _nav = widget.nav ?? ShellNav();
    _bridge.start();
    WidgetsBinding.instance.addObserver(this);
    FocusManager.instance.addListener(_focusChanged);
    _workspaceCreation = widget.workspace == null
        ? Future.sync(widget.workspaceFactory ?? createLocalWorkspace)
        : Future.value(widget.workspace!);
    _openWorkspace();
  }

  void _focusChanged() {
    if (mounted) setState(() {});
  }

  Future<void> _openWorkspace() async {
    try {
      final workspace = await _workspaceCreation;
      if (!mounted) {
        if (widget.workspace == null) {
          await workspace.close();
          workspace.dispose();
        }
        return;
      }
      setState(() => _workspace = workspace);
      if (_exitRequested) return;
      await workspace.start();
    } catch (_) {
      /* The shell remains browsable if native storage is unavailable. */
    }
  }

  @override
  Future<AppExitResponse> didRequestAppExit() {
    // Home/Back on Android retain the process-owned session and FGS lifetime.
    if (defaultTargetPlatform != TargetPlatform.windows) {
      return super.didRequestAppExit();
    }
    if (mounted) {
      setState(() {
        _exitRequested = true;
        _exitFailed = false;
      });
    } else {
      _exitRequested = true;
    }
    return _exitFuture ??= _closeForExit();
  }

  Future<AppExitResponse> _closeForExit() async {
    final WorkspaceController workspace;
    try {
      // The factory constructs an owner but does not open native storage. If
      // support-directory lookup itself fails there is no session to close.
      workspace = await _workspaceCreation;
    } catch (_) {
      return AppExitResponse.exit;
    }
    try {
      // Await only creation, not start()/configure which may wait on a running
      // worker's App lock. close() stops that worker before joining start().
      await workspace.close();
      return AppExitResponse.exit;
    } catch (_) {
      // WidgetsBinding catches observer exceptions and can then allow exit.
      // A cleanup failure must explicitly veto it here, not escape this method.
      _exitFuture = null;
      if (mounted) setState(() => _exitFailed = true);
      return AppExitResponse.cancel;
    }
  }

  Future<void> _retryExit() async {
    if (!_exitFailed) return;
    setState(() => _exitFailed = false);
    try {
      // Ask the platform to repeat its ordinary exit request. Every observer and
      // the workspace cleanup must still allow it; this is never a forced exit.
      final response = await ServicesBinding.instance.exitApplication(
        AppExitType.cancelable,
      );
      if (response == AppExitResponse.cancel && mounted) {
        setState(() => _exitFailed = true);
      }
    } catch (_) {
      if (mounted) setState(() => _exitFailed = true);
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.paused) {
      unawaited(_workspace?.pauseForLifecycle());
    }
  }

  @override
  void dispose() {
    if (widget.bridge == null) _bridge.dispose();
    if (widget.nav == null) _nav.dispose();
    if (widget.workspace == null) _workspace?.dispose();
    FocusManager.instance.removeListener(_focusChanged);
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge([_nav, _bridge]),
      builder: (context, _) => _buildFrame(),
    );
  }

  Widget _buildFrame() {
    // 快捷键：原 1–6 切页保留，7 打开课程；Esc 返回（与 Android 返回键同效，红线 2）、
    // ⌘K / Ctrl+K 命令面板。全部为导航转发，无业务。
    final bindings = <ShortcutActivator, VoidCallback>{
      const SingleActivator(LogicalKeyboardKey.digit1): () =>
          _nav.selectRoot(ShellPageId.import),
      const SingleActivator(LogicalKeyboardKey.digit2): () =>
          _nav.selectRoot(ShellPageId.progress),
      const SingleActivator(LogicalKeyboardKey.digit3): () =>
          _nav.selectRoot(ShellPageId.review),
      const SingleActivator(LogicalKeyboardKey.digit4): () =>
          _nav.selectRoot(ShellPageId.study),
      const SingleActivator(LogicalKeyboardKey.digit5): () =>
          _nav.selectRoot(ShellPageId.recall),
      const SingleActivator(LogicalKeyboardKey.digit6): () =>
          _nav.selectRoot(ShellPageId.settings),
      const SingleActivator(LogicalKeyboardKey.digit7): () =>
          _nav.selectRoot(ShellPageId.courses),
      const SingleActivator(LogicalKeyboardKey.escape): _handleBack,
      const SingleActivator(LogicalKeyboardKey.keyK, control: true): () =>
          setState(() => _paletteOpen = !_paletteOpen),
      const SingleActivator(LogicalKeyboardKey.keyK, meta: true): () =>
          setState(() => _paletteOpen = !_paletteOpen),
      if (_nav.current == ShellPageId.study &&
          !_paletteOpen &&
          defaultTargetPlatform == TargetPlatform.windows) ...{
        const SingleActivator(
          LogicalKeyboardKey.space,
          includeRepeats: false,
        ): () {
          final workspace = _workspace;
          if (workspace?.ready == true && workspace!.playback != null) {
            unawaited(
              workspace.run(
                () => workspace.playbackIntent({
                  (workspace.playback?['playing'] == true ? 'pause' : 'play'):
                      <String, dynamic>{},
                }),
              ),
            );
          }
        },
        const SingleActivator(LogicalKeyboardKey.arrowLeft): () {
          final workspace = _workspace;
          if (workspace?.ready == true &&
              workspace!.playback?['can_previous_sentence'] == true) {
            unawaited(
              workspace.run(
                () => workspace.playbackIntent({
                  'previous_sentence': <String, dynamic>{},
                }),
              ),
            );
          }
        },
        const SingleActivator(LogicalKeyboardKey.arrowRight): () {
          final workspace = _workspace;
          if (workspace?.ready == true &&
              workspace!.playback?['can_next_sentence'] == true) {
            unawaited(
              workspace.run(
                () => workspace.playbackIntent({
                  'next_sentence': <String, dynamic>{},
                }),
              ),
            );
          }
        },
      },
    };
    final focused = FocusManager.instance.primaryFocus?.context;
    if (focused?.widget is EditableText ||
        focused?.findAncestorWidgetOfExactType<EditableText>() != null) {
      bindings.removeWhere(
        (key, _) =>
            key is SingleActivator &&
            {
              LogicalKeyboardKey.digit1,
              LogicalKeyboardKey.digit2,
              LogicalKeyboardKey.digit3,
              LogicalKeyboardKey.digit4,
              LogicalKeyboardKey.digit5,
              LogicalKeyboardKey.digit6,
              LogicalKeyboardKey.digit7,
              LogicalKeyboardKey.arrowLeft,
              LogicalKeyboardKey.arrowRight,
              LogicalKeyboardKey.space,
            }.contains(key.trigger),
      );
    }

    return PopScope(
      canPop: !_paletteOpen && _nav.depth == 1,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) _handleBack();
      },
      child: CallbackShortcuts(
        bindings: _exitRequested ? const {} : bindings,
        child: Focus(
          autofocus: true,
          child: Scaffold(
            body: SafeArea(
              child: Stack(
                children: [
                  ExcludeFocus(
                    excluding: _exitRequested,
                    child: Row(
                      children: [
                        _Rail(
                          nav: _nav,
                          onPalette: () => setState(() => _paletteOpen = true),
                        ),
                        const VerticalDivider(
                          width: 1,
                          thickness: 1,
                          color: ShellColors.line,
                        ),
                        Expanded(
                          child: Column(
                            children: [
                              _TopBar(
                                bridge: _bridge,
                                nav: _nav,
                                onPalette: () =>
                                    setState(() => _paletteOpen = true),
                              ),
                              if (_bridge.engine == EngineStatus.degraded)
                                _DegradedBanner(notice: _bridge.degradeNotice),
                              Expanded(
                                child: WorkspaceScope(
                                  notifier: _workspace,
                                  child: _buildPage(),
                                ),
                              ),
                              _StatusBar(nav: _nav),
                            ],
                          ),
                        ),
                      ],
                    ),
                  ),
                  if (_paletteOpen && !_exitRequested)
                    CommandPalette(
                      nav: _nav,
                      onClose: () => setState(() => _paletteOpen = false),
                    ),
                  if (_exitRequested)
                    ListenableBuilder(
                      listenable: _workspace ?? _nav,
                      builder: (context, _) => Positioned.fill(
                        child: Stack(
                          children: [
                            const ModalBarrier(
                              dismissible: false,
                              color: Color(0xB3000000),
                            ),
                            Center(
                              child: SingleChildScrollView(
                                padding: const EdgeInsets.all(24),
                                child: ConstrainedBox(
                                  constraints: const BoxConstraints(
                                    maxWidth: 440,
                                  ),
                                  child: Card(
                                    child: Padding(
                                      padding: const EdgeInsets.all(24),
                                      child: Column(
                                        key: const ValueKey(
                                          'workspace-close-status',
                                        ),
                                        mainAxisSize: MainAxisSize.min,
                                        crossAxisAlignment:
                                            CrossAxisAlignment.start,
                                        children: [
                                          Text(
                                            _exitFailed ? '关闭尚未完成' : '正在关闭',
                                            style: Theme.of(context)
                                                .textTheme
                                                .titleLarge,
                                          ),
                                          const SizedBox(height: 16),
                                          if (!_exitFailed) ...[
                                            const LinearProgressIndicator(),
                                            const SizedBox(height: 16),
                                          ],
                                          Text(
                                            _workspace?.notice ??
                                                '正在保存并关闭，请稍候。',
                                          ),
                                          if (_exitFailed) ...[
                                            const SizedBox(height: 16),
                                            FilledButton(
                                              key: const ValueKey(
                                                'retry-workspace-close',
                                              ),
                                              onPressed: () =>
                                                  unawaited(_retryExit()),
                                              child: const Text('重试关闭'),
                                            ),
                                          ],
                                        ],
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  void _handleBack() {
    if (_paletteOpen) {
      setState(() => _paletteOpen = false);
    } else {
      _nav.pop();
    }
  }

  // Every page consumes the same WorkspaceScope; navigation stays in the shell.
  Widget _buildPage() => switch (_nav.current) {
    ShellPageId.import => ImportPage(nav: _nav),
    ShellPageId.courses => CoursesPage(nav: _nav),
    ShellPageId.progress => ProgressPage(bridge: _bridge, nav: _nav),
    ShellPageId.review => ReviewPage(
      nav: _nav,
      focusMaterialId: _nav.reviewMaterialId,
      focusSentenceId: _nav.reviewSentenceId,
    ),
    ShellPageId.study => StudyPage(nav: _nav),
    ShellPageId.recall => RecallPage(nav: _nav),
    ShellPageId.settings => const SettingsPage(),
  };
}

/// 左轨：图标 + 页名 + 数字键位。
class _Rail extends StatelessWidget {
  const _Rail({required this.nav, required this.onPalette});

  final ShellNav nav;
  final VoidCallback onPalette;

  @override
  Widget build(BuildContext context) {
    return Container(
      width: 56,
      color: ShellColors.bg1,
      child: LayoutBuilder(
        builder: (context, constraints) => SingleChildScrollView(
          child: SizedBox(
            height: constraints.maxHeight < 112 + ShellPageId.values.length * 48
                ? (112 + ShellPageId.values.length * 48).toDouble()
                : constraints.maxHeight,
            child: Column(
              children: [
                const SizedBox(height: 10),
                Container(
                  width: 34,
                  height: 34,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    color: ShellColors.bg3,
                    borderRadius: BorderRadius.circular(8),
                    border: Border.all(color: ShellColors.line2),
                  ),
                  child: const Text(
                    '逐',
                    style: TextStyle(
                      fontFamily: 'Consolas',
                      fontSize: 14,
                      fontWeight: FontWeight.w800,
                      color: ShellColors.accent,
                    ),
                  ),
                ),
                const SizedBox(height: 12),
                for (final page in ShellPageId.values)
                  _RailButton(
                    page: page,
                    selected: nav.current == page,
                    onTap: () => nav.selectRoot(page),
                  ),
                const Spacer(),
                _RailButton(
                  glyph: '⌘',
                  label: '命令',
                  hint: 'K',
                  selected: false,
                  onTap: onPalette,
                ),
                const SizedBox(height: 8),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _RailButton extends StatelessWidget {
  const _RailButton({
    required this.selected,
    required this.onTap,
    this.page,
    this.glyph,
    this.label,
    this.hint,
  }) : assert(page != null || (glyph != null && label != null && hint != null));

  final ShellPageId? page;
  final String? glyph;
  final String? label;
  final String? hint;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final color = selected ? ShellColors.accent : ShellColors.fg2;
    return SizedBox(
      width: 48,
      height: 48,
      child: Stack(
        children: [
          Positioned.fill(
            child: InkWell(
              onTap: onTap,
              borderRadius: BorderRadius.circular(6),
              child: Column(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  Text(
                    page?.glyph ?? glyph!,
                    style: TextStyle(
                      fontFamily: 'Consolas',
                      fontSize: 16,
                      height: 1.1,
                      color: color,
                    ),
                  ),
                  const SizedBox(height: 3),
                  Text(
                    page?.label ?? label!,
                    style: TextStyle(fontSize: 10, color: color),
                  ),
                ],
              ),
            ),
          ),
          Positioned(
            top: 4,
            right: 6,
            child: Text(page?.hint ?? hint!, style: mono(9)),
          ),
          if (selected)
            Positioned(
              left: 0,
              top: 12,
              bottom: 12,
              child: Container(width: 2, color: ShellColors.accent),
            ),
        ],
      ),
    );
  }
}

/// 顶栏：面包屑 + 引擎状态 + 命令入口。
class _TopBar extends StatelessWidget {
  const _TopBar({
    required this.bridge,
    required this.nav,
    required this.onPalette,
  });

  final BridgeController bridge;
  final ShellNav nav;
  final VoidCallback onPalette;

  @override
  Widget build(BuildContext context) {
    final (dot, label, color) = switch (bridge.engine) {
      EngineStatus.connecting => ('○', '连接中…', ShellColors.fg2),
      // serverVersion（crate 版本串）不进 UI——红线 3 禁技术术语，
      // 字段保留供未来诊断面。
      EngineStatus.ready => ('●', '已就绪', ShellColors.ok),
      EngineStatus.degraded => ('●', '未就绪 · 仅浏览', ShellColors.warn),
    };
    return Container(
      height: 40,
      padding: const EdgeInsets.symmetric(horizontal: 14),
      decoration: const BoxDecoration(
        color: ShellColors.bg1,
        border: Border(bottom: BorderSide(color: ShellColors.line)),
      ),
      child: Row(
        children: [
          Expanded(
            child: Text.rich(
              TextSpan(
                text: '逐句',
                style: const TextStyle(fontSize: 12, color: ShellColors.fg2),
                children: [
                  const TextSpan(text: '  /  '),
                  TextSpan(
                    text: nav.current.label,
                    style: const TextStyle(
                      fontSize: 12,
                      fontWeight: FontWeight.w600,
                      color: ShellColors.fg,
                    ),
                  ),
                  if (nav.isPushed)
                    TextSpan(
                      text: '  ·  来自${nav.root.label}',
                      style: mono(11.5, ShellColors.fg2),
                    ),
                ],
              ),
            ),
          ),
          AppChip(
            '$dot $label',
            color: color,
            onTap: bridge.engine == EngineStatus.ready
                ? () async {
                    // 命令通道探针：点按发送一次探针命令（壳只转发）。
                    try {
                      await bridge.commands.send(const PingCommand());
                      if (context.mounted) {
                        ScaffoldMessenger.of(
                          context,
                        ).showSnackBar(const SnackBar(content: Text('连接正常')));
                      }
                    } catch (_) {}
                  }
                : null,
          ),
          const SizedBox(width: 8),
          if (MediaQuery.sizeOf(context).width >= 620)
            AppChip('⌘K 命令', onTap: onPalette),
        ],
      ),
    );
  }
}

/// 握手失败降级条（Q9：降级不阻塞浏览）。
class _DegradedBanner extends StatelessWidget {
  const _DegradedBanner({required this.notice});

  final String notice;

  @override
  Widget build(BuildContext context) {
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 6),
      decoration: const BoxDecoration(
        color: Color(0xFF2A230F),
        border: Border(bottom: BorderSide(color: Color(0xFF5A4A1F))),
      ),
      child: Text(
        notice,
        style: const TextStyle(fontSize: 12, color: ShellColors.warn),
      ),
    );
  }
}

/// 底部状态栏：当前页 | 隐私三则。
class _StatusBar extends StatelessWidget {
  const _StatusBar({required this.nav});

  final ShellNav nav;

  @override
  Widget build(BuildContext context) {
    return Container(
      height: 24,
      padding: const EdgeInsets.symmetric(horizontal: 12),
      decoration: const BoxDecoration(
        color: ShellColors.bg1,
        border: Border(top: BorderSide(color: ShellColors.line)),
      ),
      child: Row(
        children: [
          Text(nav.current.label, style: mono(11)),
          const Spacer(),
          Flexible(
            child: Text(
              MediaQuery.sizeOf(context).width < 520
                  ? '数据仅存本机'
                  : '数据仅存本机 · 无需账号 · 视频不出设备',
              style: mono(11),
              overflow: TextOverflow.ellipsis,
            ),
          ),
        ],
      ),
    );
  }
}
