import 'dart:async';
import 'dart:io';

import 'package:dingdong_link_protocol/dingdong_link_protocol.dart';
import 'package:dingdong_mobile/link/relay_peer.dart';
import 'package:flutter_test/flutter_test.dart';

final class _Socket implements LinkSocket {
  final StreamController<dynamic> incoming = StreamController<dynamic>();
  final List<String> frames = <String>[];
  bool closed = false;
  @override
  int? closeCode;
  @override
  String? closeReason;
  @override
  Stream<dynamic> get stream => incoming.stream;
  @override
  void add(String frame) => frames.add(frame);
  @override
  Future<void> close([int? code, String? reason]) async {
    closed = true;
    if (!incoming.isClosed) await incoming.close();
  }
}

void main() {
  test(
    'real relay handshake survives disposing HTTP client and reconnects after route change',
    () async {
      final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
      final accepted = StreamIterator<WebSocket>(
        server.transform(WebSocketTransformer()),
      );
      var ready = Completer<void>();
      final peer = RelayPeer(
        pairing: DevicePairingPayload(
          room: 'AbCdEfGhIjKlMnOpQrStUv',
          secret: 'q2v9Jx0rTzM8bW1kLs7nPf4aYc6eHd3uGi5oRj2lKwE',
          hostId: 'host-1',
          hostName: '电脑',
          relayUrl: Uri.parse('http://127.0.0.1:${server.port}'),
        ),
        hello: () => <String, Object?>{'type': 'hello'},
        settings: () => <String, Object?>{},
        onState: (state) {
          if (state == LinkState.waiting && !ready.isCompleted) {
            ready.complete();
          }
        },
        onMessage: (_) async {},
      );
      try {
        peer.connect();
        for (var i = 0; i < 2; i++) {
          expect(
            await accepted.moveNext().timeout(const Duration(seconds: 4)),
            isTrue,
          );
          final ws = accepted.current;
          final received = ws.first;
          ws.add('{"type":"relay","event":"ready"}');
          await ready.future.timeout(const Duration(seconds: 4));
          ws.add('{"type":"relay","event":"host_joined"}');
          expect(
            await received.timeout(const Duration(seconds: 4)),
            contains('"data"'),
          );
          if (i == 0) {
            ready = Completer<void>();
            peer.networkChanged();
          }
          await ws.close();
        }
      } finally {
        await peer.close();
        await accepted.cancel();
        await server.close(force: true);
      }
    },
  );

  test('switch network before socket opens, ignore a late result', () async {
    final pending = Completer<LinkSocket>();
    final first = _Socket();
    final second = _Socket();
    var attempts = 0;
    final peer = RelayPeer(
      pairing: DevicePairingPayload(
        room: 'AbCdEfGhIjKlMnOpQrStUv',
        secret: 'q2v9Jx0rTzM8bW1kLs7nPf4aYc6eHd3uGi5oRj2lKwE',
        hostId: 'host-1',
        hostName: '电脑',
        relayUrl: Uri.parse('https://relay.example'),
      ),
      hello: () => <String, Object?>{'type': 'hello'},
      settings: () => <String, Object?>{},
      onState: (_) {},
      onMessage: (_) async {},
      connector: (uri) =>
          ++attempts == 1 ? pending.future : Future.value(second),
    );
    peer.connect();
    peer.networkChanged();
    expect(attempts, 2);
    second.incoming.add('{"type":"relay","event":"ready"}');
    pending.complete(first);
    await Future<void>.delayed(const Duration(milliseconds: 20));
    expect(first.closed, isTrue);
    expect(second.closed, isFalse);
    expect(peer.state, LinkState.waiting);
    await peer.close();
  });

  test(
    'route change and missing ready or welcome recover without user action',
    () async {
      final List<_Socket> sockets = <_Socket>[];
      final DateTime base = DateTime.utc(2026, 11, 29);
      DateTime now = base;
      late RelayPeer peer;
      peer = RelayPeer(
        pairing: DevicePairingPayload(
          room: 'AbCdEfGhIjKlMnOpQrStUv',
          secret: 'q2v9Jx0rTzM8bW1kLs7nPf4aYc6eHd3uGi5oRj2lKwE',
          hostId: 'host-1',
          hostName: '电脑',
          relayUrl: Uri.parse('https://relay.example'),
        ),
        hello: () => <String, Object?>{'type': 'hello'},
        settings: () => <String, Object?>{},
        onState: (_) {},
        onMessage: (_) async {},
        connector: (Uri uri) async {
          final _Socket socket = _Socket();
          sockets.add(socket);
          return socket;
        },
        clock: () => now,
      )..relayHeartbeat = true;
      peer.connect();
      await Future<void>.delayed(const Duration(milliseconds: 20));
      peer.networkChanged();
      await Future<void>.delayed(const Duration(milliseconds: 20));
      expect(sockets.first.closed, isTrue);
      expect(sockets, hasLength(2));
      now = base.add(const Duration(seconds: 13));
      peer.tick(now);
      expect(peer.state, LinkState.offline);
      expect(sockets.last.closed, isTrue);
      peer.networkAvailable();
      await Future<void>.delayed(const Duration(milliseconds: 20));
      final _Socket third = sockets.last;
      third.incoming.add('{"type":"relay","event":"ready"}');
      await Future<void>.delayed(const Duration(milliseconds: 20));
      now = base.add(const Duration(minutes: 5));
      peer.tick(now);
      expect(peer.state, LinkState.waiting);
      third.incoming.add('{"type":"relay","event":"host_joined"}');
      await Future<void>.delayed(const Duration(milliseconds: 80));
      expect(third.frames.first, relayHeartbeatRequest);
      expect(third.frames, hasLength(2));
      third.incoming.add('pong');
      await Future<void>.delayed(const Duration(milliseconds: 20));
      now = now.add(const Duration(seconds: 13));
      peer.tick(now);
      expect(third.closed, isTrue);
      expect(peer.state, LinkState.offline);
      peer.tick(now.add(const Duration(seconds: 10)));
      await Future<void>.delayed(const Duration(milliseconds: 20));
      expect(sockets, hasLength(4));
      await peer.close();
    },
  );

  test(
    'a quiet connection is pinged and replaced when no pong comes',
    () async {
      final List<_Socket> sockets = <_Socket>[];
      final List<LinkState> states = <LinkState>[];
      final RelayPeer peer = RelayPeer(
        pairing: DevicePairingPayload(
          room: 'AbCdEfGhIjKlMnOpQrStUv',
          secret: 'q2v9Jx0rTzM8bW1kLs7nPf4aYc6eHd3uGi5oRj2lKwE',
          hostId: 'host-1',
          hostName: '电脑',
          relayUrl: Uri.parse('https://relay.example'),
        ),
        hello: () => <String, Object?>{'type': 'hello'},
        settings: () => <String, Object?>{},
        onState: states.add,
        onMessage: (_) async {},
        connector: (Uri uri) async {
          final _Socket socket = _Socket();
          sockets.add(socket);
          return socket;
        },
      )..relayHeartbeat = true;
      peer.connect();
      await Future<void>.delayed(const Duration(milliseconds: 20));
      // Pretend the session reached "connected" with the computer.
      sockets.single.incoming.add('{"type":"relay","event":"ready"}');
      await Future<void>.delayed(const Duration(milliseconds: 20));
      expect(peer.state, LinkState.waiting);

      // Even while the computer is offline the relay must stay reachable.
      final DateTime start = DateTime.now();
      peer.tick(start.add(const Duration(minutes: 2)));
      expect(sockets.single.frames, <String>[relayHeartbeatRequest]);
      peer.tick(start.add(const Duration(minutes: 3)));
      await Future<void>.delayed(const Duration(milliseconds: 20));
      expect(sockets.first.closed, isTrue);
      expect(sockets, hasLength(2));
      await peer.close();
    },
  );

  test('pong keeps a connected socket; silence reconnects', () async {
    final List<_Socket> sockets = <_Socket>[];
    final DateTime base = DateTime.utc(2026, 11, 29);
    DateTime now = base;
    late RelayPeer peer;
    peer = RelayPeer(
      pairing: DevicePairingPayload(
        room: 'AbCdEfGhIjKlMnOpQrStUv',
        secret: 'q2v9Jx0rTzM8bW1kLs7nPf4aYc6eHd3uGi5oRj2lKwE',
        hostId: 'host-1',
        hostName: '电脑',
        relayUrl: Uri.parse('https://relay.example'),
      ),
      hello: () => <String, Object?>{'type': 'hello'},
      settings: () => <String, Object?>{},
      onState: (_) {},
      onMessage: (_) async {},
      connector: (Uri uri) async {
        final _Socket socket = _Socket();
        sockets.add(socket);
        return socket;
      },
      clock: () => now,
    )..relayHeartbeat = true;
    peer.connect();
    await Future<void>.delayed(const Duration(milliseconds: 20));
    peer.debugMarkConnectedForTest();
    final _Socket first = sockets.single;
    first.incoming.add('{"type":"relay","event":"ready"}');
    await Future<void>.delayed(const Duration(milliseconds: 20));

    peer.tick(base.add(const Duration(seconds: 61)));
    expect(first.frames, <String>['ping']);
    now = base.add(const Duration(seconds: 62));
    first.incoming.add('pong');
    await Future<void>.delayed(const Duration(milliseconds: 20));
    peer.tick(base.add(const Duration(seconds: 70)));
    expect(sockets, hasLength(1), reason: 'the pong proved the socket alive');

    peer.tick(base.add(const Duration(seconds: 140)));
    expect(first.frames, <String>['ping', 'ping']);
    peer.tick(base.add(const Duration(seconds: 165)));
    await Future<void>.delayed(const Duration(milliseconds: 20));
    expect(first.closed, isTrue);
    expect(sockets, hasLength(2), reason: 'no pong within 20 s reconnects');
    await peer.close();
  });
}
