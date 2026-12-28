import 'package:dingdong_link_protocol/dingdong_link_protocol.dart';
import 'package:dingdong_mobile/ui/companion_controller.dart';
import 'package:dingdong_mobile/ui/home_screen.dart';
import 'package:dingdong_mobile/ui/pairing_screen.dart';
import 'package:dingdong_mobile/ui/settings_screen.dart';
import 'package:dingdong_mobile/ui/tokens.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

const _room = 'AbCdEfGhIjKlMnOpQrStUv';

final _payload = DevicePairingPayload(
  room: _room,
  secret: 'q2v9Jx0rTzM8bW1kLs7nPf4aYc6eHd3uGi5oRj2lKwE',
  hostId: 'qa-desktop',
  hostName: '家里的电脑',
  relayUrl: Uri.parse('https://dingdong.xn--m8txu.com'),
);

Future<CompanionController> _mount(
  WidgetTester tester, {
  Size size = const Size(360, 800),
  double scale = 1,
  bool settings = false,
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  tester.platformDispatcher.textScaleFactorTestValue = scale;
  final messenger = tester.binding.defaultBinaryMessenger;
  messenger.setMockMethodCallHandler(CompanionController.native, (call) async {
    if (call.method == 'appVersion') return '0.4.0';
    fail('Unexpected platform call: ${call.method}');
  });
  final controller = CompanionController()..booting = false;
  if (settings) {
    controller.computers = [
      ComputerView({'room': _room, 'state': 'connected', 'hostName': '家里的电脑'}),
      ComputerView({'room': 'work', 'state': 'connected', 'hostName': '学校电脑'}),
    ];
    controller.activeRoom = _room;
  }
  addTearDown(() {
    messenger.setMockMethodCallHandler(CompanionController.native, null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
    tester.view.resetViewInsets();
    tester.platformDispatcher.clearTextScaleFactorTestValue();
    controller.dispose();
  });
  await tester.pumpWidget(
    MaterialApp(
      theme: dingTheme(Brightness.dark),
      home: settings
          ? SettingsScreen(controller: controller, room: _room)
          : HomeScreen(controller: controller),
    ),
  );
  await tester.pumpAndSettle();
  return controller;
}

void main() {
  testWidgets(
    'transport duration requires a live connection and a timed alert',
    (tester) async {
      final controller = await _mount(tester, settings: true);
      for (final row in [
        ('connected', true),
        ('waiting', true),
        ('connected', false),
      ]) {
        controller.computers = [
          ComputerView({
            'room': _room,
            'state': row.$1,
            'lastMessageAt': '2026-12-26T13:01:03Z',
            if (row.$2) 'lastReminderAt': '2026-12-26T13:01:01Z',
            'lastReminderDelayMs': 250,
          }),
        ];
        controller.select(_room);
        await tester.pumpAndSettle();
        expect(find.textContaining('上次通信'), findsOneWidget);
        expect(
          find.textContaining('提醒传输不足 1 秒'),
          row.$1 == 'connected' && row.$2 ? findsOneWidget : findsNothing,
        );
      }
    },
  );

  testWidgets('pairing help and invalid links disclose no payload', (
    tester,
  ) async {
    final controller = await _mount(tester);
    expect(find.text('扫描二维码').hitTestable(), findsOneWidget);
    expect(find.text('粘贴连接链接').hitTestable(), findsOneWidget);
    await tester.tap(find.byTooltip('连接帮助'));
    await tester.pumpAndSettle();
    expect(find.text('在哪里找到配对码？'), findsOneWidget);
    await tester.tap(find.byTooltip('关闭'));
    await tester.pumpAndSettle();
    controller.offerPairLink('#pair=private_invalid');
    await tester.pumpAndSettle();
    expect(find.textContaining('private_invalid'), findsNothing);
    expect(find.text('没能识别连接链接'), findsOneWidget);
    expect(find.text('连接'), findsNothing);
    await tester.tap(find.text('返回'));
    await tester.pumpAndSettle();
    expect(controller.pendingPairLink, isNull);
    expect(find.text('连接你的电脑'), findsOneWidget);
  });

  for (final size in [const Size(320, 520), const Size(640, 320)]) {
    testWidgets('confirmation preserves typed name on $size at 175%', (
      tester,
    ) async {
      final controller = await _mount(tester, size: size, scale: 1.75);
      controller.offerPairLink(
        'https://dingdong.xn--m8txu.com/app/#pair=${_payload.encode()}',
      );
      await tester.pumpAndSettle();
      expect(find.text('家里的电脑'), findsOneWidget);
      expect(find.textContaining('#pair='), findsNothing);
      expect(find.textContaining(_payload.secret), findsNothing);
      final field = find.byType(TextField);
      await tester.ensureVisible(field);
      await tester.enterText(field, '只在确认后连接');
      for (final inset in [.4, .59, .32, 0.0]) {
        tester.view.viewInsets = FakeViewPadding(bottom: size.height * inset);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(find.text('只在确认后连接'), findsOneWidget);
        expect(tester.testTextInput.isVisible, isTrue);
      }
      await tester.ensureVisible(find.text('连接'));
      await tester.pumpAndSettle();
      expect(find.text('连接').hitTestable(), findsOneWidget);
      expect(controller.computers, isEmpty);
      controller.cancelPairing();
      await tester.pumpAndSettle();
      expect(find.text('家里的电脑'), findsNothing);
    });

    testWidgets('remark text survives compact sheet rearrangement on $size', (
      tester,
    ) async {
      await _mount(tester, settings: true, size: size, scale: 1.3);
      await tester.ensureVisible(find.text('电脑备注'));
      await tester.tap(find.text('电脑备注'));
      await tester.pumpAndSettle();
      final field = find.byType(TextField);
      await tester.ensureVisible(field);
      await tester.enterText(field, '家里的笔记本');
      for (final inset in [.07, .49, .25, 0.0]) {
        tester.view.viewInsets = FakeViewPadding(bottom: size.height * inset);
        await tester.pumpAndSettle();
        expect(tester.testTextInput.isVisible, isTrue);
        expect(find.text('家里的笔记本'), findsOneWidget);
        expect(tester.takeException(), isNull);
      }
    });
  }

  testWidgets('removing a computer always confirms the original room', (
    tester,
  ) async {
    final controller = await _mount(tester, settings: true);
    controller.select('work');
    await tester.pumpAndSettle();
    expect(find.text('这台电脑'), findsOneWidget);
    expect(find.text('手机通知 · 所有电脑'), findsOneWidget);
    await tester.scrollUntilVisible(find.text('删除设备'), 200);
    await tester.pumpAndSettle();
    expect(find.textContaining('0.4.0'), findsOneWidget);
    await tester.tap(find.text('删除设备'));
    await tester.pumpAndSettle();
    expect(find.text('删除这台电脑？'), findsOneWidget);
    expect(find.textContaining('家里的电脑'), findsOneWidget);
    expect(find.textContaining('学校电脑'), findsNothing);
    await tester.tap(find.text('取消'));
    await tester.pumpAndSettle();
    expect(find.text('设备设置'), findsOneWidget);
    expect(controller.computers, hasLength(2));
  });

  testWidgets(
    'a changed room on the same host warns before replacing local records',
    (tester) async {
      final controller = await _mount(tester);
      controller.computers = [
        ComputerView({
          'room': 'previous',
          'hostId': _payload.hostId,
          'hostName': '旧名称',
          'state': 'connected',
        }),
      ];
      controller.activeRoom = 'previous';
      controller.offerPairLink(
        'https://dingdong.xn--m8txu.com/app/#pair=${_payload.encode()}',
      );
      await tester.pumpAndSettle();
      expect(find.text('重新配对这台电脑？'), findsOneWidget);
      expect(find.textContaining('提醒记录、收藏和设置'), findsOneWidget);
      expect(find.text('重新配对'), findsOneWidget);
      expect(find.textContaining(_payload.hostId), findsNothing);
      await tester.tap(find.text('取消'));
      await tester.pumpAndSettle();
      expect(controller.active!.room, 'previous');
      expect(find.text('旧名称'), findsOneWidget);
    },
  );

  testWidgets(
    'the pairing handoff respects reduced motion and has no second scan target',
    (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: dingTheme(Brightness.light),
          home: const MediaQuery(
            data: MediaQueryData(disableAnimations: true),
            child: Scaffold(body: PairingProgress(connecting: true)),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('正在连接电脑'), findsOneWidget);
      expect(find.byType(LinearProgressIndicator), findsNothing);
      expect(find.text('扫描二维码'), findsNothing);
      expect(find.text('连接'), findsNothing);
    },
  );
}
