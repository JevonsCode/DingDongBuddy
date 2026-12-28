import 'package:flutter/material.dart';

import '../l10n/localizations.dart';
import 'tokens.dart';

enum DingButtonStyle { primary, quiet, danger }

class DingButton extends StatelessWidget {
  const DingButton({
    super.key,
    required this.label,
    required this.onPressed,
    this.style = DingButtonStyle.primary,
    this.icon,
    this.expand = false,
  });

  final String label;
  final VoidCallback? onPressed;
  final DingButtonStyle style;
  final IconData? icon;
  final bool expand;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    final (background, foreground) = switch (style) {
      DingButtonStyle.primary => (t.accent, t.onAccent),
      DingButtonStyle.danger => (t.danger, t.onAccent),
      DingButtonStyle.quiet => (t.field, t.text),
    };
    return FilledButton(
      style: FilledButton.styleFrom(
        foregroundColor: foreground,
        backgroundColor: background,
        minimumSize: Size(expand ? double.infinity : 48, 54),
        padding: const EdgeInsets.symmetric(horizontal: 15, vertical: 10),
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(DingRadius.button),
        ),
        textStyle: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
      ),
      onPressed: onPressed,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          if (icon != null) ...[Icon(icon, size: 21), const SizedBox(width: 9)],
          Flexible(child: Text(label, textAlign: TextAlign.center)),
        ],
      ),
    );
  }
}

/// A full-size touch target with a smaller circular surface.
class DingAction extends StatelessWidget {
  const DingAction({
    super.key,
    required this.label,
    required this.icon,
    required this.onPressed,
    this.color,
    this.fill,
    this.size = 21,
  });

  final String label;
  final IconData icon;
  final VoidCallback? onPressed;
  final Color? color;
  final Color? fill;
  final double size;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    return IconButton(
      tooltip: label,
      onPressed: onPressed,
      style: IconButton.styleFrom(
        backgroundColor: fill,
        foregroundColor: color ?? t.text,
        minimumSize: const Size.square(40),
        tapTargetSize: MaterialTapTargetSize.padded,
      ),
      icon: Icon(icon, size: size),
    );
  }
}

class DingTextField extends StatelessWidget {
  const DingTextField({
    super.key,
    required this.controller,
    this.hint,
    this.maxLength,
    this.keyboardType,
    this.autofocus = false,
    this.private = false,
    this.icon,
    this.suffix,
    this.onChanged,
  });

  final TextEditingController controller;
  final String? hint;
  final int? maxLength;
  final TextInputType? keyboardType;
  final bool autofocus;
  final bool private;
  final IconData? icon;
  final Widget? suffix;
  final ValueChanged<String>? onChanged;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    OutlineInputBorder border(Color color) => OutlineInputBorder(
      borderRadius: BorderRadius.circular(DingRadius.input),
      borderSide: BorderSide(color: color, width: 1.5),
    );
    return TextField(
      controller: controller,
      autofocus: autofocus,
      onChanged: onChanged,
      keyboardType: keyboardType,
      obscureText: private,
      autocorrect: false,
      enableSuggestions: false,
      enableIMEPersonalizedLearning: false,
      maxLength: maxLength,
      style: TextStyle(fontSize: 15, color: t.text),
      decoration: InputDecoration(
        counterText: '',
        hintText: hint,
        hintStyle: TextStyle(color: t.textSecondary),
        filled: true,
        fillColor: t.surfaceSoft,
        contentPadding: const EdgeInsets.symmetric(
          horizontal: 15,
          vertical: 16,
        ),
        prefixIcon: icon == null ? null : Icon(icon, size: 21),
        suffixIcon: suffix,
        enabledBorder: border(Colors.transparent),
        focusedBorder: border(t.accent),
      ),
    );
  }
}

/// Shared, keyboard-aware sheet. Use a single scroll region for short
/// landscape windows where pinning actions could hide the input.
Future<T?> showDingDialog<T>(
  BuildContext context, {
  String? eyebrow,
  required String title,
  String? summary,
  required List<Widget> Function(BuildContext context) children,
  List<Widget> Function(BuildContext context)? footer,
  Widget Function(Widget content)? wrap,
}) {
  FocusScope.of(context).unfocus();
  return showModalBottomSheet<T>(
    context: context,
    useSafeArea: true,
    isScrollControlled: true,
    requestFocus: true,
    constraints: const BoxConstraints(maxWidth: 580),
    builder: (sheet) {
      final t = DingTokens.of(sheet);
      final insets = MediaQuery.viewInsetsOf(sheet);
      final heading = Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Center(
            child: Container(
              margin: const EdgeInsets.only(top: 10, bottom: 10),
              height: 4,
              width: 36,
              decoration: BoxDecoration(
                color: t.textSecondary.withValues(alpha: .30),
                borderRadius: BorderRadius.circular(4),
              ),
            ),
          ),
          Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    if (eyebrow != null)
                      Text(
                        eyebrow,
                        style: TextStyle(
                          color: t.accent,
                          fontSize: 13,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    Semantics(
                      header: true,
                      child: Text(
                        title,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 18,
                          height: 1.38,
                          letterSpacing: -.4,
                          fontWeight: FontWeight.w500,
                          color: t.text,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 8),
              DingAction(
                label: context.words.close,
                icon: Icons.close_rounded,
                fill: t.field,
                color: t.textSecondary,
                onPressed: () => Navigator.pop(sheet),
              ),
            ],
          ),
          if (summary != null)
            Padding(
              padding: const EdgeInsets.only(top: 4),
              child: Text(
                summary,
                style: TextStyle(
                  fontSize: 13,
                  height: 1.55,
                  color: t.textSecondary,
                ),
              ),
            ),
          const SizedBox(height: 12),
        ],
      );
      final content = Padding(
        padding: EdgeInsets.only(bottom: insets.bottom),
        child: SafeArea(
          top: false,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(20, 0, 20, 14),
            child: LayoutBuilder(
              builder: (context, bounds) {
                final compact =
                    bounds.maxHeight < 390 ||
                    MediaQuery.textScalerOf(context).scale(14) > 20;
                final actions = footer?.call(context) ?? const <Widget>[];
                final body = SingleChildScrollView(
                  padding: const EdgeInsets.only(bottom: 6),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      if (compact) heading,
                      // Compact sheets move the title and actions into the
                      // scroller. Keep stateful body elements mounted across
                      // that reordering, including a loaded clipboard body.
                      Column(
                        key: const ValueKey('sheet-content'),
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        mainAxisSize: MainAxisSize.min,
                        children: children(context),
                      ),
                      if (compact) ...actions,
                    ],
                  ),
                );
                return ConstrainedBox(
                  constraints: BoxConstraints(
                    maxHeight: bounds.maxHeight * .96,
                  ),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      if (!compact) heading,
                      Flexible(
                        key: const ValueKey('sheet-scroll'),
                        child: body,
                      ),
                      if (!compact) ...actions,
                    ],
                  ),
                );
              },
            ),
          ),
        ),
      );
      return wrap?.call(content) ?? content;
    },
  );
}

class DialogActions extends StatelessWidget {
  const DialogActions({super.key, required this.children});
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final wrap =
        MediaQuery.textScalerOf(context).scale(16) > 22 ||
        MediaQuery.sizeOf(context).width < 310;
    return Padding(
      padding: const EdgeInsets.only(top: 16),
      child: wrap
          ? Column(spacing: 8, children: children)
          : Row(
              spacing: 10,
              children: [for (final child in children) Expanded(child: child)],
            ),
    );
  }
}

void showDingToast(BuildContext context, String text) {
  final messenger = ScaffoldMessenger.of(context);
  messenger.clearSnackBars();
  messenger.showSnackBar(
    SnackBar(
      duration: const Duration(milliseconds: 2400),
      behavior: SnackBarBehavior.floating,
      backgroundColor: DingTokens.of(context).text,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(18)),
      margin: EdgeInsets.fromLTRB(
        18,
        0,
        18,
        MediaQuery.sizeOf(context).height < 480 ? 8 : 88,
      ),
      content: Text(
        text,
        style: TextStyle(
          fontSize: 14,
          fontWeight: FontWeight.w500,
          color: DingTokens.of(context).background,
        ),
      ),
    ),
  );
}

/// The dark silhouette needs a light ground in dark mode.
class DingMascot extends StatelessWidget {
  const DingMascot(
    this.asset, {
    super.key,
    required this.size,
    this.backdrop = true,
  });
  final String asset;
  final double size;
  final bool backdrop;

  @override
  Widget build(BuildContext context) {
    final fill = backdrop && DingTokens.of(context).isDark;
    return Container(
      width: size,
      height: size,
      decoration: fill
          ? const BoxDecoration(
              shape: BoxShape.circle,
              color: Color(0xFFE5E8FF),
            )
          : null,
      child: Image.asset(
        asset,
        cacheWidth: (size * MediaQuery.devicePixelRatioOf(context)).ceil(),
        gaplessPlayback: true,
        excludeFromSemantics: true,
        filterQuality: FilterQuality.medium,
      ),
    );
  }
}

/// Status dot for a computer, or a small spinner while it reconnects on its
/// own. Both sit in the same fixed square, so swapping never shifts layout.
class ConnectionIndicator extends StatelessWidget {
  const ConnectionIndicator({
    super.key,
    required this.connected,
    required this.reconnecting,
  });

  final bool connected;
  final bool reconnecting;

  @override
  Widget build(BuildContext context) {
    final DingTokens t = DingTokens.of(context);
    return SizedBox.square(
      dimension: 10,
      child: reconnecting && !connected
          ? CircularProgressIndicator(
              key: const ValueKey<String>('reconnect-spinner'),
              strokeWidth: 1.6,
              color: t.accent,
              backgroundColor: t.accent.withValues(alpha: 0.18),
            )
          : Center(
              child: Container(
                width: 7,
                height: 7,
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color: connected ? t.onlineDot : t.offlineDot,
                ),
              ),
            ),
    );
  }
}
