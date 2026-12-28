import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';

import '../link/text_boundaries.dart';
import 'tokens.dart';

/// A selectable paragraph in a detail sheet. Reveal the literal hit after
/// layout, so a long message opens at the relevant line, even with larger type.
class ReadingText extends StatefulWidget {
  const ReadingText(
    this.text, {
    super.key,
    required this.style,
    this.query = '',
    this.reveal = true,
    this.preservePosition = false,
  });
  final String text;
  final TextStyle style;
  final String query;
  final bool reveal;
  final bool preservePosition;

  @override
  State<ReadingText> createState() => _ReadingTextState();
}

class _ReadingTextState extends State<ReadingText> with WidgetsBindingObserver {
  static const _alignment = .36;
  final _body = GlobalKey();
  int _revision = 0;
  LiteralHit? _hit;
  bool _watching = false;
  bool _seeking = false;

  @override
  void initState() {
    super.initState();
    _update();
  }

  @override
  void didUpdateWidget(ReadingText oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.text != oldWidget.text ||
        widget.query != oldWidget.query ||
        widget.reveal != oldWidget.reveal ||
        widget.preservePosition != oldWidget.preservePosition) {
      _update();
    }
  }

  @override
  void dispose() {
    if (_watching) WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  RenderParagraph? get _paragraph {
    final value = _body.currentContext?.findRenderObject();
    if (value is RenderParagraph && value.attached && value.hasSize) {
      return value;
    }
    return null;
  }

  @override
  void didChangeMetrics() => _preserve();

  @override
  void didChangeTextScaleFactor() => _preserve();

  // Capture a text position before rotation / a larger font changes line
  // wrapping. Pixel offsets alone would land on an unrelated paragraph.
  void _preserve() {
    final paragraph = _paragraph;
    if (paragraph == null) return;
    final RenderObject? viewport = RenderAbstractViewport.maybeOf(paragraph);
    if (viewport is! RenderBox || !viewport.hasSize) return;
    final visible = Offset.zero & viewport.size;
    final hit = _hit;
    if (hit != null && widget.reveal) {
      // Insets can change on each frame of an IME animation. Never turn
      // a halfway scroll position into the saved reading position.
      if (_seeking) {
        _reveal(hit: hit, animate: false);
        return;
      }
      final rect = _matchRect(paragraph, hit);
      if (rect != null &&
          visible.contains(
            paragraph.localToGlobal(rect.center, ancestor: viewport),
          )) {
        _reveal(hit: hit, animate: false);
        return;
      }
    }
    if (!widget.preservePosition) return;
    final point = paragraph.globalToLocal(
      Offset(viewport.size.width / 2, viewport.size.height * _alignment),
      ancestor: viewport,
    );
    if (!(Offset.zero & paragraph.size).contains(point)) return;
    final anchor = paragraph.getPositionForOffset(point);
    _reveal(anchor: anchor, animate: false);
  }

  Rect? _matchRect(RenderParagraph paragraph, LiteralHit hit) => paragraph
      .getBoxesForSelection(
        TextSelection(baseOffset: hit.start, extentOffset: hit.end),
      )
      .firstOrNull
      ?.toRect();

  void _update() {
    _revision++;
    final hit = _hit = literalHit(widget.text, widget.query);
    final watch = widget.preservePosition || (hit != null && widget.reveal);
    if (_watching != watch) {
      _watching = watch;
      if (watch) {
        WidgetsBinding.instance.addObserver(this);
      } else {
        WidgetsBinding.instance.removeObserver(this);
      }
    }
    _seeking = hit != null && widget.reveal;
    if (_seeking) _reveal(hit: hit);
  }

  void _reveal({LiteralHit? hit, TextPosition? anchor, bool animate = true}) {
    final revision = _revision;
    WidgetsBinding.instance.addPostFrameCallback((_) async {
      if (!mounted || revision != _revision) return;
      final paragraph = _paragraph;
      if (paragraph == null) return;
      final rect = hit != null
          ? _matchRect(paragraph, hit)
          : paragraph.getOffsetForCaret(anchor!, Rect.zero) & const Size(1, 1);
      if (rect == null) return;
      final position = Scrollable.maybeOf(context)?.position;
      final viewport = RenderAbstractViewport.maybeOf(paragraph);
      if (position == null || viewport == null) return;
      // Keep a little context on both sides of the hit. The sheet may have
      // resized while expanding, so use the newly laid out text and viewport.
      final offset = viewport
          .getOffsetToReveal(paragraph, _alignment, rect: rect)
          .offset
          .clamp(position.minScrollExtent, position.maxScrollExtent);
      final duration = dingMotion(context);
      final opening =
          ModalRoute.of(context)?.animation?.status == AnimationStatus.forward;
      if (!animate ||
          duration == Duration.zero ||
          opening ||
          MediaQuery.viewInsetsOf(context).bottom > 0) {
        position.jumpTo(offset);
        _seeking = false;
      } else {
        await position.animateTo(
          offset,
          duration: duration,
          curve: Curves.easeOutCubic,
        );
        if (revision == _revision) _seeking = false;
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final colors = DingTokens.of(context);
    final body = widget.text;
    final hit = _hit;
    return SelectionArea(
      key: ValueKey(_revision),
      // Attach the key to the paragraph itself. Text.rich may insert a
      // selection wrapper whose render object has no text geometry.
      child: Builder(
        builder: (context) => RichText(
          key: _body,
          textScaler: MediaQuery.textScalerOf(context),
          selectionRegistrar: SelectionContainer.maybeOf(context),
          selectionColor:
              DefaultSelectionStyle.of(context).selectionColor ??
              colors.accent.withValues(alpha: .25),
          text: TextSpan(
            style: DefaultTextStyle.of(context).style.merge(widget.style),
            children: [
              if (hit == null)
                TextSpan(text: body)
              else ...[
                TextSpan(text: body.substring(0, hit.start)),
                TextSpan(
                  text: body.substring(hit.start, hit.end),
                  style: TextStyle(
                    color: colors.accent,
                    backgroundColor: colors.accentSoft,
                    fontWeight: FontWeight.w700,
                  ),
                ),
                TextSpan(text: body.substring(hit.end)),
              ],
            ],
          ),
        ),
      ),
    );
  }
}
