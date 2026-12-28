import 'dart:io';

import 'package:path_provider/path_provider.dart';

import 'language.dart';

/// Only the UI isolate writes this file. Android's notification channels and
/// the foreground service also read it at boot, without opening any pairings.
final class LanguagePreference {
  const LanguagePreference({this.directory});
  final Directory? directory;
  static const fileName = 'dingdong-language';

  Future<File> _file() async {
    final dir = directory ?? await getApplicationSupportDirectory();
    return File('${dir.path}/$fileName');
  }

  Future<DingLanguage> read() async {
    try {
      final file = await _file();
      if (await file.exists() && await file.length() == 2) {
        return DingLanguage.parse(await file.readAsString());
      }
    } on FileSystemException {
      // A new or unreadable installation uses the original Chinese UI.
    } on FormatException {
      // A damaged two-byte preference is ignored as well.
    }
    return DingLanguage.zh;
  }

  Future<void> write(DingLanguage language) async {
    final file = await _file();
    final temp = File('${file.path}.tmp');
    await temp.writeAsString(language.name, flush: true);
    await temp.rename(file.path);
  }
}
