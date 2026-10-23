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
    await for (final file in directory.list()) {
      if (file is! File || !file.path.endsWith('.ack')) continue;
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
