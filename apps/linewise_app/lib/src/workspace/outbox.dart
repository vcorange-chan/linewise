import 'dart:convert';
import 'dart:io';

/// Immutable, flushed before dispatch. A failed call retains its original UUID
/// and timestamp across process restarts; credentials never enter this journal.
class PendingWrite {
  const PendingWrite(this.id, this.route, this.payload, this.createdAt);
  final String id;
  final String route;
  final Map<String, dynamic> payload;
  final int createdAt;

  Map<String, dynamic> toJson() => {
    'id': id,
    'route': route,
    'payload': payload,
    'created_at': createdAt,
  };
  factory PendingWrite.fromJson(Map<String, dynamic> value) => PendingWrite(
    value['id'] as String,
    value['route'] as String,
    Map<String, dynamic>.from(value['payload'] as Map),
    value['created_at'] as int,
  );
}

class RequestOutbox {
  RequestOutbox(this.directory, {required this.newId});
  final Directory directory;
  final String Function() newId;

  Future<List<PendingWrite>> pending() async {
    await directory.create(recursive: true);
    final result = <PendingWrite>[];
    await for (final file in directory.list()) {
      if (file is! File || !file.path.endsWith('.json')) continue;
      // A crash before flush can leave an incomplete intent. It must never be
      // dispatched silently, and is kept for inspection instead of discarded.
      result.add(
        PendingWrite.fromJson(
          jsonDecode(await file.readAsString()) as Map<String, dynamic>,
        ),
      );
    }
    result.sort((a, b) => a.createdAt.compareTo(b.createdAt));
    return result;
  }

  Future<PendingWrite> begin(String route, Map<String, dynamic> payload) async {
    for (final previous in await pending()) {
      if (previous.route == route &&
          jsonEncode(previous.payload) == jsonEncode(payload)) {
        return previous;
      }
    }
    final request = PendingWrite(
      newId(),
      route,
      payload,
      DateTime.now().millisecondsSinceEpoch,
    );
    final file = File('${directory.path}/${request.id}.json');
    final unpublished = File('${directory.path}/${request.id}.tmp');
    await unpublished.writeAsString(jsonEncode(request.toJson()), flush: true);
    await unpublished.rename(file.path);
    return request;
  }

  Future<void> finish(PendingWrite request) async {
    final file = File('${directory.path}/${request.id}.json');
    if (await file.exists()) await file.delete();
  }
}
