import 'dart:async';
import 'dart:io';

import 'package:dingdong_link_protocol/dingdong_link_protocol.dart';
import 'package:dingdong_mobile/link/agent_event.dart';
import 'package:dingdong_mobile/link/companion_engine.dart';
import 'package:dingdong_mobile/link/companion_store.dart';
import 'package:flutter_test/flutter_test.dart';
import 'companion_engine_test.dart' show FakeSocket, RecordingNotifier;

const _a = 'AbCdEfGhIjKlMnOpQrStUv';
const _b = 'ZyXwVuTsRqPoNmLkJiHgFe';
const _secret = 'q2v9Jx0rTzM8bW1kLs7nPf4aYc6eHd3uGi5oRj2lKwE';

Map<String, Object?> row(int n, {bool done = false, bool completion = false}) =>
    {
      'id': 'delivery-$n',
      'activityId': '$n',
      'sessionKey': 'one',
      'source': 'Codex',
      'notificationKind': completion ? 'completion' : 'attention',
      'unseen': true,
      if (done) 'resolved': true,
      'completedAt': DateTime.utc(2026, 12, 20, 0, n).toIso8601String(),
    };

Future<void> until(bool Function() ready) async {
  final timer = Stopwatch()..start();
  while (!ready() && timer.elapsed < const Duration(seconds: 6)) {
    await Future<void>.delayed(const Duration(milliseconds: 15));
  }
  expect(ready(), true);
}

void main() {
  late Directory dir;
  late CompanionStore store;
  late CompanionEngine engine;
  late RecordingNotifier notifier;
  late Map<String, FakeSocket> sockets;
  List<AgentEvent> history([String room = _a]) => store.agentEvents[room] ?? [];
  Future<void> state(
    List<Map<String, Object?>> events, {
    List<String> resolved = const [],
    List<String> suspended = const [],
    int? generation,
    String room = _a,
  }) async {
    await sockets[room]!.host({
      'type': 'agent.state',
      'completed': events,
      'resolvedActivityIds': resolved,
      'suspendedActivityIds': suspended,
      if (generation != null)
        'generatedAt': DateTime.utc(
          2026,
          12,
          20,
          0,
          generation,
        ).toIso8601String(),
    });
  }

  Future<void> push(int id, {String room = _a}) async {
    await sockets[room]!.host({
      'type': 'agent.completed',
      ...row(id),
      'id': 'delivery-live-$id',
    });
  }

  Future<void> boot() async {
    sockets = {};
    engine = CompanionEngine(
      store: store,
      notifier: notifier,
      downloadDirectory: dir,
      snoozeDuration: const Duration(milliseconds: 380),
      emit: (_) {},
      connector: (uri) async {
        final room = uri.pathSegments.last;
        return sockets[room] = FakeSocket();
      },
    )..start();
    await until(() => sockets.length == 2);
    for (final sock in sockets.values) {
      sock
        ..relay('ready')
        ..relay('host_joined');
      await until(() => sock.sent.any((e) => e['type'] == 'hello'));
      await sock.host({
        'type': 'welcome',
        'host': {'name': 'Desktop'},
      });
      await until(() => sock.sent.any((e) => e['type'] == 'settings.update'));
    }
  }

  setUp(() async {
    dir = await Directory.systemTemp.createTemp('dingdong_lifecycle_');
    store = CompanionStore(File('${dir.path}/store.json'));
    for (final room in [_a, _b]) {
      store.pairings.add(
        PairingRecord(
          payload: DevicePairingPayload(
            room: room,
            secret: _secret,
            hostId: room,
            hostName: 'Desktop',
            relayUrl: Uri.parse('https://relay.example'),
          ),
          hostName: 'Desktop',
        ),
      );
    }
    notifier = RecordingNotifier();
    await boot();
  });
  tearDown(() async {
    await engine.dispose();
    await dir.delete(recursive: true);
  });

  test(
    'one resolved request leaves another, independently per computer',
    () async {
      await push(1);
      await push(2);
      await push(2, room: _b);
      await until(() => notifier.shown.length == 3);
      await state([row(2), row(1)], resolved: ['2']);
      await until(() => notifier.shown.length == 4);
      expect(notifier.shown.last.seenKey, '1');
      expect(notifier.quiet.last, true);
      expect(history(_b).single.actionable, true);
      expect(history().first.resolved, true);
      expect(history().first.unseen, false);
      expect(notifier.cleared, isEmpty);
      await state([row(3, completion: true), row(2), row(1, done: true)]);
      await until(() => notifier.cleared.isNotEmpty);
      expect(notifier.cleared.single, history().first.notificationTag(_a));
      expect(history().first.unseen, true);
      expect(history().where((e) => e.resolved), hasLength(2));
      expect(sockets[_a]!.sent.any((e) => e['type'] == 'agent.seen'), false);
    },
  );

  test(
    'permanent resolution survives a dropped history page, old snapshots, restart and delayed pushes',
    () async {
      await push(1);
      await until(() => notifier.shown.isNotEmpty);
      await state([], resolved: ['1', '2']);
      await until(() => notifier.cleared.isNotEmpty);
      await engine.dispose();
      store = await CompanionStore.load(store.file);
      expect(store.pairing(_a)!.resolvedActivityIds, containsAll(['1', '2']));
      await boot();
      await state([row(1), row(2)]);
      await push(2);
      await push(3);
      await until(() => history().length == 3);
      expect(history().where((e) => e.unseen).single.seenKey, '3');
      expect(notifier.shown.map((e) => e.seenKey), ['1', '3']);
      await state([row(3)], generation: 5);
      await state([row(2)], generation: 4, resolved: ['3']);
      await until(() => history().singleOrNull?.resolved == true);
      expect(history().single.seenKey, '3');
    },
  );

  test(
    'snapshot-only approval replaces the answered question without ringing',
    () async {
      final approval = {...row(1), 'summary': 'Approve a draft?'};
      final question = {...row(2), 'summary': 'Which format?'};
      await state([approval]);
      await until(() => history().isNotEmpty);
      expect(notifier.shown, isEmpty);
      expect(store.wasNotified('$_a|${history().single.occurrenceKey}'), false);
      await sockets[_a]!.host({'type': 'agent.completed', ...question});
      await until(() => notifier.shown.isNotEmpty);
      await state([question, approval], suspended: ['2']);
      await state([question, approval], resolved: ['2']);
      await push(1);
      await push(2);
      await state([
        {...row(3, completion: true), 'unseen': false},
        question,
        approval,
      ], generation: 5);
      await until(() => history().length == 3);
      expect(notifier.cleared, isEmpty);
      expect(notifier.shown.map((e) => e.seenKey), ['2', '1']);
      expect(notifier.quiet, [false, true]);
      expect(notifier.tags.toSet(), hasLength(1));
      expect(AgentThread.group(history()).single.unreadKeys, ['1']);
      expect(store.pairing(_a)!.postedRequests.values, ['1']);
      expect(sockets[_a]!.sent.any((e) => e['type'] == 'agent.seen'), false);
    },
  );

  test(
    'two offline requests share one quiet preview until both are handled',
    () async {
      await engine.dispose();
      final now = DateTime.now().toUtc();
      store.pairing(_a)!.lastSyncedAt = now.subtract(const Duration(hours: 1));
      await boot();
      final approval = <String, Object?>{
        ...row(1),
        'completedAt': now
            .subtract(const Duration(minutes: 3))
            .toIso8601String(),
      };
      final question = <String, Object?>{
        ...row(2),
        'completedAt': now
            .subtract(const Duration(minutes: 2))
            .toIso8601String(),
      };
      await state([question, approval]);
      await until(() => notifier.missed.isNotEmpty);
      expect(notifier.missed.single.single.seenKey, '2');
      await state([question, approval], suspended: ['2']);
      await state([question, approval], resolved: ['2']);
      await until(() => notifier.missed.length == 2);
      expect(notifier.missed.last.single.seenKey, '1');
      expect(notifier.missedRefresh, [false, true]);
      expect(notifier.missedCleared, isEmpty);
      expect(notifier.shown, isEmpty);
      await sockets[_a]!.host({'type': 'agent.completed', ...approval});
      await state([question, approval], resolved: ['1', '2']);
      await until(() => notifier.missedCleared.isNotEmpty);
      expect(notifier.missedCleared, [AgentEvent.missedTag(_a)]);
      expect(notifier.shown, isEmpty);
      expect(store.pairing(_a)!.missedKeys, isEmpty);
    },
  );

  test('new arrivals in a withdrawal snapshot can still alert once', () async {
    await push(1);
    await until(() => notifier.shown.isNotEmpty);
    await state([row(2), row(1)], resolved: ['1']);
    await push(2);
    await until(() => notifier.shown.length >= 2);
    expect(notifier.shown.map((e) => e.seenKey), ['1', '2']);
    expect(notifier.quiet, [false, false]);
  });

  test('late pushes cannot displace a newer pending request', () async {
    await push(3);
    await push(1);
    await push(2);
    await until(() => history().length == 3);
    await state([row(3), row(2), row(1)], resolved: ['1', '2']);
    await until(() => history().where((e) => e.resolved).length == 2);
    expect(notifier.shown.map((e) => e.seenKey), ['3']);
    expect(notifier.cleared, isEmpty);
    expect(AgentThread.group(history()).single.pendingAttention?.seenKey, '3');
  });

  test(
    'a new request replaces the same thread in a catch-up summary',
    () async {
      await engine.dispose();
      final now = DateTime.now().toUtc();
      store.pairing(_a)!.lastSyncedAt = now.subtract(const Duration(hours: 1));
      await boot();
      final missed = <String, Object?>{
        ...row(1),
        'completedAt': now
            .subtract(const Duration(minutes: 2))
            .toIso8601String(),
      };
      final other = <String, Object?>{
        ...row(2),
        'sessionKey': 'elsewhere',
        'completedAt': now
            .subtract(const Duration(minutes: 1))
            .toIso8601String(),
      };
      final request = <String, Object?>{
        ...row(3),
        'completedAt': now.toIso8601String(),
      };
      await state([missed, other]);
      await until(() => notifier.missed.isNotEmpty);
      expect(notifier.missed.single.length, 2);
      await state([request, missed, other]);
      await sockets[_a]!.host({'type': 'agent.completed', ...request});
      await until(() => notifier.shown.isNotEmpty);
      expect(notifier.shown.single.seenKey, '3');
      expect(notifier.missed.last.map((e) => e.seenKey), ['2']);
      expect(notifier.missedRefresh.last, true);
      expect(history().where((e) => e.unseen), hasLength(3));
    },
  );

  test(
    'tentative reply withdraws now, restores once after a failure, and cannot undo a resolution',
    () async {
      await push(1);
      await until(() => notifier.shown.isNotEmpty);
      await state([row(1)], suspended: ['1']);
      await until(() => notifier.cleared.isNotEmpty);
      final suspended = history().single;
      expect(suspended.unseen, true);
      expect(suspended.actionable, false);
      await state([row(1)]);
      await state([row(1)]);
      await until(() => notifier.shown.length == 2);
      await state([row(1)], suspended: ['1']);
      await state([row(1)], resolved: ['1']);
      await state([row(1)]);
      await push(2);
      await until(() => history().first.seenKey == '2');
      expect(notifier.shown.map((e) => e.seenKey), ['1', '1', '2']);
    },
  );

  test('snooze is occurrence-scoped, wakes once and never approves', () async {
    await state([row(1)]);
    await push(1);
    await until(() => notifier.shown.isNotEmpty);
    final token = history().single.actionToken(_a);
    await engine.handleCommand({'cmd': 'snooze', 'token': token});
    expect(notifier.cleared, hasLength(1));
    expect(history().single.unseen, true);
    await until(() => notifier.shown.length == 2);
    expect(store.pairing(_a)!.snoozedUntil, isEmpty);
    await push(2);
    await until(() => notifier.shown.length == 3);
    await engine.handleCommand({'cmd': 'snooze', 'token': token});
    expect(notifier.cleared, hasLength(1));
    await engine.handleCommand({
      'cmd': 'snooze',
      'token': history().first.actionToken(_a),
    });
    await state([row(2), row(1)], resolved: ['2']);
    await until(() => history().first.resolved);
    final count = notifier.shown.length;
    await Future<void>.delayed(const Duration(milliseconds: 510));
    expect(notifier.shown.length, count);
    expect(sockets[_a]!.sent.any((e) => e['type'] == 'agent.seen'), false);
  });

  test('a stalled Android post cannot delay a different thread', () async {
    final posting = Completer<void>();
    final release = Completer<void>();
    notifier.beforeShow = () {
      if (!posting.isCompleted) {
        posting.complete();
        return release.future;
      }
      return Future<void>.value();
    };
    await push(1);
    await posting.future.timeout(const Duration(seconds: 5));
    try {
      await sockets[_a]!.host({
        'type': 'agent.completed',
        ...row(2),
        'sessionKey': 'other',
      });
      await until(() => notifier.shown.isNotEmpty);
      expect(notifier.shown.first.seenKey, '2');
      await state(
        [
          row(1),
          {...row(2), 'sessionKey': 'other'},
        ],
        resolved: ['1'],
      );
      await until(() => history().last.resolved);
      expect(notifier.cleared, isEmpty);
    } finally {
      release.complete();
    }
    await until(() => notifier.cleared.isNotEmpty);
    expect(notifier.cleared.single, notifier.shown.last.notificationTag(_a));
  });

  test('a snooze survives restart but waits for a fresh snapshot', () async {
    await state([row(1)]);
    await push(1);
    await until(() => notifier.shown.isNotEmpty);
    await engine.handleCommand({
      'cmd': 'snooze',
      'token': history().first.actionToken(_a),
    });
    await engine.dispose();
    store = await CompanionStore.load(store.file);
    expect(store.pairing(_a)!.snoozedUntil, isNotEmpty);
    await boot();
    await Future<void>.delayed(const Duration(milliseconds: 510));
    expect(notifier.shown, hasLength(1));
    await state([row(1)], resolved: ['1']);
    await until(() => history().first.resolved);
    expect(notifier.shown, hasLength(1));
    expect(store.pairing(_a)!.snoozedUntil, isEmpty);
  });

  test(
    'silencing an alert category prevents wake-ups without marking read',
    () async {
      await state([row(1)]);
      await push(1);
      await until(() => notifier.shown.isNotEmpty);
      await engine.handleCommand({
        'cmd': 'snooze',
        'token': history().first.actionToken(_a),
      });
      await engine.handleCommand({'cmd': 'alerts', 'attention': false});
      await until(() => store.pairing(_a)!.snoozedUntil.isEmpty);
      expect(history().single.unseen, true);
      expect(notifier.shown, hasLength(1));
    },
  );

  test(
    'a resolution clears an Android notification even after its page was evicted',
    () async {
      await push(1);
      await until(() => notifier.shown.isNotEmpty);
      await state([]);
      await until(() => history().isEmpty);
      expect(notifier.cleared, isEmpty);
      await engine.dispose();
      store = await CompanionStore.load(store.file);
      await boot();
      await state([], resolved: ['1']);
      await until(() => notifier.cleared.isNotEmpty);
      expect(notifier.cleared.single, notifier.tags.single);
      expect(store.pairing(_a)!.postedRequests, isEmpty);
    },
  );
}
