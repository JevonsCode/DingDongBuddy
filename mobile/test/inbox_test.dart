import 'package:dingdong_mobile/link/agent_event.dart';
import 'package:dingdong_mobile/ui/companion_controller.dart';
import 'package:dingdong_mobile/ui/home_screen.dart';
import 'package:dingdong_mobile/ui/tokens.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

Map<String, Object?> _event(
  String id, {
  String? key = 'thread',
  String room = 'desk',
  String conversation = 'legacy',
  bool attention = false,
  String source = 'Codex',
}) => {
  'id': id,
  'activityId': id,
  'sessionKey': ?key,
  'source': source,
  'conversationId': conversation,
  'summary': '$room 提醒 $id',
  'detail': '$room 详情 $id',
  'workspacePath': r'C:\work\very-long-project-name-without-spaces',
  'notificationKind': attention ? 'attention' : 'completion',
  'completedAt': DateTime.utc(2026, 12, 27, 1, int.parse(id)).toIso8601String(),
  'unseen': true,
};

ComputerView _computer(String room) => ComputerView({
  'hostName': '我的电脑 $room',
  'room': room,
  'state': 'connected',
  'events': [
    _event('1', room: room),
    _event('2', attention: true, room: room),
    _event('3', key: 'other', room: room),
  ],
  'items': [
    {
      'id': 'a',
      'title': '构建命令',
      'kind': 'command',
      'favorite': true,
      'preview': 'flutter test',
      'hasContent': true,
    },
    {
      'id': 'b',
      'title': '发布记录',
      'kind': 'text',
      'preview': '周五 19:30',
      'hasContent': true,
    },
    {
      'id': 'f',
      'title': '下载资料',
      'kind': 'file',
      'fileName': 'Android.pdf',
      'fileSize': 1000,
    },
  ],
});

Future<CompanionController> _mount(
  WidgetTester tester, {
  Size size = const Size(390, 844),
  bool dark = false,
  double scale = 1,
  int tab = 0,
  String? tag,
  bool withMissed = false,
  List<Map<String, String>> runs = const [],
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  tester.platformDispatcher.textScaleFactorTestValue = scale;
  final controller = CompanionController()
    ..computers = [
      ComputerView({..._computer('desk').json, 'runs': runs}),
      if (withMissed)
        ComputerView({
          ..._computer('home').json,
          'events': [
            _event('1', room: 'home'),
            {
              ..._event('2', room: 'home', attention: true),
              'missedOffline': true,
            },
            _event('3', room: 'home', key: 'other'),
          ],
        })
      else
        _computer('home'),
    ]
    ..activeRoom = 'desk'
    ..booting = false;
  await tester.pumpWidget(
    MaterialApp(
      theme: dingTheme(dark ? Brightness.dark : Brightness.light),
      home: HomeScreen(
        controller: controller,
        initialTab: tab,
        initialNotification: tag,
      ),
    ),
  );
  await tester.pumpAndSettle();
  addTearDown(() {
    controller.dispose();
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
    tester.view.resetViewInsets();
    tester.platformDispatcher.clearTextScaleFactorTestValue();
  });
  return controller;
}

void main() {
  testWidgets('automatic clipboard titles do not repeat the preview', (
    tester,
  ) async {
    final controller = await _mount(tester);
    const multiline = 'Design 👩‍💻  \r\nNext line';
    controller.computers = [
      ComputerView({
        ..._computer('desk').json,
        'items': [
          {
            'id': 'lines',
            'title': 'Design 👩‍💻',
            'preview': multiline,
            'source': '我的电脑 desk',
            'hasContent': true,
          },
          {
            'id': 'long',
            'title': 'A long email…',
            'preview': 'A long email about design',
            'hasContent': true,
          },
        ],
      }),
    ];
    controller.select('desk');
    await tester.pumpAndSettle();
    expect(find.text('我的电脑 desk'), findsOneWidget);
    expect(find.text('Design 👩‍💻'), findsNothing);
    expect(find.text('A long email…'), findsNothing);
    expect(find.text('A long email about design'), findsOneWidget);
    expect(find.byTooltip('复制'), findsNWidgets(2));
    await tester.tap(find.text(multiline));
    await tester.pumpAndSettle();
    expect(find.text('复制完整内容'), findsOneWidget);
  });

  testWidgets('a hidden type label returns when only its title matches', (
    tester,
  ) async {
    final controller = await _mount(tester);
    controller.computers = [
      ComputerView({
        ..._computer('desk').json,
        'items': [
          {
            'id': 'cmd',
            'title': '命令',
            'kind': 'command',
            'preview': 'dart analyze',
            'hasContent': true,
          },
        ],
      }),
    ];
    controller.select('desk');
    await tester.pumpAndSettle();
    expect(find.text('命令'), findsNothing);
    expect(find.text('dart analyze'), findsOneWidget);
    await tester.enterText(find.byType(TextField).first, '命令');
    await tester.pumpAndSettle();
    expect(find.text('命令', findRichText: true), findsNWidgets(2));
    expect(find.text('dart analyze'), findsOneWidget);
  });

  testWidgets(
    'a long file name retains its format and download state at 200%',
    (tester) async {
      final controller = await _mount(
        tester,
        size: const Size(280, 600),
        scale: 2,
      );
      const name = 'Quarterly-design-review-2026-12-27.docx';
      controller.computers = [
        ComputerView({
          ..._computer('desk').json,
          'items': [
            {
              'id': 'f',
              'title': name,
              'kind': 'file',
              'fileName': name,
              'fileSize': 23456,
            },
          ],
          'pendingFiles': ['f'],
        }),
      ];
      controller.select('desk');
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(find.text(name), findsOneWidget);
      expect(find.text('DOCX'), findsOneWidget);
      expect(find.byTooltip('获取中'), findsOneWidget);
      expect(find.byTooltip('下载'), findsNothing);
    },
  );

  testWidgets(
    'retapping a tab returns to the first result without clearing filters',
    (tester) async {
      final controller = await _mount(tester);
      final computer = ComputerView({
        ..._computer('desk').json,
        'items': [
          for (var i = 0; i < 28; i++)
            {
              'id': 'c$i',
              'title': 'Note number $i',
              'favorite': true,
              'preview': 'Revision $i',
              'hasContent': true,
            },
          {'id': 'other', 'title': 'Not in favorites'},
        ],
        'events': [for (var i = 0; i < 28; i++) _event('$i', key: 'thread-$i')],
      });
      controller.computers = [computer];
      controller.select('desk');
      await tester.pumpAndSettle();
      await tester.tap(find.text('收藏 28'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField).first, 'Note');
      await tester.pumpAndSettle();
      final title = find.text('Note number 0');
      await tester.drag(title, const Offset(0, -610));
      await tester.pumpAndSettle();
      expect(title.hitTestable(), findsNothing);
      await tester.tap(find.text('剪贴板'));
      await tester.pumpAndSettle();
      expect(title.hitTestable(), findsOneWidget);
      expect(find.text('Note'), findsOneWidget);
      expect(find.text('收藏 28'), findsOneWidget);
      await tester.tap(find.text('AI 提醒'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('未读'));
      await tester.pumpAndSettle();
      final first = find.text('desk 提醒 27');
      await tester.drag(first, const Offset(0, -640));
      await tester.pumpAndSettle();
      expect(first.hitTestable(), findsNothing);
      await tester.tap(find.text('AI 提醒'));
      await tester.pumpAndSettle();
      expect(first.hitTestable(), findsOneWidget);
      expect(controller.active!.unseenCount, 28);
      expect(find.text('未读'), findsOneWidget);
    },
  );

  testWidgets('returning from pairing restores the selected AI tab', (
    tester,
  ) async {
    final controller = await _mount(tester);
    await tester.tap(find.text('AI 提醒'));
    await tester.pumpAndSettle();
    expect(find.text('desk 提醒 2').hitTestable(), findsOneWidget);
    controller.offerPairLink('#pair=invalid-fixture');
    await tester.pumpAndSettle();
    controller.cancelPairing();
    await tester.pumpAndSettle();
    expect(find.text('desk 提醒 2').hitTestable(), findsOneWidget);
    expect(find.text('构建命令').hitTestable(), findsNothing);
    expect(tester.widget<PageView>(find.byType(PageView)).controller!.page, 1);
  });

  test('opaque keys take precedence and empty ones opt out', () {
    final c = _computer('desk');
    expect(c.threads, hasLength(2));
    expect(c.unseenCount, 2);
    expect(c.needsAttentionCount, 1);
    expect(c.threads.last.latest.id, '2');
    expect(c.threads.last.unreadKeys, ['2', '1']);
    final one = AgentEvent.parse(_event('1'))!;
    final two = AgentEvent.parse(_event('2'))!;
    expect(one.notificationTag('desk'), two.notificationTag('desk'));
    expect(one.notificationTag('desk'), isNot(one.notificationTag('home')));
    final independent = AgentThread.group([
      AgentEvent.parse(_event('1', key: ''))!,
      AgentEvent.parse(_event('2', key: ''))!,
      AgentEvent.parse(_event('3', key: null))!,
      AgentEvent.parse(_event('4', key: null))!,
      AgentEvent.parse(_event('5', key: null, source: 'Claude Code'))!,
      AgentEvent.parse(_event('6', key: null, conversation: ''))!,
      AgentEvent.parse(_event('7', key: null, conversation: ''))!,
    ]);
    expect(independent, hasLength(6));
    expect(independent.singleWhere((t) => t.events.length > 1).unreadKeys, [
      '4',
      '3',
    ]);
    expect(AgentEvent.parse(independent.last.latest.toJson())!.sessionKey, '');
  });
  testWidgets(
    'pending filter shows an older unread request above a completion',
    (tester) async {
      final controller = await _mount(tester, tab: 1);
      final computer = ComputerView({
        ..._computer('desk').json,
        'events': [
          _event('1', attention: true),
          _event('2', attention: true),
          {..._event('3'), 'silent': true, 'merged': true},
          {..._event('4', key: 'read', attention: true), 'unseen': false},
        ],
      });
      controller.computers = [computer];
      controller.select('desk');
      await tester.pumpAndSettle();
      expect(computer.threads.last.latest.id, '3');
      expect(computer.needsAttentionCount, 1);
      expect(find.text('2 条待处理'), findsOneWidget);
      expect(find.text('desk 提醒 2'), findsOneWidget);
      await tester.tap(find.text('待处理 1'));
      await tester.pumpAndSettle();
      expect(find.text('1 个会话'), findsOneWidget);
      expect(find.text('desk 提醒 2'), findsOneWidget);
      expect(find.text('desk 提醒 4'), findsNothing);
      await tester.tap(find.text('3 条记录'));
      await tester.pumpAndSettle();
      expect(find.text('会话记录 · 3 条'), findsOneWidget);
      expect(controller.queuedReceipts, [
        ['3', '2'],
      ]);
      expect(find.text('Codex · 已读', findRichText: true), findsOneWidget);
      expect(find.text('Codex · 待处理', findRichText: true), findsOneWidget);
      final action = find.text('标为已读');
      await tester.ensureVisible(action);
      await tester.pumpAndSettle();
      await tester.tap(action);
      await tester.pumpAndSettle();
      expect(controller.queuedReceipts, [
        ['3', '2'],
        ['1'],
      ]);
      expect(find.text('Codex · 已读', findRichText: true), findsNWidgets(2));
      expect(action, findsNothing);
    },
  );
  testWidgets('returning to the same card opens the other request', (
    tester,
  ) async {
    final controller = await _mount(tester, tab: 1);
    void update({required bool firstOpen}) {
      controller.computers = [
        ComputerView({
          ..._computer('desk').json,
          'events': [
            _event('1', attention: true),
            {..._event('2', attention: true), 'unseen': firstOpen},
            {..._event('3'), 'unseen': firstOpen},
          ],
        }),
      ];
      controller.select('desk');
    }

    update(firstOpen: true);
    await tester.pumpAndSettle();
    await tester.tap(find.text('desk 提醒 2'));
    await tester.pumpAndSettle();
    update(firstOpen: false);
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('关闭'));
    await tester.pumpAndSettle();
    expect(find.text('desk 提醒 2'), findsNothing);
    expect(find.text('待处理 1'), findsOneWidget);
    await tester.tap(find.text('desk 提醒 1'));
    await tester.pumpAndSettle();
    expect(controller.queuedReceipts, [
      ['3', '2'],
      ['1'],
    ]);
    expect(find.text('标为已读'), findsNothing);
    expect(find.textContaining('desk 详情 2', findRichText: true), findsWidgets);
  });

  testWidgets(
    'an open sheet cannot target a new occurrence or later activity',
    (tester) async {
      final controller = await _mount(
        tester,
        tab: 1,
        size: const Size(320, 640),
        scale: 2,
      );
      void update({required bool changed}) {
        controller.computers = [
          ComputerView({
            ..._computer('desk').json,
            'events': [
              {
                ..._event(changed ? '4' : '1', attention: true),
                'activityId': 'old',
              },
              _event('2', attention: true),
              if (changed) _event('3'),
              if (changed) _event('5', attention: true),
            ],
          }),
        ];
        controller.select('desk');
      }

      update(changed: false);
      await tester.pumpAndSettle();
      final headline = find.text('desk 提醒 2');
      await tester.ensureVisible(headline);
      await tester.pumpAndSettle();
      await tester.tap(headline);
      await tester.pumpAndSettle();
      expect(find.text('标为已读'), findsOneWidget);
      update(changed: true);
      await tester.pumpAndSettle();
      expect(find.text('标为已读'), findsNothing);
      expect(controller.queuedReceipts, [
        ['2'],
      ]);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets('Missed reads one offline request and only offline completions', (
    tester,
  ) async {
    final controller = await _mount(tester, tab: 1);
    controller.computers = [
      ComputerView({
        ..._computer('desk').json,
        'events': [
          {..._event('1', attention: true), 'missedOffline': true},
          {..._event('2', attention: true), 'missedOffline': true},
          {..._event('3'), 'missedOffline': true},
          _event('4', attention: true),
          _event('5'),
        ],
      }),
    ];
    controller.select('desk');
    await tester.pumpAndSettle();
    await tester.tap(find.text('离线期间 1'));
    await tester.pumpAndSettle();
    expect(controller.queuedReceipts, isEmpty);
    await tester.tap(find.text('desk 提醒 2'));
    await tester.pumpAndSettle();
    expect(find.text('会话记录 · 3 条'), findsOneWidget);
    expect(controller.queuedReceipts, [
      ['3', '2'],
    ]);
    final action = find.text('标为已读');
    await tester.ensureVisible(action);
    await tester.pumpAndSettle();
    await tester.tap(action);
    await tester.pumpAndSettle();
    expect(controller.queuedReceipts, [
      ['3', '2'],
      ['1'],
    ]);
  });

  testWidgets('explicit mark all still includes independent requests', (
    tester,
  ) async {
    final controller = await _mount(tester, tab: 1);
    controller.computers = [
      ComputerView({
        ..._computer('desk').json,
        'events': [
          _event('1', attention: true),
          _event('2', attention: true),
          _event('3'),
        ],
      }),
    ];
    controller.select('desk');
    await tester.pumpAndSettle();
    await tester.tap(find.text('全部已读'));
    await tester.pumpAndSettle();
    expect(controller.queuedReceipts, [
      ['3', '2', '1'],
    ]);
  });

  testWidgets(
    'ordinary completions stay grouped without reading an older read request',
    (tester) async {
      final controller = await _mount(tester, tab: 1);
      controller.computers = [
        ComputerView({
          ..._computer('desk').json,
          'events': [
            {..._event('1', attention: true), 'unseen': false},
            _event('2'),
            _event('3'),
          ],
        }),
      ];
      controller.select('desk');
      await tester.pumpAndSettle();
      await tester.tap(find.text('desk 提醒 3'));
      await tester.pumpAndSettle();
      expect(controller.queuedReceipts, [
        ['3', '2'],
      ]);
      expect(find.text('标为已读'), findsNothing);
    },
  );
  testWidgets('search, filter favorites, and preview full copy action', (
    tester,
  ) async {
    await _mount(tester);
    await tester.enterText(find.byType(TextField).first, 'FLUTTER');
    await tester.pumpAndSettle();
    expect(find.text('构建命令'), findsOneWidget);
    expect(find.text('发布记录'), findsNothing);
    await tester.tap(find.byTooltip('清除搜索'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('收藏 1'));
    await tester.pumpAndSettle();
    expect(find.text('发布记录'), findsNothing);
    await tester.tap(find.text('构建命令'));
    await tester.pumpAndSettle();
    expect(find.text('复制完整内容'), findsOneWidget);
  });
  testWidgets(
    'timeline is newest first; tapping the tab does not read other threads',
    (tester) async {
      final controller = await _mount(tester, dark: true);
      await tester.tap(find.text('AI 提醒'));
      await tester.pumpAndSettle();
      expect(controller.active!.unseenCount, 2);
      expect(find.text('desk 提醒 1'), findsNothing);
      await tester.tap(find.text('2 条记录'));
      await tester.pumpAndSettle();
      expect(find.text('会话记录 · 2 条'), findsOneWidget);
      final newer = find.textContaining('desk 详情 2', findRichText: true);
      final older = find.textContaining('desk 详情 1', findRichText: true);
      expect(
        tester.getTopLeft(newer.first).dy,
        lessThan(tester.getTopLeft(older.first).dy),
      );
    },
  );
  testWidgets(
    'notification detail uses an exact occurrence without reading the request',
    (tester) async {
      final event = _computer('desk').threads.last.pendingAttention!;
      final target =
          '${event.notificationTag("desk")}:${event.actionToken("desk")}';
      final controller = await _mount(tester, tab: 1, tag: target);
      expect(controller.queuedReceipts, isEmpty);
      expect(find.text('Codex · 待处理', findRichText: true), findsOneWidget);
      expect(find.text('未读请求'), findsNothing);
      expect(find.text('10 分钟后提醒'), findsOneWidget);
      expect(find.text('标为已读'), findsOneWidget);
      await tester.ensureVisible(find.text('10 分钟后提醒'));
      await tester.tap(find.text('10 分钟后提醒'));
      await tester.pumpAndSettle();
      expect(controller.queuedReceipts, isEmpty);
    },
  );

  testWidgets('open timeline withdraws the call to action on desktop reply', (
    tester,
  ) async {
    final event = _computer('desk').threads.last.pendingAttention!;
    final target =
        '${event.notificationTag("desk")}:${event.actionToken("desk")}';
    final controller = await _mount(tester, tab: 1, tag: target);
    expect(find.text('10 分钟后提醒'), findsOneWidget);
    for (final status in ['suspended', 'resolved']) {
      controller.computers = [
        ComputerView({
          ..._computer('desk').json,
          'events': [
            {..._event('2', attention: true), status: true},
          ],
        }),
      ];
      controller.select('desk');
      await tester.pumpAndSettle();
      expect(find.text('10 分钟后提醒'), findsNothing);
      expect(find.text('标为已读'), findsNothing);
      expect(
        find.textContaining('Agent 需要你处理', findRichText: true),
        findsNothing,
      );
      expect(
        find.text(
          status == 'resolved' ? 'Codex · 已处理' : 'Codex · 确认中',
          findRichText: true,
        ),
        findsWidgets,
      );
      expect(controller.queuedReceipts, isEmpty);
    }
  });

  testWidgets('notification opens only the right computer and session', (
    tester,
  ) async {
    final tag = _computer('home').threads.last.latest.notificationTag('home');
    final controller = await _mount(tester, tab: 1, tag: tag);
    expect(controller.activeRoom, 'home');
    expect(find.text('会话记录 · 2 条'), findsOneWidget);
    expect(find.textContaining('desk 详情', findRichText: true), findsNothing);
  });
  testWidgets(
    'a quiet summary selects its computer without reading any thread',
    (tester) async {
      final tag = AgentEvent.missedTag('home');
      expect(tag, isNot(AgentEvent.missedTag('desk')));
      expect(
        tag,
        isNot(_computer('home').threads.first.latest.notificationTag('home')),
      );
      final controller = await _mount(
        tester,
        tab: 1,
        tag: tag,
        withMissed: true,
      );
      expect(controller.activeRoom, 'home');
      expect(find.text('home 提醒 2'), findsOneWidget);
      expect(find.text('home 提醒 3'), findsNothing);
      expect(find.text('离线期间 1'), findsOneWidget);
      expect(controller.active!.missedThreads.single.unreadKeys, ['2']);
      expect(find.text('会话记录 · 2 条'), findsNothing);
      expect(controller.computers.map((c) => c.unseenCount), [2, 2]);
      await tester.tap(find.text('全部'));
      await tester.pumpAndSettle();
      expect(find.text('home 提醒 3'), findsOneWidget);
      expect(controller.active!.unseenCount, 2);
    },
  );
  testWidgets('drafts do not move across paired computers', (tester) async {
    final controller = await _mount(tester);
    await tester.enterText(find.byType(TextField).last, '只发给办公室电脑');
    controller.select('home');
    await tester.pumpAndSettle();
    expect(find.text('只发给办公室电脑'), findsNothing);
    controller.select('desk');
    await tester.pumpAndSettle();
    expect(find.text('只发给办公室电脑'), findsOneWidget);
  });

  testWidgets(
    'a long source cannot truncate the time on a multi-computer card',
    (tester) async {
      final controller = await _mount(tester, size: const Size(360, 800));
      final now = DateTime.now();
      final stamp = DateTime(now.year, now.month, now.day, 12, 48);
      const origin = 'Office notebook · 很长很长的来源名';
      final computer = ComputerView({
        ..._computer('desk').json,
        'items': [
          {
            'id': 'a',
            'title': '设计评审',
            'source': origin,
            'updatedAt': stamp.toIso8601String(),
            'preview': '工作室',
          },
        ],
      });
      controller.computers = [computer, _computer('home')];
      controller.select('desk');
      await tester.pumpAndSettle();
      expect(find.textContaining('12:48'), findsOneWidget);
      expect(find.text('我的电脑 desk'), findsOneWidget);
      await tester.tap(find.text('设计评审'));
      await tester.pumpAndSettle();
      expect(find.textContaining(origin), findsWidgets);
      expect(find.textContaining('我的电脑 desk'), findsWidgets);
    },
  );
  testWidgets('an expired notification cannot auto-open a later conversation', (
    tester,
  ) async {
    final other = ComputerView({
      ..._computer('desk').json,
      'events': [_event('8', key: 'missing')],
    });
    final tag = other.threads.single.latest.notificationTag('desk');
    final controller = await _mount(tester, tab: 1, tag: tag);
    await tester.pump(const Duration(seconds: 6));
    controller.computers = [other];
    controller.select('desk');
    await tester.pumpAndSettle();
    expect(find.text('提醒详情'), findsNothing);
    expect(controller.active!.unseenCount, 1);
  });
  testWidgets('small inbox condenses runs without obscuring conversations', (
    tester,
  ) async {
    final task = '正在构建项目' * 9;
    await _mount(
      tester,
      size: const Size(320, 520),
      tab: 1,
      runs: [
        {'id': '1', 'task': task, 'source': 'Codex'},
        {'id': '2', 'task': '复查界面', 'source': 'Claude Code'},
      ],
    );
    expect(tester.widget<Text>(find.text(task)).maxLines, 2);
    expect(find.text('复查界面'), findsNothing);
    expect(find.text('2 个会话').hitTestable(), findsOneWidget);
    await tester.tap(find.text(task));
    await tester.pumpAndSettle();
    expect(tester.widget<Text>(find.text(task)).maxLines, isNull);
    expect(find.text('复查界面'), findsOneWidget);
    expect(find.text('2 个会话'), findsNothing);
    expect(tester.takeException(), isNull);
  });
  for (final size in [const Size(320, 520), const Size(640, 320)]) {
    testWidgets('compact $size with large fonts, IME and dark mode', (
      tester,
    ) async {
      await _mount(tester, size: size, scale: 1.4, dark: true);
      await tester.enterText(find.byType(TextField).first, 'test');
      tester.view.viewInsets = FakeViewPadding(bottom: size.height * .49);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      tester.view.resetViewInsets();
      await tester.pumpAndSettle();
      await tester.tap(find.bySemanticsLabel(RegExp('^AI 提醒,')));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
    });
  }

  testWidgets('search survives keyboard resizing and keeps its query', (
    tester,
  ) async {
    await _mount(tester);
    await tester.enterText(find.byType(TextField).first, 'flutter');
    await tester.pumpAndSettle();
    for (final height in [40.0, 240.0, 370.0, 290.0, 0.0]) {
      tester.view.viewInsets = FakeViewPadding(bottom: height);
      await tester.pumpAndSettle();
      expect(find.text('flutter'), findsOneWidget);
      expect(find.text('发布记录'), findsNothing);
      expect(tester.testTextInput.isVisible, isTrue);
    }
  });

  testWidgets(
    'an older reminder can be found without changing the unread filter',
    (tester) async {
      final controller = await _mount(tester, tab: 1);
      await tester.enterText(find.byType(TextField).first, 'desk 详情 1');
      await tester.pumpAndSettle();
      expect(find.text('desk 提醒 2'), findsOneWidget);
      expect(find.text('desk 详情 1'), findsWidgets);
      expect(find.text('desk 提醒 3'), findsNothing);
      expect(find.text('匹配历史记录'), findsOneWidget);
      expect(find.text('全部已读'), findsNothing);
      expect(controller.active!.unseenCount, 2);
      await tester.tap(find.text('desk 提醒 2'));
      await tester.pumpAndSettle();
      expect(find.text('匹配搜索'), findsOneWidget);
      expect(find.text('会话记录 · 2 条'), findsOneWidget);
      expect(controller.queuedReceipts, isEmpty);
      expect(find.textContaining('搜索预览'), findsOneWidget);
      expect(find.text('标为已读'), findsNothing);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'opening a request scrolls past newer completions to the matching record',
    (tester) async {
      final controller = await _mount(tester, tab: 1);
      controller.computers = [
        ComputerView({
          ..._computer('desk').json,
          'events': [
            _event('1', attention: true),
            for (int i = 2; i <= 8; i++) _event('$i'),
          ],
        }),
      ];
      controller.select('desk');
      await tester.pumpAndSettle();
      await tester.tap(find.text('desk 提醒 1'));
      await tester.pumpAndSettle();
      expect(
        find.text('Codex · 已读', findRichText: true).hitTestable(),
        findsOneWidget,
      );
      expect(
        find.textContaining('desk 详情 1', findRichText: true).hitTestable(),
        findsOneWidget,
      );
      expect(controller.queuedReceipts.single, [
        '8',
        '7',
        '6',
        '5',
        '4',
        '3',
        '2',
        '1',
      ]);
    },
  );

  testWidgets(
    'searching a read request or current request leaves both pending requests alone',
    (tester) async {
      final controller = await _mount(tester, tab: 1);
      controller.computers = [
        ComputerView({
          ..._computer('desk').json,
          'events': [
            {..._event('1', attention: true), 'unseen': false},
            _event('2', attention: true),
            _event('3', attention: true),
            _event('4'),
          ],
        }),
      ];
      controller.select('desk');
      await tester.pumpAndSettle();
      for (final target in ['1', '3']) {
        await tester.enterText(find.byType(TextField).first, 'desk 详情 $target');
        await tester.pumpAndSettle();
        await tester.tap(find.text('4 条记录'));
        await tester.pumpAndSettle();
        expect(find.textContaining('搜索预览'), findsOneWidget);
        expect(find.text('Codex · 已读', findRichText: true), findsOneWidget);
        expect(find.text('Codex · 待处理', findRichText: true), findsNWidgets(2));
        expect(find.text('标为已读'), findsNothing);
        expect(controller.queuedReceipts, isEmpty);
        await tester.tap(find.byTooltip('关闭'));
        await tester.pumpAndSettle();
      }
      expect(controller.active!.threads.single.unreadKeys, ['4', '3', '2']);
    },
  );

  testWidgets(
    'queries are independent between tabs and reset when switching computers',
    (tester) async {
      final controller = await _mount(tester);
      await tester.enterText(find.byType(TextField).first, 'flutter');
      await tester.pumpAndSettle();
      await tester.tap(find.text('AI 提醒'));
      await tester.pumpAndSettle();
      expect(find.text('flutter'), findsNothing);
      await tester.enterText(find.byType(TextField).first, 'Codex');
      await tester.pumpAndSettle();
      await tester.tap(find.text('剪贴板'));
      await tester.pumpAndSettle();
      expect(find.text('flutter'), findsOneWidget);
      expect(find.text('发布记录'), findsNothing);
      controller.select('home');
      await tester.pumpAndSettle();
      expect(find.text('flutter'), findsNothing);
      expect(find.text('发布记录'), findsOneWidget);
      await tester.tap(find.text('AI 提醒'));
      await tester.pumpAndSettle();
      expect(find.text('Codex'), findsNothing);
      expect(find.text('home 提醒 2'), findsOneWidget);
    },
  );

  testWidgets(
    'a sensitive entry exposes no title, source, content or actions',
    (tester) async {
      final controller = await _mount(tester);
      controller.computers = [
        ComputerView({
          ..._computer('desk').json,
          'items': [
            {
              'id': 'hidden',
              'kind': 'text',
              'sensitive': true,
              'title': 'private-title',
              'preview': 'private-body',
              'source': 'private-source',
              'hasContent': true,
              'fileName': 'private-file',
              'fileSize': 1024,
            },
          ],
        }),
      ];
      controller.select('desk');
      await tester.pumpAndSettle();
      expect(find.text('敏感内容'), findsOneWidget);
      expect(find.textContaining('private'), findsNothing);
      expect(find.byTooltip('复制'), findsNothing);
      expect(find.byTooltip('下载'), findsNothing);
      expect(find.byTooltip('收藏此条'), findsNothing);
      await tester.enterText(find.byType(TextField).first, 'private');
      await tester.pumpAndSettle();
      expect(find.text('没有匹配的内容'), findsOneWidget);
      expect(find.text('敏感内容'), findsNothing);
    },
  );

  testWidgets('composer and text input coexist on tiny landscape screens', (
    tester,
  ) async {
    await _mount(tester, size: const Size(640, 320), scale: 1.55);
    await tester.tap(find.byTooltip('发送文字或文件'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).last, 'hello\nworld\nagain');
    await tester.pumpAndSettle();
    for (final height in [50.0, 150.0, 195.0, 206.0, 0.0]) {
      tester.view.viewInsets = FakeViewPadding(bottom: height);
      await tester.pumpAndSettle();
      expect(tester.testTextInput.isVisible, isTrue);
      expect(find.text('hello\nworld\nagain'), findsOneWidget);
      expect(tester.takeException(), isNull);
    }
    await tester.tap(find.byTooltip('收起输入框'));
    await tester.pumpAndSettle();
    expect(find.text('hello\nworld\nagain'), findsNothing);
    await tester.tap(find.byTooltip('继续编辑草稿'));
    await tester.pumpAndSettle();
    expect(find.text('hello\nworld\nagain'), findsOneWidget);
  });

  testWidgets('unread request B rises above A when its thread is opened', (
    tester,
  ) async {
    final controller = await _mount(tester, tab: 1);
    void snapshot({required bool readA}) {
      controller.computers = [
        ComputerView({
          ..._computer('desk').json,
          'events': [
            {..._event('1', key: 'A', attention: true), 'unseen': !readA},
            _event('2', key: 'B', attention: true),
            {..._event('3', key: 'A'), 'unseen': !readA},
          ],
        }),
      ];
      controller.select('desk');
    }

    snapshot(readA: false);
    await tester.pumpAndSettle();
    expect(find.text('待处理 2'), findsOneWidget);
    expect(find.text('desk 提醒 1'), findsOneWidget);
    expect(find.text('desk 提醒 2'), findsOneWidget);
    expect(find.text('desk 提醒 3'), findsNothing);
    await tester.tap(find.text('desk 提醒 1'));
    await tester.pumpAndSettle();
    expect(find.text('会话记录 · 2 条'), findsOneWidget);
    expect(controller.queuedReceipts, [
      ['3', '1'],
    ]);
    expect(find.textContaining('desk 详情 2', findRichText: true), findsNothing);
    snapshot(readA: true);
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('关闭'));
    await tester.pumpAndSettle();
    expect(find.text('待处理 1'), findsOneWidget);
    expect(
      tester.getTopLeft(find.text('desk 提醒 2')).dy,
      lessThan(tester.getTopLeft(find.text('desk 提醒 3')).dy),
    );
    await tester.tap(find.text('待处理 1'));
    await tester.pumpAndSettle();
    expect(find.text('desk 提醒 2'), findsOneWidget);
    expect(find.text('desk 提醒 3'), findsNothing);
  });

  testWidgets(
    'search paints just its first result and updates on the next query',
    (tester) async {
      await _mount(tester);
      final search = find.byType(TextField).first;
      Finder outlined(String title) => find.ancestor(
        of: find.text(title),
        matching: find.byWidgetPredicate(
          (widget) =>
              widget is Material &&
              widget.shape is RoundedRectangleBorder &&
              (widget.shape! as RoundedRectangleBorder).side.color ==
                  DingTokens.light.accent,
        ),
      );
      await tester.enterText(search, 'FLUTTER');
      await tester.pumpAndSettle();
      expect(outlined('构建命令'), findsOneWidget);
      await tester.enterText(search, '发布');
      await tester.pumpAndSettle();
      expect(outlined('发布记录'), findsOneWidget);
      expect(outlined('构建命令'), findsNothing);
      await tester.tap(find.byTooltip('清除搜索'));
      await tester.pumpAndSettle();
      expect(outlined('构建命令'), findsNothing);
      expect(outlined('发布记录'), findsNothing);
    },
  );

  testWidgets('a matching run is the first hit before matching threads', (
    tester,
  ) async {
    await _mount(
      tester,
      tab: 1,
      runs: [
        {'id': '1', 'task': '修复桌面端', 'source': 'Codex'},
        {'id': '2', 'task': '生成测试报告', 'source': 'Claude Code'},
      ],
    );
    final search = find.byType(TextField).first;
    Finder outline() => find.byWidgetPredicate(
      (widget) =>
          widget is Material &&
          widget.shape is RoundedRectangleBorder &&
          (widget.shape! as RoundedRectangleBorder).side.color ==
              DingTokens.light.accent,
    );
    await tester.enterText(search, 'Codex');
    await tester.pumpAndSettle();
    expect(outline(), findsOneWidget);
    expect(
      find.descendant(of: outline(), matching: find.text('修复桌面端')),
      findsOneWidget,
    );
    await tester.enterText(search, 'desk');
    await tester.pumpAndSettle();
    expect(outline(), findsOneWidget);
    expect(
      find.descendant(of: outline(), matching: find.text('desk 提醒 2')),
      findsOneWidget,
    );
    await tester.tap(find.byTooltip('清除搜索'));
    await tester.pumpAndSettle();
    expect(outline(), findsNothing);
    expect(tester.testTextInput.isVisible, isFalse);
    expect(find.text('修复桌面端'), findsOneWidget);
  });

  testWidgets('a reclassified item immediately removes its open preview', (
    tester,
  ) async {
    final controller = await _mount(tester);
    await tester.tap(find.text('构建命令'));
    await tester.pumpAndSettle();
    expect(find.text('复制完整内容'), findsOneWidget);
    controller.computers = [
      ComputerView({
        ..._computer('desk').json,
        'items': [
          {..._computer('desk').items.first, 'sensitive': true},
        ],
      }),
    ];
    controller.select('desk');
    await tester.pumpAndSettle();
    expect(find.text('敏感内容'), findsOneWidget);
    expect(find.text('构建命令'), findsNothing);
    expect(find.text('flutter test'), findsNothing);
    expect(find.text('复制完整内容'), findsNothing);
    expect(find.byTooltip('取消收藏'), findsNothing);
    expect(find.textContaining('收藏 1'), findsNothing);
  });
  testWidgets('a notification switching computers hides the old timeline', (
    tester,
  ) async {
    final controller = await _mount(tester, tab: 1);
    await tester.tap(find.text('desk 提醒 2'));
    await tester.pumpAndSettle();
    expect(find.text('会话记录 · 2 条'), findsOneWidget);
    final tag = controller.computers.last.threads.first.latest.notificationTag(
      'home',
    );
    tester.state<HomeScreenState>(find.byType(HomeScreen)).showAgentTab(tag);
    await tester.pumpAndSettle();
    expect(find.text('会话记录 · 2 条'), findsNothing);
    expect(find.text('提醒详情'), findsOneWidget);
    expect(find.textContaining('home 详情 3', findRichText: true), findsWidgets);
    expect(find.text('desk 提醒 2'), findsNothing);
    expect(find.textContaining('desk 详情', findRichText: true), findsNothing);
    expect(find.text('home 提醒 2'), findsOneWidget);
  });
}
