import 'package:characters/characters.dart';

import '../l10n/language.dart';
import 'text_boundaries.dart';

/// One item the computer shared (`clipboard.upsert.item`), shaped by the
/// desktop's `_recordPayload` (lib/features/device_link/ui/
/// device_link_file_transfer.dart).
final class ClipboardItem {
  const ClipboardItem({
    required this.id,
    required this.title,
    required this.kind,
    required this.sensitive,
    required this.content,
    required this.fileName,
    required this.fileSize,
    required this.downloadable,
    required this.source,
    required this.updatedAt,
  });

  final String id;
  final String title;
  final String kind;
  final bool sensitive;
  final String? content;
  final String? fileName;
  final int? fileSize;
  final bool downloadable;
  final String? source;
  final DateTime? updatedAt;

  bool get isFile => fileName != null || kind == 'file' || kind == 'image';

  /// Keep the limit in UTF-16 units for the service bridge, always cutting
  /// before a complete grapheme (including emoji and combining marks).
  static const previewLimit = 600;
  bool get canReadText => !sensitive && !isFile && content != null;
  bool get canDownload => !sensitive && downloadable && fileName != null;
  bool get truncated => canReadText && content!.length > previewLimit;

  String? get preview =>
      canReadText ? textPrefix(content!, previewLimit) : null;

  /// A bounded context window for a hit beyond the snapshot preview.
  String? excerptFor(String query) {
    if (!truncated) return null;
    final text = content!;
    final match = literalHit(text, query);
    if (match == null || match.end <= preview!.length) return null;
    var start = (match.start - 40).clamp(0, text.length);
    var end = (match.end + 120).clamp(0, text.length);
    // A hit on a new line should not start with half of a previous sentence.
    final left = text.substring(start, match.start);
    final line = left.lastIndexOf('\n');
    if (line >= 0) {
      start += line + 1;
    } else if (start > 0) {
      final boundary = left.indexOf(RegExp(r'\s'));
      if (boundary >= 0) start += boundary + 1;
    }
    final right = text.substring(match.end, end);
    final lastLine = right.lastIndexOf('\n');
    if (end < text.length && lastLine > 35) end = match.end + lastLine;
    final window = CharacterRange.at(text, start, end).current;
    final snippet = textPrefix(window, previewLimit - 3);
    final before = start > 0 && text[start - 1] != '\n' ? '… ' : '';
    final after = end < text.length || window.length > snippet.length
        ? '…'
        : '';
    return '$before${snippet.trimRight()}$after';
  }

  /// Identical refreshes should not close a sheet or interrupt a lookup.
  /// An id alone does not establish that the underlying text is unchanged.
  bool sameRevision(ClipboardItem other) =>
      id == other.id &&
      title == other.title &&
      kind == other.kind &&
      sensitive == other.sensitive &&
      content == other.content &&
      fileName == other.fileName &&
      fileSize == other.fileSize &&
      downloadable == other.downloadable &&
      source == other.source &&
      updatedAt == other.updatedAt;

  static ClipboardItem? parse(Object? value) {
    if (value is! Map) return null;
    final Object? id = value['id'];
    if (id is! String || id.isEmpty || id.length > 200) return null;
    // A legacy host can still include fields that it has marked private.
    // Discard them at the boundary before the item reaches the in-memory list.
    if (value['sensitive'] == true) {
      return ClipboardItem(
        id: id,
        title: '',
        kind: 'text',
        sensitive: true,
        content: null,
        fileName: null,
        fileSize: null,
        downloadable: false,
        source: null,
        updatedAt: null,
      );
    }
    final Object? sources = value['sources'];
    return ClipboardItem(
      id: id,
      title: value['title'] is String ? value['title']! as String : '',
      kind: value['kind'] is String ? value['kind']! as String : 'text',
      sensitive: false,
      content: value['content'] is String ? value['content']! as String : null,
      fileName: value['fileName'] is String
          ? value['fileName']! as String
          : null,
      fileSize: value['fileSize'] is int ? value['fileSize']! as int : null,
      downloadable: value['downloadable'] != false,
      source: sources is List && sources.isNotEmpty && sources.last is String
          ? sources.last as String
          : null,
      updatedAt:
          DateTime.tryParse('${value['updatedAt'] ?? ''}') ??
          DateTime.tryParse('${value['createdAt'] ?? ''}'),
    );
  }

  /// UI snapshot form. Text is clipped; "copy" fetches the full content from
  /// the background isolate so snapshots stay small.
  Map<String, Object?> toSnapshot({DingLanguage words = DingLanguage.zh}) =>
      <String, Object?>{
        'id': id,
        'title': sensitive ? words.sensitive : title,
        'kind': kind,
        'sensitive': sensitive,
        'truncated': truncated,
        'preview': preview,
        'hasContent': canReadText,
        'fileName': sensitive ? null : fileName,
        'fileSize': sensitive ? null : fileSize,
        'downloadable': !sensitive && downloadable,
        'source': sensitive ? null : source,
        'updatedAt': updatedAt?.toUtc().toIso8601String(),
      };
}
