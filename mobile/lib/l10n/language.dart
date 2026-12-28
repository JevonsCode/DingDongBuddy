/// All app-owned labels, including those used in the background isolate.
/// Pass the original clipboard contents, host names and alert messages through
/// unchanged. No text obtained from a desktop is used as a translation key.
enum DingLanguage {
  zh,
  en;

  static DingLanguage parse(Object? code) => code == 'en' ? en : zh;

  bool get isEnglish => this == en;

  // Shared
  String get language => isEnglish ? 'Language' : '界面语言';
  String get savedLanguageError =>
      isEnglish ? 'Couldn’t save your language. Try again.' : '无法保存界面语言，请重试';
  String get chooseLanguage => isEnglish ? 'Choose a language' : '选择界面语言';
  String get languageHint => isEnglish
      ? 'This changes the app and alert labels on this phone. Your content stays in its original language.'
      : '只影响这台手机的界面和通知，不翻译原始内容。';
  String get simplifiedChinese => isEnglish ? '简体中文' : '简体中文';
  String get englishName => isEnglish ? 'English' : 'English';
  String get cancel => isEnglish ? 'Cancel' : '取消';
  String get confirm => isEnglish ? 'Continue' : '继续';
  String get back => isEnglish ? 'Back' : '返回';
  String get close => isEnglish ? 'Close' : '关闭';
  String get save => isEnglish ? 'Save' : '保存';
  String get clear => isEnglish ? 'Clear' : '清除';
  String get all => isEnglish ? 'All' : '全部';
  String get search => isEnglish ? 'Search' : '搜索';
  String get clearSearch => isEnglish ? 'Clear search' : '清除搜索';
  String get resetFilters => isEnglish ? 'Show all' : '显示全部';
  String get clipboard => isEnglish ? 'Clipboard' : '剪贴板';
  String get alerts => isEnglish ? 'AI alerts' : 'AI 提醒';
  String get searchClips =>
      isEnglish ? 'Search text, files or sources' : '搜索内容、文件名或来源';
  String get searchTasks =>
      isEnglish ? 'Search chats, projects or tasks' : '搜索会话、项目或任务';
  String get settings => isEnglish ? 'Device settings' : '设备设置';
  String get encrypted => isEnglish ? 'End-to-end encrypted' : '端到端加密';
  String get thisComputer => isEnglish ? 'This computer' : '这台电脑';
  String get unknownComputer => isEnglish ? 'DingDong computer' : 'DingDong 电脑';
  String get androidPhone => isEnglish ? 'Android phone' : 'Android 手机';
  String get online => isEnglish ? 'Online' : '在线';
  String get offline => isEnglish ? 'Offline' : '离线';
  String get connecting => isEnglish ? 'Connecting' : '连接中';
  String get disconnected => isEnglish ? 'Disconnected' : '已断开';
  String get waitingForHost => isEnglish ? 'Waiting for computer' : '等待电脑上线';
  String get movedConnection => isEnglish ? 'Connected elsewhere' : '已在其他地方连接';
  String get tapToRecover =>
      isEnglish ? 'Connected elsewhere. Tap to restore here.' : '连接已转移，轻点在此恢复';
  String get tapToReconnect =>
      isEnglish ? 'Disconnected. Tap to reconnect.' : '已断开，轻点重新连接';
  String get enableNotifications =>
      isEnglish ? 'Enable notifications to get alerts' : '开启系统通知，及时收到提醒';

  // Pairing
  String get connectingComputer =>
      isEnglish ? 'Connecting to your computer' : '正在连接电脑';
  String get opening => isEnglish ? 'Opening DingDong' : '正在打开 DingDong';
  String get help => isEnglish ? 'Pairing help' : '连接帮助';
  String get intro => isEnglish ? 'Connect your computer' : '连接你的电脑';
  String get invalidLink => isEnglish ? 'Unrecognized link' : '没能识别连接链接';
  String get repairTitle =>
      isEnglish ? 'Pair this computer again?' : '重新配对这台电脑？';
  String get confirmPairing =>
      isEnglish ? 'Connect to this computer?' : '连接这台电脑？';
  String get pairIntro => isEnglish
      ? 'Scan the code in Devices on your computer to share text and files and get AI alerts.'
      : '在电脑端的「设备」里打开配对码，\n扫码互传文字和文件，接收 AI 提醒。';
  String get invalidHint => isEnglish
      ? 'Copy the full link from Devices on your computer or scan the code again.'
      : '请在电脑的「设备」里复制完整链接，或重新扫描配对码。';
  String get replaceWarning => isEnglish
      ? 'This replaces your connection and clears this computer’s alerts, stars and settings from your phone.'
      : '这会替换原来的连接，并清除手机上这台电脑的提醒记录、收藏和设置。';
  String get connectHint => isEnglish
      ? 'Share clipboard items and files, and get AI alerts from this computer.'
      : '连接后可以互传剪贴板内容和文件，\n手机也会收到这台电脑的 AI 提醒。';
  String get phoneName => isEnglish ? 'Name this phone' : '这台手机的名称';
  String get scanQr => isEnglish ? 'Scan QR code' : '扫描二维码';
  String get pasteLink => isEnglish ? 'Paste pairing link' : '粘贴连接链接';
  String get repair => isEnglish ? 'Pair again' : '重新配对';
  String get connect => isEnglish ? 'Connect' : '连接';
  String get trust =>
      isEnglish ? 'Only pair with computers you trust' : '端到端加密  ·  仅连接你信任的电脑';
  String get stepOpen => isEnglish
      ? 'Open Devices in DingDong on your computer.'
      : '打开电脑端 DingDong 的「设备」。';
  String get stepShow => isEnglish
      ? 'Choose Connect phone to show the QR code.'
      : '选择连接手机，显示配对二维码。';
  String get stepScan => isEnglish
      ? 'Scan the code, check the computer name, then connect.'
      : '手机扫码，核对电脑名称后连接。';
  String get helpTitle =>
      isEnglish ? 'Where is the pairing code?' : '在哪里找到配对码？';
  String get helpFallback => isEnglish
      ? 'Can’t scan? Copy the pairing link on your computer, send it to yourself, then paste it here. Keep codes and links private.'
      : '无法扫码时，可以复制电脑上的连接链接，发给自己后在这里粘贴。请勿向他人分享配对码或链接。';
  String get pasteShort => isEnglish ? 'Paste link' : '粘贴链接';
  String get scanToPair => isEnglish ? 'Scan code' : '扫码连接';
  String get pasteHint => isEnglish
      ? 'Copy the link from Devices on your computer and paste it here. Keep this pairing link private.'
      : '在电脑的「设备」里复制连接链接，发给自己后粘贴到这里。链接仅用于配对，请勿分享。';
  String get invalidField => isEnglish
      ? 'Copy the complete link from your computer and try again.'
      : '无法识别链接。请在电脑上重新复制完整链接。';
  String get pairingLink => isEnglish ? 'Pairing link' : '连接链接';
  String get clearLink => isEnglish ? 'Clear link' : '清除链接';
  String get noConnectionStatus => isEnglish
      ? 'Still connecting. Check that DingDong can run in the background.'
      : '暂时没收到连接状态，请检查手机的后台运行权限';
  String get permissionHelp => isEnglish
      ? 'Check the notification permissions for DingDong.'
      : '请检查手机上的 DingDong 和系统通知权限';
  String get wrongCode => isEnglish
      ? 'This isn’t a DingDong pairing code.'
      : '这个二维码不是 DingDong 连接码';
  String get scanUnavailable => isEnglish
      ? 'Scanner unavailable. Try a pairing link.'
      : '无法打开扫码，可以改用连接链接';
  String get switchDevice => isEnglish ? 'Switch computer' : '切换电脑';
  String get deviceIsolation => isEnglish
      ? 'Each computer has its own clipboard, alerts, stars and drafts.'
      : '每台电脑的剪贴板、提醒、收藏和草稿独立显示。';
  String get connectionPrivacy => isEnglish
      ? 'End-to-end encrypted. The relay doesn’t store clipboard items, files or AI alerts.'
      : '端到端加密，中继不保存剪贴板、文件或 AI 提醒内容。';
  String get scanToAdd => isEnglish ? 'Scan to add' : '扫码添加';

  // Clipboard
  String get starred => isEnglish ? 'Starred' : '收藏';
  String get text => isEnglish ? 'Text' : '文本';
  String get links => isEnglish ? 'Links' : '链接';
  String get code => isEnglish ? 'Code' : '代码';
  String get files => isEnglish ? 'Files' : '文件';
  String get file => isEnglish ? 'File' : '文件';
  String get command => isEnglish ? 'Command' : '命令';
  String get path => isEnglish ? 'Path' : '路径';
  String get image => isEnglish ? 'Image' : '图片';
  String get emptyClips => isEnglish ? 'Nothing received yet' : '还没收到内容';
  String get emptyStars => isEnglish ? 'No starred items yet' : '暂时没有收藏';
  String get noMatches => isEnglish ? 'No matching items' : '没有匹配的内容';
  String get clipHint => isEnglish
      ? 'Send text or files from your computer, or enable automatic sharing there.'
      : '从电脑发送文字或文件，或在电脑端开启自动发送。';
  String get starHint => isEnglish
      ? 'Tap a star to save a bookmark on this phone.'
      : '点星标收藏。手机只保存标记。';
  String get searchHint =>
      isEnglish ? 'Try another search or switch to All.' : '试试其他关键词，或切换到全部分类。';
  String get sensitive => isEnglish ? 'Sensitive item' : '敏感内容';
  String get privateHint =>
      isEnglish ? 'This item stays on your computer.' : '此内容仅保留在电脑上';
  String get unavailable => isEnglish ? 'Item unavailable' : '内容不可用';
  String get copy => isEnglish ? 'Copy' : '复制';
  String get tooLarge => isEnglish ? 'File too large' : '文件过大';
  String get fetching => isEnglish ? 'Downloading' : '获取中';
  String get download => isEnglish ? 'Download' : '下载';
  String get previewHint => isEnglish
      ? 'This is a preview. Copy to get the full content.'
      : '这里显示的是预览，复制时会取完整内容。';
  String get copyAll => isEnglish ? 'Copy full content' : '复制完整内容';
  String get expandText => isEnglish ? 'Show full text' : '展开全文';
  String get textExcerpt => isEnglish ? 'Excerpt' : '正文节选';
  String get fullText => isEnglish ? 'Full text' : '完整正文';
  String get collapseText => isEnglish ? 'Show preview' : '收起全文';
  String get fullUnavailable =>
      isEnglish ? 'Couldn’t load the text. Try again.' : '暂时无法读取全文，请重试。';
  String get searchingText => isEnglish ? 'Searching full text' : '正在搜索全文';
  String get searchUnavailable =>
      isEnglish ? 'Full-text search is unavailable. Retry' : '暂时无法搜索全文，点按重试';
  String get unstar => isEnglish ? 'Unstar' : '取消收藏';
  String get star => isEnglish ? 'Star item' : '收藏此条';
  String get protected => isEnglish ? 'Protected' : '受保护';
  String get chooseFile => isEnglish ? 'Choose file' : '选择文件';
  String get typeText => isEnglish ? 'Enter text' : '输入文字';
  String get compose => isEnglish ? 'Send text or a file' : '发送文字或文件';
  String get resumeDraft => isEnglish ? 'Continue draft' : '继续编辑草稿';
  String get foldComposer => isEnglish ? 'Hide composer' : '收起输入框';
  String get sending => isEnglish ? 'Sending' : '发送中';
  String get removeFile => isEnglish ? 'Remove file' : '移除文件';
  String get noFileAccess =>
      isEnglish ? 'Can’t read this file right now.' : '暂时无法读取这个文件';
  String get fileLimit => isEnglish ? 'File exceeds 25 MB.' : '文件超过 25 MB';
  String get fileRetry =>
      isEnglish ? 'Can’t read this file. Choose another.' : '无法读取文件，请重新选择';
  String get copied => isEnglish ? 'Copied' : '已复制';
  String get clipboardError =>
      isEnglish ? 'Couldn’t copy to the clipboard.' : '无法写入系统剪贴板';

  // Reminders
  String get pending => isEnglish ? 'Pending' : '待处理';
  String get offlineAlerts => isEnglish ? 'Missed' : '离线期间';
  String get noOfflineAlerts =>
      isEnglish ? 'No unread offline alerts' : '没有未读的离线提醒';
  String get offlineAlertHint => isEnglish
      ? 'Choose All to see the other alerts from this computer.'
      : '切回「全部」，查看这台电脑的其他提醒。';
  String get unread => isEnglish ? 'Unread' : '未读';
  String get running => isEnglish ? 'Running' : '运行中';
  String get onlyClips => isEnglish
      ? 'Clipboard only. This computer paused new AI alerts.'
      : '仅剪贴板模式 · 这台电脑已暂停发送新的 AI 提醒。';
  String get markPage => isEnglish ? 'Mark read' : '本页已读';
  String get markAll => isEnglish ? 'Mark all read' : '全部已读';
  String get markRequest => isEnglish ? 'Mark as read' : '标为已读';
  String get resolvedRequest => isEnglish ? 'Handled' : '已处理';
  String get submittedRequest => isEnglish ? 'Waiting for confirmation' : '确认中';
  String get snoozeRequest => isEnglish ? 'Remind in 10 min' : '10 分钟后提醒';
  String get snoozedRequest => isEnglish ? 'Snoozed' : '已延后';
  String get viewRequest => isEnglish ? 'View request' : '查看请求';
  String get requestRead => isEnglish ? 'Read' : '已读';
  String get searchOnly =>
      isEnglish ? 'Read-only search preview' : '搜索预览，不改变已读状态';
  String pendingRequests(int count) =>
      isEnglish ? '$count pending' : '$count 条待处理';
  String get noThreads => isEnglish ? 'No matching chats' : '没有匹配的会话';
  String get noPending => isEnglish ? 'Nothing pending' : '没有待处理的会话';
  String get readAll => isEnglish ? 'All caught up' : '提醒都读完了';
  String get idle => isEnglish ? 'No tasks running' : '现在没有运行中的任务';
  String get quiet => isEnglish ? 'No alerts yet' : '这里很安静';
  String get taskSearchHint =>
      isEnglish ? 'Try another keyword or a project name.' : '换个关键词，或试试搜索项目名。';
  String get threadHint => isEnglish
      ? 'Alerts from the same chat stay together. Open a chat to see its history.'
      : '同一会话的多次提醒会合在一起，点开就能回看全过程。';
  String get resumeHint => isEnglish
      ? 'New updates bring chats back to the top.'
      : '有新进展时，叮咚会把消息放回会话顶部。';
  String get allowBackground =>
      isEnglish ? 'Reduce delays when locked' : '允许后台运行，减少锁屏延迟';
  String get task => isEnglish ? 'Current task' : '当前任务';
  String get completed => isEnglish ? 'Completed' : '已完成';
  String get matchedHistory => isEnglish ? 'Match in history' : '匹配历史记录';
  String get details => isEnglish ? 'Details' : '详情';
  String get alertDetails => isEnglish ? 'Alert details' : '提醒详情';
  String get matched => isEnglish ? 'Search match' : '匹配搜索';
  String get timingInfo => isEnglish ? 'Timing' : '时间信息';
  String get sentAt => isEnglish ? 'Sent at' : '发出于';
  String get doneAt => isEnglish ? 'Finished at' : '完成于';
  String get unrecorded => isEnglish ? 'Not recorded' : '未记录';
  String get underSecond => isEnglish ? 'Under 1 second' : '不足 1 秒';

  // Settings
  String get removed => isEnglish ? 'Computer removed' : '这台电脑已移除';
  String get nickname => isEnglish ? 'Nickname' : '电脑备注';
  String get useHostName => isEnglish ? 'Use computer name' : '跟随电脑名称';
  String get hostAlerts =>
      isEnglish ? 'Alerts from this computer' : '接收这台电脑的提醒';
  String get hostClipboardOnly =>
      isEnglish ? 'Clipboard only on this computer' : '电脑端已开启仅剪贴板模式';
  String get vibrate => isEnglish ? 'Vibration preference' : '振动偏好';
  String get systemVibration => isEnglish
      ? 'Synced to the computer. Android controls phone vibration.'
      : '偏好同步到电脑，手机振动由系统控制';
  String get reconnect => isEnglish ? 'Reconnect' : '重新连接';
  String get disconnect => isEnglish ? 'Disconnect' : '断开连接';
  String get phoneWide =>
      isEnglish ? 'Notifications · All computers' : '手机通知 · 所有电脑';
  String get notifications => isEnglish ? 'Phone notifications' : '手机通知';
  String get stillSyncs =>
      isEnglish ? 'The inbox still syncs when off' : '关闭后仍会同步列表';
  String get grantAccess => isEnglish
      ? 'Turn this on to grant notification permission'
      : '需要系统通知权限，打开开关授权';
  String get onCompletion => isEnglish ? 'Task completed' : '完成时提醒';
  String get onAttention => isEnglish ? 'Action required' : '需要你处理时提醒';
  String get systemTest => isEnglish ? 'System & tests' : '系统与测试';
  String get sound => isEnglish ? 'Sound & vibration' : '铃声与振动';
  String get soundHint =>
      isEnglish ? 'Adjust each type of alert separately' : '分别设置两类通知的铃声与振动';
  String get background => isEnglish ? 'Background activity' : '后台运行';
  String get allowAutostart =>
      isEnglish ? 'Allowed. Check that autostart is on.' : '已允许，请确认自启动已打开';
  String get canRun => isEnglish ? 'Allowed to run in background' : '已允许后台运行';
  String get mayDelay =>
      isEnglish ? 'Alerts may be delayed while locked' : '系统可能在锁屏后延迟提醒';
  String get test => isEnglish ? 'Test alerts' : '测试提醒';
  String get testHint => isEnglish
      ? 'Check sound, vibration and the lock screen'
      : '在本机检查响铃、振动和锁屏显示';
  String get remove => isEnglish ? 'Remove computer' : '删除设备';
  String get off => isEnglish ? 'Phone notifications are off' : '手机通知已关闭';
  String get denied =>
      isEnglish ? 'Notification permission denied' : '系统未允许 DingDong 通知';
  String get muted => isEnglish ? 'Updates the inbox silently' : '只更新列表，不响铃';
  String get blocked =>
      isEnglish ? 'Off in Android. Tap to manage.' : '系统已关闭，轻点前往设置';
  String get ring => isEnglish ? 'Sound configured' : '已设置铃声';
  String get channelUnknown => isEnglish ? 'Managed by Android' : '由系统控制';
  String get mutedComputer => isEnglish ? 'Muted for this computer' : '这台电脑已静音';
  String get testPermission =>
      isEnglish ? 'Allow notifications before testing' : '测试前请允许系统通知';
  String get silent => isEnglish ? 'Muted by Android' : '系统已静音';
  String get enableInSystem => isEnglish
      ? 'Enable DingDong notifications in Android settings.'
      : '请在系统设置里打开 DingDong 通知';
  String get testNote => isEnglish
      ? 'Send a test notification to this phone only. Tests ignore in-app alert switches. Android notification settings still apply.'
      : '只在这台手机上发一条测试通知。应用内的提醒开关不会影响测试，系统通知设置仍然生效。';
  String get testCompletion => isEnglish ? 'Test completion alert' : '测试完成提醒';
  String get testAttention => isEnglish ? 'Test action alert' : '测试待处理提醒';
  String get manageCompletion =>
      isEnglish ? 'Completion alert settings' : '打开完成提醒设置';
  String get manageAttention =>
      isEnglish ? 'Action alert settings' : '打开待处理提醒设置';
  String get removeTitle => isEnglish ? 'Remove this computer?' : '删除这台电脑？';
  String get reduceDelay =>
      isEnglish ? 'Reduce lock screen delays' : '减少锁屏后的提醒延迟';
  String get batteryStep => isEnglish
      ? 'Set battery usage for DingDong to Unrestricted.'
      : '将 DingDong 的电池优化设置为不受限制。';
  String get autoStartStep => isEnglish
      ? 'Allow DingDong in Autostart settings.'
      : '在“自启动管理”里打开 DingDong。';
  String get powerStep => isEnglish
      ? 'Go to App info → Battery saver and choose No restrictions.'
      : '在应用详情 → 省电策略里选择“无限制”。';
  String get battery => isEnglish ? 'Battery options' : '电池优化';
  String get start => isEnglish ? 'Autostart' : '自启动';
  String get appInfo => isEnglish ? 'App info' : '应用详情';
  String get power => isEnglish ? 'Open battery saver' : '打开省电策略';
  String get connected => isEnglish ? 'Connected' : '已连接';
  String get manualDisconnect => isEnglish ? 'Disconnected manually' : '已手动断开';
  String get otherDevice =>
      isEnglish ? 'Connected on another device' : '连接已转移到另一个设备';
  String get reconnecting => isEnglish ? 'Reconnecting' : '正在重新连接';
  String get immediate => isEnglish ? 'Alert transit under 1 s' : '提醒传输不足 1 秒';
  String get serviceStopped =>
      isEnglish ? 'Background service stopped' : '后台服务未运行';
  String get exampleNickname => isEnglish ? 'e.g. Home Mac' : '例如家里的 Mac';

  // Notifications
  String get connectionStatus => isEnglish ? 'Connection status' : '连接状态';
  String get starting => isEnglish ? 'Connecting to your computer…' : '正在连接电脑…';
  String get lateAlerts => isEnglish ? 'Delayed alerts' : '延迟送达的提醒';
  String get agentAttention => isEnglish ? 'Action required' : 'Agent 需要你处理';
  String get agentCompletion => isEnglish ? 'Task completed' : 'Agent 完成';
  String get agentDone => isEnglish ? 'Task completed' : 'Agent 完成啦';
  String get needsAttention => isEnglish ? 'Action required' : '需要你处理';
  String get caughtUp => isEnglish ? 'Received after reconnecting' : '连接恢复后补发';
  String get needsActionBody =>
      isEnglish ? 'Open AI alerts to continue.' : '请打开 Agent 提醒查看并继续处理。';
  String get doneBody => isEnglish ? 'The task is complete.' : '本轮任务已经完成。';
  String get offlinePeer => isEnglish ? 'Computer is offline.' : '电脑当前不在线';
  String get connectionChanged =>
      isEnglish ? 'Connection changed. Try again.' : '连接已经变化，请重试';
  String get textLimit => isEnglish
      ? 'Text exceeds 128 KB. Send it as a file.'
      : '文字超过 128 KB，请改为选择文件发送';
  String get rejected =>
      isEnglish ? 'The computer declined this request.' : '电脑拒绝了这次请求';
  String get testPhone => isEnglish ? 'Local test' : '本机测试';
  String get badPairingLink => isEnglish
      ? 'Invalid DingDong pairing link. Copy it again.'
      : '这不是有效的 DingDong 连接链接，请重新复制';
  String get operationFailed =>
      isEnglish ? 'Something went wrong. Try again.' : '操作失败，请重试';
  String get cannotSend =>
      isEnglish ? 'Can’t send while the computer is offline.' : '电脑离线，暂时不能发送';
  String get missingDownload => isEnglish
      ? 'The computer didn’t send this file. Try again later.'
      : '电脑没有发送这个文件，请稍后重试';
  String get interrupted =>
      isEnglish ? 'Download interrupted. Try again.' : '下载中断，请重试';
  String get incomplete =>
      isEnglish ? 'Incomplete file. Download it again.' : '文件不完整，请重新下载';
  String get testActionBody => isEnglish
      ? 'Test alert · Waiting for your approval.'
      : '测试：Agent 正在等待你的确认。';
  String get testDoneBody =>
      isEnglish ? 'Test alert · The task is complete.' : '测试：本轮任务已经完成。';
  String get noComputer => isEnglish ? 'No computer connected' : '未连接电脑';
  String get waiting => isEnglish ? 'Waiting for your computer…' : '等待电脑上线…';
  String get saveError =>
      isEnglish ? 'Couldn’t save the file. Try again.' : '保存失败，请重试';
  String get linkKind => isEnglish ? 'Link' : '链接';
  String notificationTask(String task) =>
      isEnglish ? 'Task · $task' : '任务：$task';
  String get shortChinese => isEnglish ? '中文' : '中文';

  // Counts
  String clipCount(int n) => isEnglish ? 'Recent  $n' : '最近收到  $n';
  String matches(int n) =>
      isEnglish ? (n == 1 ? '1 match' : '$n matches') : '匹配 $n 条';
  String lastSync(String time) => isEnglish ? 'Synced $time' : '同步于 $time';
  String deviceLabel(String name, String status) =>
      isEnglish ? '$name, $status. Switch computer' : '$name，$status，切换电脑';
  String unreadCount(int n) =>
      isEnglish ? (n == 1 ? '1 unread chat' : '$n unread chats') : '$n 个未读会话';
  String items(int n) => isEnglish ? (n == 1 ? '1 item' : '$n items') : '$n 条';
  String sendTo(String name) => isEnglish ? 'Send to $name' : '发送到 $name';
  String offlineDraft(String name) =>
      isEnglish ? 'Connect to $name to send' : '$name 未连接，连上后才能发送';
  String sentPercent(int n) => isEnglish ? '$n% sent' : '已发送 $n%';
  String chatCount(int n) =>
      isEnglish ? (n == 1 ? '1 chat' : '$n chats') : '$n 个会话';
  String runStart(String time) => isEnglish ? 'Started $time' : '$time 开始';
  String delay(String duration) =>
      isEnglish ? '$duration late' : '延迟 $duration送达';
  String threadCount(int n) =>
      isEnglish ? (n == 1 ? '1 update' : '$n updates') : '$n 条记录';
  String timeline(int n) => isEnglish ? 'Timeline · $n updates' : '会话记录 · $n 条';
  String taskLabel(String task) => isEnglish ? 'Task · $task' : '任务 · $task';
  String projectLabel(String project) =>
      isEnglish ? 'Project · $project' : '项目 · $project';
  String startLabel(String time) =>
      isEnglish ? 'Started at $time' : '开始于 $time';
  String durationLabel(String time) =>
      isEnglish ? 'Duration · $time' : '耗时 $time';
  String removeWarning(String name) => isEnglish
      ? 'Remove “$name” and clear its connection, alerts, stars and settings on this phone? You can scan again to reconnect.'
      : '删除“$name”后，手机会清除这台电脑的连接、提醒记录、收藏和设置。以后仍可重新扫码连接。';
  String lastReceived(String time) =>
      isEnglish ? 'Last contact $time' : '上次通信 $time';
  String lastDelayed(int minutes) =>
      isEnglish ? 'Alert transit ~$minutes min' : '提醒传输约 $minutes 分钟';
  String lastQuick(int seconds) =>
      isEnglish ? 'Alert transit ~$seconds s' : '提醒传输约 $seconds 秒';
  String nicknameHint(String name) => isEnglish
      ? 'Only on this phone. Leave blank to use “$name”.'
      : '仅在这台手机上显示。留空时显示电脑名「$name」。';
  String onlyHost(String name) =>
      isEnglish ? '$name only syncs the clipboard' : '$name 只同步剪贴板';
  String noHostAlerts(String name) =>
      isEnglish ? '$name isn’t sending this type of alert' : '$name 未推送此类提醒';
  String savedTo(String location) =>
      isEnglish ? 'Saved to $location' : '已保存到 $location';
  String received(String name) =>
      isEnglish ? 'Received from $name' : '收到“$name”发来的内容';
  String contentSent(String name) =>
      isEnglish ? 'Sent to $name' : '内容已发送到 $name';
  String fileSent(String name) =>
      isEnglish ? 'File sent to $name' : '文件已发送到 $name';
  String alertCount(int count) => isEnglish ? '$count updates' : '$count 条';
  String lateBy(String duration) =>
      isEnglish ? '$duration late' : '延迟 $duration';
  String missedActions(int n) => isEnglish
      ? (n == 1 ? '1 request while offline' : '$n requests while offline')
      : '离线期间有 $n 条需要你处理';
  String missedDone(int n) => isEnglish
      ? (n == 1 ? '1 completion while offline' : '$n completions while offline')
      : '离线期间有 $n 条 Agent 完成';
  String missedMore(int n) =>
      isEnglish ? 'Open DingDong for $n more' : '还有 $n 条，打开 DingDong 查看';
  String summaryOne(String name) =>
      isEnglish ? 'Connected to $name · Encrypted' : '已连接“$name” · 端到端加密';
  String summaryMany(int n) =>
      isEnglish ? '$n computers connected · Encrypted' : '已连接 $n 台电脑 · 端到端加密';
  String summarySome(int online, int total) => isEnglish
      ? 'Connected to $online of $total computers'
      : '已连接 $online / $total 台电脑';
  String yesterday(String time) => isEnglish ? 'Yesterday $time' : '昨天 $time';
  String shortDate(int m, int d, String time) =>
      isEnglish ? '$m/$d $time' : '$m月$d日 $time';
  String days(int n) => isEnglish ? '${n}d' : '$n 天';
  String hours(int n) => isEnglish ? '${n}h' : '$n 小时';
  String minutes(int n) => isEnglish ? '${n}m' : '$n 分';
  String minutesLong(int n) => isEnglish ? '$n min' : '$n 分钟';
  String seconds(int n) => isEnglish ? '${n}s' : '$n 秒';
}
