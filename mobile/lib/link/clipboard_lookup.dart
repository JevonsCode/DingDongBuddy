import 'dart:async';

/// Ephemeral replies from the service. A reply belongs to exactly one phone
/// request and one room. The clipboard body never enters a UI snapshot.
final class ClipboardLookup {
  ClipboardLookup(this._send);

  final void Function(Map<String, Object?>) _send;
  final _pending =
      <String, ({String room, Completer<Map<String, Object?>?> result})>{};
  int _next = 0;
  final _instance = DateTime.now().microsecondsSinceEpoch;

  Future<Map<String, Object?>?> _request(
    String room,
    Map<String, Object?> command,
  ) async {
    final id = '$_instance-${++_next}';
    final reply = Completer<Map<String, Object?>?>();
    _pending[id] = (room: room, result: reply);
    try {
      _send({...command, 'room': room, 'requestId': id});
      return await reply.future.timeout(
        const Duration(seconds: 5),
        onTimeout: () => null,
      );
    } finally {
      _pending.remove(id);
    }
  }

  Future<Map<String, String>?> search(String room, String query) async {
    final result = await _request(room, {'cmd': 'searchClips', 'query': query});
    final hits = result?['hits'];
    if (hits is! Map) return null;
    return Map<String, String>.from(hits);
  }

  Future<String?> read(String room, String version) async {
    final result = await _request(room, {
      'cmd': 'readClip',
      'version': version,
    });
    if (result?['version'] != version) return null;
    return result?['text'] as String?;
  }

  void receive(Map<String, Object?> reply) {
    final request = _pending[reply['requestId']];
    if (request == null || request.room != reply['room']) return;
    _pending.remove(reply['requestId']);
    request.result.complete(reply);
  }

  void cancel() {
    for (final request in _pending.values) {
      request.result.complete(null);
    }
    _pending.clear();
  }
}
