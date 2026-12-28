import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_foreground_task/flutter_foreground_task.dart';
import 'package:flutter_local_notifications/flutter_local_notifications.dart';

import 'l10n/localizations.dart';
import 'service/companion_service.dart' show onAgentAction;
import 'ui/companion_controller.dart';
import 'ui/home_screen.dart';
import 'ui/tokens.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  // Port between this UI isolate and the service isolate that owns sockets.
  FlutterForegroundTask.initCommunicationPort();
  final GlobalKey<HomeScreenState> home = GlobalKey<HomeScreenState>();
  final FlutterLocalNotificationsPlugin notifications =
      FlutterLocalNotificationsPlugin();
  await notifications.initialize(
    onDidReceiveBackgroundNotificationResponse: onAgentAction,
    settings: const InitializationSettings(
      android: AndroidInitializationSettings('ic_notification'),
    ),
    // Tapping an Agent reminder while the app is open shows the Agent tab.
    onDidReceiveNotificationResponse: (NotificationResponse response) {
      final payload = response.payload;
      if (payload == 'agent' || payload?.startsWith('agent:') == true) {
        home.currentState?.showAgentTab(
          payload == 'agent' ? null : payload!.substring(6),
        );
      }
    },
  );
  final NotificationAppLaunchDetails? launch = await notifications
      .getNotificationAppLaunchDetails();
  final payload = launch?.notificationResponse?.payload;
  final bool openedFromReminder =
      launch?.didNotificationLaunchApp == true &&
      (payload == 'agent' || payload?.startsWith('agent:') == true);
  final CompanionController controller = CompanionController();
  unawaited(controller.start());
  runApp(
    DingDongApp(
      controller: controller,
      home: home,
      initialTab: openedFromReminder ? 1 : 0,
      initialNotification: openedFromReminder && payload != 'agent'
          ? payload!.substring(6)
          : null,
    ),
  );
}

class DingDongApp extends StatelessWidget {
  const DingDongApp({
    super.key,
    required this.controller,
    required this.home,
    this.initialTab = 0,
    this.initialNotification,
  });

  final CompanionController controller;
  final GlobalKey<HomeScreenState> home;
  final int initialTab;
  final String? initialNotification;

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder<DingLanguage>(
      valueListenable: controller.language,
      builder: (context, language, _) => MaterialApp(
        locale: Locale(language.name),
        localizationsDelegates: DingDelegate.delegates,
        supportedLocales: DingDelegate.locales,
        title: 'DingDong',
        debugShowCheckedModeBanner: false,
        theme: dingTheme(Brightness.light),
        darkTheme: dingTheme(Brightness.dark),
        // WithForegroundTask keeps the service alive when the user leaves via
        // the back button instead of minimising.
        home: WithForegroundTask(
          child: HomeScreen(
            key: home,
            controller: controller,
            initialTab: initialTab,
            initialNotification: initialNotification,
          ),
        ),
      ),
    );
  }
}
