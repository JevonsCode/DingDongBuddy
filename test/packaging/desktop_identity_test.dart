import 'dart:convert';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:dingdong/features/settings/domain/app_settings.dart';
import 'package:dingdong/features/settings/domain/mcp_setup_prompt.dart';
import 'package:dingdong/features/settings/domain/release_update.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('published release metadata remains readable by 1.4.6 clients', () {
    final Map<String, Object?> metadata =
        jsonDecode(File('docs/dingdong-release.json').readAsStringSync())
            as Map<String, Object?>;
    final List<String> legacyNotes =
        (metadata['notes'] as List<Object?>? ?? const <Object?>[])
            .whereType<String>()
            .toList(growable: false);

    expect(legacyNotes, isNotEmpty);
    expect(metadata['notesByLanguage'], isA<Map<String, Object?>>());
  });

  test('desktop hosts preserve DingDong product identity for upgrades', () {
    final String macConfig = File(
      'macos/Runner/Configs/AppInfo.xcconfig',
    ).readAsStringSync();
    final String windowsCmake = File(
      'windows/CMakeLists.txt',
    ).readAsStringSync();
    final String windowsResources = File(
      'windows/runner/Runner.rc',
    ).readAsStringSync();
    final String windowsMain = File(
      'windows/runner/main.cpp',
    ).readAsStringSync();

    expect(macConfig, contains('PRODUCT_NAME = DingDong'));
    expect(
      macConfig,
      contains('PRODUCT_BUNDLE_IDENTIFIER = com.dingdongbuddy.app'),
    );
    expect(windowsCmake, contains('set(BINARY_NAME "DingDong")'));
    expect(windowsResources, contains('VALUE "ProductName", "DingDong"'));
    expect(
      windowsResources,
      contains('VALUE "OriginalFilename", "DingDong.exe"'),
    );
    expect(windowsMain, contains('window.Create(L"DingDong"'));
  });

  test('macOS uses the canonical DingDongBuddy bundle id', () {
    final String macProject = File(
      'macos/Runner.xcodeproj/project.pbxproj',
    ).readAsStringSync();

    expect(macProject, contains('com.dingdongbuddy.app.RunnerTests'));
    expect(
      macProject,
      contains('PRODUCT_BUNDLE_IDENTIFIER = com.dingdongbuddy.app.dev;'),
    );
    expect(macProject, contains('PRODUCT_NAME = "DingDong DEV";'));
    expect(
      macProject,
      contains(
        r'TEST_HOST = "$(BUILT_PRODUCTS_DIR)/DingDong DEV.app/'
        r'$(BUNDLE_EXECUTABLE_FOLDER_PATH)/DingDong DEV";',
      ),
    );
    expect(macProject, contains('dingdong-development.marker'));
    final String desktopWorkflow = File(
      '.github/workflows/flutter-desktop.yml',
    ).readAsStringSync();
    expect(desktopWorkflow, contains('Build/Products/Debug/DingDong DEV.app'));
    expect(
      File('macos/Runner/DingDongUpdater.swift').readAsStringSync(),
      contains('Updates are disabled in DingDong DEV.'),
    );
    expect(
      RegExp(r'MACOSX_DEPLOYMENT_TARGET = 13\.0;').allMatches(macProject),
      hasLength(3),
    );
  });

  test(
    'desktop hosts consume the declared application version from pubspec',
    () {
      final String pubspec = File('pubspec.yaml').readAsStringSync();
      final String macInfo = File('macos/Runner/Info.plist').readAsStringSync();
      final String windowsResources = File(
        'windows/runner/Runner.rc',
      ).readAsStringSync();
      final String releaseVersion = File(
        'lib/features/settings/domain/release_update.dart',
      ).readAsStringSync();

      expect(pubspec, contains('version: $currentAppVersion+$currentAppBuild'));
      expect(
        releaseVersion,
        contains("const String currentAppVersion = '$currentAppVersion';"),
      );
      expect(
        releaseVersion,
        contains("const String currentAppBuild = '$currentAppBuild';"),
      );
      // Protocol client/server info reuses the one Dart version constant.
      for (final String path in const <String>[
        'lib/features/agent_api/data/mcp_server.dart',
        'lib/features/agent_adapters/data/codex_completion_hook_gateway.dart',
      ]) {
        final String source = File(path).readAsStringSync();
        expect(source, contains("'version': currentAppVersion"), reason: path);
        expect(source, isNot(contains('1.7.0')), reason: path);
      }
      expect(macInfo, contains(r'$(FLUTTER_BUILD_NAME)'));
      expect(windowsResources, contains('FLUTTER_VERSION'));
      final nativeVersion = currentAppVersion
          .split('-')
          .first
          .replaceAll('.', ',');
      expect(
        windowsResources,
        contains('#define VERSION_AS_NUMBER $nativeVersion,$currentAppBuild'),
      );
      expect(
        windowsResources,
        contains('#define VERSION_AS_STRING "$currentAppVersion"'),
      );
    },
  );

  test('macOS About uses the canonical DingDong logo', () {
    final File canonicalLogo = File('Assets/DingDongIP/AgentToolIcon.png');
    final File macAppIcon = File(
      'macos/Runner/Assets.xcassets/AppIcon.appiconset/app_icon_1024.png',
    );

    expect(macAppIcon.readAsBytesSync(), canonicalLogo.readAsBytesSync());
    final String appDelegate = File(
      'macos/Runner/AppDelegate.swift',
    ).readAsStringSync();
    expect(appDelegate, contains('NSApp.applicationIconImage = icon'));
  });

  test('macOS Help menu links to the DingDong website', () {
    final String mainMenu = File(
      'macos/Runner/Base.lproj/MainMenu.xib',
    ).readAsStringSync();
    final String appDelegate = File(
      'macos/Runner/AppDelegate.swift',
    ).readAsStringSync();

    expect(mainMenu, contains('DingDong Website'));
    expect(mainMenu, contains('selector="openWebsite:"'));
    expect(appDelegate, contains('@IBAction func openWebsite'));
    expect(
      appDelegate,
      contains('https://xn--8ovp9s.xn--m8txu.com/DingDongBuddy/'),
    );
  });

  test('macOS application launch and reopen can reveal the hidden panel', () {
    final String appDelegate = File(
      'macos/Runner/AppDelegate.swift',
    ).readAsStringSync();
    final String gateway = File(
      'lib/platform/plugin_desktop_shell_gateway.dart',
    ).readAsStringSync();

    expect(appDelegate, contains('applicationShouldHandleReopen'));
    expect(appDelegate, contains('requestApplicationOpen()'));
    expect(appDelegate, contains('pendingApplicationOpen'));
    expect(appDelegate, contains('flushPendingApplicationOpen'));
    expect(appDelegate, contains('"openApplication"'));
    expect(
      appDelegate,
      isNot(contains('super.applicationDidFinishLaunching(notification)')),
    );
    expect(gateway, contains("call.method == 'openApplication'"));
    expect(gateway, contains('DesktopShellCommand.openApplication'));
    expect(
      gateway.indexOf('await windowManager.hide();'),
      lessThan(gateway.indexOf('await _registerGlobalHotKey(_globalHotKey);')),
    );
  });

  test(
    'macOS debug test hosts terminate cleanly without stealing Command-Q',
    () {
      final String appDelegate = File(
        'macos/Runner/AppDelegate.swift',
      ).readAsStringSync();

      expect(appDelegate, contains('installDebugTerminationHandler()'));
      expect(
        appDelegate,
        contains(
          'DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)',
        ),
      );
      expect(appDelegate, contains('NSApp.terminate(nil)'));
      expect(
        appDelegate,
        contains('addLocalMonitorForEvents(matching: [.flagsChanged])'),
      );
      expect(appDelegate, isNot(contains('arguments: "today"')));
    },
  );

  test('migration cleanup removes stale branding and website content', () {
    final String website = File('docs/index.html').readAsStringSync();
    final String readme = File('README.md').readAsStringSync();
    final String manual = File(
      'docs/product/manual-regression.md',
    ).readAsStringSync();
    final String checksum = sha1
        .convert(
          File('windows/runner/resources/app_icon.ico').readAsBytesSync(),
        )
        .toString();

    expect(File('Assets/AgentToolMenuBarDarkIcon.png').existsSync(), isFalse);
    expect(File('Assets/AgentToolIcon.png').existsSync(), isFalse);
    expect(File('Assets/AgentToolMenuBarIcon.png').existsSync(), isFalse);
    expect(File('Assets/AgentToolMenuBarHotIcon.png').existsSync(), isFalse);
    expect(File('Assets/Symbols/close.png').existsSync(), isFalse);
    expect(File('docs/assets/sounds/ding-classic.wav').existsSync(), isFalse);
    expect(website, isNot(contains('ding-classic.wav')));
    expect(website, isNot(contains('sounds.wood')));
    expect(readme, contains('activity/'));
    expect(readme, isNot(contains('today/')));
    expect(manual, isNot(contains('open Today')));
    expect(checksum, isNot('2c6031875648498a461842f54b999f632e6d4f0e'));
  });

  test('READMEs document setup while the in-app prompt stays concise', () {
    final String english = File('README.md').readAsStringSync();
    final String chinese = File('README.zh.md').readAsStringSync();
    const String commandPath =
        '/Applications/DingDong.app/Contents/MCP/bundle/bin/dingdong_mcp';
    final String englishPrompt = defaultMcpSetupPrompt(
      language: AppLanguagePreference.english,
      commandPath: commandPath,
    );
    final String chinesePrompt = defaultMcpSetupPrompt(
      language: AppLanguagePreference.chinese,
      commandPath: commandPath,
    );

    expect(english, contains('href="README.zh.md"'));
    expect(chinese, contains('href="README.md"'));
    for (final String readme in <String>[english, chinese]) {
      expect(readme, contains('```mermaid'));
      expect(readme, contains('dingdong_bridge'));
      expect(readme, contains('--notify-stop --source'));
      expect(readme, contains('--acknowledge-session-start --source'));
      expect(readme, contains('~/.codex/config.toml'));
      expect(readme, contains('~/.claude/settings.json'));
      expect(readme, contains('~/.cursor/hooks.json'));
      expect(readme, contains('~/.gemini/settings.json'));
      expect(readme, contains('afterAgentResponse'));
      expect(readme, contains('AfterAgent'));
      expect(readme, contains('dingdong_notify'));
      expect(readme, contains('dingdong_install_skill'));
      expect(readme, contains('dingdong_bind_resource_scope'));
    }
    expect(english, contains('Trust & enable'));
    expect(chinese, contains('信任并启用'));
    expect(english, contains('Prompt, Skill, and MCP invocation semantics'));
    expect(chinese, contains('Prompt、Skill 和 MCP 的调用逻辑'));
    for (final String prompt in <String>[englishPrompt, chinesePrompt]) {
      expect(prompt.split(commandPath), hasLength(2));
      expect(prompt, contains('STDIO MCP'));
      expect(prompt, contains('dingdong_bridge'));
      expect(prompt, contains('--notify-stop --source'));
      expect(prompt, contains('--acknowledge-session-start --source'));
      expect(prompt, isNot(contains('\n')));
      expect(prompt.length, lessThan(600));
      for (final String client in <String>[
        'Codex',
        'Claude Code',
        'Cursor',
        'Gemini',
        'Kiro',
      ]) {
        expect(prompt, isNot(contains(client)));
      }
    }
  });

  test('website Agent setup prompts stay concise without inventing a path', () {
    final String website = _normalizeLineEndings(
      File('docs/index.html').readAsStringSync(),
    );
    final String websiteEnglishPrompt = RegExp(
      r'const agentSetupPrompts = \{\s*en: `(.*?)`,\s*zh:',
      dotAll: true,
    ).firstMatch(website)!.group(1)!;
    final String websiteChinesePrompt = RegExp(
      r'\szh: `(.*?)`\s*\};\s*const copy',
      dotAll: true,
    ).firstMatch(website)!.group(1)!;

    for (final String prompt in <String>[
      websiteEnglishPrompt,
      websiteChinesePrompt,
    ]) {
      expect(prompt, contains('STDIO MCP'));
      expect(prompt, contains('dingdong'));
      expect(prompt, contains('dingdong_bridge'));
      expect(prompt, isNot(contains('\n')));
      expect(prompt.length, lessThan(500));
      expect(prompt, isNot(contains('/Applications/')));
      expect(prompt, isNot(contains(r'C:\Program Files')));
    }
    expect(websiteEnglishPrompt, contains('path shown in the app'));
    expect(websiteChinesePrompt, contains('软件内显示的 DingDong MCP 路径'));
    expect(website, contains('id="agent-prompt-copy"'));
    expect(website, contains('copyAgentSetupPrompt'));
  });

  test('website prompt comparison normalizes desktop line endings', () {
    expect(
      _normalizeLineEndings('first\r\nsecond\rthird'),
      'first\nsecond\nthird',
    );
  });

  test('READMEs distinguish implemented Agents from verified clients', () {
    final String english = File('README.md').readAsStringSync();
    final String chinese = File('README.zh.md').readAsStringSync();

    expect(english, contains('Agent compatibility and verification'));
    expect(chinese, contains('Agent 兼容性与实测状态'));
    for (final String agent in <String>['Codex', 'Claude Code']) {
      expect(
        english,
        contains('| $agent |'),
        reason: '$agent must be listed in the English matrix',
      );
      expect(
        chinese,
        contains('| $agent |'),
        reason: '$agent must be listed in the Chinese matrix',
      );
    }
    expect(
      RegExp(r'\*\*Verified end to end on macOS\*\*').allMatches(english),
      hasLength(2),
    );
    expect(RegExp(r'\*\*已在 macOS 端到端验证\*\*').allMatches(chinese), hasLength(2));
    expect(
      RegExp(
        r'Implemented; real-client end-to-end verification wanted',
      ).allMatches(english),
      hasLength(3),
    );
    expect(RegExp(r'已实现；待真实客户端端到端验证').allMatches(chinese), hasLength(3));
  });

  test('repository exposes a canonical executable Agent install guide', () {
    final String english = File('README.md').readAsStringSync();
    final String chinese = File('README.zh.md').readAsStringSync();
    final String guide = File('INSTALL_WITH_AGENT.md').readAsStringSync();
    const String rawGuide =
        'https://raw.githubusercontent.com/JevonsCode/DingDongBuddy/main/INSTALL_WITH_AGENT.md';

    for (final String readme in <String>[english, chinese]) {
      expect(
        readme,
        contains('[INSTALL_WITH_AGENT.md](INSTALL_WITH_AGENT.md)'),
      );
      expect(readme, contains(rawGuide));
      expect(readme, contains('https://github.com/JevonsCode/DingDongBuddy'));
    }
    expect(
      guide,
      contains(
        'https://raw.githubusercontent.com/JevonsCode/DingDongBuddy/main/docs/dingdong-release.json',
      ),
    );
    expect(guide, contains('DingDong-<version>-macos-arm64.dmg'));
    expect(guide, contains('DingDong-<version>-macos-x64.dmg'));
    expect(guide, contains('DingDong-<version>-windows-x64-Setup.exe'));
    expect(guide, contains('com.dingdongbuddy.app'));
    expect(guide, contains('api-port'));
    expect(guide, contains('/health'));
    expect(guide, contains('~/.codex/config.toml'));
    expect(guide, contains('~/.claude/settings.json'));
    expect(guide, contains('~/.cursor/hooks.json'));
    expect(guide, contains('~/.gemini/settings.json'));
    expect(guide, contains('--notify-stop --source'));
    expect(guide, contains('--acknowledge-session-start --source'));
    expect(guide, contains('afterAgentResponse'));
    expect(guide, contains('AfterAgent'));
    expect(guide, contains('dingdong_notify'));
    expect(guide, contains('dingdong_install_skill'));
    expect(guide, contains('dingdong_bind_resource_scope'));
    expect(guide, contains('every active Prompt'));
    expect(guide, contains('A Skill candidate is not an instruction'));
    expect(guide, contains('do not merely'));
  });

  test('release checks prefer the Worker-hosted metadata mirror', () {
    final String source = File(
      'lib/features/settings/data/http_release_metadata_source.dart',
    ).readAsStringSync();
    final String assetIgnore = File('docs/.assetsignore').readAsStringSync();
    final String assetHeaders = File('docs/_headers').readAsStringSync();
    const String workerMetadata =
        'https://dingdong.xn--m8txu.com/dingdong-release.json';
    const String websiteMetadata =
        'https://xn--8ovp9s.xn--m8txu.com/DingDongBuddy/dingdong-release.json';
    const String githubMetadata =
        'https://raw.githubusercontent.com/JevonsCode/DingDongBuddy/main/docs/dingdong-release.json';

    expect(assetIgnore, contains('!/dingdong-release.json'));
    expect(assetHeaders, contains('/dingdong-release.json'));
    expect(assetHeaders, contains('Cache-Control: no-cache'));
    expect(source, contains(workerMetadata));
    expect(source, contains(websiteMetadata));
    expect(source, contains(githubMetadata));
    expect(
      source.indexOf(workerMetadata),
      lessThan(source.indexOf(websiteMetadata)),
    );
    expect(
      source.indexOf(websiteMetadata),
      lessThan(source.indexOf(githubMetadata)),
    );
  });

  test('website keeps release diagnostics behind debug mode', () {
    final String website = File('docs/index.html').readAsStringSync();
    final String releaseMetadata = File(
      'docs/dingdong-release.json',
    ).readAsStringSync();
    final String websiteStyles = File('docs/styles.css').readAsStringSync();

    expect(website, isNot(contains('A familiar macOS installer.')));
    expect(website, isNot(contains('熟悉的 macOS 拖拽安装')));
    expect(website, isNot(contains('Both native builds are tested first')));
    expect(website, isNot(contains('两种原生版本先分别测试')));
    expect(website, isNot(contains('Apple Silicon and Intel ·')));
    expect(website, isNot(contains('id="updates"')));
    expect(website, contains('id="download-stats" aria-live="polite" hidden'));
    expect(website, contains('new URLSearchParams(window.location.search)'));
    expect(website, contains('.get("debug") === "1"'));
    expect(website, contains('if (showDownloadStats) {'));
    expect(website, contains('const detectedDownloadPlatform'));
    expect(website, contains('id="macos-arm64-download"'));
    expect(website, contains('id="macos-x64-download"'));
    expect(website, contains('id="windows-x64-download"'));
    expect(website, contains('getHighEntropyValues'));
    expect(website, contains('"architecture"'));
    expect(website, contains('download.recommended'));
    expect(website, isNot(contains('download.beta')));
    expect(websiteStyles, isNot(contains('.beta-badge')));
    expect(website, isNot(contains('Intel Mac OS X')));
    expect(website, isNot(contains('knowledge')));
    expect(website, isNot(contains('知识库')));
    expect(website, contains('activeTab: "clipboard"'));
    expect(website, isNot(contains('./assets/symbols/refresh.png')));
    final published = jsonDecode(releaseMetadata) as Map<String, dynamic>;
    final publishedVersion = published['latestVersion'] as String;
    expect(website, contains('Stable $publishedVersion'));
    expect(website, contains('稳定版 $publishedVersion'));
    expect(website, contains('id="beta"'));
    expect(website, contains('EXE installer and portable ZIP'));
    expect(website, contains('Apple silicon or Intel DMG'));
    expect(website, contains('releases/tag/v2.0.0-beta.1'));
    expect(website, contains('href="#stable" data-i18n="hero.download"'));
    // Pages overlays the homepage only when every direct download is stable.
    final directVersions = RegExp(r'releases/download/([^/"]+)/')
        .allMatches(website)
        .map((match) => match[1]);
    expect(directVersions, hasLength(3));
    expect(directVersions.toSet(), {'v$publishedVersion'});
    expect(website, contains('class="macos-menu-bar"'));
    expect(website, isNot(contains('class="macos-window-controls"')));
    for (final String color in <String>[
      'is-orange',
      'is-pink',
      'is-blue',
      'is-green',
      'is-purple',
    ]) {
      expect(website, contains(color));
    }
    expect(website, contains('id="resources"'));
    expect(website, contains('class="resource-map"'));
    expect(website, contains('class="conversation-grid"'));
    expect(website, contains('"hero.head": "复制过的，"'));
    expect(website, contains('"hero.tail": "一搜就有。"'));
    expect(website, contains('"hero.try": "下载 2.0 Beta 1"'));
    expect(website, contains('"hero.try": "Get 2.0 Beta 1"'));
    expect(website, contains('query.addEventListener("input", applySearch)'));
    // The overlapping principle/feature grids were merged into one list,
    // and the private pet repository no longer has a landing-page section.
    expect(website, contains('class="feature-list"'));
    expect(website, isNot(contains('class="principles"')));
    expect(website, isNot(contains('class="pet-project"')));
    expect(website, contains('<details class="defaults-details">'));
    expect(
      website.indexOf('class="actions"'),
      lessThan(website.indexOf('class="conversation-receipt"')),
    );
    expect(
      website.indexOf('class="product-stage"'),
      lessThan(website.indexOf('class="conversation-receipt"')),
    );
    expect(website, contains('class="terminal-demo-intro"'));
    expect(website, contains('class="terminal-demo-prompt"'));
    expect(website, contains('class="terminal-demo-output"'));
    expect(website, contains('class="terminal-demo-dingdong"'));
    expect(website, contains('class="terminal-demo-status"'));
    expect(website, contains('id="terminal-demo-input"'));
    expect(website, contains('id="terminal-demo-form"'));
    expect(website, contains('id="terminal-demo-submitted" hidden'));
    expect(website, contains('role="log" aria-live="polite"'));
    expect(website, contains('const terminalDemoReplies = {'));
    expect(website, contains('const submitTerminalDemo = (event) => {'));
    expect(
      website,
      contains(
        'terminalDemoForm.addEventListener("submit", submitTerminalDemo)',
      ),
    );
    expect(website, isNot(contains('chatFooter.sampleInputPlaceholder')));
    expect(website, isNot(contains('data-i18n-placeholder')));
    expect(websiteStyles, contains('--terminal-copy-size: 13px;'));
    expect(website, contains('♥ 项目规范'));
    expect(website, contains('♦ 界面加固*'));
    expect(website, contains('♠ 测试工具*'));
    expect(websiteStyles, contains('.lede {'));
    expect(websiteStyles, contains('max-width: 680px;'));
    expect(
      website.indexOf('class="terminal-demo-output"'),
      lessThan(website.indexOf('class="terminal-demo-prompt"')),
    );
    expect(
      website.indexOf('class="terminal-demo-prompt"'),
      lessThan(website.indexOf('class="terminal-demo-status"')),
    );
    expect(
      website,
      contains('data-i18n-aria-label="chatFooter.sampleInputLabel"'),
    );
    expect(website, isNot(contains('data-i18n="chatFooter.samplePrompt"')));
    expect(website, isNot(contains('chatFooter.samplePromptReady')));
    expect(
      website,
      contains('"chatFooter.sampleAnswer": "改好了，页面布局和本地预览都检查过了。"'),
    );
    expect(website, isNot(contains('chatFooter.sampleLabel')));
    expect(website, isNot(contains('chatFooter.sampleReceiptLabel')));
    expect(website, contains('id="devices"'));
    expect(website, contains('class="device-showcase"'));
    expect(
      website,
      contains('"devices.newOnlyTitle": "Auto-send starts with new items"'),
    );
    expect(website, contains('"devices.phonePrivateTitle": "手机剪贴板留在手机上"'));
    expect(website, contains('"devices.illustration": "界面示意"'));
    expect(website, contains('Android 不安装也能直接使用网页'));
    expect(website, contains('swipe between them on mobile'));
    expect(website, contains('same local network'));
    expect(website, contains('switch the active one'));
    expect(website, contains('点击通知会直接进入 Agent 提醒'));
    expect(websiteStyles, contains('.device-showcase'));
    expect(websiteStyles, contains('.device-guardrails'));
    expect(website, contains('所有快捷键，一页看完'));
    expect(website, contains('选择 DingDong 的提醒声'));
    // The sound cards already say Listen; the extra hint was removed.
    expect(website, isNot(contains('下面几个声音，先听听再选。')));
    // Like the app, the demo's Dynamic tab shows only metrics and recent
    // Agent activity, without an enabled-resources list.
    expect(website, isNot(contains('demo-enabled-card')));
    expect(website, contains('demo-agent-window'));
    expect(website, contains('"Scoped"'));
    expect(website, contains('"有触发范围"'));
    expect(website, contains('./assets/symbols/library.png'));
    expect(website, contains('createDemoSymbol(item.type'));
    expect(website, contains('createDemoStatusIcon(enabled)'));
    expect(website, isNot(contains('demo-monitor-toggle')));
    expect(website, isNot(contains('clipboardMonitoring')));
    expect(websiteStyles, isNot(contains('.demo-monitor-toggle')));
    expect(website, contains('{ id: "links", label: "Links" }'));
    expect(website, contains('{ id: "images", label: "Images" }'));
    expect(website, contains('{ id: "files", label: "Files" }'));
    // The filters start collapsed, as in the app's Clipboard tab.
    expect(website, contains('clipboardFilter: false'));
    expect(website, contains('./assets/dingdong-alert-icon-2.png'));
    expect(website, contains('./assets/dingdong-sleeping-icon-2.png'));
    expect(website, contains('./assets/dingdong-thinking-icon.png'));
    expect(websiteStyles, contains('--mascot-frame-cycle: 1.4s'));
    expect(websiteStyles, contains('--mascot-frame-cycle: 2.4s'));
    expect(websiteStyles, contains('flex: 0 0 30px'));
    for (final String mascot in <String>[
      'dingdong-alert-icon.png',
      'dingdong-alert-icon-2.png',
      'dingdong-rest-icon.png',
      'dingdong-rest-icon-2.png',
      'dingdong-sleeping-icon.png',
      'dingdong-sleeping-icon-2.png',
      'dingdong-thinking-icon.png',
    ]) {
      expect(File('docs/assets/$mascot').existsSync(), isTrue);
    }
    expect(
      website,
      isNot(contains('createDemoElement("b", "", content.labels.library)')),
    );
    expect(website, isNot(contains('content: "✦"')));
    expect(website, isNot(contains('content: "◇"')));
    expect(website, isNot(contains('content: "▣"')));
    expect(websiteStyles, contains('.demo-resource-row.type-prompt'));
    expect(websiteStyles, contains('.demo-resource-row.type-skill'));
    expect(websiteStyles, contains('.demo-resource-row.type-mcp'));
    expect(websiteStyles, contains('.demo-resource-row.is-disabled'));
    expect(websiteStyles, contains('.macos-menu-bar'));
    expect(websiteStyles, contains('.menu-alert.is-pink'));
    expect(websiteStyles, contains('.resource-map'));
    expect(websiteStyles, contains('.conversation-example'));
    expect(
      websiteStyles,
      contains('.demo-resource-action.action-status.is-enabled'),
    );
    for (final String symbol in <String>[
      'today',
      'library',
      'clipboard',
      'settings',
      'collapse',
      'manage',
      'search',
      'prompt',
      'skill',
      'mcp',
      'copy',
      'edit',
      'delete',
      'filter',
    ]) {
      expect(File('docs/assets/symbols/$symbol.png').existsSync(), isTrue);
    }
    // The public updater remains on the published release while a candidate builds.
    expect(
      compareVersions(publishedVersion, currentAppVersion),
      lessThanOrEqualTo(0),
    );
    expect(
      int.parse(published['latestBuild'] as String),
      lessThanOrEqualTo(int.parse(currentAppBuild)),
    );
    expect(releaseMetadata, contains('"prerelease": false'));
    expect(published['notes'], isNotEmpty);
    final localizedNotes = published['notesByLanguage'] as Map<String, dynamic>;
    for (final locale in ['en', 'zh', 'es']) {
      expect(localizedNotes[locale], isNotEmpty, reason: locale);
    }
    expect(releaseMetadata, contains('"arm64"'));
    expect(releaseMetadata, contains('"x86_64"'));
    expect(releaseMetadata, contains('"beta": false'));
    expect(
      releaseMetadata,
      contains('DingDong-$publishedVersion-windows-x64-Setup.exe'),
    );
  });

  test('desktop builds bundle the compiled DingDong MCP executable', () {
    final String macProject = File(
      'macos/Runner.xcodeproj/project.pbxproj',
    ).readAsStringSync();
    final String windowsRunner = File(
      'windows/runner/CMakeLists.txt',
    ).readAsStringSync();
    final String windowsFlutter = File(
      'windows/flutter/CMakeLists.txt',
    ).readAsStringSync();
    final String macBuilder = File(
      'scripts/build_macos_mcp.sh',
    ).readAsStringSync();
    final String universalBuilder = File(
      'scripts/create_universal_macos_mcp.sh',
    ).readAsStringSync();
    final String macLauncher = File(
      'scripts/macos_mcp_launcher.sh',
    ).readAsStringSync();

    expect(macProject, contains('scripts/build_macos_mcp.sh'));
    expect(macBuilder, contains('dart-sdk/bin/dart'));
    expect(macBuilder, contains('build cli'));
    expect(macBuilder, contains('--target=bin/dingdong_mcp.dart'));
    expect(macBuilder, contains('--notify-stop'));
    expect(macBuilder, contains('--acknowledge-session-start'));
    expect(macBuilder, contains('"method":"tools/list"'));
    expect(macBuilder, contains(r'smoke_home="$(mktemp -d'));
    expect(macBuilder, contains(r'HOME="$smoke_home"'));
    expect(universalBuilder, contains('native/arm64'));
    expect(universalBuilder, contains('native/x86_64'));
    expect(universalBuilder, contains('macos_mcp_launcher.sh'));
    expect(macLauncher, contains(r'$(/usr/bin/uname -m)'));
    expect(macLauncher, contains(r'native/$machine_architecture'));
    expect(macProject, contains('MCP'));
    expect(macProject, contains('MacOS/dingdong-mcp'));
    expect(windowsRunner, contains('dart.exe'));
    expect(windowsRunner, contains('build cli'));
    expect(windowsRunner, contains('dingdong_mcp.dart'));
    expect(
      windowsFlutter,
      contains('FLUTTER_ROOT "\${FLUTTER_ROOT}" PARENT_SCOPE'),
    );
  });

  test('desktop builds bundle every DingDong preview sound', () {
    final String pubspec = File('pubspec.yaml').readAsStringSync();
    final String macHost = File(
      'macos/Runner/AppDelegate.swift',
    ).readAsStringSync();
    final List<File> sounds = Directory('Assets/Sounds')
        .listSync()
        .whereType<File>()
        .where((File file) => file.path.endsWith('.wav'))
        .toList(growable: false);

    expect(pubspec, contains('- Assets/Sounds/'));
    expect(sounds, hasLength(5));
    expect(macHost, contains('App.framework/Resources/flutter_assets'));
  });

  test('macOS notifications play sound without bouncing the Dock icon', () {
    final String macHost = File(
      'macos/Runner/AppDelegate.swift',
    ).readAsStringSync();

    expect(macHost, contains('self?.playNotificationSound(arguments)'));
    expect(macHost, isNot(contains('requestUserAttention')));
  });

  test('macOS Dock menu can hide the application icon', () {
    final String macHost = File(
      'macos/Runner/AppDelegate.swift',
    ).readAsStringSync();
    final String english = File(
      'macos/Runner/en.lproj/AppDelegate.strings',
    ).readAsStringSync();
    final String chinese = File(
      'macos/Runner/zh-Hans.lproj/AppDelegate.strings',
    ).readAsStringSync();
    final String spanish = File(
      'macos/Runner/es.lproj/AppDelegate.strings',
    ).readAsStringSync();

    expect(macHost, contains('applicationDockMenu'));
    expect(macHost, contains('ddAppDelegateString("hide_dock_icon")'));
    expect(english, contains('Hide Dock Icon'));
    expect(chinese, contains('隐藏 Dock 图标'));
    expect(spanish, contains('Ocultar el icono del Dock'));
    expect(macHost, contains('invokeMethod("hideDockIcon"'));
  });

  test('release automation publishes macOS installer and Windows artifacts', () {
    final String workflow = File(
      '.github/workflows/release.yml',
    ).readAsStringSync();
    final String releaseGate = File(
      '.github/workflows/release-after-ci.yml',
    ).readAsStringSync();
    final String desktopWorkflow = File(
      '.github/workflows/flutter-desktop.yml',
    ).readAsStringSync();
    final String pagesWorkflow = File(
      '.github/workflows/pages.yml',
    ).readAsStringSync();
    final String deviceLinkDeployWorkflow = File(
      '.github/workflows/device-link-cloudflare.yml',
    ).readAsStringSync();

    expect(workflow, contains('build macos --release'));
    expect(workflow, contains('scripts/sign_macos_bundle.sh'));
    expect(workflow, contains('macos-15-intel'));
    expect(workflow, contains(r'runs-on: ${{ matrix.runner }}'));
    expect(workflow, contains('asset_arch: arm64'));
    expect(workflow, contains('asset_arch: x64'));
    expect(workflow, contains('scripts/thin_macos_app.sh'));
    expect(workflow, contains('Verify macOS application architecture'));
    expect(
      workflow,
      contains(r'DingDong-${VERSION}-macos-${{ matrix.asset_arch }}.dmg'),
    );
    expect(workflow, contains('dotnet tool install --tool-path .tools vpk'));
    expect(workflow, contains('--noPortable'));
    expect(workflow, contains(r'DingDong-${version}-windows-x64-Setup.exe'));
    expect(workflow, contains('mcp-macos-arm64'));
    expect(workflow, contains('mcp-macos-x86_64'));
    expect(workflow, contains("if: matrix.arch == 'x86_64'"));
    expect(workflow, contains('flutter test --exclude-tags golden'));
    expect(workflow, contains('scripts/create_universal_macos_mcp.sh'));
    expect(desktopWorkflow, contains('macos-15-intel'));
    expect(desktopWorkflow, contains(r'runs-on: ${{ matrix.runner }}'));
    expect(desktopWorkflow, contains("if: matrix.arch == 'x86_64'"));
    expect(desktopWorkflow, contains('flutter test --exclude-tags golden'));
    expect(desktopWorkflow, contains('scripts/thin_macos_app.sh'));
    expect(desktopWorkflow, contains('Verify macOS application architecture'));
    expect(desktopWorkflow, contains('scripts/create_universal_macos_mcp.sh'));
    expect(desktopWorkflow, contains('name: device-link-web'));
    expect(desktopWorkflow, contains('node-version: 22'));
    expect(desktopWorkflow, contains('working-directory: device_link_relay'));
    expect(desktopWorkflow, contains('npm run check'));
    expect(desktopWorkflow, contains('npx wrangler deploy --dry-run'));
    expect(File('scripts/sign_macos_bundle.sh').existsSync(), isTrue);
    final String appThinner = File(
      'scripts/thin_macos_app.sh',
    ).readAsStringSync();
    expect(appThinner, contains(r'-thin "$target_architecture"'));
    expect(appThinner, contains('resulting_architectures'));
    expect(workflow, contains('scripts/create_macos_dmg.sh'));
    expect(workflow, contains('dist/*.dmg'));
    expect(workflow, contains('scripts/notarize_macos_artifact.sh'));
    final String dmgBuilder = File(
      'scripts/create_macos_dmg.sh',
    ).readAsStringSync();
    final String dmgSettings = File(
      'scripts/dmg_settings.py',
    ).readAsStringSync();
    expect(workflow, contains('dmgbuild==1.6.7'));
    expect(dmgBuilder, contains('Assets/DingDongIP/AgentToolIcon.png'));
    expect(dmgBuilder, contains('安装与权限说明.txt'));
    expect(dmgBuilder, contains('dmg-background.svg'));
    expect(dmgSettings, contains('"Applications": "/Applications"'));
    expect(dmgBuilder, contains('AppIcon.icns'));
    expect(dmgBuilder, contains('com.apple.FinderInfo'));
    expect(dmgSettings, contains('background = background_path'));
    expect(dmgSettings, contains('hide_extensions = []'));
    expect(dmgBuilder, contains('codesign --verify --deep --strict'));
    expect(
      File('Assets/installer/安装与权限说明.txt').readAsStringSync(),
      contains('辅助功能'),
    );
    expect(workflow, contains('flutter build windows --release'));
    expect(workflow, isNot(contains('APTABASE_APP_KEY')));
    expect(workflow, contains('--notes-file docs/release-notes.md'));
    expect(
      RegExp('--notes-file docs/release-notes.md').allMatches(workflow),
      hasLength(2),
    );
    expect(workflow, contains('type: boolean'));
    expect(
      workflow,
      contains(r'release_flags=("--prerelease=${{ inputs.prerelease }}")'),
    );
    expect(workflow, isNot(contains('beta_suffix')));
    expect(workflow, contains(r'gh release edit "$RELEASE_TAG"'));
    expect(workflow, contains('node-version: 22'));
    expect(workflow, contains('Recheck the PWA and relay release bundle'));
    expect(workflow, contains('npx wrangler deploy --dry-run'));
    expect(workflow, isNot(contains('actions: write')));
    expect(workflow, contains('workflow_dispatch:'));
    expect(workflow, isNot(contains('\n  push:\n')));
    expect(
      workflow,
      contains('Verify the tag was tested and its web release is deployed'),
    );
    expect(workflow, contains('head_sha=\$tag_sha'));
    expect(workflow, contains('releaseSha'));
    expect(workflow, contains('docs/.assetsignore'));
    expect(workflow, isNot(contains('gh workflow run pages.yml')));
    expect(workflow, contains('name: Deploy release website'));
    expect(workflow, contains(r'--arg source_ref "$RELEASE_TAG"'));
    expect(workflow, contains('event_type: "deploy-release-pages"'));
    expect(workflow, contains(r'client_payload: {source_ref: $source_ref}'));
    expect(workflow, contains(r'"/repos/$GITHUB_REPOSITORY/dispatches"'));
    expect(
      workflow.indexOf('name: Deploy release website'),
      greaterThan(workflow.indexOf('name: Publish GitHub release')),
    );
    expect(releaseGate, contains(r'--ref "$tag"'));
    expect(releaseGate, contains(r'case "$version" in'));
    expect(releaseGate, contains('automatic publication is disabled.'));
    expect(
      releaseGate.indexOf('automatic publication is disabled.'),
      lessThan(releaseGate.indexOf('device_link_origin=')),
    );
    expect(releaseGate, isNot(contains("jq -r '.prerelease // false'")));
    expect(
      workflow,
      contains('Prerelease version tags must be published as prereleases.'),
    );
    expect(releaseGate, contains(r'-f prerelease="$prerelease"'));
    expect(pagesWorkflow, contains('workflow_dispatch:'));
    expect(pagesWorkflow, contains('source_ref:'));
    expect(pagesWorkflow, contains('repository_dispatch:'));
    expect(pagesWorkflow, contains('- deploy-release-pages'));
    expect(pagesWorkflow, contains('workflow_run:'));
    expect(pagesWorkflow, contains('- Release'));
    expect(pagesWorkflow, contains("conclusion == 'success'"));
    expect(
      pagesWorkflow,
      contains(
        r"REQUESTED_REF: ${{ github.event_name == 'workflow_run' && github.event.workflow_run.head_branch || github.event_name == 'repository_dispatch' && github.event.client_payload.source_ref || inputs.source_ref }}",
      ),
    );
    // Routing changes overlay the current redirect over published product docs.
    // They must not advertise an unreleased desktop version from main.
    expect(pagesWorkflow, contains("'docs/voices/**'"));
    expect(pagesWorkflow, contains('releases/latest'));
    expect(pagesWorkflow, contains(r'ref: ${{ steps.source.outputs.ref }}'));
    expect(pagesWorkflow, contains('sparse-checkout-cone-mode: false'));
    expect(
      pagesWorkflow,
      matches(
        RegExp(
          r'sparse-checkout:\s*\|\s+/docs/index\.html\s+/docs/styles\.css\s+/docs/voices/\s+/docs/product/\s+/\.github/scripts/',
        ),
      ),
    );
    expect(
      pagesWorkflow,
      contains('node community-source/.github/scripts/pages-overlay.mjs'),
    );
    expect(
      pagesWorkflow,
      contains(
        'cp community-source/docs/voices/index.html docs/voices/index.html',
      ),
    );
    expect(pagesWorkflow, isNot(contains('gh release create')));
    expect(deviceLinkDeployWorkflow, contains('workflow_dispatch:'));
    expect(deviceLinkDeployWorkflow, contains('device-link-production'));
    expect(
      deviceLinkDeployWorkflow,
      contains("if: github.ref == 'refs/heads/main'"),
    );
    expect(deviceLinkDeployWorkflow, contains('cancel-in-progress: false'));
    expect(deviceLinkDeployWorkflow, contains('node-version: 22'));
    expect(deviceLinkDeployWorkflow, contains('CLOUDFLARE_API_TOKEN'));
    expect(deviceLinkDeployWorkflow, contains('npx wrangler deploy'));
    expect(deviceLinkDeployWorkflow, contains('pushAvailable'));
    expect(
      deviceLinkDeployWorkflow,
      contains("sed -n 's|^!/|docs/|p' docs/.assetsignore"),
    );
    expect(File('docs/release-notes.md').existsSync(), isTrue);
    expect(releaseGate, contains("workflow_run.conclusion == 'success'"));
    expect(releaseGate, contains('git tag "\$tag" "\$TESTED_SHA"'));
    expect(releaseGate, contains('https://dingdong.xn--m8txu.com'));
    expect(releaseGate, contains('serviceVersion'));
    expect(releaseGate, contains('git ls-tree -r --name-only'));
    expect(releaseGate, contains(r'git show "$TESTED_SHA:docs/.assetsignore"'));
    expect(releaseGate, contains('Deployed PWA asset does not match'));
    expect(releaseGate, contains('existing_tag_sha'));
    expect(releaseGate, contains('expected tested commit \$TESTED_SHA'));
    expect(releaseGate, contains("grep -qi '^content-security-policy:'"));
    expect(
      releaseGate,
      contains('GITHUB_TOKEN tag pushes do not start new workflows'),
    );
    expect(releaseGate, contains('gh workflow run release.yml'));
    expect(
      workflow,
      contains('xcrun swift test --package-path macos/Runner/SelectionPlugin'),
    );
    expect(
      Directory('Sources').existsSync()
          ? Directory(
              'Sources',
            ).listSync(recursive: true).whereType<File>().toList()
          : const <File>[],
      isEmpty,
    );
    expect(File('Package.swift').existsSync(), isFalse);
  });

  test('desktop releases provide signed one-click native updates', () {
    final String workflow = File(
      '.github/workflows/release.yml',
    ).readAsStringSync();
    final String macInfo = File('macos/Runner/Info.plist').readAsStringSync();
    final String macProject = File(
      'macos/Runner.xcodeproj/project.pbxproj',
    ).readAsStringSync();
    final String macUpdater = File(
      'macos/Runner/DingDongUpdater.swift',
    ).readAsStringSync();
    final String windowsMain = File(
      'windows/runner/main.cpp',
    ).readAsStringSync();
    final String windowsUpdater = File(
      'windows/runner/application_updater.cpp',
    ).readAsStringSync();
    final String windowsCmake = File(
      'windows/runner/CMakeLists.txt',
    ).readAsStringSync();

    expect(macInfo, contains('SUFeedURL'));
    expect(macInfo, contains('SUPublicEDKey'));
    expect(macProject, contains('version = 2.9.4;'));
    expect(macUpdater, contains('SPUUpdater'));
    expect(macUpdater, contains('showReadyToInstallAndRelaunch'));
    expect(workflow, contains('SPARKLE_PUBLIC_ED_KEY'));
    expect(workflow, contains('SPARKLE_PRIVATE_ED_KEY'));
    expect(workflow, contains('scripts/generate_sparkle_appcast.sh'));
    expect(workflow, contains(r'appcast-macos-${{ matrix.asset_arch }}.xml'));
    expect(File('scripts/setup_sparkle_keys.sh').existsSync(), isTrue);
    final String keySetup = File(
      'scripts/setup_sparkle_keys.sh',
    ).readAsStringSync();
    expect(
      keySetup.indexOf(
        r'"$temporary_root/bin/generate_keys" --account com.dingdongbuddy.app',
      ),
      lessThan(keySetup.indexOf(r'-x "$private_key_path"')),
    );

    expect(windowsMain, contains('VelopackApp::Build().Run()'));
    expect(windowsUpdater, contains('GithubSource'));
    expect(windowsUpdater, contains('DownloadUpdates'));
    expect(windowsUpdater, contains('WaitExitThenApplyUpdates'));
    expect(windowsUpdater, contains('kDingDongExitForUpdateMessage'));
    expect(windowsCmake, contains('DINGDONG_VELOPACK_VERSION "1.2.0"'));
    expect(windowsCmake, contains('velopack_libc.dll'));
    expect(workflow, contains('--channel "win"'));
  });

  test('local macOS upgrades prefer a generic stable signing identity', () {
    final String signer = File(
      'scripts/sign_macos_bundle.sh',
    ).readAsStringSync();
    final File setup = File('scripts/setup_macos_codesigning.sh');

    expect(setup.existsSync(), isTrue);
    expect(
      signer,
      contains('DINGDONG_LOCAL_SIGNING_IDENTITY:-DingDong Local Development'),
    );
    expect(signer, contains('find-identity'));
    expect(signer, contains('CODE_SIGN_IDENTITY'));
  });

  test(
    'release builds limit default-on statistics to lifecycle events with opt-out',
    () {
      final String pubspec = File('pubspec.yaml').readAsStringSync();
      final String main = File('lib/main.dart').readAsStringSync();
      final String settingsRepository = File(
        'lib/features/settings/data/settings_repository.dart',
      ).readAsStringSync();
      final String releaseSettings = File(
        'lib/features/settings/ui/release_settings_section.dart',
      ).readAsStringSync();
      final String englishArb = File('lib/l10n/app_en.arb').readAsStringSync();
      final String chineseArb = File('lib/l10n/app_zh.arb').readAsStringSync();
      final String telemetryDomain = File(
        'lib/features/telemetry/domain/lifecycle_telemetry.dart',
      ).readAsStringSync();
      final String telemetryController = File(
        'lib/features/telemetry/data/lifecycle_telemetry_controller.dart',
      ).readAsStringSync();
      final String worker = File(
        'device_link_relay/src/worker.js',
      ).readAsStringSync();
      final String migration = File(
        'device_link_relay/migrations/0001_lifecycle_telemetry.sql',
      ).readAsStringSync();
      final String releaseMetadata = File(
        'docs/dingdong-release.json',
      ).readAsStringSync();
      final String manualRegression = File(
        'docs/product/manual-regression.md',
      ).readAsStringSync();
      final String workflow = File(
        '.github/workflows/release.yml',
      ).readAsStringSync();

      expect(
        File('lib/platform/privacy_preserving_telemetry.dart').existsSync(),
        isFalse,
      );
      expect(pubspec, isNot(contains('aptabase')));
      expect(pubspec, isNot(contains('posthog')));
      expect(main, contains('LifecycleTelemetryController'));
      expect(main, contains('disabled: appDataPaths.development'));
      expect(main, contains('lifecycleTelemetryController.setEnabled('));
      expect(main, isNot(contains('showLifecycleTelemetryConsentPrompt')));
      expect(main, isNot(contains('telemetry.track')));
      expect(settingsRepository, contains("value != 'disabled'"));
      expect(
        releaseSettings,
        contains(
          '.onByDefaultSendsOneEventAfterInstallationOrAVersion_153fb4ab',
        ),
      );
      expect(englishArb, contains('"On by default.'));
      expect(chineseArb, contains('"默认开启。'));
      expect(
        File(
          'lib/features/settings/ui/lifecycle_telemetry_consent_dialog.dart',
        ).existsSync(),
        isFalse,
      );
      expect(
        telemetryDomain,
        contains('enum LifecycleTelemetryEventKind { install, upgrade }'),
      );
      expect(telemetryController, isNot(contains('Timer.periodic')));
      expect(worker, contains('crypto.subtle.sign("HMAC"'));
      expect(migration, contains('installation_hash TEXT'));
      expect(migration, isNot(matches(RegExp(r'\n\s+installation_id\s'))));
      expect(migration, isNot(contains('ip_address')));
      expect(workflow, isNot(contains('APTABASE_APP_KEY')));
      expect(releaseMetadata.toLowerCase(), isNot(contains('aptabase')));
      expect(manualRegression.toLowerCase(), isNot(contains('aptabase')));
    },
  );

  test('GitHub feedback forms require a privacy check', () {
    final String bugForm = File(
      '.github/ISSUE_TEMPLATE/bug-report.yml',
    ).readAsStringSync();
    final String featureForm = File(
      '.github/ISSUE_TEMPLATE/feature-request.yml',
    ).readAsStringSync();

    expect(bugForm, contains('Privacy check'));
    expect(bugForm, contains('required: true'));
    expect(featureForm, contains('Privacy check'));
    expect(featureForm, contains('required: true'));
  });

  test('macOS runtime preserves legacy data and loopback access', () {
    for (final String path in <String>[
      'macos/Runner/DebugProfile.entitlements',
      'macos/Runner/Release.entitlements',
    ]) {
      final String entitlements = File(
        path,
      ).readAsStringSync().replaceAll('\r\n', '\n');
      expect(
        entitlements,
        contains('<key>com.apple.security.app-sandbox</key>\n\t<false/>'),
      );
      expect(entitlements, contains('com.apple.security.network.server'));
      expect(entitlements, contains('com.apple.security.network.client'));
      expect(entitlements, contains('<true/>'));
    }
  });

  test('macOS explains protected-folder access for local Skill imports', () {
    final String infoPlist = File('macos/Runner/Info.plist').readAsStringSync();

    expect(infoPlist, contains('<key>NSDocumentsFolderUsageDescription</key>'));
    expect(infoPlist, contains('<key>NSDesktopFolderUsageDescription</key>'));
    expect(infoPlist, contains('<key>NSDownloadsFolderUsageDescription</key>'));
    expect(infoPlist, contains('install complete local Agent Skill packages'));
  });

  test('tray and display plugins share one multi-monitor coordinate space', () {
    final String trayPlugin = File(
      'packages/tray_manager/macos/tray_manager/Classes/TrayManagerPlugin.swift',
    ).readAsStringSync();

    expect(trayPlugin, contains('NSScreen.screens[0].frame'));
    expect(trayPlugin, isNot(contains('NSScreen.main!.frame')));
  });

  test('macOS does not reframe its already borderless main window', () {
    final String mainWindow = File(
      'macos/Runner/MainFlutterWindow.swift',
    ).readAsStringSync();
    final String gateway = File(
      'lib/platform/plugin_desktop_shell_gateway.dart',
    ).readAsStringSync();

    expect(mainWindow, contains('self.styleMask = [.borderless, .resizable]'));
    expect(gateway, isNot(contains('await windowManager.setAsFrameless();')));
  });

  test('macOS moves one transient popup into the active Space', () {
    final String mainWindow = File(
      'macos/Runner/MainFlutterWindow.swift',
    ).readAsStringSync();

    expect(mainWindow, contains('.moveToActiveSpace'));
    expect(mainWindow, isNot(contains('.canJoinAllSpaces')));
  });

  test('vendored macOS window manager never force unwraps titlebar views', () {
    final String pubspec = File('pubspec.yaml').readAsStringSync();
    final String windowManager = File(
      'packages/window_manager/macos/window_manager/Sources/window_manager/WindowManager.swift',
    ).readAsStringSync();

    expect(pubspec, contains('path: packages/window_manager'));
    expect(windowManager, contains('?.superview?.superview'));
    expect(
      windowManager,
      isNot(contains('standardWindowButton(.closeButton)?.superview)!')),
    );
  });

  test('macOS window calls initialize the native window before dispatch', () {
    final String plugin = File(
      'packages/window_manager/macos/window_manager/Sources/window_manager/WindowManagerPlugin.swift',
    ).readAsStringSync();
    final int handle = plugin.indexOf('public func handle');
    final int initialize = plugin.indexOf('ensureInitialized()', handle);
    final int dispatch = plugin.indexOf('switch (methodName)', handle);

    expect(handle, greaterThanOrEqualTo(0));
    expect(initialize, greaterThan(handle));
    expect(dispatch, greaterThan(initialize));
  });

  test('resource manager can show before a hidden engine renders a frame', () {
    final mainSource = File('lib/main_resource_window.dart').readAsStringSync();
    final functionStart = mainSource.indexOf(
      'Future<void> _runResourceManagerWindow',
    );
    final functionEnd = mainSource.indexOf(
      'Future<ResourceManagerApp> _loadResourceManager',
    );
    expect(functionStart, greaterThanOrEqualTo(0));
    expect(functionEnd, greaterThan(functionStart));
    final bootstrap = mainSource.substring(functionStart, functionEnd);
    final configureWindow = bootstrap.indexOf(
      'await windowManager.waitUntilReadyToShow(',
    );
    final mountFlutter = bootstrap.indexOf('runApp(');
    final showWindow = bootstrap.indexOf('await windowManager.show();');
    final focusWindow = bootstrap.indexOf('await windowManager.focus();');

    expect(configureWindow, greaterThanOrEqualTo(0));
    expect(mountFlutter, greaterThan(configureWindow));
    expect(showWindow, greaterThan(mountFlutter));
    expect(focusWindow, greaterThan(showWindow));
    expect(bootstrap, contains('ResourceManagerStartup('));
    expect(bootstrap, isNot(contains('endOfFrame')));
  });
}

String _normalizeLineEndings(String value) {
  return value.replaceAll('\r\n', '\n').replaceAll('\r', '\n');
}
