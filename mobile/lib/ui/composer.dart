import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';

import '../l10n/localizations.dart';
import 'companion_controller.dart';
import 'formatters.dart';
import 'tokens.dart';
import 'widgets.dart';

/// The file replaces the input while attached. The draft still belongs to
/// the selected computer and returns after sending or removing the file.
class Composer extends StatelessWidget {
  const Composer({
    super.key,
    required this.keyboard,
    required this.autofocus,
    required this.computer,
    required this.message,
    required this.selectedFile,
    required this.progress,
    required this.onAttach,
    required this.onClearFile,
    required this.onSend,
  });

  final ComputerView computer;
  final TextEditingController message;
  final PlatformFile? selectedFile;
  final ({String name, int sent, int size})? progress;
  final VoidCallback onAttach;
  final VoidCallback onClearFile;
  final VoidCallback onSend;

  final bool keyboard;
  final bool autofocus;

  @override
  Widget build(BuildContext context) {
    final t = DingTokens.of(context);
    final file = selectedFile;
    final large = MediaQuery.textScalerOf(context).scale(14) > 18;
    final destination = computer.connected
        ? context.words.sendTo(computer.label)
        : context.words.offlineDraft(computer.label);
    return SingleChildScrollView(
      reverse: true,
      padding: EdgeInsets.fromLTRB(15, 10, 15, keyboard ? 7 : 14),
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: t.surface,
          borderRadius: BorderRadius.circular(29),
        ),
        child: Material(
          color: Colors.transparent,
          child: Padding(
            padding: const EdgeInsets.all(6),
            child: ValueListenableBuilder(
              valueListenable: message,
              builder: (context, value, _) {
                final hasDraft = file != null || value.text.trim().isNotEmpty;
                final canSend =
                    hasDraft && computer.connected && !computer.sending;
                return Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    if (hasDraft || !computer.connected)
                      Padding(
                        padding: const EdgeInsets.fromLTRB(13, 6, 13, 2),
                        child: Row(
                          children: [
                            Icon(
                              Icons.computer_rounded,
                              color: t.textSecondary,
                              size: 15,
                            ),
                            const SizedBox(width: 6),
                            Expanded(
                              child: Text(
                                destination,
                                maxLines: large && !keyboard ? 2 : 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontSize: 12,
                                  color: t.textSecondary,
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    Row(
                      crossAxisAlignment: CrossAxisAlignment.end,
                      children: [
                        if (file == null) ...[
                          DingAction(
                            label: context.words.chooseFile,
                            icon: Icons.add_rounded,
                            size: 24,
                            color: t.textSecondary,
                            onPressed: computer.sending ? null : onAttach,
                          ),
                          const SizedBox(width: 7),
                          Expanded(
                            child: TextField(
                              controller: message,
                              autofocus: autofocus,
                              minLines: 1,
                              maxLines: keyboard ? 2 : 4,
                              readOnly: computer.sending,
                              autocorrect: false,
                              enableSuggestions: false,
                              enableIMEPersonalizedLearning: false,
                              onTapOutside: (_) =>
                                  FocusScope.of(context).unfocus(),
                              style: TextStyle(
                                fontSize: 15,
                                height: 1.45,
                                color: t.text,
                              ),
                              decoration: InputDecoration(
                                hintText: computer.connected && !large
                                    ? destination
                                    : context.words.typeText,
                                hintMaxLines: 1,
                                hintStyle: TextStyle(
                                  color: t.textSecondary,
                                  fontSize: 14,
                                  overflow: TextOverflow.ellipsis,
                                ),
                                border: InputBorder.none,
                                isDense: true,
                                contentPadding: const EdgeInsets.symmetric(
                                  vertical: 13,
                                ),
                              ),
                            ),
                          ),
                        ] else
                          Expanded(child: _file(context, file)),
                        const SizedBox(width: 4),
                        if (computer.sending)
                          SizedBox.square(
                            dimension: 48,
                            child: Center(
                              child: SizedBox.square(
                                dimension: 21,
                                child: CircularProgressIndicator(
                                  strokeWidth: 2.5,
                                  color: t.accent,
                                  semanticsLabel: context.words.sending,
                                ),
                              ),
                            ),
                          )
                        else
                          IconButton.filled(
                            tooltip: destination,
                            onPressed: canSend ? onSend : null,
                            style: IconButton.styleFrom(
                              disabledBackgroundColor: t.field,
                              disabledForegroundColor: t.offlineDot,
                            ),
                            icon: const Icon(
                              Icons.arrow_upward_rounded,
                              size: 23,
                            ),
                          ),
                      ],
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

  Widget _file(BuildContext context, PlatformFile file) {
    final t = DingTokens.of(context);
    final transfer = progress;
    final fraction = transfer != null && transfer.size > 0
        ? (transfer.sent / transfer.size).clamp(0.0, 1.0)
        : null;
    return Row(
      children: [
        const SizedBox(width: 10),
        Icon(Icons.insert_drive_file_outlined, size: 22, color: t.accent),
        const SizedBox(width: 8),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(
                file.name,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontSize: 14,
                  color: t.text,
                  fontWeight: FontWeight.w600,
                ),
              ),
              Text(
                fraction == null
                    ? formatBytes(file.size)
                    : context.words.sentPercent((fraction * 100).floor()),
                style: TextStyle(fontSize: 12, color: t.textSecondary),
              ),
              if (fraction != null)
                LinearProgressIndicator(
                  value: fraction,
                  color: t.accent,
                  backgroundColor: t.field,
                ),
            ],
          ),
        ),
        DingAction(
          label: context.words.removeFile,
          icon: Icons.close_rounded,
          onPressed: computer.sending ? null : onClearFile,
        ),
      ],
    );
  }
}
