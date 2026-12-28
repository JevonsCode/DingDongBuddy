import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../l10n/localizations.dart';
import 'companion_controller.dart';
import 'dialogs.dart';
import 'language_picker.dart';
import 'tokens.dart';
import 'widgets.dart';

Future<void> showSettingsDialog(
  BuildContext context,
  CompanionController controller,
  ComputerView initial,
) => Navigator.of(context).push<void>(
  MaterialPageRoute(
    builder: (context) =>
        SettingsScreen(controller: controller, room: initial.room),
  ),
);

/// Keep the target room fixed even if a notification changes the active
/// computer underneath the settings route.
class SettingsScreen extends StatefulWidget {
  const SettingsScreen({
    super.key,
    required this.controller,
    required this.room,
  });
  final CompanionController controller;
  final String room;

  @override
  State<SettingsScreen> createState() => _SettingsScreenState();
}

class _SettingsScreenState extends State<SettingsScreen> {
  CompanionController get controller => widget.controller;
  late final _version = CompanionController.native.invokeMethod<String>(
    'appVersion',
  );

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    return Scaffold(
      appBar: AppBar(
        title: Text(context.words.settings),
        centerTitle: true,
        leading: BackButton(onPressed: () => Navigator.pop(context)),
        actions: [
          DingAction(
            label: context.words.language,
            icon: Icons.language_rounded,
            onPressed: () => showLanguagePicker(context, controller),
          ),
          const SizedBox(width: 6),
        ],
      ),
      body: SafeArea(
        top: false,
        child: Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 620),
            child: ListenableBuilder(
              listenable: controller,
              builder: (context, _) {
                final computer = controller.computers
                    .where((e) => e.room == widget.room)
                    .firstOrNull;
                if (computer == null) {
                  return Center(child: Text(context.words.removed));
                }
                final ringing =
                    controller.alertsEnabled && controller.notificationsGranted;
                final reconnect = computer.needsUserToReconnect;
                return ListView(
                  padding: const EdgeInsets.fromLTRB(16, 10, 16, 32),
                  children: [
                    Row(
                      children: [
                        Container(
                          width: 54,
                          height: 54,
                          alignment: Alignment.center,
                          decoration: BoxDecoration(
                            color: t.accentSoft,
                            borderRadius: BorderRadius.circular(18),
                          ),
                          child: Icon(
                            Icons.computer_rounded,
                            size: 28,
                            color: t.accent,
                          ),
                        ),
                        const SizedBox(width: 13),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                computer.displayName,
                                style: TextStyle(
                                  fontSize: 18,
                                  fontWeight: FontWeight.w700,
                                  color: t.text,
                                  height: 1.35,
                                ),
                              ),
                              const SizedBox(height: 4),
                              Text(
                                connectionStatus(context, computer, controller),
                                style: TextStyle(
                                  fontSize: 12,
                                  color: t.textSecondary,
                                  height: 1.55,
                                ),
                              ),
                            ],
                          ),
                        ),
                      ],
                    ),
                    _Group(
                      title: context.words.thisComputer,
                      children: [
                        _Setting(
                          icon: Icons.edit_outlined,
                          title: context.words.nickname,
                          subtitle: computer.remark.isEmpty
                              ? context.words.useHostName
                              : computer.remark,
                          onTap: () =>
                              showRemarkDialog(context, controller, computer),
                        ),
                        _Setting(
                          icon: Icons.notifications_none_rounded,
                          title: context.words.hostAlerts,
                          subtitle: computer.computerClipboardOnly
                              ? context.words.hostClipboardOnly
                              : null,
                          value: computer.agentNotificationsEnabled,
                          onChanged: (value) => _computerSetting(
                            'agentNotificationsEnabled',
                            value,
                          ),
                        ),
                        _Setting(
                          icon: Icons.vibration_rounded,
                          title: context.words.vibrate,
                          subtitle: context.words.systemVibration,
                          value: computer.vibrationEnabled,
                          onChanged: (value) =>
                              _computerSetting('vibrationEnabled', value),
                        ),
                        _Setting(
                          icon: reconnect
                              ? Icons.link_rounded
                              : Icons.link_off_rounded,
                          title: reconnect
                              ? context.words.reconnect
                              : context.words.disconnect,
                          onTap: () => controller.send({
                            'cmd': reconnect ? 'reconnect' : 'disconnect',
                            'room': widget.room,
                          }),
                        ),
                      ],
                    ),
                    _Group(
                      title: context.words.phoneWide,
                      children: [
                        _Setting(
                          icon: Icons.notifications_active_outlined,
                          title: context.words.notifications,
                          value: ringing,
                          subtitle: !controller.alertsEnabled
                              ? context.words.stillSyncs
                              : !controller.notificationsGranted
                              ? context.words.grantAccess
                              : null,
                          onChanged: (value) async {
                            if (value && !controller.notificationsGranted) {
                              await controller.enableNotifications();
                              if (!mounted ||
                                  !controller.notificationsGranted) {
                                return;
                              }
                            }
                            if (controller.alertsEnabled != value) {
                              _alert('enabled', value);
                            }
                          },
                        ),
                        _kindSetting(
                          computer: computer,
                          ringing: ringing,
                          icon: Icons.task_alt_rounded,
                          title: context.words.onCompletion,
                          kind: 'completion',
                          enabled: controller.completionAlertsEnabled,
                          channel: controller.completionChannel,
                        ),
                        _kindSetting(
                          computer: computer,
                          ringing: ringing,
                          icon: Icons.chat_bubble_outline_rounded,
                          title: context.words.onAttention,
                          kind: 'attention',
                          enabled: controller.attentionAlertsEnabled,
                          channel: controller.attentionChannel,
                        ),
                      ],
                    ),
                    _Group(
                      title: context.words.systemTest,
                      children: [
                        _Setting(
                          icon: Icons.music_note_outlined,
                          title: context.words.sound,
                          subtitle: context.words.soundHint,
                          onTap: () => _nativeSettings(context),
                        ),
                        _Setting(
                          icon: Icons.battery_saver_outlined,
                          title: context.words.background,
                          subtitle: controller.batteryUnrestricted
                              ? controller.isXiaomi
                                    ? context.words.allowAutostart
                                    : context.words.canRun
                              : context.words.mayDelay,
                          onTap: () => showBackgroundHelp(context, controller),
                        ),
                        _Setting(
                          icon: Icons.campaign_outlined,
                          title: context.words.test,
                          subtitle: controller.notificationsGranted
                              ? context.words.testHint
                              : context.words.testPermission,
                          onTap: controller.notificationsGranted
                              ? () => _testAlerts(context)
                              : controller.enableNotifications,
                        ),
                      ],
                    ),
                    const SizedBox(height: 22),
                    TextButton.icon(
                      style: TextButton.styleFrom(
                        foregroundColor: t.danger,
                        minimumSize: const Size.fromHeight(50),
                      ),
                      icon: const Icon(Icons.delete_outline_rounded, size: 20),
                      label: Text(context.words.remove),
                      onPressed: () async {
                        if (!await confirmDelete(context, computer.label) ||
                            !context.mounted) {
                          return;
                        }
                        controller.send({'cmd': 'remove', 'room': widget.room});
                        Navigator.pop(context);
                      },
                    ),
                    const SizedBox(height: 10),
                    FutureBuilder<String?>(
                      future: _version,
                      builder: (context, snapshot) => Text(
                        ['DingDong Android', ?snapshot.data].join('  ·  '),
                        textAlign: TextAlign.center,
                        style: TextStyle(fontSize: 12, color: t.textSecondary),
                      ),
                    ),
                  ],
                );
              },
            ),
          ),
        ),
      ),
    );
  }

  void _alert(String key, bool value) =>
      controller.send({'cmd': 'alerts', key: value});

  void _computerSetting(String key, bool value) =>
      controller.send({'cmd': 'settings', 'room': widget.room, key: value});

  Widget _kindSetting({
    required ComputerView computer,
    required bool ringing,
    required IconData icon,
    required String title,
    required String kind,
    required bool enabled,
    required ChannelState channel,
  }) {
    if (ringing && channel.blocked) {
      return _Setting(
        icon: icon,
        title: title,
        subtitle: context.words.blocked,
        onTap: () => _nativeSettings(context, kind: kind),
      );
    }
    return _Setting(
      icon: icon,
      title: title,
      subtitle: _kindStatus(computer, kind, enabled, channel),
      value: enabled,
      onChanged: ringing ? (value) => _alert(kind, value) : null,
    );
  }

  String _kindStatus(
    ComputerView computer,
    String kind,
    bool enabled,
    ChannelState channel,
  ) {
    if (!controller.alertsEnabled) return context.words.off;
    if (!controller.notificationsGranted) return context.words.denied;
    if (!enabled) return context.words.muted;
    if (!computer.agentNotificationsEnabled) return context.words.mutedComputer;
    if (computer.computerClipboardOnly) {
      return context.words.onlyHost(computer.label);
    }
    if (computer.computerSends(kind) == false) {
      return context.words.noHostAlerts(computer.label);
    }
    if (!channel.known) return context.words.channelUnknown;
    return channel.sound ? context.words.ring : context.words.silent;
  }

  Future<void> _nativeSettings(BuildContext context, {String? kind}) async {
    if (kind != null) {
      try {
        final opened = await CompanionController.native.invokeMethod<bool>(
          'openChannelSettings',
          {'channel': 'agent_${kind}_v2'},
        );
        if (opened == true || !context.mounted) return;
      } on PlatformException {
        // Some Android variants expose only the app-level settings screen.
      }
    }
    try {
      final ok = await CompanionController.native.invokeMethod<bool>(
        'openNotificationSettings',
      );
      if (ok == true) return;
    } on PlatformException {
      // Show the same remedy when the OS refuses to open the settings page.
    }
    if (context.mounted) showDingToast(context, context.words.enableInSystem);
  }

  void _testAlerts(BuildContext context) {
    Widget action(
      String kind,
      ChannelState channel,
      IconData icon,
      String test,
      String manage,
    ) {
      return Padding(
        padding: const EdgeInsets.only(top: 9),
        child: DingButton(
          expand: true,
          icon: channel.blocked ? Icons.settings_outlined : icon,
          style: DingButtonStyle.quiet,
          label: channel.blocked ? manage : test,
          onPressed: () {
            Navigator.pop(context);
            if (channel.blocked) {
              _nativeSettings(context, kind: kind);
            } else {
              controller.send({'cmd': 'test', 'kind': kind});
            }
          },
        ),
      );
    }

    final words = context.words;
    showDingDialog<void>(
      context,
      title: words.test,
      summary: words.testNote,
      children: (context) => [
        action(
          'completion',
          controller.completionChannel,
          Icons.task_alt_rounded,
          words.testCompletion,
          words.manageCompletion,
        ),
        action(
          'attention',
          controller.attentionChannel,
          Icons.chat_bubble_outline_rounded,
          words.testAttention,
          words.manageAttention,
        ),
      ],
    );
  }
}

class _Group extends StatelessWidget {
  const _Group({required this.title, required this.children});
  final String title;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(5, 23, 5, 10),
          child: Semantics(
            header: true,
            child: Text(
              title,
              style: TextStyle(
                fontSize: 13,
                color: t.textSecondary,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
        ),
        Material(
          color: t.surface,
          borderRadius: BorderRadius.circular(DingRadius.card),
          clipBehavior: Clip.antiAlias,
          child: Column(
            children: [
              for (final (i, child) in children.indexed) ...[
                if (i > 0)
                  Divider(
                    height: 1,
                    thickness: .6,
                    color: t.border,
                    indent: 50,
                  ),
                child,
              ],
            ],
          ),
        ),
      ],
    );
  }
}

class _Setting extends StatelessWidget {
  const _Setting({
    required this.icon,
    required this.title,
    this.subtitle,
    this.value,
    this.onChanged,
    this.onTap,
  });
  final IconData icon;
  final String title;
  final String? subtitle;
  final bool? value;
  final ValueChanged<bool>? onChanged;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    return MergeSemantics(
      child: InkWell(
        excludeFromSemantics: value != null,
        onTap: onTap ?? (onChanged == null ? null : () => onChanged!(!value!)),
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 60),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 10, 12, 10),
            child: Row(
              children: [
                Icon(icon, size: 21, color: t.accent),
                const SizedBox(width: 13),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        title,
                        style: TextStyle(
                          fontSize: 15,
                          height: 1.4,
                          color: t.text,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                      if (subtitle != null) ...[
                        const SizedBox(height: 3),
                        Text(
                          subtitle!,
                          style: TextStyle(
                            fontSize: 12,
                            height: 1.5,
                            color: t.textSecondary,
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
                const SizedBox(width: 10),
                if (value == null)
                  Icon(
                    Icons.chevron_right_rounded,
                    color: t.textSecondary,
                    size: 21,
                  )
                else
                  Switch(value: value!, onChanged: onChanged),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
