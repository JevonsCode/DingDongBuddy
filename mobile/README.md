# DingDong for Android

The Flutter companion pairs with a computer over the encrypted device link.
Each computer has a separate clipboard view, search, local stars, and a send
draft. Search covers titles, text, sources and file names. The phone reads
text beyond the initial preview from its local service only for the active,
connected computer. A match past that preview returns a short excerpt.
Tap the excerpt to open the original text directly at the highlighted line.
For a regular preview, use **Show full text**. Rotation and larger type
preserve the reading position. Copy asks for the exact
item revision that was tapped. A delayed result cannot replace a later copy
or cross to another computer. Stars retain identifiers only.

AI reminders share one inbox card and Android notification per computer and
session. Opening a card shows its timeline and marks the featured request
and the displayed completion records as read. Other requests stay unread
until you tap **Mark as read** beside one or reopen the card
with that request at the front. The list's **Mark all read** action still
applies to every visible conversation. Tap the selected tab again to return to the top of a list
without clearing its filters or marking reminders as read. The
desktop can set `sessionKey` to an empty string to keep a reminder separate.
For older senders without the field, grouping requires both a source and a
conversation ID.

Tapping **View request** on an Android notification opens that exact
occurrence without marking it read or approving anything. **Remind in 10 min**
pauses just that request on this phone. The foreground service checks the
latest desktop state and alert preferences before posting again. If the
computer is offline the phone waits for reconnection and a fresh snapshot.
The service does not schedule an alarm or bypass Do Not Disturb.

A desktop can send `resolvedActivityIds` or `completed[].resolved` in
`agent.state` to retire exact requests permanently. Each pairing remembers
the latest 4,096 resolved IDs and up to 256 notification tags so a late push
or a page change does not bring them back. `suspendedActivityIds` temporarily
withdraws requests while a reply is being submitted. Removing an ID from
that array restores the outstanding request only if still relevant.
A different pending request in the same conversation can take its place
silently, while a different computer has a separate notification.

An unread request stays at the front of its conversation even if the desktop
later reports completion. Search includes earlier activity details and running
tasks. Opening a search result jumps to the matching text on the timeline
without changing read status. The two
tabs keep separate queries. Switching computers clears both
queries and closes previews for the previous computer. Sensitive items expose
only a placeholder in the unfiltered list, including when a preview is already
open as the classification changes.

The app opens in Simplified Chinese by default. Use the language button
before pairing or the globe in device settings to choose English. Android
remembers the choice across restarts. Switching languages keeps the original
clipboard entries, computer names, reminders and drafts in their own language.

Offline alerts from the past 24 hours are grouped in a quiet summary for
each computer. Tapping a summary opens that computer's **Missed** filter
without marking anything as read. Reading one missed conversation leaves
later live updates unread, even in that same conversation. Choose **All**
to see the full timeline. Replayed updates and older snapshots cannot create
new alerts for the same occurrence during a connection.

The phone sends `agent.seen` with `readScope: "events"` and at most 40
`activityIds` per message, including on reconnect. Use a desktop that
supports this field to keep independent requests unread on both devices.
Older desktops may still mark an entire conversation as read.

Settings reports alert transit time only for a live alert with a usable
send timestamp. Reconnecting clears the previous measurement. Android's
notification settings determine how the system presents an alert. The app
offers notification permission automatically on the first pairing only.
When Android blocks one category, use its row or its test action to open
the corresponding Android settings.

A paired computer can send a file directly. A reply to a phone download
requires a pending request for that file and its current revision. A
changed or sensitive record cancels the request. After 30 seconds without
progress, the phone discards the partial copy and you can retry.
The app ignores recent duplicate transfer IDs in memory. A separate
download of the same name keeps both files.

See [Android companion notes](../docs/product/android-companion.md) for
platform requirements, notification channels and release signing.

## Build and test

Run from `mobile` with Flutter 3.44.6 and Android Studio's JBR.

```sh
flutter pub get
flutter analyze
flutter test
flutter build apk --debug
```

The standard debug build uses `com.dingdongbuddy.companion`. To leave the
existing app and pairings untouched, use this separate acceptance build
(`com.dingdongbuddy.companion.acceptance`) instead. Use a fresh PowerShell
window for the following command and close it afterward.

```powershell
$env:GRADLE_OPTS = '-Dorg.gradle.project.dingdongAcceptance=true'
flutter build apk --debug
```

Both variants write `build/app/outputs/flutter-apk/app-debug.apk`. Copy
the APK before building the other variant.

For an ARM64 preview alongside **both** of those packages, use a separate
PowerShell session. This builds `com.dingdongbuddy.companion.preview`
(DingDong 预览). The release build uses the debug signing key for local testing.

```powershell
$env:GRADLE_OPTS = '-Dorg.gradle.project.dingdongPreview=true'
flutter build apk --release --target-platform android-arm64 --build-name=0.4.6 --build-number=13
```

## Exercise the paired UI without a public relay

Use Node 24 and install the relay's dependencies with
`npm ci --prefix ../device_link_relay` if needed. On a test emulator, install
the acceptance APK and replace `emulator-5554` below with its serial.

```sh
adb -s emulator-5554 reverse tcp:19671 tcp:19671
node tool/fake_desktop_host.mjs --local-port 19671 --state build/qa-link.json --seconds 600 --sequence clipboard,threads --every-hello 1
```

Pair the app with the printed link. The fixture sends a command, a file, one
running task and three reminders across two sessions. Open the two-event card
and verify that the other session remains unread. Reconnecting repeats the
sequence. The host and its state file contain test data and a pairing secret.
Keep both the link and the state file private. Use `adb -s emulator-5554 reverse --remove
tcp:19671` after testing.

For a visual and notification regression check, use
`--sequence workday,interleave` with `--local-port`. It loads synthetic text,
links, code and files, then sends request A, request B, and completion A as
both snapshots and live updates. Expect two pending conversations. Open A and
verify that only B remains unread in the app and the Android notification
shade. The normal foreground service notification also remains present.
Use `--name` with a fresh state file to label the test computer. Add
`--language en` for English sample entries, independently of the UI language.
Add `--retries 12` to replay each of the three interleaved reminders another
12 times with new transport IDs. The first connection should still show
exactly two reminder notifications. With `--every-hello 1`, reminders dated
before a reconnect can appear in a single quiet summary.

To exercise two independent requests in one conversation on a test emulator,
use `--sequence samechat --local-port 19671 --retries 12`. Searching for
`SVG` and opening the first request must send no receipt. Clear the search
and tap the card. The first `agent.seen` message should include only the
`qa-motion` and `qa-export` IDs. The second receipt should contain only
`qa-icons` after using **Mark this request read** on the older request or
returning to the list and reopening that card. Both receipts include
`readScope: "events"`.

To test long text, choose `--sequence reading,interleave --language en`
with `--local-port`. Search for `review` and verify that the full short
titles remain visible. Search for `Orchid` and tap the excerpt with the
keyboard still open. The highlighted line should be in view, well beyond
the initial 600 UTF-16 units. Rotate at 200% text size and verify that
the match remains visible. Searching for `hidden` returns no results.

To test v1 file delivery on an isolated emulator, choose
`--sequence workday,files --language en` with `--local-port`. A direct
desktop send and its replay should leave a single **QA from computer.txt**.
An unmatched reply named **QA expired.txt** should be dropped. Tap the
download icon on **Review checklist.txt** to receive a separate copy.

Without `--local-port`, the host connects to the configured relay (public by
default). Keep the flag for isolated testing.
