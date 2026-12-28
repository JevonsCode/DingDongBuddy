import 'dart:io';

import 'package:dingdong_mobile/l10n/localizations.dart';
import 'package:dingdong_mobile/l10n/preference.dart';
import 'package:dingdong_mobile/link/agent_event.dart';
import 'package:dingdong_mobile/link/clipboard_item.dart';
import 'package:dingdong_mobile/ui/companion_controller.dart';
import 'package:dingdong_mobile/ui/formatters.dart';
import 'package:dingdong_mobile/ui/home_screen.dart';
import 'package:dingdong_mobile/ui/tokens.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test(
    'the language setting persists only a two-byte code and defaults to Chinese',
    () async {
      final directory = await Directory('build').createTemp('language-check-');
      addTearDown(() => directory.delete(recursive: true));
      final first = LanguagePreference(directory: directory);
      final next = LanguagePreference(directory: directory);
      expect(await first.read(), DingLanguage.zh);
      for (final language in [
        DingLanguage.en,
        DingLanguage.zh,
        DingLanguage.en,
      ]) {
        await first.write(language);
        expect(await next.read(), language);
        final saved = directory.listSync().single as File;
        expect(await saved.readAsString(), language.name);
        expect(await saved.length(), 2);
      }
      final file = directory.listSync().single as File;
      await file.writeAsString('ENGLISH');
      expect(await next.read(), DingLanguage.zh);
      await file.writeAsBytes([255, 254]);
      expect(await next.read(), DingLanguage.zh);
    },
  );

  test('the UI, service and formatters share a single typed label catalog', () {
    final hardcoded = <String>[];
    for (final dir in ['ui', 'service', 'link']) {
      for (final f in Directory(
        'lib/$dir',
      ).listSync(recursive: true).whereType<File>()) {
        if (!f.path.endsWith('.dart')) continue;
        for (final (index, line) in f.readAsLinesSync().indexed) {
          if (line.trimLeft().startsWith('//') ||
              line.trimLeft().startsWith("r'")) {
            continue;
          }
          if (RegExp(r'[\u4e00-\u9fff]').hasMatch(line)) {
            hardcoded.add('${f.path}:${index + 1}');
          }
        }
      }
    }
    expect(
      hardcoded,
      isEmpty,
      reason:
          'Use DingLanguage for application text, never for original entries.',
    );
    expect(DingLanguage.en.chatCount(1), '1 chat');
    expect(DingLanguage.en.chatCount(3), '3 chats');
    expect(DingLanguage.zh.chatCount(1), '1 个会话');
    expect(DingLanguage.en.matches(1), '1 match');
    expect(DingLanguage.en.matches(0), '0 matches');
    expect(
      formatDuration(
        const Duration(days: 1, hours: 2, minutes: 3, seconds: 4),
        words: DingLanguage.en,
      ),
      '1d 2h 3m 4s',
    );
    expect(
      compactTime(
        DateTime(2026, 3, 4, 8, 7),
        now: DateTime(2026, 3, 5),
        words: DingLanguage.en,
      ),
      'Yesterday 08:07',
    );
  });

  test(
    'translations apply to generated labels only, keeping exact original text',
    () {
      const source = {
        'id': 'a',
        'notificationKind': 'attention',
        'source': 'Codex',
        'task': '完成时提醒',
        'detail': 'Where is 阅读记录？',
      };
      final event = AgentEvent.parse({...source, 'title': 'Agent 需要你处理'})!;
      final restored = AgentEvent.parse(
        event.receivedNow().copyWith(unseen: false).toJson(),
      )!;
      expect(restored.titleFor(DingLanguage.en), 'Codex · Agent 需要你处理');
      expect(
        restored.notificationDetail(words: DingLanguage.en),
        contains('Where is 阅读记录？'),
      );
      expect(
        restored.notificationDetail(words: DingLanguage.en),
        contains('Task · 完成时提醒'),
      );
      final generated = AgentEvent.parse(source)!;
      final roundTrip = AgentEvent.parse(generated.receivedNow().toJson())!;
      expect(roundTrip.titleFor(DingLanguage.en), 'Codex · Action required');
      expect(roundTrip.titleFor(DingLanguage.zh), 'Codex · Agent 需要你处理');
      expect(
        roundTrip.notificationTag('room'),
        generated.notificationTag('room'),
      );
      final sensitive = ClipboardItem.parse({
        'id': 'p',
        'sensitive': true,
        'sources': ['秘密来源'],
        'title': '姓名',
        'content': 'raw',
        'fileName': 'private.txt',
        'fileSize': 300,
      })!.toSnapshot(words: DingLanguage.en);
      expect(sensitive['title'], 'Sensitive item');
      expect(sensitive['source'], isNull);
      expect(sensitive['fileName'], isNull);
      expect(sensitive['fileSize'], isNull);
      expect(sensitive['preview'], isNull);
      expect(sensitive['hasContent'], isFalse);
    },
  );

  testWidgets(
    'switching language keeps the selected computer, draft, original data and unread state',
    (tester) async {
      final controller = CompanionController()
        ..booting = false
        ..activeRoom = 'local'
        ..computers = [
          ComputerView({
            'room': 'local',
            'state': 'connected',
            'hostName': '工作室电脑',
            'items': [
              {
                'id': 'a',
                'title': '发布记录',
                'preview': 'Where is 阅读记录？',
                'kind': 'text',
                'hasContent': true,
                'favorite': true,
              },
            ],
            'events': [
              {
                'id': 'r',
                'summary': '请确认选择 A',
                'unseen': true,
                'notificationKind': 'attention',
                'detail': '原始正文不可翻译',
              },
            ],
          }),
        ];
      addTearDown(controller.dispose);
      await tester.pumpWidget(_app(controller));
      await tester.pumpAndSettle();
      expect(find.text('剪贴板'), findsOneWidget);
      await tester.enterText(find.byType(TextField).last, 'Original draft 草稿');
      await tester.pumpAndSettle();
      controller.language.value = DingLanguage.en;
      await tester.pumpAndSettle();
      expect(find.text('Clipboard'), findsOneWidget);
      expect(find.text('Starred 1'), findsOneWidget);
      expect(find.text('Original draft 草稿'), findsOneWidget);
      expect(find.text('工作室电脑'), findsWidgets);
      expect(find.text('发布记录'), findsOneWidget);
      expect(find.text('Where is 阅读记录？'), findsOneWidget);
      expect(controller.active?.room, 'local');
      await tester.tap(find.text('AI alerts'));
      await tester.pumpAndSettle();
      expect(find.text('Pending 1'), findsOneWidget);
      expect(find.text('请确认选择 A'), findsOneWidget);
      expect(controller.active?.unseenCount, 1);
      await tester.tap(find.text('请确认选择 A'));
      await tester.pumpAndSettle();
      expect(find.text('Alert details'), findsOneWidget);
      expect(find.textContaining('原始正文不可翻译', findRichText: true), findsWidgets);
      await tester.tap(find.byTooltip('Close'));
      await tester.pumpAndSettle();
      controller.language.value = DingLanguage.zh;
      await tester.pumpAndSettle();
      expect(find.text('待处理 1'), findsOneWidget);
      await tester.tap(find.text('剪贴板'));
      await tester.pumpAndSettle();
      expect(find.text('Original draft 草稿'), findsOneWidget);
    },
  );

  testWidgets(
    'unpaired setup supports a language picker without touching the clipboard',
    (tester) async {
      final controller = CompanionController()..booting = false;
      addTearDown(controller.dispose);
      await tester.pumpWidget(_app(controller));
      await tester.pumpAndSettle();
      await tester.tap(find.text('EN'));
      await tester.pumpAndSettle();
      expect(find.text('English'), findsOneWidget);
      expect(find.text('简体中文'), findsOneWidget);
      await tester.tap(find.byTooltip('关闭'));
      await tester.pumpAndSettle();
      controller.language.value = DingLanguage.en;
      await tester.pumpAndSettle();
      expect(find.text('Scan QR code'), findsOneWidget);
      expect(find.text('Paste pairing link'), findsOneWidget);
      await tester.tap(find.text('中文'));
      await tester.pumpAndSettle();
      expect(find.text('Choose a language'), findsOneWidget);
      await tester.tap(find.byTooltip('Close'));
      await tester.pumpAndSettle();
      expect(controller.pendingPairLink, isNull);
    },
  );
}

Widget _app(CompanionController controller) => ValueListenableBuilder(
  valueListenable: controller.language,
  builder: (context, language, child) => MaterialApp(
    locale: Locale(language.name),
    localizationsDelegates: DingDelegate.delegates,
    supportedLocales: DingDelegate.locales,
    theme: dingTheme(Brightness.light),
    home: HomeScreen(controller: controller),
  ),
);
