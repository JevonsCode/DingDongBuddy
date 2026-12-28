import 'dart:async';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../l10n/localizations.dart';
import '../link/agent_event.dart';
import 'agent_panel.dart';
import 'clipboard_panel.dart';
import 'companion_controller.dart';
import 'composer.dart';
import 'dialogs.dart';
import 'inbox_widgets.dart';
import 'language_picker.dart';
import 'pairing_screen.dart';
import 'settings_screen.dart';
import 'tokens.dart';
import 'widgets.dart';

/// Two device-scoped workspaces. Drafts stay on this phone and follow the
/// selected computer instead of moving to the next device.
class HomeScreen extends StatefulWidget {
  const HomeScreen({
    super.key,
    required this.controller,
    this.initialTab = 0,
    this.initialNotification,
  });

  final CompanionController controller;
  final int initialTab;
  final String? initialNotification;

  @override
  State<HomeScreen> createState() => HomeScreenState();
}

class HomeScreenState extends State<HomeScreen> with WidgetsBindingObserver {
  late int _tab = widget.initialTab;
  // The pairing screen temporarily unmounts PageView. Use the live selection
  // again on attach, including a notification that arrived during pairing.
  late final PageController _pager = PageController(
    initialPage: _tab,
    keepPage: false,
    onAttach: (position) {
      if (!position.hasViewportDimension) _pager.jumpToPage(_tab);
    },
  );
  final _searchFocus = FocusNode();
  final _lists = List.generate(
    2,
    (_) => ScrollController(keepScrollOffset: false),
  );
  final _queries = [TextEditingController(), TextEditingController()];
  final TextEditingController _message = TextEditingController();
  bool _writing = false;
  final TextEditingController _pairName = TextEditingController();
  PlatformFile? _selectedFile;
  StreamSubscription<String>? _toastSubscription;
  StreamSubscription<String>? _sentSubscription;
  bool _resumed = true;
  Timer? _firstPairing;
  String? _pairNameFor;
  String? _draftRoom;
  final _drafts = <String, ({String text, PlatformFile? file})>{};
  late String? _pendingTag = widget.initialNotification;
  Timer? _notificationTimeout;
  int _summaryOpens = 0;
  String? _missedRoom;

  CompanionController get controller => widget.controller;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    controller.addListener(_changed);
    _draftRoom = controller.active?.room;
    _searchFocus.addListener(() => setState(() {}));
    _toastSubscription = controller.toasts.listen((String text) {
      if (mounted && text.isNotEmpty) showDingToast(context, text);
    });
    _sentSubscription = controller.sentEvents.listen((room) {
      if (!mounted) return;
      if (room != _draftRoom) {
        final draft = _drafts[room];
        if (draft?.file != null) {
          _drafts[room] = (text: draft!.text, file: null);
        } else {
          _drafts.remove(room);
        }
        return;
      }
      setState(() {
        if (_selectedFile == null) _message.clear();
        _selectedFile = null;
        _writing = false;
      });
    });
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _focusNotification();
    });
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    controller.removeListener(_changed);
    unawaited(_toastSubscription?.cancel());
    unawaited(_sentSubscription?.cancel());
    _pager.dispose();
    for (final list in _lists) {
      list.dispose();
    }
    _firstPairing?.cancel();
    _notificationTimeout?.cancel();
    _searchFocus.dispose();
    for (final query in _queries) {
      query.dispose();
    }
    _message.dispose();
    _pairName.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    _resumed = state == AppLifecycleState.resumed;
    if (_resumed) {
      unawaited(controller.refreshPermissions());
      _focusNotification();
    }
  }

  void _changed() {
    if (!mounted) return;
    final room = controller.active?.room;
    if (room != null || controller.pendingPairLink != null) {
      _firstPairing?.cancel();
      _firstPairing = null;
    }
    final oldRoom = _draftRoom;
    if (room != oldRoom) {
      if (oldRoom != null) {
        _drafts[oldRoom] = (text: _message.text, file: _selectedFile);
      }
      _drafts.removeWhere(
        (key, _) => !controller.computers.any((c) => c.room == key),
      );
      _draftRoom = room;
      if (_missedRoom != room) _missedRoom = null;
      _writing = false;
      _searchFocus.unfocus();
      for (final query in _queries) {
        query.clear();
      }
      final restored = _drafts.remove(room);
      _message.text = restored?.text ?? '';
      _selectedFile = restored?.file;
    }
    setState(() {});
    _focusNotification();
  }

  void showAgentTab([String? tag]) {
    _notificationTimeout?.cancel();
    _notificationTimeout = null;
    _pendingTag = tag;
    _selectTab(1);
    _focusNotification();
  }

  void _focusNotification() {
    final tag = _pendingTag;
    if (tag == null ||
        !_resumed ||
        controller.booting ||
        controller.pendingPairLink != null) {
      return;
    }
    for (final computer in controller.computers) {
      if (tag == AgentEvent.missedTag(computer.room)) {
        _pendingTag = null;
        _notificationTimeout?.cancel();
        Navigator.of(context).popUntil((route) => route.isFirst);
        _queries[1].clear();
        setState(() {
          _missedRoom = computer.room;
          _summaryOpens++;
        });
        if (controller.activeRoom != computer.room) {
          controller.select(computer.room);
        }
        return;
      }
      for (final thread in computer.threads) {
        final parts = tag.split(':');
        if (thread.latest.notificationTag(computer.room) != parts.first) {
          continue;
        }
        final request = parts.length == 2
            ? thread.events
                  .where((e) => e.actionToken(computer.room) == parts.last)
                  .firstOrNull
            : null;
        if (parts.length != 1 && request == null) continue;
        _pendingTag = null;
        _notificationTimeout?.cancel();
        Navigator.of(context).popUntil((route) => route.isFirst);
        _queries[1].clear();
        setState(() {
          _missedRoom = null;
          _summaryOpens++;
        });
        if (controller.activeRoom != computer.room) {
          controller.select(computer.room);
        }
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (!mounted || controller.activeRoom != computer.room || _tab != 1) {
            return;
          }
          if (controller.active?.threads.any(
                (t) => t.latest.threadKey == thread.latest.threadKey,
              ) !=
              true) {
            return;
          }
          openThread(
            context,
            controller,
            computer,
            thread,
            notificationTarget: request,
          );
        });
        return;
      }
    }
    // A notification can precede the next UI snapshot by a frame. A stale
    // one must never mark a later, unrelated update to that thread as seen.
    _notificationTimeout ??= Timer(const Duration(seconds: 5), () {
      _pendingTag = null;
      _notificationTimeout = null;
    });
  }

  void _selectTab(int tab) {
    FocusScope.of(context).unfocus();
    setState(() {
      _tab = tab;
      if (tab == 0) _pendingTag = null;
    });
    if (_pager.hasClients) {
      if (MediaQuery.disableAnimationsOf(context)) {
        _pager.jumpToPage(tab);
        return;
      }
      unawaited(
        _pager.animateToPage(
          tab,
          duration: const Duration(milliseconds: 210),
          curve: Curves.easeOutCubic,
        ),
      );
    }
  }

  void _tapTab(int tab) {
    final list = _lists[tab];
    if (tab != _tab || !list.hasClients) {
      _selectTab(tab);
      return;
    }
    // Return to the filters and the first result without resetting a query,
    // discarding a draft or opening a conversation.
    FocusScope.of(context).unfocus();
    final duration = dingMotion(context, 245);
    if (duration == Duration.zero) {
      list.jumpTo(0);
    } else {
      unawaited(
        list.animateTo(0, duration: duration, curve: Curves.easeOutCubic),
      );
    }
  }

  Future<void> _pickFile() async {
    final room = controller.active?.room;
    if (room == null) return;
    try {
      final result = await FilePicker.platform.pickFiles(withData: false);
      if (!mounted ||
          result == null ||
          result.files.isEmpty ||
          controller.active?.room != room) {
        return;
      }
      final file = result.files.single;
      if (file.path == null || file.size > 25 * 1024 * 1024) {
        showDingToast(
          context,
          file.path == null
              ? context.words.noFileAccess
              : context.words.fileLimit,
        );
        return;
      }
      setState(() => _selectedFile = file);
    } on PlatformException {
      if (mounted) showDingToast(context, context.words.fileRetry);
    }
  }

  void _send() {
    final ComputerView? computer = controller.active;
    if (computer == null || !computer.connected || computer.sending) return;
    final PlatformFile? file = _selectedFile;
    if (file != null && file.path != null) {
      controller.sendForActive('sendFile', <String, Object?>{
        'path': file.path,
        'name': file.name,
        'mime': _mimeFor(file.extension),
      });
      return;
    }
    final String text = _message.text;
    if (text.trim().isEmpty) return;
    controller.sendForActive('sendText', <String, Object?>{'text': text});
  }

  Future<void> _pasteLink() async {
    final String? link = await showPasteLinkDialog(context);
    if (mounted && link != null) controller.offerPairLink(link);
  }

  Future<void> _connect() async {
    if (_firstPairing != null) return;
    if (controller.active == null) {
      // On first launch the service publishes an empty initial snapshot
      // before it receives the pairing command. Keep the scan actions out of
      // view during that handoff, without ever trapping the user here.
      _firstPairing = Timer(const Duration(seconds: 12), () {
        if (!mounted) return;
        setState(() => _firstPairing = null);
        showDingToast(context, context.words.noConnectionStatus);
      });
    }
    try {
      await controller.confirmPairing(_pairName.text);
    } on PlatformException {
      if (!mounted) return;
      _firstPairing?.cancel();
      setState(() => _firstPairing = null);
      showDingToast(context, context.words.permissionHelp);
    }
  }

  Future<void> _scan() async {
    try {
      final String? value = await CompanionController.native
          .invokeMethod<String>('scanQr');
      if (value == null || !mounted) return;
      if (!value.contains('#pair=')) {
        showDingToast(context, context.words.wrongCode);
        return;
      }
      controller.offerPairLink(value);
    } on PlatformException {
      if (mounted) showDingToast(context, context.words.scanUnavailable);
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    final computer = controller.active;
    final link = controller.pendingPairLink;
    if (link != null && link != _pairNameFor) {
      _pairName.text = controller.deviceName;
    }
    _pairNameFor = link;
    final overlay = t.isDark
        ? SystemUiOverlayStyle.light
        : SystemUiOverlayStyle.dark;
    return AnnotatedRegion<SystemUiOverlayStyle>(
      value: overlay.copyWith(
        statusBarColor: Colors.transparent,
        systemNavigationBarColor: t.background,
        systemNavigationBarIconBrightness: t.isDark
            ? Brightness.light
            : Brightness.dark,
      ),
      child: Scaffold(
        body: SafeArea(
          child: controller.booting || _firstPairing != null
              ? PairingProgress(connecting: _firstPairing != null)
              : link != null || computer == null
              ? PairingScreen(
                  link: link,
                  keyboard: MediaQuery.viewInsetsOf(context).bottom > 0,
                  pairedRooms: controller.computers.map((item) => item.room),
                  pairedHosts: controller.computers.map((item) => item.hostId),
                  name: _pairName,
                  onScan: _scan,
                  onPaste: _pasteLink,
                  onLanguage: () => showLanguagePicker(context, controller),
                  onCancel: controller.cancelPairing,
                  onConnect: _connect,
                )
              : Center(
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(maxWidth: 680),
                    child: _inbox(computer),
                  ),
                ),
        ),
      ),
    );
  }

  void _resetQuery(int index) {
    _searchFocus.unfocus();
    setState(() => _queries[index].clear());
  }

  Widget _inbox(ComputerView computer) {
    final keyboard = MediaQuery.viewInsetsOf(context).bottom > 0;
    Widget header({
      required bool compact,
      required bool simple,
      required bool short,
    }) => _Header(
      computer: computer,
      compact: compact,
      simple: simple,
      composer: short ? _writeButton() : null,
      onStatus: () => showDeviceSwitcher(
        context,
        controller,
        onPaste: _pasteLink,
        onScan: _scan,
      ),
      onSettings: () {
        unawaited(controller.refreshPermissions());
        showSettingsDialog(context, controller, computer);
      },
    );
    return LayoutBuilder(
      builder: (context, bounds) {
        // Reserve the reading area in split screen and landscape. A short,
        // wide window fits device controls and both tabs on a single row.
        final landscape = bounds.maxHeight < 460 && bounds.maxWidth >= 410;
        final inlineTabs =
            !keyboard &&
            bounds.maxHeight < 410 &&
            _queries[_tab].text.isNotEmpty;
        // In a short window an always-visible editor can cover the first
        // result entirely. It remains one tap away in the device toolbar.
        final short = !keyboard && bounds.maxHeight < 410 && _tab == 0;
        final large = MediaQuery.textScalerOf(context).scale(15) > 20;
        final compact = landscape && (bounds.maxWidth < 600 || large);
        final headerWidth = !landscape
            ? bounds.maxWidth
            : compact
            ? (short ? 158.0 : 110.0)
            : bounds.maxWidth * .44;
        final reconnect = computer.needsUserToReconnect;
        final notify =
            _tab == 1 &&
            computer.agentNotificationsEnabled &&
            !computer.computerClipboardOnly &&
            controller.alertsEnabled &&
            (controller.completionAlertsEnabled ||
                controller.attentionAlertsEnabled) &&
            !controller.notificationsGranted;
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (!keyboard || _searchFocus.hasFocus)
              Flex(
                key: const ValueKey('inbox-header'),
                mainAxisSize: MainAxisSize.min,
                direction: landscape ? Axis.horizontal : Axis.vertical,
                children: [
                  if (!keyboard)
                    SizedBox(
                      width: headerWidth,
                      child: header(
                        compact: compact,
                        simple: large || bounds.maxHeight < 420,
                        short: short,
                      ),
                    ),
                  SizedBox(
                    key: const ValueKey('search-bar'),
                    width: landscape && !keyboard
                        ? bounds.maxWidth - headerWidth
                        : bounds.maxWidth,
                    child: InboxSearch(
                      controller: _queries[_tab],
                      hint: _tab == 0
                          ? context.words.searchClips
                          : context.words.searchTasks,
                      focusNode: _searchFocus,
                      keyboard: keyboard,
                      onChanged: (_) => setState(() {}),
                      inlineTabs: inlineTabs,
                      tabs: _Tabs(
                        compact: inlineTabs,
                        selected: _tab,
                        clipboardCount: computer.items.length,
                        agentCount: computer.unseenCount,
                        onSelect: _tapTab,
                      ),
                    ),
                  ),
                ],
              ),
            if (!keyboard && bounds.maxHeight > 405 && (reconnect || notify))
              _Notice(
                reconnect: reconnect,
                replaced: computer.replaced,
                onTap: reconnect
                    ? () => controller.sendForActive('reconnect')
                    : controller.enableNotifications,
              ),
            // The keyboard removes both chrome and composer. Keep the page
            // element and its focused editable alive across that reordering.
            Expanded(
              key: const ValueKey('inbox-pages'),
              child: PageView(
                controller: _pager,
                onPageChanged: (page) {
                  FocusScope.of(context).unfocus();
                  setState(() => _tab = page);
                },
                children: [
                  ClipboardPanel(
                    key: ValueKey('clipboard-${computer.room}'),
                    scroll: _lists[0],
                    query: _queries[0].text.trim().toLowerCase(),
                    resetQuery: () => _resetQuery(0),
                    controller: controller,
                    computer: computer,
                  ),
                  AgentPanel(
                    key: ValueKey('reminders-${computer.room}-$_summaryOpens'),
                    scroll: _lists[1],
                    initiallyMissed: _missedRoom == computer.room,
                    query: _queries[1].text.trim().toLowerCase(),
                    resetQuery: () => _resetQuery(1),
                    controller: controller,
                    computer: computer,
                  ),
                ],
              ),
            ),
            if (_tab == 0 &&
                !(keyboard && _searchFocus.hasFocus) &&
                (!short || _writing || computer.sending))
              ConstrainedBox(
                key: const ValueKey('draft-composer'),
                constraints: BoxConstraints(
                  maxHeight: short
                      ? (bounds.maxHeight - (landscape ? 158 : 238)).clamp(
                          0.0,
                          bounds.maxHeight,
                        )
                      : bounds.maxHeight * .88,
                ),
                child: Composer(
                  computer: computer,
                  message: _message,
                  autofocus: short && _writing,
                  keyboard: keyboard,
                  selectedFile: _selectedFile,
                  progress: controller.progress,
                  onAttach: _pickFile,
                  onClearFile: () => setState(() => _selectedFile = null),
                  onSend: _send,
                ),
              ),
          ],
        );
      },
    );
  }

  Widget _writeButton() {
    final t = DingTokens.of(context);
    final drafted = _message.text.isNotEmpty || _selectedFile != null;
    return DingAction(
      label: _writing
          ? context.words.foldComposer
          : drafted
          ? context.words.resumeDraft
          : context.words.compose,
      icon: _writing
          ? Icons.keyboard_hide_rounded
          : drafted
          ? Icons.edit_note_rounded
          : Icons.edit_outlined,
      size: 21,
      fill: t.accent,
      color: t.onAccent,
      onPressed: () {
        FocusScope.of(context).unfocus();
        setState(() => _writing = !_writing);
      },
    );
  }

  static String _mimeFor(String? extension) =>
      switch (extension?.toLowerCase()) {
        'png' => 'image/png',
        'jpg' || 'jpeg' => 'image/jpeg',
        'gif' => 'image/gif',
        'webp' => 'image/webp',
        'pdf' => 'application/pdf',
        'txt' || 'md' => 'text/plain',
        'zip' => 'application/zip',
        _ => 'application/octet-stream',
      };
}

class _Header extends StatelessWidget {
  const _Header({
    required this.composer,
    required this.computer,
    required this.compact,
    required this.simple,
    required this.onStatus,
    required this.onSettings,
  });
  final ComputerView computer;
  final Widget? composer;
  final bool compact;
  final bool simple;
  final VoidCallback onStatus;
  final VoidCallback onSettings;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    final mascot = computer.needsAttentionCount > 0
        ? 'assets/dingdong-mobile-alert-icon-2.png'
        : computer.runs.isNotEmpty
        ? 'assets/dingdong-thinking-icon.png'
        : computer.connected
        ? 'assets/dingdong-icon.png'
        : 'assets/dingdong-rest-icon.png';
    final status = connectionLabel(context, computer);
    final settings = DingAction(
      label: context.words.settings,
      icon: Icons.settings_outlined,
      size: 22,
      fill: t.surface,
      onPressed: onSettings,
    );
    if (compact || simple) {
      return Padding(
        padding: EdgeInsets.symmetric(
          horizontal: compact ? 6 : 14,
          vertical: 4,
        ),
        child: Row(
          children: [
            Expanded(
              child: Semantics(
                button: true,
                excludeSemantics: true,
                label: context.words.deviceLabel(computer.label, status),
                onTap: onStatus,
                child: InkWell(
                  borderRadius: BorderRadius.circular(20),
                  onTap: onStatus,
                  child: Row(
                    children: [
                      SizedBox.square(
                        dimension: 48,
                        child: Stack(
                          alignment: Alignment.center,
                          children: [
                            DingMascot(mascot, size: 42),
                            Positioned(
                              right: 0,
                              bottom: 2,
                              child: DecoratedBox(
                                decoration: BoxDecoration(
                                  color: t.background,
                                  shape: BoxShape.circle,
                                ),
                                child: Padding(
                                  padding: const EdgeInsets.all(2),
                                  child: ConnectionIndicator(
                                    connected: computer.connected,
                                    reconnecting: computer.reconnecting,
                                  ),
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                      if (!compact) ...[
                        const SizedBox(width: 8),
                        Flexible(
                          child: Text(
                            computer.label,
                            style: TextStyle(
                              fontSize: 15,
                              fontWeight: FontWeight.w500,
                              color: t.text,
                            ),
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                        Icon(
                          Icons.keyboard_arrow_down_rounded,
                          size: 19,
                          color: t.textSecondary,
                        ),
                      ],
                    ],
                  ),
                ),
              ),
            ),
            ?composer,
            settings,
          ],
        ),
      );
    }
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 5, 14, 3),
      child: Row(
        children: [
          Expanded(
            child: Semantics(
              label: context.words.deviceLabel(computer.label, status),
              button: true,
              excludeSemantics: true,
              onTap: onStatus,
              child: InkWell(
                borderRadius: BorderRadius.circular(16),
                onTap: onStatus,
                child: Padding(
                  padding: const EdgeInsets.symmetric(vertical: 4),
                  child: Row(
                    children: [
                      AnimatedSwitcher(
                        duration: dingMotion(context),
                        child: DingMascot(
                          mascot,
                          key: ValueKey(mascot),
                          size: 44,
                        ),
                      ),
                      const SizedBox(width: 9),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Row(
                              children: [
                                Flexible(
                                  child: Text(
                                    computer.label,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontSize: 16,
                                      height: 1.35,
                                      fontWeight: FontWeight.w500,
                                      color: t.text,
                                    ),
                                  ),
                                ),
                                const SizedBox(width: 2),
                                Icon(
                                  Icons.keyboard_arrow_down_rounded,
                                  size: 19,
                                  color: t.textSecondary,
                                ),
                              ],
                            ),
                            const SizedBox(height: 3),
                            Row(
                              children: [
                                ConnectionIndicator(
                                  connected: computer.connected,
                                  reconnecting: computer.reconnecting,
                                ),
                                const SizedBox(width: 4),
                                Expanded(
                                  child: Text(
                                    computer.connected
                                        ? '$status  ·  ${context.words.encrypted}'
                                        : status,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontSize: 12,
                                      height: 1.35,
                                      color: t.textSecondary,
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(width: 6),
          settings,
        ],
      ),
    );
  }
}

class _Tabs extends StatelessWidget {
  const _Tabs({
    required this.compact,
    required this.selected,
    required this.clipboardCount,
    required this.agentCount,
    required this.onSelect,
  });
  final bool compact;
  final int selected;
  final int clipboardCount;
  final int agentCount;
  final ValueChanged<int> onSelect;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    final scaled =
        MediaQuery.textScalerOf(context).scale(20) > 25 ||
        MediaQuery.sizeOf(context).width < 340;
    Widget tab(int index, String label, int count) {
      final active = selected == index;
      final description = index == 1
          ? context.words.unreadCount(count)
          : context.words.items(count);
      if (compact) {
        return Semantics(
          button: true,
          selected: active,
          excludeSemantics: true,
          onTap: () => onSelect(index),
          label: '$label, $description',
          child: Badge(
            isLabelVisible: index == 1 && count > 0,
            backgroundColor: t.coral,
            alignment: const Alignment(.45, -.44),
            child: DingAction(
              label: label,
              icon: index == 0
                  ? Icons.content_paste_rounded
                  : Icons.notifications_outlined,
              fill: active ? t.accentSoft : null,
              color: active ? t.accent : t.textSecondary,
              onPressed: () => onSelect(index),
            ),
          ),
        );
      }
      return Flexible(
        flex: index == 1 ? 4 : 3,
        child: Semantics(
          button: true,
          selected: active,
          excludeSemantics: true,
          onTap: () => onSelect(index),
          label: '$label, $description',
          child: InkWell(
            borderRadius: BorderRadius.circular(15),
            onTap: () => onSelect(index),
            child: Container(
              constraints: const BoxConstraints(minHeight: 48),
              padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 6),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Flexible(
                        child: AnimatedDefaultTextStyle(
                          duration: dingMotion(context, 160),
                          style: TextStyle(
                            fontFamily: DefaultTextStyle.of(
                              context,
                            ).style.fontFamily,
                            fontSize: scaled ? 16 : 17,
                            height: 1.35,
                            fontWeight: active
                                ? FontWeight.w500
                                : FontWeight.w400,
                            letterSpacing: 0,
                            color: active ? t.accent : t.textSecondary,
                          ),
                          child: FittedBox(
                            fit: BoxFit.scaleDown,
                            child: Text(label, maxLines: 1),
                          ),
                        ),
                      ),
                      if (index == 1 && count > 0)
                        Container(
                          margin: const EdgeInsets.only(left: 7),
                          constraints: const BoxConstraints(minWidth: 20),
                          padding: const EdgeInsets.symmetric(
                            horizontal: 6,
                            vertical: 2,
                          ),
                          decoration: BoxDecoration(
                            color: t.attentionSoft,
                            borderRadius: BorderRadius.circular(20),
                          ),
                          child: Text(
                            count > 99 ? '99+' : '$count',
                            textScaler: MediaQuery.textScalerOf(
                              context,
                            ).clamp(maxScaleFactor: 1.35),
                            textAlign: TextAlign.center,
                            style: TextStyle(
                              color: t.attention,
                              fontSize: 12,
                              height: 1.33,
                              fontWeight: FontWeight.w500,
                              fontFeatures: [FontFeature.tabularFigures()],
                            ),
                          ),
                        ),
                    ],
                  ),
                  const SizedBox(height: 6),
                  AnimatedContainer(
                    duration: dingMotion(context, 220),
                    curve: Curves.easeOutCubic,
                    height: 3,
                    width: active ? 21 : 0,
                    decoration: BoxDecoration(
                      color: t.accent,
                      borderRadius: BorderRadius.circular(3),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
    }

    return Padding(
      padding: compact
          ? EdgeInsets.zero
          : const EdgeInsets.fromLTRB(14, 2, 14, 5),
      child: Row(
        children: [
          tab(0, context.words.clipboard, clipboardCount),
          if (!compact) const SizedBox(width: 12),
          tab(1, context.words.alerts, agentCount),
        ],
      ),
    );
  }
}

class _Notice extends StatelessWidget {
  const _Notice({
    required this.reconnect,
    required this.replaced,
    required this.onTap,
  });
  final bool reconnect;
  final bool replaced;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    final color = reconnect ? t.attention : t.accent;
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 2, 16, 10),
      child: Material(
        color: reconnect ? t.attentionSoft : t.accentSoft,
        borderRadius: BorderRadius.circular(16),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 13),
            child: Row(
              children: [
                Icon(
                  reconnect
                      ? Icons.wifi_off_rounded
                      : Icons.notifications_off_outlined,
                  size: 21,
                  color: color,
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: Text(
                    reconnect
                        ? (replaced
                              ? context.words.tapToRecover
                              : context.words.tapToReconnect)
                        : context.words.enableNotifications,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontSize: 14,
                      color: color,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
                Icon(Icons.chevron_right_rounded, size: 19, color: color),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
