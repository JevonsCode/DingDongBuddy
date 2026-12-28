import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_foreground_task/flutter_foreground_task.dart';

import '../l10n/language.dart';
import '../l10n/preference.dart';
import '../link/agent_event.dart';
import '../link/clipboard_lookup.dart';
import '../link/companion_store.dart';
import '../service/companion_service.dart';
import 'formatters.dart';

/// Read-only view of one paired computer, rebuilt from service snapshots.
final class ComputerView {
  ComputerView(this.json);

  final Map<String, Object?> json;

  String get room => json['room']! as String;
  String? get hostId => json['hostId'] as String?;
  String get hostName => json['hostName'] as String? ?? 'DingDong';
  String get hostPlatform => json['hostPlatform'] as String? ?? '';

  /// The user's name for this computer on this phone, or empty.
  String get remark => json['remark'] as String? ?? '';

  /// The remark when set, otherwise the computer's own name.
  String get label => remark.isNotEmpty ? remark : hostName;

  /// "JARVIS · Windows", or just the name while the OS is unknown. With a
  /// remark: "家里的 Mac · JARVIS · Windows".
  String get displayName {
    final String platform = computerPlatformLabel(hostPlatform);
    final String name = remark.isNotEmpty && remark != hostName
        ? '$remark · $hostName'
        : hostName;
    return platform.isEmpty ? name : '$name · $platform';
  }

  String get state => json['state'] as String? ?? 'offline';
  bool get connected => state == 'connected';
  bool get connecting => state == 'connecting';
  bool get replaced => state == 'replaced';
  bool get manualDisconnect => json['manualDisconnect'] == true;

  /// The relay is reachable but the computer is not (asleep, DingDong closed).
  bool get waitingForComputer => state == 'waiting';

  /// Only these offline states need the user; every other offline state is
  /// an automatic retry and shows as a spinner, not a banner.
  bool get needsUserToReconnect => !connected && (replaced || manualDisconnect);
  bool get reconnecting => !connected && !needsUserToReconnect;
  bool get agentNotificationsEnabled =>
      json['agentNotificationsEnabled'] != false;
  bool get vibrationEnabled => json['vibrationEnabled'] != false;
  bool get sending => json['sending'] == true;
  DateTime? get lastSyncAt =>
      DateTime.tryParse(json['lastSyncAt'] as String? ?? '')?.toLocal();
  Set<String> get pendingFiles => <String>{
    for (final Object? id in json['pendingFiles'] as List? ?? const <Object?>[])
      if (id is String) id,
  };
  List<Map<String, Object?>> _list(String key) => <Map<String, Object?>>[
    for (final Object? value in json[key] as List? ?? const <Object?>[])
      if (value is Map) Map<String, Object?>.from(value),
  ];
  List<Map<String, Object?>> get items => _list('items');
  Set<String> get longTextVersions => {
    if (connected)
      for (final item in items)
        if (item['sensitive'] != true &&
            item['truncated'] == true &&
            item['fileName'] == null &&
            item['version'] is String)
          item['version']! as String,
  };
  List<Map<String, Object?>> get runs => _list('runs');
  List<Map<String, Object?>> get events => _list('events');
  late final List<AgentThread> threads = AgentThread.group(
    events.map(AgentEvent.parse).whereType<AgentEvent>(),
  );
  // Build the subset from individual occurrences. A live update to the
  // same conversation must stay unread when only the summary is reviewed.
  late final List<AgentThread> missedThreads = AgentThread.group(
    events
        .where((entry) => entry['missedOffline'] == true)
        .map(AgentEvent.parse)
        .whereType<AgentEvent>()
        .where((e) => e.unseen && !e.silent),
  );
  int get unseenCount => threads.where((thread) => thread.unread).length;
  int get needsAttentionCount =>
      threads.where((thread) => thread.pendingAttention != null).length;

  DateTime? get lastMessageAt =>
      DateTime.tryParse(json['lastMessageAt'] as String? ?? '')?.toLocal();
  DateTime? get lastReminderAt =>
      DateTime.tryParse(json['lastReminderAt'] as String? ?? '')?.toLocal();
  Duration? get lastReminderDelay => json['lastReminderDelayMs'] is int
      ? Duration(milliseconds: json['lastReminderDelayMs']! as int)
      : null;

  /// Whether this computer pushes [kind] ("completion" / "attention") to
  /// phones, or null when an older desktop did not say.
  bool? computerSends(String kind) {
    final Object? delivery = json['agentDelivery'];
    if (delivery is! Map) return null;
    return delivery[kind] != false;
  }

  bool get computerClipboardOnly {
    final Object? delivery = json['agentDelivery'];
    return delivery is Map && delivery['clipboardOnly'] == true;
  }
}

/// Android's state for one reminder channel.
final class ChannelState {
  const ChannelState({
    required this.blocked,
    required this.sound,
    this.known = true,
  });

  static const ChannelState unknown = ChannelState(
    blocked: false,
    sound: false,
    known: false,
  );

  final bool blocked;
  final bool sound;
  final bool known;

  static ChannelState parse(Object? value) {
    if (value is! Map) return unknown;
    final importance = value['importance'];
    return ChannelState(
      blocked: value['blocked'] == true || importance == 0,
      // At LOW / MIN importance Android won't play the stored channel sound.
      sound: value['sound'] == true && (importance is! int || importance >= 3),
      known: value['sound'] is bool,
    );
  }
}

/// UI-side half of the companion. The service isolate owns all state; this
/// forwards commands and keeps the latest snapshot for the widgets.
final class CompanionController extends ChangeNotifier {
  CompanionController({
    this.preference = const LanguagePreference(),
    ClipboardLookup? clipboardLookup,
  }) {
    _lookup =
        clipboardLookup ??
        ClipboardLookup((command) {
          // Searches must never queue across a service restart.
          if (_serviceReady) FlutterForegroundTask.sendDataToTask(command);
        });
  }
  late final ClipboardLookup _lookup;
  final LanguagePreference preference;
  final language = ValueNotifier(DingLanguage.zh);
  bool _savingLanguage = false;

  static const MethodChannel native = MethodChannel('dingdong/native');

  bool booting = true;
  String deviceName = '';
  String? activeRoom;
  List<ComputerView> computers = <ComputerView>[];

  /// Phone-wide alert switches, from the service's store.
  bool alertsEnabled = true;
  bool completionAlertsEnabled = true;
  bool attentionAlertsEnabled = true;
  String? pendingPairLink;
  final _transfers = <String, ({String name, int sent, int size})>{};
  ({String name, int sent, int size})? get progress => _transfers[active?.room];
  bool notificationsGranted = true;
  bool batteryUnrestricted = true;
  bool isXiaomi = false;
  bool serviceRunning = false;
  bool _offeredOnPairing = false;
  Future<void>? _asking;
  int _permissionRevision = 0;
  ChannelState completionChannel = ChannelState.unknown;
  ChannelState attentionChannel = ChannelState.unknown;

  final StreamController<String> _toasts = StreamController<String>.broadcast();
  final StreamController<String> _sent = StreamController<String>.broadcast();
  Stream<String> get toasts => _toasts.stream;
  Stream<String> get sentEvents => _sent.stream;

  final List<Map<String, Object?>> _queued = <Map<String, Object?>>[];
  bool _serviceReady = false;
  String? _serviceActiveRoom;

  ComputerView? get active {
    for (final ComputerView computer in computers) {
      if (computer.room == activeRoom) return computer;
    }
    return computers.isEmpty ? null : computers.first;
  }

  Future<void> start() async {
    FlutterForegroundTask.addTaskDataCallback(_onData);
    native.setMethodCallHandler((MethodCall call) async {
      if (call.method == 'launchText' && call.arguments is String) {
        offerPairLink(call.arguments as String);
      }
    });
    await loadLanguage();
    initCompanionService(language.value);
    isXiaomi = await native.invokeMethod<bool>('isXiaomi') ?? false;
    deviceName = await native.invokeMethod<String>('deviceName') ?? '';
    await refreshPermissions();
    final String? launch = await native.invokeMethod<String>('takeLaunchText');
    if (await FlutterForegroundTask.isRunningService) {
      // The reply snapshot marks the service ready and flushes the queue.
      FlutterForegroundTask.sendDataToTask(<String, Object?>{
        'cmd': 'snapshot',
      });
    } else if (await CompanionStore.pairingCount(await companionStoreFile()) >
        0) {
      await _ensureService();
    } else {
      booting = false;
      notifyListeners();
    }
    if (launch != null) offerPairLink(launch);
  }

  Future<void> loadLanguage() async {
    final saved = await preference.read();
    if (!_toasts.isClosed) language.value = saved;
  }

  Future<void> changeLanguage(DingLanguage value) async {
    if (_savingLanguage || language.value == value) return;
    _savingLanguage = true;
    try {
      await preference.write(value);
      if (_toasts.isClosed) return;
      language.value = value;
      initCompanionService(value);
      if (_serviceReady || serviceRunning) {
        send({'cmd': 'language', 'code': value.name});
      }
      try {
        await native.invokeMethod<void>('refreshNotificationChannels');
      } on PlatformException {
        // Existing channel names are also refreshed on the next app launch.
      }
    } on FileSystemException {
      if (!_toasts.isClosed) _toasts.add(language.value.savedLanguageError);
    } finally {
      _savingLanguage = false;
    }
  }

  @override
  void dispose() {
    _lookup.cancel();
    FlutterForegroundTask.removeTaskDataCallback(_onData);
    unawaited(_toasts.close());
    unawaited(_sent.close());
    language.dispose();
    super.dispose();
  }

  Future<void> refreshPermissions() async {
    final revision = ++_permissionRevision;
    final granted =
        await FlutterForegroundTask.checkNotificationPermission() ==
            NotificationPermission.granted &&
        (await native.invokeMethod<bool>('notificationsEnabled') ?? true);
    final unrestricted =
        await native.invokeMethod<bool>('isIgnoringBatteryOptimizations') ??
        true;
    Map<Object?, Object?>? channels;
    try {
      channels = await native.invokeMethod<Map<Object?, Object?>>(
        'notificationChannels',
      );
    } on PlatformException {
      // Older native side: leave channel behavior unspecified.
    }
    final running = await FlutterForegroundTask.isRunningService;
    if (_toasts.isClosed || revision != _permissionRevision) return;
    notificationsGranted = granted && channels?['appEnabled'] != false;
    batteryUnrestricted = unrestricted;
    serviceRunning = running;
    completionChannel = ChannelState.parse(channels?['agent_completion_v2']);
    attentionChannel = ChannelState.parse(channels?['agent_attention_v2']);
    notifyListeners();
  }

  /// Shows the pairing confirmation for a scanned, pasted or opened link.
  void offerPairLink(String text) {
    pendingPairLink = text;
    notifyListeners();
  }

  void cancelPairing() {
    pendingPairLink = null;
    notifyListeners();
  }

  Future<void> confirmPairing(String name) async {
    final String? link = pendingPairLink;
    if (link == null) return;
    final first = computers.isEmpty && alertsEnabled && !_offeredOnPairing;
    pendingPairLink = null;
    if (name.trim().isNotEmpty) deviceName = name.trim();
    notifyListeners();
    await _ensureService();
    send(<String, Object?>{
      'cmd': 'pair',
      'link': link,
      'deviceName': deviceName,
    });
    if (first && !_offeredOnPairing) {
      _offeredOnPairing = true;
      await _offerNotifications(explicit: false);
    }
  }

  Future<void> enableNotifications() => _offerNotifications(explicit: true);

  // Android has a single pending permission callback. A second tap must
  // share it. Pairing must never redirect the user into system settings.
  Future<void> _offerNotifications({required bool explicit}) =>
      _asking ??= _requestNotifications(
        explicit: explicit,
      ).whenComplete(() => _asking = null);

  Future<void> _requestNotifications({required bool explicit}) async {
    try {
      final permission =
          await FlutterForegroundTask.checkNotificationPermission();
      if (_toasts.isClosed) return;
      if (permission == NotificationPermission.denied) {
        await FlutterForegroundTask.requestNotificationPermission();
      } else if (explicit &&
          (permission == NotificationPermission.permanently_denied ||
              !(await native.invokeMethod<bool>('notificationsEnabled') ??
                  true))) {
        final opened = await native.invokeMethod<bool>(
          'openNotificationSettings',
        );
        if (opened != true && !_toasts.isClosed) {
          _toasts.add(language.value.enableInSystem);
        }
      }
    } on PlatformException {
      // Dismissing Android's prompt leaves clipboard pairing intact.
    }
    if (!_toasts.isClosed) await refreshPermissions();
  }

  /// Starts the service if needed. Commands stay queued until its first
  /// snapshot proves the task isolate is listening.
  Future<void> _ensureService() async {
    if (await FlutterForegroundTask.isRunningService) return;
    _serviceReady = false;
    await startCompanionService(language.value);
  }

  void send(Map<String, Object?> command) {
    if (!_serviceReady) {
      _queued.add(command);
      return;
    }
    FlutterForegroundTask.sendDataToTask(command);
  }

  void sendForActive(String cmd, [Map<String, Object?> extra = const {}]) {
    final ComputerView? computer = active;
    if (computer == null) return;
    send(<String, Object?>{'cmd': cmd, 'room': computer.room, ...extra});
  }

  void select(String room) {
    if (activeRoom != room) _lookup.cancel();
    activeRoom = room;
    notifyListeners();
    send(<String, Object?>{'cmd': 'select', 'room': room});
  }

  Set<String> _visibleVersions(String room) {
    final computer = active;
    if (computer == null || computer.room != room) return {};
    return computer.longTextVersions;
  }

  Future<Map<String, String>?> findLongClips(String room, String query) async {
    if (query.trim().isEmpty || _visibleVersions(room).isEmpty) return {};
    final found = await _lookup.search(room, query);
    final visible = _visibleVersions(room);
    found?.removeWhere((version, _) => !visible.contains(version));
    return found;
  }

  Future<String?> readLongClip(String room, String version) async {
    if (!_visibleVersions(room).contains(version)) return null;
    final text = await _lookup.read(room, version);
    return _visibleVersions(room).contains(version) ? text : null;
  }

  @visibleForTesting
  List<List<String>> get queuedReceipts => [
    for (final command in _queued)
      if (command['cmd'] == 'markSeen')
        List<String>.of(command['ids']! as List<String>),
  ];

  void markSeen(ComputerView computer, Iterable<AgentThread> threads) =>
      markActivities(computer, threads.expand((thread) => thread.unreadKeys));

  void markActivities(ComputerView computer, Iterable<String> activityIds) {
    if (active?.room != computer.room) return;
    final keys = activityIds.toSet().toList();
    if (keys.isNotEmpty) {
      send({'cmd': 'markSeen', 'room': computer.room, 'ids': keys});
    }
  }

  void setFavorite(String room, String itemId, bool value) =>
      send({'cmd': 'favorite', 'room': room, 'itemId': itemId, 'value': value});

  int _copyRequest = 0;

  // A room may change, a record id may be reused, or a second copy may
  // finish first. Only the most recent user gesture may write the clipboard.
  Future<void> copyItem(String room, String itemId, String? version) async {
    final request = ++_copyRequest;
    bool available() {
      final computer = active;
      return computer != null &&
          computer.connected &&
          computer.room == room &&
          computer.items.any(
            (item) =>
                item['id'] == itemId &&
                item['version'] == version &&
                item['sensitive'] != true &&
                item['hasContent'] == true &&
                item['fileName'] == null,
          );
    }

    if (version == null || !available()) return;
    final text = await _lookup.read(room, version);
    if (_toasts.isClosed || request != _copyRequest || active?.room != room) {
      return;
    }
    if (text == null || !available()) {
      _toasts.add(language.value.unavailable);
      return;
    }
    await _copyText(text);
  }

  void _onData(Object data) {
    if (data is! Map) return;
    final Map<String, Object?> event = Map<String, Object?>.from(data);
    switch (event['kind']) {
      case 'snapshot':
        final previousRoom = active?.room;
        _serviceReady = true;
        for (final Map<String, Object?> command in _queued) {
          FlutterForegroundTask.sendDataToTask(command);
        }
        _queued.clear();
        booting = false;
        final String? name = event['deviceName'] as String?;
        if (name != null && name.isNotEmpty) deviceName = name;
        computers = <ComputerView>[
          for (final Object? value
              in event['computers'] as List? ?? const <Object?>[])
            if (value is Map) ComputerView(Map<String, Object?>.from(value)),
        ];
        _transfers.removeWhere(
          (room, _) => !computers.any((computer) => computer.room == room),
        );
        final Object? alerts = event['alerts'];
        if (alerts is Map) {
          alertsEnabled = alerts['enabled'] != false;
          completionAlertsEnabled = alerts['completion'] != false;
          attentionAlertsEnabled = alerts['attention'] != false;
        }
        final String? room = event['activeRoom'] as String?;
        // Follow the service when it changes the active computer (a new
        // pairing), and fall back to it when the local choice disappeared.
        if (room != _serviceActiveRoom ||
            computers.every((ComputerView c) => c.room != activeRoom)) {
          activeRoom = room;
        }
        _serviceActiveRoom = room;
        if (active?.room != previousRoom || active?.connected != true) {
          _lookup.cancel();
        }
        notifyListeners();
      case 'clipLookup':
        _lookup.receive(event);
      case 'toast':
        _toasts.add(event['text'] as String? ?? '');
      case 'sent':
        _sent.add(event['room'] as String? ?? '');
      case 'progress':
        final room = event['room'];
        if (room is! String) return;
        if (event['size'] is int) {
          _transfers[room] = (
            name: event['name'] as String? ?? '',
            sent: event['sent'] as int? ?? 0,
            size: event['size']! as int,
          );
        } else {
          _transfers.remove(room);
        }
        if (room == active?.room) notifyListeners();
      case 'downloaded':
        unawaited(_saveDownload(event));
    }
  }

  Future<void> _copyText(String text) async {
    try {
      await Clipboard.setData(ClipboardData(text: text));
      if (!_toasts.isClosed) _toasts.add(language.value.copied);
    } on PlatformException {
      if (!_toasts.isClosed) _toasts.add(language.value.clipboardError);
    }
  }

  Future<void> _saveDownload(Map<String, Object?> event) async {
    try {
      final String? where = await native.invokeMethod<String>(
        'saveToDownloads',
        <String, Object?>{
          'path': event['path'],
          'name': event['name'],
          'mime': event['mime'],
        },
      );
      _toasts.add(language.value.savedTo(where ?? language.value.download));
    } on PlatformException {
      _toasts.add(language.value.saveError);
    } finally {
      // The cached .part copy (up to 25 MB) is no longer needed either way.
      final Object? path = event['path'];
      if (path is String) {
        try {
          await File(path).delete();
        } on FileSystemException {
          // Already gone.
        }
      }
    }
  }
}
