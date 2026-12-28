import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:dingdong_link_protocol/dingdong_link_protocol.dart';

import '../l10n/language.dart';
import 'agent_event.dart';
import 'clipboard_item.dart';
import 'companion_store.dart';
import 'relay_peer.dart';
import 'text_boundaries.dart';

part 'agent_reminders.dart';

/// Posts Agent reminders; implemented with flutter_local_notifications in
/// the service isolate and with a recorder in tests.
abstract interface class AgentNotifier {
  Future<void> show(
    AgentEvent event, {
    required String hostName,
    required String room,
    int count = 1,
    bool quietUpdate = false,
  });

  Future<void> clear(AgentEvent event, {required String room});

  /// One quiet summary for reminders missed while this phone was offline.
  Future<void> showMissed(
    List<AgentEvent> events, {
    required String hostName,
    required String room,
    bool refreshOnly = false,
  });

  Future<void> clearMissed({required String room});
}

/// Optional support for notifications whose activity has already paged out.
abstract interface class TaggedNotifications {
  Future<void> clearTag(String tag);
}

/// Missed reminders older than this are left in the list without a summary.
const Duration missedReminderWindow = Duration(hours: 24);

/// Limits shared with the PWA and the desktop (`docs/app/app.js`,
/// `device_link_controller.dart`).
const int maximumTextBytes = 128 * 1024;
const int maximumFileBytes = 25 * 1024 * 1024;
const int fileChunkBytes = 32 * 1024;
const Duration fileRequestTimeout = Duration(seconds: 30);

final class _ComputerSession {
  _ComputerSession(this.record);

  final PairingRecord record;
  RelayPeer? peer;
  LinkState state = LinkState.offline;
  final List<ClipboardItem> items = <ClipboardItem>[];
  List<AgentRun> runs = <AgentRun>[];
  DateTime? lastSyncAt;
  bool sending = false;
  final Map<String, _Download> downloads = <String, _Download>{};
  final Map<String, ClipboardItem> pendingFileRequests = {};
  final Set<String> completedTransfers = {};

  /// The desktop answers a request it cannot serve with nothing at all, so a
  /// request that never starts is cleared after [fileRequestTimeout].
  final Map<String, Timer> fileRequestTimers = <String, Timer>{};

  /// Reminder kinds the computer says it pushes to phones (`agentDelivery`
  /// in `welcome` and `agent.state`); null until a newer desktop says.
  Map<String, Object?>? agentDelivery;

  /// Set on `welcome`: the first `agent.state` after it is checked for
  /// reminders missed since [catchUpSince].
  bool awaitingCatchUp = false;
  DateTime? catchUpSince;
  DateTime? lastStateAt;

  /// Delay of the last live reminder, for the status line.
  Duration? lastReminderDelay;
  DateTime? lastReminderAt;
}

final class _Download {
  _Download({
    required this.itemId,
    required this.name,
    required this.size,
    required this.mime,
    required this.file,
    required this.sink,
  });

  final String? itemId;
  final String name;
  final int size;
  final String mime;
  final File file;
  final IOSink sink;
  Timer? idle;
  int received = 0;
  int nextIndex = 0;
}

/// The single owner of relay sockets, state and reminders. It runs inside
/// the foreground-service isolate; the UI isolate only renders [snapshot]s
/// and sends commands to [handleCommand].
final class CompanionEngine {
  CompanionEngine({
    required this.store,
    required this.notifier,
    required this.downloadDirectory,
    this.downloadTimeout = fileRequestTimeout,
    required this._emit,
    this._onSummary,
    this._onEmpty,
    this._connector = connectIoSocket,
    this._defaultDeviceName,
    this.words = DingLanguage.zh,
    this.snoozeDuration = const Duration(minutes: 10),
  });

  final CompanionStore store;
  final AgentNotifier notifier;
  final Directory downloadDirectory;
  final Duration downloadTimeout;
  final Duration snoozeDuration;
  Timer? _wakeTimer;
  bool _disposed = false;
  final void Function(Map<String, Object?> event) _emit;
  final void Function(String summary)? _onSummary;

  /// Called when no computer is paired any more, so the service can stop.
  final void Function()? _onEmpty;
  final LinkSocketConnector _connector;
  final String? _defaultDeviceName;
  DingLanguage words;
  final Map<String, _ComputerSession> _sessions = <String, _ComputerSession>{};
  // Tokens are generated per in-memory object. Replacing an item with the
  // same id (or reconnecting a computer) invalidates earlier text requests.
  final _clipVersions = Expando<String>();
  final Map<String, Future<void>> _notificationJobs = {};
  final Random _random = Random.secure();
  Timer? _snapshotTimer;

  String get deviceName =>
      store.deviceName ?? _defaultDeviceName ?? words.androidPhone;

  void start() {
    for (final PairingRecord record in store.pairings) {
      _attach(record);
    }
    _publish();
  }

  Future<void> dispose() async {
    _disposed = true;
    _wakeTimer?.cancel();
    _snapshotTimer?.cancel();
    for (final _ComputerSession session in _sessions.values) {
      _cancelFileRequests(session);
      await session.peer?.close();
    }
    for (final job in _notificationJobs.values.toList()) {
      await job.catchError((Object _) {});
    }
    // A stop right after an event must not drop its queued save.
    await store.flush();
  }

  void _cancelFileRequests(_ComputerSession session) {
    for (final Timer timer in session.fileRequestTimers.values) {
      timer.cancel();
    }
    session.fileRequestTimers.clear();
    session.pendingFileRequests.clear();
    for (final download in session.downloads.values) {
      unawaited(_discard(download));
    }
    session.downloads.clear();
  }

  bool get hasPairings => store.pairings.isNotEmpty;

  /// Called when Android reports a usable network again.
  void networkAvailable() {
    for (final _ComputerSession session in _sessions.values) {
      session.peer?.networkAvailable();
    }
  }

  /// Called when Android reports a different network than before.
  void networkChanged() {
    for (final _ComputerSession session in _sessions.values) {
      session.peer?.networkChanged();
    }
  }

  /// Watchdog from the foreground service's repeat event.
  void tick() {
    for (final _ComputerSession session in _sessions.values) {
      session.peer?.tick();
    }
    _scheduleWake();
  }

  void _attach(PairingRecord record) {
    final _ComputerSession session = _ComputerSession(record);
    _sessions[record.room] = session;
    if (!record.manualDisconnect) _connect(session);
  }

  void _connect(_ComputerSession session) {
    final PairingRecord record = session.record;
    final RelayPeer peer = RelayPeer(
      pairing: record.payload,
      connector: _connector,
      hello: () => <String, Object?>{
        'type': 'hello',
        'device': <String, Object?>{
          'id': store.deviceId,
          'name': deviceName,
          'kind': 'phone',
          'platform': 'android',
        },
        'vibrationEnabled': record.vibrationEnabled,
        'agentNotificationsEnabled': record.agentNotificationsEnabled,
        'agentNotificationKinds': store.agentNotificationKinds(),
      },
      settings: () => <String, Object?>{
        'vibrationEnabled': record.vibrationEnabled,
        'agentNotificationsEnabled': record.agentNotificationsEnabled,
        'agentNotificationKinds': store.agentNotificationKinds(),
      },
      onState: (LinkState state) => _stateChanged(session, state),
      onMessage: (Map<String, Object?> message) =>
          _handleMessage(session, message),
    );
    session.peer = peer;
    peer.connect();
    if (_connector == connectIoSocket) {
      unawaited(_probeRelayHeartbeat(peer, record.payload.relayUrl));
    }
  }

  static final Map<String, Future<bool>> _heartbeatSupport =
      <String, Future<bool>>{};

  /// Newer relays answer "ping" themselves and say so in /v1/config.
  Future<void> _probeRelayHeartbeat(RelayPeer peer, Uri relay) async {
    final String key = relay.toString();
    final Future<bool> support = _heartbeatSupport[key] ??= () async {
      final HttpClient client = HttpClient()
        ..connectionTimeout = const Duration(seconds: 8);
      try {
        final HttpClientRequest request = await client.getUrl(
          relay.resolve('v1/config'),
        );
        final HttpClientResponse response = await request.close().timeout(
          const Duration(seconds: 8),
        );
        if (response.statusCode != 200) return false;
        final Object? config = jsonDecode(
          await utf8.decoder.bind(response).join(),
        );
        return config is Map &&
            config['heartbeat'] is Map &&
            (config['heartbeat'] as Map)['request'] == relayHeartbeatRequest;
      } on Object {
        return false;
      } finally {
        client.close(force: true);
      }
    }();
    final bool supported = await support;
    if (!supported) _heartbeatSupport.removeWhere((String k, _) => k == key);
    peer.relayHeartbeat = supported;
  }

  void _stateChanged(_ComputerSession session, LinkState state) {
    session.state = state;
    if (state != LinkState.connected) {
      session.lastReminderAt = null;
      session.lastReminderDelay = null;
      // Like the PWA: the computer's clipboard is not cached while offline.
      session.items.clear();
      session.runs = <AgentRun>[];
      session.lastSyncAt = null;
      _cancelFileRequests(session);
    }
    _scheduleWake();
    _publish();
  }

  Future<void> _handleMessage(
    _ComputerSession session,
    Map<String, Object?> message,
  ) async {
    if (_sessions[session.record.room] != session) return;
    if (message['type'] == 'agent.state') {
      final generatedAt = DateTime.tryParse('${message['generatedAt'] ?? ''}');
      if (generatedAt != null) {
        if (session.lastStateAt?.isAfter(generatedAt) == true) {
          // A stale page may carry a permanent resolution absent from the
          // newer, bounded page. Never restore its older pending states.
          final ids = _resolvedIds(message);
          if (ids.isNotEmpty) {
            await _resolveOnly(session, ids);
            _publish(immediate: true);
          }
          return;
        }
        session.lastStateAt = generatedAt;
      }
    }
    final DateTime? previousSync = session.record.lastSyncedAt;
    // A connection can drop after the welcome and clipboard sync but before
    // AI history arrives. Keep the previous point in time until catch-up.
    if (message['type'] != 'welcome' &&
        (!session.awaitingCatchUp || message['type'] == 'agent.state')) {
      session.record.lastSyncedAt = DateTime.now().toUtc();
    }
    switch (message['type']) {
      case 'welcome':
        session.lastReminderAt = null;
        session.lastReminderDelay = null;
        session.awaitingCatchUp = true;
        session.catchUpSince = previousSync;
        session.lastStateAt = null;
        session.agentDelivery = null;
        _readAgentDelivery(session, message);
        final Object? host = message['host'];
        if (host is Map) {
          bool changed = false;
          final Object? rawName = host['name'];
          if (rawName is String) {
            final String name = rawName.trim();
            if (name.isNotEmpty && name != session.record.hostName) {
              final visible = textPrefix(name, 80);
              if (visible.isNotEmpty) session.record.hostName = visible;
              changed = true;
            }
          }
          // Computers send Dart's Platform.operatingSystem, e.g. "windows".
          final Object? platform = host['platform'];
          if (platform is String &&
              _platformPattern.hasMatch(platform) &&
              platform != session.record.hostPlatform) {
            session.record.hostPlatform = platform;
            changed = true;
          }
          if (changed) await store.save();
        }
        unawaited(store.save());
      case 'clipboard.snapshot':
        final previous = {for (final item in session.items) item.id: item};
        final refreshed = <String, ClipboardItem>{};
        for (final Object? value
            in message['items'] as List? ?? const <Object?>[]) {
          final ClipboardItem? item = ClipboardItem.parse(value);
          if (item == null || refreshed[item.id]?.sensitive == true) continue;
          final old = previous[item.id];
          refreshed[item.id] = old != null && old.sameRevision(item)
              ? old
              : item;
        }
        session.items
          ..clear()
          ..addAll(refreshed.values);
        _cancelChangedFiles(session);
        session.lastSyncAt = DateTime.now();
      case 'clipboard.upsert':
        final ClipboardItem? item = ClipboardItem.parse(message['item']);
        if (item == null) return;
        final previous = session.items
            .where((e) => e.id == item.id)
            .firstOrNull;
        session.items.removeWhere((ClipboardItem e) => e.id == item.id);
        session.items.insert(
          0,
          previous != null && previous.sameRevision(item) ? previous : item,
        );
        if (session.items.length > 50) session.items.removeLast();
        _cancelChangedFiles(session);
        session.lastSyncAt = DateTime.now();
        if (message['manual'] == true && message['snapshot'] != true) {
          _toast(words.received(session.record.label));
        }
      case 'request.rejected':
        _toast(
          message['code'] == 'text_too_large'
              ? words.textLimit
              : words.rejected,
        );
      case 'agent.completed':
        await _receiveAgentEvent(session, message);
        _publish(immediate: true);
        return;
      case 'agent.state':
        _readAgentDelivery(session, message);
        await _receiveAgentState(session, message);
        _publish(immediate: true);
        return;
      case 'file.start':
        await _beginDownload(session, message);
      case 'file.chunk':
        await _downloadChunk(session, message);
      case 'file.end':
        await _finishDownload(session, message);
    }
    _publish();
  }

  void _readAgentDelivery(
    _ComputerSession session,
    Map<String, Object?> message,
  ) {
    final Object? delivery = message['agentDelivery'];
    if (delivery is Map) {
      session.agentDelivery = <String, Object?>{
        'completion': delivery['completion'] != false,
        'attention': delivery['attention'] != false,
        'clipboardOnly': delivery['clipboardOnly'] == true,
      };
    }
  }

  /// Platform calls can overlap with UI commands. Keep a cancellation
  /// behind an in-flight Android post for the same room and conversation.
  /// Distinct conversations never need to wait for each other.
  Future<void> _notifyInOrder(
    String tag,
    Future<void> Function() operation,
  ) async {
    final previous = _notificationJobs[tag] ?? Future<void>.value();
    final next = previous.then<void>(
      (_) => operation(),
      onError: (Object _) => operation(),
    );
    _notificationJobs[tag] = next;
    try {
      await next;
    } finally {
      if (identical(_notificationJobs[tag], next)) {
        // The removed Future is the one already awaited above.
        unawaited(_notificationJobs.remove(tag));
      }
    }
  }

  Future<void> _clearReminder(AgentEvent event, String room) =>
      _notifyInOrder(event.notificationTag(room), () async {
        await notifier.clear(event, room: room);
        store.pairing(room)?.postedRequests.remove(event.notificationTag(room));
      });

  Future<void> _clearMissed(String room) => _notifyInOrder(
    AgentEvent.missedTag(room),
    () => notifier.clearMissed(room: room),
  );

  bool _allowsAlert(_ComputerSession session, AgentKind kind) =>
      session.record.agentNotificationsEnabled &&
      session.agentDelivery?['clipboardOnly'] != true &&
      session.agentDelivery?[kind.name] != false &&
      store.alertsFor(kind);

  Future<void> _receiveAgentEvent(
    _ComputerSession session,
    Map<String, Object?> message,
  ) async {
    final parsed = AgentEvent.parse(message)?.receivedNow();
    if (parsed == null) return;
    final record = session.record;
    if (parsed.resolved) {
      await _resolveOnly(session, {parsed.seenKey});
      return;
    }
    if (record.resolvedActivityIds.contains(parsed.seenKey)) return;
    final event = _withStatus(record, parsed);
    final List<AgentEvent> events = store.agentEvents.putIfAbsent(
      session.record.room,
      () => <AgentEvent>[],
    );
    final room = session.record.room;
    final occurrence = '$room|${event.occurrenceKey}';
    final delivery = '$room|id:${event.id}';
    // A transport retry can have a different message id. Do not let it
    // displace the original occurrence in the bounded history of alerts.
    if (store.wasNotified(delivery) || store.wasNotified(occurrence)) return;
    store
      ..markNotified(delivery)
      ..markNotified(occurrence);
    session.lastReminderAt = null;
    session.lastReminderDelay = null;
    // A snapshot can precede its live copy. Opening that snapshot on this
    // phone or elsewhere must not let the live copy resurrect the alert.
    if (session.record.pendingSeen.contains(event.seenKey) ||
        events.any((e) => e.seenKey == event.seenKey && !e.unseen)) {
      await store.save();
      return;
    }
    final previous = events.where(
      (entry) =>
          entry.seenKey != event.seenKey && entry.threadKey == event.threadKey,
    );
    // Live messages can arrive out of order. Use the same chronology as the
    // inbox, so a second delayed packet cannot replace a newer request.
    final previousEvent = AgentThread.group(previous).firstOrNull?.latest;
    final preserveRequest =
        !event.needsAttention &&
        _allowsAlert(session, AgentKind.attention) &&
        previous.any((e) => e.actionable && !e.silent);
    final count = previous.where((e) => e.unseen && !e.suspended).length + 1;
    events.removeWhere((AgentEvent e) => e.seenKey == event.seenKey);
    events.insert(0, event);
    _trimEvents(events);
    // Persist concurrently. The socket processes frames in order, and a
    // storage flush must not block a newly-arrived withdrawal.
    unawaited(store.save());
    if (_sessions[room] != session ||
        !_allowsAlert(session, event.kind) ||
        !events.contains(event) ||
        !event.unseen ||
        event.suspended ||
        record.snoozedUntil.containsKey(event.occurrenceKey) ||
        preserveRequest ||
        (event.silent && !event.merged)) {
      return;
    }
    final previousTime = previousEvent?.completedAt;
    final currentTime = event.completedAt;
    if (currentTime != null &&
        previousTime != null &&
        currentTime.isBefore(previousTime)) {
      return;
    }
    // Newer desktops explicitly label merged updates. For older desktops
    // use the same two-minute rule for completions, never for user requests.
    final legacyMerge =
        event.sessionKey == null &&
        !event.needsAttention &&
        previousEvent != null &&
        previousEvent.unseen &&
        !previousEvent.needsAttention &&
        previousTime != null &&
        currentTime != null &&
        currentTime.difference(previousTime) < const Duration(minutes: 2);
    // Completion time can precede transmission by hours. Only report an
    // observable transport interval on the current live connection. This
    // says nothing about Android displaying a notification or playing a sound.
    final sent = event.sentAt;
    final received = event.receivedAt;
    if (session.state == LinkState.connected &&
        !event.silent &&
        !event.merged &&
        !legacyMerge &&
        sent != null &&
        received != null &&
        !received.isBefore(sent)) {
      session.lastReminderAt = received;
      session.lastReminderDelay = received.difference(sent);
    }
    record.trackPost(event, quiet: event.merged || legacyMerge);
    if (!event.merged && !legacyMerge && record.missedKeys.isNotEmpty) {
      // A fresh card supersedes only this conversation's offline preview.
      // Other computers, other conversations and read receipts stay intact.
      unawaited(
        _syncMissed(
          session,
          liveThread: event.threadKey,
        ).catchError((Object _) {}),
      );
    }
    // Keep the relay free to process a cancellation or a different chat
    // even when the Android plugin is still posting this notification.
    unawaited(
      _notifyInOrder(event.notificationTag(room), () async {
        final stillCurrent =
            store.agentEvents[room]?.any(
              (e) =>
                  e.occurrenceKey == event.occurrenceKey &&
                  e.unseen &&
                  !e.suspended &&
                  !e.resolved &&
                  (!e.silent || e.merged),
            ) ==
            true;
        if (_disposed ||
            _sessions[room] != session ||
            !stillCurrent ||
            !_allowsAlert(session, event.kind) ||
            record.snoozedUntil.containsKey(event.occurrenceKey)) {
          return;
        }
        await notifier.show(
          event,
          hostName: record.label,
          room: room,
          count: count,
          quietUpdate: event.merged || legacyMerge,
        );
      }).catchError((Object _) {
        // System notification permissions can change during a delivery. The
        // inbox stays usable and a failed platform call cannot stall the link.
      }),
    );
  }

  Future<void> _receiveAgentState(
    _ComputerSession session,
    Map<String, Object?> message,
  ) async {
    final record = session.record;
    final room = record.room;
    final before = store.agentEvents[room] ?? const <AgentEvent>[];
    final resolved = _resolvedIds(message);
    for (final key in resolved) {
      record.resolve(key);
    }
    final priorSuspended = {...record.suspendedActivityIds};
    if (message['suspendedActivityIds'] case final List ids) {
      record.suspendedActivityIds
        ..clear()
        ..addAll(
          ids
              .whereType<String>()
              .where(
                (id) =>
                    id.isNotEmpty &&
                    id.length <= 200 &&
                    !record.resolvedActivityIds.contains(id),
              )
              .take(512),
        );
    }
    if (message['running'] is List) {
      session.runs = <AgentRun>[
        for (final Object? value
            in message['running'] as List? ?? const <Object?>[])
          ?AgentRun.parse(value),
      ];
    }
    final List<AgentEvent> completed = message['completed'] is! List
        ? before
        : <AgentEvent>[
            for (final Object? value
                in message['completed'] as List? ?? const <Object?>[])
              if (value is Map)
                ?AgentEvent.parse(Map<String, Object?>.from(value)),
          ];
    // Like the PWA, the desktop's list replaces the history (it is
    // authoritative for what exists and what was seen). History never posts
    // notifications.
    // If a desktop has both a live copy and the persisted activity, use the
    // read receipt for that occurrence regardless of their order.
    final byOccurrence = <String, AgentEvent>{};
    for (final raw in completed) {
      final event = _withStatus(record, raw);
      final key = event.occurrenceKey;
      if (byOccurrence[key]?.unseen != false) byOccurrence[key] = event;
    }
    final List<AgentEvent> history = byOccurrence.values.toList()
      ..sort(
        (AgentEvent a, AgentEvent b) => (b.completedAt ?? DateTime(0))
            .compareTo(a.completedAt ?? DateTime(0)),
      );
    final pending = session.record.pendingSeen;
    for (var i = 0; i < history.length; i++) {
      final event = history[i];
      if (!event.unseen) pending.remove(event.seenKey);
      if (pending.contains(event.seenKey)) {
        history[i] = event.copyWith(unseen: false);
      }
    }
    _trimEvents(history);
    store.agentEvents[room] = history;
    _removeObsoleteSnoozes(session);
    await _syncReadNotifications(session, AgentThread.group(before));
    await _resumeSuspended(session, priorSuspended);
    // Don't mark these as notified: the desktop broadcasts agent.state
    // (already listing a new activity) just before agent.completed with the
    // same id, and that reminder must still alert.
    final catchingUp = session.awaitingCatchUp;
    if (catchingUp) {
      session.awaitingCatchUp = false;
      await _flushSeen(session);
    }
    await _syncMissed(session, catchingUp: catchingUp);
    _scheduleWake();
    unawaited(store.save());
  }

  /// Reminders that completed while this phone was offline (killed by the
  /// system, no network, or the computer could not reach it) get one quiet
  /// summary when the connection returns, instead of silently appearing in
  /// the list hours later. History from before the last connection, seen
  /// items and kinds the user turned off are left alone.
  Future<void> _syncMissed(
    _ComputerSession session, {
    bool catchingUp = false,
    String? liveThread,
  }) async {
    final DateTime? since = catchingUp ? session.catchUpSince : null;
    final keys = session.record.missedKeys;
    if (since == null && keys.isEmpty) return;
    final DateTime now = DateTime.now();
    final room = session.record.room;
    if (_sessions[room] != session) return;
    final history = store.agentEvents[room] ?? const <AgentEvent>[];
    final eligible = history.where(
      (event) =>
          event.threadKey != liveThread &&
          event.unseen &&
          !event.silent &&
          !event.suspended &&
          !session.record.snoozedUntil.containsKey(event.occurrenceKey) &&
          _allowsAlert(session, event.kind),
    );
    final before = keys.length;
    keys.retainAll(eligible.map((e) => e.occurrenceKey));
    final removed = keys.length != before;
    final List<AgentEvent> missed = <AgentEvent>[
      for (final AgentEvent event in eligible)
        if (since != null &&
            event.completedAt != null &&
            event.completedAt!.isAfter(since) &&
            now.difference(event.completedAt!) < missedReminderWindow &&
            // The desktop sends a live reminder only once; one completing in
            // the same moment as the reconnect may still follow this state.
            now.difference(event.completedAt!) > const Duration(seconds: 5) &&
            !keys.contains(event.occurrenceKey) &&
            !store.wasNotified('$room|${event.occurrenceKey}'))
          event,
    ];
    if (!removed && missed.isEmpty) return;
    for (final AgentEvent event in missed) {
      keys.add(event.occurrenceKey);
      store.markNotified('$room|${event.occurrenceKey}');
    }
    if (keys.isEmpty) {
      await _clearMissed(room);
      return;
    }
    final remaining = eligible.where((e) => keys.contains(e.occurrenceKey));
    final previews = AgentThread.group(
      remaining,
    ).map((thread) => thread.preview).toList();
    await _notifyInOrder(
      AgentEvent.missedTag(room),
      () => notifier.showMissed(
        previews,
        hostName: session.record.label,
        room: room,
        refreshOnly: missed.isEmpty,
      ),
    );
  }

  void _trimEvents(List<AgentEvent> events) {
    const limit = CompanionStore.maximumEventsPerComputer;
    if (events.length <= limit) return;
    // Give each session a slot first, then keep other independent requests
    // before ordinary completions. Preserve the order and storage cap.
    final protected = <String>{};
    final keep = <AgentEvent>{};
    for (final event in events) {
      if (event.unseen &&
          event.needsAttention &&
          protected.add(event.threadKey)) {
        keep.add(event);
        if (keep.length == limit) break;
      }
    }
    for (final event in events) {
      if (keep.length == limit) break;
      if (event.unseen && event.needsAttention) keep.add(event);
    }
    for (final event in events) {
      if (keep.length == limit) break;
      keep.add(event);
    }
    events.retainWhere(keep.contains);
  }

  // ---- Commands from the UI isolate ----

  Future<void> handleCommand(Map<String, Object?> command) async {
    final String? room = command['room'] as String?;
    final _ComputerSession? session = room == null ? null : _sessions[room];
    try {
      switch (command['cmd']) {
        case 'searchClips':
        case 'readClip':
          _lookupClipboard(session, command);
          return;
        case 'snapshot':
          _publish(immediate: true);
        case 'language':
          words = DingLanguage.parse(command['code']);
        case 'pair':
          await _pair(
            command['link']! as String,
            command['deviceName'] as String?,
          );
        case 'select':
          if (session != null) {
            store.activeRoom = room;
            await store.save();
          }
        case 'remove':
          if (session != null) await _remove(session);
        case 'disconnect':
          if (session != null) {
            session.record.manualDisconnect = true;
            await store.save();
            await session.peer?.close();
            session.peer = null;
            _stateChanged(session, LinkState.disconnected);
          }
        case 'reconnect':
          if (session != null) {
            session.record.manualDisconnect = false;
            await store.save();
            final RelayPeer? peer = session.peer;
            if (peer == null) {
              _connect(session);
            } else {
              peer.nudge();
            }
          }
        case 'settings':
          if (session != null) await _updateSettings(session, command);
        case 'alerts':
          await _updateAlerts(command);
        case 'remark':
          if (session != null) {
            final String remark = (command['remark'] as String? ?? '').trim();
            session.record.remark = textPrefix(remark, 40);
            await store.save();
          }
        case 'sendText':
          if (session != null) {
            await _sendText(session, command['text']! as String);
          }
        case 'sendFile':
          if (session != null) {
            await _sendFile(
              session,
              File(command['path']! as String),
              command['name']! as String,
              command['mime'] as String? ?? 'application/octet-stream',
            );
          }
        case 'requestFile':
          if (session != null) {
            await _requestFile(
              session,
              command['itemId']! as String,
              command['version'],
            );
          }
        case 'favorite':
          if (session != null) {
            final itemId = command['itemId'];
            if (itemId is String &&
                session.items.any((i) => i.id == itemId && !i.sensitive)) {
              session.record.setFavorite(itemId, command['value'] == true);
              await store.save();
            }
          }
        case 'copy':
          if (session != null) _copy(session, command['itemId']! as String);
        case 'snooze':
          final token = command['token'];
          if (token is String) await _snooze(token);
        case 'markSeen':
          if (session != null) {
            await _markSeen(session, (command['ids']! as List).cast<String>());
          }
        case 'test':
          await notifier.show(
            _testEvent(
              command['kind'] == 'attention'
                  ? AgentKind.attention
                  : AgentKind.completion,
            ),
            hostName: words.testPhone,
            room: 'local-test',
          );
      }
    } on FormatException {
      _toast(words.badPairingLink);
    } on RelaySendFailure catch (failure) {
      _toast(
        failure == RelaySendFailure.offline
            ? words.offlinePeer
            : words.connectionChanged,
      );
    } on Object catch (error) {
      _toast(error is StateError ? error.message : words.operationFailed);
    }
    _publish(immediate: true);
    if (store.pairings.isEmpty &&
        (command['cmd'] == 'remove' || command['cmd'] == 'pair')) {
      _onEmpty?.call();
    }
  }

  Future<void> _pair(String link, String? name) async {
    final DevicePairingPayload payload = DevicePairingPayload.parseInput(link);
    if (name != null && name.trim().isNotEmpty) {
      final String trimmed = name.trim();
      final visible = textPrefix(trimmed, 32);
      if (visible.isNotEmpty) store.deviceName = visible;
    }
    final _ComputerSession? existing = _sessions[payload.room];
    if (existing != null) await _remove(existing, save: false);
    // One room per computer: a re-scan from the same desktop replaces it.
    for (final _ComputerSession other in _sessions.values.toList()) {
      if (other.record.payload.hostId == payload.hostId) {
        await _remove(other, save: false);
      }
    }
    final PairingRecord record = PairingRecord(
      payload: payload,
      hostName: payload.hostName,
    );
    store.pairings.add(record);
    store.activeRoom = record.room;
    await store.save();
    _attach(record);
  }

  Future<void> _remove(_ComputerSession session, {bool save = true}) async {
    _sessions.remove(session.record.room);
    _scheduleWake();
    _cancelFileRequests(session);
    await session.peer?.close();
    store.pairings.removeWhere(
      (PairingRecord p) => p.room == session.record.room,
    );
    final history = store.agentEvents.remove(session.record.room);
    if (session.record.missedKeys.isNotEmpty) {
      await _clearMissed(session.record.room);
    }
    if (history != null) {
      for (final thread in AgentThread.group(history)) {
        await _clearReminder(thread.latest, session.record.room);
      }
    }
    if (store.activeRoom == session.record.room) {
      store.activeRoom = store.pairings.isEmpty
          ? null
          : store.pairings.first.room;
    }
    if (save) await store.save();
  }

  Future<void> _updateSettings(
    _ComputerSession session,
    Map<String, Object?> command,
  ) async {
    final Object? agent = command['agentNotificationsEnabled'];
    final Object? vibration = command['vibrationEnabled'];
    if (agent is bool) session.record.agentNotificationsEnabled = agent;
    if (vibration is bool) session.record.vibrationEnabled = vibration;
    await _syncMissed(session);
    await store.save();
    if (session.peer?.isConnected == true) {
      await session.peer!.send(<String, Object?>{
        'type': 'settings.update',
        'agentNotificationsEnabled': session.record.agentNotificationsEnabled,
        'vibrationEnabled': session.record.vibrationEnabled,
        'agentNotificationKinds': store.agentNotificationKinds(),
        'transportPreference': 'serviceRelay',
      });
    }
  }

  Future<void> _updateAlerts(Map<String, Object?> command) async {
    final Object? enabled = command['enabled'];
    final Object? completion = command['completion'];
    final Object? attention = command['attention'];
    if (enabled is bool) store.alertsEnabled = enabled;
    if (completion is bool) store.completionAlertsEnabled = completion;
    if (attention is bool) store.attentionAlertsEnabled = attention;
    for (final session in _sessions.values.toList()) {
      await _syncMissed(session);
    }
    await store.save();
    // Computers stop pushing kinds this phone turned off, so a PWA-style
    // background push never rings for them either.
    for (final _ComputerSession session in _sessions.values) {
      final RelayPeer? peer = session.peer;
      if (peer == null || !peer.isConnected) continue;
      try {
        await peer.send(<String, Object?>{
          'type': 'settings.update',
          'agentNotificationsEnabled': session.record.agentNotificationsEnabled,
          'vibrationEnabled': session.record.vibrationEnabled,
          'agentNotificationKinds': store.agentNotificationKinds(),
          'transportPreference': 'serviceRelay',
        });
      } on Object {
        // The next hello carries the same choice.
      }
    }
  }

  RelayPeer _connectedPeer(_ComputerSession session) {
    final RelayPeer? peer = session.peer;
    if (peer == null || !peer.isConnected) {
      throw StateError(words.cannotSend);
    }
    return peer;
  }

  Future<void> _sendText(_ComputerSession session, String text) async {
    // UI snapshots cross an isolate. A second tap may reach us before
    // the first 'sending' state has disabled the control.
    if (session.sending) return;
    final RelayPeer peer = _connectedPeer(session);
    if (text.trim().isEmpty) return;
    if (utf8.encode(text).length > maximumTextBytes) {
      throw StateError(words.textLimit);
    }
    session.sending = true;
    _publish(immediate: true);
    try {
      await peer.send(<String, Object?>{
        'type': 'clipboard.create',
        'manual': true,
        'requestId': 'clipboard-${_token()}',
        'content': text,
      });
      _emit(<String, Object?>{'kind': 'sent', 'room': session.record.room});
      _toast(words.contentSent(session.record.label));
    } finally {
      session.sending = false;
    }
  }

  Future<void> _sendFile(
    _ComputerSession session,
    File file,
    String name,
    String mime,
  ) async {
    if (session.sending) return;
    final RelayPeer peer = _connectedPeer(session);
    session.sending = true;
    _publish(immediate: true);
    try {
      final int size = await file.length();
      if (size > maximumFileBytes) throw StateError(words.fileLimit);
      final String transferId = 'upload-${_token()}';
      await peer.send(<String, Object?>{
        'type': 'file.start',
        'transferId': transferId,
        'name': name,
        'size': size,
        'mime': mime,
      });
      int index = 0;
      int sent = 0;
      final RandomAccessFile reader = await file.open();
      try {
        while (sent < size) {
          final List<int> chunk = await reader.read(
            min(fileChunkBytes, size - sent),
          );
          if (chunk.isEmpty) throw StateError(words.interrupted);
          await peer.send(<String, Object?>{
            'type': 'file.chunk',
            'transferId': transferId,
            'index': index,
            'data': base64Encode(chunk),
          });
          index += 1;
          sent += chunk.length;
          _emit(<String, Object?>{
            'kind': 'progress',
            'room': session.record.room,
            'name': name,
            'sent': sent,
            'size': size,
          });
          // Let the socket drain; dart:io has no bufferedAmount.
          await Future<void>.delayed(Duration.zero);
        }
      } finally {
        await reader.close();
      }
      await peer.send(<String, Object?>{
        'type': 'file.end',
        'transferId': transferId,
      });
      _emit(<String, Object?>{'kind': 'sent', 'room': session.record.room});
      _toast(words.fileSent(session.record.label));
    } finally {
      session.sending = false;
      _emit(<String, Object?>{'kind': 'progress', 'room': session.record.room});
    }
  }

  void _cancelChangedFiles(_ComputerSession session) {
    // Identical refreshes retain the very same ClipboardItem. A different
    // revision, including a privacy change, must not inherit a pending save.
    for (final entry in session.pendingFileRequests.entries.toList()) {
      if (session.items.contains(entry.value)) continue;
      session.pendingFileRequests.remove(entry.key);
      session.fileRequestTimers.remove(entry.key)?.cancel();
      for (final transfer in session.downloads.entries.toList()) {
        if (transfer.value.itemId != entry.key) continue;
        session.downloads.remove(transfer.key);
        unawaited(_discard(transfer.value));
      }
      _toast(words.unavailable);
    }
  }

  Future<void> _requestFile(
    _ComputerSession session,
    String itemId,
    Object? version,
  ) async {
    final item = session.items.where((item) => item.id == itemId).firstOrNull;
    if (session.record.room != store.activeRoom ||
        item == null ||
        !item.canDownload ||
        (version != null && version != _clipVersion(item))) {
      _toast(words.unavailable);
      return;
    }
    final RelayPeer peer = _connectedPeer(session);
    if (session.pendingFileRequests.containsKey(itemId)) return;
    session.pendingFileRequests[itemId] = item;
    session.fileRequestTimers[itemId] = Timer(downloadTimeout, () {
      session.fileRequestTimers.remove(itemId);
      if (session.pendingFileRequests.remove(itemId) != null) {
        _toast(words.missingDownload);
        _publish();
      }
    });
    _publish(immediate: true);
    try {
      await peer.send(<String, Object?>{
        'type': 'file.request',
        'itemId': itemId,
      });
    } on Object {
      session.pendingFileRequests.remove(itemId);
      session.fileRequestTimers.remove(itemId)?.cancel();
      rethrow;
    }
  }

  Future<void> _beginDownload(
    _ComputerSession session,
    Map<String, Object?> message,
  ) async {
    final Object? transferId = message['transferId'];
    final Object? size = message['size'];
    final itemId = message['itemId'];
    if (transferId is! String ||
        transferId.isEmpty ||
        transferId.length > 256 ||
        session.completedTransfers.contains(transferId) ||
        (itemId != null && itemId is! String) ||
        size is! int ||
        size < 0 ||
        size > maximumFileBytes) {
      return;
    }
    // The paired desktop can push a new file without an itemId. A response
    // for an existing clipboard item needs a live request from this phone.
    if (itemId != null &&
        (!session.pendingFileRequests.containsKey(itemId) ||
            session.downloads.entries.any(
              (entry) =>
                  entry.key != transferId && entry.value.itemId == itemId,
            ))) {
      return;
    }
    // A repeated start for the same transfer restarts it, like the desktop.
    final previous = session.downloads[transferId];
    if (previous != null) {
      if (previous.itemId != itemId) return;
      session.downloads.remove(transferId);
      await _discard(previous);
    }
    await downloadDirectory.create(recursive: true);
    if (session.state != LinkState.connected ||
        _sessions[session.record.room] != session ||
        (itemId != null && !session.pendingFileRequests.containsKey(itemId))) {
      return;
    }
    if (itemId is String) session.fileRequestTimers.remove(itemId)?.cancel();
    final String name = _safeName(
      message['name'] is String ? message['name']! as String : words.file,
    );
    final File file = File(
      '${downloadDirectory.path}${Platform.pathSeparator}${_token()}.part',
    );
    final download = _Download(
      itemId: itemId as String?,
      name: name,
      size: size,
      mime: message['mime'] is String
          ? message['mime']! as String
          : 'application/octet-stream',
      file: file,
      sink: file.openWrite(),
    );
    session.downloads[transferId] = download;
    _watchDownload(session, transferId, download);
  }

  void _watchDownload(
    _ComputerSession session,
    String transferId,
    _Download download,
  ) {
    // A connection can remain healthy after one transfer stops midway.
    // Restart the idle timer on every chunk, irrespective of total duration.
    download.idle?.cancel();
    download.idle = Timer(downloadTimeout, () {
      if (session.downloads[transferId] != download) return;
      unawaited(_interruptDownload(session, transferId, download));
      _publish();
    });
  }

  Future<void> _interruptDownload(
    _ComputerSession session,
    String transferId,
    _Download download,
  ) async {
    session.downloads.remove(transferId);
    session.pendingFileRequests.remove(download.itemId);
    _toast(words.interrupted);
    await _discard(download);
  }

  Future<void> _downloadChunk(
    _ComputerSession session,
    Map<String, Object?> message,
  ) async {
    final transferId = message['transferId'];
    if (transferId is! String) return;
    final download = session.downloads[transferId];
    if (download == null) return;
    Future<void> reject() => _interruptDownload(session, transferId, download);

    final Object? data = message['data'];
    if (message['index'] != download.nextIndex || data is! String) {
      return reject();
    }
    final List<int> bytes;
    try {
      bytes = base64Decode(data);
    } on FormatException {
      return reject();
    }
    if (bytes.isEmpty || download.received + bytes.length > download.size) {
      return reject();
    }
    download.sink.add(bytes);
    download.received += bytes.length;
    download.nextIndex += 1;
    _watchDownload(session, transferId, download);
  }

  Future<void> _finishDownload(
    _ComputerSession session,
    Map<String, Object?> message,
  ) async {
    final transferId = message['transferId'];
    if (transferId is! String) return;
    final download = session.downloads.remove(transferId);
    if (download == null) return;
    download.idle?.cancel();
    session.pendingFileRequests.remove(download.itemId);
    try {
      await download.sink.close();
    } on FileSystemException {
      await _discard(download);
      _toast(words.saveError);
      return;
    }
    if (download.received != download.size ||
        session.state != LinkState.connected ||
        _sessions[session.record.room] != session) {
      await download.file.delete();
      _toast(words.incomplete);
      return;
    }
    // Suppress duplicate completion frames without persisting file metadata.
    session.completedTransfers.add(transferId);
    if (session.completedTransfers.length > 128) {
      session.completedTransfers.remove(session.completedTransfers.first);
    }
    _emit(<String, Object?>{
      'kind': 'downloaded',
      'room': session.record.room,
      'itemId': download.itemId,
      'path': download.file.path,
      'name': download.name,
      'mime': download.mime,
    });
  }

  Future<void> _discard(_Download download) async {
    download.idle?.cancel();
    try {
      await download.sink.close();
    } on Object {
      // Still try to remove a partial file if flushing the sink failed.
    }
    try {
      if (await download.file.exists()) await download.file.delete();
    } on Object {
      // Best effort; the cache directory is cleared by the system.
    }
  }

  String _clipVersion(ClipboardItem item) => _clipVersions[item] ??= _token();

  /// Local isolate only. No relay request, disk write or system clipboard.
  /// Return excerpts for matches and the full body only when the user asks
  /// for that exact version of a non-sensitive text item.
  void _lookupClipboard(
    _ComputerSession? session,
    Map<String, Object?> command,
  ) {
    final requestId = command['requestId'];
    if (requestId is! String || requestId.isEmpty || requestId.length > 80) {
      return;
    }
    final reply = <String, Object?>{
      'kind': 'clipLookup',
      'requestId': requestId,
      'room': command['room'],
    };
    if (session != null &&
        session.record.room == store.activeRoom &&
        session.peer?.isConnected == true) {
      final query = command['query'];
      if (command['cmd'] == 'searchClips' &&
          query is String &&
          query.trim().isNotEmpty &&
          query.length <= maximumTextBytes) {
        reply['hits'] = <String, String>{
          for (final item in session.items)
            if (item.excerptFor(query) case final String excerpt)
              _clipVersion(item): excerpt,
        };
      } else if (command['cmd'] == 'readClip') {
        final version = command['version'];
        for (final item in session.items) {
          if (item.canReadText &&
              _clipVersions[item] != null &&
              _clipVersions[item] == version) {
            reply['version'] = version;
            reply['text'] = item.content;
            break;
          }
        }
      }
    }
    _emit(reply);
  }

  void _copy(_ComputerSession session, String itemId) {
    // Compatibility with the old UI command. New clients request an exact
    // instance via readClip and never accept a spontaneous clipboard write.
    if (session.record.room != store.activeRoom ||
        session.peer?.isConnected != true) {
      return;
    }
    for (final ClipboardItem item in session.items) {
      if (item.id == itemId && item.canReadText) {
        _emit(<String, Object?>{
          'kind': 'copy',
          'itemId': itemId,
          'content': item.content,
        });
        return;
      }
    }
    _toast(words.unavailable);
  }

  Future<void> _markSeen(_ComputerSession session, List<String> keys) async {
    if (keys.isEmpty) return;
    final List<AgentEvent> events =
        store.agentEvents[session.record.room] ?? <AgentEvent>[];
    final pending = session.record.pendingSeen;
    final before = AgentThread.group(events);
    final readNow = <String>{};
    for (int index = 0; index < events.length; index += 1) {
      final event = events[index];
      if (event.unseen && keys.contains(event.seenKey)) {
        events[index] = event.copyWith(unseen: false);
        readNow.add(event.seenKey);
        pending.add(event.seenKey);
        if (pending.length > 200) pending.remove(pending.first);
      }
    }
    if (readNow.isEmpty) return;
    _removeObsoleteSnoozes(session);
    _scheduleWake();
    await _syncMissed(session);
    await store.save();
    if (_sessions[session.record.room] != session) return;
    await _syncReadNotifications(session, before);
    await _flushSeen(session, only: readNow);
  }

  /// A phone or a desktop can read the request that is still on Android's
  /// notification. Only replace an existing alert with a previously pending
  /// request, never a new arrival, a silent update or an offline summary.
  Future<void> _syncReadNotifications(
    _ComputerSession session,
    List<AgentThread> before,
  ) async {
    final room = session.record.room;
    final current = store.agentEvents[room] ?? const <AgentEvent>[];
    final previous = {
      for (final group in before)
        if (group.unread) group.latest.threadKey: group,
    };
    final currentThreads = AgentThread.group(current);
    // Withdraw by exact posted ID even after history replacement. Never
    // cancel a later request that reused the same conversation tag.
    final handled = await _withdrawPosted(session, currentThreads, previous);
    if (previous.isEmpty) return;
    final currentKeys = currentThreads.map((g) => g.latest.threadKey).toSet();
    for (final old in previous.values) {
      if (handled.contains(old.latest.notificationTag(room))) continue;
      if (!currentKeys.contains(old.latest.threadKey) &&
          old.events.any(
            (e) =>
                session.record.resolvedActivityIds.contains(e.seenKey) ||
                session.record.suspendedActivityIds.contains(e.seenKey),
          )) {
        await _clearReminder(old.latest, room);
      }
    }
    for (final group in currentThreads) {
      if (handled.contains(group.latest.notificationTag(room))) continue;
      final old = previous[group.latest.threadKey];
      if (old == null) continue;
      if (!group.unread) {
        await _clearReminder(group.latest, room);
        continue;
      }
      final prior = old.pendingAttention;
      final next = group.pendingAttention;
      // A non-actionable completion may remain unread after a request is
      // resolved. It cannot keep the request notification alive.
      if (prior == null || next?.occurrenceKey == prior.occurrenceKey) continue;
      final withdrew =
          session.record.resolvedActivityIds.contains(prior.seenKey) ||
          session.record.suspendedActivityIds.contains(prior.seenKey);
      if (next == null || !_canTakeOver(session, next, old, prior.seenKey)) {
        if (withdrew) await _clearReminder(old.latest, room);
        continue;
      }
      if (prior.silent ||
          !old.events.any(
            (e) => e.unseen && e.occurrenceKey == next.occurrenceKey,
          ) ||
          !withdrew &&
              !group.events.any(
                (e) => !e.unseen && e.occurrenceKey == prior.occurrenceKey,
              )) {
        continue;
      }
      await _notifyInOrder(next.notificationTag(room), () async {
        if (_sessions[room] != session ||
            !(store.agentEvents[room]?.contains(next) ?? false)) {
          return;
        }
        store.markNotified('$room|${next.occurrenceKey}');
        session.record.trackPost(next, quiet: true);
        await notifier.show(
          next,
          room: room,
          hostName: session.record.label,
          count: group.events.where((e) => e.unseen).length,
          quietUpdate: true,
        );
      });
    }
  }

  Future<void> _flushSeen(_ComputerSession session, {Set<String>? only}) async {
    final peer = session.peer;
    final pending = session.record.pendingSeen;
    if (peer == null || !peer.isConnected || pending.isEmpty) return;
    // Send just the visible activities for a normal tap. On reconnect,
    // retry any outstanding receipts until the desktop confirms them.
    final keys = only == null
        ? pending.toList()
        : pending.where(only.contains).toList();
    for (int i = 0; i < keys.length; i += 40) {
      await peer.send(<String, Object?>{
        'type': 'agent.seen',
        'readScope': 'events',
        'activityIds': keys.skip(i).take(40).toList(),
      });
    }
  }

  AgentEvent _testEvent(AgentKind kind) => AgentEvent(
    id: 'test-${DateTime.now().microsecondsSinceEpoch}',
    activityId: null,
    kind: kind,
    silent: false,
    title: kind == AgentKind.attention ? words.agentAttention : words.agentDone,
    source: 'DingDong',
    summary: kind == AgentKind.attention
        ? words.testActionBody
        : words.testDoneBody,
    detail: '',
    task: '',
    unseen: true,
    startedAt: null,
    completedAt: DateTime.now(),
    workspacePath: null,
  );

  // ---- Snapshots ----

  void _toast(String text) =>
      _emit(<String, Object?>{'kind': 'toast', 'text': text});

  /// Coalesces bursts (a clipboard snapshot is many upserts) into one UI
  /// update.
  void _publish({bool immediate = false}) {
    if (immediate) {
      _snapshotTimer?.cancel();
      _snapshotTimer = null;
      _emit(snapshot());
      _onSummary?.call(_summary());
      return;
    }
    _snapshotTimer ??= Timer(const Duration(milliseconds: 60), () {
      _snapshotTimer = null;
      _emit(snapshot());
      _onSummary?.call(_summary());
    });
  }

  String _summary() {
    final int total = _sessions.length;
    final int online = _sessions.values
        .where((_ComputerSession s) => s.state == LinkState.connected)
        .length;
    if (total == 0) return words.noComputer;
    if (_sessions.values.every((s) => s.record.manualDisconnect)) {
      return words.manualDisconnect;
    }
    if (online == total) {
      return total == 1
          ? words.summaryOne(_sessions.values.first.record.label)
          : words.summaryMany(online);
    }
    if (online > 0) return words.summarySome(online, total);
    return words.waiting;
  }

  Map<String, Object?> snapshot() => <String, Object?>{
    'kind': 'snapshot',
    'deviceName': deviceName,
    'activeRoom': store.activeRoom,
    'alerts': store.alertsJson(),
    'computers': <Object?>[
      for (final PairingRecord record in store.pairings)
        if (_sessions[record.room] case final _ComputerSession session)
          <String, Object?>{
            'room': record.room,
            'hostId': record.payload.hostId,
            'hostName': record.hostName,
            'remark': record.remark,
            'hostPlatform': record.hostPlatform,
            'state': session.state.name,
            'manualDisconnect': record.manualDisconnect,
            'agentNotificationsEnabled': record.agentNotificationsEnabled,
            'vibrationEnabled': record.vibrationEnabled,
            'sending': session.sending,
            'lastSyncAt': session.lastSyncAt?.toUtc().toIso8601String(),
            'lastMessageAt': session.peer?.lastInboundAt
                ?.toUtc()
                .toIso8601String(),
            'agentDelivery': session.agentDelivery,
            'lastReminderAt': session.lastReminderAt?.toUtc().toIso8601String(),
            'lastReminderDelayMs': session.lastReminderDelay?.inMilliseconds,
            'pendingFiles': session.pendingFileRequests.keys.toList(),
            'items': <Object?>[
              for (final ClipboardItem item in session.items)
                {
                  ...item.toSnapshot(words: words),
                  if (item.canReadText) 'version': _clipVersion(item),
                  if (item.canDownload) 'fileVersion': _clipVersion(item),
                  'favorite':
                      !item.sensitive && record.favorites.contains(item.id),
                },
            ],
            'runs': <Object?>[
              for (final AgentRun run in session.runs) run.toJson(),
            ],
            'events': <Object?>[
              for (final AgentEvent event
                  in store.agentEvents[record.room] ?? const <AgentEvent>[])
                {
                  ...event.toJson(),
                  if (record.snoozedUntil[event.occurrenceKey]
                      case final DateTime until)
                    'snoozedUntil': until.toUtc().toIso8601String(),
                  if (event.unseen &&
                      record.missedKeys.contains(event.occurrenceKey))
                    'missedOffline': true,
                },
            ],
          },
    ],
  };

  static final RegExp _platformPattern = RegExp(r'^[a-z0-9-]{1,32}$');

  String _token() => List<String>.generate(
    12,
    (_) => _random.nextInt(256).toRadixString(16).padLeft(2, '0'),
  ).join();

  String _safeName(String name) {
    final String cleaned = name
        .replaceAll(RegExp(r'[\\/:*?"<>|\x00-\x1F]'), '_')
        .trim();
    final safe = textSuffix(cleaned, 120);
    if (safe.isEmpty || safe == '.' || safe == '..') return words.file;
    return safe;
  }
}
