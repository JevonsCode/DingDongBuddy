import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_localizations/flutter_localizations.dart';

import 'language.dart';

export 'language.dart';

class DingDelegate extends LocalizationsDelegate<DingLanguage> {
  const DingDelegate();

  static const locales = [Locale('zh'), Locale('en')];
  static const delegates = [
    DingDelegate(),
    ...GlobalMaterialLocalizations.delegates,
  ];

  @override
  bool isSupported(Locale locale) =>
      locales.any((item) => item.languageCode == locale.languageCode);

  @override
  Future<DingLanguage> load(Locale locale) =>
      SynchronousFuture(DingLanguage.parse(locale.languageCode));

  @override
  bool shouldReload(DingDelegate old) => false;
}

extension DingContext on BuildContext {
  DingLanguage get words =>
      Localizations.of<DingLanguage>(this, DingLanguage) ?? DingLanguage.zh;
}
