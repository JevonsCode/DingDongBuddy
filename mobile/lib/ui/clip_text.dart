import 'dart:async';

import 'package:flutter/material.dart';

import '../l10n/localizations.dart';
import 'companion_controller.dart';
import 'reading_text.dart';
import 'tokens.dart';

/// Full text lives only in this sheet. The enclosing room/version guard
/// removes it when the source is cleared, replaced, or marked sensitive.
class ClipText extends StatefulWidget {
  const ClipText({
    super.key,
    required this.controller,
    required this.room,
    required this.version,
    required this.openFull,
    required this.preview,
    required this.code,
    required this.query,
  });
  final CompanionController controller;
  final String room;
  final String version;
  final bool openFull;
  final String preview;
  final bool code;
  final String query;

  @override
  State<ClipText> createState() => _ClipTextState();
}

class _ClipTextState extends State<ClipText> {
  String? _text;
  bool _busy = false;
  bool _failed = false;

  @override
  void initState() {
    super.initState();
    // A tap on a match outside the short preview is already an explicit
    // request to see that passage. Keep the excerpt if the read fails.
    if (widget.openFull) unawaited(_toggle());
  }

  Future<void> _toggle() async {
    if (_text != null) {
      setState(() => _text = null);
      return;
    }
    setState(() {
      _failed = false;
      _busy = true;
    });
    final text = await widget.controller.readLongClip(
      widget.room,
      widget.version,
    );
    if (!mounted) return;
    setState(() {
      _busy = false;
      _text = text;
      _failed = text == null;
    });
  }

  @override
  Widget build(BuildContext context) {
    final colors = DingTokens.of(context);
    final expanded = _text != null;
    final body = _text ?? widget.preview;
    final style = TextStyle(
      fontSize: 16,
      height: 1.65,
      color: colors.text,
      fontFamily: widget.code ? 'monospace' : null,
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Wrap(
          alignment: WrapAlignment.spaceBetween,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Text(
              expanded ? context.words.fullText : context.words.textExcerpt,
              style: TextStyle(color: colors.textSecondary, fontSize: 13),
            ),
            TextButton.icon(
              onPressed: _busy ? null : _toggle,
              icon: Icon(
                expanded
                    ? Icons.unfold_less_rounded
                    : Icons.unfold_more_rounded,
                size: 19,
              ),
              label: Text(
                expanded
                    ? context.words.collapseText
                    : context.words.expandText,
              ),
            ),
          ],
        ),
        if (_busy) const LinearProgressIndicator(),
        if (_failed)
          Text(
            context.words.fullUnavailable,
            style: TextStyle(color: colors.danger),
          ),
        ReadingText(
          body,
          style: style,
          query: widget.query,
          preservePosition: true,
        ),
      ],
    );
  }
}
