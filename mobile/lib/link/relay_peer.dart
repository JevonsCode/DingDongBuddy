import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:dingdong_link_protocol/dingdong_link_protocol.dart';
import 'package:flutter/foundation.dart'
    show debugPrint, kDebugMode, visibleForTesting;

enum LinkState {
  connecting,
  waiting,
  connected,
  offline,
  replaced,
  disconnected,
}

/// Minimal socket surface so the peer can be driven by a fake in tests.
abstract interface class LinkSocket {
  Stream<dynamic> get stream;
  void add(String frame);
  Future<void> close([int? code, String? reason]);
  int? get closeCode;
  String? get closeReason;
}

typedef LinkSocketConnector = Future<LinkSocket> Function(Uri uri);

Future<LinkSocket> connectIoSocket(Uri uri) => _openIoSocket(uri, null);

Future<LinkSocket> _openIoSocket(Uri uri, HttpClient? client) async {
  final Future<WebSocket> connecting = WebSocket.connect(
    uri.toString(),
    customClient: client,
  );
  final WebSocket socket;
  try {
    socket = await connecting.timeout(const Duration(seconds: 15));
  } on TimeoutException {
    // Future.timeout does not cancel the handshake. A socket that opens
    // after the timeout would join the room as the newest peer and make the
    // relay close the retry that replaced it ("Replaced by a newer
    // connection"), so close it as soon as it appears.
    unawaited(
      connecting.then(
        (WebSocket late) => late.close(1000, 'Connect timed out'),
        onError: (Object _) {},
      ),
    );
    rethrow;
  }
  // Keeps NAT and Cloudflare idle timers from silently dropping the socket
  // and makes a dead connection fail within roughly two intervals.
  socket.pingInterval = const Duration(seconds: 25);
  return _IoLinkSocket(socket);
}

/// Text frames the relay answers itself (see /v1/config `heartbeat`).
const String relayHeartbeatRequest = 'ping';
const String relayHeartbeatResponse = 'pong';

final class _IoLinkSocket implements LinkSocket {
  _IoLinkSocket(this._socket);
  final WebSocket _socket;
  @override
  Stream<dynamic> get stream => _socket;
  @override
  void add(String frame) => _socket.add(frame);
  @override
  Future<void> close([int? code, String? reason]) =>
      _socket.close(code, reason);
  @override
  int? get closeCode => _socket.closeCode;
  @override
  String? get closeReason => _socket.closeReason;
}

enum RelaySendFailure implements Exception { offline, changed }

/// One encrypted relay session with a paired computer, joining as the `peer`
/// side like the PWA (docs/app/app-connection.js). It never answers WebRTC
/// offers; after `welcome` it asks the desktop to keep this device on the
/// relay so the desktop stops offering a data channel.
final class RelayPeer {
  RelayPeer({
    required this.pairing,
    required this._hello,
    required this._settings,
    required this._onState,
    required this._onMessage,
    this._connector = connectIoSocket,
    Duration initialRetry = const Duration(seconds: 1),
    this._maximumRetry = const Duration(seconds: 30),
    this._clock = DateTime.now,
  }) : _initialRetry = initialRetry,
       _retry = initialRetry,
       _codec = SecureMessageCodec.fromBase64Url(pairing.secret);

  final DevicePairingPayload pairing;
  final Map<String, Object?> Function() _hello;
  final Map<String, Object?> Function() _settings;
  final void Function(LinkState state) _onState;
  final Future<void> Function(Map<String, Object?> message) _onMessage;
  final LinkSocketConnector _connector;
  final Duration _initialRetry;
  final Duration _maximumRetry;
  final SecureMessageCodec _codec;
  final DateTime Function() _clock;

  HttpClient? _opening;
  LinkSocket? _socket;
  StreamSubscription<dynamic>? _subscription;
  Timer? _retryTimer;
  Timer? _handshakeTimer;
  DateTime? _handshakeDeadline;

  void _cancelHandshake() {
    _handshakeTimer?.cancel();
    _handshakeTimer = null;
    _handshakeDeadline = null;
  }

  // Bound the relay ready and host welcome steps independently. A relay
  // answering heartbeats does not prove the paired host got our hello.
  void _expectHandshake() {
    _cancelHandshake();
    const Duration limit = Duration(seconds: 12);
    _handshakeDeadline = _clock().add(limit);
    _handshakeTimer = Timer(limit, _handshakeExpired);
  }

  void _handshakeExpired() {
    if (_closed || _handshakeDeadline == null || _socket == null) return;
    _dropSocket('Handshake timed out');
    _scheduleRetry();
  }

  void _dropSocket(String reason) {
    _cancelHandshake();
    _generation += 1;
    _opening?.close(force: true);
    _opening = null;
    unawaited(_subscription?.cancel());
    _subscription = null;
    final LinkSocket? socket = _socket;
    _socket = null;
    _helloSent = false;
    unawaited(socket?.close(1000, reason));
  }

  Duration _retry;
  int _generation = 0;
  bool _closed = false;
  bool _helloSent = false;
  Future<void> _inbound = Future<void>.value();
  LinkState _state = LinkState.offline;

  DateTime? _nextRetryAt;
  DateTime? _lastInboundAt;

  LinkState get state => _state;
  bool get isConnected => _state == LinkState.connected;

  /// Last frame from the relay or the computer on the current connection.
  DateTime? get lastInboundAt => _lastInboundAt;

  void connect() {
    if (_closed || _socket != null || _state == LinkState.connecting) return;
    _retryTimer?.cancel();
    _nextRetryAt = null;
    unawaited(_open());
  }

  /// Retries immediately, e.g. when the user taps "重新连接".
  void nudge() {
    if (_closed) return;
    if (_state == LinkState.replaced || _state == LinkState.offline) {
      _retry = _initialRetry;
      _retryTimer?.cancel();
      _setState(LinkState.offline);
      connect();
    }
  }

  /// The network came back: skip the remaining backoff. A replaced session
  /// still waits for the user.
  void networkAvailable() {
    if (_closed || _state != LinkState.offline) return;
    _retry = _initialRetry;
    _retryTimer?.cancel();
    connect();
  }

  /// The phone moved to another network (Wi-Fi ↔ mobile data, another
  /// access point). A socket bound to the old route can stay "open" for
  /// minutes without delivering anything, so reconnect at once.
  void networkChanged() {
    if (_closed || _state == LinkState.replaced) return;
    if (_state == LinkState.offline) {
      networkAvailable();
      return;
    }
    if (_socket == null && _state != LinkState.connecting) return;
    _log('network changed; reconnecting');
    _retry = _initialRetry;
    _dropSocket('Network changed');
    _setState(LinkState.offline);
    connect();
  }

  /// Periodic watchdog from the foreground service. Android can hold timers
  /// while the CPU sleeps; a retry that is overdue runs now.
  void tick([DateTime? now]) {
    final DateTime current = now ?? _clock();
    if (_closed) return;
    final DateTime? deadline = _handshakeDeadline;
    if (deadline != null && !current.isBefore(deadline)) {
      _handshakeExpired();
      return;
    }
    if ((_state == LinkState.connected || _state == LinkState.waiting) &&
        _socket != null) {
      _checkLiveness(current);
      return;
    }
    if (_state != LinkState.offline || _socket != null) return;
    final DateTime? due = _nextRetryAt;
    if (due != null && current.isAfter(due)) {
      _log('retry overdue; reconnecting');
      _retryTimer?.cancel();
      connect();
    }
  }

  /// Puts the peer in the connected state without a computer, for tests of
  /// the liveness watchdog.
  @visibleForTesting
  void debugMarkConnectedForTest() {
    _cancelHandshake();
    _state = LinkState.connected;
  }

  /// Whether the relay answers the text frame "ping" itself (newer relays
  /// advertise it in /v1/config). Older relays would forward it to the
  /// computer, so it is only sent once the relay said so.
  bool relayHeartbeat = false;
  DateTime? _pingSentAt;

  static const Duration _quietBeforePing = Duration(seconds: 60);
  static const Duration _pongTimeout = Duration(seconds: 20);

  /// A screen-off phone can keep a socket that died without a close: the
  /// 25 s protocol ping does not run while Android holds the CPU. On each
  /// watchdog tick a quiet connection is asked for a pong; no answer means
  /// it is gone, and the peer reconnects at once.
  void _checkLiveness(DateTime now) {
    if (!relayHeartbeat) return;
    final DateTime? pingSentAt = _pingSentAt;
    final DateTime lastInbound = _lastInboundAt ?? now;
    if (pingSentAt != null) {
      if (lastInbound.isAfter(pingSentAt)) {
        _pingSentAt = null;
      } else if (now.difference(pingSentAt) > _pongTimeout) {
        _pingSentAt = null;
        _log(
          'no pong in ${now.difference(pingSentAt).inSeconds} s; reconnecting',
        );
        networkChanged();
        return;
      } else {
        return;
      }
    }
    if (now.difference(lastInbound) < _quietBeforePing) return;
    try {
      _socket?.add(relayHeartbeatRequest);
      _pingSentAt = now;
    } on Object {
      networkChanged();
    }
  }

  Future<void> close({LinkState finalState = LinkState.disconnected}) async {
    _closed = true;
    _cancelHandshake();
    _generation += 1;
    _opening?.close(force: true);
    _opening = null;
    _retryTimer?.cancel();
    await _subscription?.cancel();
    final LinkSocket? socket = _socket;
    _socket = null;
    await socket?.close(1000, 'Companion closed');
    _setState(finalState);
  }

  Future<void> send(Map<String, Object?> message) async {
    final LinkSocket? socket = _socket;
    if (socket == null ||
        (_state != LinkState.connected && message['type'] != 'hello')) {
      throw RelaySendFailure.offline;
    }
    final String frame = encodeDeviceLinkRelayFrame(
      type: 'data',
      envelope: await _codec.seal(message),
    );
    if (!identical(socket, _socket)) throw RelaySendFailure.changed;
    socket.add(frame);
  }

  Future<void> _open() async {
    final int generation = ++_generation;
    _helloSent = false;
    _setState(LinkState.connecting);
    final LinkSocket socket;
    try {
      final Uri uri = deviceLinkRelaySocketUri(
        pairing.relayUrl,
        pairing.room,
        'peer',
      );
      if (_connector == connectIoSocket) {
        // Cancel the underlying HTTP upgrade on a route change. Just
        // ignoring a late result could evict the new peer on the relay.
        final HttpClient client = HttpClient();
        _opening = client;
        try {
          socket = await _openIoSocket(uri, client);
        } finally {
          if (identical(_opening, client)) {
            _opening = null;
            client.close(force: true);
          }
        }
      } else {
        socket = await _connector(uri);
      }
    } on Object {
      if (generation == _generation && !_closed) _scheduleRetry();
      return;
    }
    if (generation != _generation || _closed) {
      await socket.close(1000, 'Superseded');
      return;
    }
    // Do not apply an unanswered ping from the previous route to this one.
    _pingSentAt = null;
    _lastInboundAt = null;
    _socket = socket;
    _expectHandshake();
    _subscription = socket.stream.listen(
      (dynamic data) {
        if (data is! String) return;
        _inbound = _inbound
            .then((_) => _handleFrame(data, generation))
            .catchError(
              (Object error) => _log('frame failed: ${error.runtimeType}'),
            );
      },
      onDone: () => _ended(generation, socket),
      onError: (Object _) => _ended(generation, socket),
      cancelOnError: true,
    );
  }

  void _ended(int generation, LinkSocket socket) {
    if (generation != _generation || _closed) return;
    _cancelHandshake();
    _socket = null;
    _subscription = null;
    _helloSent = false;
    if (deviceLinkConnectionWasReplaced(socket.closeCode, socket.closeReason)) {
      // Another client took this room's peer side; reconnecting would start
      // a replacement loop, so wait for the user.
      _setState(LinkState.replaced);
      return;
    }
    _scheduleRetry();
  }

  void _scheduleRetry() {
    _setState(LinkState.offline);
    final Duration delay = _retry;
    _nextRetryAt = _clock().add(delay + const Duration(seconds: 5));
    _retry = Duration(
      milliseconds: min(
        _maximumRetry.inMilliseconds,
        (_retry.inMilliseconds * 1.7).round(),
      ),
    );
    _retryTimer = Timer(delay, () {
      if (!_closed && _socket == null) unawaited(_open());
    });
  }

  Future<void> _handleFrame(String raw, int generation) async {
    if (generation != _generation || _closed || _socket == null) return;
    _lastInboundAt = _clock();
    _pingSentAt = null;
    if (raw == relayHeartbeatResponse) return;
    if (utf8.encode(raw).length > deviceLinkMaximumRelayFrameBytes) return;
    final Object? decoded;
    try {
      decoded = jsonDecode(raw);
    } on FormatException {
      return;
    }
    if (decoded is! Map) return;
    final Object? type = decoded['type'];
    if (type == 'relay') {
      switch (decoded['event']) {
        case 'ready':
          if (_state == LinkState.connecting) {
            if (!_helloSent) _cancelHandshake();
            _setState(LinkState.waiting);
          }
        case 'host_joined':
          if (isConnected) return;
          await _sendHello();
        case 'host_left':
          _cancelHandshake();
          _helloSent = false;
          _setState(LinkState.waiting);
      }
      return;
    }
    // "signal" frames carry WebRTC offers; the companion stays on the relay.
    if (type != 'data' || decoded['payload'] is! String) return;
    final Map<String, Object?> message;
    try {
      message = await _codec.open(decoded['payload']! as String);
    } on Object catch (error) {
      _log('dropped an envelope that did not decrypt: ${error.runtimeType}');
      return;
    }
    if (generation != _generation || _closed || _socket == null) return;
    if (message['type'] == 'welcome') {
      if (!_helloSent) return;
      _cancelHandshake();
      _retry = _initialRetry;
      _setState(LinkState.connected);
      await send(<String, Object?>{
        'type': 'settings.update',
        ..._settings(),
        'transportPreference': 'serviceRelay',
      });
    }
    // Frames still in flight when the desktop left must not repopulate a
    // disconnected clipboard or raise an alert before the next handshake.
    if (generation == _generation && !_closed && isConnected) {
      await _onMessage(message);
    }
  }

  Future<void> _sendHello() async {
    if (_helloSent) return;
    _helloSent = true;
    _expectHandshake();
    final int generation = _generation;
    try {
      await send(_hello());
    } on Object {
      if (_generation == generation) _handshakeExpired();
    }
  }

  void _log(String text) {
    if (kDebugMode) debugPrint('DingDongRelay $text');
  }

  void _setState(LinkState next) {
    if (_state == next) return;
    _log('${_state.name} -> ${next.name} (generation $_generation)');
    _state = next;
    _onState(next);
  }
}
