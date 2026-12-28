part of 'companion_engine.dart';

/// Permanent resolutions, tentative submissions, and phone-only pauses have
/// different lifetimes. None of them constitutes approving an Agent action.
extension _AgentReminders on CompanionEngine {
  Set<String> _resolvedIds(Map<String, Object?> message) {
    final keys = <String>{};
    if (message['resolvedActivityIds'] case final List ids) {
      keys.addAll(
        ids.whereType<String>().where(
          (id) => id.isNotEmpty && id.length <= 200,
        ),
      );
    }
    if (message['completed'] case final List entries) {
      for (final entry in entries.whereType<Map>()) {
        if (entry['resolved'] != true) continue;
        final key = entry['activityId'] ?? entry['id'];
        if (key is String && key.isNotEmpty && key.length <= 200) keys.add(key);
      }
    }
    return keys;
  }

  AgentEvent _withStatus(PairingRecord record, AgentEvent event) {
    final done =
        event.resolved || record.resolvedActivityIds.contains(event.seenKey);
    final waiting =
        !done && record.suspendedActivityIds.contains(event.seenKey);
    return event.copyWith(resolved: done, suspended: waiting);
  }

  Future<void> _resolveOnly(_ComputerSession session, Set<String> ids) async {
    final record = session.record;
    final before = store.agentEvents[record.room] ?? const <AgentEvent>[];
    for (final id in ids) {
      record.resolve(id);
    }
    store.agentEvents[record.room] = [
      for (final event in before)
        if (ids.contains(event.seenKey)) _withStatus(record, event) else event,
    ];
    _removeObsoleteSnoozes(session);
    _scheduleWake();
    await _syncReadNotifications(session, AgentThread.group(before));
    await _syncMissed(session);
    unawaited(store.save());
  }

  // A request may have arrived in history alone while the phone was
  // disconnected. It can inherit an existing card if it was already waiting
  // behind that card. A new request first present in the withdrawal snapshot
  // still needs its own live push. Never consume that push in advance.
  bool _canTakeOver(
    _ComputerSession session,
    AgentEvent next,
    AgentThread? previous,
    String retiringId,
  ) {
    final record = session.record;
    final room = record.room;
    if (!next.actionable ||
        next.seenKey == retiringId ||
        next.silent ||
        !_allowsAlert(session, AgentKind.attention) ||
        record.snoozedUntil.containsKey(next.occurrenceKey) ||
        record.missedKeys.contains(next.occurrenceKey)) {
      return false;
    }
    if (store.wasNotified('$room|${next.occurrenceKey}')) return true;
    if (previous == null ||
        record.postedRequests[next.notificationTag(room)] != retiringId) {
      return false;
    }
    final index = previous.events.indexWhere((e) => e.seenKey == retiringId);
    return index >= 0 &&
        previous.events
            .skip(index + 1)
            .any(
              (e) =>
                  e.actionable &&
                  !e.silent &&
                  e.occurrenceKey == next.occurrenceKey,
            );
  }

  Future<Set<String>> _withdrawPosted(
    _ComputerSession session,
    List<AgentThread> current,
    Map<String, AgentThread> previous,
  ) async {
    final platform = notifier;
    final record = session.record;
    final room = record.room;
    final handled = <String>{};
    if (platform is! TaggedNotifications) return handled;
    for (final entry in record.postedRequests.entries.toList()) {
      if (!record.resolvedActivityIds.contains(entry.value) &&
          !record.suspendedActivityIds.contains(entry.value)) {
        continue;
      }
      final tag = entry.key;
      handled.add(tag);
      await _notifyInOrder(tag, () async {
        if (record.postedRequests[tag] != entry.value ||
            _sessions[room] != session) {
          return;
        }
        final thread = current
            .where((t) => t.latest.notificationTag(room) == tag)
            .firstOrNull;
        final next = thread?.pendingAttention;
        if (next != null &&
            _canTakeOver(
              session,
              next,
              previous[next.threadKey],
              entry.value,
            ) &&
            (store.agentEvents[room]?.contains(next) ?? false)) {
          // Do not re-alert if its delayed live copy finally arrives.
          store.markNotified('$room|${next.occurrenceKey}');
          record.trackPost(next, quiet: true);
          await notifier.show(
            next,
            room: room,
            hostName: record.label,
            count: thread!.pendingCount,
            quietUpdate: true,
          );
        } else {
          await (platform as TaggedNotifications).clearTag(tag);
          if (record.postedRequests[tag] == entry.value) {
            record.postedRequests.remove(tag);
          }
        }
      });
    }
    return handled;
  }

  Future<void> _resumeSuspended(
    _ComputerSession session,
    Set<String> prior,
  ) async {
    if (prior.isEmpty) return;
    final record = session.record;
    final current = store.agentEvents[record.room] ?? const <AgentEvent>[];
    for (final thread in AgentThread.group(current)) {
      final event = thread.pendingAttention;
      if (event == null ||
          !prior.contains(event.seenKey) ||
          record.snoozedUntil.containsKey(event.occurrenceKey)) {
        continue;
      }
      await _remindAgain(session, event);
    }
  }

  Future<void> _snooze(String token) async {
    if (token.length != 64) return;
    for (final session in _sessions.values) {
      final record = session.record;
      final room = record.room;
      final events = store.agentEvents[room] ?? const <AgentEvent>[];
      final target = events
          .where((e) => e.actionable && e.actionToken(room) == token)
          .firstOrNull;
      if (target == null) continue;
      // An Android action may already be obsolete when its isolate starts.
      // Never cancel a newer notification or affect a second computer.
      final thread = AgentThread.group(
        events,
      ).firstWhere((t) => t.latest.threadKey == target.threadKey);
      if (thread.pendingAttention != target ||
          !_allowsAlert(session, target.kind) ||
          target.silent ||
          record.snoozedUntil.containsKey(target.occurrenceKey)) {
        return;
      }
      record.snoozedUntil[target.occurrenceKey] = DateTime.now().toUtc().add(
        snoozeDuration,
      );
      _scheduleWake();
      await _clearReminder(target, room);
      await _syncMissed(session);
      await store.save();
      return;
    }
  }

  void _removeObsoleteSnoozes(_ComputerSession session) {
    final record = session.record;
    final current = store.agentEvents[record.room] ?? const <AgentEvent>[];
    final pending = current
        .where((e) => e.unseen && !e.resolved)
        .map((e) => e.occurrenceKey)
        .toSet();
    record.snoozedUntil.removeWhere((id, _) => !pending.contains(id));
  }

  // A timer in the connection service, backed by the existing watchdog.
  // Never wake the phone with a stale local reminder while the computer is
  // unreachable. Wait for the first authoritative snapshot on reconnect.
  void _scheduleWake() {
    _wakeTimer?.cancel();
    _wakeTimer = null;
    if (_disposed) return;
    DateTime? first;
    for (final session in _sessions.values) {
      if (session.state != LinkState.connected || session.awaitingCatchUp) {
        continue;
      }
      for (final until in session.record.snoozedUntil.values) {
        if (first == null || until.isBefore(first)) first = until;
      }
    }
    if (first == null) return;
    _wakeTimer = Timer(first.difference(DateTime.now().toUtc()), () {
      unawaited(_wakeDue());
    });
  }

  Future<void> _wakeDue() async {
    if (_disposed) return;
    final now = DateTime.now().toUtc();
    try {
      for (final session in _sessions.values.toList()) {
        if (session.state != LinkState.connected || session.awaitingCatchUp) {
          continue;
        }
        final record = session.record;
        final due = record.snoozedUntil.entries
            .where((entry) => !entry.value.isAfter(now))
            .map((entry) => entry.key)
            .toSet();
        if (due.isEmpty) continue;
        record.snoozedUntil.removeWhere((id, _) => due.contains(id));
        final current = store.agentEvents[record.room] ?? const <AgentEvent>[];
        for (final thread in AgentThread.group(current)) {
          final event = thread.pendingAttention;
          if (event != null && due.contains(event.occurrenceKey)) {
            await _remindAgain(session, event);
          }
        }
        await store.save();
        if (!_disposed) _publish(immediate: true);
      }
    } finally {
      _scheduleWake();
    }
  }

  Future<void> _remindAgain(_ComputerSession session, AgentEvent event) async {
    final record = session.record;
    final room = record.room;
    if (event.silent || !event.actionable) return;
    await _notifyInOrder(event.notificationTag(room), () async {
      if (_disposed ||
          _sessions[room] != session ||
          session.state != LinkState.connected ||
          !_allowsAlert(session, event.kind) ||
          record.resolvedActivityIds.contains(event.seenKey) ||
          record.suspendedActivityIds.contains(event.seenKey) ||
          record.snoozedUntil.containsKey(event.occurrenceKey)) {
        return;
      }
      final current = store.agentEvents[room] ?? const <AgentEvent>[];
      final thread = AgentThread.group(
        current,
      ).where((g) => g.latest.threadKey == event.threadKey).firstOrNull;
      final active = thread?.pendingAttention;
      if (active == null ||
          active.occurrenceKey != event.occurrenceKey ||
          active.silent) {
        return;
      }
      store.markNotified('$room|${active.occurrenceKey}');
      record.trackPost(active);
      await notifier.show(
        active,
        hostName: record.label,
        room: room,
        count: thread!.pendingCount,
      );
    });
  }
}
