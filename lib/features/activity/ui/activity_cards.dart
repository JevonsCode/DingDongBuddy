part of 'activity_screen.dart';

class _RecentAgentCount extends StatelessWidget {
  const _RecentAgentCount({required this.count, required this.hours});

  final int count;
  final int hours;

  @override
  Widget build(BuildContext context) {
    return DecoratedBox(
      key: const Key('recent-agent-count'),
      decoration: BoxDecoration(
        color: PopupStyle.of(context).surface,
        borderRadius: BorderRadius.circular(5),
        border: Border.all(color: PopupStyle.of(context).border),
      ),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Icon(
              Icons.schedule_rounded,
              size: 9,
              color: PopupStyle.of(context).textTertiary,
            ),
            const SizedBox(width: 4),
            Text(
              context.l10n.hoursHCount(hours, count),
              style: TextStyle(
                color: PopupStyle.of(context).textSecondary,
                fontSize: 10,
                fontWeight: FontWeight.w600,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _RecentAgentMoreButton extends StatelessWidget {
  const _RecentAgentMoreButton({required this.onTap});

  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return Tooltip(
      message: context.l10n.viewAllRecentAgents,
      child: Material(
        color: Colors.transparent,
        child: InkWell(
          key: const Key('recent-agent-more'),
          onTap: onTap,
          borderRadius: BorderRadius.circular(6),
          hoverColor: PopupStyle.of(context).accentSoft,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(7, 4, 4, 4),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text(
                  context.l10n.more,
                  style: TextStyle(
                    color: PopupStyle.of(context).accent,
                    fontSize: 9,
                    fontWeight: FontWeight.w700,
                  ),
                ),
                const SizedBox(width: 2),
                Icon(
                  Icons.chevron_right_rounded,
                  size: 13,
                  color: PopupStyle.of(context).accent,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _AgentActivityCard extends StatefulWidget {
  const _AgentActivityCard({
    required this.activity,
    required this.isNewThisVisit,
    required this.now,
    required this.animate,
    required this.isSubagent,
    required this.showConversationTokenUsage,
    this.onTap,
    this.onRead,
    super.key,
  });

  final VoidCallback? onRead;
  final AgentActivity activity;
  final bool isNewThisVisit;
  final DateTime now;
  final bool animate;
  final bool isSubagent;
  final bool showConversationTokenUsage;
  final VoidCallback? onTap;

  @override
  State<_AgentActivityCard> createState() => _AgentActivityCardState();
}

class _AgentActivityCardState extends State<_AgentActivityCard>
    with SingleTickerProviderStateMixin {
  late final AnimationController _controller = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 340),
  );
  bool _expanded = false;

  /// The Agent's whole reply when the one-line summary leaves part of it out.
  String? get _fullMessage {
    final String? detail = widget.activity.detail?.trim();
    if (detail == null || detail.isEmpty) return null;
    return detail == widget.activity.message.trim() ? null : detail;
  }

  @override
  void initState() {
    super.initState();
    _startIfNeeded();
  }

  @override
  void didUpdateWidget(covariant _AgentActivityCard oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!oldWidget.animate && widget.animate) {
      _startIfNeeded();
    } else if (oldWidget.animate && !widget.animate) {
      _resetAnimation();
    }
  }

  void _startIfNeeded() {
    if (!widget.animate) {
      _resetAnimation();
      return;
    }
    _controller
      ..stop()
      ..value = 0;
    _controller.repeat(reverse: true, count: 4);
  }

  void _resetAnimation() {
    _controller
      ..stop()
      ..value = 0;
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final completedAt = widget.activity.completedAt.toLocal();
    final time = TimeOfDay.fromDateTime(completedAt).format(context);
    final date =
        '${completedAt.year.toString().padLeft(4, '0')}'
        '${completedAt.month.toString().padLeft(2, '0')}'
        '${completedAt.day.toString().padLeft(2, '0')}';
    final timestamp = DateUtils.isSameDay(completedAt, widget.now.toLocal())
        ? time
        : '$date\n$time';
    return AnimatedBuilder(
      animation: _controller,
      builder: (BuildContext context, Widget? child) {
        final double pulse = Curves.easeInOut.transform(_controller.value);
        final reminder = widget.activity.reminder;
        final reminderColor = reminder == null
            ? null
            : Color(0xff000000 | reminder.color.rgbValue);
        final List<Color> reminderColors = activityReminderColors(
          widget.activity,
        );
        final int recentCount = widget.activity.recentReminderCount;
        final bool showRecentCount =
            widget.isNewThisVisit &&
            widget.activity.repeatCount > 1 &&
            recentCount > 0;
        final openedColor = reminderColor ?? PopupStyle.of(context).accent;
        final openedForeground = Theme.of(context).brightness == Brightness.dark
            ? Color.lerp(openedColor, Colors.white, 0.16)!
            : openedColor;
        return Transform.scale(
          scale: 1 + pulse * 0.012,
          child: MouseRegion(
            cursor: widget.onTap == null && widget.onRead == null
                ? SystemMouseCursors.basic
                : SystemMouseCursors.click,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: widget.onTap ?? widget.onRead,
              child: Container(
                key: Key('activity-${widget.activity.id}'),
                padding: const EdgeInsets.symmetric(
                  horizontal: 11,
                  vertical: 9,
                ),
                decoration: ShapeDecoration(
                  color: Color.lerp(
                    PopupStyle.of(context).surface,
                    PopupStyle.of(context).accentSoft,
                    pulse * 0.72,
                  ),
                  shape: ReminderCardBorder(
                    temporary: reminder?.temporary ?? false,
                    // Read cards keep a lighter blend so new ones still stand out.
                    gradient: activityReminderGradient(<Color>[
                      for (final Color color in reminderColors)
                        widget.isNewThisVisit
                            ? color
                            : color.withValues(alpha: 0.42),
                    ]),
                    borderRadius: BorderRadius.circular(9),
                    side: BorderSide(
                      color: widget.isNewThisVisit
                          ? reminderColor ?? PopupStyle.of(context).accent
                          : PopupStyle.of(context).border,
                    ),
                  ),
                  shadows: pulse == 0
                      ? const <BoxShadow>[]
                      : <BoxShadow>[
                          BoxShadow(
                            color: PopupStyle.of(
                              context,
                            ).accent.withValues(alpha: 0.14 * pulse),
                            blurRadius: 12 * pulse,
                          ),
                        ],
                ),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    // The header row keeps its collapsed layout; the whole
                    // reply opens below it, under the text column.
                    Row(
                      children: <Widget>[
                        Tooltip(
                          message: reminderDescription(context, reminder),
                          child: ActivityReminderTint(
                            colors: reminderColors,
                            child: PopupSymbolIcon(
                              'today',
                              size: 18,
                              color:
                                  reminderColor ??
                                  PopupStyle.of(context).accent,
                            ),
                          ),
                        ),
                        const SizedBox(width: 9),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: <Widget>[
                              Row(
                                children: <Widget>[
                                  Expanded(
                                    child: Text(
                                      '${reminderDisplayName(context, reminder, attention: widget.activity.needsUserAttention)} · ${widget.activity.source}',
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        color: PopupStyle.of(
                                          context,
                                        ).textPrimary,
                                        fontSize: 11,
                                        fontWeight: FontWeight.w700,
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                              const SizedBox(height: 3),
                              Row(
                                children: <Widget>[
                                  Expanded(
                                    child: Text(
                                      widget.activity.message,
                                      key: Key(
                                        'activity-message-${widget.activity.id}',
                                      ),
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        color: PopupStyle.of(
                                          context,
                                        ).textSecondary,
                                        fontSize: 10,
                                      ),
                                    ),
                                  ),
                                  if (_fullMessage != null)
                                    _ActivityExpandButton(
                                      key: Key(
                                        'activity-expand-${widget.activity.id}',
                                      ),
                                      expanded: _expanded,
                                      onPressed: () => setState(
                                        () => _expanded = !_expanded,
                                      ),
                                    ),
                                ],
                              ),
                            ],
                          ),
                        ),
                        if (showRecentCount) ...<Widget>[
                          const SizedBox(width: 5),
                          SizedBox(
                            height: 32,
                            child: Align(
                              alignment: Alignment.bottomCenter,
                              child: Tooltip(
                                message:
                                    widget.showConversationTokenUsage &&
                                        widget.activity.tokenUsage != null
                                    ? conversationUsageTooltip(
                                        context.l10n,
                                        widget.activity.repeatCount,
                                        widget.activity.tokenUsage!,
                                      )
                                    : context.l10n
                                          .repeatcountNotificationsForThisConversation(
                                            widget.activity.repeatCount,
                                          ),
                                child: ActivityRepeatCount(
                                  key: Key(
                                    'activity-repeat-count-${widget.activity.id}',
                                  ),
                                  count: recentCount,
                                  label: recentCount > 99
                                      ? '99+'
                                      : '+$recentCount',
                                  foregroundColor: PopupStyle.of(
                                    context,
                                  ).activityUnread.withValues(alpha: 0.58),
                                  verticalOffset: 0.5,
                                ),
                              ),
                            ),
                          ),
                          const SizedBox(width: 5),
                        ],
                        ConstrainedBox(
                          constraints: const BoxConstraints(minWidth: 52),
                          child: Text(
                            timestamp,
                            key: Key(
                              'activity-completed-time-${widget.activity.id}',
                            ),
                            maxLines: 2,
                            softWrap: false,
                            textAlign: TextAlign.end,
                            overflow: TextOverflow.clip,
                            style: TextStyle(
                              color: PopupStyle.of(context).textSecondary,
                              fontSize: 10,
                              fontWeight: FontWeight.w600,
                              fontFeatures: <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ),
                        if (widget.isSubagent) ...<Widget>[
                          const SizedBox(width: 7),
                          AgentSubagentBadge(
                            key: Key('activity-subagent-${widget.activity.id}'),
                            compact: true,
                          ),
                        ] else if (widget.onTap != null) ...<Widget>[
                          const SizedBox(width: 7),
                          Tooltip(
                            message: widget.activity.opened
                                ? context.l10n.agentConversationAlreadyOpened
                                : widget.activity.needsUserAttention
                                ? context.l10n.notificationRespond
                                : context.l10n.notificationViewResult,
                            child: Icon(
                              Icons.open_in_new_rounded,
                              key: Key('activity-open-conversation'),
                              size: 13,
                              color: widget.activity.opened
                                  ? openedForeground
                                  : PopupStyle.of(context).textSecondary,
                            ),
                          ),
                        ] else if (widget.activity.conversationTarget !=
                            null) ...<Widget>[
                          const SizedBox(width: 7),
                          AgentUnknownConversationIcon(
                            key: Key(
                              'activity-unknown-conversation-${widget.activity.id}',
                            ),
                            compact: true,
                          ),
                        ] else if (widget.onRead != null)
                          Tooltip(
                            message: context.l10n.notificationMarkRead,
                            child: const Icon(Icons.done_rounded, size: 15),
                          )
                        else
                          SizedBox(
                            key: Key(
                              'activity-open-conversation-placeholder-${widget.activity.id}',
                            ),
                            width: 20,
                          ),
                      ],
                    ),
                    if (_expanded && _fullMessage != null)
                      Padding(
                        padding: const EdgeInsets.only(left: 27, top: 6),
                        child: ConstrainedBox(
                          constraints: const BoxConstraints(maxHeight: 180),
                          child: SingleChildScrollView(
                            child: SelectableText(
                              _fullMessage!,
                              key: Key(
                                'activity-full-message-${widget.activity.id}',
                              ),
                              style: TextStyle(
                                color: PopupStyle.of(context).textPrimary,
                                fontSize: 10,
                                height: 1.4,
                              ),
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}

class _MetricCard extends StatelessWidget {
  const _MetricCard({
    required this.symbol,
    required this.value,
    required this.label,
    required this.onTap,
    this.badge,
    super.key,
  });

  final String symbol;
  final String value;
  final String label;
  final VoidCallback onTap;
  final _MetricCardBadge? badge;

  @override
  Widget build(BuildContext context) {
    final List<String> completeLabel = <String>[
      label,
      value,
      if (badge != null) badge!.semanticLabel,
    ];
    return Tooltip(
      message: completeLabel.join(' · '),
      excludeFromSemantics: true,
      child: Semantics(
        button: true,
        label: completeLabel.join(', '),
        child: ExcludeSemantics(
          child: Material(
            color: PopupStyle.of(context).surface,
            borderOnForeground: false,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(8),
              side: BorderSide(color: PopupStyle.of(context).border),
            ),
            child: InkWell(
              onTap: onTap,
              borderRadius: BorderRadius.circular(8),
              child: SizedBox(
                height: 72,
                child: Stack(
                  clipBehavior: Clip.none,
                  children: <Widget>[
                    Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 6,
                        vertical: 8,
                      ),
                      child: Column(
                        mainAxisAlignment: MainAxisAlignment.center,
                        children: <Widget>[
                          Row(
                            mainAxisAlignment: MainAxisAlignment.center,
                            children: <Widget>[
                              PopupSymbolIcon(
                                symbol,
                                size: 18,
                                color: PopupStyle.of(context).accent,
                              ),
                              const SizedBox(width: 7),
                              Flexible(
                                child: Text(
                                  value,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(
                                    color: PopupStyle.of(context).textPrimary,
                                    fontSize: 15,
                                    height: 1,
                                    fontWeight: FontWeight.w800,
                                  ),
                                ),
                              ),
                            ],
                          ),
                          const SizedBox(height: 7),
                          Text(
                            label,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            textAlign: TextAlign.center,
                            style: TextStyle(
                              color: PopupStyle.of(context).textSecondary,
                              fontSize: 10,
                              height: 1,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ],
                      ),
                    ),
                    if (badge != null)
                      Positioned(
                        key: badge!.key,
                        top: badge!.tone == _MetricCardBadgeTone.attention
                            ? -6
                            : 6,
                        right: 6,
                        child: Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 5,
                            vertical: 2,
                          ),
                          decoration: BoxDecoration(
                            color: badge!.tone == _MetricCardBadgeTone.attention
                                ? PopupStyle.of(context).warmTagSurface
                                : PopupStyle.of(context).accent,
                            borderRadius: BorderRadius.circular(4),
                            border:
                                badge!.tone == _MetricCardBadgeTone.attention
                                ? Border.all(
                                    color: PopupStyle.of(
                                      context,
                                    ).warmAccent.withValues(alpha: 0.28),
                                  )
                                : null,
                            boxShadow:
                                badge!.tone == _MetricCardBadgeTone.attention
                                ? null
                                : <BoxShadow>[
                                    BoxShadow(
                                      color: PopupStyle.of(
                                        context,
                                      ).accent.withValues(alpha: 0.20),
                                      blurRadius: 6,
                                      offset: const Offset(0, 2),
                                    ),
                                  ],
                          ),
                          child: Text(
                            badge!.label,
                            style: TextStyle(
                              color:
                                  badge!.tone == _MetricCardBadgeTone.attention
                                  ? PopupStyle.of(context).warmAccent
                                  : PopupStyle.of(context).background,
                              fontSize:
                                  badge!.tone == _MetricCardBadgeTone.attention
                                  ? 9.5
                                  : 9,
                              height: 1,
                              fontWeight: FontWeight.w800,
                              letterSpacing: 0.2,
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

enum _MetricCardBadgeTone { accent, attention }

@immutable
class _MetricCardBadge {
  const _MetricCardBadge({
    required this.key,
    required this.label,
    String? semanticLabel,
    this.tone = _MetricCardBadgeTone.accent,
  }) : semanticLabel = semanticLabel ?? label;

  final Key key;
  final String label;
  final String semanticLabel;
  final _MetricCardBadgeTone tone;
}

/// Expands an Agent reminder card to the whole reply, so a reminder that
/// needs the user says what to do without opening the conversation.
class _ActivityExpandButton extends StatelessWidget {
  const _ActivityExpandButton({
    required this.expanded,
    required this.onPressed,
    super.key,
  });

  final bool expanded;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) {
    final String label = expanded
        ? context.l10n.activityHideFullMessage
        : context.l10n.activityShowFullMessage;
    return Tooltip(
      message: label,
      child: Semantics(
        button: true,
        label: label,
        child: MouseRegion(
          cursor: SystemMouseCursors.click,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: onPressed,
            child: Padding(
              padding: const EdgeInsets.only(left: 4),
              child: Icon(
                expanded
                    ? Icons.expand_less_rounded
                    : Icons.expand_more_rounded,
                size: 14,
                color: PopupStyle.of(context).textTertiary,
              ),
            ),
          ),
        ),
      ),
    );
  }
}
