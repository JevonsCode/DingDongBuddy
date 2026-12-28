import 'package:flutter/material.dart';

import '../l10n/localizations.dart';
import 'companion_controller.dart';
import 'tokens.dart';
import 'widgets.dart';

Future<void> showLanguagePicker(
  BuildContext context,
  CompanionController controller,
) async {
  final labels = context.words;
  final t = DingTokens.of(context);
  final selected = await showDingDialog<DingLanguage>(
    context,
    title: labels.chooseLanguage,
    summary: labels.languageHint,
    children: (sheet) => [
      for (final lang in DingLanguage.values)
        Padding(
          padding: const EdgeInsets.only(top: 6),
          child: Material(
            borderRadius: BorderRadius.circular(18),
            color: lang == labels ? t.accentSoft : t.surfaceSoft,
            clipBehavior: Clip.antiAlias,
            child: ListTile(
              selected: lang == labels,
              title: Text(
                lang.isEnglish ? labels.englishName : labels.simplifiedChinese,
              ),
              contentPadding: const EdgeInsets.symmetric(
                horizontal: 18,
                vertical: 4,
              ),
              trailing: lang == labels
                  ? Icon(Icons.check_rounded, color: t.accent)
                  : null,
              onTap: () => Navigator.pop(sheet, lang),
            ),
          ),
        ),
    ],
  );
  if (selected != null && selected != labels && context.mounted) {
    await controller.changeLanguage(selected);
  }
}
