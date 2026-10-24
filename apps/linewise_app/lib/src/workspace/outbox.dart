import 'dart:convert';
import 'dart:io';

/// Immutable, flushed before dispatch. A failed call retains its original UUID
/// and timestamp across process restarts; credentials never enter this journal.
enum WriteReceiptKind { businessResult, queueAdmission }

class PendingWrite {
  const PendingWrite(
    this.id,
    this.route,
    this.payload,
    this.createdAt, {
    this.receiptKind = WriteReceiptKind.businessResult,
    this.displayName,
    this.defaultDisplayName,
  }) : assert(displayName == null || defaultDisplayName == null);
  final String id;
  final String route;
  final Map<String, dynamic> payload;
  final int createdAt;
  final WriteReceiptKind receiptKind;

  /// Admission metadata, never part of the shared processing command.
  final String? displayName;

  /// Original picker name, allocated uniquely by shared Rust at admission.
  final String? defaultDisplayName;

  Map<String, dynamic> toJson() => {
    'id': id,
    'route': route,
    'payload': payload,
    'created_at': createdAt,
    'receipt_kind': receiptKind.name,
    if (displayName != null) 'display_name': displayName,
    if (defaultDisplayName != null) 'default_display_name': defaultDisplayName,
  };
  factory PendingWrite.fromJson(Map<String, dynamic> value) {
    final displayName = value['display_name'] as String?;
    final defaultDisplayName = value['default_display_name'] as String?;
    _checkDisplayNames(displayName, defaultDisplayName);
    return PendingWrite(
      value['id'] as String,
      value['route'] as String,
      Map<String, dynamic>.from(value['payload'] as Map),
      value['created_at'] as int,
      receiptKind: value['receipt_kind'] == null
          ? WriteReceiptKind.businessResult
          : WriteReceiptKind.values.byName(value['receipt_kind'] as String),
      displayName: displayName,
      defaultDisplayName: defaultDisplayName,
    );
  }
}

void _checkDisplayNames(String? displayName, String? defaultDisplayName) {
  if (displayName != null && defaultDisplayName != null) {
    throw const FormatException(
      'Explicit and default names are mutually exclusive',
    );
  }
}

class CompletedWrite {
  CompletedWrite(this.request, this.result);
  final PendingWrite request;
  final dynamic result;
  bool receiptPersisted = false;
  bool cleanupPending = true;
}

class OutboxCleanupPending implements Exception {
  const OutboxCleanupPending(this.completion);
  final CompletedWrite completion;
}

class OutboxReceiptNotSaved implements Exception {
  const OutboxReceiptNotSaved(this.completion);
  final CompletedWrite completion;
}

class _OutboxState {
  Future<void> io = Future.value();
  final Map<String, CompletedWrite> known = {};
  final Set<String> deleted = {};
  final Set<String> deletionCleanupPending = {};
}

class RequestOutbox {
  RequestOutbox(this.directory, {required this.newId, this.deleteIntent});
  final Directory directory;
  final String Function() newId;

  /// Injectable filesystem boundary; never invokes or retries business work.
  final Future<void> Function(File file)? deleteIntent;
  static final Map<String, WeakReference<_OutboxState>> _directories = {};
  static _OutboxState _stateFor(Directory directory) {
    _directories.removeWhere((_, value) => value.target == null);
    final key = Platform.isWindows
        ? directory.absolute.uri.normalizePath().toString().toLowerCase()
        : directory.absolute.uri.normalizePath().toString();
    final existing = _directories[key]?.target;
    if (existing != null) return existing;
    final state = _OutboxState();
    _directories[key] = WeakReference(state);
    return state;
  }

  late final _OutboxState _state = _stateFor(directory);
  Map<String, CompletedWrite> get _known => _state.known;
  static final _taskUuid = RegExp(
    r'^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-7[0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$',
  );

  static bool _validTaskId(String value) =>
      _taskUuid.matchAsPrefix(value)?.end == value.length;

  static String _taskKey(String value) =>
      Platform.isWindows ? value.toLowerCase() : value;

  File _deletionMarker(String id) => File('${directory.path}/$id.deleted');

  /// Called only after the shared queue confirms deletion. This journal fence
  /// carries no input/result; late completion must never recreate a receipt.
  /// False means local cleanup remains pending, not that task deletion failed.
  Future<bool> forgetTask(String requestId) {
    if (!_validTaskId(requestId)) {
      return Future.error(
        ArgumentError.value(requestId, 'requestId', 'UUID v7 required'),
      );
    }
    return _serial(() async {
      final key = _taskKey(requestId);
      _state.deleted.add(key);
      _known.removeWhere((id, _) => _taskKey(id) == key);
      try {
        await directory.create(recursive: true);
        await _deletionMarker(requestId).writeAsString(
          jsonEncode({'version': 1, 'request_id': requestId}),
          flush: true,
        );
      } catch (_) {
        return false;
      }
      _state.deletionCleanupPending.add(requestId);
      return _cleanDeletedTask(requestId);
    });
  }

  /// Existing durable fences only. Reading this list never cleans files,
  /// creates a directory or exposes the deleted command's body or result.
  Future<List<String>> deletedTaskIds() => _serial(() async {
    if (!await directory.exists()) return <String>[];
    final ids = <String>{};
    await for (final entity in directory.list(followLinks: false)) {
      if (entity is! File) continue;
      final name = entity.uri.pathSegments.last;
      if (!name.endsWith('.deleted')) continue;
      final id = name.substring(0, name.length - '.deleted'.length);
      if (_validTaskId(id)) ids.add(_taskKey(id));
    }
    return ids.toList()..sort();
  });

  Future<bool> _cleanDeletedTask(String id) async {
    var clean = true;
    for (final suffix in const [
      '.json',
      '.ack',
      '.tmp',
      '.ack.tmp',
      '.admission',
    ]) {
      final file = File('${directory.path}/$id$suffix');
      try {
        final type = await FileSystemEntity.type(file.path, followLinks: false);
        if (type == FileSystemEntityType.notFound) continue;
        if (type != FileSystemEntityType.file) {
          clean = false;
          continue;
        }
        if (deleteIntent case final remove?) {
          await remove(file);
        } else {
          await file.delete();
        }
        if (await FileSystemEntity.type(file.path, followLinks: false) !=
            FileSystemEntityType.notFound) {
          clean = false;
        }
      } catch (_) {
        clean = false;
      }
    }
    if (clean) _state.deletionCleanupPending.remove(id);
    return clean;
  }

  Future<void> _loadDeletedTasks() async {
    await for (final entity in directory.list(followLinks: false)) {
      if (entity is! File) continue;
      final name = entity.uri.pathSegments.last;
      if (!name.endsWith('.deleted')) continue;
      final id = name.substring(0, name.length - '.deleted'.length);
      if (!_validTaskId(id)) continue;
      // The exact marker filename is itself the durable fence. Even a flush
      // interrupted inside its tiny JSON must not resurrect the old request.
      final key = _taskKey(id);
      if (_state.deleted.add(key)) {
        _state.deletionCleanupPending.add(id);
      }
      _known.removeWhere((id, _) => _taskKey(id) == key);
    }
    for (final id in _state.deletionCleanupPending.toList()) {
      await _cleanDeletedTask(id);
    }
  }

  bool _deletedFile(File file, String suffix) {
    final name = file.uri.pathSegments.last;
    final id = name.substring(0, name.length - suffix.length);
    return _state.deleted.contains(_taskKey(id));
  }

  Future<T> _serial<T>(Future<T> Function() action) {
    final result = _state.io.then((_) => action());
    _state.io = result.then<void>((_) {}, onError: (Object _, StackTrace _) {});
    return result;
  }

  File _intent(PendingWrite request) =>
      File('${directory.path}/${request.id}.json');
  File _receipt(PendingWrite request) =>
      File('${directory.path}/${request.id}.ack');

  bool _same(PendingWrite left, PendingWrite right) =>
      jsonEncode(left.toJson()) == jsonEncode(right.toJson());

  Future<void> _loadReceipts() async {
    await directory.create(recursive: true);
    await _loadDeletedTasks();
    await for (final file in directory.list()) {
      if (file is! File || !file.path.endsWith('.ack')) continue;
      if (_deletedFile(file, '.ack')) continue;
      final value = jsonDecode(await file.readAsString()) as Map;
      final request = PendingWrite.fromJson(
        Map<String, dynamic>.from(value['request'] as Map),
      );
      if (value['version'] != 1 ||
          file.uri.pathSegments.last != '${request.id}.ack') {
        throw const FormatException('Invalid completion receipt');
      }
      final known = _known[request.id];
      if (known != null && !_same(known.request, request)) {
        throw const FormatException('Completion identity conflicts');
      }
      _known[request.id] = (known ?? CompletedWrite(request, value['result']))
        ..receiptPersisted = true;
    }
  }

  Future<List<PendingWrite>> pending() => _serial(_pending);
  Future<List<PendingWrite>> _pending() async {
    await _loadReceipts();
    final result = <PendingWrite>[];
    await for (final file in directory.list()) {
      if (file is! File || !file.path.endsWith('.json')) continue;
      if (_deletedFile(file, '.json')) continue;
      // A crash before flush can leave an incomplete intent. It must never be
      // dispatched silently, and is kept for inspection instead of discarded.
      final request = PendingWrite.fromJson(
        jsonDecode(await file.readAsString()) as Map<String, dynamic>,
      );
      final completed = _known[request.id];
      if (completed != null) {
        if (!_same(completed.request, request)) {
          throw const FormatException('Completion identity conflicts');
        }
      } else {
        result.add(request);
      }
    }
    result.sort((a, b) => a.createdAt.compareTo(b.createdAt));
    return result;
  }

  File _admissionDiagnostic(String id) =>
      File('${directory.path}/$id.admission');

  /// Local mapped rejection only. This is not a business receipt or permission
  /// to dispatch. Unknown requests never receive this marker.
  Future<void> recordAdmissionFailure(
    PendingWrite request,
    String code,
    String message,
  ) => _serial(() async {
    await directory.create(recursive: true);
    await _admissionDiagnostic(request.id).writeAsString(
      jsonEncode({
        'version': 1,
        'request_id': request.id,
        'code': code,
        'message': message,
        'resolved': false,
      }),
      flush: true,
    );
  });

  Future<Map<String, Map<String, dynamic>>> admissionDiagnostics() =>
      _serial(() async {
        final result = <String, Map<String, dynamic>>{};
        if (!await directory.exists()) return result;
        await for (final file in directory.list(followLinks: false)) {
          if (file is! File || !file.path.endsWith('.admission')) continue;
          try {
            final value = Map<String, dynamic>.from(
              jsonDecode(await file.readAsString()) as Map,
            );
            final id = value['request_id'];
            if (value['version'] == 1 &&
                id is String &&
                _validTaskId(id) &&
                file.uri.pathSegments.last == '$id.admission' &&
                value['message'] is String &&
                value['code'] is String &&
                value['resolved'] is bool &&
                value['superseded'] != true) {
              result[id] = value;
            }
          } catch (_) {
            /* A diagnostic cannot suppress an unknown intent. */
          }
        }
        return result;
      });

  Future<void> resolveAdmissionFailures() => _serial(() async {
    if (!await directory.exists()) return;
    await for (final file in directory.list(followLinks: false)) {
      if (file is! File || !file.path.endsWith('.admission')) continue;
      try {
        final value = Map<String, dynamic>.from(
          jsonDecode(await file.readAsString()) as Map,
        );
        final id = value['request_id'];
        if (value['version'] != 1 ||
            id is! String ||
            !_validTaskId(id) ||
            file.uri.pathSegments.last != '$id.admission' ||
            (value['resolved'] != false || value['superseded'] == true)) {
          continue;
        }
        await file.writeAsString(
          jsonEncode({...value, 'resolved': true}),
          flush: true,
        );
      } catch (_) {
        /* Keep unresolved diagnostics visible if IO did not finish. */
      }
    }
  });

  /// A retry invalidates the old known rejection before crossing the boundary;
  /// its new outcome may be unknown and must never inherit a resolved marker.
  Future<void> clearAdmissionFailure(String id) => _serial(() async {
    final file = _admissionDiagnostic(id);
    if (!await file.exists()) return;
    Map<String, dynamic> value;
    try {
      value = Map<String, dynamic>.from(
        jsonDecode(await file.readAsString()) as Map,
      );
    } catch (_) {
      return;
    } // Invalid diagnostics cannot suppress unknown work.
    if (value['superseded'] != true) {
      await file.writeAsString(
        jsonEncode({...value, 'superseded': true}),
        flush: true,
      );
    }
  });
  Future<PendingWrite> begin(
    String route,
    Map<String, dynamic> payload, {
    WriteReceiptKind receiptKind = WriteReceiptKind.businessResult,
    String? displayName,
    String? defaultDisplayName,
  }) => _serial(() async {
    _checkDisplayNames(displayName, defaultDisplayName);
    for (final previous in await _pending()) {
      if (previous.route == route &&
          previous.receiptKind == receiptKind &&
          jsonEncode(previous.payload) == jsonEncode(payload)) {
        return previous;
      }
    }
    final request = PendingWrite(
      newId(),
      route,
      payload,
      DateTime.now().millisecondsSinceEpoch,
      receiptKind: receiptKind,
      displayName: displayName,
      defaultDisplayName: defaultDisplayName,
    );
    if (_state.deleted.contains(_taskKey(request.id))) {
      throw const FormatException('Deleted task UUID cannot be reused');
    }
    final file = File('${directory.path}/${request.id}.json');
    final unpublished = File('${directory.path}/${request.id}.tmp');
    await unpublished.writeAsString(jsonEncode(request.toJson()), flush: true);
    await unpublished.rename(file.path);
    return request;
  });

  Future<CompletedWrite?> completion(PendingWrite request) => _serial(() async {
    await _loadReceipts();
    final known = _known[request.id];
    if (known != null && !_same(known.request, request)) {
      throw const FormatException('Completion identity conflicts');
    }
    return known;
  });

  Future<List<CompletedWrite>> completed() => _serial(() async {
    await _loadReceipts();
    return _known.values.where((value) => value.cleanupPending).toList();
  });

  /// A response is known before cleanup. Persist that fact separately so a
  /// sharing violation cannot turn a completed operation into a retry offer.
  Future<void> finish(PendingWrite request, {dynamic result}) => _serial(
    () async {
      if (_state.deleted.contains(_taskKey(request.id))) {
        _known.remove(request.id);
        return;
      }
      var completed = _known[request.id];
      if (completed != null && !_same(completed.request, request)) {
        throw const FormatException('Completion identity conflicts');
      }
      completed ??= CompletedWrite(request, result);
      _known[request.id] = completed;
      try {
        await _loadReceipts();
      } catch (_) {
        // Even a failed receipt scan cannot discard the response just received.
        throw OutboxReceiptNotSaved(completed);
      }
      if (_state.deleted.contains(_taskKey(request.id))) {
        _known.remove(request.id);
        return;
      }
      if (!completed.receiptPersisted) {
        try {
          final temporary = File('${_receipt(request).path}.tmp');
          await temporary.writeAsString(
            jsonEncode({
              'version': 1,
              'request': request.toJson(),
              'result': completed.result,
            }),
            flush: true,
          );
          await temporary.rename(_receipt(request).path);
          completed.receiptPersisted = true;
        } catch (_) {
          // The response stays known in this process. Restart safety is unknown
          // until the receipt is actually published, and the UI says so.
          throw OutboxReceiptNotSaved(completed);
        }
      }
      try {
        final file = _intent(request);
        if (await file.exists()) {
          if (deleteIntent case final remove?) {
            await remove(file);
          } else {
            await file.delete();
          }
        }
        final receipt = _receipt(request);
        if (await receipt.exists()) await receipt.delete();
        completed.cleanupPending = false;
        _known.remove(request.id);
      } catch (_) {
        throw OutboxCleanupPending(completed);
      }
    },
  );
}
