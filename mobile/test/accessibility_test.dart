import 'dart:ui' show SemanticsAction;

import 'package:dingdong_mobile/l10n/localizations.dart';
import 'package:dingdong_mobile/ui/companion_controller.dart';
import 'package:dingdong_mobile/ui/home_screen.dart';
import 'package:dingdong_mobile/ui/settings_screen.dart';
import 'package:dingdong_mobile/ui/tokens.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

enum _Page { start, clips, agents, settings }

final _computer = ComputerView({
  'room': 'desk',
  'state': 'connected',
  'hostName': 'Studio computer · 工作室笔记本电脑',
  'runs': [
    {
      'id': 'run',
      'task': 'Check the app at large display sizes',
      'source': 'Codex',
    },
  ],
  'events': [
    for (int i = 0; i < 3; i++)
      {
        'id': 'event$i',
        'sessionKey': 'chat${i % 2}',
        'notificationKind': i == 0 ? 'attention' : 'completion',
        'source': 'Claude Code',
        'summary': 'Accessibility highlights · 阅读反馈 $i',
        'unseen': true,
        'detail': 'Check spacing and touch targets in landscape mode.',
        'workspacePath': r'C:\work\A-really-long-workspace-name-to-test-layout',
        'completedAt': DateTime.utc(2025, 11, 24, 14, 45 + i).toIso8601String(),
      },
  ],
  'items': [
    {
      'id': 'a',
      'kind': 'text',
      'title': 'Design notes 界面设计',
      'preview': 'Review before Friday at 3 PM.',
      'source': 'Notes',
      'updatedAt': DateTime.now().toIso8601String(),
      'hasContent': true,
    },
    {
      'id': 'b',
      'kind': 'file',
      'title': 'DingDong-phone-specifications-2026-04.pdf',
      'fileName': 'device-2026-04.pdf',
      'fileSize': 53406,
      'favorite': true,
      'downloadable': true,
    },
  ],
});

Future<void> _mount(
  WidgetTester tester,
  DingLanguage lang,
  _Page page, {
  Size size = const Size(390, 844),
  double scale = 1,
  bool dark = false,
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  tester.platformDispatcher.textScaleFactorTestValue = scale;
  final native = tester.binding.defaultBinaryMessenger;
  native.setMockMethodCallHandler(
    CompanionController.native,
    (method) async => method.method == 'appVersion' ? '0.4.1' : null,
  );
  final controller = CompanionController()..booting = false;
  if (page != _Page.start) {
    controller.computers = [_computer];
    controller.activeRoom = 'desk';
  }
  controller.language.value = lang;
  addTearDown(() {
    native.setMockMethodCallHandler(CompanionController.native, null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
    tester.view.resetViewInsets();
    tester.platformDispatcher.clearTextScaleFactorTestValue();
    controller.dispose();
  });
  await tester.pumpWidget(
    MaterialApp(
      theme: dingTheme(dark ? Brightness.dark : Brightness.light),
      locale: Locale(lang.name),
      localizationsDelegates: DingDelegate.delegates,
      supportedLocales: DingDelegate.locales,
      home: page == _Page.settings
          ? SettingsScreen(controller: controller, room: 'desk')
          : HomeScreen(
              controller: controller,
              initialTab: page == _Page.agents ? 1 : 0,
            ),
    ),
  );
  await tester.pumpAndSettle();
}

void main() {
  for (final lang in DingLanguage.values) {
    for (final page in _Page.values) {
      testWidgets(
        '${lang.name} ${page.name} provides labeled Android touch targets',
        (tester) async {
          final semantics = tester.ensureSemantics();
          try {
            await _mount(tester, lang, page);
            await expectLater(
              tester,
              meetsGuideline(androidTapTargetGuideline),
            );
            await expectLater(
              tester,
              meetsGuideline(labeledTapTargetGuideline),
            );
          } finally {
            semantics.dispose();
          }
        },
      );
      testWidgets(
        '${lang.name} ${page.name} fits split screen, landscape, and 200% text',
        (tester) async {
          await _mount(
            tester,
            lang,
            page,
            size: const Size(320, 520),
            scale: 2,
            dark: true,
          );

          for (final size in [
            const Size(320, 352),
            const Size(680, 300),
            const Size(280, 440),
            const Size(800, 520),
          ]) {
            tester.view.physicalSize = size;
            await tester.pumpAndSettle();
          }
        },
      );
    }
    testWidgets(
      '${lang.name} keeps the switcher and both tabs operable by TalkBack',
      (tester) async {
        final handle = tester.ensureSemantics();
        try {
          await _mount(tester, lang, _Page.clips);
          for (final size in [const Size(390, 844), const Size(640, 300)]) {
            tester.view.physicalSize = size;
            await tester.pumpAndSettle();
            for (final label in [
              lang.clipboard,
              lang.alerts,
              'Studio computer',
            ]) {
              final target = find.bySemanticsLabel(
                RegExp(RegExp.escape(label)),
              );
              final node = tester.getSemantics(target.first);
              expect(
                node.getSemanticsData().hasAction(SemanticsAction.tap),
                isTrue,
                reason: label,
              );
            }
          }
        } finally {
          handle.dispose();
        }
      },
    );

    testWidgets(
      '${lang.name} landscape keeps the first result and write action visible at 200%',
      (tester) async {
        await _mount(
          tester,
          lang,
          _Page.clips,
          size: const Size(482, 296),
          scale: 2,
        );
        expect(find.text('Design notes 界面设计').hitTestable(), findsOneWidget);
        expect(find.byTooltip(lang.compose).hitTestable(), findsOneWidget);
        await tester.tap(find.byTooltip(lang.compose));
        await tester.pumpAndSettle();
        expect(tester.testTextInput.isVisible, isTrue);
        await tester.enterText(find.byType(TextField).last, 'Proposal');
        await tester.pumpAndSettle();
        expect(find.text('Proposal'), findsOneWidget);
        await tester.tap(find.byTooltip(lang.foldComposer));
        await tester.pumpAndSettle();
        expect(find.byTooltip(lang.resumeDraft).hitTestable(), findsOneWidget);
        tester.view.physicalSize = const Size(360, 760);
        await tester.pumpAndSettle();
        expect(find.text('Proposal'), findsOneWidget);
      },
    );

    testWidgets(
      '${lang.name} large completion status does not split mid-word before a timestamp',
      (tester) async {
        await _mount(
          tester,
          lang,
          _Page.agents,
          size: const Size(360, 560),
          scale: 2,
        );
        await tester.enterText(find.byType(TextField).first, '反馈 1');
        await tester.pumpAndSettle();
        final status = find.text(lang.completed);
        expect(status, findsOneWidget);
        expect(tester.getSize(status).height, lessThan(46));
      },
    );

    testWidgets(
      '${lang.name} landscape shows the first search hit at 200% and keeps both tabs',
      (tester) async {
        await _mount(
          tester,
          lang,
          _Page.agents,
          size: const Size(482, 296),
          scale: 2,
        );
        await tester.enterText(find.byType(TextField).first, 'highlights');
        await tester.pumpAndSettle();
        final match = find
            .textContaining('Accessibility', findRichText: true)
            .first;
        expect(match.hitTestable(), findsOneWidget);
        await tester.tap(find.byTooltip(lang.clipboard));
        await tester.pumpAndSettle();
        expect(find.byTooltip(lang.compose), findsOneWidget);
        await tester.enterText(find.byType(TextField).first, 'notes');
        await tester.pumpAndSettle();
        expect(
          find
              .textContaining('Design notes', findRichText: true)
              .first
              .hitTestable(),
          findsOneWidget,
        );
        final source = find.text('Notes', findRichText: true).first;
        final time = find.textContaining(RegExp(r'\d\d:\d\d')).first;
        expect(
          tester.getTopLeft(time).dy,
          closeTo(tester.getTopLeft(source).dy, 2),
        );
        for (final label in [lang.clipboard, lang.alerts]) {
          final control = tester.getSemantics(
            find.bySemanticsLabel(RegExp('^${RegExp.escape(label)},')),
          );
          expect(control.rect.width, greaterThanOrEqualTo(48));
          expect(control.rect.height, greaterThanOrEqualTo(48));
          expect(
            control.getSemanticsData().hasAction(SemanticsAction.tap),
            isTrue,
          );
        }
        await tester.tap(find.byTooltip(lang.alerts));
        await tester.pumpAndSettle();
        expect(find.text('highlights'), findsOneWidget);
        await tester.tap(find.byTooltip(lang.clearSearch));
        await tester.pumpAndSettle();
        expect(find.text(lang.clipboard).hitTestable(), findsOneWidget);
      },
    );

    testWidgets(
      '${lang.name} a multiline draft survives narrow windows and a large IME',
      (tester) async {
        await _mount(
          tester,
          lang,
          _Page.clips,
          size: const Size(320, 520),
          scale: 2,
        );
        const draft = 'Draft 第一行\nSecond line\nThird line';
        await tester.enterText(find.byType(TextField).last, draft);
        for (final geometry in [
          (320.0, 520.0, 195.0),
          (640.0, 320.0, 180.0),
          (300.0, 360.0, 232.0),
          (360.0, 800.0, 0.0),
        ]) {
          tester.view.physicalSize = Size(geometry.$1, geometry.$2);
          tester.view.viewInsets = FakeViewPadding(bottom: geometry.$3);
          await tester.pumpAndSettle();
          expect(tester.testTextInput.isVisible, isTrue);
          expect(find.text(draft), findsOneWidget);
        }
      },
    );

    testWidgets(
      '${lang.name} search remains focused while the keyboard rotates',
      (tester) async {
        await _mount(
          tester,
          lang,
          _Page.clips,
          size: const Size(320, 520),
          scale: 1.7,
        );
        await tester.enterText(find.byType(TextField).first, 'Design');
        for (final geometry in [
          (320.0, 520.0, 195.0),
          (640.0, 320.0, 180.0),
          (300.0, 360.0, 232.0),
          (360.0, 800.0, 0.0),
        ]) {
          tester.view.physicalSize = Size(geometry.$1, geometry.$2);
          tester.view.viewInsets = FakeViewPadding(bottom: geometry.$3);
          await tester.pumpAndSettle();

          expect(tester.testTextInput.isVisible, isTrue);
          expect(find.text('Design'), findsOneWidget);
        }
        expect(find.text('Design notes 界面设计'), findsOneWidget);
      },
    );
  }

  test(
    'foreground and status colors stay legible on light and dark surfaces',
    () {
      for (final colors in [DingTokens.light, DingTokens.dark]) {
        double contrast(Color a, Color b) {
          final x = a.computeLuminance() + .05;
          final y = b.computeLuminance() + .05;
          return x > y ? x / y : y / x;
        }

        for (final pair in [
          (colors.text, colors.background),
          (colors.textSecondary, colors.background),
          (colors.text, colors.surface),
          (colors.textSecondary, colors.surface),
          (colors.accent, colors.surface),
          (colors.accent, colors.accentSoft),
          (colors.attention, colors.attentionSoft),
          (colors.success, colors.successSoft),
          (colors.onAccent, colors.accent),
          (colors.onAccent, colors.danger),
          (colors.coral, colors.surface),
          (colors.attention, colors.surface),
        ]) {
          expect(
            contrast(pair.$1, pair.$2),
            greaterThanOrEqualTo(4.5),
            reason: '$pair',
          );
        }
      }
    },
  );
}
