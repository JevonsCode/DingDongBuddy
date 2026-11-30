import 'dart:convert';

import 'package:dingdong/core/utils/text.dart';
import 'package:dingdong/features/activity/domain/agent_conversation_target.dart';
import 'package:dingdong/features/activity/domain/agent_notification_kind.dart';
import 'package:dingdong/features/agent_api/domain/conversation_token_usage.dart';
import 'package:dingdong/features/settings/domain/reminder_profile.dart';

/// Sound values retained for compatibility with existing API clients.
enum DingSound {
  defaultSound('default'),
  dingSoft('dingSoft'),
  dingBright('dingBright'),
  dingCrisp('dingCrisp'),
  dingWood('dingWood'),
  dingDeep('dingDeep'),
  queueCall('queueCall'),
  joy('joy'),
  levelUp('levelUp'),
  taDa('taDa'),
  bubble('bubble'),
  coin('coin'),
  fanfare('fanfare'),
  arcade('arcade'),
  bloom('bloom'),
  sunrise('sunrise'),
  popcorn('popcorn'),
  glimmer('glimmer'),
  rocket('rocket'),
  confetti('confetti'),
  marimba('marimba'),
  candy('candy'),
  sparkle('sparkle'),
  success('success'),
  celebrate('celebrate'),
  random('random'),
  custom('custom'),
  system('system'),
  muted('muted');

  const DingSound(this.apiValue);

  final String apiValue;

  static DingSound parse(Object? value) {
    if (value == null) {
      return DingSound.defaultSound;
    }
    return values.firstWhere(
      (DingSound sound) => sound.apiValue == value,
      orElse: () => throw FormatException('Unknown sound: $value'),
    );
  }
}

/// Parsed notification request delivered to the platform coordinator.
final class DingRequest {
  const DingRequest({
    this.message = 'Task complete',
    this.detail,
    this.reminderId,
    this.reminder,
    this.source,
    this.sound = DingSound.defaultSound,
    this.flashCount = 8,
    this.fallback = false,
    this.deliveryId,
    this.notificationKind = AgentNotificationKind.completion,
    this.conversationTarget,
    this.tokenUsage,
    this.transcriptPath,
    this.receivedAt,
    this.createdAt,
    this.alertPhone = true,
  });

  factory DingRequest.parse(
    String body, {
    String fallbackMessage = 'Task complete',
  }) {
    if (body.isEmpty) {
      return DingRequest(message: fallbackMessage);
    }
    final Map<String, Object?> json = jsonDecode(body) as Map<String, Object?>;
    final String message =
        trimmedOrNull(json['message'] as String?) ?? fallbackMessage;
    final String? detail = trimmedOrNull(json['detail'] as String?);
    final int requestedFlashCount = json['flashCount'] as int? ?? 8;
    final String? source = trimmedOrNull(json['source'] as String?);
    final Object? notificationKind = json['notificationKind'] ?? json['kind'];
    return DingRequest(
      message: message,
      detail: detail,
      reminderId: _reminderId(json['reminderId']),
      source: source,
      sound: DingSound.parse(json['sound']),
      flashCount: requestedFlashCount.clamp(2, 30),
      fallback: json['fallback'] == true,
      deliveryId: trimmedOrNull(json['deliveryId'] as String?),
      notificationKind: AgentNotificationKind.parse(notificationKind),
      conversationTarget: _conversationTarget(json, source),
      tokenUsage: ConversationTokenUsage.tryParse(json['tokenUsage']),
      transcriptPath: _firstTrimmed(<Object?>[
        json['transcriptPath'],
        json['transcript_path'],
      ]),
      createdAt: json['createdAt'] is String
          ? DateTime.tryParse(json['createdAt']! as String)?.toUtc()
          : null,
    );
  }

  final String message;
  final String? detail;
  final String? reminderId;

  /// Trusted immutable definition resolved by DingDong, never parsed from the client.
  final ReminderProfile? reminder;
  final String? source;
  final DingSound sound;
  final int flashCount;
  final bool fallback;
  final String? deliveryId;
  final AgentNotificationKind notificationKind;
  final AgentConversationTarget? conversationTarget;
  final ConversationTokenUsage? tokenUsage;
  final String? transcriptPath;
  final DateTime? receivedAt;

  /// When the Agent's hook or tool created this reminder, if it said. A
  /// reminder can wait in the local connection while DingDong is suspended
  /// or the computer sleeps; it is delivered with this time, quietly.
  final DateTime? createdAt;

  /// How long the reminder waited before DingDong received it. Clock skew
  /// within one computer is ignored below zero and capped at two days.
  Duration? get waitedFor {
    final DateTime? created = createdAt;
    final DateTime? received = receivedAt;
    if (created == null || received == null) return null;
    final Duration waited = received.difference(created);
    if (waited.isNegative || waited > const Duration(days: 2)) return null;
    return waited;
  }

  /// Reminders that waited longer than this play no sound when they arrive.
  static const Duration lateAfter = Duration(minutes: 10);

  bool get isLate => (waitedFor ?? Duration.zero) > lateAfter;

  /// When the Agent actually stopped: the creation time for a late reminder.
  DateTime? get occurredAt => isLate ? createdAt : receivedAt;

  /// Set by the desktop's reminder rules, never by API callers. False keeps
  /// linked phones in sync without raising a system notification there.
  final bool alertPhone;

  DingRequest copyWith({
    String? message,
    ReminderProfile? reminder,
    DingSound? sound,
    AgentNotificationKind? notificationKind,
    ConversationTokenUsage? tokenUsage,
    DateTime? receivedAt,
    bool? alertPhone,
  }) {
    return DingRequest(
      message: message ?? this.message,
      detail: detail,
      reminderId: reminderId,
      reminder: reminder ?? this.reminder,
      source: source,
      sound: sound ?? this.sound,
      flashCount: flashCount,
      fallback: fallback,
      deliveryId: deliveryId,
      notificationKind: notificationKind ?? this.notificationKind,
      conversationTarget: conversationTarget,
      tokenUsage: tokenUsage ?? this.tokenUsage,
      transcriptPath: transcriptPath,
      receivedAt: receivedAt ?? this.receivedAt,
      createdAt: createdAt,
      alertPhone: alertPhone ?? this.alertPhone,
    );
  }
}

AgentConversationTarget? _conversationTarget(
  Map<String, Object?> json,
  String? source,
) {
  final Map<String, Object?> nested = json['conversationTarget'] is Map
      ? Map<String, Object?>.from(json['conversationTarget']! as Map)
      : const <String, Object?>{};
  final AgentClient client =
      AgentClient.parse(nested['client']) == AgentClient.unknown
      ? AgentClient.fromSource(source ?? '')
      : AgentClient.parse(nested['client']);
  final String? conversationId = _firstTrimmed(<Object?>[
    nested['conversationId'],
    json['conversationId'],
    json['sessionId'],
    json['threadId'],
  ]);
  final String? workspacePath = _firstTrimmed(<Object?>[
    nested['workspacePath'],
    json['workspacePath'],
    json['cwd'],
  ]);
  final AgentConversationTarget target = AgentConversationTarget(
    client: client,
    conversationId: conversationId,
    workspacePath: workspacePath,
    hostSessionId: _firstTrimmed(<Object?>[
      nested['hostSessionId'],
      json['hostSessionId'],
    ]),
  );
  return target.hasDestination || conversationId != null ? target : null;
}

String? _firstTrimmed(List<Object?> values) {
  for (final Object? value in values) {
    final String? trimmed = value is String ? trimmedOrNull(value) : null;
    if (trimmed != null) {
      return trimmed;
    }
  }
  return null;
}

String? _reminderId(Object? value) {
  if (value == null) return null;
  if (value is! String || value.trim().isEmpty || value.length > 64) {
    throw const FormatException(
      'reminderId must be a non-empty ID of at most 64 characters.',
    );
  }
  return value.trim();
}
