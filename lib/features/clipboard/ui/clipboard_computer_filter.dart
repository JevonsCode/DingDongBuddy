import 'package:dingdong/app/app_localizations.dart';
import 'package:dingdong/core/theme/popup_style.dart';
import 'package:dingdong/core/widgets/desktop_choice_chip.dart';
import 'package:dingdong/core/widgets/desktop_select_field.dart';
import 'package:dingdong/features/clipboard/ui/clipboard_view_model.dart';
import 'package:flutter/material.dart';

/// Source-computer filter, drawn as one more filter chip so it sits with
/// the type and group chips instead of looking like a form field.
class ClipboardComputerFilter extends StatelessWidget {
  const ClipboardComputerFilter({required this.viewModel, super.key});

  final ClipboardViewModel viewModel;

  @override
  Widget build(BuildContext context) {
    final label = context.l10n.clipboardSourceComputer;
    final selected = viewModel.selectedComputerId;
    const computer = Icon(Icons.computer_rounded, size: 16);
    final PopupPalette style = PopupStyle.of(context);
    return DesktopSelectField<String?>(
      key: const Key('clipboard-computer-filter'),
      value: selected,
      semanticLabel: label,
      menuWidth: 196,
      highlighted: selected != null,
      items: [
        DesktopSelectItem(
          value: null,
          label: context.l10n.allSources,
          icon: const Icon(Icons.devices_outlined, size: 16),
        ),
        for (final option in viewModel.computerSourceOptions)
          DesktopSelectItem(
            value: option.id,
            label: option.label,
            icon: computer,
          ),
      ],
      onChanged: viewModel.setComputerSource,
      triggerBuilder: (context, item, open, toggle) {
        final bool active = selected != null;
        final Color foreground = active ? style.accent : style.textSecondary;
        return DesktopChoiceChip(
          key: const Key('clipboard-computer-filter-chip'),
          selected: active,
          onSelected: (_) => toggle(),
          height: 32,
          foregroundColor: style.textSecondary,
          selectedForegroundColor: style.accent,
          backgroundColor: style.surface,
          selectedBackgroundColor: style.accentSoft,
          borderColor: style.border,
          selectedBorderColor: style.accent.withValues(alpha: 0.28),
          label: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Icon(Icons.devices_outlined, size: 13, color: foreground),
              const SizedBox(width: 5),
              ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 140),
                child: Text(
                  active ? item.label : label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(
                    fontSize: 10,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
              const SizedBox(width: 3),
              Icon(
                open
                    ? Icons.keyboard_arrow_up_rounded
                    : Icons.keyboard_arrow_down_rounded,
                size: 14,
                color: foreground,
              ),
            ],
          ),
        );
      },
    );
  }
}
