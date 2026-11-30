# DingDong 1.12.0 Manual Regression Checklist

## 1.12.0 stable

- Verify build 106 and PWA shell 82.
- Open a clipboard image from its thumbnail. Confirm the detail shows the image and a missing file still shows its path.
- With session grouping off, send three reminders to the same chat. Open one and verify the other two retain their unread state. Replay one delivery and verify the count stays at three.

## Beta 3 (1.12.0-beta.3)

- Take ten Lark screenshots and ten macOS ⌃⇧⌘4 screenshots to the clipboard;
  each one appears in clipboard history.
- A tool that clears the clipboard and writes the image up to 3 s later is
  still captured; a newer copy during that wait wins.
- Verify desktop version 1.12.0-beta.3, build 105, and PWA shell 81.

## Beta 2 feedback (1.12.0-beta.2)

- With reminders on a paired phone, turn clipboard-only on and off again: the
  phone keeps its reminder list; only running tasks clear.
- Expand a long reminder card: icon, repeat count, time and open action stay
  where they were; the full reply opens below the header row.
- The source-computer filter in the clipboard popup and manager looks like the
  other filter chips and still filters by computer.
- Plugins shows Screenshot and selection tools only; MCP tools/list has no Jev.
- Verify desktop version 1.12.0-beta.2, build 104, and PWA shell 80.

## Clipboard-only mode and reminder delivery (1.12.0-beta.1)

- Fresh profile: the first-launch choice offers clipboard-only. Existing
  profiles stay in the full mode. Toggle the mode in Settings with the popup,
  Resource Manager and Devices windows open; each updates without a restart,
  and the mode survives a restart.
- In clipboard-only mode, use clipboard history, search, quick paste and
  sharing with a paired computer and phone. Trigger Agent reminders: neither
  the computer nor the phone rings, phones stop listing running tasks, and
  Agents cannot read clipboard text. Switch back: reminder sounds, phone push
  rules and the Agent list return unchanged.
- Resource Manager with an unsaved edit: turning the mode on from Settings
  asks before discarding the draft.
- Phone (Android app and PWA): turn off one reminder kind. The computer still
  lists it in the Agent tab without a notification or Web Push; the settings
  row explains why each kind will or will not ring.
- Expand a reminder notification on the phone and a reminder card on the
  computer: the request to the user comes first and the full reply follows.
- Suspend DingDong or sleep the computer, send a reminder, then resume: the
  reminder shows its original time and plays no sound. Keep a phone offline,
  send reminders, reconnect: one quiet summary lists them.
- Switch the phone between Wi-Fi and mobile data: it reconnects within a few
  seconds and keeps receiving reminders.
- Mac with a notch: with the DingDong icon visible in the menu bar, hovering
  the notch shows no bubble; with the icon hidden, the bubble appears.
- Android app: set a remark for a computer; the header, switcher and
  notification titles use it. Open settings on a small screen: the close
  button and the bottom actions stay in place while the rows scroll.
- Reminder cards on the phone use the reminder colors shown on the desktop.
- Interrupt an Agent turn (no Stop hook): its running entry disappears when
  the session restarts or resumes, and after 12 hours at the latest.
- Verify desktop version 1.12.0-beta.1, build 103, and PWA shell 79 in the
  published prerelease, the beta block of the update metadata, and an
  unchanged stable 1.11.19 latest release.

## Computer discovery and resource import rules (1.11.19)

- Pair two computers on routed subnets by code. Verify a previously paired
  computer reconnects with a stale saved IP and can exchange text and files.
- Share a resource with directory and repository conditions. Verify the export
  omits the directory, the import lists the affected resource, and cancellation
  leaves the library untouched. Confirm an imported resource stays disabled
  and retains its portable conditions.
- Verify desktop version 1.11.19, build 102, and PWA shell 77 in published
  packages and update metadata.

## Resource Manager and library bundles (1.11.18)

- Open Resource Manager from a fresh desktop profile. Verify the library loads,
  or the window shows a retry action if its data cannot be read.
- Open the Source Computer menu in light and dark themes. Verify it matches
  its button width and marks the current selection.
- Select some resources and export JSON. Import that file and install a subset.
  Verify the unselected entries do not enter the library.
- Send selected resources to a paired computer. Open Received resources on
  the destination and install a subset. Verify unselected online URLs are not
  fetched and existing resources are preserved.
- Verify desktop version 1.11.18, build 101, and PWA shell 76 in published
  packages and update metadata.

## Clipboard history by source computer (1.11.17)

- Receive a clipboard item from a paired computer. In the clipboard popup and
  Resource Manager, select that computer and verify only its records appear.
- Add and clear the peer’s remark. Verify the option uses the remark when set
  and otherwise uses the peer’s computer name. Check that older records from
  the same device still match after either label changes.
- Open a list with no records from another computer and verify the filter
  is hidden.
- Verify desktop version 1.11.17, build 100, and PWA shell 75 in
  published packages and update metadata.

## Computer discovery names and local remarks (1.11.16)

- Edit the local computer name in Connect devices. Verify the new name
  appears on another computer during automatic discovery and IP lookup.
  Clear the name and check that discovery uses the default again.
- Edit a paired computer’s remark. Restart the app and reconnect to the
  peer. Verify the remark stays on this computer and can be cleared.
- Verify desktop version 1.11.16, build 99, and PWA shell 74 in
  published packages and update metadata.

## Nearby computer discovery with an offline saved device (1.11.15)

- Keep a saved computer offline with automatic reconnect active. Look for a
  second, reachable computer through Nearby computers and its private IP.
  Refresh a few times. Confirm the reachable computer remains discoverable and
  can be paired while the offline computer is still saved.
- Stop the discovery UDP socket during a test. Confirm it comes back without
  changing the TCP listener, active pairing code, or saved pairings.
- Verify desktop version 1.11.15, build 98, and PWA shell 73 in published
  packages and update metadata.

## Accessibility permission after a macOS update (1.11.14)

- Upgrade an ad hoc signed test app with an existing Accessibility entry to a
  build with a different signature. Open the DingDong permission helper and
  confirm the old entry disappears. Drag DingDong into System Settings once,
  turn on its switch, and confirm the helper closes when trust is granted.
- Repeat from Quick Paste and System Selection. Check that opening Settings
  with permission already granted retains the existing authorization.
- Verify desktop version 1.11.14, build 97, and PWA shell 72 across published
  packages and update metadata.

## Nearby computers on a direct link (1.11.13)

- Connect two Macs directly. Verify both show a `169.254.x.x` address on
  the wired interface. Open computer pairing on both and confirm the peer
  appears in Nearby computers without entering an IP.
- Generate a code on the peer, pair from the list, and verify the connection
  uses its wired address. Repeat discovery with a 1.11.12 peer.
- Verify desktop version 1.11.13, build 96, and PWA shell 71 across published
  packages and update metadata.

## Computer pairing by IP across private subnets (1.11.12)

- Put two updated computers on different, mutually reachable private IPv4
  subnets. Generate a code on one and search for its IP on the other. Select
  the result and pair with the correct six-digit code.
- Cancel or expire the code and confirm a fresh lookup cannot discover the
  computer. Check a wrong code, a public address and a blocked route.
- Restart both computers and reconnect using their saved addresses. Check
  clipboard sharing in both directions and the 25 MiB limit on routed file
  transfers. Check that a previously paired same-subnet device still discovers
  and reconnects without relying on the routed lookup.
- Verify desktop version 1.11.12, build 95, and PWA shell 70 across published
  packages and update metadata.

## Recent notification colors and batch count (1.11.11)

- Send one conversation a completion reminder and then an attention reminder; verify its recent card icon and border blend both colors in that order.
- Send a conversation several more reminders after reading it; verify the card shows +N for the new ones only, and hides it the next time the popup opens.
- Reopen the popup after reading a multi-color card; verify its border keeps a lighter blend while new cards stay stronger.

## Completion and attention reminder sounds (1.11.10)

- In Claude Code and Codex, finish a task with a plain report (including quoted UI labels or "not committed"); verify the completion sound plays.
- End a turn with a question, an approval request or a permission prompt; verify the attention sound plays and no completion sound follows for the same turn.
- Call dingdong_notify with an attention kind during a turn; verify the turn's Stop does not add a second, completion sound.
- Verify desktop version 1.11.10, build 93, and PWA shell 68 across published packages and update metadata.


## Phone app launcher and reconnect status (1.11.9)

- On Android with the DingDong PWA installed, open a desktop pairing QR link in Chrome. Verify "打开 DingDong App" opens the Android companion on its pairing screen, and that without the companion it explains the app was not found.
- Tap "继续在浏览器中使用" on a pairing link and verify the browser page opens the pairing confirmation; a new scan in a new tab offers the app again.
- Turn on airplane mode while connected in the PWA and the Android companion. Verify the status shows a small spinner ("连接中" / "等待电脑上线") without a banner or layout shift, and returns to online afterwards. A manual disconnect still shows the reconnect banner.
- Verify desktop version 1.11.9, build 92, and PWA shell 67 across published packages and update metadata.


## Claude Code task-tool permissions (1.11.8)

- In a test profile with an existing Claude Code connection, verify Agent connection center offers its configuration update and previews the five per-task DingDong allow rules.
- Update the test connection and verify task initialization, Skill loading and notifications are allowed in non-interactive sessions. Check that existing allow rules are preserved and settings-changing tools keep their approval behavior.
- Disconnect the test profile and verify only DingDong-owned allow entries are removed.
- Verify desktop version 1.11.8, build 91, and PWA shell 66 across published packages and update metadata.

## Maintenance release (1.11.7)

- Verify desktop version 1.11.7, build 90, and PWA shell 65 across application info, update metadata, and packaged MCP serverInfo.
- In the quick panel, scroll past seven and 21 retained notifications without opening the manager; verify the visit divider separates new updates from history without truncating either section.
- Upgrade from a saved seven-row setting and verify all retained notifications remain reachable.

## Shared list controls (1.11.6)

- In Activity and Clipboard, scroll beyond one viewport and verify identical back-to-top button size, border, placement and hover/focus feedback in light and dark themes.
- Activate back-to-top with pointer and keyboard; verify return to the start and that the button disappears. Enable reduced motion and verify immediate scrolling.
- In resource and clipboard manager lists, verify matching selection buttons, selected-state tooltips and multi-selection behavior.

## Clipboard group and rule editing (1.11.5)

- Rename an archive group; verify membership, order and selected group after restart.
- Rename a default category; verify both clipboard windows show the saved name.
- Open category rules, inspect actual matching conditions, edit and save.
- Reject blank, duplicate and reserved group names without changing content.

Run this checklist on macOS and Windows before publishing. Automated tests
cover models, repositories, HTTP/MCP contracts, long-list construction, widgets,
and macOS golden images; the items below exercise real operating-system state.

Run `flutter test -d macos integration_test/desktop_release_acceptance_test.dart`
for the real desktop acceptance journeys. They exercise resource editing and
enablement through the loopback Bridge, Skill loading, Agent lifecycle and the
native notification channel, settings persistence, workspace/search clicks,
port fallback, the native selection switch, and two native WebRTC peers using
encrypted local relay and direct data-channel routes. Content, clipboard and settings
stores use explicit test fixtures; this does not claim that user API credentials,
third-party Agent accounts or remote model availability have been verified.

## Recent notifications (1.11.4)

- Open the quick panel with more than 21 saved notifications and scroll to the oldest retained entry; no display-count limit or load-more action is required.
- After a previous visit, receive more than seven new notifications. All new entries precede the single Last seen here divider, with history below it.
- Check the quick panel, manager, and settings in Chinese, English, and Spanish for the Recent notifications title. At increased text size, the More button remains visible and clickable.
- Verify settings no longer expose a quick-panel display-count field, including after upgrading with a previously saved value.

## macOS menu bar reminder capsule (1.11.3)

- With multiple reminder types unread, hover the menu bar capsule and move the
  pointer away, including during expansion and while the Mac is busy. The
  capsule must collapse after the pointer leaves.
- Move from the capsule into its overflow panel; it must remain open. Move away
  and back quickly; it must not collapse while the pointer is over either target.
- Repeat with reduced motion enabled and confirm that clearing reminders stops
  the expanded state.

## Library cards and Windows tray popup (1.11.2)

- Open the quick panel Library with Prompts, Skills, and MCP servers. Each
  resource is its own rounded card tinted by type, with 8px between cards, in
  light and dark themes; enable, copy, edit, and delete still work.
- On Windows, leave two or more reminder groups unread and hover the tray icon.
  The capsule fades and rises in, count circles spring in one by one, and it
  fades back out when the pointer leaves. With a single group, no capsule opens.
- With a paired phone, close its browser or app without disconnecting, reopen
  it, and confirm new clipboard items and Agent reminders still arrive.

## Local Agent installer and opened history

- Open Agent connection center → MCP access. Installed Agents are detected
  automatically; unconnected or outdated entries are selected initially.
  Review the files before confirming installation. Cancel leaves them unchanged.
- In a production build, connect selected Agents and verify unrelated settings
  remain intact, backups exist, and connected entries leave the selection.
  For Codex, trust the new Hooks in `/hooks`; restart or reload the relevant
  client and confirm a real completion receipt in the connection center.
- In DEV, the same card shows actual detection and read-only file previews.
  Installation and per-Agent cleanup may be previewed, without a write confirmation,
  and must not change
  real Agent configuration files.
- Clear one Agent's DingDong configuration. Verify the preview lists its files
  and MCP/Hooks/instructions; cancel changes nothing, confirm preserves unrelated
  configuration. A same-name foreign MCP must remain untouched.
- On a fresh installation, skip Agent setup and reopen it through the popup →
  Dynamic → Agent connections. On later panel opens the update badge must follow
  actual detection rather than whether the setup prompt was copied.
- In the DEV test panel, choose New user experience → Connect your local Agents
  → Preview. The real popup onboarding dialog must reopen for an existing user;
  skipping preserves the saved onboarding state. Repeat the preview and choose
  Detect and connect to enter the Agent connection page. Production ignores
  this DEV preview request.
- Resource manager → Agent connections uses the same installer as the popup.
  Resource MCP and instruction edits use the installer's shared edit engine;
  retain source scopes, native Skill deployment receipts and concurrency checks.
- Settings opens wider with left section anchors. Check section jumps, search,
  narrow-window fallback and the left-only notch hover switch; a saved `down`
  preference migrates to `left`, while `off` stays off.
- In both Dynamic and Resource manager → Recent notifications, a successful conversation
  launch colors the right-hand icon. Failed launches leave it neutral. Returning
  to the page preserves the opened state; a newer event in that conversation
  clears it. An event arriving during launch must remain unopened.
- Check that “Last seen here” remains fixed during one visit and separates the
  next visit's new and historical items, including filters and loaded pages.

## Settings directory (1.11.0)

- Select Usage, Appearance, and Notifications (Sounds) in both tall and short windows. The section heading must stay visible below the native toolbar or pinned search field with a consistent gap.
- Confirm the static bell-ringing DingDong character beside Notifications (Sounds) uses the existing light/dark artwork, without motion or an extra action.

## Community voices and Agent notifications (1.10.3)

- Browse the voice website, preview and download a repository WAV and a GitHub attachment.
  On macOS, open a voice in DingDong and confirm that installing requires confirmation.
- In Settings, filter community voices by installation status and look one up by its
  Issue link. Check that installing adds a sound without changing an active reminder.
- Check that Agent cards newer than this visit's “Last seen here” boundary keep
  their reminder-colored border throughout the visit, even after reading. Historical
  cards use gray borders while the reminder icon retains its color.
- Check that Claude Desktop and Claude Code activity identify the corresponding client.

## Temporary reminders and recent Agents (1.10.2)

- Create a temporary green reminder with a chosen built-in or imported sound.
  Confirm its white dashed marker, then send two concurrent matching reminders:
  only one may claim the temporary profile. Voice/subagent-filtered notifications
  must leave it pending. Confirm history and tray retain its captured definition.
- Check Settings → Recent notifications: no quick-panel display-count setting
  remains. Check source multi-selection, all eight date presets and typed custom
  dates in Resource Manager. Scroll through pages without duplicates. Neither
  notification view shows a pin button or color dot.
- Confirm the duplicate enabled-resource section and input badges are absent.
  Counts precede timestamps; hovering the leading icon reveals the saved
  definition, including temporary status. Quick-panel temporary cards have a
  dashed border. Earlier dates display YYYYMMDD above an unclipped time, including
  narrow windows, larger text and localized AM/PM.
- Verify both desktop calendar months, invalid/reversed date validation, Cancel,
  Apply and keyboard controls in light/dark themes. Token filters and exports
  must use the same local-date boundaries, including December/January.

## LAN addresses, plugin tools and community sounds (1.10.2)

- Verify the connection page shows physical-adapter IPs and the actual connection route.
  Offline computer addresses must be identified as saved IPs. Check the gap between
  reconnect and expand controls in compact windows.
- Check the local IP above the peer IP input, including when another instance
  occupies the discovery port. The peer input stays empty and requests the other
  computer's IP without a port; cancel/connect remain visible in a short window.
- With multicast unavailable, find an unpaired computer on the same subnet by
  its LAN IPv4 and pair with its six-digit code. Wrong codes must fail.
- Edit the IP of an already paired computer, save and reconnect with the same
  device identity and key. Reject invalid and public addresses. A pairing made
  on the same physical subnet requires a new code to authorize a routed link.
  Reassign DHCP on real devices and check automatic discovery learns the new IP.
- Configure, reset and disable the screenshot shortcut on macOS/Windows. Both the
  shortcut and Capture now must open the system tool, without a DingDong capture
  or editing window. Check conflicts and retained shortcuts from older versions.
  Test copy and explicit model actions from the selection toolbar.
- Browse and preview community sounds, subscribe, restart and verify the saved
  sound remains selected. Verify source/license information and unavailable states.

## AI resource selection and window behavior (1.9.1)

- Open AI+ with no provider and with a configured provider. Only settings should
  appear; opening the page must not request model analysis or start a timer.
- Enter and paste a model token, save, reopen and test the configured protocol.
  Tokens use local app preferences; older Keychain tokens require re-entry.
- Enable task resource selection. Verify eligible Prompts, Skills and MCPs are
  selected while disabled, manual and out-of-scope resources remain unavailable.
- Collapse the clipboard popup and paste into a DingDong editor after copying
  from another app; verify the intended input keeps focus.
- Check right-edge space beside resource actions and verify rear menu-bar
  reminder bubbles stay static while the active reminder animates.

## Skill history, reminders and devices (1.9.0)

- Edit a Skill and refresh its package. Compare two versions and restore the
  complete package while retaining its enablement, scope and delivery settings.
- Search settings, edit a reminder, preview a sound and drag reminder order;
  restart and verify these settings persist.
- Verify online devices appear first and finished transfer metadata survives
  restart; deleting a device clears its saved transfer records.

## Paired-computer discovery and reconnection (1.9.0)

- Install the release on macOS and Windows while retaining the existing pairing.
  Restart each application and verify it reconnects without a new pairing code.
- Disconnect and reconnect the paired computer repeatedly. An explicit reconnect
  may show connecting; automatic retries must not flash connecting/offline.
- Sleep and wake each computer, then interrupt and restore its Wi-Fi connection.
  Verify the original trusted device reconnects when the LAN becomes reachable.
- Reassign a computer's DHCP address on the same LAN. Verify discovery learns
  its current address and TCP port without editing an IP or replacing its trust.
- Exercise a LAN where multicast advertisements arrive in only one direction.
  Keep the connection open across multiple eight-second discovery lifetimes.
- After a network error, refresh successfully and verify the stale discovery
  warning disappears. Record real DHCP and sleep/wake results separately from
  loopback UDP/TCP fixtures and automated status-event tests.

## PWA previews, dates and download records (1.5.7)

- Preview a supported image, close it while loading, then disconnect or switch
  devices. No cancelled preview may trigger a download; release Blob URLs.
- Try an unsupported or corrupt image and verify a usable download fallback.
- At 320 CSS pixels, verify the preview title, close button, image and save button.
- Verify full local date/time across year boundaries and an honest missing-date state.
- Download a file, reload, and verify its record remains. The label means saving
  was initiated; browser APIs cannot confirm completion on disk. Preview alone
  must not create a receipt, and an updated file must not inherit an old receipt.
- Test with synthetic fixtures; separately record real Android acceptance rather
  than treating desktop emulation as device evidence.

## PWA transfer and memory regression (1.5.7)

- Send a 25 MiB synthetic file from macOS to Android and verify the saved size
  and SHA-256; verify a mobile upload through both direct and relay routes.
- Change transport during a transfer: the old operation must stop, and a fresh
  retry must succeed without mixing chunks across channels.
- Interrupt a partial download or leave it idle: buffers and timers are released;
  late decrypted frames must not restore disconnected clipboard content.
- Keep typing or select a replacement file during send: the new draft/selection
  survives, and repeated Send clicks do not duplicate the operation.
- At 320 CSS pixels, test an 80-character device name, settings, send target and
  close buttons. Check actual landscape rotation and the Android soft keyboard.
- Reload offline after Service Worker installation. Verify correct offline status;
  installation, lock-screen push and system file-picker paths require separate
  real-device acceptance and must not be inferred from synthetic file tests.

## System selection tools (macOS)

- The new setting is off by default. Enable it only after authorizing the exact
  DingDong app identity in macOS Accessibility, then refresh its status.
- In an application that exposes a safe text selection, select test text and
  exercise Copy, Translate, Explain, and Option-Command-C. Translation and
  explanation require a configured, available model service.
- Disable the setting while a request is pending: the toolbar closes and no
  further selection monitoring or model requests remain active.
- Switch providers and server addresses: unsaved Token text clears and stored
  credentials are not silently reused for a different provider or origin.
- Do not run the standalone DingDong Selection helper alongside the built-in
  host. Missing permissions or an unavailable model must show an actionable
  status; they must not be reported as successful translation.

## Window, tray, and startup

- Start a release build with a completely empty DingDong application-support
  directory. The first window renders before Settings finishes loading, device
  linking can start, and no uninitialized Settings/localization exception is
  emitted.
- A freshly installed macOS build opens without a `WindowManagerPlugin` crash.
- A saved non-default opacity can be restored before the desktop shell starts without a native window crash.
- DingDong opens the saved default workspace and restores theme and opacity.
- In dark mode, the popup uses layered blue-black surfaces rather than pure or
  near-black gray, with a distinct header, workspace body, cards, fields, and
  footer.
- Populate Dynamic with recent Agent events; no title, summary, timestamp or
  count clips. The duplicated enabled-resource section remains absent.
- Populate Resource Library with Prompt, Skill, and MCP cards; Manage, type and
  group filter counts, status actions, tags, and card text retain clear contrast
  without bottom overflow.
- On macOS, switching Spaces and reopening the popup keeps the selected opacity
  instead of falling back to the default appearance.
- Opening DingDong from Applications, Launchpad, or Spotlight reveals and focuses
  the panel both on a cold launch and when the app is already running; login
  startup remains silent.
- Closing the window follows the configured desktop behavior and the tray can reopen it.
- After Command-dragging the macOS status item, its position is restored across
  application restarts.
- A fresh macOS launch starts in normal state with `AgentToolIcon-w` rendered as
  a native template image. With no Agent reminder or Clipboard capture, it
  switches to the template `rest-w` state after three minutes and the template
  `sleeping-w` state after five minutes.
- A new Agent reminder shows `ding-w`. A Clipboard capture or acknowledging the
  reminder restores normal and restarts both idle thresholds; there is no turn
  animation.
- On macOS, changing between light and dark appearance immediately retints the
  template normal, resting, and sleeping artwork without restarting DingDong or
  swapping assets. The non-template reminder art remains white over its colored
  capsule; `ding-w` alternates with `ding-w2` every 0.7 seconds. Resting and
  sleeping alternate with their matching second frames every 1.2 seconds;
  resting is rendered 2px smaller in both dimensions.
- On Windows light and dark taskbars, normal, reminder, resting, and sleeping
  use their matching artwork and the same 0.7/1.2-second frame timing.
- On Windows, the two reminder animation frames use the adaptive unread icons
  and remain legible after switching between light and dark taskbars. Normal,
  resting, and sleeping continue to use their taskbar-specific resources.
- With an unread macOS reminder, the count is visually centered inside the
  capsule and sits about 2px lower than before.
- Receive an Agent completion while the popup is hidden or while another
  workspace is selected. Its unread state remains until Dynamic is actually
  visible and the completion card has rendered.
- Leave an Agent reminder unopened for five minutes: the status item nudges
  horizontally once per minute until the reminder is acknowledged.
- Click the popup mascot three times within five seconds: it uses `thinking`
  for two seconds, then returns to the state that is currently active.
- Right-click tray actions open Clipboard, toggle monitoring, clear history, open Settings, and quit the complete process.
- Launch at startup reads and updates the current-user OS setting.
- Change clipboard retention to 5,000 items and 190 days without pressing
  Return, close Settings, and reopen it; both values remain saved.
- The selected API port is written to the application data `api-port` file.
- If the selected port is occupied, the UI and Agent manifest show the actual loopback fallback port.

## Clipboard

- In both the quick panel and Resource Manager, start with more than 150 history
  entries. Confirm the first load is 50 and later pages load near the bottom.
  Search for a record outside the loaded pages, use Unicode and literal `%`/`_`,
  filter by a source present only in later history, and sort by copy count.
  Change and clear queries while loading; results must reset without duplicates
  or stale matches. Check keyboard movement across a page boundary, refresh,
  deletion backfill, selected previews and the loaded-items batch-action label.
- The global shortcut opens Clipboard and remembers the previously focused application.
- Settings → Keyboard shortcuts records a modified global shortcut, applies it
  immediately, updates the popup footer, and restores it after relaunch.
- The same section records Dynamic, Library, and Clipboard shortcuts
  independently; each change immediately updates navigation and the hint shown
  while its modifier is held, and remains after reopening Settings.
- A workspace shortcut that duplicates another workspace, the global panel
  shortcut, `Command/Control-F`, `Command/Control-R`, item shortcuts 1–9, or a
  reserved system combination is rejected without replacing the previous value.
- Reset restores `Control-Q/W/E` on macOS or `Alt-Q/W/E` on Windows.
- The shortcut recorder rejects a key without a modifier, Escape cancels
  recording, and Reset restores Command-Shift-V on macOS or
  Control-Shift-V on Windows.
- Choosing a shortcut already owned by another application keeps the previous
  working shortcut and shows an actionable error.
- Every Clipboard reveal performs a fallback system read and places the latest non-duplicate item first.
- Copy the same content from multiple applications: DingDong keeps one newest
  row, updates its timestamp on every copy, increments its pale-blue count, and
  retains each observed source without auto-archiving the item.
- Resource Manager can sort Clipboard rows by copy count.
- `Command-F` focuses Clipboard search on macOS; `Control-F` does the same on Windows.
- Text, URLs, commands, and file selections appear in history. Copied image
  files retain only their source path; screenshots or copied image pixels
  without a source path remain available from DingDong-managed storage.
- Keep both the main Clipboard workspace and Resource Manager Clipboard view
  open, then use ChatGPT's Copy Image action. The new image and item count appear
  in both lists immediately without leaving the view or pressing refresh.
- Single-click a text or URL row: its side preview keeps Copy, system Open,
  Share, and QR Code in a balanced action group. QR Code appears only when the
  exact content can be encoded; sensitive text remains eligible, while local
  file/image records and over-capacity content do not leave an empty action.
- Click QR Code, then click the rendered code: the first action reveals a
  scannable code with a white quiet zone. The second keeps the 304 x 420 side
  preview unchanged and opens only the QR artwork in a separate centered 620 x
  680 image-viewer window. The large window is edge-resizable and the QR scales
  with it. Clicking the large artwork, its close control, or pressing Escape
  closes that large window and focuses the side preview; pressing Escape again
  then closes the side preview.
- Search, kind filters, group filters, pinning, organizing, deletion, and promotion persist.
- `Command-R`/`Control-R` opens filters; when filters are active, the next press
  resets them to All while keeping the bar open, and the following press closes
  the bar. Mouse clicks keep their existing behavior.
- Expanding the filter bar keeps the enabled built-in categories visible even
  when the current history has no matching item; an empty persisted category
  configuration restores Text, Links, Images, and Files.
- The default `Control-Q/W/E` changes workspaces on macOS without replacing
  standard Command-Q/Command-W behavior; the default `Alt-Q/W/E` does the same
  on Windows. All three combinations are individually configurable.
- The compact Clipboard toolbar shows search and filters only; clipboard monitoring remains available from the tray menu and Settings.
- Click Manage categories from the compact Clipboard filter row. DingDong hides
  the popup, opens or focuses Resource Manager on its Clipboard workspace, and
  opens category rules there; no category-rule editor is layered over the
  compact popup.
- Arrow keys change selection and Enter restores it.
- Textual-row context menus expose both Paste and Paste as Plain Text; file and
  image rows do not expose the plain-text action.
- Promoting a custom Clipboard group creates a permanent archive entry that
  survives item and age retention; archive images remain available after
  ordinary history cleanup.
- Archived Clipboard rows can be pinned from either Clipboard view. The angled
  pin peeks from the upper-right edge, pinned rows lead the archive, and manual
  drag ordering in Resource Manager persists after reopening.
- An untitled row offers Add title; after saving a title the same action reads
  Edit title and updates the existing title.
- `Command-1…9` on macOS restores the matching visible row with its original
  rich-text representation when available; `Control-1…9` restores the matching
  row on Windows.
- Holding Control on macOS or Alt on Windows reveals the first five visible
  Clipboard groups as 1–5; pressing a number selects that group and expands
  the filter row when needed.
- Holding Option changes the macOS row hint to `Option-Command-1…9`, adds the
  Plain text label, and restores only the plain-text representation.
- Restoring from the global shortcut returns focus and pastes into the previous app.
- macOS requests Accessibility access when quick paste needs it; Settings reflects the latest status.
- Windows quick paste does not require a separate Accessibility permission.
- A 5,000-row retained history scrolls smoothly without eagerly building every row.
- Pinned and custom-group archived rows survive item and age
  retention; an old archive remains searchable beyond 5,000 newer ordinary rows.
- Managed screenshot/image data is deleted with an ordinary row removed by
  retention or manual deletion, while archived and pinned managed images remain.
  Deleting a copied source-image row never deletes the source file.
- Search text remains visible after leaving and returning to Clipboard, and
  clearing it restores the complete visible history.
- Sensitive rows stay hidden from default Agent API responses.

## Connected Devices and mobile PWA

- Open Connected Devices from both the popup header and tray menu. It opens as
  one dedicated resizable window rather than crowding the compact popup.
- Show a fresh QR code on the computer, scan it with Android Chrome, confirm the
  pairing, refresh the page, and reopen the installed PWA if present. The saved
  pairing reconnects without scanning again.
- In the PWA device settings, verify **PWA 更新** shows the current version and
  exposes **手动升级**. With the current deployment it reports the latest
  version without re-pairing. With a newer deployment it refreshes to the new
  shell, restores every saved computer, and reconnects without scanning again.
- Cold-open the PWA with and without saved pairings. Before IndexedDB hydration
  completes it shows a neutral restoring state, never a false disconnected
  banner or connect prompt; after hydration it transitions directly to the
  correct paired, disconnected, or empty state.
- Pair a second computer from the same phone without deleting or replacing the
  first. Both computers remain independently connected when available. The
  header shows a green online dot plus the online-computer count; opening it
  lists every paired computer and switches the active computer without
  disconnecting the others.
- On computer A, copy its pairing link. On computer B, choose **Connect another
  computer**, paste the link, and connect. Both Connected Devices windows show
  the computer relationship, while the compact header connection icon shows a
  count badge. Restart either computer and verify the host/peer role and relay
  address survive without generating a replacement pairing.
- Confirm a newly linked computer starts with Agent reminders and automatic
  Clipboard sync off. **Send to Device** places the selected text in the other
  computer's system clipboard; a received file places its saved local path in
  the clipboard. Turn automatic sync on for only computer B, copy one new item
  on A, and confirm it arrives once on B without bouncing back to A or a third
  computer.
- For the computer link, exercise **Automatic**, **Local network**, and
  **Encrypted service**. Automatic prefers the direct channel and falls back;
  Local network uses the service only for encrypted signalling and becomes
  unavailable when the direct data channel is blocked; Encrypted service does
  not re-establish a direct content channel. Change modes while connected and
  confirm the visible active route updates without re-pairing.
- Put different Clipboard items, Agent events, selected files, and unsent text
  drafts into the two computer sessions. Switch repeatedly and verify every
  value returns only with its source computer. Refresh and confirm the same
  active computer and all pairings are restored.
- While the PWA is already open, scan a third computer QR. The confirmation
  opens without a page reload, says the new computer will be added, and leaves
  the existing computer connections running. Cancel without changing the
  existing device list.
- Open the same pairing in a second browser tab. The newer page takes over once;
  the replaced page stops reconnecting and the devices do not enter a repeating
  connect/disconnect loop.
- Leave automatic Clipboard delivery off. The phone receives no Clipboard
  history and no newly copied content. Turn it on for only one device: only
  Clipboard items captured after pairing arrive there; content from before the
  connection does not backfill.
- Use **Send to Device** on one existing text item and one existing supported
  file. Only the selected online device receives them; the operating-system
  native share sheet is not opened.
- On the phone, verify that DingDong never requests or reads the system
  clipboard. Paste text into the composer and select a file: neither leaves the
  phone until **Send** is tapped, and each then appears in the computer's
  Clipboard list with the phone name as its source.
- Send text at the 128 KiB UTF-8 boundary and one byte beyond it. The boundary
  item arrives without closing the relay; the oversized item is rejected with
  a clear message suggesting a file instead.
- Transfer a file immediately below 25 MB. Above 25 MB, legacy and unverified routes reject or wait; verified local v2 routes continue.
  Disconnect before downloading a computer-hosted file and confirm it is no
  longer available; reconnecting does not expose unsent history.
- Start three phone-to-computer file uploads concurrently, then attempt a
  fourth. At most three partial uploads exist; out-of-order, duplicate,
  malformed, idle, disconnected, and incomplete transfers remove their
  `.part` files, while a valid transfer is assembled in chunk order without a
  25 MB in-memory copy.
- Verify a same-network connection can establish WebRTC. Then block or fail the
  direct channel and confirm encrypted relay fallback remains connected without
  duplicating Clipboard items. Confirm both desktop and phone explain that local
  WebRTC is preferred and that the encrypted relay is a fallback, rather than
  claiming that the feature is LAN-only.
- In phone settings, switch the interface icon background between soft blue and
  white. Verify the header and install preview update immediately and the copy
  accurately says the operating system may require re-adding the PWA before the
  Home Screen icon changes.
- Trigger a rich Agent completion while the PWA is visible, in the background,
  and with the phone locked. Each event appears once with description, source,
  and completion time; background delivery does not require reopening the PWA.
- Trigger one ordinary completion and one response waiting for user input.
  Realtime delivery, encrypted Web Push, and a reconnect snapshot must all keep
  the second item marked **需要你处理** instead of turning it into a normal
  completion. Its system notification uses the attention title, contextual
  body, **立即处理** action, and the longer attention vibration request; the
  ordinary completion uses **查看详情** and the shorter completion pattern.
- In one Codex chat whose Bridge cannot provide a stable conversation ID,
  trigger eight consecutive task starts from the same workspace. The phone
  shows one running item and a running count of one, using the latest task and
  start time instead of retaining one item for every turn.
- Start two tasks from different Agent clients, including two tasks that reuse
  the same conversation ID. The phone's selected-computer Agent view lists both
  as running with their real start times. Completing one removes only its
  matching run and adds a completion with task, detail, start, end, and total
  duration; its unread count matches the desktop snapshot.
- Disconnect and reconnect while one task is running and after one has
  completed. The selected computer restores the authoritative running and
  completion snapshot without duplicates. Restarting the desktop app does not
  restore an old run as active.
- Tap the Clipboard and Agent tabs, then swipe both directions between them.
  The selected tab, accessibility state, horizontal snap position, and panel
  height remain synchronized without a vertical jump or mid-gesture lockout.
- Tap a completion notification with the PWA visible, backgrounded, and fully
  closed. Each path opens Agent reminders directly. A running page is not
  reloaded, an older page cannot create a competing connection, and a
  notification from an earlier pairing never injects content into the current
  pairing.
- Open the Agent tab while it contains multiple unread items. Only the activity
  ids actually rendered on the phone become seen on the desktop; unrelated
  items stay unread. The phone count and, where supported, the installed-app
  badge clear after the acknowledgement is sent, and the following desktop
  snapshot confirms that reconnecting does not resurrect those seen items.
- Inspect the system notification: both its main icon and badge use DingDong
  artwork rather than a stale or browser-default icon.
- Turn vibration off and on per device. Run the direct vibration diagnostic and
  a test Push. Record separately whether the browser accepted vibration and
  whether the operating system vibrated; system notification-channel policy may
  override the requested pattern.
- Disable Agent reminders and trigger another completion: no system notification
  or foreground fallback appears. Re-enable them and verify the Push
  subscription is rebuilt and the diagnostics reach browser-created status.
- Disconnect and reconnect one saved device, then delete it. Manual disconnect
  remains stable until reconnect; delete removes the desktop record, PWA
  pairing, relay subscription, and future delivery. The delete action uses the
  DingDong confirmation dialog; cancelling returns to settings without changing
  the device or opening a browser-native confirmation prompt.
- On iPhone/iPad Safari, add DingDong to the Home Screen, open that Home Screen
  web app, pair again if Safari did not transfer the pairing, and verify
  permission plus background Web Push. Record this separately from Android;
  browser-tab Safari alone is not a valid iOS Web Push test.

## Website

- The five colored menu-bar previews use white `ding-w` and `ding-w2`, changing
  frames every 0.7 seconds.
- The hero finish note uses animated rest, the custom sound card uses animated
  sleeping, and the local API title includes thinking.
- Open the Clipboard website demo: All, Images, Text, Links, and Files are
  visible by default in that order.
- The 1.3 Connected Devices section is visible in English and Chinese, labels
  its composed product preview as an illustration, and accurately states the
  new-item-only, explicit phone Send, route-dependent file limits, disconnect, and system-vibration
  boundaries.

## Resource library

- Prompt, Skill, and MCP resources use type-specific creation and editing flows.
- Online Skills parse `name` and `description` from `SKILL.md`, keep upstream
  content read-only, retain their source URL, and support Open and Update.
- Local Skills can be edited directly; exported JSON files and resource links
  can be imported through the review flow.
- Trigger groups can be named, searched, assigned to multiple resources, and
  limited by workspace path, repository-address, or Agent-source rules (for
  example Codex, Claude Code, or Cursor).
- A Skill with a trigger scope is visibly marked in the Resource Manager list,
  the popup resource library, and the popup Enabled list.
- Search and type/pinned filters preserve the active editor selection.
- Popup and Resource Manager tabs, search fields, filters, group chips, and bulk
  actions use the shared desktop controls: labels stay vertically centered,
  adjacent actions retain a visible gap, and changing a segmented choice does
  not flash a native Material hover, ink, or ripple surface.
- Creating, enabling, disabling, or deleting resources in the dedicated
  Resource Manager updates the popup resource list, Dynamic resource count,
  and the complete Enabled list without restarting DingDong; reopening the
  popup also recovers the latest on-disk state if a notification was missed.
- JSON export can be saved and reopened, with imported and skipped entries
  reported in the review flow.
- JSON file and link imports resolve online content before conflict review,
  retain source links, and add a bounded import-history record.
- Resource editors limit Agent conversation loading names to seven Unicode
  characters; the built-in DingDong Configure Skill keeps the hide-in-summary
  switch enabled while remaining usable by the Agent.
- GitHub repository, folder, `blob` `SKILL.md`, and raw `SKILL.md` links install
  the complete Skill directory rather than only its entry file.
- Updating an online Skill replaces the complete local package only after the
  new package passes metadata and path validation.
- Failed or empty updates preserve the prior resource content and show an error.
- Codex `AGENTS.md` and Claude Code `CLAUDE.md` contain only DingDong's
  persistent bridge bootstrap without changing user-owned sections; enabled
  global, project, and task Prompts are returned dynamically by the next bridge
  call, each successful response replaces the previous Prompt snapshot, and
  Prompt bodies never appear in those native files.
- Each Skill has one master enabled switch and exactly one delivery mode per
  Agent: `dynamic`, `nativeUser`, or `nativeProject`. Changing one Agent does
  not silently change another Agent's delivery plane.
- Every successful Bridge call returns the resolved dynamic-delivery Skill
  catalog as `id`, `name`, and `description` only. Native-delivery Skills,
  transitions whose native absence is not yet confirmed, and ambiguous
  duplicate-name artifacts are withheld and reported through delivery
  suppressions or conflicts instead of falling back to dynamic delivery.
- Loading a returned dynamic Skill provides its complete `SKILL.md` and package
  manifest; referenced files can be read on demand. Disabled, out-of-scope,
  native-delivery, transition-suppressed, and duplicate-conflict loads fail by
  the same rules as catalog construction.
- `nativeUser` installs the complete receipt-owned package in that Adapter's
  user Skill root. `nativeProject` installs it only under each exact existing
  project root, and its configured project paths remain one shared exact set
  across Agents for that Skill.
- The same Skill cannot mix user-native and project-native modes across Agents;
  user-native mode clears trigger-group/project scope.
- Supported Agents discover native Skill file changes automatically. Delivery
  responses recommend a new task when state actually changed and recommend an
  Agent restart only when an enabled native Skill remains missing; they never
  claim a reload is unconditionally required.
- Codex does not merge same-name native Skills. DingDong deduplicates identical
  managed artifacts, suppresses different managed artifacts with the same name,
  and fails closed on an unmanaged native destination collision. A separate
  user-owned native copy is preserved and may still appear independently.
- The project Hook switch is independent from Skill delivery, defaults off, and
  is accepted only for Codex project-native Impeccable. Writing or updating the
  Hook does not grant trust: `/hooks` must review its exact current definition,
  and any definition change requires another review. Matching Hooks from all
  loaded sources run, so duplicate, partial, or different same-family entries
  are surfaced as conflicts instead of being appended.
- Legacy pre-delivery DingDong mirrors are removed during synchronization;
  current receipt-owned native deliveries are reconciled to desired state.
  User-owned native Skills are preserved and appear as warnings in Resource
  Manager's first-level Issues page.
- The Issues page stays available when empty, has one manual detection action,
  uses the `rest.png` mascot when no issue is found, and can open the affected
  resource when one is recorded.
- An enabled Claude Code plugin with the same Skill name produces a warning
  rather than blocking synchronization.
- Agent access shows the seven bundled Adapters and defaults to an evidence
  summary. Detected/not-detected directory badges are explicit, and the page
  says that directory detection or a declared path does not verify MCP, Hook,
  Bridge, authentication, or completion callbacks.
- Advanced config validates user YAML, preserves current plus two prior
  revisions, and does not overwrite an unsaved editor when its file changes
  externally.
- Saving, restoring, or deleting an Adapter immediately resynchronizes current
  resources. Changing its paths reconciles receipt-owned native Skills and
  managed Prompt/MCP content from old targets to the new targets while
  preserving user-owned content.
- Native MCP synchronization refuses unrelated duplicate tables instead of
  overwriting them, removes only DingDong-managed stale tables, detects a file
  changed after it was read, writes atomically, and verifies the saved result by
  reading it back. Incrementing only usage count or last-used time does not
  rewrite the native configuration; explicitly saving the resource still does.
- An enabled MCP scoped by project path or repository remains installed in the
  selected Agent's native user configuration, so the server is available when
  Bridge later evaluates that runtime scope. A source-only Trigger Group still
  limits which Agent configurations receive the MCP.
- Managed Prompt, JSON/TOML MCP, Adapter, Resource, Trigger Group, and internal
  state writes serialize concurrent DingDong writers, reject stale snapshots,
  validate unique sibling files before replacement, preserve POSIX permissions,
  and read the final target back. Strict JSON inputs reject duplicate object
  keys, including keys that become equal after Unicode unescaping.
- The Resource Manager list shows a quiet **Usage** column immediately after
  **Scope** at desktop widths and hides both at narrow widths. Prompt rows show
  activation count; Skill rows show candidate delivery and confirmed full-load
  counts; MCP rows show candidate delivery and confirmed real-call counts.
  Hovering the compact values exposes their exact meaning and most recent
  timestamps. Opening an existing item repeats the same type-specific metrics,
  with timestamps, beside **Configuration details** and stacks them below the
  heading at narrow widths. Legacy MCP match counts migrate to candidate count
  and never impersonate confirmed calls.
- A Trigger Group change that also rewrites Resource scope is guarded by a
  restrictive-permission transaction journal. Simulate interruption after only
  one file changes, then verify the next mutation deterministically completes
  or rolls back the pending transaction before applying new work.
- An Adapter path that leaves the home directory directly or through a symbolic
  link remains visible as invalid and blocks synchronization.
- With Pi installed, set `PI_EXECUTABLE` to its absolute path and run
  `flutter test test/integration/pi_agent_adapter_integration_test.dart`.
  Verify DingDong deploys the complete project-native package, Pi RPC reports
  `skill:pi-reviewer` with project scope, and disabling the resource removes the
  receipt-owned copy.
- The list remains responsive with 10,000 resources.

## Agent API and MCP

- `GET /health` succeeds only on a loopback address.
- Opening `/` redirects to the configured DingDong website.
- Browser requests with a cross-origin `Origin` or cross-site Fetch Metadata are
  rejected outside `/` and `/health`. Form-style POST requests are rejected,
  while valid JSON Agent requests continue to work.
- Request bodies above 8 MiB are rejected before routing.
- Agent connections health-checks the actual bound origin, discloses preferred
  port fallback, distinguishes real completion receipts from unknown state, and
  can send a test notification.
- The Agent setup prompt is read-only, can be copied with visible feedback, and
  describes how the Agent should install and verify DingDong MCP.
- The displayed MCP executable exists inside the installed distribution.
- Sending JSON-RPC `tools/list` to the bundled executable returns DingDong tools.
- Compare the MCP `initialize.instructions` value with the DingDong-managed
  bridge block written into Agent prompt files. Both come from the same
  canonical guidance and agree on task-start Bridge calls, authoritative Prompt
  snapshots, dynamic Skill loading, MCP confirmation, and the one-footer rule.
- `dingdong_set_skill_delivery` uses a closed input schema, requires an explicit
  master enabled value, requires at least one path for `nativeProject`, rejects
  project paths or enabled Hooks for other modes, and permits the Hook switch
  only with Codex project-native delivery before runtime Skill-name validation.
- `PUT /library/skills/{id}/delivery` and its MCP wrapper return `discovery`,
  `taskBoundaryRecommended`, and `restartAgentIfMissing`; they do not return the
  misleading legacy `reloadRequired` field. Repeating an unchanged request does
  not recommend another task boundary.
- `dingdong_get_skill_deployments` returns desired policy, observed
  DingDong-owned native deployments, and active recovery operations.
  `dingdong_reconcile_skill` validates the Skill before requesting an idempotent
  full native-resource synchronization and then returns the same snapshot;
  unknown IDs and unavailable deployment state have no synchronization side
  effect.
- `dingdong_bridge` remains summary-first and does not include clipboard content by default.
- One Bridge call that applies Prompts and returns Skill/MCP candidates updates
  both usage and candidate metadata in one serialized resource-library
  transaction; concurrent Studio windows cannot lose either counter.
- When Bridge receives a workspace path but no repository URL, it resolves the
  workspace's Git `remote.origin.url`. SSH/SCP and HTTPS forms of the same
  host/repository match one repository trigger; a different repository does
  not. Latin task terms match complete tokens (`API` does not match `rapid`),
  while CJK task terms retain natural substring matching.
- The default Bridge response contains only `active.prompts`, `active.skills`,
  `active.mcps`, optional `active.knowledge`, a `hash`, and either one `footer`
  line (Codex and other footer hosts) or a `statusLine` receipt (Claude Code).
  Counters, timestamps, palette, ANSI variants, and the full capsule appear only
  with `expand="all"`. Repeating the call with `knownHash` set to the previous
  hash returns `{unchanged: true}` while nothing changed.
- With `acceptDelta=true`, retain the complete merged snapshot in context and
  acknowledge its `hash` as `knownHash`. A changed snapshot returns `mode=delta`,
  the acknowledged `baseHash`, a new `hash`, and `delta.upsert/remove/order` keyed
  by resource kind and stable IDs. Verify the baseline, apply all changes, then
  advance the hash. A single resource edit must not repeat other resource bodies.
  Unknown/evicted baselines return full `active`; callers without delta support
  continue receiving full snapshots. Omit `knownHash` after context loss.
- Skill catalog entries include a content `version` shared with full Skill loads.
  Body-only edits and managed package digest changes invalidate it. A load with
  `knownVersion` for a fully loaded body still in context returns `unchanged`
  without the body/manifest. Never acknowledge a catalog-only version. Enabled,
  scope and delivery checks still run before any conditional response.
- Delta manifests are bounded in memory (64 snapshots, 512 resources each) and
  contain IDs/content hashes only. Source, workspace, repository, conversation
  and expansion mode partition acknowledgements. A session ID alone never
  authorizes skipping content; this prevents missing instructions after context
  compaction. GET Bridge and stdio MCP must forward acknowledgements correctly.
- Codex desktop includes the footer exactly once as a single Markdown text line.
  `DingDong` remains text; the footer uses the exact user-configurable symbols.
  No image, MCP Apps renderer, or outer tool card is created. Other footer hosts
  show the plain-text line exactly once.
- Claude Code never prints a footer. With `dingdong-mcp --claude-statusline`
  configured, the status line shows the Bridge resources.
- A candidate Skill has no `*` marker. After `dingdong_load_skill` succeeds on a
  footer host, replace `footerMark.from` with `footerMark.to` and verify the
  footer gains exactly one `*`. In Claude Code the status line marks it.
- An available MCP has no `*` marker. On a footer host, after one real tool call
  returns from that MCP, call `dingdong_confirm_mcp_use` once with its
  `serverName` and exact `toolName`, apply `footerMark`, and verify one `*`. A
  successful or error-result call is marked, while availability, tool
  discovery, a mismatched Codex prefix, and an out-of-scope MCP are not. Claude
  Code does not list `dingdong_confirm_mcp_use`; its status line marks the MCP
  after the call, and the Stop hook increments the MCP's invocation count.
- Prompt items stay unmarked: Bridge delivery is observable, but semantic
  compliance is not. Verify the footer never infers Prompt use from the final
  prose alone.
- In Settings → Agent reply footer, verify the initial Prompt, Skill, and MCP
  symbols are `♥`, `♦`, and `♠`. Change all three symbols, call both Bridge
  routes and load one Skill, then verify every line uses the new values without
  a restart. Restore defaults and verify the preview returns to `♥`, `♦`, `♠`.
- **Show conversation Token usage** is on by default. When enabled, a Bridge
  response for a supported Codex or Pi conversation appends one
  input/output/cache-hit/non-cached token breakdown after the resource footer
  (Claude Code gets `statusLine.tokens` and its status line shows it), for example
  `DingDong · ♥ Rules · 输入 12K · 输出 400 · 命中缓存 8K · 非缓存 4.4K`
  (synthetic example). Input includes cache reads/writes; never add cache hits
  again. Non-cached tokens = input − cache hits + output; cache writes remain
  included. Missing or inconsistent breakdowns must fall back to the old total
  (e.g. `12.4K Token`), including after saving and restoring the activity. Explicit
  zero cache hits still enable details. Jev retains its old separate total.
  Monetary amounts must not appear. Unsupported clients, missing session evidence,
  malformed logs, and resolver failures omit the suffix instead of estimating.
  Turn it off and verify Bridge and completion notifications do not read local
  conversation usage files.
- With **Allow Agents to read clipboard content** off, metadata queries remain
  available but content reads, API capture, collection, and promotion are
  rejected. Enabling it takes effect without a restart; sensitive records still
  require a separate explicit request.
- `dingdong_notify` uses the sound selected in Settings when no sound is supplied.
- Agent sessions, memories, bundles, and handoffs remain available after restarting DingDong.
  The in-process session and handoff caches retain only the newest 100 records,
  list newest first, and can still patch an older persisted ID through targeted
  lookup without hydrating every historical record.
- Reuse one loopback HTTP client across MCP requests, reject a response above
  16 MiB, and close the client when the stdio MCP process exits.
- Enabling or disabling an MCP updates supported Agent user configurations and preserves unrelated entries.
- An online Skill installs its complete directory, including scripts, references, and assets.

## Recent notifications

- Dynamic shows all retained notifications without a display-count setting;
  Resource Manager history browsing remains separate.
- Repeated notifications with the same conversation ID are grouped into one
  item by default, play the notification sound, show a bottom-aligned `×N`
  watermark, and do not increase the recent-Agent count. A newly revealed
  unread watermark is pale orange; after acknowledgement it returns to the
  low-contrast gray used by older items.
- With conversation Token usage enabled and an exact supported snapshot
  available, hovering `×N` reports both values: `This conversation has
  notified you N times and used X tokens.` The Chinese locale uses
  `本轮会话已经提醒 N 次，共消耗 X Token`. The visible watermark remains
  only `×N`; when usage is disabled or unavailable, the previous repeat-only
  tooltip remains.
- **Settings → Recent Agents → Group repeated sessions** can disable grouping;
  when disabled, repeated notifications appear as separate items and increase
  the count. The choice persists after restart.
- Long Agent source and message text uses ellipsis without overflowing the
  Dynamic panel or Recent Agents manager.
- When a recent Agent message starts with a DingDong or FULI marker line, its
  description uses the next meaningful content line. Verify both the legacy
  `◇ FULI` form and the current `🌠 FULI · 知识增强` form.
- When more than six items exist, the `More` button opens Resource Manager directly at Recent Agents.
- A resumable Recent Agent item opens its exact conversation from both Dynamic and Resource Manager.
- Start matching conversation IDs from two known Agent clients, then complete
  only one. Its completion retains the original task and start time while the
  other client's run remains active; a generic `Agent` source may match only
  when the remaining context is unambiguous.
- Codex thread links, Claude Code, Gemini, and Kiro resume commands reopen the expected session.
- A valid `agent-launchers.json` can open Claude Code in a new iTerm tab; an
  invalid file fails visibly without silently falling back to Terminal.app.
- Cursor background-agent links open the exact conversation; local Cursor sessions fall back to the recorded workspace.
- An item without a safe resume target has no open affordance and does not launch a process.
- A failed launch keeps DingDong responsive and shows a visible error.
- The Kiro Stop hook records the session id and workspace needed to resume a conversation.

## Settings and notifications

- Switch among Follow System, English, Simplified Chinese, and Spanish. The
  compact popup, Resource Manager, Connected Devices, Settings, DEV panel,
  native right-click menus, tray menu, window titles, update notes, setup
  sentence, fallback completion message, and macOS permission/recovery dialogs
  update to or reopen in the selected language without mixed-language labels.
- Follow System resolves a supported operating-system language and deliberately
  falls back to English for every unsupported language.
- Spanish layouts keep controls readable without clipping or overflow. Product
  terms such as Prompt, Skill, MCP, Agent, Hook, Bridge, and Token remain
  consistent across screens.
- System/light/dark theme and window opacity render without clipped controls.
- Clipboard retention accepts 20–5,000 items and 1–730 days.
- Agent clipboard-content access defaults to off and persists after restart.
- Built-in, random, system, muted, and custom notification sounds behave as labeled.
- Notifications play the selected sound without requesting Dock icon attention.
- Completion hooks show the first useful sentence from the Agent's final reply;
  missing or unreadable hook context falls back to a generic completion message.
- A fallback completion alert is suppressed only after the same Agent's recent
  primary alert; interleaved Agents and separate fallback-only tasks remain
  independent.
- Choosing a custom sound uses the OS file picker; clearing it returns to the default.
- Version checking shows current/latest values, notes, failure state, website,
  and release links. It tries the Cloudflare Worker metadata mirror before the
  website and GitHub fallbacks, and a failed source does not prevent the next
  source from being checked.
- A newer release adds a small orange-red dot beside the popup version; current,
  unknown, checking, and failed states do not show the dot.
- Report a problem and Request a feature open the matching structured GitHub forms.
- A release build shows no lifecycle-statistics prompt. **Settings → Version**
  contains the default-on disclosure and switch, and an existing disabled
  preference remains disabled after upgrading.
- With lifecycle statistics enabled, a fresh successful launch sends exactly one `install`
  event, and the first successful launch after each version/build change sends
  exactly one `upgrade` event. Ordinary launches and feature use send nothing.
  An offline failure is retried with the same event ID on a later launch.
- Disabling lifecycle statistics sends no new event and discards any locally
  pending retry.
- Lifecycle requests contain only the documented random ID, version/build,
  platform, architecture, event type, and time. They contain no clipboard,
  file, Agent, activity, session, or feature-use data; the Worker stores only
  the HMAC installation hash in D1. No third-party analytics SDK or analytics
  build key is present.
- Memory and local storage usage can be refreshed without blocking navigation.
- Storage usage separates Clipboard images, text, files, and archive entries;
  category cleanup preserves the archive.
- macOS Settings and the Dock menu can open the menu-bar recovery assistant,
  and Command-dragging the status item restores its position.
- API port accepts 1024–65535 and states that restart is required.

## Accessibility and readability

- The Settings, Hide, Issues, workspace-tab, Clipboard monitoring, Clipboard
  filter, resource action, metric, Agent connection, and Agent Adapter controls
  expose explicit button, selected/toggled, enabled, label, and action semantics
  where their visual composition would otherwise be ambiguous.
- Workspace-tab semantics always include the configured shortcut, even when the
  visual shortcut hint is hidden.
- Recent-Agent counts, Agent metadata and timestamps, Activity status text,
  Clipboard group labels, Clipboard timestamps, the Plain text label, and
  resource tags use at least 10 px rather than the previous 7–9 px body/status
  sizes. Small DEV, MCP, and numeric badges may remain 8–9 px because their
  parent control exposes the complete accessible label.
- Settings and Resource Manager expose named semantic roots. The current macOS
  secondary-window accessibility bridge still needs a real VoiceOver pass
  because automated inspection may expose only the native window shell.

## Packaging

- `flutter analyze` passes.
- `flutter test` passes on macOS.
- `flutter test integration_test/desktop_release_acceptance_test.dart -d
  macos` passes with a real occupied loopback port, fallback bind, and `/health`
  request. Its product data stores are explicitly in-memory test substitutes.
- When that macOS test runner sends `SIGTERM`, the Debug host exits through
  AppKit without opening an “unexpectedly quit” report; actual crash signals
  remain unaffected.
- `flutter test --exclude-tags golden` passes on Windows.
- `flutter build macos --release` contains `Contents/MCP/bundle/bin/dingdong_mcp`.
- `flutter build windows --release` contains `mcp/bundle/bin/dingdong_mcp.exe`.
- The thin arm64 and x86_64 MCP bundles each pass a native JSON-RPC `tools/list` smoke test before packaging.
- The final MCP bundle contains native `arm64` and `x86_64` sub-bundles and one stable executable launcher path.
- The launcher selects and runs the native MCP successfully on both an Apple Silicon Mac and an Intel Mac.
- The Windows MCP executable passes `tools/list` on a Windows x64 machine.
- A Debug macOS build is named `DingDong DEV`, uses bundle id
  `com.dingdongbuddy.app.dev`, stores data under `DingDong DEV`, shows a DEV
  badge, and does not offer release updates.
- With Accessibility permission absent, **Settings → Quick paste permission →
  Open permission helper** opens the macOS Accessibility list and shows a
  floating native panel beside it. The current app card can be dragged into the
  system list, and the panel explains that any stale DingDong entry must first
  be selected and removed with **−** by the user. If **−** starts disabled,
  dragging once makes the stale entry removable; after removal, dragging the
  current app a second time allows the user to enable it.
- When Accessibility changes from denied to granted while the helper is open,
  DingDong closes the helper, shows and focuses the main popup first, switches
  it to Clipboard, waits for that view to render, and only then refreshes the
  permission state. The visible yellow **Open settings** banner splits into two
  jagged fragments, emits a short amber particle burst, and then collapses
  exactly once; reopening Clipboard does not replay the completion animation.
- The macOS release app metadata is version `1.6.4` build `67` and bundle id `com.dingdongbuddy.app`.
- The Windows executable metadata is version `1.6.4.67` and product name `DingDong`.
- Node 22 runs `npm ci`, `npm run check`, and a Wrangler dry-run for the PWA
  and relay before the desktop workflow can authorize a release.
- Deploy the device-link Worker from the tested `main` commit either through a
  configured, protected `device-link-production` environment or with an
  authenticated Wrangler session that supplies the exact release SHA. Finish
  before the desktop CI gate completes, or rerun the failed gate after
  deployment. Production
  `/v1/health` must report version `1.6.4` and that exact commit SHA; every
  allowlisted PWA asset hash and the CSP, HSTS, and nosniff headers must match.
- GitHub Pages remains unchanged while packages build. After the GitHub Release
  assets exist, the Release workflow sends a `deploy-release-pages`
  `repository_dispatch` whose `client_payload.source_ref` is the exact release
  tag. The current four-workflow chain exceeds GitHub's automatic `workflow_run`
  chaining limit, so versioned download links must not be exposed before this
  final deployment succeeds.
- The macOS DMG uses the DingDong volume icon and contains a branded background, `DingDong.app`, an `Applications` shortcut, and `安装与权限说明.txt`.
- The DMG background clearly points from DingDong to Applications and explains first launch and Accessibility permission.
- The app copied from the DMG passes `codesign --verify --deep --strict`.
- On Apple Silicon and Intel Macs, the installed app remains alive for at least 30 seconds and creates no new DingDong crash report.
- A tag build creates macOS DMG/ZIP plus Windows Setup/update-feed artifacts without modifying release metadata automatically.


## File transfer 1.6.1

- Pair updated desktop and mobile clients; send a file in both directions and check byte progress, speed, pause, resume and cancel. Repeat the same completed download.
- Transfer a file larger than 25 MB on a verified local WebRTC route. Change to relay mid-transfer: bytes stop and the UI waits for LAN; reconnect and verify file contents. Unknown routes, VPN interfaces and legacy clients retain the 25 MB boundary.
- Keep both apps open for automatic reconnect. Browser background throttling can pause delivery; returning to the page resumes when connected. Closing the sender discards its source handle and requires a new send.
- Mobile downloads use origin-private browser storage. Unsupported browsers retain the 25 MB limit; quota failures keep a retryable state. Cancel removes partial data; abandoned temporary files are cleaned after 24 hours on later transfers. File bodies never enter the relay's persistent storage.
- Confirm downloaded files in the system file manager: “transfer complete” confirms reception, while browser save completion is controlled by the browser.
- Check 320 px mobile width, long filenames, keyboard focus, and desktop Chinese/English/Spanish at narrow widths.


## Jev status and MCP discovery (1.6.3)

- With Jev installed and configured, GET `/plugins/jev/status` reports readiness without reading the credential value. A stalled vault metadata lookup returns `local_storage_failed` within two seconds and preserves the installed/enabled state, credentials, and usage ledger.
- If Jev status is unavailable or never responds, MCP `tools/list` returns all built-in tools within three seconds; subsequent requests continue. When status succeeds for an installed plugin, all four Jev tools remain discoverable.
- Run development and production dependency audits after a clean install. Both must report zero vulnerabilities; the locked deployment chain contains Wrangler 4.149.0 and sharp 0.35.5.


## Codex notification filtering and deduplication (1.6.4)

- Launch DingDong from Finder with a GUI-only PATH and no CODEX_CLI_PATH. Current ChatGPT.app and Codex.app nested CLI bundles must remain discoverable in user and system Applications folders; explicit executable overrides retain precedence.
- With subagent notifications off, primary and fallback callbacks for a known internal, non-persisted Codex thread must not play sound, flash, or add/update activity history. A persisted main conversation remains identifiable and openable.
- A deduplicated completion callback may enrich the existing activity record, but must not deliver a second native sound or flash. A fallback without a matching primary still notifies once.
- With attention notifications off and completion notifications on, an attention signal must not consume the next completion callback, with or without an explicit conversation ID.
# AI+ resource selection and taskbar reminders

- AI+ automatic resource selection starts off. Opening the page and refreshing
  usage must not make a provider request. Enabling selection affects the next
  Bridge call; verify candidate selection with a test provider, including empty,
  invalid-ID and timeout responses. Confirm local fallback, mandatory Prompts,
  explicit resource names, and independent scope validation on Skill load.
- Repeat the same Bridge selection to verify no extra model call; change task,
  context, resource version or provider to verify invalidation. Check internal
  receipts separately and confirm global totals exclude them by default.
- AI+ analysis stays reachable after scrolling; results appear at the top by
  category. Check narrow and wide windows, error messages and usage refresh.
- Disable completion and enable needs-input. Emit each through the development
  instance’s local Agent API: only attention should mark the tray. Re-enable completion and test
  both colors/styles; a later completion must not replace an unread attention
  marker. Acknowledge, restart and verify count/type restoration. Check reduced
  animation settings. Perform these checks separately on macOS and Windows.

### Notification border visit boundary

- Open a panel with both historical and new notifications. Only rows above “Last seen here” have colored borders; historical rows have gray borders.
- Wait at least five seconds and open a conversation. New borders remain colored for the current visit, and the conversation-open icon changes independently.
- Hide the panel, receive a new notification, and reopen it. Earlier rows become gray, the latest row is colored, and the divider separates them. Temporary reminders retain dashed outlines.
