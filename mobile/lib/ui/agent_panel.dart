import 'package:flutter/material.dart';

import '../l10n/localizations.dart';
import '../link/agent_event.dart';
import 'companion_controller.dart';
import 'dialogs.dart';
import 'formatters.dart';
import 'inbox_widgets.dart';
import 'reading_text.dart';
import 'tokens.dart';
import 'widgets.dart';

enum _Scope { all, missed, attention, unread, running }

class AgentPanel extends StatefulWidget {
  const AgentPanel({
    super.key,
    required this.scroll,
    required this.controller,
    required this.computer,
    required this.query,
    required this.resetQuery,
    this.initiallyMissed = false,
  });
  final bool initiallyMissed;
  final ScrollController scroll;
  final CompanionController controller;
  final ComputerView computer;
  final String query;
  final VoidCallback resetQuery;

  @override
  State<AgentPanel> createState() => _AgentPanelState();
}

class _AgentPanelState extends State<AgentPanel>
    with AutomaticKeepAliveClientMixin {
  late _Scope _scope = widget.initiallyMissed ? _Scope.missed : _Scope.all;
  ScrollController get _scroll => widget.scroll;
  String get _query => widget.query;

  @override
  void didUpdateWidget(AgentPanel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.query != widget.query) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && _scroll.hasClients) _scroll.jumpTo(0);
      });
    }
  }

  @override
  bool get wantKeepAlive => true;

  void _select(_Scope scope, {bool clear = false}) {
    if (clear) {
      widget.resetQuery();
    }
    setState(() => _scope = scope);
    if (_scroll.hasClients) _scroll.jumpTo(0);
  }

  bool _matches(List<String?> values) =>
      _query.isEmpty ||
      values.any((value) => value?.toLowerCase().contains(_query) == true);

  bool _matchesEvent(AgentEvent event) => _matches([
    event.summary,
    event.detail,
    event.task,
    event.source,
    event.localizedTitle(context.words),
    event.workspaceName,
  ]);

  @override
  Widget build(BuildContext context) {
    super.build(context);
    final computer = widget.computer;
    final controller = widget.controller;
    final t = DingTokens.of(context);
    final runs = computer.runs
        .where(
          (item) => _matches([
            item['task'] as String?,
            item['source'] as String?,
            workspaceName(item['workspacePath'] as String?),
          ]),
        )
        .toList();
    final attention = computer.needsAttentionCount;
    final pending = <({AgentThread thread, AgentEvent hit})>[];
    final others = <({AgentThread thread, AgentEvent hit})>[];
    final missed = computer.missedThreads;
    for (final thread in _scope == _Scope.missed ? missed : computer.threads) {
      final allowed = switch (_scope) {
        _Scope.all || _Scope.missed => true,
        _Scope.attention => thread.pendingAttention != null,
        _Scope.unread => thread.unread,
        _Scope.running => false,
      };
      if (!allowed) continue;
      final event = _matchesEvent(thread.preview)
          ? thread.preview
          : thread.events.where(_matchesEvent).firstOrNull;
      if (event != null) {
        final bucket = thread.pendingAttention != null ? pending : others;
        bucket.add((thread: thread, hit: event));
      }
    }
    final visible = [...pending, ...others];
    final showRuns =
        runs.isNotEmpty && (_scope == _Scope.all || _scope == _Scope.running);
    final only = computer.computerClipboardOnly;
    final unread = visible.any((e) => e.thread.unread);
    final large = MediaQuery.textScalerOf(context).scale(13) > 18;
    final markLabel = _scope == _Scope.attention || _scope == _Scope.missed
        ? context.words.markPage
        : context.words.markAll;
    void mark() => controller.markSeen(computer, visible.map((e) => e.thread));
    return ListView(
      controller: _scroll,
      keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
      padding: const EdgeInsets.fromLTRB(16, 4, 16, 20),
      children: [
        FilterStrip<_Scope>(
          selected: _scope,
          options: {
            _Scope.all: context.words.all,
            if (missed.isNotEmpty || _scope == _Scope.missed)
              _Scope.missed: missed.isEmpty
                  ? context.words.offlineAlerts
                  : '${context.words.offlineAlerts} ${missed.length}',
            _Scope.attention: attention > 0
                ? '${context.words.pending} $attention'
                : context.words.pending,
            _Scope.unread: context.words.unread,
            _Scope.running: computer.runs.isEmpty
                ? context.words.running
                : '${context.words.running} ${computer.runs.length}',
          },
          onChange: _select,
        ),
        if (only)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 10, horizontal: 4),
            child: Text(
              context.words.onlyClips,
              style: TextStyle(fontSize: 14, color: t.textSecondary),
            ),
          ),
        if (showRuns) ...[
          const SizedBox(height: 8),
          for (final run in runs.take(
            _scope == _Scope.running ? runs.length : 1,
          ))
            Padding(
              padding: const EdgeInsets.only(bottom: 7),
              child: _RunCard(
                run: run,
                count: runs.length,
                query: _query,
                first: _query.isNotEmpty && run == runs.first,
                onExpand: _scope == _Scope.running
                    ? null
                    : () => _select(_Scope.running),
              ),
            ),
        ],
        if (visible.isNotEmpty &&
            _query.isNotEmpty &&
            MediaQuery.sizeOf(context).height < 420)
          const SizedBox(height: 7)
        else if (visible.isNotEmpty)
          Padding(
            padding: const EdgeInsets.only(left: 3),
            child: Row(
              children: [
                Expanded(
                  child: Text(
                    context.words.chatCount(visible.length),
                    style: TextStyle(
                      color: t.textSecondary,
                      fontSize: 13,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ),
                if (unread && _query.isEmpty && large)
                  DingAction(
                    label: markLabel,
                    icon: Icons.done_all_rounded,
                    onPressed: mark,
                    color: t.accent,
                  )
                else if (unread && _query.isEmpty)
                  TextButton.icon(
                    onPressed: mark,
                    icon: const Icon(Icons.done_all_rounded, size: 18),
                    label: Text(
                      markLabel,
                      style: const TextStyle(fontSize: 13),
                    ),
                  )
                else
                  const SizedBox(height: 48),
              ],
            ),
          ),
        if (visible.isEmpty && !showRuns)
          InboxEmpty(
            title: _query.isNotEmpty
                ? context.words.noThreads
                : switch (_scope) {
                    _Scope.missed => context.words.noOfflineAlerts,
                    _Scope.attention => context.words.noPending,
                    _Scope.unread => context.words.readAll,
                    _Scope.running => context.words.idle,
                    _Scope.all => context.words.quiet,
                  },
            mascot: _query.isNotEmpty
                ? 'assets/dingdong-icon.png'
                : _scope == _Scope.all
                ? 'assets/dingdong-sleeping-icon.png'
                : 'assets/dingdong-rest-icon.png',
            body: _query.isNotEmpty
                ? context.words.taskSearchHint
                : _scope == _Scope.missed
                ? context.words.offlineAlertHint
                : _scope == _Scope.all
                ? context.words.threadHint
                : context.words.resumeHint,
            onReset: _scope == _Scope.all && _query.isEmpty
                ? null
                : () => _select(_Scope.all, clear: true),
          ),
        for (final entry in visible)
          _ThreadCard(
            key: ValueKey(entry.thread.latest.threadKey),
            thread: entry.thread,
            match: entry.hit,
            query: _query,
            first: !showRuns && _query.isNotEmpty && entry == visible.first,
            onOpen: () => openThread(
              context,
              controller,
              computer,
              entry.thread,
              match: _query.isEmpty ? null : entry.hit,
              query: _query,
              missedOnly: _scope == _Scope.missed,
            ),
          ),
        if (!only &&
            _scope == _Scope.all &&
            !controller.batteryUnrestricted &&
            controller.notificationsGranted &&
            controller.alertsEnabled)
          TextButton.icon(
            style: TextButton.styleFrom(foregroundColor: t.textSecondary),
            onPressed: () => showBackgroundHelp(context, controller),
            icon: const Icon(Icons.battery_saver_outlined, size: 17),
            label: Text(
              context.words.allowBackground,
              style: TextStyle(fontSize: 13),
            ),
          ),
      ],
    );
  }
}

class _RunCard extends StatelessWidget {
  const _RunCard({
    required this.run,
    required this.count,
    required this.query,
    required this.first,
    this.onExpand,
  });
  final VoidCallback? onExpand;
  final int count;
  final String query;
  final bool first;
  final Map<String, Object?> run;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    final since = parseDate(run['startedAt']);
    final task = run['task'] as String? ?? '';
    final compact =
        onExpand != null &&
        query.isEmpty &&
        (MediaQuery.textScalerOf(context).scale(15) > 20 ||
            MediaQuery.sizeOf(context).height < 420);
    final meta = [
      run['source'] as String? ?? 'Agent',
      ?workspaceName(run['workspacePath'] as String?),
      if (since != null && onExpand == null)
        context.words.runStart(compactTime(since, words: context.words)),
    ].where((value) => value.isNotEmpty).join('  ·  ');
    return Material(
      color: t.accentSoft,
      shape: resultShape(t, first: first),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onExpand,
        child: Padding(
          padding: EdgeInsets.symmetric(
            horizontal: 16,
            vertical: compact ? 10 : 16,
          ),
          child: Row(
            children: [
              DecoratedBox(
                decoration: BoxDecoration(
                  color: t.accent,
                  shape: BoxShape.circle,
                ),
                child: Padding(
                  padding: const EdgeInsets.all(8),
                  child: Icon(
                    Icons.graphic_eq_rounded,
                    size: 22,
                    color: t.onAccent,
                  ),
                ),
              ),
              const SizedBox(width: 13),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    MatchText(
                      task.isEmpty ? context.words.task : task,
                      query: query,
                      excerpt: onExpand != null,
                      maxLines: onExpand == null
                          ? null
                          : compact
                          ? 1
                          : 2,
                      style: TextStyle(
                        fontSize: 15,
                        fontWeight: FontWeight.w500,
                        height: 1.45,
                        color: t.text,
                      ),
                    ),
                    if (!compact) ...[
                      const SizedBox(height: 5),
                      MatchText(
                        '${context.words.running}  ·  $meta',
                        query: query,
                        excerpt: onExpand != null,
                        maxLines: onExpand == null ? null : 1,
                        style: TextStyle(
                          color: t.accent,
                          fontSize: 12,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                    ],
                  ],
                ),
              ),
              if (onExpand != null) ...[
                if (count > 1)
                  Text(
                    '+${count - 1}',
                    style: TextStyle(
                      fontSize: 13,
                      color: t.accent,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                Icon(Icons.chevron_right_rounded, color: t.accent, size: 19),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

class _ThreadCard extends StatelessWidget {
  const _ThreadCard({
    super.key,
    required this.thread,
    required this.query,
    required this.first,
    required this.match,
    required this.onOpen,
  });
  final AgentThread thread;
  final AgentEvent match;
  final String query;
  final bool first;
  final VoidCallback onOpen;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    final event = thread.pendingAttention ?? match;
    final attention = event.needsAttention;
    final tint = event.resolved || event.suspended || event.snoozedUntil != null
        ? t.textSecondary
        : attention
        ? t.attention
        : t.success;
    final colors = [
      for (final color in event.reminderColors)
        Color(0xff000000 | int.parse(color.substring(1), radix: 16)),
    ];
    final meta = [
      event.source.isEmpty ? 'Agent' : event.source,
      ?event.workspaceName,
    ].join('  ·  ');
    final total = thread.events.length;
    final large = MediaQuery.textScalerOf(context).scale(13) > 18;
    final headline = event.summary.isNotEmpty
        ? event.summary
        : event.bodyFor(context.words);
    final time = compactTime(event.completedAt, words: context.words);
    final dateBelow = large && time.length > 5;
    final status = event.resolved
        ? context.words.resolvedRequest
        : event.suspended
        ? context.words.submittedRequest
        : event.snoozedUntil != null
        ? context.words.snoozedRequest
        : thread.pendingCount > 1
        ? context.words.pendingRequests(thread.pendingCount)
        : attention
        ? (event.unseen ? context.words.pending : context.words.requestRead)
        : context.words.completed;
    final detailLabel = Text(
      total > 1 ? context.words.threadCount(total) : context.words.details,
      style: TextStyle(
        fontSize: 13,
        fontWeight: FontWeight.w500,
        color: t.accent,
      ),
    );
    final extra =
        query.isEmpty ||
            headline.toLowerCase().contains(query) ||
            meta.toLowerCase().contains(query)
        ? null
        : [
            match.summary,
            match.detail,
            match.task,
            match.source,
            match.localizedTitle(context.words),
            ?match.workspaceName,
          ].where((s) => s.toLowerCase().contains(query)).firstOrNull;
    return Padding(
      padding: const EdgeInsets.only(bottom: 10),
      child: Material(
        color: t.surface,
        shape: resultShape(t, first: first),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onOpen,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 15, 16, 16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                // Let the timestamp move as a unit if there isn't space.
                // Splitting the row in halves could break “Completed” in two.
                SizedBox(
                  width: double.infinity,
                  child: Wrap(
                    alignment: WrapAlignment.spaceBetween,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    spacing: 8,
                    runSpacing: 3,
                    children: [
                      Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Icon(
                            attention
                                ? Icons.chat_bubble_outline_rounded
                                : Icons.check_circle_outline_rounded,
                            size: 18,
                            color: tint,
                          ),
                          const SizedBox(width: 6),
                          Flexible(
                            child: Text(
                              status,
                              style: TextStyle(
                                fontWeight: FontWeight.w500,
                                color: tint,
                                fontSize: 13,
                              ),
                            ),
                          ),
                        ],
                      ),
                      if (time.isNotEmpty && !dateBelow || thread.unread)
                        Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            if (time.isNotEmpty && !dateBelow)
                              Flexible(
                                child: Text(
                                  time,
                                  style: TextStyle(
                                    color: t.textSecondary,
                                    fontSize: 12,
                                  ),
                                ),
                              ),
                            if (thread.unread)
                              Semantics(
                                label: context.words.unread,
                                child: Container(
                                  margin: const EdgeInsets.only(left: 8),
                                  width: 8,
                                  height: 8,
                                  decoration: BoxDecoration(
                                    shape: BoxShape.circle,
                                    color: t.coral,
                                  ),
                                ),
                              ),
                          ],
                        ),
                    ],
                  ),
                ),
                const SizedBox(height: 9),
                MatchText(
                  headline,
                  query: query,
                  maxLines: 3,
                  excerpt: true,
                  style: TextStyle(
                    fontSize: 16,
                    fontWeight: thread.unread
                        ? FontWeight.w500
                        : FontWeight.w400,
                    height: 1.5,
                    color: t.text,
                  ),
                ),
                if (extra != null) ...[
                  const SizedBox(height: 6),
                  MatchText(
                    extra,
                    query: query,
                    maxLines: 2,
                    excerpt: true,
                    style: TextStyle(
                      fontSize: 14,
                      color: t.textSecondary,
                      height: 1.5,
                    ),
                  ),
                ],
                if (dateBelow)
                  Text(
                    time,
                    style: TextStyle(color: t.textSecondary, fontSize: 12),
                  ),
                if (event.isLate || match != thread.preview)
                  Text(
                    [
                      if (match != thread.preview) context.words.matchedHistory,
                      if (event.isLate)
                        context.words.delay(
                          AgentEvent.formatDelay(
                            event.deliveryDelay!,
                            words: context.words,
                          ),
                        ),
                    ].join('  ·  '),
                    style: TextStyle(fontSize: 12, color: t.textSecondary),
                  ),
                const SizedBox(height: 11),
                Row(
                  children: [
                    if (colors.isNotEmpty)
                      Container(
                        width: 4,
                        height: 14,
                        margin: const EdgeInsets.only(right: 7),
                        decoration: BoxDecoration(
                          borderRadius: BorderRadius.circular(4),
                          color: colors.first,
                          gradient: colors.length > 1
                              ? LinearGradient(
                                  begin: Alignment.topCenter,
                                  end: Alignment.bottomCenter,
                                  colors: colors,
                                )
                              : null,
                        ),
                      ),
                    Expanded(
                      child: MatchText(
                        meta,
                        query: query,
                        maxLines: 1,
                        excerpt: true,
                        style: TextStyle(fontSize: 13, color: t.textSecondary),
                      ),
                    ),
                    const SizedBox(width: 7),
                    if (!large) detailLabel,
                    Icon(
                      Icons.chevron_right_rounded,
                      size: 17,
                      color: t.accent,
                    ),
                  ],
                ),
                if (large && total > 1) detailLabel,
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// Search results are read-only. On a normal open the card's request and
/// visible completions count as read. The rest each need a separate action.
Future<void> openThread(
  BuildContext context,
  CompanionController controller,
  ComputerView computer,
  AgentThread thread, {
  AgentEvent? match,
  AgentEvent? notificationTarget,
  String query = '',
  bool missedOnly = false,
}) {
  final previewOnly = query.isNotEmpty || match != null;
  final opened = previewOnly || notificationTarget != null
      ? const <String>[]
      : thread.openingKeys;
  if (opened.isNotEmpty) controller.markActivities(computer, opened);
  final total = thread.events.length;
  // Keep chronological order but take the reader to the request they opened,
  // even when several later completions would fill the first screen.
  final target = match ?? notificationTarget ?? thread.pendingAttention;
  final selected = target != null && target != thread.latest
      ? GlobalKey()
      : null;
  if (selected != null) {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final hit = selected.currentContext;
      if (hit != null && hit.mounted) {
        Scrollable.ensureVisible(hit, alignment: previewOnly ? 0 : .12);
      }
    });
  }
  return showInboxSheet(
    context,
    controller: controller,
    room: computer.room,
    available: (current) => current.threads.any(
      (entry) => entry.latest.threadKey == thread.latest.threadKey,
    ),
    title: total == 1
        ? context.words.alertDetails
        : context.words.timeline(total),
    summary: previewOnly
        ? '${computer.label} · ${context.words.searchOnly}'
        : computer.label,
    children: [
      for (final (i, event) in thread.events.indexed)
        _Moment(
          key: target == event ? selected : null,
          event: event,
          last: i == total - 1,
          matched: match == event,
          query: match == event ? query : '',
          receipt: event.needsAttention
              ? _RequestReceipt(
                  controller: controller,
                  room: computer.room,
                  event: event,
                  opened: opened.contains(event.seenKey),
                  previewOnly: previewOnly,
                  missedOnly: missedOnly,
                )
              : null,
        ),
    ],
  );
}

class _RequestReceipt {
  const _RequestReceipt({
    required this.controller,
    required this.room,
    required this.event,
    required this.opened,
    required this.previewOnly,
    required this.missedOnly,
  });

  final CompanionController controller;
  final String room;
  final AgentEvent event;
  final bool opened;
  final bool previewOnly;
  final bool missedOnly;

  // The sheet is a frozen timeline. A live snapshot can confirm a read,
  // remove an old occurrence, or add another request while it is open.
  AgentEvent? current() {
    final computer = controller.active;
    if (computer == null || computer.room != room) return null;
    return computer.threads
        .expand((thread) => thread.events)
        .where(
          (e) =>
              e.threadKey == event.threadKey &&
              e.occurrenceKey == event.occurrenceKey &&
              e.needsAttention,
        )
        .firstOrNull;
  }
}

/// A continuous line links events of variable height. The original source
/// and title stay visible even for a session spanning several workspaces.
class _Moment extends StatefulWidget {
  const _Moment({
    super.key,
    required this.event,
    required this.last,
    required this.matched,
    required this.query,
    required this.receipt,
  });
  final AgentEvent event;
  final bool last;
  final bool matched;
  final String query;
  final _RequestReceipt? receipt;

  @override
  State<_Moment> createState() => _MomentState();
}

class _MomentState extends State<_Moment> {
  _RequestReceipt get request => widget.receipt!;
  bool _submitted = false;

  AgentEvent? _current() => request.current();

  bool _canRead(AgentEvent event) =>
      !_submitted &&
      !request.previewOnly &&
      !request.opened &&
      request.event.unseen &&
      event.actionable &&
      (!request.missedOnly ||
          request.controller.active!.missedThreads
              .expand((thread) => thread.events)
              .any((e) => e.occurrenceKey == event.occurrenceKey));

  void _mark() {
    final event = _current();
    if (event == null || !_canRead(event)) return;
    setState(() => _submitted = true);
    request.controller.markActivities(request.controller.active!, [
      event.seenKey,
    ]);
  }

  Widget _actions(BuildContext context) {
    final event = _current();
    if (event == null || !_canRead(event)) return const SizedBox.shrink();
    final t = DingTokens.of(context);
    final style = TextButton.styleFrom(
      minimumSize: const Size(48, 36),
      textStyle: Theme.of(context).textTheme.labelLarge?.copyWith(
        fontSize: 13,
        fontWeight: FontWeight.w500,
      ),
      foregroundColor: t.accent,
      backgroundColor: t.accentSoft,
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(10)),
    );
    return Padding(
      padding: const EdgeInsets.only(top: 2),
      child: Wrap(
        spacing: 8,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          if (event.snoozedUntil == null &&
              !event.silent &&
              request.controller.alertsEnabled &&
              request.controller.attentionAlertsEnabled &&
              request.controller.active!.threads.any(
                (thread) =>
                    thread.pendingAttention?.occurrenceKey ==
                    event.occurrenceKey,
              ) &&
              request.controller.active!.agentNotificationsEnabled &&
              request.controller.active!.computerSends('attention') != false)
            TextButton(
              style: style,
              onPressed: () {
                if (_current()?.actionable != true) return;
                request.controller.send({
                  'cmd': 'snooze',
                  'token': event.actionToken(request.room),
                });
              },
              child: Text(context.words.snoozeRequest),
            ),

          TextButton(
            onPressed: _mark,
            style: style,
            child: Text(context.words.markRequest, textAlign: TextAlign.center),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final request = widget.receipt;
    final event = widget.event;
    if (request == null) return _timeline(context, event);
    // Keep the original message in place while its status and actions update
    // together. Do not leave an orange call for attention on a retired item.
    return ListenableBuilder(
      listenable: request.controller,
      builder: (context, _) => _timeline(context, request.current() ?? event),
    );
  }

  Widget _timeline(BuildContext context, AgentEvent current) {
    final t = DingTokens.of(context);
    final event = widget.event;
    final last = widget.last;
    final matched = widget.matched;
    final query = widget.query;
    final attention = event.needsAttention;

    final pending =
        current.actionable && !_submitted && widget.receipt?.opened != true;
    final status = current.resolved
        ? context.words.resolvedRequest
        : current.suspended
        ? context.words.submittedRequest
        : current.snoozedUntil != null && pending
        ? context.words.snoozedRequest
        : pending
        ? context.words.pending
        : attention
        ? context.words.requestRead
        : null;
    final title = status == null
        ? event.titleFor(context.words)
        : [if (event.source.isNotEmpty) event.source, status].join(' · ');
    final emphasize = pending && current.snoozedUntil == null;
    final color = emphasize
        ? t.attention
        : status != null
        ? t.textSecondary
        : t.success;
    final headline = event.summary.isEmpty && event.detail.isEmpty
        ? event.bodyFor(context.words)
        : event.summary;
    final details = event.detail != headline ? event.detail : '';
    // Only one field may move the viewport. Matching text in the remaining
    // fields is still highlighted for a reader scrolling through the event.
    final inHeadline =
        query.isNotEmpty && headline.toLowerCase().contains(query);
    final inDetails = query.isNotEmpty && details.toLowerCase().contains(query);
    return Padding(
      padding: const EdgeInsets.only(top: 4),
      child: Stack(
        children: [
          if (!last)
            Positioned(
              top: 33,
              left: 15,
              bottom: 0,
              child: ColoredBox(
                color: t.border,
                child: const SizedBox(width: 2),
              ),
            ),
          Container(
            width: 32,
            height: 32,
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              color: emphasize
                  ? t.attentionSoft
                  : status != null
                  ? t.surfaceSoft
                  : t.successSoft,
            ),
            child: Icon(
              current.resolved
                  ? Icons.check_rounded
                  : current.suspended || current.snoozedUntil != null
                  ? Icons.schedule_rounded
                  : attention
                  ? Icons.chat_bubble_outline_rounded
                  : Icons.check_rounded,
              color: color,
              size: 17,
            ),
          ),
          Padding(
            padding: EdgeInsets.fromLTRB(43, 5, 0, last ? 4 : 24),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                MatchText(
                  title,
                  query: query,
                  maxLines: null,
                  style: TextStyle(
                    fontSize: 14,
                    height: 1.5,
                    fontWeight: FontWeight.w500,
                    color: color,
                  ),
                ),
                if (matched)
                  Text(
                    context.words.matched,
                    style: TextStyle(
                      fontSize: 12,
                      height: 1.6,
                      color: t.accent,
                    ),
                  ),
                const SizedBox(height: 8),
                if (headline.isNotEmpty)
                  ReadingText(
                    headline,
                    query: query,
                    style: TextStyle(
                      fontSize: 16,
                      fontWeight: FontWeight.w500,
                      height: 1.5,
                      color: t.text,
                    ),
                  ),
                if (details.isNotEmpty) ...[
                  if (headline.isNotEmpty) const SizedBox(height: 6),
                  ReadingText(
                    details,
                    query: query,
                    reveal: !inHeadline,
                    style: TextStyle(fontSize: 15, height: 1.6, color: t.text),
                  ),
                ],
                if (event.task.isNotEmpty &&
                    event.task != event.summary &&
                    event.task != event.detail) ...[
                  const SizedBox(height: 7),
                  ReadingText(
                    context.words.taskLabel(event.task),
                    query: query,
                    reveal: !inHeadline && !inDetails,
                    style: TextStyle(
                      fontSize: 13,
                      height: 1.5,
                      color: t.textSecondary,
                    ),
                  ),
                ],
                _Timing(event: event),
                if (widget.receipt != null) _actions(context),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _Timing extends StatefulWidget {
  const _Timing({required this.event});

  final AgentEvent event;

  @override
  State<_Timing> createState() => _TimingState();
}

class _TimingState extends State<_Timing> {
  bool _expanded = false;

  @override
  Widget build(BuildContext context) {
    final event = widget.event;
    final t = DingTokens.of(context);
    final details = _timing(context, event);
    if (details.isEmpty) return const SizedBox.shrink();
    final short = [
      ?event.workspaceName,
      if (event.completedAt != null)
        compactTime(event.completedAt, words: context.words),
      if (event.isLate)
        context.words.delay(
          AgentEvent.formatDelay(event.deliveryDelay!, words: context.words),
        ),
    ].join('  ·  ');
    final label = short.isEmpty ? context.words.timingInfo : short;
    return Semantics(
      button: true,
      expanded: _expanded,
      child: InkWell(
        onTap: () => setState(() => _expanded = !_expanded),
        borderRadius: BorderRadius.circular(10),
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 48),
          child: Row(
            children: [
              Icon(Icons.schedule_rounded, size: 15, color: t.textSecondary),
              const SizedBox(width: 6),
              Expanded(
                child: AnimatedSize(
                  duration: dingMotion(context),
                  alignment: Alignment.centerLeft,
                  child: Align(
                    alignment: Alignment.centerLeft,
                    child: Text(
                      _expanded ? details : label,
                      style: TextStyle(
                        fontSize: 12,
                        height: 1.55,
                        color: t.textSecondary,
                      ),
                    ),
                  ),
                ),
              ),
              AnimatedRotation(
                turns: _expanded ? .5 : 0,
                duration: dingMotion(context),
                child: Icon(
                  Icons.keyboard_arrow_down_rounded,
                  size: 18,
                  color: t.textSecondary,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

String _timing(BuildContext context, AgentEvent event) {
  final start = event.startedAt;
  final end = event.completedAt;
  return [
    if (event.workspaceName != null)
      context.words.projectLabel(event.workspaceName!),
    if (start != null) context.words.startLabel(formatLifecycleTime(start)),
    if (end != null)
      '${event.needsAttention ? context.words.sentAt : context.words.doneAt} ${formatLifecycleTime(end)}',
    if (start != null && end != null && !end.isBefore(start))
      context.words.durationLabel(
        formatDuration(end.difference(start), words: context.words),
      ),
    if (event.isLate)
      context.words.delay(
        AgentEvent.formatDelay(event.deliveryDelay!, words: context.words),
      ),
  ].join('\n');
}
