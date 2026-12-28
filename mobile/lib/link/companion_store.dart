import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:dingdong_link_protocol/dingdong_link_protocol.dart';

import 'agent_event.dart';

/// A paired computer plus this phone's per-computer preferences.
final class PairingRecord {
  PairingRecord({
    required this.payload,
    required this.hostName,
    this.agentNotificationsEnabled = true,
    this.vibrationEnabled = true,
    this.manualDisconnect = false,
    this.hostPlatform = '',
    this.lastSyncedAt,
    this.remark = '',
  });

  final DevicePairingPayload payload;
  String hostName;
  bool agentNotificationsEnabled;
  bool vibrationEnabled;
  bool manualDisconnect;

  /// The computer's `Platform.operatingSystem` from `welcome`, e.g.
  /// "windows"; empty until the computer has said.
  String hostPlatform;

  /// The user's own name for this computer on this phone ("家里的 Mac");
  /// empty means the computer's own name is shown.
  String remark;

  // Store identifiers only, never a second copy of clipboard text or files.
  final Set<String> favorites = {};
  final Set<String> pendingSeen = {};
  final Set<String> missedKeys = {};
  // Per-computer tombstones survive read receipts, history paging, and
  // reconnects. A late delivery must never revive a resolved decision.
  final Set<String> resolvedActivityIds = {};
  final Set<String> suspendedActivityIds = {};
  final Map<String, DateTime> snoozedUntil = {};
  // Only the opaque Android tag and ID of its current request. An Android
  // notification may outlive the desktop's bounded history snapshot.
  final Map<String, String> postedRequests = {};

  void trackPost(AgentEvent event, {bool quiet = false}) {
    final tag = event.notificationTag(room);
    if (quiet && !postedRequests.containsKey(tag)) return;
    postedRequests.remove(tag);
    if (event.needsAttention) postedRequests[tag] = event.seenKey;
    if (postedRequests.length > 256) {
      postedRequests.remove(postedRequests.keys.first);
    }
  }

  bool resolve(String id) {
    if (id.isEmpty || id.length > 200) return false;
    pendingSeen.remove(id);
    suspendedActivityIds.remove(id);
    final added = resolvedActivityIds.add(id);
    if (resolvedActivityIds.length > 4096) {
      resolvedActivityIds.remove(resolvedActivityIds.first);
    }
    return added;
  }

  void setFavorite(String id, bool enabled) {
    if (enabled) {
      favorites.add(id);
      if (favorites.length > 200) favorites.remove(favorites.first);
    } else {
      favorites.remove(id);
    }
  }

  /// What this phone calls the computer.
  String get label => remark.isNotEmpty ? remark : hostName;

  /// Last time this phone heard from the computer. Reminders completed after
  /// it, while the phone was away, are summarised once on reconnect.
  DateTime? lastSyncedAt;

  String get room => payload.room;

  static PairingRecord? fromJson(Object? value) {
    if (value is! Map) return null;
    try {
      final DevicePairingPayload payload = DevicePairingPayload.fromJson(
        Map<String, Object?>.from(value['pair']! as Map),
      );
      final record = PairingRecord(
        payload: payload,
        hostName: value['hostName'] is String
            ? value['hostName']! as String
            : payload.hostName,
        agentNotificationsEnabled: value['agentNotificationsEnabled'] != false,
        vibrationEnabled: value['vibrationEnabled'] != false,
        manualDisconnect: value['manualDisconnect'] == true,
        hostPlatform: value['hostPlatform'] is String
            ? value['hostPlatform']! as String
            : '',
        lastSyncedAt: DateTime.tryParse('${value['lastSyncedAt'] ?? ''}'),
        remark: value['remark'] is String ? value['remark']! as String : '',
      );
      for (final key in ['favorites', 'pendingSeen']) {
        final ids = value[key];
        if (ids is List) {
          (key == 'favorites' ? record.favorites : record.pendingSeen).addAll(
            ids
                .whereType<String>()
                .where((id) => id.isNotEmpty && id.length <= 200)
                .take(200),
          );
        }
      }
      if (value['missedKeys'] case final List keys) {
        record.missedKeys.addAll(
          keys
              .whereType<String>()
              .where((key) => key.length <= 256)
              .take(CompanionStore.maximumEventsPerComputer),
        );
      }
      if (value['resolvedActivityIds'] case final List ids) {
        for (final id in ids.whereType<String>()) {
          record.resolve(id);
        }
      }
      if (value['suspendedActivityIds'] case final List ids) {
        record.suspendedActivityIds.addAll(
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
      if (value['postedRequests'] case final Map entries) {
        for (final entry in entries.entries.take(256)) {
          final tag = entry.key;
          final id = entry.value;
          if (tag is String &&
              RegExp(r'^[0-9a-f]{64}$').hasMatch(tag) &&
              id is String &&
              id.isNotEmpty &&
              id.length <= 200) {
            record.postedRequests[tag] = id;
          }
        }
      }
      if (value['snoozedUntil'] case final Map entries) {
        for (final entry in entries.entries.take(
          CompanionStore.maximumEventsPerComputer,
        )) {
          final until = DateTime.tryParse('${entry.value}');
          if (until != null &&
              entry.key is String &&
              (entry.key as String).length <= 256) {
            record.snoozedUntil[entry.key as String] = until;
          }
        }
      }
      return record;
    } on Object {
      return null;
    }
  }

  Map<String, Object?> toJson() => <String, Object?>{
    'pair': payload.toJson(),
    'hostName': hostName,
    if (favorites.isNotEmpty) 'favorites': favorites.toList(),
    if (pendingSeen.isNotEmpty) 'pendingSeen': pendingSeen.toList(),
    if (missedKeys.isNotEmpty) 'missedKeys': missedKeys.toList(),
    if (resolvedActivityIds.isNotEmpty)
      'resolvedActivityIds': resolvedActivityIds.toList(),
    if (suspendedActivityIds.isNotEmpty)
      'suspendedActivityIds': suspendedActivityIds.toList(),
    if (postedRequests.isNotEmpty) 'postedRequests': postedRequests,
    if (snoozedUntil.isNotEmpty)
      'snoozedUntil': {
        for (final entry in snoozedUntil.entries)
          entry.key: entry.value.toUtc().toIso8601String(),
      },
    'agentNotificationsEnabled': agentNotificationsEnabled,
    'vibrationEnabled': vibrationEnabled,
    'manualDisconnect': manualDisconnect,
    'hostPlatform': hostPlatform,
    if (lastSyncedAt != null)
      'lastSyncedAt': lastSyncedAt!.toUtc().toIso8601String(),
    if (remark.isNotEmpty) 'remark': remark,
  };
}

/// Everything the background isolate keeps across restarts. Only that
/// isolate writes the file; the UI reads it solely to decide whether the
/// service should be running.
///
/// Prototype note: pairing secrets live in this app-private file (excluded
/// from backup by data_extraction_rules.xml). A release should wrap them
/// with an Android Keystore key.
final class CompanionStore {
  CompanionStore(this.file);

  final File file;

  String deviceId = _randomId();
  String? deviceName;
  String? activeRoom;
  final List<PairingRecord> pairings = <PairingRecord>[];
  final Map<String, List<AgentEvent>> agentEvents =
      <String, List<AgentEvent>>{};
  final List<String> notifiedIds = <String>[];

  /// Phone-wide alert switches. Off only silences this phone: the computers
  /// keep sending, so the Agent list stays in sync.
  bool alertsEnabled = true;
  bool completionAlertsEnabled = true;
  bool attentionAlertsEnabled = true;

  /// Whether a reminder of [kind] may ring on this phone.
  bool alertsFor(AgentKind kind) =>
      alertsEnabled &&
      switch (kind) {
        AgentKind.completion => completionAlertsEnabled,
        AgentKind.attention => attentionAlertsEnabled,
      };

  static const int maximumEventsPerComputer = 50;
  static const int maximumNotifiedIds = 600;

  /// Kinds this phone rings for, sent to computers as
  /// `agentNotificationKinds` so they skip background pushes for the rest.
  List<String> agentNotificationKinds() => <String>[
    if (alertsFor(AgentKind.completion)) 'completion',
    if (alertsFor(AgentKind.attention)) 'attention',
  ];

  bool wasNotified(String id) => notifiedIds.contains(id);

  static Future<CompanionStore> load(File file) async {
    final CompanionStore store = CompanionStore(file);
    if (!await file.exists()) return store;
    try {
      final Object? json = jsonDecode(await file.readAsString());
      if (json is! Map) return store;
      if (json['deviceId'] is String) {
        store.deviceId = json['deviceId']! as String;
      }
      if (json['deviceName'] is String) {
        store.deviceName = json['deviceName']! as String;
      }
      if (json['activeRoom'] is String) {
        store.activeRoom = json['activeRoom']! as String;
      }
      for (final Object? value
          in json['pairings'] as List? ?? const <Object?>[]) {
        final PairingRecord? record = PairingRecord.fromJson(value);
        if (record != null) store.pairings.add(record);
      }
      final Object? events = json['agentEvents'];
      if (events is Map) {
        for (final MapEntry<Object?, Object?> entry in events.entries) {
          if (entry.key is! String || entry.value is! List) continue;
          store.agentEvents[entry.key! as String] = <AgentEvent>[
            for (final Object? value in entry.value! as List)
              if (value is Map)
                ?AgentEvent.parse(Map<String, Object?>.from(value)),
          ];
        }
      }
      final Object? alerts = json['alerts'];
      if (alerts is Map) {
        store.alertsEnabled = alerts['enabled'] != false;
        store.completionAlertsEnabled = alerts['completion'] != false;
        store.attentionAlertsEnabled = alerts['attention'] != false;
      }
      for (final Object? id
          in json['notifiedIds'] as List? ?? const <Object?>[]) {
        if (id is String) store.notifiedIds.add(id);
      }
    } on Object {
      // A damaged file starts a fresh store rather than crashing the service.
    }
    return store;
  }

  /// Number of saved pairings, read without keeping a store around.
  static Future<int> pairingCount(File file) async =>
      (await load(file)).pairings.length;

  PairingRecord? pairing(String room) {
    for (final PairingRecord record in pairings) {
      if (record.room == room) return record;
    }
    return null;
  }

  /// Returns true the first time an Agent message id is seen.
  bool markNotified(String id) {
    if (notifiedIds.contains(id)) return false;
    notifiedIds.add(id);
    if (notifiedIds.length > maximumNotifiedIds) {
      notifiedIds.removeRange(0, notifiedIds.length - maximumNotifiedIds);
    }
    return true;
  }

  Map<String, Object?> alertsJson() => <String, Object?>{
    'enabled': alertsEnabled,
    'completion': completionAlertsEnabled,
    'attention': attentionAlertsEnabled,
  };

  Future<void> _saving = Future<void>.value();

  /// Writes are queued: overlapping saves would share the temporary file.
  Future<void> save() {
    final Future<void> next = _saving.then((_) => _write());
    _saving = next.catchError((Object _) {});
    return next;
  }

  /// Completes once every queued save has reached the disk.
  Future<void> flush() => _saving;

  Future<void> _write() async {
    await file.parent.create(recursive: true);
    final File temporary = File('${file.path}.tmp');
    await temporary.writeAsString(
      jsonEncode(<String, Object?>{
        'version': 1,
        'deviceId': deviceId,
        'deviceName': deviceName,
        'activeRoom': activeRoom,
        'pairings': <Object?>[
          for (final PairingRecord p in pairings) p.toJson(),
        ],
        'agentEvents': <String, Object?>{
          for (final MapEntry<String, List<AgentEvent>> entry
              in agentEvents.entries)
            entry.key: <Object?>[
              for (final AgentEvent event in entry.value.take(
                maximumEventsPerComputer,
              ))
                event.toJson(),
            ],
        },
        'notifiedIds': notifiedIds,
        'alerts': alertsJson(),
      }),
      flush: true,
    );
    await temporary.rename(file.path);
  }

  static String _randomId() {
    final Random random = Random.secure();
    String hex(int count) => List<String>.generate(
      count,
      (_) => random.nextInt(256).toRadixString(16).padLeft(2, '0'),
    ).join();
    return '${hex(4)}-${hex(2)}-${hex(2)}-${hex(2)}-${hex(6)}';
  }
}
