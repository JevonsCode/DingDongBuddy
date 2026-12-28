import 'dart:async';

import 'package:dingdong_mobile/l10n/language.dart';
import 'package:dingdong_mobile/ui/companion_controller.dart';
import 'package:dingdong_mobile/ui/settings_screen.dart';
import 'package:dingdong_mobile/ui/tokens.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_foreground_task/flutter_foreground_task.dart';
import 'package:flutter_test/flutter_test.dart';

class _Access {
  _Access(this.tester, this.status) {
    messenger.setMockMethodCallHandler(_channel, (call) async {
      switch (call.method) {
        case 'isRunningService':
          return true;
        case 'checkNotificationPermission':
          return status.index;
        case 'requestNotificationPermission':
          prompts++;
          if (cancel) throw PlatformException(code: 'cancelled');
          await hold?.future;
          return status.index;
      }
      throw StateError('Unexpected foreground call ${call.method}');
    });
    messenger.setMockMethodCallHandler(CompanionController.native, (
      call,
    ) async {
      switch (call.method) {
        case 'appVersion':
          return 'qa';
        case 'notificationsEnabled':
          return enabled;
        case 'isIgnoringBatteryOptimizations':
          return true;
        case 'notificationChannels':
          return channels;
        case 'openChannelSettings':
          opened.add((call.arguments as Map)['channel'] as String);
          return channelPage;
        case 'openNotificationSettings':
          opened.add('app');
          return true;
      }
      throw StateError('Unexpected Android call ${call.method}');
    });
    addTearDown(() {
      messenger.setMockMethodCallHandler(_channel, null);
      messenger.setMockMethodCallHandler(CompanionController.native, null);
      controller.dispose();
    });
  }
  final WidgetTester tester;
  static const _channel = MethodChannel('flutter_foreground_task/methods');
  TestDefaultBinaryMessenger get messenger =>
      tester.binding.defaultBinaryMessenger;
  final controller = CompanionController()..booting = false;
  NotificationPermission status;
  bool enabled = true;
  bool channelPage = true;
  bool cancel = false;
  Completer<void>? hold;
  int prompts = 0;
  final opened = <String>[];
  final channels = <String, Object?>{};
  Future<void> pair(String room) async {
    controller.offerPairLink('#pair=fixture-$room');
    await controller.confirmPairing('Fixture');
    controller.computers.add(
      ComputerView({'room': room, 'state': 'connected'}),
    );
    controller.activeRoom = room;
  }

  Future<void> settings() async {
    await controller.refreshPermissions();
    await tester.pumpWidget(
      MaterialApp(
        theme: dingTheme(Brightness.light),
        home: SettingsScreen(
          controller: controller,
          room: controller.activeRoom!,
        ),
      ),
    );
    await tester.pumpAndSettle();
  }
}

void main() {
  testWidgets('a second pairing does not repeat the system prompt', (
    tester,
  ) async {
    final qa = _Access(tester, NotificationPermission.denied);
    await qa.pair('desk');
    await qa.pair('studio');
    await qa.controller.refreshPermissions();
    expect(qa.prompts, 1);
    expect(qa.opened, isEmpty);
    expect(qa.controller.notificationsGranted, isFalse);
  });

  testWidgets('cancelling the system prompt does not interrupt pairing', (
    tester,
  ) async {
    final qa = _Access(tester, NotificationPermission.denied)..cancel = true;
    await qa.pair('desk');
    expect(qa.prompts, 1);
    expect(qa.controller.active?.room, 'desk');
    expect(qa.opened, isEmpty);
    expect(qa.controller.notificationsGranted, isFalse);
  });

  for (final state in [
    NotificationPermission.permanently_denied,
    NotificationPermission.granted,
  ]) {
    testWidgets(
      'blocked access at $state opens settings only on explicit tap',
      (tester) async {
        final qa = _Access(tester, state)..enabled = false;
        await qa.pair('desk');
        await qa.pair('studio');
        expect(qa.prompts, 0);
        expect(qa.opened, isEmpty);
        await qa.controller.enableNotifications();
        expect(qa.prompts, 0);
        expect(qa.opened, ['app']);
      },
    );
  }

  testWidgets('simultaneous taps share one notification request', (
    tester,
  ) async {
    final qa = _Access(tester, NotificationPermission.denied)
      ..hold = Completer<void>();
    final calls = [
      for (int i = 0; i < 5; i++) qa.controller.enableNotifications(),
    ];
    await tester.pump();
    qa.status = NotificationPermission.granted;
    qa.hold!.complete();
    await Future.wait(calls);
    expect(qa.prompts, 1);
    expect(qa.controller.notificationsGranted, isTrue);
    expect(qa.opened, isEmpty);
  });

  testWidgets(
    'disabled system channel opens its setting without a test alert',
    (tester) async {
      final qa = _Access(tester, NotificationPermission.granted);
      await qa.pair('desk');
      qa.channels['agent_attention_v2'] = {'blocked': true};
      qa.channels['agent_completion_v2'] = {'importance': 2, 'sound': true};
      await qa.settings();
      expect(find.text(DingLanguage.zh.silent), findsOneWidget);
      expect(find.text(DingLanguage.zh.blocked), findsOneWidget);
      await tester.ensureVisible(find.text(DingLanguage.zh.onAttention));
      await tester.pumpAndSettle();
      await tester.tap(find.text(DingLanguage.zh.onAttention));
      await tester.pumpAndSettle();
      expect(qa.opened, ['agent_attention_v2']);
      qa.channelPage = false;
      await tester.tap(find.text(DingLanguage.zh.onAttention));
      await tester.pumpAndSettle();
      expect(qa.opened, ['agent_attention_v2', 'agent_attention_v2', 'app']);
    },
  );

  testWidgets('test sheet offers Android settings for blocked categories', (
    tester,
  ) async {
    final qa = _Access(tester, NotificationPermission.granted);
    await qa.pair('desk');
    qa.channels['agent_completion_v2'] = {'blocked': true};
    await qa.settings();
    await tester.scrollUntilVisible(find.text(DingLanguage.zh.test), 210);
    await tester.pumpAndSettle();
    await tester.tap(find.text(DingLanguage.zh.test));
    await tester.pumpAndSettle();
    expect(find.text(DingLanguage.zh.testCompletion), findsNothing);
    expect(find.text(DingLanguage.zh.testAttention), findsOneWidget);
    await tester.tap(find.text('打开完成提醒设置'));
    await tester.pumpAndSettle();
    expect(qa.opened, ['agent_completion_v2']);
  });

  test('connection summaries do not promise notification delivery', () {
    expect(DingLanguage.zh.summaryOne('QA'), isNot(contains('实时送达')));
    expect(DingLanguage.zh.summaryMany(2), isNot(contains('实时送达')));
    expect(DingLanguage.en.summaryMany(2), isNot(contains('alerts are live')));
    expect(
      DingLanguage.en.summaryOne('QA'),
      isNot(contains('alerts are live')),
    );
  });
}
