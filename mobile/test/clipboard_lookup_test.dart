import 'package:dingdong_mobile/link/clipboard_item.dart';
import 'package:dingdong_mobile/link/clipboard_lookup.dart';
import 'package:dingdong_mobile/link/text_boundaries.dart';
import 'package:dingdong_mobile/ui/companion_controller.dart';
import 'package:dingdong_mobile/ui/home_screen.dart';
import 'package:dingdong_mobile/ui/inbox_widgets.dart';
import 'package:dingdong_mobile/ui/tokens.dart';
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

final _body =
    'Start of notes\n${"Review on Friday.\n" * 82}Needle? is here.\nFull ending.';
final _item = ClipboardItem.parse({
  'id': 'a',
  'title': 'Friday design review',
  'content': _body,
})!;

void _expectVisibleMatch(WidgetTester tester, String body, String phrase) {
  final text = find.byWidgetPredicate(
    (widget) => widget is RichText && widget.text.toPlainText() == body,
  );
  final paragraph = tester.renderObject<RenderParagraph>(text);
  final viewport = RenderAbstractViewport.of(paragraph) as RenderBox;
  final start = body.indexOf(phrase);
  final selection = TextSelection(
    baseOffset: start,
    extentOffset: start + phrase.length,
  );
  final box = paragraph.getBoxesForSelection(selection).first.toRect();
  final point = paragraph.localToGlobal(box.center, ancestor: viewport);
  expect(
    (Offset.zero & viewport.size).contains(point),
    isTrue,
    reason: 'Match at $point must fit the ${viewport.size} reading area',
  );
}

ComputerView _computer({String version = 'current', bool sensitive = false}) =>
    ComputerView({
      'room': 'desk',
      'hostName': 'Studio',
      'state': 'connected',
      'items': [
        if (sensitive)
          {'id': 'a', 'sensitive': true}
        else
          {..._item.toSnapshot(), 'version': version},
      ],
    });

class _Reader {
  final requests = <Map<String, Object?>>[];
  late final lookup = ClipboardLookup(requests.add);
  late final controller = CompanionController(clipboardLookup: lookup)
    ..booting = false
    ..computers = [
      _computer(),
      ComputerView({'room': 'home', 'state': 'connected'}),
    ]
    ..activeRoom = 'desk';

  Future<void> open(WidgetTester tester) async {
    tester.view.physicalSize = const Size(360, 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(() {
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
      controller.dispose();
    });
    await tester.pumpWidget(
      MaterialApp(
        theme: dingTheme(Brightness.light),
        home: HomeScreen(controller: controller),
      ),
    );
    await tester.pumpAndSettle();
  }

  Future<void> search(WidgetTester tester, String text) async {
    await tester.enterText(find.byType(TextField).first, text);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 160));
  }

  void reply(int index, Map<String, Object?> body) {
    final request = requests[index];
    lookup.receive({
      'room': request['room'],
      'requestId': request['requestId'],
      ...body,
    });
  }
}

void main() {
  test('literal queries include complete graphemes and large pasted text', () {
    const emoji = '👨‍👩‍👧‍👧';
    final hit = literalHit('x${emoji}x', '👧')!;
    expect('x${emoji}x'.substring(hit.start, hit.end), emoji);
    expect(textSuffix('12${emoji}4.txt', 8), '4.txt');
    expect(textPrefix('x${emoji}x', 4), 'x');
    final query = 'a' * 65535;
    final long = ClipboardItem.parse({
      'id': 'qa',
      'content': 'intro\n${query.toUpperCase()}\nend',
    })!;
    expect(literalHit(long.content!, query), (start: 6, end: 6 + query.length));
    final excerpt = long.excerptFor(query)!;
    expect(excerpt.length, lessThanOrEqualTo(ClipboardItem.previewLimit));
    expect(excerpt, startsWith('AAA'));
    expect(excerpt, endsWith('…'));
  });

  test('multi-line excerpts start with the line containing the hit', () {
    final note = ClipboardItem.parse({
      'id': 'qa',
      'content': '${'first note\n\n' * 91}Orchid room\n\nEnd',
    })!;
    expect(note.excerptFor('orchid'), 'Orchid room\n\nEnd');
    final secret = ClipboardItem.parse({
      'id': 'hidden',
      'sensitive': true,
      'content': 'private',
      'title': 'hidden',
      'sources': ['private'],
      'fileName': 'private.txt',
    })!;
    expect(secret.content, isNull);
    expect(secret.source, isNull);
    expect(secret.title, isEmpty);
    expect(secret.fileName, isNull);
  });

  test(
    'snapshot boundaries preserve complete emoji, flags and combining marks',
    () {
      for (final grapheme in ['🔔', '👩‍💻', '🇺🇸', 'e\u0301']) {
        final prefix = 'x' * 599;
        final item = ClipboardItem.parse({
          'id': 'a',
          'content': '$prefix$grapheme!',
        })!;
        expect(item.preview, prefix);
        expect(item.truncated, isTrue);
        expect(item.excerptFor(grapheme), contains(grapheme));
      }
      expect(
        ClipboardItem.parse({'id': 'b', 'content': 'x' * 600})!.truncated,
        isFalse,
      );
    },
  );
  test('excerpt windows never return private, file or nonmatching text', () {
    const expression = 'Needle';
    expect(_item.excerptFor(expression), contains('Needle'));
    expect(_item.excerptFor(expression), isNot(contains('Start of notes')));
    expect(_item.excerptFor('Start'), isNull);
    for (final extra in [
      {'sensitive': true},
      {'fileName': 'test.txt'},
      {'kind': 'image'},
      {'kind': 'file'},
    ]) {
      final clip = ClipboardItem.parse({
        'id': 'a',
        'content': _body,
        ...extra,
      })!;
      expect(clip.excerptFor(expression), isNull);
      expect(clip.preview, isNull);
    }
  });
  testWidgets('short labels keep their full words when a literal result fits', (
    tester,
  ) async {
    for (final pair in [
      ('Friday design review', 'review'),
      ('Run local preview', 'review'),
      ('Choose a notification icon', 'icon'),
    ]) {
      await tester.pumpWidget(
        MaterialApp(
          theme: dingTheme(Brightness.light),
          home: Center(
            child: SizedBox(
              width: 300,
              child: MatchText(
                pair.$1,
                query: pair.$2,
                style: const TextStyle(fontSize: 16),
                maxLines: 2,
                excerpt: true,
              ),
            ),
          ),
        ),
      );
      expect(find.text(pair.$1, findRichText: true), findsOneWidget);
    }
  });
  testWidgets(
    'typing another search invalidates old hits and finds a late match',
    (tester) async {
      final reader = _Reader();
      await reader.open(tester);
      await reader.search(tester, 'old');
      await reader.search(tester, 'Needle?');
      expect(reader.requests, hasLength(2));
      reader.reply(1, {
        'hits': {'current': '…Needle? is here.'},
      });
      await tester.pumpAndSettle();
      expect(
        find.text('…Needle? is here.', findRichText: true),
        findsOneWidget,
      );
      reader.reply(0, {
        'hits': {'current': '…old result'},
      });
      await tester.pumpAndSettle();
      expect(
        find.textContaining('old result', findRichText: true),
        findsNothing,
      );
      expect(find.text('Friday design review'), findsOneWidget);
      await tester.tap(find.text('Friday design review'));
      await tester.pump();
      expect(
        find.textContaining('Full ending.', findRichText: true),
        findsNothing,
      );
      expect(reader.requests, hasLength(3));
      expect(reader.requests.last['version'], 'current');
      reader.reply(2, {'version': 'current', 'text': _body});
      await tester.pumpAndSettle();
      expect(
        find.textContaining('Full ending.', findRichText: true),
        findsOneWidget,
      );
      _expectVisibleMatch(tester, _body, 'Needle?');
      reader.controller.computers = [_computer(sensitive: true)];
      reader.controller.select('desk');
      await tester.pumpAndSettle();
      expect(
        find.textContaining('Full ending.', findRichText: true),
        findsNothing,
      );
      expect(find.text('Friday design review'), findsNothing);
      expect(reader.requests.map((r) => r['cmd']), [
        'searchClips',
        'searchClips',
        'readClip',
      ]);
    },
  );
  testWidgets(
    'an updated body with an identical preview closes the earlier sheet',
    (tester) async {
      final reader = _Reader();
      await reader.open(tester);
      await tester.tap(find.text('Friday design review'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('展开全文'));
      await tester.pump();
      reader.controller.computers = [_computer(version: 'new')];
      reader.controller.select('desk');
      reader.reply(0, {'version': 'current', 'text': _body});
      await tester.pumpAndSettle();
      expect(
        find.textContaining('Full ending.', findRichText: true),
        findsNothing,
      );
      expect(find.text('展开全文'), findsNothing);
    },
  );

  testWidgets('keyboard closing during the reveal does not pin a midway line', (
    tester,
  ) async {
    final reader = _Reader();
    await reader.open(tester);
    addTearDown(tester.view.resetViewInsets);
    await reader.search(tester, 'Needle?');
    reader.reply(0, {
      'hits': {'current': '…Needle? is here.'},
    });
    tester.view.viewInsets = const FakeViewPadding(bottom: 314);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Friday design review'));
    await tester.pump();
    final body = '$_body\n${'afterwards\n' * 35}';
    reader.reply(1, {'version': 'current', 'text': body});
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 42));
    for (final inset in [270.0, 206.0, 107.0, 40.0, 0.0]) {
      tester.view.viewInsets = FakeViewPadding(bottom: inset);
      await tester.pump(const Duration(milliseconds: 17));
    }
    await tester.pumpAndSettle();
    _expectVisibleMatch(tester, body, 'Needle?');
  });

  testWidgets('full text and its match survive rotation and 200 percent type', (
    tester,
  ) async {
    final reader = _Reader();
    await reader.open(tester);
    addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
    await reader.search(tester, 'Needle?');
    reader.reply(0, {
      'hits': {'current': '…Needle? is here.'},
    });
    await tester.pumpAndSettle();
    await tester.tap(find.text('Friday design review'));
    await tester.pump();
    expect(reader.requests, hasLength(2));
    final body = '$_body\n${'afterwards\n' * 35}';
    reader.reply(1, {'version': 'current', 'text': body});
    await tester.pumpAndSettle();
    _expectVisibleMatch(tester, body, 'Needle?');
    for (final frame in [
      (const Size(800, 360), 1.0),
      (const Size(320, 530), 2.0),
      (const Size(530, 320), 2.0),
      (const Size(320, 530), 2.0),
      (const Size(360, 800), 1.0),
    ]) {
      tester.view.physicalSize = frame.$1;
      tester.platformDispatcher.textScaleFactorTestValue = frame.$2;
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(find.text('展开全文'), findsNothing);
      _expectVisibleMatch(tester, body, 'Needle?');
      expect(reader.requests, hasLength(2));
    }
  });

  testWidgets(
    'manual reading position stays near the same paragraph after reflow',
    (tester) async {
      final reader = _Reader();
      await reader.open(tester);
      await tester.tap(find.text('Friday design review'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('展开全文'));
      await tester.pump();
      final body = List.generate(
        93,
        (i) =>
            'P${i.toString().padLeft(2, '0')} a slightly longer paragraph to reflow.',
      ).join('\n');
      reader.reply(0, {'version': 'current', 'text': body});
      await tester.pumpAndSettle();
      final finder = find.byWidgetPredicate(
        (widget) => widget is RichText && widget.text.toPlainText() == body,
      );
      final paragraph = tester.renderObject<RenderParagraph>(finder);
      final viewport = RenderAbstractViewport.of(paragraph);
      final start = body.indexOf('P38');
      final target = paragraph
          .getBoxesForSelection(
            TextSelection(baseOffset: start, extentOffset: start + 3),
          )
          .first
          .toRect();
      final scroll = Scrollable.of(tester.element(finder)).position;
      scroll.jumpTo(
        viewport.getOffsetToReveal(paragraph, .36, rect: target).offset,
      );
      await tester.pumpAndSettle();
      _expectVisibleMatch(tester, body, 'P38');
      tester.view.physicalSize = const Size(770, 350);
      await tester.pumpAndSettle();
      _expectVisibleMatch(tester, body, 'P38');
      expect(reader.requests, hasLength(1));
    },
  );

  testWidgets('a failed direct read leaves the excerpt and a manual retry', (
    tester,
  ) async {
    final reader = _Reader();
    await reader.open(tester);
    await reader.search(tester, 'Needle?');
    reader.reply(0, {
      'hits': {'current': '…Needle? is here.'},
    });
    await tester.pumpAndSettle();
    expect(reader.requests, hasLength(1));
    await tester.tap(find.text('Friday design review'));
    await tester.pump();
    expect(reader.requests, hasLength(2));
    reader.reply(1, {});
    await tester.pumpAndSettle();
    expect(find.text('…Needle? is here.', findRichText: true), findsWidgets);
    await tester.tap(find.text('展开全文'));
    await tester.pump();
    reader.reply(2, {'version': 'current', 'text': _body});
    await tester.pumpAndSettle();
    _expectVisibleMatch(tester, _body, 'Needle?');
  });

  testWidgets('a deep hit in an earlier AI message is visible on opening', (
    tester,
  ) async {
    final reader = _Reader();
    final body = '${'测量大字体行高\n' * 48}Orchid room\n${'复查对比度\n' * 24}';
    reader.controller.computers = [
      ComputerView({
        'room': 'desk',
        'hostName': 'Studio',
        'state': 'connected',
        'events': [
          {
            'id': 'new',
            'sessionKey': 'A',
            'summary': '复查设计稿',
            'notificationKind': 'attention',
            'unseen': true,
            'completedAt': '2026-12-26T11:00:00Z',
          },
          {
            'id': 'old',
            'sessionKey': 'A',
            'summary': '上一轮审阅',
            'detail': body,
            'completedAt': '2026-12-26T10:00:00Z',
          },
        ],
      }),
    ];
    await reader.open(tester);
    await tester.tap(find.text('AI 提醒'));
    await tester.pumpAndSettle();
    await reader.search(tester, 'ORCHID');
    await tester.pumpAndSettle();
    expect(find.text('匹配历史记录'), findsOneWidget);
    await tester.tap(find.text('复查设计稿'));
    await tester.pumpAndSettle();
    _expectVisibleMatch(tester, body.trim(), 'Orchid');
  });
  test(
    'switching devices drops pending text and rejects other-room lookups',
    () async {
      final reader = _Reader();
      addTearDown(reader.controller.dispose);
      expect(await reader.controller.readLongClip('home', 'current'), isNull);
      expect(reader.requests, isEmpty);
      final request = reader.controller.readLongClip('desk', 'current');
      reader.reply(0, {'room': 'home', 'version': 'current', 'text': 'other'});
      reader.controller.select('home');
      reader.reply(0, {'version': 'current', 'text': _body});
      expect(await request, isNull);
    },
  );
  testWidgets('copy uses the tapped revision and drops late or replaced text', (
    tester,
  ) async {
    final reader = _Reader();
    await reader.open(tester);
    final copied = <String>[];
    final messenger = tester.binding.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
      if (call.method == 'Clipboard.setData') {
        copied.add((call.arguments as Map)['text'] as String);
      }
      return null;
    });
    addTearDown(
      () => messenger.setMockMethodCallHandler(SystemChannels.platform, null),
    );
    Future<void> tap() async {
      await tester.tap(find.byTooltip('复制').first);
      await tester.pump();
    }

    await tap();
    expect(reader.requests.single['version'], 'current');
    reader.controller.computers = [_computer(version: 'next')];
    reader.controller.select('desk');
    reader.reply(0, {'version': 'current', 'text': 'old'});
    await tester.pumpAndSettle();
    expect(copied, isEmpty);
    await tap();
    await tap();
    reader.reply(2, {'version': 'next', 'text': 'latest'});
    reader.reply(1, {'version': 'next', 'text': 'earlier'});
    await tester.pumpAndSettle();
    expect(copied, ['latest']);
    await tap();
    reader.controller.computers = [
      _computer(),
      ComputerView({'room': 'other', 'state': 'connected'}),
    ];
    reader.controller.select('other');
    reader.reply(3, {'version': 'next', 'text': 'late'});
    await tester.pumpAndSettle();
    expect(copied, ['latest']);
  });
}
