import 'package:flutter/material.dart';

/// Shared color roles for Android and the desktop companion.
@immutable
class DingTokens extends ThemeExtension<DingTokens> {
  const DingTokens({
    required this.background,
    required this.surface,
    required this.surfaceSoft,
    required this.field,
    required this.border,
    required this.text,
    required this.textSecondary,
    required this.accent,
    required this.accentSoft,
    required this.coral,
    required this.success,
    required this.successSoft,
    required this.attention,
    required this.attentionSoft,
    required this.danger,
    required this.shadow,
    required this.star,
  });

  static const light = DingTokens(
    background: Color(0xFFFFFFFF),
    surface: Color(0xFFFFFFFF),
    surfaceSoft: Color(0xFFF5F8FB),
    field: Color(0xFFF1F5F9),
    border: Color(0xFFDFE7EF),
    text: Color(0xFF182433),
    textSecondary: Color(0xFF56687A),
    accent: Color(0xFF0865C6),
    accentSoft: Color(0xFFEDF6FF),
    coral: Color(0xFFAC4800),
    success: Color(0xFF10745C),
    successSoft: Color(0xFFDEF6EC),
    attention: Color(0xFFAC4800),
    attentionSoft: Color(0xFFFFF2E7),
    danger: Color(0xFFBF3043),
    shadow: Color(0x101C204F),
    star: Color(0xFFE89114),
  );

  static const dark = DingTokens(
    background: Color(0xFF101820),
    surface: Color(0xFF17232F),
    surfaceSoft: Color(0xFF202F3D),
    field: Color(0xFF243545),
    border: Color(0xFF36495C),
    text: Color(0xFFF3F8FF),
    textSecondary: Color(0xFFB0C1D2),
    accent: Color(0xFF89C4FF),
    accentSoft: Color(0xFF143958),
    coral: Color(0xFFFFB678),
    success: Color(0xFF74DBBA),
    successSoft: Color(0xFF173F39),
    attention: Color(0xFFFFB678),
    attentionSoft: Color(0xFF482F1D),
    danger: Color(0xFFFFA2AF),
    shadow: Color(0x35040715),
    star: Color(0xFFFFBE57),
  );

  final Color background;
  final Color surface;
  final Color surfaceSoft;
  final Color field;
  final Color border;
  final Color text;
  final Color textSecondary;
  final Color accent;
  final Color accentSoft;
  final Color coral;
  final Color success;
  final Color successSoft;
  final Color attention;
  final Color attentionSoft;
  final Color danger;
  final Color shadow;
  final Color star;

  bool get isDark => this == dark;
  Color get onAccent => isDark ? const Color(0xFF151731) : Colors.white;
  Color get offlineDot =>
      isDark ? const Color(0xFF929BB7) : const Color(0xFF81879E);
  Color get onlineDot =>
      isDark ? const Color(0xFF54D6AA) : const Color(0xFF169B74);
  Color get scrim => const Color(0x400E2033);

  BoxShadow get lift =>
      BoxShadow(color: shadow, blurRadius: 20, offset: const Offset(0, 5));

  static DingTokens of(BuildContext context) =>
      Theme.of(context).extension<DingTokens>()!;

  @override
  DingTokens copyWith() => this;

  @override
  DingTokens lerp(DingTokens? other, double t) =>
      t < 0.5 ? this : other ?? this;
}

abstract final class DingRadius {
  static const double button = 12;
  static const double input = 12;
  static const double card = 14;
  static const double sheet = 20;
}

Duration dingMotion(BuildContext context, [int milliseconds = 200]) =>
    MediaQuery.disableAnimationsOf(context)
    ? Duration.zero
    : Duration(milliseconds: milliseconds);

ThemeData dingTheme(Brightness brightness) {
  final t = brightness == Brightness.dark ? DingTokens.dark : DingTokens.light;
  final base = ThemeData(
    brightness: brightness,
    useMaterial3: true,
    colorScheme: ColorScheme.fromSeed(
      seedColor: t.accent,
      brightness: brightness,
      primary: t.accent,
      onPrimary: t.onAccent,
      primaryContainer: t.accentSoft,
      onPrimaryContainer: t.accent,
      surface: t.surface,
      onSurface: t.text,
      onSurfaceVariant: t.textSecondary,
      surfaceContainerHighest: t.field,
      outlineVariant: t.border,
      error: t.danger,
    ),
    scaffoldBackgroundColor: t.background,
    dividerColor: t.border,
    splashFactory: InkRipple.splashFactory,
    splashColor: t.accent.withValues(alpha: 0.10),
    highlightColor: t.accent.withValues(alpha: 0.06),
    appBarTheme: AppBarTheme(
      backgroundColor: t.background,
      foregroundColor: t.text,
      surfaceTintColor: Colors.transparent,
      elevation: 0,
      scrolledUnderElevation: 0,
      titleTextStyle: TextStyle(
        fontSize: 20,
        fontWeight: FontWeight.w500,
        color: t.text,
      ),
    ),
    bottomSheetTheme: BottomSheetThemeData(
      backgroundColor: t.surface,
      surfaceTintColor: Colors.transparent,
      modalBarrierColor: t.scrim,
      dragHandleColor: t.textSecondary.withValues(alpha: .38),
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(
          top: Radius.circular(DingRadius.sheet),
        ),
      ),
    ),
  );
  return base.copyWith(
    extensions: <ThemeExtension<dynamic>>[t],
    textTheme: base.textTheme.apply(bodyColor: t.text, displayColor: t.text),
    textSelectionTheme: TextSelectionThemeData(
      cursorColor: t.accent,
      selectionColor: t.accent.withValues(alpha: 0.25),
      selectionHandleColor: t.accent,
    ),
  );
}
