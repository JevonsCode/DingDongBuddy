import 'dart:convert';

import 'package:crypto/crypto.dart';

import '../l10n/language.dart';

/// Agent reminder kinds; each maps to its own Android notification channel.
enum AgentKind {
  completion,
  attention;

  String get channelId => switch (this) {
    AgentKind.completion => 'agent_completion_v2',
    AgentKind.attention => 'agent_attention_v2',
  };
}

/// A completed or waiting Agent task, from `agent.completed` or the
/// `completed` list of `agent.state`. Fallback texts match the PWA
/// (docs/app/notification-policy.js).
final class AgentEvent {
  const AgentEvent({
    required this.id,
    required this.activityId,
    required this.kind,
    required this.silent,
    required this._title,
    required this.source,
    required this.summary,
    required this.detail,
    required this.task,
    required this.unseen,
    required this.startedAt,
    required this.completedAt,
    required this.workspacePath,
    this.sessionKey,
    this.conversationId,
    this.merged = false,
    this.resolved = false,
    this.suspended = false,
    this.snoozedUntil,
    this.sentAt,
    this.receivedAt,
    this.reminderColors = const <String>[],
  });

  final String id;
  final String? activityId;
  final AgentKind kind;

  /// An explicitly empty key means the desktop opted out of grouping
  /// (including named reminders). Only legacy senders lack the field.
  final String? sessionKey;
  final String? conversationId;
  final bool merged;
  final bool resolved;
  final bool suspended;
  final DateTime? snoozedUntil;

  // Stable between a live push and its persisted snapshot. Android actions
  // target this exact occurrence, never the latest request in the thread.
  String actionToken(String room) => sha256
      .convert(utf8.encode(jsonEncode(<String>[room, occurrenceKey])))
      .toString();

  bool get actionable => needsAttention && unseen && !resolved && !suspended;

  /// Scoped to a single computer. Avoid guessing from a project or title.
  String get threadKey {
    final String? key = sessionKey;
    if (key != null && key.isNotEmpty) return 'session:$key';
    final String? conversation = conversationId;
    if (key == null && conversation != null && source.isNotEmpty) {
      return jsonEncode(<String>[source.toLowerCase(), conversation]);
    }
    return 'activity:$seenKey';
  }

  /// Stable across service restarts and computer renames. Keep the raw
  /// pairing room and conversation out of Android's notification metadata.
  String notificationTag(String room) => sha256
      .convert(utf8.encode(jsonEncode(<String>[room, threadKey])))
      .toString();

  /// A catch-up summary opens its computer's inbox without reading a thread.
  /// A one-element list also keeps this key distinct from conversation tags.
  static String missedTag(String room) =>
      sha256.convert(utf8.encode(jsonEncode(<String>[room]))).toString();

  /// Set by the desktop's per-kind rules: keep the list current but raise no
  /// system notification.
  final bool silent;
  // Keep generated labels out of storage. A title provided by the desktop
  // is never reinterpreted, even if it happens to equal a UI label.
  final String _title;
  String get title => localizedTitle(DingLanguage.zh);
  String localizedTitle(DingLanguage words) => _title.isNotEmpty
      ? _title
      : needsAttention
      ? words.agentAttention
      : words.agentDone;
  final String source;
  final String summary;
  final String detail;
  final String task;
  final bool unseen;
  final DateTime? startedAt;
  final DateTime? completedAt;
  final String? workspacePath;

  /// When the computer handed this reminder to the connection (newer
  /// desktops only) and when this phone received it.
  final DateTime? sentAt;
  final DateTime? receivedAt;

  /// The user's reminder colors on the computer (`#rrggbb`), so cards match.
  final List<String> reminderColors;

  /// Reminders that took longer than this to arrive are posted quietly and
  /// labelled as late instead of ringing as if they were new.
  static const Duration lateAfter = Duration(minutes: 10);

  /// Time between the Agent stopping (or the computer sending, whichever is
  /// earlier) and this phone receiving the reminder. A computer that was
  /// suspended or asleep sends with the original completion time.
  Duration? get deliveryDelay {
    final DateTime? sent = sentAt;
    final DateTime? completed = completedAt;
    final DateTime? from = sent == null
        ? completed
        : completed == null || sent.isBefore(completed)
        ? sent
        : completed;
    final DateTime? to = receivedAt;
    if (from == null || to == null) return null;
    final Duration delay = to.difference(from);
    return delay.isNegative ? Duration.zero : delay;
  }

  bool get isLate => (deliveryDelay ?? Duration.zero) > lateAfter;

  bool get needsAttention => kind == AgentKind.attention;

  /// Key the desktop accepts in `agent.seen.activityIds`.
  String get seenKey => activityId ?? id;

  /// One occurrence of an activity: live messages and `agent.state` items
  /// use different ids for the same reminder, but agree on these fields.
  String get occurrenceKey =>
      'occurrence:$seenKey@${completedAt?.toUtc().toIso8601String() ?? ''}';

  static AgentEvent? parse(Map<String, Object?> message) {
    final String id = _string(message['id']);
    if (id.isEmpty || id.length > 160) return null;
    final AgentKind kind =
        message['needsUserAttention'] == true ||
            message['notificationKind'] == 'attention'
        ? AgentKind.attention
        : AgentKind.completion;
    final String title = _normalized(message['title']);
    final String key = _string(message['sessionKey']).trim();
    final String conversation = _string(message['conversationId']).trim();
    return AgentEvent(
      id: id,
      sessionKey: message.containsKey('sessionKey')
          ? (key.length <= 320 ? key : '')
          : null,
      conversationId: conversation.isEmpty || conversation.length > 320
          ? null
          : conversation,
      merged:
          message['merged'] == true &&
          message['silent'] == true &&
          key.isNotEmpty &&
          key.length <= 320,
      activityId: _string(message['activityId']).isEmpty
          ? null
          : _string(message['activityId']),
      kind: kind,
      silent: message['silent'] == true,
      title: title,
      source: _normalized(message['source']),
      summary: _normalized(message['summary']),
      detail: _string(message['detail']).trim(),
      task: _normalized(message['task']),
      unseen: message['unseen'] != false && message['resolved'] != true,
      resolved: message['resolved'] == true,
      suspended: message['suspended'] == true && message['resolved'] != true,
      snoozedUntil: DateTime.tryParse(_string(message['snoozedUntil'])),
      startedAt: DateTime.tryParse(_string(message['startedAt'])),
      completedAt: DateTime.tryParse(_string(message['completedAt'])),
      workspacePath: _string(message['workspacePath']).isEmpty
          ? null
          : _string(message['workspacePath']),
      sentAt: DateTime.tryParse(_string(message['sentAt'])),
      receivedAt: DateTime.tryParse(_string(message['receivedAt'])),
      reminderColors: <String>[
        for (final Object? value
            in message['reminderColors'] as List? ?? const <Object?>[])
          if (value is String && _hexColor.hasMatch(value)) value,
      ].take(4).toList(growable: false),
    );
  }

  static final RegExp _hexColor = RegExp(r'^#[0-9a-fA-F]{6}$');

  /// This event as received now, for delay accounting.
  AgentEvent receivedNow([DateTime? now]) => AgentEvent(
    id: id,
    activityId: activityId,
    sessionKey: sessionKey,
    conversationId: conversationId,
    merged: merged,
    kind: kind,
    silent: silent,
    title: _title,
    source: source,
    summary: summary,
    detail: detail,
    task: task,
    unseen: unseen,
    resolved: resolved,
    suspended: suspended,
    snoozedUntil: snoozedUntil,
    startedAt: startedAt,
    completedAt: completedAt,
    workspacePath: workspacePath,
    sentAt: sentAt,
    receivedAt: (now ?? DateTime.now()).toUtc(),
    reminderColors: reminderColors,
  );

  /// Notification title: "<source> · <title>" unless the title names it.
  String get notificationTitle => titleFor(DingLanguage.zh);

  String titleFor(DingLanguage words) {
    final title = localizedTitle(words);
    if (source.isEmpty || title.toLowerCase().contains(source.toLowerCase())) {
      return title;
    }
    return '$source · $title';
  }

  /// [notificationTitle] followed by the computer that sent it, as the PWA
  /// does, so reminders from several computers can be told apart.
  String notificationTitleFrom(
    String hostName, {
    DingLanguage words = DingLanguage.zh,
  }) {
    final String name = _normalized(hostName);
    final String base = titleFor(words);
    if (name.isEmpty || base.toLowerCase().contains(name.toLowerCase())) {
      return base;
    }
    return '$base · $name';
  }

  /// One line for the collapsed notification: what the Agent needs, or what
  /// it finished. The task the user asked for comes second, in the expanded
  /// text, because it is usually the longest and least actionable part.
  String get notificationBody => bodyFor(DingLanguage.zh);

  String bodyFor(DingLanguage words) {
    final String? ask = needsAttention ? _requestLine(detail) : null;
    if (ask != null) return _clip(ask, 160);
    final String first = _firstLine(summary.isNotEmpty ? summary : detail);
    if (first.isNotEmpty) return _clip(first, 160);
    if (task.isNotEmpty) return _clip(task, 160);
    return needsAttention ? words.needsActionBody : words.doneBody;
  }

  /// The full reminder for the expanded notification: the Agent's whole
  /// message with its line breaks, then the task, project and timing.
  String notificationDetail({
    DateTime? now,
    DingLanguage words = DingLanguage.zh,
  }) {
    final List<String> parts = <String>[];
    final String message = _paragraphs(detail.isNotEmpty ? detail : summary);
    parts.add(message.isNotEmpty ? message : bodyFor(words));
    if (task.isNotEmpty && _normalized(task) != _normalized(message)) {
      parts.add(words.notificationTask(_clip(task, 600)));
    }
    final String? project = workspaceName;
    if (project != null) parts.add(words.projectLabel(project));
    final String timing = timingLine(now: now, words: words);
    if (timing.isNotEmpty) parts.add(timing);
    return _clip(parts.join('\n\n'), 3800);
  }

  /// "完成于 14:03 · 延迟 3 小时 12 分送达" when the reminder came late.
  String timingLine({DateTime? now, DingLanguage words = DingLanguage.zh}) {
    final DateTime? completed = completedAt?.toLocal();
    final List<String> parts = <String>[
      if (completed != null)
        '${needsAttention ? words.sentAt : words.doneAt} ${_clock(completed, now: now, words: words)}',
      if (isLate) words.delay(formatDelay(deliveryDelay!, words: words)),
    ];
    return parts.join(' · ');
  }

  String? get workspaceName {
    final String? path = workspacePath;
    if (path == null) return null;
    final List<String> segments = path
        .split(RegExp(r'[\\/]'))
        .where((String part) => part.isNotEmpty)
        .toList();
    return segments.isEmpty ? null : segments.last;
  }

  static String formatDelay(
    Duration delay, {
    DingLanguage words = DingLanguage.zh,
  }) {
    if (delay.inMinutes < 1) return words.seconds(delay.inSeconds);
    if (delay.inHours < 1) return words.minutesLong(delay.inMinutes);
    final int minutes = delay.inMinutes % 60;
    return minutes == 0
        ? words.hours(delay.inHours)
        : '${words.hours(delay.inHours)} ${words.minutes(minutes)}';
  }

  static String _clock(
    DateTime value, {
    DateTime? now,
    DingLanguage words = DingLanguage.zh,
  }) {
    final DateTime today = (now ?? DateTime.now()).toLocal();
    final String time =
        '${value.hour.toString().padLeft(2, '0')}:${value.minute.toString().padLeft(2, '0')}';
    final bool sameDay =
        value.year == today.year &&
        value.month == today.month &&
        value.day == today.day;
    return sameDay ? time : words.shortDate(value.month, value.day, time);
  }

  /// The line of a waiting Agent's message that asks the user for
  /// something, so the collapsed notification says what to do.
  static String? _requestLine(String value) {
    for (final String line in value.split('\n')) {
      final String text = _normalized(line);
      if (text.isEmpty) continue;
      if (_request.hasMatch(text)) return text;
    }
    return null;
  }

  static final RegExp _request = RegExp(
    r'(?:^|[，。；！？、,.;!?:：\s🟥])请(?![求假他她它])|需要你|需要您|等你|要你|[?？]$'
    r'|please |need your|needs your|waiting for you',
    caseSensitive: false,
    unicode: true,
  );

  static String _firstLine(String value) {
    for (final String line in value.split('\n')) {
      final String text = _normalized(line);
      if (text.isNotEmpty) return text;
    }
    return '';
  }

  /// Keeps paragraph breaks, collapses runs of spaces and blank lines.
  static String _paragraphs(String value) => value
      .replaceAll('\r', '')
      .split('\n')
      .map((String line) => line.replaceAll(RegExp(r'[ \t]+'), ' ').trim())
      .join('\n')
      .replaceAll(RegExp(r'\n{3,}'), '\n\n')
      .trim();

  static String _clip(String value, int maximum) {
    final List<int> runes = value.runes.toList();
    if (runes.length <= maximum) return value;
    return '${String.fromCharCodes(runes.take(maximum - 1))}…';
  }

  AgentEvent copyWith({bool? unseen, bool? resolved, bool? suspended}) =>
      AgentEvent(
        id: id,
        activityId: activityId,
        sessionKey: sessionKey,
        conversationId: conversationId,
        merged: merged,
        kind: kind,
        silent: silent,
        title: _title,
        source: source,
        summary: summary,
        detail: detail,
        task: task,
        unseen: (unseen ?? this.unseen) && !(resolved ?? this.resolved),
        resolved: resolved ?? this.resolved,
        suspended:
            (suspended ?? this.suspended) && !(resolved ?? this.resolved),
        snoozedUntil: snoozedUntil,
        startedAt: startedAt,
        completedAt: completedAt,
        workspacePath: workspacePath,
        sentAt: sentAt,
        receivedAt: receivedAt,
        reminderColors: reminderColors,
      );

  Map<String, Object?> toJson() => <String, Object?>{
    'id': id,
    'activityId': activityId,
    if (sessionKey != null) 'sessionKey': sessionKey,
    if (conversationId != null) 'conversationId': conversationId,
    if (merged) 'merged': true,
    'notificationKind': kind.name,
    'silent': silent,
    'title': _title,
    'source': source,
    'summary': summary,
    'detail': detail,
    'task': task,
    'unseen': unseen,
    if (resolved) 'resolved': true,
    if (suspended) 'suspended': true,
    'startedAt': startedAt?.toUtc().toIso8601String(),
    'completedAt': completedAt?.toUtc().toIso8601String(),
    'workspacePath': workspacePath,
    if (sentAt != null) 'sentAt': sentAt!.toUtc().toIso8601String(),
    if (receivedAt != null) 'receivedAt': receivedAt!.toUtc().toIso8601String(),
    if (reminderColors.isNotEmpty) 'reminderColors': reminderColors,
  };

  static String _string(Object? value) => value is String ? value : '';

  static String _normalized(Object? value) =>
      _string(value).replaceAll(RegExp(r'\s+'), ' ').trim();
}

/// One inbox card per session. Preserve each activity for detail and
/// acknowledgement, even if several updates arrived out of order.
final class AgentThread {
  const AgentThread._(this.events);
  final List<AgentEvent> events;
  AgentEvent get latest => events.first;
  // A later completion does not resolve a request for input. Keep history
  // chronological while giving the most recent unread request the headline.
  AgentEvent? get pendingAttention =>
      events.where((event) => event.actionable).firstOrNull;
  AgentEvent get preview => pendingAttention ?? latest;
  int get pendingCount => events.where((event) => event.actionable).length;
  bool get unread => events.any((event) => event.unseen);
  List<String> get unreadKeys => [
    for (final event in events)
      if (event.unseen) event.seenKey,
  ];

  /// A card represents one request. Other requests keep their own receipts,
  /// even when a later completion shares the conversation. This operates on
  /// the exact snapshot being displayed (including a Missed subset).
  List<String> get openingKeys {
    final request = pendingAttention;
    return [
      for (final event in events)
        if (event.unseen &&
            !event.suspended &&
            (!event.needsAttention || event == request))
          event.seenKey,
    ];
  }

  static List<AgentThread> group(Iterable<AgentEvent> events) {
    final Map<String, List<AgentEvent>> buckets = {};
    int stamp(AgentEvent event) =>
        event.completedAt?.microsecondsSinceEpoch ??
        event.receivedAt?.microsecondsSinceEpoch ??
        0;
    // Use the original order as tie-break so simultaneous messages stay
    // in the order the computer sent them.
    final ordered = events.indexed.toList()
      ..sort((a, b) {
        final time = stamp(b.$2).compareTo(stamp(a.$2));
        return time != 0 ? time : a.$1.compareTo(b.$1);
      });
    for (final (_, event) in ordered) {
      (buckets[event.threadKey] ??= []).add(event);
    }
    return buckets.values.map(AgentThread._).toList();
  }
}

/// A task the desktop reports as still running (`agent.state.running`).
final class AgentRun {
  const AgentRun({
    required this.id,
    required this.source,
    required this.task,
    required this.startedAt,
    required this.workspacePath,
  });

  final String id;
  final String source;
  final String task;
  final DateTime? startedAt;
  final String? workspacePath;

  static AgentRun? parse(Object? value) {
    if (value is! Map) return null;
    final Object? id = value['id'];
    if (id is! String || id.isEmpty) return null;
    return AgentRun(
      id: id,
      source: value['source'] is String ? value['source']! as String : '',
      task: value['task'] is String ? value['task']! as String : '',
      startedAt: DateTime.tryParse('${value['startedAt'] ?? ''}'),
      workspacePath: value['workspacePath'] is String
          ? value['workspacePath']! as String
          : null,
    );
  }

  Map<String, Object?> toJson() => <String, Object?>{
    'id': id,
    'source': source,
    'task': task,
    'startedAt': startedAt?.toUtc().toIso8601String(),
    'workspacePath': workspacePath,
  };
}
