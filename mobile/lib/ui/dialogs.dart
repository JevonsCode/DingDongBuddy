import 'package:dingdong_link_protocol/dingdong_link_protocol.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../l10n/localizations.dart';
import 'companion_controller.dart';
import 'tokens.dart';
import 'widgets.dart';

/// An explicit tap authorizes the clipboard read. Avoid showing the pairing
/// secret in the field, screenshots or validation messages.
Future<String?> showPasteLinkDialog(BuildContext context) async {
  String initial = '';
  try {
    final clip = await Clipboard.getData(Clipboard.kTextPlain);
    if (clip?.text?.contains('#pair=') == true) initial = clip!.text!.trim();
  } on PlatformException {
    // The system can refuse a paste. Manual input is still possible.
  }
  if (!context.mounted) return null;
  return showDingDialog<String>(
    context,
    title: context.words.pasteLink,
    summary: context.words.pasteHint,
    children: (_) => [_LinkForm(initial: initial)],
  );
}

class _LinkForm extends StatefulWidget {
  const _LinkForm({required this.initial});
  final String initial;

  @override
  State<_LinkForm> createState() => _LinkFormState();
}

class _LinkFormState extends State<_LinkForm> {
  late final input = TextEditingController(text: widget.initial);
  String? error;

  @override
  void dispose() {
    input.dispose();
    super.dispose();
  }

  void _submit() {
    final text = input.text.trim();
    try {
      DevicePairingPayload.parseInput(text);
      Navigator.pop(context, text);
    } on Object {
      setState(() => error = context.words.invalidField);
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const SizedBox(height: 8),
        DingTextField(
          controller: input,
          private: true,
          hint: context.words.pairingLink,
          icon: Icons.link_rounded,
          autofocus: widget.initial.isEmpty,
          keyboardType: TextInputType.url,
          onChanged: (_) => setState(() => error = null),
          suffix: input.text.isEmpty
              ? null
              : DingAction(
                  label: context.words.clearLink,
                  icon: Icons.cancel_rounded,
                  color: t.textSecondary,
                  onPressed: () => setState(() {
                    input.clear();
                    error = null;
                  }),
                ),
        ),
        if (error != null)
          Padding(
            padding: const EdgeInsets.only(top: 8),
            child: Text(
              error!,
              style: TextStyle(fontSize: 13, color: t.danger),
            ),
          ),
        DialogActions(
          children: [
            DingButton(
              label: context.words.cancel,
              style: DingButtonStyle.quiet,
              expand: true,
              onPressed: () => Navigator.pop(context),
            ),
            DingButton(
              label: context.words.confirm,
              expand: true,
              onPressed: input.text.trim().isEmpty ? null : _submit,
            ),
          ],
        ),
      ],
    );
  }
}

String connectionLabel(BuildContext context, ComputerView computer) =>
    computer.connected
    ? context.words.online
    : computer.replaced
    ? context.words.movedConnection
    : computer.manualDisconnect
    ? context.words.disconnected
    : computer.waitingForComputer
    ? context.words.waitingForHost
    : context.words.connecting;

Future<void> showDeviceSwitcher(
  BuildContext context,
  CompanionController controller, {
  required VoidCallback onPaste,
  required VoidCallback onScan,
}) => showDingDialog<void>(
  context,
  title: context.words.switchDevice,
  summary: context.words.deviceIsolation,
  children: (sheet) => [
    ListenableBuilder(
      listenable: controller,
      builder: (_, _) => Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          for (final computer in controller.computers)
            _SwitcherItem(
              computer: computer,
              active: computer.room == controller.active?.room,
              onTap: () {
                controller.select(computer.room);
                Navigator.pop(sheet);
              },
            ),
        ],
      ),
    ),
    const SizedBox(height: 10),
    Row(
      children: [
        Icon(
          Icons.lock_outline_rounded,
          size: 16,
          color: DingTokens.of(sheet).textSecondary,
        ),
        const SizedBox(width: 7),
        Expanded(
          child: Text(
            context.words.connectionPrivacy,
            style: TextStyle(
              fontSize: 13,
              height: 1.55,
              color: DingTokens.of(sheet).textSecondary,
            ),
          ),
        ),
      ],
    ),
  ],
  footer: (context) => [
    DialogActions(
      children: [
        DingButton(
          label: context.words.pasteShort,
          style: DingButtonStyle.quiet,
          expand: true,
          onPressed: () {
            Navigator.pop(context);
            onPaste();
          },
        ),
        DingButton(
          label: context.words.scanToAdd,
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

class _SwitcherItem extends StatelessWidget {
  const _SwitcherItem({
    required this.computer,
    required this.active,
    required this.onTap,
  });
  final ComputerView computer;
  final bool active;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    return Padding(
      padding: const EdgeInsets.only(top: 6),
      child: Semantics(
        selected: active,
        button: true,
        child: Material(
          color: active ? t.accentSoft : t.surfaceSoft,
          borderRadius: BorderRadius.circular(19),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: onTap,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 15),
              child: Row(
                children: [
                  Icon(
                    Icons.computer_rounded,
                    color: active ? t.accent : t.textSecondary,
                    size: 25,
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          computer.displayName,
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontSize: 15,
                            fontWeight: FontWeight.w600,
                            color: t.text,
                          ),
                        ),
                        const SizedBox(height: 5),
                        Row(
                          children: [
                            ConnectionIndicator(
                              connected: computer.connected,
                              reconnecting: computer.reconnecting,
                            ),
                            const SizedBox(width: 5),
                            Expanded(
                              child: Text(
                                [
                                  connectionLabel(context, computer),
                                  if (computer.unseenCount > 0)
                                    context.words.unreadCount(
                                      computer.unseenCount,
                                    ),
                                ].join('  ·  '),
                                style: TextStyle(
                                  fontSize: 12,
                                  color: t.textSecondary,
                                ),
                              ),
                            ),
                          ],
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(width: 6),
                  if (active) Icon(Icons.check_circle_rounded, color: t.accent),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

Future<bool> confirmDelete(BuildContext context, String hostName) async {
  final bool? result = await showDingDialog<bool>(
    context,
    eyebrow: context.words.settings,
    title: context.words.removeTitle,
    children: (BuildContext context) {
      final DingTokens t = DingTokens.of(context);
      return <Widget>[
        const SizedBox(height: 14),
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Icon(Icons.delete_outline_rounded, color: t.danger, size: 27),
            const SizedBox(width: 12),
            Expanded(
              child: Text(
                context.words.removeWarning(hostName),
                style: TextStyle(fontSize: 15, height: 1.55, color: t.text),
              ),
            ),
          ],
        ),
        DialogActions(
          children: <Widget>[
            DingButton(
              label: context.words.cancel,
              style: DingButtonStyle.quiet,
              expand: true,
              onPressed: () => Navigator.of(context).pop(false),
            ),
            DingButton(
              label: context.words.remove,
              style: DingButtonStyle.danger,
              expand: true,
              onPressed: () => Navigator.of(context).pop(true),
            ),
          ],
        ),
      ];
    },
  );
  return result == true;
}

/// Background-running checklist (HyperOS autostart and battery policy).
Future<void> showBackgroundHelp(
  BuildContext context,
  CompanionController controller,
) {
  return showDingDialog<void>(
    context,
    eyebrow: context.words.background,
    title: context.words.reduceDelay,
    children: (BuildContext context) {
      final DingTokens t = DingTokens.of(context);
      Widget step(String number, String text) => Padding(
        padding: const EdgeInsets.only(top: 12),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Text(
              '$number.',
              style: TextStyle(
                fontSize: 15,
                fontWeight: FontWeight.w700,
                color: t.accent,
              ),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: Text(
                text,
                style: TextStyle(fontSize: 15, height: 1.55, color: t.text),
              ),
            ),
          ],
        ),
      );
      return <Widget>[
        step('1', context.words.batteryStep),
        if (controller.isXiaomi) ...<Widget>[
          step('2', context.words.autoStartStep),
          step('3', context.words.powerStep),
        ],
        DialogActions(
          children: <Widget>[
            DingButton(
              label: context.words.battery,
              style: DingButtonStyle.quiet,
              expand: true,
              onPressed: () => CompanionController.native.invokeMethod<bool>(
                'requestBatteryExemption',
              ),
            ),
            if (controller.isXiaomi)
              DingButton(
                label: context.words.start,
                expand: true,
                onPressed: () => CompanionController.native.invokeMethod<bool>(
                  'openAutostart',
                ),
              )
            else
              DingButton(
                label: context.words.appInfo,
                expand: true,
                onPressed: () => CompanionController.native.invokeMethod<bool>(
                  'openAppDetails',
                ),
              ),
          ],
        ),
        if (controller.isXiaomi)
          Padding(
            padding: const EdgeInsets.only(top: 8),
            child: DingButton(
              label: context.words.power,
              style: DingButtonStyle.quiet,
              expand: true,
              onPressed: () => CompanionController.native.invokeMethod<bool>(
                'openAppDetails',
              ),
            ),
          ),
      ];
    },
  );
}

/// One line answering "will reminders reach this phone right now?".
String connectionStatus(
  BuildContext context,
  ComputerView computer,
  CompanionController controller,
) {
  String clock(DateTime value) =>
      '${value.hour.toString().padLeft(2, '0')}:${value.minute.toString().padLeft(2, '0')}';
  final List<String> parts = <String>[
    if (computer.connected)
      context.words.connected
    else if (computer.manualDisconnect)
      context.words.manualDisconnect
    else if (computer.replaced)
      context.words.otherDevice
    else if (computer.waitingForComputer)
      context.words.waitingForHost
    else
      context.words.reconnecting,
    if (computer.lastMessageAt case final DateTime at)
      context.words.lastReceived(clock(at)),
    if (computer.connected && computer.lastReminderAt != null)
      if (computer.lastReminderDelay case final Duration delay)
        delay < const Duration(seconds: 1)
            ? context.words.immediate
            : delay >= const Duration(minutes: 1)
            ? context.words.lastDelayed((delay.inMilliseconds / 60000).round())
            : context.words.lastQuick((delay.inMilliseconds / 1000).round()),
    if (!controller.serviceRunning) context.words.serviceStopped,
  ];
  return parts.join(' · ');
}

Future<void> showRemarkDialog(
  BuildContext context,
  CompanionController controller,
  ComputerView computer,
) => showDingDialog<void>(
  context,
  title: context.words.nickname,
  summary: context.words.nicknameHint(computer.hostName),
  children: (_) => [_RemarkForm(controller: controller, computer: computer)],
);

class _RemarkForm extends StatefulWidget {
  const _RemarkForm({required this.controller, required this.computer});
  final CompanionController controller;
  final ComputerView computer;

  @override
  State<_RemarkForm> createState() => _RemarkFormState();
}

class _RemarkFormState extends State<_RemarkForm> {
  late final input = TextEditingController(text: widget.computer.remark);

  @override
  void dispose() {
    input.dispose();
    super.dispose();
  }

  void _save(String value) {
    widget.controller.send({
      'cmd': 'remark',
      'room': widget.computer.room,
      'remark': value,
    });
    Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) => Column(
    children: [
      const SizedBox(height: 8),
      DingTextField(
        controller: input,
        hint: context.words.exampleNickname,
        maxLength: 40,
        autofocus: true,
        icon: Icons.computer_rounded,
      ),
      DialogActions(
        children: [
          DingButton(
            label: context.words.clear,
            style: DingButtonStyle.quiet,
            expand: true,
            onPressed: () => _save(''),
          ),
          DingButton(
            label: context.words.save,
            expand: true,
            onPressed: () => _save(input.text),
          ),
        ],
      ),
    ],
  );
}
