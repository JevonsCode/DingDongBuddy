import 'dart:async';
import 'dart:io';

import 'package:connectivity_plus/connectivity_plus.dart';
import 'package:flutter/foundation.dart' show kDebugMode, setEquals;
import 'package:flutter/widgets.dart';
import 'package:flutter_foreground_task/flutter_foreground_task.dart';
import 'package:flutter_local_notifications/flutter_local_notifications.dart';
import 'package:path_provider/path_provider.dart';

import '../l10n/language.dart';
import '../l10n/preference.dart';
import '../link/agent_event.dart';
import '../link/companion_engine.dart';
import '../link/companion_store.dart';

// Android creates a separate engine for a notification action. Only send
// the opaque occurrence token to the existing service. It validates the
// current state again before touching the notification or its reminder.
@pragma('vm:entry-point')
void onAgentAction(NotificationResponse response) {
  if (response.actionId != 'snooze10') return;
  final parts = response.payload?.split(':');
  if (parts == null ||
      parts.length != 3 ||
      parts.first != 'agent' ||
      parts.last.length != 64) {
    return;
  }
  FlutterForegroundTask.sendDataToTask({'cmd': 'snooze', 'token': parts.last});
}

const String _serviceIconMetaData = 'com.dingdongbuddy.companion.SERVICE_ICON';

Future<File> companionStoreFile() async =>
    File('${(await getApplicationSupportDirectory()).path}/companion.json');

/// Shared by the UI (to start the service) and boot restarts, which reuse the
/// options the plugin persisted on the last start.
void initCompanionService(DingLanguage words) {
  FlutterForegroundTask.init(
    androidNotificationOptions: AndroidNotificationOptions(
      // Created natively in CompanionChannels.kt with importance MIN.
      channelId: 'relay_connection_v1',
      channelName: words.connectionStatus,
      channelImportance: NotificationChannelImportance.MIN,
      priority: NotificationPriority.MIN,
      onlyAlertOnce: true,
    ),
    iosNotificationOptions: const IOSNotificationOptions(
      showNotification: false,
    ),
    foregroundTaskOptions: ForegroundTaskOptions(
      // A 30-second watchdog: Android may hold the reconnect timer while
      // the CPU sleeps, and the tick reconnects a peer whose retry is late.
      eventAction: ForegroundTaskEventAction.repeat(30 * 1000),
      autoRunOnBoot: true,
      autoRunOnMyPackageReplaced: true,
      allowWakeLock: true,
      allowWifiLock: true,
    ),
  );
}

Future<void> startCompanionService(DingLanguage words) async {
  if (await FlutterForegroundTask.isRunningService) return;
  await FlutterForegroundTask.startService(
    serviceId: 7,
    serviceTypes: <ForegroundServiceTypes>[ForegroundServiceTypes.specialUse],
    notificationTitle: 'DingDong',
    notificationText: words.starting,
    notificationIcon: const NotificationIcon(
      metaDataName: _serviceIconMetaData,
    ),
    callback: companionServiceEntryPoint,
  );
}

@pragma('vm:entry-point')
void companionServiceEntryPoint() {
  FlutterForegroundTask.setTaskHandler(CompanionTaskHandler());
}

/// Runs in the foreground service's own isolate and engine, so reminders keep
/// arriving after the UI is closed.
final class CompanionTaskHandler extends TaskHandler {
  CompanionEngine? _engine;
  StreamSubscription<List<ConnectivityResult>>? _connectivity;
  String? _summary;
  final List<Object> _early = <Object>[];

  @override
  Future<void> onStart(DateTime timestamp, TaskStarter starter) async {
    WidgetsFlutterBinding.ensureInitialized();
    final CompanionStore store = await CompanionStore.load(
      await companionStoreFile(),
    );
    final language = await const LanguagePreference().read();
    late final CompanionEngine engine;
    final _LocalAgentNotifier notifier = _LocalAgentNotifier(
      () => engine.words,
    );
    await notifier.initialize();
    engine = CompanionEngine(
      store: store,
      words: language,
      notifier: notifier,
      downloadDirectory: Directory(
        '${(await getTemporaryDirectory()).path}/downloads',
      ),
      emit: FlutterForegroundTask.sendDataToMain,
      onSummary: _updateSummary,
      onEmpty: () => unawaited(FlutterForegroundTask.stopService()),
    );
    _engine = engine;
    engine.start();
    Set<ConnectivityResult>? previous;
    _connectivity = Connectivity().onConnectivityChanged.listen((
      List<ConnectivityResult> results,
    ) {
      final Set<ConnectivityResult> current = results
          .where((ConnectivityResult r) => r != ConnectivityResult.none)
          .toSet();
      final Set<ConnectivityResult>? before = previous;
      previous = current;
      if (current.isEmpty) return;
      if (before == null) {
        engine.networkAvailable();
      } else if (!setEquals(before, current)) {
        // Network 1 → none → Network 2 can leave a stale socket that
        // still looks connected. Rebind it as on a direct route change.
        engine.networkChanged();
      }
    });
    for (final Object data in _early) {
      onReceiveData(data);
    }
    _early.clear();
  }

  void _updateSummary(String summary) {
    if (summary == _summary) return;
    _summary = summary;
    unawaited(
      FlutterForegroundTask.updateService(
        notificationTitle: 'DingDong',
        notificationText: summary,
      ),
    );
  }

  int _ticks = 0;

  @override
  void onRepeatEvent(DateTime timestamp) {
    _ticks += 1;
    // Sparse evidence of whether Android lets the watchdog run.
    if (kDebugMode && _ticks % 5 == 1) {
      debugPrint('DingDongWatchdog tick $_ticks at $timestamp');
    }
    _engine?.tick();
  }

  @override
  void onReceiveData(Object data) {
    final CompanionEngine? engine = _engine;
    if (engine == null) {
      // Commands sent while onStart is still loading the store.
      _early.add(data);
      return;
    }
    if (data is Map) {
      unawaited(engine.handleCommand(Map<String, Object?>.from(data)));
    }
  }

  @override
  void onNotificationPressed() => FlutterForegroundTask.launchApp();

  @override
  Future<void> onDestroy(DateTime timestamp, bool isTimeout) async {
    await _connectivity?.cancel();
    await _engine?.dispose();
  }
}

final class _LocalAgentNotifier implements AgentNotifier, TaggedNotifications {
  _LocalAgentNotifier(this._language);
  final DingLanguage Function() _language;
  final FlutterLocalNotificationsPlugin _plugin =
      FlutterLocalNotificationsPlugin();

  Future<void> initialize() async {
    await _plugin.initialize(
      onDidReceiveBackgroundNotificationResponse: onAgentAction,
      settings: const InitializationSettings(
        android: AndroidInitializationSettings('ic_notification'),
      ),
    );
  }

  @override
  Future<void> show(
    AgentEvent event, {
    required String hostName,
    required String room,
    int count = 1,
    bool quietUpdate = false,
  }) async {
    final tag = event.notificationTag(room);
    // A silent merge may refresh an existing notification. Never recreate
    // a dismissed notification or promote an alert the user muted.
    if (quietUpdate &&
        !(await _plugin.getActiveNotifications()).any(
          (entry) => entry.tag == tag,
        )) {
      return;
    }
    final bool attention = event.needsAttention;
    final canPause = event.actionable && room != 'local-test' && !event.silent;
    // A reminder that arrives long after it was sent is shown, labelled with
    // its delay, on a quiet channel instead of ringing as if it were new.
    final bool late = event.isLate;
    final String channelId = late ? lateChannelId : event.kind.channelId;
    final words = _language();
    final title = [
      event.notificationTitleFrom(hostName, words: words),
      if (count > 1) words.alertCount(count),
    ].join(' · ');
    final body = [
      if (late)
        words.lateBy(
          AgentEvent.formatDelay(event.deliveryDelay!, words: words),
        ),
      event.bodyFor(words),
    ].join(' · ');
    final DateTime? completedAt = event.completedAt;
    await _plugin.show(
      id: _id(tag),
      title: title,
      body: body,
      notificationDetails: NotificationDetails(
        android: AndroidNotificationDetails(
          // Channels (sound, vibration, importance) are owned by
          // CompanionChannels.kt; these values only matter if it is missing.
          channelId,
          late
              ? words.lateAlerts
              : attention
              ? words.agentAttention
              : words.agentCompletion,
          importance: late
              ? Importance.low
              : attention
              ? Importance.high
              : Importance.defaultImportance,
          priority: late
              ? Priority.low
              : attention
              ? Priority.high
              : Priority.defaultPriority,
          tag: tag,
          onlyAlertOnce: quietUpdate,
          silent: quietUpdate || late,
          actions: canPause
              ? [
                  AndroidNotificationAction(
                    'review',
                    words.viewRequest,
                    showsUserInterface: true,
                  ),
                  // Let the service cancel the tagged notification only after
                  // checking the action still describes the visible occurrence.
                  AndroidNotificationAction(
                    'snooze10',
                    words.snoozeRequest,
                    cancelNotification: false,
                  ),
                ]
              : null,
          category: attention
              ? AndroidNotificationCategory.reminder
              : AndroidNotificationCategory.status,
          icon: 'ic_notification',
          // Expanded, the notification shows the Agent's whole message.
          styleInformation: BigTextStyleInformation(
            event.notificationDetail(words: words),
            contentTitle: title,
            summaryText: attention ? words.needsAttention : words.completed,
          ),
          when: completedAt?.millisecondsSinceEpoch,
          showWhen: completedAt != null,
          autoCancel: true,
        ),
      ),
      payload: canPause
          ? 'agent:$tag:${event.actionToken(room)}'
          : 'agent:$tag',
    );
    if (!kDebugMode) return;
    final Duration? delay = event.deliveryDelay;
    debugPrint(
      'DingDongAgent posted kind=${event.kind.name} '
      'channel=$channelId late=$late '
      'sentAt=${event.sentAt?.toIso8601String()} '
      'receivedAt=${event.receivedAt?.toIso8601String()} '
      'postedAt=${DateTime.now().toUtc().toIso8601String()} '
      'delayMs=${delay?.inMilliseconds}',
    );
  }

  // Use a full tag in addition to the Android integer id. Different
  // conversations must not overwrite each other even on an id collision.
  int _id(String tag) => int.parse(tag.substring(0, 7), radix: 16) + 8;

  @override
  Future<void> clear(AgentEvent event, {required String room}) async {
    await clearTag(event.notificationTag(room));
  }

  @override
  Future<void> clearTag(String tag) async {
    await _plugin.cancel(id: _id(tag), tag: tag);
  }

  @override
  Future<void> clearMissed({required String room}) async {
    final tag = AgentEvent.missedTag(room);
    await _plugin.cancel(id: _id(tag), tag: tag);
  }

  @override
  Future<void> showMissed(
    List<AgentEvent> events, {
    required String hostName,
    required String room,
    bool refreshOnly = false,
  }) async {
    if (events.isEmpty) return;
    final tag = AgentEvent.missedTag(room);
    if (refreshOnly &&
        !(await _plugin.getActiveNotifications()).any(
          (entry) => entry.tag == tag,
        )) {
      return;
    }
    final int attention = events
        .where((AgentEvent e) => e.needsAttention)
        .length;
    final words = _language();
    final title =
        '${attention > 0 ? words.missedActions(attention) : words.missedDone(events.length)} · $hostName';
    final String lines = <String>[
      for (final AgentEvent event in events.take(8))
        '${event.needsAttention ? words.needsAttention : words.completed} · ${event.source.isEmpty ? 'Agent' : event.source}'
            ' · ${event.timingLine(words: words)}\n${event.bodyFor(words)}',
      if (events.length > 8) words.missedMore(events.length - 8),
    ].join('\n\n');
    await _plugin.show(
      id: _id(tag),
      title: title,
      body: events.first.bodyFor(words),
      notificationDetails: NotificationDetails(
        android: AndroidNotificationDetails(
          lateChannelId,
          words.lateAlerts,
          tag: tag,
          silent: true,
          onlyAlertOnce: true,
          importance: Importance.low,
          priority: Priority.low,
          icon: 'ic_notification',
          styleInformation: BigTextStyleInformation(
            lines,
            contentTitle: title,
            summaryText: words.caughtUp,
          ),
          autoCancel: true,
        ),
      ),
      payload: 'agent:$tag',
    );
    if (kDebugMode) {
      debugPrint(
        'DingDongAgent missed count=${events.length} refresh=$refreshOnly',
      );
    }
  }
}

/// Quiet channel for reminders that arrived late or were missed offline;
/// created in CompanionChannels.kt.
const String lateChannelId = 'agent_late_v1';
