import 'dart:math' as math;

import 'package:dingdong_link_protocol/dingdong_link_protocol.dart';
import 'package:flutter/material.dart';

import '../l10n/localizations.dart';
import 'tokens.dart';
import 'widgets.dart';

class PairingProgress extends StatelessWidget {
  const PairingProgress({super.key, required this.connecting});
  final bool connecting;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    return Center(
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(22),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const DingMascot('assets/dingdong-thinking-icon.png', size: 106),
            const SizedBox(height: 18),
            Semantics(
              liveRegion: true,
              child: Text(
                connecting
                    ? context.words.connectingComputer
                    : context.words.opening,
                textAlign: TextAlign.center,
                style: TextStyle(
                  fontWeight: FontWeight.w600,
                  fontSize: 18,
                  color: t.text,
                ),
              ),
            ),
            if (!MediaQuery.disableAnimationsOf(context)) ...[
              const SizedBox(height: 18),
              SizedBox(
                width: 88,
                child: LinearProgressIndicator(
                  borderRadius: BorderRadius.circular(4),
                  backgroundColor: t.accentSoft,
                  color: t.accent,
                  minHeight: 3,
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

/// First launch and confirmation share a private, local-only illustration.
/// The payload itself never appears in the widget tree as a visible label.
class PairingScreen extends StatelessWidget {
  const PairingScreen({
    super.key,
    required this.keyboard,
    required this.link,
    required this.pairedRooms,
    required this.pairedHosts,
    required this.name,
    required this.onScan,
    required this.onPaste,
    required this.onConnect,
    required this.onLanguage,
    required this.onCancel,
  });

  final String? link;
  final Iterable<String> pairedRooms;
  final Iterable<String?> pairedHosts;
  final TextEditingController name;
  final VoidCallback onScan;
  final VoidCallback onPaste;
  final VoidCallback onConnect;
  final VoidCallback onLanguage;
  final VoidCallback onCancel;

  DevicePairingPayload? _payload() {
    if (link == null) return null;
    try {
      return DevicePairingPayload.parseInput(link!);
    } on Object {
      return null;
    }
  }

  final bool keyboard;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    final payload = _payload();
    final intro = link == null;
    final invalid = !intro && payload == null;
    final existing =
        payload != null &&
        (pairedRooms.contains(payload.room) ||
            pairedHosts.contains(payload.hostId));
    final host = payload?.hostName ?? context.words.unknownComputer;
    return PopScope(
      canPop: intro,
      onPopInvokedWithResult: (popped, _) {
        if (!popped && !intro) onCancel();
      },
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 500),
          child: LayoutBuilder(
            builder: (context, bounds) {
              final short = bounds.maxHeight < 590;
              final margin = bounds.maxWidth < 360 ? 20.0 : 26.0;
              return SingleChildScrollView(
                padding: EdgeInsets.fromLTRB(margin, 4, margin, 18),
                child: ConstrainedBox(
                  constraints: BoxConstraints(
                    minHeight: math.max(0, bounds.maxHeight - 22),
                  ),
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      if (!keyboard)
                        Row(
                          children: [
                            Expanded(
                              child: Text.rich(
                                TextSpan(
                                  text: 'DingDong',
                                  children: [
                                    TextSpan(
                                      text: '.',
                                      style: TextStyle(color: t.coral),
                                    ),
                                  ],
                                ),
                                style: TextStyle(
                                  fontWeight: FontWeight.w900,
                                  letterSpacing: -.8,
                                  fontSize: 22,
                                  color: t.text,
                                ),
                              ),
                            ),
                            if (intro)
                              TextButton.icon(
                                onPressed: onLanguage,
                                icon: const Icon(
                                  Icons.language_rounded,
                                  size: 19,
                                ),
                                label: Text(
                                  context.words.isEnglish
                                      ? context.words.shortChinese
                                      : 'EN',
                                ),
                                style: TextButton.styleFrom(
                                  foregroundColor: t.textSecondary,
                                  minimumSize: const Size(56, 48),
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 9,
                                  ),
                                ),
                              ),
                            DingAction(
                              label: intro
                                  ? context.words.help
                                  : context.words.cancel,
                              icon: intro
                                  ? Icons.help_outline_rounded
                                  : Icons.close_rounded,
                              onPressed: intro
                                  ? () => _help(context)
                                  : onCancel,
                              color: t.textSecondary,
                              size: 23,
                            ),
                          ],
                        ),
                      Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          if (!keyboard) ...[
                            const SizedBox(height: 12),
                            Center(
                              child: invalid
                                  ? const DingMascot(
                                      'assets/dingdong-thinking-icon.png',
                                      size: 116,
                                    )
                                  : _LinkArt(
                                      key: ValueKey(intro),
                                      width: math.min(
                                        bounds.maxWidth - margin * 1.3,
                                        intro
                                            ? (short ? 246 : 342)
                                            : (short ? 176 : 256),
                                      ),
                                    ),
                            ),
                            SizedBox(height: short ? 8 : 22),
                          ],
                          Text(
                            intro
                                ? context.words.intro
                                : invalid
                                ? context.words.invalidLink
                                : existing
                                ? context.words.repairTitle
                                : context.words.confirmPairing,
                            textAlign: TextAlign.center,
                            style: TextStyle(
                              fontSize: intro ? 30 : 25,
                              height: 1.32,
                              fontWeight: FontWeight.w700,
                              letterSpacing: -.65,
                              color: t.text,
                            ),
                          ),
                          const SizedBox(height: 12),
                          if (payload != null)
                            Padding(
                              padding: const EdgeInsets.only(bottom: 9),
                              child: Text(
                                host,
                                textAlign: TextAlign.center,
                                style: TextStyle(
                                  color: t.accent,
                                  fontSize: 18,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                            ),
                          Text(
                            intro
                                ? context.words.pairIntro
                                : invalid
                                ? context.words.invalidHint
                                : existing
                                ? context.words.replaceWarning
                                : context.words.connectHint,
                            textAlign: TextAlign.center,
                            style: TextStyle(
                              fontSize: 15,
                              height: 1.66,
                              color: t.textSecondary,
                            ),
                          ),
                          if (payload != null) ...[
                            SizedBox(height: short ? 16 : 28),
                            Text(
                              context.words.phoneName,
                              style: TextStyle(
                                fontWeight: FontWeight.w600,
                                fontSize: 14,
                                color: t.textSecondary,
                              ),
                            ),
                            const SizedBox(height: 8),
                            Material(
                              color: t.surface,
                              borderRadius: BorderRadius.circular(
                                DingRadius.input,
                              ),
                              child: DingTextField(
                                icon: Icons.phone_android_rounded,
                                controller: name,
                                maxLength: 32,
                                hint: context.words.androidPhone,
                              ),
                            ),
                          ],
                          const SizedBox(height: 24),
                        ],
                      ),
                      Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          if (invalid)
                            DingButton(
                              label: context.words.back,
                              expand: true,
                              onPressed: onCancel,
                            )
                          else if (intro) ...[
                            DingButton(
                              label: context.words.scanQr,
                              icon: Icons.qr_code_scanner_rounded,
                              expand: true,
                              onPressed: onScan,
                            ),
                            const SizedBox(height: 12),
                            DingButton(
                              label: context.words.pasteLink,
                              style: DingButtonStyle.quiet,
                              icon: Icons.link_rounded,
                              expand: true,
                              onPressed: onPaste,
                            ),
                          ] else
                            DialogActions(
                              children: [
                                DingButton(
                                  label: context.words.cancel,
                                  style: DingButtonStyle.quiet,
                                  expand: true,
                                  onPressed: onCancel,
                                ),
                                DingButton(
                                  label: existing
                                      ? context.words.repair
                                      : context.words.connect,
                                  style: existing
                                      ? DingButtonStyle.danger
                                      : DingButtonStyle.primary,
                                  expand: true,
                                  onPressed: onConnect,
                                ),
                              ],
                            ),
                          if (!invalid) ...[
                            SizedBox(height: short ? 18 : 26),
                            Row(
                              mainAxisAlignment: MainAxisAlignment.center,
                              children: [
                                Icon(
                                  Icons.lock_outline_rounded,
                                  size: 15,
                                  color: t.textSecondary,
                                ),
                                const SizedBox(width: 5),
                                Flexible(
                                  child: Text(
                                    context.words.trust,
                                    style: TextStyle(
                                      color: t.textSecondary,
                                      fontSize: 12,
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ],
                        ],
                      ),
                    ],
                  ),
                ),
              );
            },
          ),
        ),
      ),
    );
  }

  void _help(BuildContext context) {
    final t = DingTokens.of(context);
    final instructions = [
      context.words.stepOpen,
      context.words.stepShow,
      context.words.stepScan,
    ];
    showDingDialog<void>(
      context,
      title: context.words.helpTitle,
      children: (_) => [
        for (final (i, step) in instructions.indexed)
          Padding(
            padding: const EdgeInsets.only(bottom: 18),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                CircleAvatar(
                  radius: 14,
                  backgroundColor: t.accentSoft,
                  foregroundColor: t.accent,
                  child: Text(
                    '${i + 1}',
                    style: const TextStyle(
                      fontSize: 14,
                      fontWeight: FontWeight.bold,
                    ),
                  ),
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Text(
                    step,
                    style: TextStyle(fontSize: 15, height: 1.65, color: t.text),
                  ),
                ),
              ],
            ),
          ),
        Text(
          context.words.helpFallback,
          style: TextStyle(color: t.textSecondary, fontSize: 14, height: 1.6),
        ),
      ],
      footer: (context) => [
        DialogActions(
          children: [
            DingButton(
              label: context.words.pasteShort,
              expand: true,
              style: DingButtonStyle.quiet,
              onPressed: () {
                Navigator.pop(context);
                onPaste();
              },
            ),
            DingButton(
              label: context.words.scanToPair,
              expand: true,
              onPressed: () {
                Navigator.pop(context);
                onScan();
              },
            ),
          ],
        ),
      ],
    );
  }
}

/// Vector devices use the same 320 × 216 canvas at every device density.
/// A brief arrival animation also works when motion is disabled.
class _LinkArt extends StatelessWidget {
  const _LinkArt({super.key, required this.width});
  final double width;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    return ExcludeSemantics(
      child: SizedBox(
        width: width,
        height: width * 216 / 320,
        child: FittedBox(
          child: SizedBox(
            width: 320,
            height: 216,
            child: Stack(
              children: [
                Positioned.fill(
                  child: CustomPaint(painter: _Devices(t.isDark)),
                ),
                Positioned(
                  left: 69,
                  top: 51,
                  child: TweenAnimationBuilder<double>(
                    duration: dingMotion(context, 680),
                    tween: Tween(begin: 0, end: 1),
                    curve: Curves.easeOutBack,
                    builder: (_, v, child) => Transform.translate(
                      offset: Offset(0, 9 * (1 - v)),
                      child: child,
                    ),
                    child: const DingMascot(
                      'assets/dingdong-mobile-alert-icon-2.png',
                      size: 126,
                      backdrop: false,
                    ),
                  ),
                ),
                Positioned(
                  left: 217,
                  top: 94,
                  child: Transform.rotate(
                    angle: .118,
                    child: Container(
                      width: 66,
                      height: 113,
                      decoration: BoxDecoration(
                        color: const Color(0xFFF7F8FF),
                        border: Border.all(
                          width: 4,
                          color: const Color(0xFF484BBA),
                        ),
                        borderRadius: BorderRadius.circular(15),
                        boxShadow: const [
                          BoxShadow(
                            color: Color(0x3342449B),
                            blurRadius: 13,
                            offset: Offset(-2, 6),
                          ),
                        ],
                      ),
                      child: Column(
                        children: [
                          const SizedBox(height: 5),
                          Container(
                            height: 4,
                            width: 17,
                            decoration: BoxDecoration(
                              color: const Color(0xFF45468F),
                              borderRadius: BorderRadius.circular(6),
                            ),
                          ),
                          const SizedBox(height: 19),
                          const Icon(
                            Icons.notifications_active_rounded,
                            size: 28,
                            color: Color(0xFF5254D9),
                          ),
                          const SizedBox(height: 9),
                          for (final w in [34.0, 22.0])
                            Container(
                              height: 4,
                              width: w,
                              margin: const EdgeInsets.only(top: 4),
                              decoration: BoxDecoration(
                                color: const Color(0xFFC3C6FB),
                                borderRadius: BorderRadius.circular(5),
                              ),
                            ),
                        ],
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _Devices extends CustomPainter {
  const _Devices(this.dark);
  final bool dark;

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint();
    void box(Rect rect, double radius, Color color) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(rect, Radius.circular(radius)),
        paint..color = color,
      );
    }

    void star(double x, double y, double r, Color color) {
      canvas.drawPath(
        Path()
          ..moveTo(x, y - r)
          ..quadraticBezierTo(x + r * .16, y - r * .16, x + r, y)
          ..quadraticBezierTo(x + r * .16, y + r * .16, x, y + r)
          ..quadraticBezierTo(x - r * .16, y + r * .16, x - r, y)
          ..quadraticBezierTo(x - r * .16, y - r * .16, x, y - r),
        paint..color = color,
      );
    }

    final haze = dark ? const Color(0xFF292B54) : const Color(0xFFE7E8FF);
    canvas.drawCircle(const Offset(166, 112), 104, paint..color = haze);
    canvas.save();
    canvas.translate(162, 111);
    canvas.rotate(-.31);
    canvas.drawOval(
      Rect.fromCenter(center: Offset.zero, width: 305, height: 130),
      Paint()
        ..color = dark ? const Color(0xFF6266A0) : const Color(0xFFC3C6FE)
        ..strokeWidth = 1.6
        ..style = PaintingStyle.stroke,
    );
    canvas.restore();
    canvas.drawOval(
      const Rect.fromLTWH(12, 184, 279, 19),
      paint..color = dark ? const Color(0xFF080A14) : const Color(0xFFDADCF6),
    );
    const frame = Rect.fromLTWH(32, 48, 206, 137);
    box(frame, 15, const Color(0xFF6266D8));
    const glass = Rect.fromLTWH(39, 55, 192, 121);
    box(glass, 9, const Color(0xFFF5F7FF));
    box(const Rect.fromLTWH(16, 178, 237, 14), 7, const Color(0xFF4549AF));
    box(const Rect.fromLTWH(14, 176, 241, 10), 6, const Color(0xFFA8AEFA));
    box(const Rect.fromLTWH(108, 176, 54, 5), 2.5, const Color(0xFF6D71D9));
    star(59, 26, 13, const Color(0xFFFF805E));
    star(248, 38, 15, const Color(0xFF9597FB));
    star(293, 91, 8, const Color(0xFFFF805E));
    canvas.drawCircle(
      const Offset(191, 18),
      5,
      paint..color = const Color(0xFF9195F6),
    );
    canvas.drawCircle(
      const Offset(18, 140),
      5,
      paint..color = const Color(0xFFFF866F),
    );
  }

  @override
  bool shouldRepaint(_Devices oldDelegate) => oldDelegate.dark != dark;
}
