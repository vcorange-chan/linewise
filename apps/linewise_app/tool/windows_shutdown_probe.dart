// Standalone Windows ownership probe. No Rust, database, settings, or services.
// One binary: --mode=none|audio|video|video_detach --root=<fresh absolute path>
// Audio additionally needs --wav=<absolute path>; video needs --mp4=<path>.
// Optional --exit=window waits for an ordinary title-bar close; default application.
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' show AppExitResponse, AppExitType;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:media_kit/media_kit.dart';
import 'package:media_kit_video/media_kit_video.dart';

Future<void> main(List<String> arguments) async {
  WidgetsFlutterBinding.ensureInitialized();
  if (!Platform.isWindows) throw StateError('Windows diagnostic only');
  final options = <String, String>{};
  for (final argument in arguments) {
    final separator = argument.indexOf('=');
    if (!argument.startsWith('--') || separator < 3) {
      throw ArgumentError('Expected --name=value: $argument');
    }
    final name = argument.substring(2, separator);
    if (!{'mode', 'root', 'wav', 'mp4', 'exit'}.contains(name) ||
        options.containsKey(name)) {
      throw ArgumentError('Unknown or repeated argument: $name');
    }
    options[name] = argument.substring(separator + 1);
  }
  final mode = options['mode'];
  if (!{'none', 'audio', 'video', 'video_detach'}.contains(mode)) {
    throw ArgumentError(
      'Explicit --mode=none|audio|video|video_detach required',
    );
  }
  final exitMode = options['exit'] ?? 'application';
  if (!{'window', 'application'}.contains(exitMode)) {
    throw ArgumentError('--exit must be window or application');
  }
  final rootPath = options['root'];
  if (rootPath == null || !_absolute(rootPath)) {
    throw ArgumentError('Explicit fresh absolute --root required');
  }
  final root = Directory(rootPath);
  if (await FileSystemEntity.type(root.path) != FileSystemEntityType.notFound) {
    throw StateError('Probe root must not already exist: ${root.path}');
  }
  final input = mode == 'none'
      ? null
      : options[mode == 'audio' ? 'wav' : 'mp4'];
  if (mode != 'none' &&
      (input == null || !_absolute(input) || !await File(input).exists())) {
    throw ArgumentError('Mode $mode needs an existing absolute input path');
  }
  await root.create(recursive: true);
  final journal = _Journal(File('${root.path}/shutdown-receipts.jsonl'), mode!);
  await journal.add('started', {
    'arguments': arguments,
    'root': root.absolute.path,
    'input': input,
    'scope': 'Native player ownership only; host proves PID exit and exit code',
  });
  if (mode != 'none') MediaKit.ensureInitialized();
  runApp(
    MaterialApp(
      title: 'OMP Windows shutdown probe - $mode',
      debugShowCheckedModeBanner: false,
      theme: ThemeData.dark(),
      home: _Probe(
        mode: mode,
        input: input,
        journal: journal,
        exitMode: exitMode,
      ),
    ),
  );
}

bool _absolute(String path) =>
    RegExp(r'^[a-zA-Z]:[\\/]').hasMatch(path) || path.startsWith(r'\\');

class _Journal {
  _Journal(this.file, this.mode);
  final File file;
  final String mode;
  final Stopwatch clock = Stopwatch()..start();
  Future<void> _tail = Future<void>.value();

  Future<void> add(String event, [Map<String, Object?> details = const {}]) {
    final row = {
      'utc': DateTime.now().toUtc().toIso8601String(),
      'elapsed_us': clock.elapsedMicroseconds,
      'pid': pid,
      'mode': mode,
      'event': event,
      ...details,
    };
    return _tail = _tail.then((_) async {
      await file.writeAsString(
        '${jsonEncode(row)}\n',
        mode: FileMode.append,
        flush: true,
      );
    });
  }
}

class _Probe extends StatefulWidget {
  const _Probe({
    required this.mode,
    required this.input,
    required this.journal,
    required this.exitMode,
  });
  final String mode;
  final String exitMode;
  final String? input;
  final _Journal journal;

  @override
  State<_Probe> createState() => _ProbeState();
}

class _ProbeState extends State<_Probe> with WidgetsBindingObserver {
  Player? _player;
  VideoController? _video;
  StreamSubscription<String>? _errors;
  bool _showVideo = true;
  String _status = 'Preparing isolated probe';
  Future<void>? _closing;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    if (widget.mode != 'none') {
      _player = Player(configuration: const PlayerConfiguration(muted: true));
      // In audio mode no VideoController is ever constructed.
      if (widget.mode == 'video' || widget.mode == 'video_detach') {
        _video = VideoController(_player!);
      }
      _errors = _player!.stream.error.listen((message) {
        unawaited(widget.journal.add('player_error', {'message': message}));
      });
    }
    WidgetsBinding.instance.addPostFrameCallback((_) => unawaited(_run()));
  }

  Future<void> _frame() async {
    WidgetsBinding.instance.scheduleFrame();
    await WidgetsBinding.instance.endOfFrame;
  }

  void _display(String status) {
    if (mounted) setState(() => _status = status);
  }

  Future<Map<String, Object?>> _properties() async {
    final platform = _player?.platform;
    if (platform is! NativePlayer) {
      return {'native_player': false};
    }
    final properties = <String, Object?>{'native_player': true};
    for (final name in [
      'path',
      'pause',
      'volume',
      'mute',
      'time-pos',
      'audio-pts',
      'vid',
      'video-codec',
      'width',
      'height',
      'eof-reached',
    ]) {
      try {
        properties[name] = await platform.getProperty(name);
      } catch (error) {
        properties[name] = {'read_error': '$error'};
      }
    }
    return properties;
  }

  Future<void> _run() async {
    try {
      await _frame();
      await widget.journal.add('window_frame_ready', {
        'video_controller_created': _video != null,
      });
      final player = _player;
      if (player != null) {
        await widget.journal.add('player_open_begin');
        await player.open(Media(widget.input!), play: false);
        await widget.journal.add('player_open_complete', await _properties());
        _display('Muted playback: ${widget.mode}');
        // Observe real clock movement rather than treating a play reply as audio.
        final advanced = player.stream.position
            .firstWhere(
              (position) => position >= const Duration(milliseconds: 350),
            )
            .timeout(const Duration(seconds: 15));
        await player.play();
        final position = await advanced;
        if (_video != null) {
          await _video!.waitUntilFirstFrameRendered.timeout(
            const Duration(seconds: 15),
          );
          await widget.journal.add('video_first_frame_rendered', {
            'texture_id': _video!.id.value,
            'rect': '${_video!.rect.value}',
          });
        }
        await widget.journal.add('playback_clock_advanced', {
          'position_us': position.inMicroseconds,
          ...await _properties(),
        });
        await player.pause();
        await widget.journal.add('player_pause_complete', await _properties());
      }
      await _close();
      if (widget.exitMode == 'window') {
        await widget.journal.add('waiting_for_window_close');
        _display('Player released. Waiting for ordinary title-bar X close.');
        return;
      }
      await widget.journal.add('normal_exit_requested', {
        'type': 'cancelable',
        'authority': 'Host must inspect actual bound PID and OS exit code',
      });
      final response = await ServicesBinding.instance.exitApplication(
        AppExitType.cancelable,
      );
      await widget.journal.add('exit_application_response', {
        'response': response.name,
        'scope': 'Diagnostic only; not proof of OS exit',
      });
    } catch (error, stack) {
      await widget.journal.add('probe_failed', {
        'error': '$error',
        'stack': '$stack',
      });
      _display('Probe failed: $error. Receipts preserved; close normally.');
    }
  }

  Future<void> _close() => _closing ??= _closeOnce();

  Future<void> _closeOnce() async {
    _display('Releasing player before normal exit');
    await widget.journal.add('close_begin');
    final player = _player;
    if (player != null) {
      await widget.journal.add('before_player_dispose', await _properties());
      if (widget.mode == 'video_detach') {
        await widget.journal.add('video_detach_begin');
        setState(() => _showVideo = false);
        await _frame();
        await widget.journal.add('video_detach_frame_complete', {
          'video_widget_attached': _showVideo,
          'texture_id': _video?.id.value,
        });
      }
      await _errors?.cancel();
      await widget.journal.add('player_dispose_begin');
      await player.dispose();
      await widget.journal.add('player_dispose_complete', {
        'authority':
            'Player.dispose Future only; native internals may outlive it',
      });
    }
    await widget.journal.add('close_complete');
    _display('Player released; requesting normal application exit');
  }

  @override
  Future<AppExitResponse> didRequestAppExit() async {
    await widget.journal.add('app_exit_callback_begin');
    try {
      await _close();
      await widget.journal.add('app_exit_callback_allow');
      return AppExitResponse.exit;
    } catch (error, stack) {
      await widget.journal.add('app_exit_callback_cancel', {
        'error': '$error',
        'stack': '$stack',
      });
      _display('Player disposal failed: $error');
      return AppExitResponse.cancel;
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: Text('Isolated shutdown probe: ${widget.mode}')),
    body: Column(
      children: [
        Padding(
          padding: const EdgeInsets.all(16),
          child: SelectableText(
            'PID $pid\n$_status\n${widget.journal.file.path}',
          ),
        ),
        Expanded(
          child: _video != null && _showVideo
              ? Video(
                  controller: _video!,
                  controls: NoVideoControls,
                  wakelock: false,
                )
              : const Center(child: Text('No video widget attached')),
        ),
      ],
    ),
  );
}
