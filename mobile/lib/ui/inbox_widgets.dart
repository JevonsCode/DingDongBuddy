import 'package:flutter/material.dart';

import '../l10n/localizations.dart';
import '../link/text_boundaries.dart';
import 'companion_controller.dart';
import 'tokens.dart';
import 'widgets.dart';

class InboxSearch extends StatelessWidget {
  const InboxSearch({
    super.key,
    required this.keyboard,
    required this.controller,
    required this.hint,
    required this.onChanged,
    required this.focusNode,
    required this.tabs,
    required this.inlineTabs,
  });
  final TextEditingController controller;
  final String hint;
  final ValueChanged<String> onChanged;
  final FocusNode focusNode;
  final Widget tabs;
  final bool inlineTabs;

  final bool keyboard;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    final expanded =
        focusNode.hasFocus || controller.text.isNotEmpty || keyboard;
    final radius = BorderRadius.circular(DingRadius.input);
    final scaled = MediaQuery.textScalerOf(context).scale(14) > 16;
    return LayoutBuilder(
      builder: (context, bounds) {
        final english = context.words.isEnglish;
        // In a short window keep both tab actions beside the query. Two
        // stacked rows can cover all of the results with larger text.
        final left = inlineTabs ? 104.0 : 16.0;
        final hideIcon = inlineTabs && bounds.maxWidth < 350;
        final iconOnly = bounds.maxWidth < (english ? 410 : 350) || scaled;
        final compactWidth = iconOnly
            ? 48.0
            : english
            ? 102.0
            : 86.0;
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (expanded && !keyboard && !inlineTabs) tabs,
            Stack(
              key: const ValueKey('editable'),
              alignment: Alignment.centerRight,
              children: [
                if (inlineTabs)
                  Align(
                    alignment: Alignment.centerLeft,
                    child: SizedBox(width: 96, child: tabs),
                  )
                else if (!expanded)
                  Padding(
                    padding: EdgeInsets.only(right: compactWidth + 12),
                    child: tabs,
                  ),
                Padding(
                  key: const ValueKey('input'),
                  padding: EdgeInsets.fromLTRB(left, 4, 16, expanded ? 8 : 4),
                  child: AnimatedContainer(
                    duration: dingMotion(context, 180),
                    curve: Curves.easeOutCubic,
                    width: expanded
                        ? bounds.maxWidth - left - 16
                        : compactWidth,
                    child: Semantics(
                      label: hint,
                      child: TextField(
                        controller: controller,
                        focusNode: focusNode,
                        onChanged: onChanged,
                        onTapOutside: (_) => focusNode.unfocus(),
                        textInputAction: TextInputAction.search,
                        autocorrect: false,
                        enableSuggestions: false,
                        enableIMEPersonalizedLearning: false,
                        style: TextStyle(fontSize: 15, color: t.text),
                        decoration: InputDecoration(
                          // The collapsed icon has no visible text to scale.
                          constraints: !expanded && iconOnly
                              ? const BoxConstraints.tightFor(height: 48)
                              : null,
                          hintText: expanded
                              ? hint
                              : iconOnly
                              ? ''
                              : context.words.search,
                          hintStyle: TextStyle(
                            fontSize: 14,
                            color: t.textSecondary,
                          ),
                          hintMaxLines: 1,
                          prefixIconConstraints: BoxConstraints.tightFor(
                            height: 48,
                            width: expanded || iconOnly ? 44 : 38,
                          ),
                          prefixIcon: hideIcon
                              ? null
                              : Icon(
                                  Icons.search_rounded,
                                  size: 22,
                                  color: t.textSecondary,
                                ),
                          suffixIcon: controller.text.isEmpty
                              ? null
                              : DingAction(
                                  label: context.words.clearSearch,
                                  color: t.textSecondary,
                                  icon: Icons.cancel_rounded,
                                  onPressed: () {
                                    controller.clear();
                                    // Android's Back hides the IME without
                                    // releasing focus. Collapse on clear there.
                                    if (!keyboard) focusNode.unfocus();
                                    onChanged('');
                                  },
                                ),
                          fillColor: t.field,
                          filled: true,
                          isDense: true,
                          contentPadding: EdgeInsets.fromLTRB(
                            hideIcon ? 12 : 2,
                            10,
                            2,
                            10,
                          ),
                          enabledBorder: OutlineInputBorder(
                            borderRadius: radius,
                            borderSide: BorderSide.none,
                          ),
                          focusedBorder: OutlineInputBorder(
                            borderRadius: radius,
                            borderSide: BorderSide(color: t.accent, width: 1.5),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ],
        );
      },
    );
  }
}

/// Wrap the visual pill in a 48 dp target. Larger font sizes can scroll
/// horizontally without truncating a filter or its count.
class FilterStrip<T> extends StatelessWidget {
  const FilterStrip({
    super.key,
    required this.options,
    required this.selected,
    required this.onChange,
  });

  final Map<T, String> options;
  final T selected;
  final ValueChanged<T> onChange;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    return LayoutBuilder(
      builder: (context, constraints) {
        final dense = options.length > 4 && constraints.maxWidth < 380;
        // Five alert scopes can include three counts and longer labels.
        // Tighten only the inset, never the 48 dp target or user text size.
        final inset = !dense
            ? 14.0
            : options.length == 5
            ? 5.0
            : 9.0;
        Widget choice(MapEntry<T, String> option) {
          final active = selected == option.key;
          return Semantics(
            selected: active,
            button: true,
            child: InkWell(
              borderRadius: BorderRadius.circular(10),
              onTap: () => onChange(option.key),
              child: Container(
                constraints: const BoxConstraints(minHeight: 48, minWidth: 48),
                alignment: Alignment.center,
                child: AnimatedContainer(
                  duration: dingMotion(context, 165),
                  curve: Curves.easeOutCubic,
                  padding: EdgeInsets.symmetric(horizontal: inset, vertical: 7),
                  decoration: BoxDecoration(
                    borderRadius: BorderRadius.circular(10),
                    color: active ? t.accentSoft : Colors.transparent,
                  ),
                  child: Text(
                    option.value,
                    style: TextStyle(
                      color: active ? t.accent : t.textSecondary,
                      fontSize: 14,
                      height: 1.35,
                      fontWeight: active ? FontWeight.w500 : FontWeight.w400,
                    ),
                  ),
                ),
              ),
            ),
          );
        }

        return SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: ConstrainedBox(
            constraints: BoxConstraints(minWidth: constraints.maxWidth),
            child: Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: [for (final option in options.entries) choice(option)],
            ),
          ),
        );
      },
    );
  }
}

class InboxEmpty extends StatelessWidget {
  const InboxEmpty({
    super.key,
    required this.title,
    required this.body,
    this.onReset,
    this.mascot = 'assets/dingdong-rest-icon.png',
  });
  final String title;
  final String body;
  final VoidCallback? onReset;
  final String mascot;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 32, horizontal: 18),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 300),
          child: Column(
            children: [
              AnimatedSwitcher(
                duration: dingMotion(context),
                child: DingMascot(mascot, key: ValueKey(mascot), size: 92),
              ),
              const SizedBox(height: 12),
              Text(
                title,
                textAlign: TextAlign.center,
                style: TextStyle(
                  fontSize: 19,
                  fontWeight: FontWeight.w500,
                  color: t.text,
                ),
              ),
              const SizedBox(height: 7),
              Text(
                body,
                textAlign: TextAlign.center,
                style: TextStyle(
                  fontSize: 14,
                  height: 1.65,
                  color: t.textSecondary,
                ),
              ),
              if (onReset != null)
                Padding(
                  padding: const EdgeInsets.only(top: 12),
                  child: TextButton.icon(
                    onPressed: onReset,
                    icon: const Icon(Icons.restart_alt_rounded, size: 19),
                    label: Text(context.words.resetFilters),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

Future<void> showInboxSheet(
  BuildContext context, {
  required CompanionController controller,
  required String room,
  required bool Function(ComputerView computer) available,
  required String title,
  required List<Widget> children,
  String? summary,
  Widget? footer,
}) => showDingDialog<void>(
  context,
  title: title,
  summary: summary,
  children: (_) => children,
  footer: footer == null ? null : (_) => [footer],
  wrap: (content) => ListenableBuilder(
    listenable: controller,
    child: content,
    builder: (sheet, child) {
      final computer = controller.active;
      if (computer != null && computer.room == room && available(computer)) {
        return child!;
      }
      // Discard the old preview immediately, including the title and footer.
      // A notification may already be opening a different sheet above us.
      // Remove only this route, never the newest route on the navigator.
      final route = ModalRoute.of(sheet);
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (sheet.mounted && route != null && route.isActive) {
          route.navigator?.removeRoute(route);
        }
      });
      return const SizedBox.shrink();
    },
  ),
);

/// Highlight literal matches only in the already-redacted text displayed
/// by the inbox. A long preview can place the first match past line two.
class MatchText extends StatelessWidget {
  const MatchText(
    this.text, {
    super.key,
    required this.query,
    required this.style,
    required this.maxLines,
    this.excerpt = false,
  });

  final String text;
  final String query;
  final TextStyle style;
  final int? maxLines;
  final bool excerpt;

  @override
  Widget build(BuildContext context) {
    final match = literalHit(text, query);
    if (match == null) {
      return Text(
        text,
        style: style,
        maxLines: maxLines,
        overflow: maxLines == null ? null : TextOverflow.ellipsis,
      );
    }
    final t = DingTokens.of(context);
    final before = text.substring(0, match.start);
    TextSpan span(String prefix) => TextSpan(
      children: [
        TextSpan(text: prefix),
        TextSpan(
          text: text.substring(match.start, match.end),
          style: TextStyle(
            color: t.accent,
            fontWeight: FontWeight.w500,
            backgroundColor: t.accentSoft,
          ),
        ),
        TextSpan(text: text.substring(match.end)),
      ],
    );
    Widget label(String prefix) => Text.rich(
      span(prefix),
      style: style,
      maxLines: maxLines,
      overflow: maxLines == null ? null : TextOverflow.ellipsis,
    );
    if (!excerpt || maxLines == null || before.isEmpty) return label(before);
    return LayoutBuilder(
      builder: (context, bounds) {
        if (!bounds.hasBoundedWidth) return label(before);
        final painter = TextPainter(
          text: TextSpan(
            style: DefaultTextStyle.of(context).style.merge(style),
            children: [span(before)],
          ),
          textDirection: Directionality.of(context),
          textScaler: MediaQuery.textScalerOf(context),
          maxLines: maxLines,
          locale: Localizations.maybeLocaleOf(context),
          ellipsis: '…',
        )..layout(maxWidth: bounds.maxWidth);
        final visible =
            !painter.didExceedMaxLines ||
            painter
                .getBoxesForSelection(
                  TextSelection(
                    baseOffset: match.start,
                    extentOffset: match.end,
                  ),
                )
                .isNotEmpty;
        painter.dispose();
        // Preserve complete, readable titles. Only shorten the beginning if
        // the match itself would be hidden, preferably at a word boundary.
        if (visible) return label(before);
        final width = MediaQuery.textScalerOf(
          context,
        ).scale(style.fontSize ?? 14);
        final keep = (bounds.maxWidth / width * .6).floor().clamp(1, 22);
        var tail = before.characters
            .takeLast(keep)
            .toString()
            .replaceAll(RegExp(r'\s+'), ' ');
        final breakAt = tail.indexOf(' ');
        if (breakAt >= 0) tail = tail.substring(breakAt + 1);
        return label('…$tail');
      },
    );
  }
}

RoundedRectangleBorder resultShape(DingTokens t, {required bool first}) =>
    RoundedRectangleBorder(
      side: first
          ? BorderSide(color: t.accent, width: 1.5)
          : BorderSide(color: t.border),
      borderRadius: BorderRadius.circular(DingRadius.card),
    );
