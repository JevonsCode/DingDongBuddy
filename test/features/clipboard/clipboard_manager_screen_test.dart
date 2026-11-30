import 'dart:io';

import 'package:dingdong/app/app_theme.dart';
import 'package:dingdong/core/models/clipboard_record.dart';
import 'package:dingdong/core/models/resource.dart';
import 'package:dingdong/core/platform/desktop_context_menu_gateway.dart';
import 'package:dingdong/core/widgets/compact_switch.dart';
import 'package:dingdong/core/widgets/popup_symbol_icon.dart';
import 'package:dingdong/core/widgets/selection_mark.dart';
import 'package:dingdong/features/clipboard/data/clipboard_repository.dart';
import 'package:dingdong/features/clipboard/domain/clipboard_context_menu.dart';
import 'package:dingdong/features/clipboard/ui/clipboard_group_dialog.dart';
import 'package:dingdong/features/clipboard/ui/clipboard_manager_screen.dart';
import 'package:dingdong/features/clipboard/ui/clipboard_view_model.dart';
import 'package:dingdong/features/library/domain/resource_manager_launcher.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  testWidgets('deep-link request opens category management in the manager', (
    WidgetTester tester,
  ) async {
    final ClipboardViewModel model = ClipboardViewModel(
      InMemoryClipboardStore(),
    )..load();
    addTearDown(model.dispose);

    await tester.pumpWidget(
      MaterialApp(
        home: ClipboardManagerScreen(
          viewModel: model,
          categoryManagementRequestRevision: 1,
        ),
      ),
    );
    await tester.pumpAndSettle();

    expect(
      find.byKey(const Key('clipboard-category-rules-dialog')),
      findsOneWidget,
    );
    expect(find.byKey(const Key('clipboard-manager-search')), findsOneWidget);
  });

  testWidgets(
    'manager source dropdown searches and multi-selects recorded apps',
    (WidgetTester tester) async {
      tester.view.devicePixelRatio = 1;
      tester.view.physicalSize = const Size(1100, 760);
      addTearDown(tester.view.resetDevicePixelRatio);
      addTearDown(tester.view.resetPhysicalSize);
      final DateTime now = DateTime.utc(2026, 7, 31);
      final ClipboardViewModel model = ClipboardViewModel(
        InMemoryClipboardStore(<ClipboardRecord>[
          _record('chrome', now, source: 'Google Chrome · com.google.Chrome'),
          _record(
            'notes',
            now.subtract(const Duration(seconds: 1)),
            source: 'Notes · com.apple.Notes',
          ),
          _record(
            'generic',
            now.subtract(const Duration(seconds: 2)),
            source: 'Clipboard',
          ),
        ]),
      )..load();
      addTearDown(model.dispose);

      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.desktopPanelLight(),
          home: ClipboardManagerScreen(viewModel: model),
        ),
      );

      final Finder dropdown = find.byKey(
        const Key('clipboard-manager-source-filter'),
      );
      final Finder historySearchSurface = find.byKey(
        const Key('clipboard-manager-search-surface'),
      );
      expect(dropdown, findsOneWidget);
      expect(find.text('All sources'), findsOneWidget);
      final Rect dropdownRect = tester.getRect(dropdown);
      final Rect historySearchRect = tester.getRect(historySearchSurface);
      expect(dropdownRect.top, historySearchRect.top);
      expect(dropdownRect.bottom, historySearchRect.bottom);

      await tester.tap(dropdown);
      await tester.pumpAndSettle();

      final Finder menu = find.byKey(
        const Key('clipboard-manager-source-menu'),
      );
      final Finder sourceSearch = find.byKey(
        const Key('clipboard-manager-source-search'),
      );
      final Finder chrome = find.byKey(
        const Key('clipboard-manager-source-bundle:com.google.chrome'),
      );
      final Finder notes = find.byKey(
        const Key('clipboard-manager-source-bundle:com.apple.notes'),
      );
      expect(tester.getSize(menu).width, 280);
      expect(
        tester.getRect(menu).right,
        closeTo(dropdownRect.right, 0.5),
        reason: 'The source menu should keep the header right inset.',
      );
      expect(
        tester
            .getSize(
              find.byKey(const Key('clipboard-manager-source-search-surface')),
            )
            .height,
        34,
      );
      expect(tester.getSize(chrome).height, 30);
      expect(
        find.descendant(of: menu, matching: find.byType(SelectionMark)),
        findsNothing,
      );
      final Finder sourceSearchSurface = find.byKey(
        const Key('clipboard-manager-source-search-surface'),
      );
      final Finder sourceSearchIcon = find.byKey(
        const Key('clipboard-manager-source-search-icon'),
      );
      final Finder sourceEditableText = find.descendant(
        of: sourceSearchSurface,
        matching: find.byType(EditableText),
      );
      expect(
        tester.getRect(sourceSearchIcon).center.dy,
        tester.getRect(sourceSearchSurface).center.dy,
      );
      expect(
        tester.getRect(sourceEditableText).center.dy,
        closeTo(tester.getRect(sourceSearchSurface).center.dy, 0.5),
      );
      final Text chromeLabel = tester.widget<Text>(find.text('Google Chrome'));
      expect(chromeLabel.style?.fontWeight, FontWeight.w400);
      expect(
        tester.getRect(find.text('Google Chrome')).center.dy,
        closeTo(tester.getRect(chrome).center.dy, 0.5),
      );
      expect(sourceSearch, findsOneWidget);
      expect(chrome, findsOneWidget);
      expect(notes, findsOneWidget);
      expect(
        find.byKey(
          const Key('clipboard-manager-source-bundle:com.apple.mobilenotes'),
        ),
        findsNothing,
      );
      expect(
        find.byKey(const Key('clipboard-manager-source-source:clipboard')),
        findsNothing,
      );

      await tester.enterText(sourceSearch, 'notes');
      await tester.pump();
      expect(chrome, findsNothing);
      expect(notes, findsOneWidget);

      await tester.tap(notes);
      await tester.pumpAndSettle();
      expect(
        model.visibleRecords.map((ClipboardRecord item) => item.id),
        <String>['notes'],
      );
      expect(sourceSearch, findsOneWidget);

      await tester.enterText(sourceSearch, '');
      await tester.pump();
      await tester.tap(chrome);
      await tester.pumpAndSettle();
      expect(
        model.visibleRecords.map((ClipboardRecord item) => item.id).toSet(),
        <String>{'chrome', 'notes'},
      );
      expect(find.text('2 sources'), findsOneWidget);

      await tester.tap(find.byKey(const Key('clipboard-manager-source-all')));
      await tester.pumpAndSettle();
      expect(model.selectedSourceIds, isEmpty);
      expect(model.visibleRecords, hasLength(3));
      expect(sourceSearch, findsOneWidget);
    },
  );

  testWidgets('manager shows copy counts and sorts by frequency', (
    WidgetTester tester,
  ) async {
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(1100, 760);
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(tester.view.resetPhysicalSize);
    final DateTime now = DateTime.utc(2026, 8, 7);
    final ClipboardViewModel model = ClipboardViewModel(
      InMemoryClipboardStore(<ClipboardRecord>[
        _record('newest', now),
        _record(
          'frequent',
          now.subtract(const Duration(seconds: 3)),
          copyCount: 7,
        ),
        _record(
          'middle',
          now.subtract(const Duration(seconds: 2)),
          copyCount: 3,
        ),
      ]),
    )..load();
    addTearDown(model.dispose);

    await tester.pumpWidget(
      MaterialApp(home: ClipboardManagerScreen(viewModel: model)),
    );

    expect(
      find.byKey(const Key('clipboard-copy-count-frequent')),
      findsOneWidget,
    );
    expect(find.byKey(const Key('clipboard-manager-sort')), findsOneWidget);

    await tester.tap(find.byKey(const Key('clipboard-manager-sort')));
    await tester.pumpAndSettle();
    await tester.tap(
      find.byKey(const Key('clipboard-manager-sort-copy-count')),
    );
    await tester.pumpAndSettle();

    expect(model.visibleRecords.map((record) => record.id), <String>[
      'frequent',
      'middle',
      'newest',
    ]);
    expect(find.text('Copy count'), findsOneWidget);
  });

  testWidgets('details reveal every source collected for one item', (
    WidgetTester tester,
  ) async {
    final DateTime now = DateTime.utc(2026, 8, 7);
    final ClipboardViewModel model = ClipboardViewModel(
      InMemoryClipboardStore(<ClipboardRecord>[
        _record(
          'multi-source',
          now,
          sources: const <String>['Terminal', 'Google Chrome'],
          copyCount: 3,
        ),
      ]),
    )..load();
    addTearDown(model.dispose);
    await tester.pumpWidget(
      MaterialApp(home: ClipboardManagerScreen(viewModel: model)),
    );

    await tester.tap(
      find.byKey(const ValueKey<String>('clipboard-manager-row-multi-source')),
      buttons: kSecondaryButton,
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('Details'));
    await tester.pumpAndSettle();

    expect(find.text('Sources'), findsOneWidget);
    expect(find.text('Terminal'), findsOneWidget);
    expect(find.text('Google Chrome'), findsOneWidget);
    expect(find.byKey(const Key('clipboard-details-dialog')), findsOneWidget);
    expect(find.text('Copy count'), findsOneWidget);
    expect(find.text('3'), findsOneWidget);
    expect(find.byKey(const Key('clipboard-details-content')), findsOneWidget);
  });

  testWidgets('image rows preview local files inline and in details', (
    WidgetTester tester,
  ) async {
    final String path = File('Assets/Symbols/clipboard.png').absolute.path;
    final DateTime now = DateTime.utc(2026, 11, 30);
    final ClipboardViewModel model = ClipboardViewModel(
      InMemoryClipboardStore(<ClipboardRecord>[
        _record('picture', now).copyWith(content: path, tags: ['image']),
        _record(
          'private',
          now,
        ).copyWith(content: path, tags: ['image', 'sensitive']),
      ]),
    )..load();
    addTearDown(model.dispose);
    await tester.pumpWidget(
      MaterialApp(home: ClipboardManagerScreen(viewModel: model)),
    );

    Finder previewIn(String key) => find.descendant(
      of: find.byKey(Key(key)),
      matching: find.bySemanticsLabel('clipboard.png'),
    );
    final Finder row = previewIn('clipboard-manager-row-picture');
    expect(row, findsOneWidget);
    Future<void> expectDecoded(Finder preview) async {
      final Finder pixels = find.descendant(
        of: preview,
        matching: find.byType(RawImage),
        matchRoot: true,
      );
      final Stopwatch timeout = Stopwatch()..start();
      while (tester.widget<RawImage>(pixels).image == null &&
          timeout.elapsed < const Duration(seconds: 3)) {
        await tester.runAsync(
          () => Future<void>.delayed(const Duration(milliseconds: 10)),
        );
        await tester.pump();
      }
      expect(tester.widget<RawImage>(pixels).image, isNotNull);
    }

    await expectDecoded(row);
    expect(previewIn('clipboard-manager-row-private'), findsNothing);
    await tester.tap(row);
    await tester.pumpAndSettle();
    final Finder preview = previewIn('clipboard-details-dialog');
    expect(preview, findsOneWidget);
    await expectDecoded(preview);
    expect(tester.getSize(preview).height, greaterThan(200));
    expect(find.text(path), findsWidgets);
  });

  testWidgets('unreadable image files keep their paths available', (
    WidgetTester tester,
  ) async {
    final Directory files = Directory.systemTemp.createTempSync(
      'dingdong-preview-',
    );
    addTearDown(() => files.deleteSync(recursive: true));
    final File corrupt = File('${files.path}/corrupt.png')
      ..writeAsStringSync('invalid image bytes');
    final String paths = '${files.path}/missing.png\n${corrupt.path}';
    final ClipboardViewModel model = ClipboardViewModel(
      InMemoryClipboardStore(<ClipboardRecord>[
        _record(
          'unavailable',
          DateTime.utc(2026, 11, 30),
        ).copyWith(content: paths, tags: ['image']),
      ]),
    )..load();
    addTearDown(model.dispose);
    await tester.pumpWidget(
      MaterialApp(home: ClipboardManagerScreen(viewModel: model)),
    );
    await tester.tap(
      find.byKey(const Key('clipboard-manager-row-unavailable')),
    );
    await tester.pumpAndSettle();

    final Stopwatch timeout = Stopwatch()..start();
    while (find.text('Unavailable').evaluate().length < 2 &&
        timeout.elapsed < const Duration(seconds: 3)) {
      await tester.runAsync(
        () => Future<void>.delayed(const Duration(milliseconds: 10)),
      );
      await tester.pump();
    }
    expect(find.text('Unavailable'), findsNWidgets(2));
    expect(find.text(paths), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('keyboard activation opens full clipboard details', (
    WidgetTester tester,
  ) async {
    final DateTime now = DateTime.utc(2026, 8, 7);
    final ClipboardViewModel model = ClipboardViewModel(
      InMemoryClipboardStore(<ClipboardRecord>[
        _record('keyboard-details', now),
      ]),
    )..load();
    addTearDown(model.dispose);
    await tester.pumpWidget(
      MaterialApp(home: ClipboardManagerScreen(viewModel: model)),
    );

    final FocusableActionDetector row = tester.widget(
      find.byKey(const Key('clipboard-manager-open-keyboard-details')),
    );
    row.focusNode!.requestFocus();
    await tester.pump();
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.pumpAndSettle();

    expect(find.byKey(const Key('clipboard-details-dialog')), findsOneWidget);
    expect(find.byKey(const Key('clipboard-details-content')), findsOneWidget);
  });

  testWidgets('bulk manager keeps archive and dedicated delete actions', (
    WidgetTester tester,
  ) async {
    final DateTime now = DateTime.utc(2026, 7, 12);
    final InMemoryClipboardStore store = InMemoryClipboardStore(
      <ClipboardRecord>[_record('first', now), _record('second', now)],
    );
    final ClipboardViewModel model = ClipboardViewModel(store)..load();
    await tester.pumpWidget(
      MaterialApp(home: ClipboardManagerScreen(viewModel: model)),
    );

    expect(find.byType(Checkbox), findsNothing);
    expect(
      tester
          .widgetList<SelectionMark>(find.byType(SelectionMark))
          .every((SelectionMark mark) => !mark.selected),
      isTrue,
    );
    await tester.tap(find.byKey(const Key('clipboard-manager-select-first')));
    await tester.tap(find.byKey(const Key('clipboard-manager-select-second')));
    await tester.pump();
    expect(
      tester
          .widgetList<SelectionMark>(find.byType(SelectionMark))
          .every((SelectionMark mark) => mark.selected),
      isTrue,
    );
    expect(find.byKey(const Key('clipboard-bulk-archive')), findsNothing);
    expect(find.byKey(const Key('clipboard-bulk-archive-to')), findsOneWidget);
    expect(find.byKey(const Key('clipboard-bulk-delete')), findsOneWidget);
    expect(find.text('Enable'), findsNothing);
    expect(find.text('Disable'), findsNothing);
    expect(find.text('Archive'), findsNothing);
    expect(find.text('Archive to…'), findsOneWidget);
  });

  testWidgets('ordinary clipboard rows do not expose drag handles', (
    WidgetTester tester,
  ) async {
    final DateTime now = DateTime.utc(2026, 7, 12);
    final ClipboardViewModel model = ClipboardViewModel(
      InMemoryClipboardStore(<ClipboardRecord>[
        _record('first', now),
        _record('second', now.subtract(const Duration(seconds: 1))),
      ]),
    )..load();
    addTearDown(model.dispose);

    await tester.pumpWidget(
      MaterialApp(home: ClipboardManagerScreen(viewModel: model)),
    );

    expect(find.byType(ReorderableListView), findsNothing);
    expect(find.byType(ReorderableDragStartListener), findsNothing);
  });

  testWidgets('archived clipboard rows expose drag handles and pin markers', (
    WidgetTester tester,
  ) async {
    final DateTime now = DateTime.utc(2026, 7, 12);
    final ClipboardViewModel model = ClipboardViewModel(
      InMemoryClipboardStore(<ClipboardRecord>[
        _record('first', now, group: 'Project'),
        _record(
          'second',
          now.subtract(const Duration(seconds: 1)),
          group: 'Project',
        ),
      ]),
    )..load();
    model.setGroup('Project');
    addTearDown(model.dispose);

    await tester.pumpWidget(
      MaterialApp(home: ClipboardManagerScreen(viewModel: model)),
    );

    expect(find.byType(ReorderableListView), findsOneWidget);
    expect(find.byType(ReorderableDragStartListener), findsNWidgets(2));

    final String firstArchiveId = model.visibleRecords.first.id;
    final _FakeManagerContextMenuGateway menuGateway =
        _FakeManagerContextMenuGateway(
          itemAction: ClipboardContextAction.togglePinned,
        );
    await tester.pumpWidget(
      MaterialApp(
        home: ClipboardManagerScreen(
          viewModel: model,
          contextMenuGateway: menuGateway,
        ),
      ),
    );
    await tester.tap(
      find.byKey(ValueKey<String>('clipboard-manager-row-$firstArchiveId')),
      buttons: kSecondaryButton,
    );
    await tester.pumpAndSettle();

    expect(
      menuGateway.lastItems.where((item) => item.id == 'togglePinned'),
      isNotEmpty,
    );
    expect(
      find.byKey(Key('clipboard-manager-pinned-indicator-$firstArchiveId')),
      findsOneWidget,
    );
  });

  testWidgets('archive group picker becomes searchable after five groups', (
    WidgetTester tester,
  ) async {
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (BuildContext context) => FilledButton(
            onPressed: () => showDialog<Set<String>>(
              context: context,
              builder: (BuildContext context) => const ClipboardGroupDialog(
                availableGroups: <String>[
                  'Alpha',
                  'Beta',
                  'DingDong',
                  'Docs',
                  'Ideas',
                  'Release',
                ],
              ),
            ),
            child: const Text('Open'),
          ),
        ),
      ),
    );

    await tester.tap(find.text('Open'));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('clipboard-group-search')), findsOneWidget);

    await tester.enterText(
      find.byKey(const Key('clipboard-group-search')),
      'ding',
    );
    await tester.pump();

    expect(find.text('DingDong'), findsOneWidget);
    expect(find.text('Alpha'), findsNothing);
  });

  testWidgets('manager rows expose the clipboard context actions', (
    WidgetTester tester,
  ) async {
    final DateTime now = DateTime.utc(2026, 7, 16);
    final InMemoryClipboardStore store = InMemoryClipboardStore(
      <ClipboardRecord>[_record('context-item', now)],
    );
    final ClipboardViewModel model = ClipboardViewModel(store)..load();
    await tester.pumpWidget(
      MaterialApp(home: ClipboardManagerScreen(viewModel: model)),
    );

    await tester.tap(
      find.byKey(const ValueKey<String>('clipboard-manager-row-context-item')),
      buttons: kSecondaryButton,
    );
    await tester.pumpAndSettle();

    expect(find.text('Details'), findsOneWidget);
    expect(find.text('Archive to…'), findsOneWidget);
    expect(find.text('Save as prompt'), findsOneWidget);
    expect(find.text('Delete'), findsOneWidget);

    await tester.tap(find.text('Delete'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Delete').last);
    await tester.pumpAndSettle();
    expect(store.list(limit: 100), isEmpty);
  });

  testWidgets('save as prompt opens the resource editor with a draft', (
    WidgetTester tester,
  ) async {
    final DateTime now = DateTime.utc(2026, 7, 16);
    final ClipboardRecord record = _record('prompt-item', now);
    final InMemoryClipboardStore store = InMemoryClipboardStore(
      <ClipboardRecord>[record],
    );
    final _FakeResourceManagerLauncher launcher =
        _FakeResourceManagerLauncher();
    final ClipboardViewModel model = ClipboardViewModel(store)..load();
    await tester.pumpWidget(
      MaterialApp(
        home: ClipboardManagerScreen(
          viewModel: model,
          resourceManagerLauncher: launcher,
        ),
      ),
    );

    await tester.tap(
      find.byKey(const ValueKey<String>('clipboard-manager-row-prompt-item')),
      buttons: kSecondaryButton,
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('Save as prompt'));
    await tester.pumpAndSettle();

    expect(store.list(limit: 100), hasLength(1));
    expect(launcher.lastCreateRequest?.type, ResourceType.prompt);
    expect(launcher.lastCreateRequest?.title, record.title);
    expect(launcher.lastCreateRequest?.content, record.content);
  });

  testWidgets('manager context menu opens beside the mouse pointer', (
    WidgetTester tester,
  ) async {
    final DateTime now = DateTime.utc(2026, 7, 16);
    final ClipboardViewModel model = ClipboardViewModel(
      InMemoryClipboardStore(<ClipboardRecord>[_record('pointer-item', now)]),
    )..load();
    await tester.pumpWidget(
      MaterialApp(home: ClipboardManagerScreen(viewModel: model)),
    );

    final Finder row = find.byKey(
      const ValueKey<String>('clipboard-manager-row-pointer-item'),
    );
    final Offset pointer = tester.getTopLeft(row) + const Offset(270, 12);
    final TestGesture gesture = await tester.startGesture(
      pointer,
      kind: PointerDeviceKind.mouse,
      buttons: kSecondaryButton,
    );
    await gesture.up();
    await tester.pumpAndSettle();

    final Rect details = tester.getRect(
      find.byKey(const Key('clipboard-manager-action-details')),
    );
    expect((details.left - pointer.dx).abs(), lessThanOrEqualTo(12));
    expect((details.top - pointer.dy).abs(), lessThanOrEqualTo(45));
  });

  testWidgets('manager delegates item menus to the native gateway', (
    WidgetTester tester,
  ) async {
    final DateTime now = DateTime.utc(2026, 7, 16);
    final _FakeManagerContextMenuGateway menuGateway =
        _FakeManagerContextMenuGateway();
    final ClipboardViewModel model = ClipboardViewModel(
      InMemoryClipboardStore(<ClipboardRecord>[_record('native-item', now)]),
    )..load();
    await tester.pumpWidget(
      MaterialApp(
        theme: AppTheme.desktopPanelLight(),
        home: ClipboardManagerScreen(
          viewModel: model,
          contextMenuGateway: menuGateway,
        ),
      ),
    );

    await tester.tap(
      find.byKey(const ValueKey<String>('clipboard-manager-row-native-item')),
      buttons: kSecondaryButton,
    );
    await tester.pumpAndSettle();

    expect(menuGateway.itemShowCount, 1);
    expect(menuGateway.lastIsDark, isFalse);
    expect(menuGateway.lastIncludeShare, isFalse);
    expect(
      menuGateway.lastItems.map((DesktopContextMenuItem item) => item.id),
      containsAll(<String>['details', 'copy', 'delete']),
    );
    expect(
      menuGateway.lastItems.where((item) => item.id == 'togglePinned'),
      isEmpty,
    );
    expect(
      menuGateway.lastItems.where((item) => item.id == 'toggleEnabled'),
      isEmpty,
    );
    expect(
      menuGateway.lastItems.any((item) => item.label == 'Enable'),
      isFalse,
    );
    expect(
      menuGateway.lastItems.any((item) => item.label == 'Disable'),
      isFalse,
    );
    expect(find.byKey(const Key('desktop-context-menu')), findsNothing);
  });

  testWidgets('manager group rename saves and retains its contents', (
    tester,
  ) async {
    final store = InMemoryClipboardStore([
      _record('grouped-item', DateTime.utc(2026), group: 'Project'),
    ]);
    final model = ClipboardViewModel(store)..load();
    await tester.pumpWidget(
      MaterialApp(
        home: ClipboardManagerScreen(
          viewModel: model,
          contextMenuGateway: _FakeManagerContextMenuGateway(
            groupAction: 'rename',
          ),
        ),
      ),
    );
    await tester.tap(
      find.byKey(const Key('clipboard-manager-group-Project')),
      buttons: kSecondaryButton,
    );
    await tester.pumpAndSettle();
    await tester.enterText(
      find.byKey(const Key('clipboard-group-rename-name')),
      'Research',
    );
    await tester.tap(find.byKey(const Key('clipboard-group-rename-save')));
    await tester.pumpAndSettle();
    expect(model.groups, contains('Research'));
    expect(model.groupItemCount('Research'), 1);
    expect(
      find.byKey(const Key('clipboard-manager-group-Research')),
      findsOneWidget,
    );
  });

  testWidgets('manager groups can be deleted from their context menu', (
    WidgetTester tester,
  ) async {
    final DateTime now = DateTime.utc(2026, 7, 16);
    final InMemoryClipboardStore store = InMemoryClipboardStore(
      <ClipboardRecord>[_record('grouped-item', now, group: 'Project')],
    );
    final ClipboardViewModel model = ClipboardViewModel(store)..load();
    final _FakeManagerContextMenuGateway menuGateway =
        _FakeManagerContextMenuGateway(groupAction: 'delete');
    await tester.pumpWidget(
      MaterialApp(
        home: ClipboardManagerScreen(
          viewModel: model,
          contextMenuGateway: menuGateway,
        ),
      ),
    );

    await tester.tap(
      find.byKey(const Key('clipboard-manager-group-Project')),
      buttons: kSecondaryButton,
    );
    await tester.pumpAndSettle();
    expect(menuGateway.groupShowCount, 1);
    expect(
      find.byKey(const Key('clipboard-group-action-delete')),
      findsNothing,
    );
    await tester.tap(find.byKey(const Key('clipboard-delete-group-confirm')));
    await tester.pumpAndSettle();

    expect(model.groups, isEmpty);
    expect(store.list(limit: 100), hasLength(1));
    expect(store.list(limit: 100).single.groupNames, isEmpty);
  });

  testWidgets('users can add a regular-expression category', (
    WidgetTester tester,
  ) async {
    final DateTime now = DateTime.utc(2026, 7, 16);
    final ClipboardViewModel model = ClipboardViewModel(
      InMemoryClipboardStore(<ClipboardRecord>[_record('dingdong', now)]),
    )..load();
    await tester.pumpWidget(
      MaterialApp(home: ClipboardManagerScreen(viewModel: model)),
    );

    await tester.tap(find.byKey(const Key('clipboard-manager-categories')));
    await tester.pumpAndSettle();
    final Finder dialog = find.byKey(
      const Key('clipboard-category-rules-dialog'),
    );
    expect(tester.getSize(dialog).height, lessThan(430));
    expect(
      find.descendant(
        of: dialog,
        matching: find.byType(ReorderableDragStartListener),
      ),
      findsNWidgets(model.categoryRules.length),
    );
    final Finder textDeleteButton = find.byKey(
      const Key('clipboard-category-delete-text'),
    );
    expect(
      find.descendant(
        of: textDeleteButton,
        matching: find.byType(PopupSymbolIcon),
      ),
      findsOneWidget,
    );
    expect(
      <String>['links', 'images', 'files', 'text'].every((String id) {
        final PopupSymbolIcon icon = tester.widget<PopupSymbolIcon>(
          find.descendant(
            of: find.byKey(Key('clipboard-category-icon-$id')),
            matching: find.byType(PopupSymbolIcon),
          ),
        );
        return icon.symbol ==
            switch (id) {
              'links' => 'link',
              'images' => 'image',
              'files' => 'file',
              _ => 'text',
            };
      }),
      isTrue,
    );
    await tester.tap(textDeleteButton);
    await tester.pumpAndSettle();
    expect(find.text('Delete this category?'), findsOneWidget);
    expect(model.categoryRules.any((rule) => rule.id == 'text'), isTrue);
    await tester.tap(
      find.byKey(const Key('clipboard-category-delete-confirm')),
    );
    await tester.pumpAndSettle();
    expect(model.categoryRules.any((rule) => rule.id == 'text'), isFalse);
    expect(
      find.byKey(const Key('clipboard-category-edit-links')),
      findsOneWidget,
    );
    await tester.tap(find.byKey(const Key('clipboard-category-add')));
    await tester.pumpAndSettle();
    expect(find.byType(Switch), findsNothing);
    expect(find.byType(CompactSwitch), findsNWidgets(2));
    expect(
      tester
          .getSize(find.byKey(const Key('clipboard-category-rules-dialog')))
          .width,
      lessThanOrEqualTo(620),
    );
    await tester.enterText(
      find.byKey(const Key('clipboard-category-name')),
      'DingDong project',
    );
    await tester.enterText(
      find.byKey(const Key('clipboard-category-content-regex')),
      'dingdong',
    );
    await tester.ensureVisible(
      find.byKey(const Key('clipboard-category-save')),
    );
    await tester.tap(find.byKey(const Key('clipboard-category-save')));
    await tester.pumpAndSettle();

    expect(
      model.categoryRules.any(
        (rule) =>
            rule.name == 'DingDong project' &&
            rule.contentPattern == 'dingdong',
      ),
      isTrue,
    );
  });
}

ClipboardRecord _record(
  String id,
  DateTime now, {
  String group = '',
  String? source,
  List<String> sources = const <String>[],
  int copyCount = 1,
}) => ClipboardRecord(
  id: id,
  group: group,
  title: id,
  content: '$id content',
  tags: const <String>['clipboard', 'text'],
  source: source,
  sources: sources,
  copyCount: copyCount,
  pinned: false,
  enabled: true,
  activation: 'taskMatch',
  createdAt: now,
  updatedAt: now,
);

final class _FakeResourceManagerLauncher implements ResourceManagerLauncher {
  ResourceManagerCreateRequest? lastCreateRequest;

  @override
  Future<void> show({
    String? editingResourceId,
    ResourceManagerCreateRequest? createRequest,
    ResourceManagerDestination destination =
        ResourceManagerDestination.resources,
  }) async {
    lastCreateRequest = createRequest;
  }
}

final class _FakeManagerContextMenuGateway
    implements DesktopContextMenuGateway {
  _FakeManagerContextMenuGateway({this.itemAction, this.groupAction});

  final ClipboardContextAction? itemAction;
  final String? groupAction;
  int itemShowCount = 0;
  int groupShowCount = 0;
  bool? lastIsDark;
  bool? lastIncludeShare;
  List<DesktopContextMenuItem> lastItems = const <DesktopContextMenuItem>[];

  @override
  Future<String?> show({
    required double x,
    required double y,
    required bool isDark,
    required List<DesktopContextMenuItem> items,
  }) async {
    lastIsDark = isDark;
    if (items.any((item) => item.id == 'rename')) {
      groupShowCount += 1;
      return groupAction;
    }
    itemShowCount += 1;
    lastItems = items;
    lastIncludeShare = items.any(
      (DesktopContextMenuItem item) => item.id == 'share',
    );
    return itemAction?.name;
  }
}
