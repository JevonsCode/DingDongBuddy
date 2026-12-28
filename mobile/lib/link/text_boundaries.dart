import 'package:characters/characters.dart';

/// Keep protocol limits in UTF-16 units without leaving half an emoji, flag,
/// combining sequence or surrogate pair at the boundary.
String textPrefix(String value, int limit) => value.length <= limit
    ? value
    : CharacterRange.at(value, limit).stringBefore;

String textSuffix(String value, int limit) => value.length <= limit
    ? value
    : CharacterRange.at(value, value.length - limit).stringAfter;

typedef LiteralHit = ({int start, int end});

/// Use the same literal search as the inbox filters. A pasted search term
/// can exceed the regular expression compiler's limit. Name the offsets in
/// the original text and include whole graphemes in a highlighted span.
LiteralHit? literalHit(String text, String query) {
  if (query.isEmpty || query.length > text.length) return null;
  final start = text.toLowerCase().indexOf(query.toLowerCase());
  if (start < 0 || start + query.length > text.length) return null;
  final range = CharacterRange.at(text, start, start + query.length);
  return (
    start: range.stringBeforeLength,
    end: text.length - range.stringAfterLength,
  );
}
