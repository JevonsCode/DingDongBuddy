// Display formatting copied from the PWA (docs/app/app-formatters.js).

import '../l10n/language.dart';

/// Product name for a computer's `Platform.operatingSystem` (PWA
/// `computerPlatformLabel`); empty when unknown.
String computerPlatformLabel(String platform) => switch (platform) {
  'windows' => 'Windows',
  'macos' => 'macOS',
  'linux' => 'Linux',
  _ => '',
};

String symbolForKind(String kind) => switch (kind) {
  'url' => 'assets/symbols/link.png',
  'command' => 'assets/symbols/command.png',
  'code' || 'json' => 'assets/symbols/code.png',
  'path' || 'file' => 'assets/symbols/path.png',
  'image' => 'assets/symbols/image.png',
  _ => 'assets/symbols/text.png',
};

String kindLabel(String kind, {DingLanguage words = DingLanguage.zh}) =>
    switch (kind) {
      'url' => words.linkKind,
      'command' => words.command,
      'code' => words.code,
      'json' => 'JSON',
      'path' => words.path,
      'file' => words.file,
      'image' => words.image,
      _ => words.text,
    };

String _two(int value) => value.toString().padLeft(2, '0');

/// `2026/10/19 09:41`, as `Intl.DateTimeFormat('zh-CN')` renders it.
String formatTime(DateTime? value, {DingLanguage words = DingLanguage.zh}) {
  if (value == null) return words.unrecorded;
  final DateTime d = value.toLocal();
  return '${d.year}/${_two(d.month)}/${_two(d.day)} ${_two(d.hour)}:${_two(d.minute)}';
}

String formatLifecycleTime(
  DateTime? value, {
  DingLanguage words = DingLanguage.zh,
}) {
  if (value == null) return words.unrecorded;
  final DateTime d = value.toLocal();
  return '${formatTime(d)}:${_two(d.second)}';
}

String formatDuration(
  Duration duration, {
  DingLanguage words = DingLanguage.zh,
}) {
  int seconds = duration.inSeconds;
  if (seconds < 1) return words.underSecond;
  final int days = seconds ~/ 86400;
  seconds %= 86400;
  final int hours = seconds ~/ 3600;
  seconds %= 3600;
  final int minutes = seconds ~/ 60;
  seconds %= 60;
  final List<String> parts = <String>[
    if (days > 0) words.days(days),
    if (hours > 0) words.hours(hours),
    if (minutes > 0) words.minutes(minutes),
  ];
  if (seconds > 0 || parts.isEmpty) parts.add(words.seconds(seconds));
  return parts.join(' ');
}

String formatBytes(int? value) {
  if (value == null) return '';
  if (value < 1024) return '$value B';
  if (value < 1024 * 1024) return '${(value / 1024).round()} KB';
  return '${(value / 1024 / 1024).toStringAsFixed(1)} MB';
}

String? workspaceName(String? path) {
  if (path == null) return null;
  final List<String> parts = path
      .split(RegExp(r'[\\/]'))
      .where((String part) => part.isNotEmpty)
      .toList();
  return parts.isEmpty ? null : parts.last;
}

DateTime? parseDate(Object? value) =>
    value is String ? DateTime.tryParse(value)?.toLocal() : null;

String compactTime(
  DateTime? value, {
  DateTime? now,
  DingLanguage words = DingLanguage.zh,
}) {
  if (value == null) return '';
  final d = value.toLocal();
  final today = (now ?? DateTime.now()).toLocal();
  final day = DateTime.utc(
    today.year,
    today.month,
    today.day,
  ).difference(DateTime.utc(d.year, d.month, d.day)).inDays;
  final time = '${_two(d.hour)}:${_two(d.minute)}';
  if (day == 0) return time;
  if (day == 1) return words.yesterday(time);
  if (d.year != today.year) return '${d.year}/${d.month}/${d.day}';
  return words.shortDate(d.month, d.day, time);
}
