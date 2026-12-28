# 叮咚 2.0 Beta 1

本次提供 Windows x64 便携包。请解压整个文件夹后运行 `DingDong.exe`，保留同目录的 `assets`。若已启动其他 Rust 预览版，请先从托盘退出，避免重复监听剪贴板和提醒。

## 试用

- 在剪贴板里搜索文字、查看缩略图，按 Ctrl+Shift+J 拼接多条内容。
- 在资源库中选择本地文件夹，集中管理 Skills、提示词和工具。开始整理前，请先备份自有文件。
- 在动态里接入 Agent，按 Ctrl+Shift+I 查看待处理请求。同一会话的普通提问合并显示。支持会话进度回调的客户端确认你已回复后，电脑和配对手机会撤下旧提问。审批仍需单独处理。
- 在设备面板连接电脑或手机。请只给可信设备启用自动发送。手机预览版 0.4.7 主动发送的普通文本可直接在电脑粘贴。

## 数据与兼容性

Windows Beta 沿用 Rust 预览资料和配对，目录为 `%LOCALAPPDATA%\DingDong GPUI Preview\Rust-R10`。切换器里的 DEV 标记表示预览通道。建议退出应用后先备份该目录。1.12.0 用户可在设置中手动导入旧版资料。

Windows 便携包未签名。使用本机通知和剪贴板功能，无需安装开发工具。旧版安装包、主分支及稳定版更新渠道保持原样。

## 源码和验证范围

2.0 的 Rust 桌面工程位于 `desktop-rust/`，Android 伴侣位于 `mobile/`。仓库根目录的 Flutter 桌面工程供 1.x 维护使用。Windows 版本构建命令为 `cd desktop-rust` 后执行 `cargo build --locked --release --features preview --bin dingdong`。

本轮 Windows 测试覆盖本机双实例配对、重启重连、双向文本传输、原会话回复后的提醒撤销和重连状态。Android 自动化测试覆盖掉线恢复、通知合并和撤销。macOS 原生验收、小米 13 Ultra 锁屏通知时延及跨真机同步仍待确认。本次没有发布 macOS 安装包或 Android 调试签名 APK。

[反馈问题](https://github.com/JevonsCode/DingDongBuddy/issues)时请注明版本、系统和复现步骤，隐藏剪贴板内容、密钥及配对码。
