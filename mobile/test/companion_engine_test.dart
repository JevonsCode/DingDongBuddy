import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:dingdong_link_protocol/dingdong_link_protocol.dart';
import 'package:dingdong_mobile/link/agent_event.dart';
import 'package:dingdong_mobile/link/companion_engine.dart';
import 'package:dingdong_mobile/link/companion_store.dart';
import 'package:dingdong_mobile/link/relay_peer.dart';
import 'package:flutter_test/flutter_test.dart';

const String _secret = 'q2v9Jx0rTzM8bW1kLs7nPf4aYc6eHd3uGi5oRj2lKwE';
const String _room = 'AbCdEfGhIjKlMnOpQrStUv';

/// Plays the relay plus the desktop host for one peer socket.
final class FakeSocket implements LinkSocket {
  final StreamController<dynamic> _incoming = StreamController<dynamic>();
  final List<Map<String, Object?>> sent = <Map<String, Object?>>[];
  final SecureMessageCodec codec = SecureMessageCodec.fromBase64Url(_secret);
  @override
  int? closeCode;
  @override
  String? closeReason;

  @override
  Stream<dynamic> get stream => _incoming.stream;

  @override
  void add(String frame) {
    final Map<String, Object?> decoded = Map<String, Object?>.from(
      jsonDecode(frame) as Map,
    );
    unawaited(
      codec
          .open(decoded['payload']! as String)
          .then((Map<String, Object?> message) => sent.add(message)),
    );
  }

  void relay(String event) => _incoming.add(
    jsonEncode(<String, Object?>{'type': 'relay', 'event': event}),
  );

  Future<void> host(Map<String, Object?> message) async => _incoming.add(
    encodeDeviceLinkRelayFrame(
      type: 'data',
      envelope: await codec.seal(message),
    ),
  );

  void drop({int? code, String? reason}) {
    closeCode = code;
    closeReason = reason;
    unawaited(_incoming.close());
  }

  @override
  Future<void> close([int? code, String? reason]) async {
    if (!_incoming.isClosed) await _incoming.close();
  }

  List<String> get types => <String>[
    for (final Map<String, Object?> m in sent) m['type']! as String,
  ];
}

final class RecordingNotifier implements AgentNotifier, TaggedNotifications {
  final List<AgentEvent> shown = <AgentEvent>[];
  final List<String> hostNames = <String>[];
  final List<List<AgentEvent>> missed = <List<AgentEvent>>[];
  final List<bool> missedRefresh = [];
  final List<String> missedCleared = [];
  Future<void> Function()? beforeShow;
  @override
  Future<void> show(
    AgentEvent event, {
    required String hostName,
    required String room,
    int count = 1,
    bool quietUpdate = false,
  }) async {
    await beforeShow?.call();
    shown.add(event);
    tags.add(event.notificationTag(room));
    quiet.add(quietUpdate);
    counts.add(count);
    hostNames.add(hostName);
  }

  final List<String> cleared = [];
  final List<String> tags = [];
  final List<bool> quiet = [];
  final List<int> counts = [];
  @override
  Future<void> clear(AgentEvent event, {required String room}) async {
    cleared.add(event.notificationTag(room));
  }

  @override
  Future<void> clearTag(String tag) async {
    cleared.add(tag);
  }

  @override
  Future<void> clearMissed({required String room}) async {
    missedCleared.add(AgentEvent.missedTag(room));
  }

  @override
  Future<void> showMissed(
    List<AgentEvent> events, {
    required String hostName,
    required String room,
    bool refreshOnly = false,
  }) async {
    missed.add(events);
    missedRefresh.add(refreshOnly);
    hostNames.add(hostName);
  }
}

String _link() =>
    'https://dingdong.xn--m8txu.com/app/#pair=${DevicePairingPayload(room: _room, secret: _secret, hostId: 'host-1', hostName: '工作电脑', relayUrl: Uri.parse('https://dingdong.xn--m8txu.com')).encode()}';

/// Gives the fake relay, the message codec and the engine time to finish their
/// async work. One 30 ms delay was too short on slow Windows CI runners.
Future<void> _settle() async {
  for (int step = 0; step < 10; step += 1) {
    await Future<void>.delayed(const Duration(milliseconds: 25));
  }
}

/// Waits for an expected outcome instead of a fixed delay, then settles once
/// more so a late, unexpected extra event still fails the assertion. A fixed
/// 250 ms was not always enough on the Windows CI runner.
Future<void> _settleUntil(bool Function() done) async {
  final Stopwatch clock = Stopwatch()..start();
  while (!done() && clock.elapsed < const Duration(seconds: 5)) {
    await Future<void>.delayed(const Duration(milliseconds: 25));
  }
  await _settle();
}

void main() {
  late Directory temp;
  late List<FakeSocket> sockets;
  late List<Map<String, Object?>> emitted;
  late RecordingNotifier notifier;
  late CompanionEngine engine;

  Future<CompanionEngine> build({
    Duration downloadTimeout = fileRequestTimeout,
  }) async {
    final CompanionStore store = await CompanionStore.load(
      File('${temp.path}/companion.json'),
    );
    return CompanionEngine(
      store: store,
      notifier: notifier,
      downloadDirectory: Directory('${temp.path}/downloads'),
      downloadTimeout: downloadTimeout,
      emit: emitted.add,
      connector: (Uri uri) async {
        expect(uri.queryParameters['side'], 'peer');
        expect(uri.path, '/v1/rooms/$_room');
        final FakeSocket socket = FakeSocket();
        sockets.add(socket);
        return socket;
      },
    )..start();
  }

  Future<FakeSocket> pairAndWelcome() async {
    await engine.handleCommand(<String, Object?>{
      'cmd': 'pair',
      'link': _link(),
      'deviceName': 'Xiaomi 13 Ultra',
    });
    await _settle();
    final FakeSocket socket = sockets.last;
    socket
      ..relay('ready')
      ..relay('host_joined');
    await _settle();
    await socket.host(<String, Object?>{
      'type': 'welcome',
      'host': <String, Object?>{'name': '工作电脑', 'platform': 'windows'},
    });
    await _settle();
    return socket;
  }

  setUp(() async {
    temp = await Directory.systemTemp.createTemp('dingdong_mobile_test');
    sockets = <FakeSocket>[];
    emitted = <Map<String, Object?>>[];
    notifier = RecordingNotifier();
    engine = await build();
  });

  tearDown(() async {
    await engine.dispose();
    // Windows can keep the store file locked for a moment after dispose.
    for (int attempt = 0; ; attempt += 1) {
      try {
        await temp.delete(recursive: true);
        break;
      } on FileSystemException {
        if (attempt >= 10) rethrow;
        await Future<void>.delayed(const Duration(milliseconds: 100));
      }
    }
  });

  test('pairs, says hello as an Android phone and pins the relay', () async {
    final FakeSocket socket = await pairAndWelcome();
    expect(socket.types, <String>['hello', 'settings.update']);
    final Map<String, Object?> device =
        socket.sent.first['device']! as Map<String, Object?>;
    expect(device['kind'], 'phone');
    expect(device['platform'], 'android');
    expect(device['name'], 'Xiaomi 13 Ultra');
    // No fileTransferVersion: the desktop then uses the v1 file messages.
    expect(socket.sent.first.containsKey('fileTransferVersion'), isFalse);
    expect(socket.sent[1]['transportPreference'], 'serviceRelay');
    final Map<String, Object?> snapshot = engine.snapshot();
    final Map<String, Object?> computer =
        (snapshot['computers']! as List).single as Map<String, Object?>;
    expect(computer['state'], 'connected');
  });

  test('reminders use their kind channel and silent ones stay quiet', () async {
    final FakeSocket socket = await pairAndWelcome();
    Future<void> remind(String id, String kind, {bool silent = false}) =>
        socket.host(<String, Object?>{
          'type': 'agent.completed',
          'id': id,
          'notificationKind': kind,
          'source': 'Claude Code',
          'summary': '测试',
          if (silent) 'silent': true,
        });
    await remind('a', 'completion');
    await remind('b', 'attention');
    await remind('c', 'completion', silent: true);
    await remind('a', 'completion');
    await _settleUntil(() => notifier.shown.length >= 2);
    expect(
      notifier.shown.map((AgentEvent e) => e.kind.channelId).toList(),
      <String>['agent_completion_v2', 'agent_attention_v2'],
    );
    final Map<String, Object?> computer =
        (engine.snapshot()['computers']! as List).single
            as Map<String, Object?>;
    expect((computer['events']! as List).length, 3);
  });

  test(
    'only timed, live, non-muted reminders report a transit interval',
    () async {
      final socket = await pairAndWelcome();
      Map state() => (engine.snapshot()['computers'] as List).single as Map;
      final now = DateTime.now().toUtc();
      final row = <String, Object?>{
        'type': 'agent.completed',
        'completedAt': now.toIso8601String(),
        'notificationKind': 'attention',
        'sentAt': now.subtract(const Duration(seconds: 2)).toIso8601String(),
      };
      Future<void> send(
        String id, [
        Map<String, Object?> extra = const {},
      ]) async {
        await socket.host({...row, 'id': id, 'sessionKey': id, ...extra});
        await _settleUntil(
          () => engine.store.agentEvents[_room]?.first.id == id,
        );
      }

      await send('live');
      expect(state()['lastReminderDelayMs'], greaterThanOrEqualTo(2000));
      await send('silent', {'silent': true});
      expect(state()['lastReminderDelayMs'], isNull);
      await send('missingClock', {'sentAt': null});
      expect(state()['lastReminderDelayMs'], isNull);
      await send('skew', {
        'sentAt': now.add(const Duration(minutes: 3)).toIso8601String(),
      });
      expect(state()['lastReminderDelayMs'], isNull);
      await send('live-again');
      expect(state()['lastReminderDelayMs'], isNotNull);
      socket.relay('host_left');
      await _settleUntil(() => state()['state'] == 'waiting');
      expect(state()['lastReminderDelayMs'], isNull);
      expect(state()['lastReminderAt'], isNull);
    },
  );

  test(
    'long clipboard lookups stay in the active room and reject stale revisions',
    () async {
      final socket = await pairAndWelcome();
      final long = '${'a' * 800} [Needle?] ${'z' * 460} end';
      final clip = <String, Object?>{
        'id': 'text',
        'title': 'Long',
        'content': long,
      };
      await socket.host({
        'type': 'clipboard.snapshot',
        'items': [
          clip,
          {...clip, 'id': 'private', 'sensitive': true},
          {...clip, 'id': 'file', 'fileName': 'test.txt'},
        ],
      });
      List<Map> items() =>
          (((engine.snapshot()['computers'] as List).single as Map)['items']
                  as List)
              .cast<Map>();
      await _settleUntil(() => items().isNotEmpty);
      final version = items().first['version'] as String;
      expect(
        items().skip(1).every((item) => !item.containsKey('version')),
        isTrue,
      );
      expect(jsonEncode(engine.snapshot()), isNot(contains('Needle')));
      Future<Map> request(String action, {String room = _room}) async {
        await engine.handleCommand({
          'cmd': action,
          'requestId': 'id',
          'room': room,
          'version': version,
          'query': '[needle?]',
        });
        return emitted.lastWhere((item) => item['kind'] == 'clipLookup');
      }

      final hits = (await request('searchClips'))['hits'] as Map;
      expect(hits.keys, [version]);
      expect(hits[version], contains('[Needle?]'));
      expect(hits[version], isNot(contains(' end')));
      expect((await request('readClip'))['text'], long);
      expect((await request('readClip', room: 'other'))['text'], isNull);
      engine.store.activeRoom = 'other';
      expect((await request('searchClips'))['hits'], isNull);
      expect((await request('readClip'))['text'], isNull);
      engine.store.activeRoom = _room;
      await socket.host({
        'type': 'clipboard.upsert',
        'item': {...clip, 'content': '$long changed'},
      });
      await _settleUntil(() => items().first['version'] != version);
      expect((await request('readClip'))['text'], isNull);
      await socket.host({
        'type': 'clipboard.upsert',
        'item': {...clip, 'sensitive': true},
      });
      await _settleUntil(() => items().first['sensitive'] == true);
      expect((await request('searchClips'))['hits'], isEmpty);
      expect((await request('readClip'))['text'], isNull);
      expect(socket.types, isNot(contains('searchClips')));
      expect(socket.types, isNot(contains('readClip')));
      expect(emitted.any((e) => e['kind'] == 'copy'), isFalse);
      await engine.store.save();
      expect(await engine.store.file.readAsString(), isNot(contains('Needle')));
    },
  );

  test(
    'stable clipboard refresh retains the reader and a private duplicate wins',
    () async {
      final socket = await pairAndWelcome();
      final clip = {'id': 'a', 'title': 'Notes', 'content': 'short'};
      Future<void> snapshot(List<Map<String, Object?>> rows) async {
        await socket.host({'type': 'clipboard.snapshot', 'items': rows});
        await _settle();
      }

      Map current() =>
          (((engine.snapshot()['computers'] as List).single as Map)['items']
                      as List)
                  .single
              as Map;
      await snapshot([clip]);
      final version = current()['version'] as String;
      await snapshot([clip]);
      expect(current()['version'], version);
      await socket.host({'type': 'clipboard.upsert', 'item': clip});
      await _settle();
      expect(current()['version'], version);
      Future<Object?> read() async {
        await engine.handleCommand({
          'cmd': 'readClip',
          'requestId': 'test',
          'room': _room,
          'version': version,
        });
        return emitted.lastWhere(
          (item) => item['kind'] == 'clipLookup',
        )['text'];
      }

      expect(await read(), 'short');
      for (final reversed in [false, true]) {
        final rows = [
          clip,
          {...clip, 'sensitive': true},
        ];
        await snapshot(reversed ? rows.reversed.toList() : rows);
        expect(current()['sensitive'], isTrue);
        expect(current()['preview'], isNull);
        expect(current()['version'], isNull);
        expect(await read(), isNull);
        await engine.handleCommand({
          'cmd': 'requestFile',
          'room': _room,
          'itemId': 'a',
        });
        expect(socket.types, isNot(contains('file.request')));
      }
      await snapshot([clip]);
      expect(current()['version'], isNot(version));
      expect(await read(), isNull);
      await engine.handleCommand({
        'cmd': 'remark',
        'room': _room,
        'remark': '${'a' * 39}👩‍💻',
      });
      expect(engine.store.pairing(_room)!.remark, 'a' * 39);
    },
  );

  test('agent.state history never notifies', () async {
    final FakeSocket socket = await pairAndWelcome();
    await socket.host(<String, Object?>{
      'type': 'agent.state',
      'running': <Object?>[
        <String, Object?>{'id': 'r1', 'task': '迁移', 'source': 'Codex'},
      ],
      'completed': <Object?>[
        <String, Object?>{'id': 'old', 'summary': '早先完成', 'unseen': false},
      ],
    });
    await _settle();
    expect(notifier.shown, isEmpty);
    final Map<String, Object?> computer =
        (engine.snapshot()['computers']! as List).single
            as Map<String, Object?>;
    expect((computer['runs']! as List).single, containsPair('task', '迁移'));
    expect((computer['events']! as List).single, containsPair('unseen', false));
  });

  test(
    'retries cannot evict their own occurrence from the alert log',
    () async {
      final socket = await pairAndWelcome();
      final row = <String, Object?>{
        'type': 'agent.completed',
        'id': 'wire',
        'activityId': 'same',
        'sessionKey': 'A',
        'notificationKind': 'attention',
        'completedAt': DateTime.now().toUtc().toIso8601String(),
      };
      await socket.host(row);
      await _settleUntil(() => notifier.shown.isNotEmpty);
      for (int i = 0; i < CompanionStore.maximumNotifiedIds - 2; i++) {
        engine.store.markNotified('fill-$i');
      }
      for (int i = 0; i < 16; i++) {
        await socket.host({...row, 'id': 'copy-$i'});
      }
      await socket.host({'type': 'clipboard.snapshot', 'items': []});
      await _settle();
      expect(notifier.shown, hasLength(1));
      expect(engine.store.agentEvents[_room]!.single.id, 'wire');
      expect(engine.store.notifiedIds.first, '$_room|id:wire');
    },
  );

  test(
    'read duplicates and older snapshots cannot reopen muted alerts',
    () async {
      final socket = await pairAndWelcome();
      final row = <String, Object?>{
        'id': 'a',
        'activityId': 'a',
        'sessionKey': 'thread',
        'notificationKind': 'attention',
      };
      await socket.host({
        'type': 'agent.state',
        'generatedAt': '2026-12-27T01:02:00Z',
        'agentDelivery': {'attention': false},
        'completed': [
          {...row, 'unseen': false},
          {...row, 'id': 'copy'},
        ],
      });
      await socket.host({
        'type': 'agent.state',
        'generatedAt': '2026-12-27T01:01:00Z',
        'agentDelivery': {'attention': true},
        'completed': [row],
      });
      await socket.host({
        ...row,
        'type': 'agent.completed',
        'id': 'b',
        'activityId': 'b',
      });
      await _settleUntil(() => engine.store.agentEvents[_room]?.length == 2);
      final history = engine.store.agentEvents[_room]!;
      expect(history.map((e) => e.seenKey), ['b', 'a']);
      expect(history.last.unseen, false);
      expect(notifier.shown, isEmpty);
      await socket.host({
        'type': 'agent.state',
        'generatedAt': '2026-12-27T01:02:01Z',
        'agentDelivery': {'clipboardOnly': true},
        'completed': [row],
      });
      await socket.host({
        ...row,
        'type': 'agent.completed',
        'id': 'c',
        'activityId': 'c',
      });
      await _settleUntil(
        () => engine.store.agentEvents[_room]!.first.id == 'c',
      );
      expect(notifier.shown, isEmpty);
    },
  );

  test('host departure blocks late frames until a fresh handshake', () async {
    final socket = await pairAndWelcome();
    socket.relay('host_left');
    await socket.host({'type': 'welcome'});
    await socket.host({'type': 'agent.completed', 'id': 'stale'});
    await socket.host({
      'type': 'clipboard.snapshot',
      'items': [
        {'id': 'stale', 'kind': 'text', 'title': 'Stale', 'content': 'Stale'},
      ],
    });
    await _settle();
    expect(notifier.shown, isEmpty);
    final computer = (engine.snapshot()['computers'] as List).single as Map;
    expect(computer['state'], 'waiting');
    expect(computer['items'], isEmpty);
    socket.relay('host_joined');
    await socket.host({'type': 'welcome'});
    await socket.host({'type': 'agent.completed', 'id': 'fresh'});
    await _settleUntil(() => notifier.shown.isNotEmpty);
    expect(notifier.shown.single.id, 'fresh');
  });

  test('a reminder still alerts when agent.state listed it first', () async {
    // The real desktop broadcasts agent.state (with the new activity) just
    // before agent.completed carrying the same id.
    final FakeSocket socket = await pairAndWelcome();
    final Map<String, Object?> activity = <String, Object?>{
      'id': 'activity-1',
      'activityId': 'activity-1',
      'notificationKind': 'attention',
      'summary': '需要确认',
      'unseen': true,
    };
    await socket.host(<String, Object?>{
      'type': 'agent.state',
      'running': <Object?>[],
      'completed': <Object?>[activity],
    });
    await socket.host(<String, Object?>{
      'type': 'agent.completed',
      ...activity,
    });
    await _settleUntil(() => notifier.shown.isNotEmpty);
    expect(notifier.shown.single.id, 'activity-1');
    expect(notifier.shown.single.kind, AgentKind.attention);
  });

  test('remote reads cancel only fully read notifications once', () async {
    final socket = await pairAndWelcome();
    const one = {'id': '1', 'sessionKey': 'a'};
    const two = {'id': '2', 'sessionKey': 'a'};
    const other = {'id': '3', 'sessionKey': 'b'};
    for (final row in [one, two, other]) {
      await socket.host({'type': 'agent.completed', ...row});
    }
    await _settleUntil(() => notifier.shown.length == 3);
    Future<void> state(bool unread) => socket.host({
      'type': 'agent.state',
      'completed': [
        {...one, 'unseen': false},
        {...two, 'unseen': unread},
        other,
      ],
    });
    await state(true);
    await _settle();
    expect(notifier.cleared, isEmpty);
    await state(false);
    await state(false);
    await _settleUntil(() => notifier.cleared.isNotEmpty);
    expect(notifier.cleared, [notifier.tags.first]);
    expect(notifier.cleared, isNot(contains(notifier.tags.last)));
    expect(notifier.shown, hasLength(3));
  });

  test(
    'A request, B request, A completion only acknowledge A on open',
    () async {
      final socket = await pairAndWelcome();
      final start = DateTime.now().toUtc().subtract(
        const Duration(seconds: 10),
      );
      Map<String, Object?> row(int index, String session, String kind) => {
        'id': 'message-$index',
        'sessionKey': session,
        'activityId': 'activity-$index',
        'notificationKind': kind,
        'unseen': true,
        'summary': '$session-$kind',
        'source': 'Codex',
        'completedAt': start.add(Duration(seconds: index)).toIso8601String(),
      };
      final requestA = row(1, 'A', 'attention');
      final requestB = row(2, 'B', 'attention');
      final doneA = row(3, 'A', 'completion');
      final history = [requestA, requestB, doneA];
      for (final (i, event) in history.indexed) {
        // Real hosts often announce the snapshot just before the live event.
        await socket.host({
          'type': 'agent.state',
          'completed': history.take(i + 1).toList(),
        });
        await socket.host({'type': 'agent.completed', ...event});
      }
      await _settleUntil(() => engine.store.agentEvents[_room]?.length == 3);
      List<AgentThread> threads() =>
          AgentThread.group(engine.store.agentEvents[_room]!);
      expect(threads().map((t) => t.preview.summary), [
        'A-attention',
        'B-attention',
      ]);
      expect(threads().first.latest.summary, 'A-completion');
      expect(notifier.shown.map((e) => e.summary), [
        'A-attention',
        'B-attention',
      ]);
      expect(notifier.tags.toSet(), hasLength(2));
      final tagA = notifier.tags.first;
      final tagB = notifier.tags.last;
      await engine.handleCommand({
        'cmd': 'markSeen',
        'room': _room,
        'ids': threads().first.openingKeys,
      });
      await _settleUntil(() => socket.types.contains('agent.seen'));
      final seen = socket.sent.lastWhere(
        (message) => message['type'] == 'agent.seen',
      );
      expect(seen['readScope'], 'events');
      expect(
        seen['activityIds'],
        unorderedEquals(['activity-1', 'activity-3']),
      );
      expect(notifier.cleared, [tagA]);
      // A stale snapshot must not restore A, and its acknowledgement must
      // not accidentally clear B's Android notification.
      for (final stale in [true, false]) {
        await socket.host({
          'type': 'agent.state',
          'completed': [
            {...requestA, 'unseen': stale},
            requestB,
            {...doneA, 'unseen': stale},
          ],
        });
        await _settle();
        final remaining = threads().where((t) => t.unread).single;
        expect(remaining.preview.summary, 'B-attention');
        expect(remaining.pendingAttention!.notificationTag(_room), tagB);
        expect(notifier.cleared, [tagA]);
      }
    },
  );

  test(
    'same-session reads target only the preview request and its completions',
    () async {
      final socket = await pairAndWelcome();
      final now = DateTime.now().toUtc();
      Map<String, Object?> row(int id) => {
        'id': 'wire-$id',
        'sessionKey': 'chat',
        'activityId': 'activity-$id',
        'notificationKind': id == 3 ? 'completion' : 'attention',
        'completedAt': now.add(Duration(seconds: id)).toIso8601String(),
        'unseen': true,
      };
      final receipts = socket.sent.where(
        (message) => message['type'] == 'agent.seen',
      );
      AgentThread thread() =>
          AgentThread.group(engine.store.agentEvents[_room]!).single;
      Future<void> read(List<String> ids) =>
          engine.handleCommand({'cmd': 'markSeen', 'room': _room, 'ids': ids});
      for (int id = 1; id <= 3; id++) {
        await socket.host({
          'type': 'agent.state',
          'completed': [for (int i = 1; i <= id; i++) row(i)],
        });
        for (int attempt = 0; attempt < 3; attempt++) {
          await socket.host({
            'type': 'agent.completed',
            ...row(id),
            'id': 'retry-$id-$attempt',
          });
        }
      }
      await _settleUntil(() => engine.store.agentEvents[_room]?.length == 3);
      await _settle();
      expect(thread().pendingCount, 2);
      expect(thread().preview.seenKey, 'activity-2');
      expect(notifier.shown.map((e) => e.seenKey), [
        'activity-1',
        'activity-2',
      ]);
      final selected = thread().openingKeys;
      expect(selected, ['activity-3', 'activity-2']);
      await read(selected);
      await read(selected);
      await _settleUntil(() => receipts.isNotEmpty);
      expect(receipts.single['readScope'], 'events');
      expect(
        receipts.single['activityIds'],
        unorderedEquals(['activity-2', 'activity-3']),
      );
      expect(thread().unreadKeys, ['activity-1']);
      expect(thread().pendingCount, 1);
      expect(thread().preview.seenKey, 'activity-1');
      expect(notifier.cleared, isEmpty);
      expect(notifier.shown.last.seenKey, 'activity-1');
      expect(notifier.quiet, [false, false, true]);
      expect(notifier.tags.toSet(), hasLength(1));
      for (final stale in [true, false]) {
        await socket.host({
          'type': 'agent.state',
          'completed': [
            row(1),
            {...row(2), 'unseen': stale},
            {...row(3), 'unseen': stale},
            {...row(2), 'id': 'duplicate'},
          ],
        });
        await socket.host({
          'type': 'agent.completed',
          ...row(2),
          'id': 'late-$stale',
        });
        await _settle();
        expect(thread().events, hasLength(3));
        expect(thread().unreadKeys, ['activity-1']);
        expect(thread().preview.seenKey, 'activity-1');
        expect(notifier.shown, hasLength(3));
      }
      // A later request arrives above the still-open timeline. The explicit
      // button on the old request must not read this newer activity.
      await socket.host({'type': 'agent.completed', ...row(4)});
      await _settleUntil(() => notifier.shown.length == 4);
      expect(thread().preview.seenKey, 'activity-4');
      await read(['activity-1']);
      await _settleUntil(() => receipts.length == 2);
      expect(receipts.last['readScope'], 'events');
      expect(receipts.last['activityIds'], ['activity-1']);
      expect(thread().unreadKeys, ['activity-4']);
      expect(notifier.cleared, isEmpty);
      await read(thread().openingKeys);
      await _settleUntil(() => receipts.length == 3);
      expect(receipts.last['activityIds'], ['activity-4']);
      expect(thread().unread, isFalse);
      expect(notifier.cleared, [notifier.tags.first]);
    },
  );

  test('a remote partial read quietly updates one live notification', () async {
    final socket = await pairAndWelcome();
    Map<String, Object?> row(int id) => {
      'id': '$id',
      'sessionKey': 'one',
      'notificationKind': 'attention',
      'completedAt': DateTime.utc(2026, 12, 27, 0, id).toIso8601String(),
    };
    for (int id = 1; id <= 2; id++) {
      await socket.host({'type': 'agent.completed', ...row(id)});
    }
    await _settleUntil(() => notifier.shown.length == 2);
    for (int i = 0; i < 2; i++) {
      await socket.host({
        'type': 'agent.state',
        'completed': [
          row(1),
          {...row(2), 'unseen': false},
        ],
      });
    }
    await _settle();
    expect(notifier.shown.map((e) => e.id), ['1', '2', '1']);
    expect(notifier.quiet, [false, false, true]);
    expect(notifier.cleared, isEmpty);
    expect(socket.types, isNot(contains('agent.seen')));
  });

  test('event-scoped receipts batch at forty and never repeat an ID', () async {
    final socket = await pairAndWelcome();
    await socket.host({
      'type': 'agent.state',
      'completed': [
        for (int id = 0; id < 45; id++) {'id': '$id', 'sessionKey': 'one'},
      ],
    });
    await _settleUntil(() => engine.store.agentEvents[_room]?.length == 45);
    final thread = AgentThread.group(engine.store.agentEvents[_room]!).single;
    expect(thread.pendingCount, 0);
    expect(thread.openingKeys, thread.unreadKeys);
    await engine.handleCommand({
      'cmd': 'markSeen',
      'room': _room,
      'ids': [...thread.openingKeys, '1', '1', 'unknown'],
    });
    final receipts = socket.sent.where(
      (message) => message['type'] == 'agent.seen',
    );
    await _settleUntil(() => receipts.length == 2);
    expect(receipts.map((e) => e['readScope']), ['events', 'events']);
    expect(receipts.map((e) => (e['activityIds'] as List).length), [40, 5]);
    expect(
      receipts.expand((e) => e['activityIds'] as List),
      unorderedEquals(thread.openingKeys),
    );
  });

  test(
    'a read waits for an in-flight Android post before cancelling',
    () async {
      final socket = await pairAndWelcome();
      final posting = Completer<void>();
      final posted = Completer<void>();
      notifier.beforeShow = () {
        posting.complete();
        return posted.future;
      };
      await socket.host({'type': 'agent.completed', 'id': 'A'});
      await posting.future.timeout(const Duration(seconds: 5));
      final reading = engine.handleCommand({
        'cmd': 'markSeen',
        'room': _room,
        'ids': ['A'],
      });
      await _settle();
      expect(notifier.cleared, isEmpty);
      posted.complete();
      await reading;
      expect(notifier.shown.single.id, 'A');
      expect(notifier.cleared, [notifier.tags.single]);
    },
  );

  test('a second read sends only the newly opened thread', () async {
    final socket = await pairAndWelcome();
    await socket.host({
      'type': 'agent.state',
      'completed': [
        {'id': 'A', 'sessionKey': 'A'},
        {'id': 'B', 'sessionKey': 'B'},
      ],
    });
    await _settleUntil(() => engine.store.agentEvents[_room]?.length == 2);
    for (final id in ['A', 'B', 'B']) {
      await engine.handleCommand({
        'cmd': 'markSeen',
        'room': _room,
        'ids': [id],
      });
    }
    final seen = socket.sent.where((e) => e['type'] == 'agent.seen');
    await _settleUntil(() => seen.length == 2);
    expect(seen.map((e) => e['activityIds']), [
      ['A'],
      ['B'],
    ]);
    expect(engine.store.pairing(_room)!.pendingSeen, {'A', 'B'});
  });

  test(
    'independent unanswered requests survive the bounded history window',
    () async {
      final socket = await pairAndWelcome();
      final now = DateTime.now().toUtc();
      Map<String, Object?> row(int i) => {
        'id': 'item-$i',
        'sessionKey': 'A',
        'notificationKind': i <= 1 ? 'attention' : 'completion',
        'completedAt': now
            .subtract(Duration(minutes: 89 - i))
            .toIso8601String(),
        'unseen': true,
      };
      final limit = CompanionStore.maximumEventsPerComputer;
      await socket.host({
        'type': 'agent.state',
        'completed': [for (int i = 0; i <= limit; i++) row(i)],
      });
      await _settleUntil(
        () => engine.store.agentEvents[_room]?.isNotEmpty == true,
      );
      final history = engine.store.agentEvents[_room]!;
      expect(history, hasLength(limit));
      expect(AgentThread.group(history).single.pendingAttention?.id, 'item-1');
      expect(AgentThread.group(history).single.pendingCount, 2);
      await socket.host({'type': 'agent.completed', ...row(limit + 1)});
      await _settleUntil(() => history.first.id == 'item-${limit + 1}');
      expect(history, hasLength(limit));
      expect(AgentThread.group(history).single.pendingAttention?.id, 'item-1');
      expect(AgentThread.group(history).single.pendingCount, 2);
      expect(notifier.shown, isEmpty);
    },
  );

  test('a live copy cannot reopen a read snapshot', () async {
    final socket = await pairAndWelcome();
    const row = {'id': '1', 'sessionKey': 'a'};
    await socket.host({
      'type': 'agent.state',
      'completed': [
        {...row, 'unseen': false},
      ],
    });
    await socket.host({'type': 'agent.completed', ...row});
    await _settle();
    expect(notifier.shown, isEmpty);
    expect(engine.store.agentEvents[_room]!.single.unseen, isFalse);
  });

  test(
    'completion updates preserve an unanswered request until read',
    () async {
      final socket = await pairAndWelcome();
      Future<void> post(
        String id, {
        bool request = false,
        bool merge = false,
      }) => socket.host({
        'type': 'agent.completed',
        'id': id,
        'sessionKey': 'thread',
        'notificationKind': request ? 'attention' : 'completion',
        'silent': merge,
        'merged': merge,
      });
      await post('1');
      await post('2', request: true);
      await post('3', merge: true);
      await post('4');
      await _settleUntil(() => engine.store.agentEvents[_room]?.length == 4);
      expect(notifier.shown.map((e) => e.id), ['1', '2']);
      await engine.handleCommand({
        'cmd': 'markSeen',
        'room': _room,
        'ids': ['1', '2', '3', '4'],
      });
      await post('5');
      await _settleUntil(() => notifier.shown.length == 3);
      expect(notifier.shown.last.id, '5');
    },
  );

  test('phone-wide switches silence alerts but keep the list', () async {
    final FakeSocket socket = await pairAndWelcome();
    Future<void> remind(String id, String kind) =>
        socket.host(<String, Object?>{
          'type': 'agent.completed',
          'id': id,
          'notificationKind': kind,
          'summary': '测试',
        });
    await engine.handleCommand(<String, Object?>{
      'cmd': 'alerts',
      'attention': false,
    });
    await remind('a', 'attention');
    await remind('b', 'completion');
    await _settleUntil(() => notifier.shown.isNotEmpty);
    expect(notifier.shown.map((AgentEvent e) => e.id), <String>['b']);
    expect(notifier.hostNames, <String>['工作电脑']);

    await engine.handleCommand(<String, Object?>{
      'cmd': 'alerts',
      'enabled': false,
    });
    await remind('c', 'completion');
    await _settle();
    expect(notifier.shown, hasLength(1));
    final Map<String, Object?> snapshot = engine.snapshot();
    expect(snapshot['alerts'], <String, Object?>{
      'enabled': false,
      'completion': true,
      'attention': false,
    });
    final Map<String, Object?> computer =
        (snapshot['computers']! as List).single as Map<String, Object?>;
    expect((computer['events']! as List), hasLength(3));

    // The switches belong to the phone and survive a service restart.
    await engine.dispose();
    engine = await build();
    expect(engine.snapshot()['alerts'], snapshot['alerts']);
  });

  test("keeps the computer's OS from welcome and ignores junk", () async {
    final FakeSocket socket = await pairAndWelcome();
    Map<String, Object?> computer() =>
        (engine.snapshot()['computers']! as List).single
            as Map<String, Object?>;
    expect(computer()['hostPlatform'], 'windows');
    await socket.host(<String, Object?>{
      'type': 'welcome',
      'host': <String, Object?>{'name': '工作电脑', 'platform': 'Mac OS <b>'},
    });
    await _settle();
    expect(computer()['hostPlatform'], 'windows');
    await engine.dispose();
    engine = await build();
    expect(computer()['hostPlatform'], 'windows');
  });

  test('notification titles name the computer once', () {
    AgentEvent event(String title) => AgentEvent.parse(<String, Object?>{
      'id': 'x',
      'title': title,
      'source': 'Codex',
    })!;
    expect(
      event('Agent 完成啦').notificationTitleFrom('JARVIS'),
      'Codex · Agent 完成啦 · JARVIS',
    );
    expect(
      event('JARVIS 上的 Agent 完成啦').notificationTitleFrom('jarvis'),
      'Codex · JARVIS 上的 Agent 完成啦',
    );
    expect(event('Agent 完成啦').notificationTitleFrom('  '), 'Codex · Agent 完成啦');
  });

  test('clipboard items arrive and are dropped while offline', () async {
    final FakeSocket socket = await pairAndWelcome();
    await socket.host(<String, Object?>{
      'type': 'clipboard.snapshot',
      'items': <Object?>[],
    });
    await socket.host(<String, Object?>{
      'type': 'clipboard.upsert',
      'item': <String, Object?>{
        'id': 'i1',
        'title': '命令',
        'kind': 'command',
        'content': 'flutter test',
        'sources': <String>['终端'],
      },
    });
    await _settle();
    await engine.handleCommand(<String, Object?>{
      'cmd': 'copy',
      'room': _room,
      'itemId': 'i1',
    });
    expect(
      emitted.where((Map<String, Object?> e) => e['kind'] == 'copy').single,
      containsPair('content', 'flutter test'),
    );
    socket.relay('host_left');
    await _settle();
    final Map<String, Object?> computer =
        (engine.snapshot()['computers']! as List).single
            as Map<String, Object?>;
    expect(computer['items'], isEmpty);
    expect(computer['state'], 'waiting');
  });

  test('sends text and a file with the v1 transfer messages', () async {
    final FakeSocket socket = await pairAndWelcome();
    await engine.handleCommand(<String, Object?>{
      'cmd': 'sendText',
      'room': _room,
      'text': '你好电脑',
    });
    final File file = File('${temp.path}/note.bin')
      ..writeAsBytesSync(List<int>.generate(70000, (int i) => i % 251));
    await engine.handleCommand(<String, Object?>{
      'cmd': 'sendFile',
      'room': _room,
      'path': file.path,
      'name': 'note.bin',
    });
    await _settle();
    expect(socket.types.skip(2).toList(), <String>[
      'clipboard.create',
      'file.start',
      'file.chunk',
      'file.chunk',
      'file.chunk',
      'file.end',
    ]);
    expect(socket.sent[2]['content'], '你好电脑');
    expect(socket.sent[2]['manual'], isTrue);
    expect(socket.sent[2]['requestId'], isNotEmpty);
    expect(socket.sent[3]['size'], 70000);
    final List<int> rebuilt = <int>[
      for (final Map<String, Object?> m in socket.sent)
        if (m['type'] == 'file.chunk') ...base64Decode(m['data']! as String),
    ];
    expect(rebuilt, file.readAsBytesSync());
  });

  Map fileComputer() => (engine.snapshot()['computers']! as List).single as Map;

  Future<void> shareFile(
    FakeSocket socket, {
    String name = 'report.txt',
    bool sensitive = false,
  }) async {
    await socket.host({
      'type': 'clipboard.upsert',
      'item': {
        'id': 'f1',
        'kind': 'file',
        'fileName': name,
        'downloadable': true,
        'sensitive': sensitive,
      },
    });
    await _settle();
  }

  Future<void> receiveFile(
    FakeSocket socket,
    String transferId, {
    String? itemId,
    bool end = true,
    bool absent = false,
  }) async {
    await socket.host({
      'type': 'file.start',
      'transferId': transferId,
      if (!absent) 'itemId': itemId,
      'name': 'report.txt',
      'size': 5,
    });
    await socket.host({
      'type': 'file.chunk',
      'transferId': transferId,
      'index': 0,
      'data': base64Encode(utf8.encode('hello')),
    });
    if (end) await socket.host({'type': 'file.end', 'transferId': transferId});
  }

  test(
    'paired desktop push still works and a completed transfer is saved only once',
    () async {
      final socket = await pairAndWelcome();
      await receiveFile(socket, 'rust-direct');
      await receiveFile(socket, 'rust-direct');
      await receiveFile(socket, 'legacy-direct', absent: true);
      await receiveFile(socket, 'unknown-request', itemId: 'other');
      await _settle();
      final downloads = emitted.where((e) => e['kind'] == 'downloaded');
      expect(downloads, hasLength(2));
      for (final event in downloads) {
        expect(event['itemId'], isNull);
        expect(File(event['path']! as String).readAsStringSync(), 'hello');
      }
    },
  );

  test(
    'a replaced or newly sensitive file cannot complete a stale request',
    () async {
      final socket = await pairAndWelcome();
      await shareFile(socket, name: 'old.txt');
      final version =
          ((fileComputer()['items']! as List).single as Map)['fileVersion'];
      expect(version, isA<String>());
      await shareFile(socket);
      await engine.handleCommand({
        'cmd': 'requestFile',
        'room': _room,
        'itemId': 'f1',
        'version': version,
      });
      expect(socket.types, isNot(contains('file.request')));
      await engine.handleCommand({
        'cmd': 'requestFile',
        'room': _room,
        'itemId': 'f1',
      });
      await receiveFile(socket, 't1', itemId: 'f1', end: false);
      await shareFile(socket, sensitive: true);
      await socket.host({'type': 'file.end', 'transferId': 't1'});
      await receiveFile(socket, 'late', itemId: 'f1');
      await _settle();
      expect(
        socket.types.where((type) => type == 'file.request'),
        hasLength(1),
      );
      expect(fileComputer()['pendingFiles'], isEmpty);
      expect(emitted.where((e) => e['kind'] == 'downloaded'), isEmpty);
      expect(Directory('${temp.path}/downloads').listSync(), isEmpty);
    },
  );

  test(
    'stalled downloads expire while a healthy connection stays open',
    () async {
      await engine.dispose();
      engine = await build(downloadTimeout: const Duration(milliseconds: 550));
      final socket = await pairAndWelcome();
      await shareFile(socket);
      await engine.handleCommand({
        'cmd': 'requestFile',
        'room': _room,
        'itemId': 'f1',
      });
      await receiveFile(socket, 'stalled', itemId: 'f1', end: false);
      await _settle();
      expect(fileComputer()['pendingFiles'], ['f1']);
      await _settleUntil(
        () => (fileComputer()['pendingFiles'] as List).isEmpty,
      );
      await socket.host({'type': 'file.end', 'transferId': 'stalled'});
      await receiveFile(socket, 'late', itemId: 'f1');
      await _settle();
      expect(fileComputer()['pendingFiles'], isEmpty);
      expect(emitted.where((e) => e['kind'] == 'downloaded'), isEmpty);
      expect(Directory('${temp.path}/downloads').listSync(), isEmpty);
      await engine.handleCommand({
        'cmd': 'requestFile',
        'room': _room,
        'itemId': 'f1',
      });
      await receiveFile(socket, 'retry', itemId: 'f1');
      await _settle();
      expect(emitted.where((e) => e['kind'] == 'downloaded'), hasLength(1));
    },
  );

  test('rapid repeated sends share the in-flight operation', () async {
    final socket = await pairAndWelcome();
    await shareFile(socket);
    final file = File('${temp.path}/note.txt')..writeAsStringSync('delivery');
    Future<void> repeat(Map<String, Object?> command) async {
      await Future.wait([
        engine.handleCommand(command),
        engine.handleCommand(command),
      ]);
    }

    await repeat({'cmd': 'sendText', 'room': _room, 'text': 'hello'});
    await repeat({
      'cmd': 'sendFile',
      'room': _room,
      'path': file.path,
      'name': 'note.txt',
    });
    await repeat({'cmd': 'requestFile', 'room': _room, 'itemId': 'f1'});
    await _settle();
    expect(socket.types.skip(2), [
      'clipboard.create',
      'file.start',
      'file.chunk',
      'file.end',
      'file.request',
    ]);
    expect(emitted.where((e) => e['kind'] == 'sent'), hasLength(2));
  });

  test(
    'a broken download clears its busy state and allows an immediate retry',
    () async {
      final socket = await pairAndWelcome();
      await shareFile(socket);
      List pending() =>
          ((engine.snapshot()['computers']! as List).single
                  as Map)['pendingFiles']
              as List;
      for (final chunk in [
        {'index': 1, 'data': 'YQ=='},
        {'index': 0, 'data': 'YSBi'},
        {'index': 0, 'data': '!'},
      ]) {
        await engine.handleCommand({
          'cmd': 'requestFile',
          'room': _room,
          'itemId': 'f1',
        });
        expect(pending(), ['f1']);
        await socket.host({
          'type': 'file.start',
          'transferId': 't1',
          'itemId': 'f1',
          'name': 'report.txt',
          'size': 1,
        });
        await socket.host({'type': 'file.chunk', 'transferId': 't1', ...chunk});
        await _settle();
        expect(pending(), isEmpty);
        expect(Directory('${temp.path}/downloads').listSync(), isEmpty);
      }
      expect(
        socket.types.where((type) => type == 'file.request'),
        hasLength(3),
      );
      expect(emitted.where((e) => e['kind'] == 'downloaded'), isEmpty);
    },
  );

  test('downloads a requested file and hands it to the UI', () async {
    final FakeSocket socket = await pairAndWelcome();
    await shareFile(socket);
    await engine.handleCommand(<String, Object?>{
      'cmd': 'requestFile',
      'room': _room,
      'itemId': 'f1',
    });
    await _settle();
    expect(socket.sent.last, containsPair('type', 'file.request'));
    await socket.host(<String, Object?>{
      'type': 'file.start',
      'transferId': 't1',
      'itemId': 'f1',
      'name': 'report.txt',
      'size': 5,
    });
    await socket.host(<String, Object?>{
      'type': 'file.chunk',
      'transferId': 't1',
      'index': 0,
      'data': base64Encode(utf8.encode('hello')),
    });
    await socket.host(<String, Object?>{
      'type': 'file.end',
      'transferId': 't1',
    });
    await _settle();
    final Map<String, Object?> done = emitted.lastWhere(
      (Map<String, Object?> e) => e['kind'] == 'downloaded',
    );
    expect(done['name'], 'report.txt');
    expect(File(done['path']! as String).readAsStringSync(), 'hello');
  });

  test('reconnects after a drop but not after being replaced', () async {
    final FakeSocket first = await pairAndWelcome();
    first.drop();
    await Future<void>.delayed(const Duration(milliseconds: 1200));
    expect(sockets.length, 2);
    sockets.last.drop(code: 1008, reason: 'Replaced by a newer connection');
    await Future<void>.delayed(const Duration(milliseconds: 2000));
    expect(sockets.length, 2);
    final Map<String, Object?> computer =
        (engine.snapshot()['computers']! as List).single
            as Map<String, Object?>;
    expect(computer['state'], 'replaced');
  });

  test('pairings and history survive a service restart', () async {
    final FakeSocket socket = await pairAndWelcome();
    await socket.host(<String, Object?>{
      'type': 'agent.completed',
      'id': 'persist',
      'notificationKind': 'attention',
    });
    await _settle();
    await engine.dispose();
    engine = await build();
    await _settle();
    expect(sockets.length, 2, reason: 'the restored pairing reconnects');
    final Map<String, Object?> computer =
        (engine.snapshot()['computers']! as List).single
            as Map<String, Object?>;
    expect(computer['hostName'], '工作电脑');
    expect((computer['events']! as List).single, containsPair('id', 'persist'));
  });

  test('kind choices reach the computer in hello and after a change', () async {
    final FakeSocket socket = await pairAndWelcome();
    expect(socket.sent.first['agentNotificationKinds'], <String>[
      'completion',
      'attention',
    ]);
    await engine.handleCommand(<String, Object?>{
      'cmd': 'alerts',
      'completion': false,
    });
    await _settle();
    expect(socket.sent.last['type'], 'settings.update');
    expect(socket.sent.last['agentNotificationKinds'], <String>['attention']);
  });

  test(
    'a reminder delivered hours late is labelled and posted quietly',
    () async {
      final FakeSocket socket = await pairAndWelcome();
      final DateTime sent = DateTime.now().toUtc().subtract(
        const Duration(hours: 3, minutes: 12),
      );
      await socket.host(<String, Object?>{
        'type': 'agent.completed',
        'id': 'late-1',
        'activityId': 'late-activity',
        'notificationKind': 'attention',
        'source': 'Codex',
        'summary': '部署停在第 1 步。',
        'detail': '部署停在第 1 步。\n请在 Chrome 点击 Authorize 后告诉我。',
        'completedAt': sent.toIso8601String(),
        'sentAt': sent.toIso8601String(),
      });
      await _settleUntil(() => notifier.shown.isNotEmpty);
      final AgentEvent event = notifier.shown.single;
      expect(event.isLate, isTrue);
      expect(AgentEvent.formatDelay(event.deliveryDelay!), '3 小时 12 分');
      // The collapsed line says what to do; the expanded text keeps it all.
      expect(event.notificationBody, '请在 Chrome 点击 Authorize 后告诉我。');
      expect(
        event.notificationDetail(),
        contains('部署停在第 1 步。\n请在 Chrome 点击 Authorize 后告诉我。'),
      );
      expect(event.timingLine(), contains('延迟 3 小时 12 分送达'));
    },
  );

  test(
    'an interrupted welcome cannot swallow the offline catch-up window',
    () async {
      final socket = await pairAndWelcome();
      final record = engine.store.pairing(_room)!;
      final now = DateTime.now().toUtc();
      final previous = now.subtract(const Duration(hours: 1));
      record.lastSyncedAt = previous;
      socket
        ..relay('host_left')
        ..relay('host_joined');
      await socket.host({'type': 'welcome'});
      await socket.host({'type': 'clipboard.snapshot', 'items': []});
      await _settle();
      expect(record.lastSyncedAt, previous);
      socket
        ..relay('host_left')
        ..relay('host_joined');
      await socket.host({'type': 'welcome'});
      await socket.host({
        'type': 'agent.state',
        'completed': [
          {
            'id': 'missed',
            'completedAt': now
                .subtract(const Duration(minutes: 15))
                .toIso8601String(),
          },
        ],
      });
      await _settleUntil(() => notifier.missed.isNotEmpty);
      expect(notifier.missed.single.single.id, 'missed');
      expect(notifier.shown, isEmpty);
      expect(record.lastSyncedAt!.isAfter(previous), isTrue);
    },
  );

  test('reminders missed while offline get one quiet summary', () async {
    final FakeSocket first = await pairAndWelcome();
    await first.host(<String, Object?>{
      'type': 'agent.state',
      'running': <Object?>[],
      'completed': <Object?>[],
    });
    await _settle();
    await engine.dispose();
    final DateTime missedAt = DateTime.now().toUtc().add(
      const Duration(minutes: -5),
    );
    // Make the earlier contact older than the missed reminder.
    final File file = File('${temp.path}/companion.json');
    final Map<String, Object?> saved = Map<String, Object?>.from(
      jsonDecode(file.readAsStringSync()) as Map,
    );
    final List<Object?> pairings = saved['pairings']! as List<Object?>;
    (pairings.single! as Map)['lastSyncedAt'] = missedAt
        .subtract(const Duration(hours: 2))
        .toIso8601String();
    file.writeAsStringSync(jsonEncode(saved));
    engine = await build();
    await _settle();
    final FakeSocket socket = sockets.last;
    socket
      ..relay('ready')
      ..relay('host_joined');
    await _settle();
    await socket.host(<String, Object?>{
      'type': 'welcome',
      'host': <String, Object?>{'name': '工作电脑'},
      'agentDelivery': <String, Object?>{
        'completion': false,
        'attention': true,
      },
    });
    final Map<String, Object?> missed = <String, Object?>{
      'id': 'missed-activity',
      'activityId': 'missed-activity',
      'notificationKind': 'attention',
      'summary': '需要你确认发布',
      'unseen': true,
      'completedAt': missedAt.toIso8601String(),
    };
    await socket.host(<String, Object?>{
      'type': 'agent.state',
      'running': <Object?>[],
      'completed': <Object?>[
        missed,
        // Sent while the phone was offline seconds before it reconnected.
        <String, Object?>{
          'id': 'just-missed',
          'notificationKind': 'attention',
          'unseen': true,
          'completedAt': DateTime.now()
              .toUtc()
              .subtract(const Duration(seconds: 10))
              .toIso8601String(),
        },
        <String, Object?>{
          'id': 'seen-activity',
          'notificationKind': 'completion',
          'unseen': false,
          'completedAt': missedAt.toIso8601String(),
        },
        <String, Object?>{
          'id': 'before-contact',
          'notificationKind': 'completion',
          'unseen': true,
          'completedAt': missedAt
              .subtract(const Duration(hours: 3))
              .toIso8601String(),
        },
      ],
    });
    await _settleUntil(() => notifier.missed.isNotEmpty);
    expect(notifier.missed.single.map((AgentEvent e) => e.id), <String>[
      'just-missed',
      'missed-activity',
    ]);
    // A later live copy of the same occurrence does not ring again.
    await socket.host(<String, Object?>{
      'type': 'agent.completed',
      ...missed,
      'id': 'notification-for-missed',
    });
    await _settle();
    expect(notifier.shown, isEmpty);
    final Map<String, Object?> computer =
        (engine.snapshot()['computers']! as List).single
            as Map<String, Object?>;
    expect(computer['agentDelivery'], containsPair('completion', false));
    expect(
      (computer['events'] as List)
          .cast<Map>()
          .where((e) => e['missedOffline'] == true)
          .map((e) => e['id']),
      ['just-missed', 'missed-activity'],
    );
    await engine.store.flush();
    expect(
      (await CompanionStore.load(file)).pairings.single.missedKeys,
      hasLength(2),
    );
    await engine.handleCommand({
      'cmd': 'markSeen',
      'room': _room,
      'ids': ['missed-activity'],
    });
    expect(notifier.missedRefresh, [false, true]);
    expect(notifier.missed.last.single.id, 'just-missed');
    expect(notifier.missedCleared, isEmpty);
    await socket.host({
      'type': 'agent.state',
      'completed': [
        {...missed, 'unseen': false},
        {'id': 'just-missed', 'unseen': false},
      ],
    });
    await _settleUntil(() => notifier.missedCleared.isNotEmpty);
    expect(notifier.missedCleared, [AgentEvent.missedTag(_room)]);
    expect(engine.store.pairings.single.missedKeys, isEmpty);
  });

  test('a network change replaces a connected socket at once', () async {
    final FakeSocket first = await pairAndWelcome();
    engine.networkChanged();
    await _settle();
    expect(sockets.length, 2);
    expect(identical(sockets.last, first), isFalse);
  });

  test('reminder colors from the computer reach the card', () async {
    final FakeSocket socket = await pairAndWelcome();
    await socket.host(<String, Object?>{
      'type': 'agent.completed',
      'id': 'colored',
      'notificationKind': 'completion',
      'reminderColors': <Object?>['#8e5cf6', 'red', '#3b82f6'],
    });
    await _settleUntil(() => notifier.shown.isNotEmpty);
    final Map<String, Object?> computer =
        (engine.snapshot()['computers']! as List).single
            as Map<String, Object?>;
    expect(
      ((computer['events']! as List).single as Map)['reminderColors'],
      <String>['#8e5cf6', '#3b82f6'],
    );
  });

  test(
    'session changes update one notification; awaiting input can alert again',
    () async {
      final socket = await pairAndWelcome();
      final now = DateTime.now();
      Future<void> notify(
        int index, {
        String? key = 'thread',
        bool attention = false,
        bool quiet = false,
        bool merged = false,
      }) => socket.host({
        'type': 'agent.completed',
        'id': '$index',
        'activityId': '$index',
        'source': 'Codex',
        'conversationId': 'legacy',
        'sessionKey': ?key,
        'notificationKind': attention ? 'attention' : 'completion',
        'completedAt': now
            .add(Duration(seconds: index))
            .toUtc()
            .toIso8601String(),
        'silent': quiet,
        'merged': merged,
      });
      await notify(1);
      await notify(2, quiet: true, merged: true);
      await notify(3, attention: true);
      await notify(4, quiet: true);
      await notify(1);
      await notify(5, key: '');
      await notify(6, key: '');
      await notify(7, key: null);
      await notify(8, key: null);
      await _settleUntil(() => notifier.shown.length == 7);
      expect(notifier.tags.take(3).toSet(), hasLength(1));
      expect(notifier.tags.toSet(), hasLength(4));
      expect(notifier.counts, [1, 2, 3, 1, 1, 1, 2]);
      expect(notifier.quiet, [false, true, false, false, false, false, true]);
      expect(engine.store.agentEvents[_room], hasLength(8));
      await engine.handleCommand({
        'cmd': 'markSeen',
        'room': _room,
        'ids': ['1', '2', '3', '4'],
      });
      await _settleUntil(() => socket.types.contains('agent.seen'));
      expect(
        socket.sent.last['activityIds'],
        unorderedEquals(['1', '2', '3', '4']),
      );
      expect(notifier.cleared, [notifier.tags.first]);
      expect(
        engine.store.agentEvents[_room]!.where((e) => e.unseen),
        hasLength(4),
      );
    },
  );

  test(
    'favorite ids persist per device, sensitive and stale items cannot be copied or starred',
    () async {
      final socket = await pairAndWelcome();
      await socket.host({
        'type': 'clipboard.snapshot',
        'items': [
          {
            'id': 'favorite',
            'title': 'Document',
            'content': 'transient plaintext',
          },
          {
            'id': 'protected',
            'sensitive': true,
            'title': 'secret title',
            'content': 'secret payload',
          },
        ],
      });
      await _settle();
      for (final id in ['favorite', 'protected', 'missing']) {
        await engine.handleCommand({
          'cmd': 'favorite',
          'room': _room,
          'itemId': id,
          'value': true,
        });
        await engine.handleCommand({
          'cmd': 'copy',
          'room': _room,
          'itemId': id,
        });
      }
      final device = (engine.snapshot()['computers']! as List).single as Map;
      expect(((device['items'] as List).first as Map)['favorite'], true);
      expect(jsonEncode(device), isNot(contains('secret')));
      expect(
        emitted.where((m) => m['kind'] == 'copy').single['content'],
        'transient plaintext',
      );
      expect(engine.store.pairing(_room)!.favorites, {'favorite'});
      expect(
        await engine.store.file.readAsString(),
        isNot(contains('transient plaintext')),
      );
      await engine.dispose();
      engine = await build();
      expect(engine.store.pairing(_room)!.favorites, {'favorite'});
    },
  );

  test(
    'unread acknowledgements survive an offline restart and are confirmed by the desktop',
    () async {
      final socket = await pairAndWelcome();
      final row = {'id': '1', 'sessionKey': 'one', 'unseen': true};
      await socket.host({
        'type': 'agent.state',
        'completed': [row],
      });
      await _settleUntil(
        () => engine.store.agentEvents[_room]?.isNotEmpty == true,
      );
      await engine.handleCommand({'cmd': 'disconnect', 'room': _room});
      await engine.handleCommand({
        'cmd': 'markSeen',
        'room': _room,
        'ids': ['1'],
      });
      await engine.dispose();
      engine = await build();
      expect(engine.store.pairing(_room)!.pendingSeen, {'1'});
      await engine.handleCommand({'cmd': 'reconnect', 'room': _room});
      await _settle();
      final next = sockets.last;
      next
        ..relay('ready')
        ..relay('host_joined');
      await _settle();
      await next.host({'type': 'welcome'});
      await next.host({
        'type': 'agent.state',
        'completed': [row],
      });
      await _settleUntil(() => next.types.contains('agent.seen'));
      expect(next.sent.last['activityIds'], ['1']);
      expect(next.sent.last['readScope'], 'events');
      expect(engine.store.agentEvents[_room]!.single.unseen, isFalse);
      await next.host({
        'type': 'agent.state',
        'completed': [
          {...row, 'unseen': false},
        ],
      });
      await _settleUntil(
        () => engine.store.pairing(_room)!.pendingSeen.isEmpty,
      );
      expect(engine.store.pairing(_room)!.pendingSeen, isEmpty);
    },
  );
}
