import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:dingdong/core/models/clipboard_record.dart';
import 'package:dingdong/core/models/resource.dart';
import 'package:dingdong/core/platform/clipboard_gateway.dart';
import 'package:dingdong/features/activity/domain/agent_activity.dart';
import 'package:dingdong/features/activity/domain/agent_conversation_target.dart';
import 'package:dingdong/features/activity/domain/agent_notification_kind.dart';
import 'package:dingdong/features/activity/domain/agent_task_run.dart';
import 'package:dingdong/features/activity/ui/activity_controller.dart';
import 'package:dingdong/features/agent_api/data/ding_request.dart';
import 'package:dingdong/features/clipboard/data/clipboard_repository.dart';
import 'package:dingdong/features/clipboard/domain/clipboard_device_source.dart';
import 'package:dingdong/features/device_link/data/device_link_session.dart';
import 'package:dingdong/features/device_link/data/device_link_store.dart';
import 'package:dingdong/features/device_link/data/lan_computer_link.dart';
import 'package:dingdong/features/device_link/data/secure_message_codec.dart';
import 'package:dingdong/features/device_link/domain/device_link_models.dart';
import 'package:dingdong/features/device_link/ui/device_link_controller.dart';
import 'package:dingdong/features/library/data/file_library_inbox.dart';
import 'package:dingdong/features/library/domain/library_bundle.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test(
    'file transfer history survives a controller restart with names and timestamps',
    () async {
      final harness = await _connectedHarness(autoSend: false);
      addTearDown(harness.dispose);
      harness.session.emit(
        const DeviceLinkMessageEvent({
          'type': 'file.start',
          'transferId': 'history-test',
          'name': 'saved.txt',
          'size': 0,
        }),
      );
      await _waitUntil(
        () => harness.directory.listSync().whereType<File>().any(
          (f) => f.path.endsWith('.part'),
        ),
      );
      harness.session.emit(
        const DeviceLinkMessageEvent({
          'type': 'file.end',
          'transferId': 'history-test',
        }),
      );
      await _waitUntil(() => harness.clipboardStore.list(limit: 5).isNotEmpty);
      expect(harness.controller.fileTransfers, hasLength(1));
      expect(harness.controller.fileTransfers.single.name, 'saved.txt');
      await harness.controller.shutdown();
      final restored = DeviceLinkController(
        store: harness.store,
        clipboardStore: harness.clipboardStore,
        transferDirectory: harness.directory,
        pwaBaseUrl: Uri.parse('https://relay.example/app/'),
        relayBaseUrl: Uri.parse('https://relay.example'),
        sessionFactory: ({required relayUrl, required room, required secret}) =>
            _FakeDeviceLinkSession(),
      );
      addTearDown(() async {
        await restored.shutdown();
        restored.dispose();
      });
      await restored.start();
      final record = restored.fileTransfers.single;
      expect(record.name, 'saved.txt');
      expect(record.toJson()['deviceName'], 'iPhone');
      expect(record.toJson()['finishedAt'], isNotNull);
      expect(record.toJson()['archived'], isTrue);
    },
  );

  test(
    'resource sharing waits for the welcome before listing a computer',
    () async {
      final harness = await _connectedHarness(
        autoSend: false,
        deviceKind: LinkedDeviceKind.computer,
      );
      addTearDown(harness.dispose);
      final offeredBeforeWelcome = Completer<bool>();
      harness.session.onSend = (message) {
        if (message['type'] == 'welcome') {
          offeredBeforeWelcome.complete(
            harness.controller.libraryShareTargets.isNotEmpty,
          );
        }
      };
      harness.session.emit(
        const DeviceLinkMessageEvent({
          'type': 'hello',
          'fileTransferVersion': 2,
          'libraryBundleVersion': 1,
          'device': {
            'id': 'phone-one',
            'name': 'Office Mac',
            'kind': 'computer',
          },
        }),
      );

      expect(
        await offeredBeforeWelcome.future.timeout(const Duration(seconds: 5)),
        isFalse,
      );
      await _waitUntil(
        () => harness.controller.libraryShareTargets.length == 1,
      );

      harness.session.connectedValue = false;
      harness.session.emit(
        const DeviceLinkStatusEvent(DeviceConnectionStatus.disconnected),
      );
      await _waitUntil(() => !harness.controller.isConnected('phone-one'));
      harness.session.connectedValue = true;
      harness.session.emit(
        const DeviceLinkStatusEvent(DeviceConnectionStatus.connected),
      );
      await _waitUntil(() => harness.controller.isConnected('phone-one'));
      expect(harness.controller.libraryShareTargets, isEmpty);
    },
  );

  test(
    'two controllers pair and share clipboard and resources over LAN without a relay',
    () async {
      final directory = await Directory.systemTemp.createTemp(
        'dingdong-lan-controllers-',
      );
      final hostLan = LanComputerLink.loopbackTest();
      final peerLan = LanComputerLink.loopbackTest();
      final hostClipboard = InMemoryClipboardStore([
        _record('local', 'LAN clipboard'),
      ]);
      final peerClipboard = InMemoryClipboardStore();
      final inboxDirectory = Directory('${directory.path}/inbox');
      final peerInbox = FileLibraryInbox(inboxDirectory);
      final hostStore = FileDeviceLinkStore(
        File('${directory.path}/host.json'),
      );
      final peerStore = FileDeviceLinkStore(
        File('${directory.path}/peer.json'),
      );
      var hostClipboardOnly = false;
      var peerClipboardOnly = false;
      final host = DeviceLinkController(
        clipboardOnly: () => hostClipboardOnly,
        store: hostStore,
        clipboardStore: hostClipboard,
        transferDirectory: Directory('${directory.path}/host'),
        pwaBaseUrl: null,
        relayBaseUrl: null,
        computerLink: hostLan,
        sessionFactory: ({required relayUrl, required room, required secret}) =>
            throw StateError('Public relay forbidden'),
      );
      final peer = DeviceLinkController(
        clipboardOnly: () => peerClipboardOnly,
        store: peerStore,
        clipboardStore: peerClipboard,
        transferDirectory: Directory('${directory.path}/peer'),
        pwaBaseUrl: null,
        relayBaseUrl: null,
        computerLink: peerLan,
        onLibraryBundleReceived: peerInbox.receive,
        peerSessionFactory:
            ({required relayUrl, required room, required secret}) =>
                throw StateError('Public relay forbidden'),
      );
      addTearDown(() async {
        await host.shutdown();
        await peer.shutdown();
        host.dispose();
        peer.dispose();
        await directory.delete(recursive: true);
      });
      await host.start();
      await peer.start();
      await host.beginComputerPairing();
      await peer.refreshComputers();
      final defaultComputerName = host.localDevice.name;
      expect(host.localComputerName, defaultComputerName);
      await host.setLocalComputerName('  书房 Mac  ');
      expect(host.localComputerName, '书房 Mac');
      expect(host.localDevice.name, defaultComputerName);
      expect((await hostStore.load())!.computerName, '书房 Mac');
      hostLan.receiveAdvertisement(
        utf8.encode(jsonEncode(peerLan.advertisement)),
        InternetAddress.loopbackIPv4,
      );
      peerLan.receiveAdvertisement(
        utf8.encode(jsonEncode(hostLan.advertisement)),
        InternetAddress.loopbackIPv4,
      );
      expect(peer.nearbyComputers.single.name, '书房 Mac');
      await peer.joinNearbyComputer(
        host.localDevice.id,
        host.computerPairingCode!,
      );
      Future<void> waitFor(bool Function() predicate) async {
        for (var i = 0; i < 200 && !predicate(); i++) {
          await Future<void>.delayed(const Duration(milliseconds: 20));
        }
        expect(predicate(), isTrue);
      }

      await waitFor(
        () => host.connectedDeviceCount == 1 && peer.connectedDeviceCount == 1,
      );
      expect(host.computerAddressOf(peer.localDevice.id), '127.0.0.1');
      expect(peer.devices.single.lanAddress, '127.0.0.1');
      expect(peer.devices.single.name, '书房 Mac');
      expect(
        clipboardDeviceProfiles(peer.devices)[host.localDevice.id]?.label,
        '书房 Mac',
      );
      await peer.setComputerRemark(host.localDevice.id, '  家里常用  ');
      expect(peer.devices.single.remark, '家里常用');
      expect(
        clipboardDeviceProfiles(peer.devices)[host.localDevice.id]?.label,
        '家里常用',
      );
      expect(host.devices.single.remark, isEmpty);
      expect((await peerStore.load())!.devices.single.remark, '家里常用');
      final originalTrust = peer.devices.single;
      await expectLater(
        peer.setComputerAddress(host.localDevice.id, '8.8.8.8'),
        throwsFormatException,
      );
      await peer.setComputerAddress(host.localDevice.id, '127.0.0.1');
      await waitFor(
        () => host.connectedDeviceCount == 1 && peer.connectedDeviceCount == 1,
      );
      final updated = peer.devices.single;
      expect(updated.id, originalTrust.id);
      expect(updated.room, originalTrust.room);
      expect(updated.secret, originalTrust.secret);
      expect(updated.remark, '家里常用');
      expect(updated.lanAddress, '127.0.0.1');
      expect(updated.manuallyDisconnected, isFalse);
      expect(host.devices.single.relayUrl, isNull);
      expect(
        peer.devices.single.transportPreference,
        DeviceLinkTransportPreference.localNetwork,
      );
      await host.shareRecord(
        hostClipboard.list(limit: 1).single,
        peer.localDevice.id,
      );
      await waitFor(
        () => peerClipboard
            .list(limit: 10)
            .any((r) => r.content == 'LAN clipboard'),
      );
      await waitFor(() => host.libraryShareTargets.length == 1);
      expect(host.libraryShareTargets.single.id, peer.localDevice.id);
      expect(
        peer.libraryShareTargets,
        isEmpty,
      ); // The other side did not advertise inbox support.
      final now = DateTime.utc(2026);
      final bundle = LibraryBundle.encode([
        Resource(
          id: 'shared-prompt',
          type: ResourceType.prompt,
          title: 'Shared prompt',
          content: 'Review the release checklist.',
          createdAt: now,
          updatedAt: now,
        ),
      ], generatedAt: now);
      expect(
        await host.sendLibraryBundle(peer.localDevice.id, bundle),
        'completed',
      );
      final reopenedInbox = FileLibraryInbox(inboxDirectory);
      final receivedBundle = (await reopenedInbox.list()).single;
      expect(receivedBundle.sender, '家里常用');
      expect(await reopenedInbox.read(receivedBundle.id), bundle);
      expect(peerClipboard.list(limit: 10).map((r) => r.content), [
        'LAN clipboard',
      ]);
      expect(
        host.fileTransfers
            .singleWhere(
              (transfer) => transfer.name == 'dingdong-resources.json',
            )
            .status,
        'completed',
      );

      hostClipboardOnly = true;
      expect(host.libraryShareTargets, isEmpty);
      await expectLater(
        host.sendLibraryBundle(peer.localDevice.id, bundle),
        throwsStateError,
      );
      hostClipboardOnly = false;
      peerClipboardOnly = true;
      expect(
        await host.sendLibraryBundle(peer.localDevice.id, bundle),
        'failed',
      );
      expect(await reopenedInbox.list(), hasLength(1));

      final received = peerClipboard
          .list(limit: 10)
          .singleWhere((record) => record.content == 'LAN clipboard');
      final origin = clipboardDeviceOrigin(received.tags, received.sources);
      expect(origin?.id, host.localDevice.id);
      expect(origin?.isComputer, isTrue);
      await peer.shareRecord(
        peerClipboard.list(limit: 1).single,
        host.localDevice.id,
      );
      await host.setTransportPreference(
        peer.localDevice.id,
        DeviceLinkTransportPreference.serviceRelay,
      );
      expect(
        host.devices.single.transportPreference,
        DeviceLinkTransportPreference.localNetwork,
      );
      await host.disconnect(peer.localDevice.id);
      expect(host.devices.single.manuallyDisconnected, isTrue);
      await host.reconnect(peer.localDevice.id);
      await waitFor(
        () => host.connectedDeviceCount == 1 && peer.connectedDeviceCount == 1,
      );
      await peer.setComputerRemark(host.localDevice.id, '');
      expect((await peerStore.load())!.devices.single.remark, isEmpty);
      await host.setLocalComputerName('  ');
      expect(hostLan.advertisement['name'], defaultComputerName);
      expect((await hostStore.load())!.computerName, isEmpty);
    },
  );
  test('LAN capability is resent after a direct route reconnects', () async {
    final harness = await _connectedHarness(autoSend: false);
    addTearDown(harness.dispose);
    harness.session.emit(
      const DeviceLinkMessageEvent({
        'type': 'hello',
        'fileTransferVersion': 2,
        'device': {'id': 'phone-one', 'name': 'Phone', 'kind': 'phone'},
      }),
    );
    await _flushEvents();
    for (final transport in [
      DeviceLinkActiveTransport.localNetwork,
      DeviceLinkActiveTransport.serviceRelay,
      DeviceLinkActiveTransport.localNetwork,
    ]) {
      harness.session.activeTransportValue = transport;
      harness.session.emit(DeviceLinkTransportEvent(transport));
      await _flushEvents();
      final capabilities = harness.session.sent
          .where((message) => message['type'] == 'file.capabilities')
          .toList();
      expect(
        capabilities.last['lan'],
        transport == DeviceLinkActiveTransport.localNetwork,
      );
    }
    expect(
      harness.session.sent
          .where(
            (message) =>
                message['type'] == 'file.capabilities' &&
                message['lan'] == true,
          )
          .length,
      greaterThanOrEqualTo(2),
    );
  });

  test(
    'manual disconnect retains a received file breakpoint as waiting',
    () async {
      final harness = await _connectedHarness(autoSend: false);
      addTearDown(harness.dispose);
      harness.session.emit(
        const DeviceLinkMessageEvent({
          'type': 'hello',
          'fileTransferVersion': 2,
          'device': {'id': 'phone-one', 'name': 'Phone', 'kind': 'phone'},
        }),
      );
      await _flushEvents();
      harness.session.emit(
        const DeviceLinkMessageEvent({
          'type': 'transfer.offer',
          'id': 'partial',
          'request': '1',
          'name': 'sample.bin',
          'size': 100,
          'fingerprint': 'sample',
        }),
      );
      await _waitUntil(() => harness.controller.fileTransfers.isNotEmpty);
      expect(harness.controller.fileTransfers.single.status, 'transferring');
      await harness.controller.disconnect('phone-one');
      expect(harness.controller.fileTransfers.single.status, 'waiting');
      expect(harness.controller.fileTransfers.single.detail, 'connection_lost');
    },
  );

  group('device link security envelope', () {
    test('legacy linked devices authorize no clipboard history', () {
      final LinkedDevice device = LinkedDevice.fromJson(<String, Object?>{
        'id': 'legacy-phone',
        'name': '旧连接',
        'kind': 'phone',
        'platform': 'android-pwa',
        'room': 'abcdefghijklmnopqrstuvwx',
        'secret': _secret,
        'autoSendClipboard': false,
        'receiveAgentNotifications': true,
        'vibrationEnabled': true,
        'manuallyDisconnected': false,
        'pairedAt': '2026-08-08T00:00:00.000Z',
      });

      expect(device.sharedClipboardItemIds, isEmpty);
      expect(device.toJson()['sharedClipboardItemIds'], isEmpty);
    });

    test(
      'legacy computer links keep reminders off unless explicitly enabled',
      () {
        final LinkedDevice device = LinkedDevice.fromJson(<String, Object?>{
          'id': 'legacy-computer',
          'name': '旧电脑',
          'kind': 'computer',
          'platform': 'macos',
          'room': 'abcdefghijklmnopqrstuvwx',
          'secret': _secret,
          'autoSendClipboard': false,
          'vibrationEnabled': false,
          'manuallyDisconnected': false,
          'pairedAt': '2026-08-08T00:00:00.000Z',
        });

        expect(device.receiveAgentNotifications, isFalse);
        expect(device.autoSendClipboard, isFalse);
      },
    );

    test(
      'pairing payload round-trips without putting the key in the URL query',
      () {
        final DevicePairingPayload payload = DevicePairingPayload(
          room: 'abcdefghijklmnopqrstuvwx',
          secret: _secret,
          hostId: 'desktop-one',
          hostName: 'Studio',
          relayUrl: Uri.parse('https://relay.example'),
        );

        final DevicePairingPayload decoded = DevicePairingPayload.decode(
          payload.encode(),
        );
        final Uri pairingUrl = Uri.parse(
          'https://relay.example/app/#pair=${payload.encode()}',
        );

        expect(decoded.room, payload.room);
        expect(decoded.secret, payload.secret);
        expect(decoded.hostName, 'Studio');
        expect(pairingUrl.query, isEmpty);
        expect(
          DevicePairingPayload.decode(
            pairingUrl.fragment.substring('pair='.length),
          ).secret,
          payload.secret,
          reason: 'The QR fragment is never sent in the HTTP request.',
        );
      },
    );

    test(
      'computer pairing input rejects weak tokens and relay credentials',
      () {
        String encode({required String secret, required Uri relay}) =>
            DevicePairingPayload(
              room: 'abcdefghijklmnopqrstuvwx',
              secret: secret,
              hostId: 'desktop-one',
              hostName: 'Studio',
              relayUrl: relay,
            ).encode();

        expect(
          () => DevicePairingPayload.parseInput(
            encode(
              secret: 'too-short',
              relay: Uri.parse('https://relay.example'),
            ),
          ),
          throwsFormatException,
        );
        expect(
          () => DevicePairingPayload.parseInput(
            encode(
              secret: _secret,
              relay: Uri.parse('https://user:pass@relay.example'),
            ),
          ),
          throwsFormatException,
        );
      },
    );

    test('encrypted messages reject a modified envelope', () async {
      final SecureMessageCodec codec = SecureMessageCodec.fromBase64Url(
        _secret,
      );
      final String envelope = await codec.seal(<String, Object?>{
        'type': 'clipboard.create',
        'content': 'only after Send',
      });

      expect(await codec.open(envelope), <String, Object?>{
        'type': 'clipboard.create',
        'content': 'only after Send',
      });
      final List<int> bytes = base64Url.decode(base64Url.normalize(envelope));
      bytes[bytes.length - 1] ^= 1;

      await expectLater(
        codec.open(base64Url.encode(bytes).replaceAll('=', '')),
        throwsA(anything),
      );
    });

    test('desktop codec opens the browser Web Crypto envelope format', () async {
      final SecureMessageCodec codec = SecureMessageCodec.fromBase64Url(
        _secret,
      );

      expect(
        await codec.open(
          'AAECAwQFBgcICQoLY6OdCW1s-3NV2oDwjjdO1sNK1-JtB1ULNLkG2Kyqn6lwjCm-g_Zru-FR_6pLKQ',
        ),
        <String, Object?>{'type': 'hello', 'value': 'web'},
      );
    });
  });

  group('device link direction rules', () {
    test(
      'desktop auto-send is off until its one-way switch is enabled',
      () async {
        final _Harness harness = await _connectedHarness(autoSend: false);
        addTearDown(harness.dispose);
        final ClipboardRecord local = _record('local', '电脑复制的内容');

        await harness.controller.handleLocalClipboard(local);
        expect(harness.session.sent, isEmpty);

        await harness.controller.setAutoSendClipboard('phone-one', true);
        await harness.controller.handleLocalClipboard(local);

        expect(harness.session.sent, hasLength(1));
        expect(harness.session.sent.single['type'], 'clipboard.upsert');
        expect(harness.session.sent.single['manual'], false);
        expect(
          harness.store.document!.devices.single.autoSendClipboard,
          isTrue,
        );
        expect(
          harness.store.document!.devices.single.sharedClipboardItemIds,
          <String>['local'],
        );

        harness.session.sent.clear();
        await harness.controller.handleLocalClipboard(
          local.copyWith(updatedAt: DateTime.utc(2026, 8, 7, 23, 59)),
        );
        expect(
          harness.session.sent,
          isEmpty,
          reason: 'Auto-send never backfills a record from before pairing.',
        );
      },
    );

    test('manual share can explicitly authorize an existing record', () async {
      final ClipboardRecord existing = _record(
        'existing',
        '连接前已经存在，但用户主动选择发送',
      ).copyWith(updatedAt: DateTime.utc(2026, 8, 7, 23, 59));
      final _Harness harness = await _connectedHarness(
        autoSend: false,
        clipboardRecords: <ClipboardRecord>[existing],
      );
      addTearDown(harness.dispose);

      await harness.controller.shareRecord(existing, 'phone-one');

      expect(harness.session.sent.single['manual'], isTrue);
      expect(
        harness.store.document!.devices.single.sharedClipboardItemIds,
        <String>['existing'],
      );
    });

    test('manual share rejects text above the 128 KiB UTF-8 limit', () async {
      final ClipboardRecord oversized = _record(
        'oversized',
        List<String>.filled(deviceLinkMaximumTextBytes + 1, 'a').join(),
      );
      final _Harness harness = await _connectedHarness(
        autoSend: false,
        clipboardRecords: <ClipboardRecord>[oversized],
      );
      addTearDown(harness.dispose);

      await expectLater(
        harness.controller.shareRecord(oversized, 'phone-one'),
        throwsA(
          isA<DeviceLinkTextTooLargeException>().having(
            (DeviceLinkTextTooLargeException error) => error.actualBytes,
            'actualBytes',
            deviceLinkMaximumTextBytes + 1,
          ),
        ),
      );

      expect(harness.session.sent, isEmpty);
      expect(
        harness.store.document!.devices.single.sharedClipboardItemIds,
        isEmpty,
        reason: 'A rejected item must never be presented as shared.',
      );
    });

    test(
      'files are downloadable only after being sent to the device',
      () async {
        final Directory directory = await Directory.systemTemp.createTemp(
          'dingdong-shared-file-test-',
        );
        final File file = File('${directory.path}/private-before-share.txt');
        await file.writeAsString('only after explicit share');
        final DateTime now = DateTime.utc(2026, 8, 8, 8);
        final ClipboardRecord record = ClipboardRecord(
          id: 'host-file',
          group: '',
          title: 'private-before-share.txt',
          content: file.path,
          tags: const <String>['clipboard', 'file', 'file-url'],
          pinned: false,
          enabled: true,
          activation: 'taskMatch',
          createdAt: now,
          updatedAt: now,
        );
        final _Harness harness = await _connectedHarness(
          autoSend: false,
          clipboardRecords: <ClipboardRecord>[record],
        );
        addTearDown(() async {
          await harness.dispose();
          if (await directory.exists()) await directory.delete(recursive: true);
        });

        harness.session.emit(
          const DeviceLinkMessageEvent(<String, Object?>{
            'type': 'file.request',
            'itemId': 'host-file',
          }),
        );
        await _flushEvents();
        expect(harness.session.sent, isEmpty);

        await harness.controller.shareRecord(record, 'phone-one');
        harness.session.sent.clear();
        harness.session.emit(
          const DeviceLinkMessageEvent(<String, Object?>{
            'type': 'file.request',
            'itemId': 'host-file',
          }),
        );
        await _waitUntil(
          () => harness.session.sent.any(
            (Map<String, Object?> value) => value['type'] == 'file.end',
          ),
        );

        expect(
          harness.session.sent.map(
            (Map<String, Object?> value) => value['type'],
          ),
          <Object?>['file.start', 'file.chunk', 'file.end'],
        );
      },
    );

    test(
      'phone content appears only after an explicit create message',
      () async {
        final _Harness harness = await _connectedHarness(autoSend: false);
        addTearDown(harness.dispose);

        expect(harness.clipboardStore.list(limit: 50), isEmpty);
        harness.session.emit(
          const DeviceLinkMessageEvent(<String, Object?>{
            'type': 'settings.update',
            'agentNotificationsEnabled': 'malformed',
          }),
        );
        await _flushEvents();
        expect(harness.clipboardStore.list(limit: 50), isEmpty);

        harness.session.emit(
          const DeviceLinkMessageEvent(<String, Object?>{
            'type': 'clipboard.create',
            'content': '用户在输入框里手动粘贴后点击了发送',
          }),
        );
        await _flushEvents();

        final ClipboardRecord received = harness.clipboardStore
            .list(limit: 50)
            .single;
        expect(received.content, '用户在输入框里手动粘贴后点击了发送');
        expect(received.source, 'From iPhone');
        expect(received.tags, contains('device-origin:phone-one'));
      },
    );

    test('phone text limit is measured in UTF-8 bytes', () async {
      final _Harness harness = await _connectedHarness(autoSend: false);
      addTearDown(harness.dispose);
      final String exact = '${List<String>.filled(43690, '你').join()}ab';
      expect(utf8.encode(exact), hasLength(deviceLinkMaximumTextBytes));

      harness.session.emit(
        DeviceLinkMessageEvent(<String, Object?>{
          'type': 'clipboard.create',
          'requestId': 'exact-limit',
          'content': exact,
        }),
      );
      await _flushEvents();
      expect(harness.clipboardStore.list(limit: 50), hasLength(1));
      expect(harness.session.sent, isEmpty);

      harness.session.emit(
        DeviceLinkMessageEvent(<String, Object?>{
          'type': 'clipboard.create',
          'requestId': 'over-limit',
          'content': '${exact}a',
        }),
      );
      await _flushEvents();

      expect(harness.clipboardStore.list(limit: 50), hasLength(1));
      expect(harness.session.sent, hasLength(1));
      expect(harness.session.sent.single, <String, Object?>{
        'type': 'request.rejected',
        'requestType': 'clipboard.create',
        'requestId': 'over-limit',
        'code': 'text_too_large',
        'maximumBytes': deviceLinkMaximumTextBytes,
      });
    });

    test('phone file is saved by the host only after file.end', () async {
      final _Harness harness = await _connectedHarness(autoSend: false);
      addTearDown(harness.dispose);
      final String encoded = base64Encode(utf8.encode('LAN file'));

      harness.session.emit(
        const DeviceLinkMessageEvent(<String, Object?>{
          'type': 'file.start',
          'transferId': 'transfer-one',
          'name': '../note.txt',
          'size': 8,
        }),
      );
      harness.session.emit(
        DeviceLinkMessageEvent(<String, Object?>{
          'type': 'file.chunk',
          'transferId': 'transfer-one',
          'index': 0,
          'data': encoded,
        }),
      );
      await _flushEvents();
      expect(harness.clipboardStore.list(limit: 50), isEmpty);
      await _waitUntil(
        () => harness.directory.listSync().whereType<File>().any(
          (File file) => file.path.endsWith('.part') && file.lengthSync() == 8,
        ),
      );
      final File partial = harness.directory
          .listSync()
          .whereType<File>()
          .singleWhere((File file) => file.path.endsWith('.part'));
      expect(await partial.length(), 8);

      harness.session.emit(
        const DeviceLinkMessageEvent(<String, Object?>{
          'type': 'file.end',
          'transferId': 'transfer-one',
        }),
      );
      await _waitUntil(() => harness.clipboardStore.list(limit: 50).isNotEmpty);

      final ClipboardRecord received = harness.clipboardStore
          .list(limit: 50)
          .single;
      expect(received.title, 'note.txt');
      expect(received.kind, ClipboardKind.file);
      expect(await File(received.content).readAsString(), 'LAN file');
    });

    test(
      'incomplete phone uploads are bounded and removed on shutdown',
      () async {
        final _Harness harness = await _connectedHarness(autoSend: false);
        addTearDown(harness.dispose);

        for (
          var index = 0;
          index < deviceLinkMaximumConcurrentFileUploads + 2;
          index += 1
        ) {
          harness.session.emit(
            DeviceLinkMessageEvent(<String, Object?>{
              'type': 'file.start',
              'transferId': 'pending-$index',
              'name': 'pending-$index.bin',
              'size': deviceLinkMaximumFileBytes,
            }),
          );
        }
        await _waitUntil(
          () =>
              harness.directory
                  .listSync()
                  .whereType<File>()
                  .where((File file) => file.path.endsWith('.part'))
                  .length ==
              deviceLinkMaximumConcurrentFileUploads,
        );

        expect(
          harness.directory.listSync().whereType<File>().where(
            (File file) => file.path.endsWith('.part'),
          ),
          hasLength(deviceLinkMaximumConcurrentFileUploads),
        );
        await harness.controller.shutdown();
        expect(
          harness.directory.listSync().whereType<File>().where(
            (File file) => file.path.endsWith('.part'),
          ),
          isEmpty,
        );
      },
    );

    test('one malformed message does not block later device events', () async {
      final _Harness harness = await _connectedHarness(autoSend: false);
      addTearDown(harness.dispose);

      harness.session.emit(
        const DeviceLinkMessageEvent(<String, Object?>{
          'type': 'file.start',
          'transferId': 'malformed-transfer',
          'name': 'broken.txt',
          'size': 1,
        }),
      );
      harness.session.emit(
        const DeviceLinkMessageEvent(<String, Object?>{
          'type': 'file.chunk',
          'transferId': 'malformed-transfer',
          'index': 0,
          'data': 'not-valid-base64%',
        }),
      );
      harness.session.emit(
        const DeviceLinkMessageEvent(<String, Object?>{
          'type': 'settings.update',
          'vibrationEnabled': false,
        }),
      );
      await _waitUntil(
        () => !harness.controller.devices.single.vibrationEnabled,
      );

      expect(harness.controller.devices.single.vibrationEnabled, isFalse);
    });

    test(
      'malformed file field types never leave partial uploads behind',
      () async {
        final _Harness harness = await _connectedHarness(autoSend: false);
        addTearDown(harness.dispose);

        harness.session.emit(
          const DeviceLinkMessageEvent(<String, Object?>{
            'type': 'file.start',
            'transferId': 'invalid-name',
            'name': 42,
            'size': 1,
          }),
        );
        await _flushEvents();
        expect(harness.directory.listSync(), isEmpty);

        harness.session.emit(
          const DeviceLinkMessageEvent(<String, Object?>{
            'type': 'file.start',
            'transferId': 'invalid-chunk',
            'name': 'broken.txt',
            'size': 1,
          }),
        );
        await _waitUntil(
          () => harness.directory.listSync().whereType<File>().any(
            (File file) => file.path.endsWith('.part'),
          ),
        );
        harness.session.emit(
          const DeviceLinkMessageEvent(<String, Object?>{
            'type': 'file.chunk',
            'transferId': 'invalid-chunk',
            'index': 0,
            'data': 42,
          }),
        );
        await _waitUntil(
          () => harness.directory
              .listSync()
              .whereType<File>()
              .where((File file) => file.path.endsWith('.part'))
              .isEmpty,
        );

        harness.session.emit(
          const DeviceLinkMessageEvent(<String, Object?>{
            'type': 'file.start',
            'transferId': 'invalid-index',
            'name': 'broken-index.txt',
            'size': 1,
          }),
        );
        await _waitUntil(
          () => harness.directory.listSync().whereType<File>().any(
            (File file) => file.path.endsWith('.part'),
          ),
        );
        harness.session.emit(
          const DeviceLinkMessageEvent(<String, Object?>{
            'type': 'file.chunk',
            'transferId': 'invalid-index',
            'index': double.infinity,
            'data': 'WA==',
          }),
        );
        await _waitUntil(
          () => harness.directory
              .listSync()
              .whereType<File>()
              .where((File file) => file.path.endsWith('.part'))
              .isEmpty,
        );

        expect(harness.clipboardStore.list(limit: 50), isEmpty);
      },
    );

    test('disconnect keeps trust while delete revokes the device', () async {
      final _Harness harness = await _connectedHarness(autoSend: false);
      addTearDown(harness.dispose);

      expect(harness.controller.connectedDeviceCount, 1);
      await harness.controller.disconnect('phone-one');
      expect(harness.controller.connectedDeviceCount, 0);
      expect(harness.controller.devices.single.manuallyDisconnected, isTrue);
      expect(harness.session.closed, isTrue);

      await harness.controller.deleteDevice('phone-one');
      expect(harness.controller.devices, isEmpty);
      expect(harness.store.document!.devices, isEmpty);
    });
  });

  test(
    'a LAN computer pair persists credentials without attaching a relay',
    () async {
      final Directory directory = await Directory.systemTemp.createTemp(
        'dingdong-computer-peer-test-',
      );
      final _MemoryDeviceLinkStore store = _MemoryDeviceLinkStore();
      final _FakeDeviceLinkSession peerSession = _FakeDeviceLinkSession()
        ..allowControlPlaneSend = true;
      Uri? connectedRelay;
      final lan = LanComputerLink.loopbackTest();
      final DeviceLinkController controller = DeviceLinkController(
        store: store,
        clipboardStore: InMemoryClipboardStore(),
        transferDirectory: directory,
        pwaBaseUrl: Uri.parse('https://relay.example/app/'),
        relayBaseUrl: null,
        computerLink: lan,
        computerSessionFactory: (_) => peerSession,
        peerSessionFactory:
            ({required relayUrl, required room, required secret}) {
              connectedRelay = relayUrl;
              return peerSession;
            },
      );
      addTearDown(() async {
        await controller.shutdown();
        controller.dispose();
        await directory.delete(recursive: true);
      });

      await controller.start();
      final DevicePairingPayload payload = DevicePairingPayload(
        room: 'computer-room-abcdefghijkl',
        secret: _secret,
        hostId: 'desktop-host',
        hostName: 'Studio Mac',
        relayUrl: Uri.parse('https://paired-relay.example'),
      );
      await expectLater(
        controller.joinComputer(payload.encode()),
        throwsFormatException,
      );
      await lan.onPaired(
        LinkedDevice(
          id: payload.hostId,
          name: payload.hostName,
          kind: LinkedDeviceKind.computer,
          platform: 'macos',
          room: payload.room,
          secret: payload.secret,
          connectionSide: DeviceLinkConnectionSide.peer,
          transportPreference: DeviceLinkTransportPreference.localNetwork,
          autoSendClipboard: false,
          receiveAgentNotifications: false,
          vibrationEnabled: false,
          manuallyDisconnected: false,
          pairedAt: DateTime.now().toUtc(),
        ),
      );

      final LinkedDevice computer = controller.devices.single;
      expect(computer.kind, LinkedDeviceKind.computer);
      expect(computer.connectionSide, DeviceLinkConnectionSide.peer);
      expect(computer.autoSendClipboard, isFalse);
      expect(computer.receiveAgentNotifications, isFalse);
      expect(connectedRelay, isNull);
      expect(store.document!.devices.single.relayUrl, isNull);

      peerSession.emit(const DeviceLinkPeerPresenceEvent(true));
      await _flushEvents();

      expect(peerSession.sent, hasLength(1));
      expect(peerSession.sent.single['type'], 'hello');
      expect(peerSession.sent.single['agentNotificationsEnabled'], isFalse);
      expect(
        (peerSession.sent.single['device']! as Map<Object?, Object?>)['kind'],
        'computer',
      );

      await controller.setTransportPreference(
        computer.id,
        DeviceLinkTransportPreference.localNetwork,
      );
      expect(peerSession.sent, hasLength(1));
      expect(
        store.document!.devices.single.transportPreference,
        DeviceLinkTransportPreference.localNetwork,
      );
    },
  );

  test(
    'startup uses each persisted device relay without a global relay',
    () async {
      final Directory directory = await Directory.systemTemp.createTemp(
        'dingdong-persisted-relay-test-',
      );
      final Uri persistedRelay = Uri.parse('https://saved-relay.example');
      final LinkedDevice device = LinkedDevice(
        id: 'saved-computer',
        name: 'Saved computer',
        kind: LinkedDeviceKind.phone,
        platform: 'ios',
        room: 'saved-room-abcdefghijkl',
        secret: _secret,
        relayUrl: persistedRelay,
        autoSendClipboard: false,
        receiveAgentNotifications: false,
        vibrationEnabled: false,
        manuallyDisconnected: false,
        pairedAt: DateTime.utc(2026, 8, 8),
      );
      final _MemoryDeviceLinkStore store = _MemoryDeviceLinkStore(
        DeviceLinkDocument(
          localDevice: const LocalDeviceIdentity(
            id: 'desktop-one',
            name: 'Studio',
            platform: 'macos',
          ),
          devices: <LinkedDevice>[device],
        ),
      );
      Uri? attachedRelay;
      final _FakeDeviceLinkSession session = _FakeDeviceLinkSession();
      final DeviceLinkController controller = DeviceLinkController(
        store: store,
        clipboardStore: InMemoryClipboardStore(),
        transferDirectory: directory,
        pwaBaseUrl: null,
        relayBaseUrl: null,
        sessionFactory: ({required relayUrl, required room, required secret}) {
          attachedRelay = relayUrl;
          return session;
        },
      );
      addTearDown(() async {
        await controller.shutdown();
        controller.dispose();
        await directory.delete(recursive: true);
      });

      await controller.start();

      expect(attachedRelay, persistedRelay);
      expect(session.connectCalls, 1);
    },
  );

  test(
    'events from a replaced computer session cannot mutate the new pair',
    () async {
      final Directory directory = await Directory.systemTemp.createTemp(
        'dingdong-stale-session-test-',
      );
      final LinkedDevice existing = LinkedDevice(
        id: 'desktop-host',
        name: 'Old computer',
        kind: LinkedDeviceKind.computer,
        platform: 'macos',
        room: 'old-computer-room-abcde',
        secret: _secret,
        relayUrl: Uri.parse('https://old-relay.example'),
        connectionSide: DeviceLinkConnectionSide.peer,
        autoSendClipboard: false,
        receiveAgentNotifications: false,
        vibrationEnabled: false,
        manuallyDisconnected: false,
        pairedAt: DateTime.utc(2026, 8, 8),
      );
      final _MemoryDeviceLinkStore store = _MemoryDeviceLinkStore(
        DeviceLinkDocument(
          localDevice: const LocalDeviceIdentity(
            id: 'desktop-local',
            name: 'Local computer',
            platform: 'macos',
          ),
          devices: <LinkedDevice>[existing],
        ),
      );
      final lan = LanComputerLink.loopbackTest();
      final List<_FakeDeviceLinkSession> sessions = <_FakeDeviceLinkSession>[];
      final _MemoryClipboardGateway systemClipboard = _MemoryClipboardGateway();
      final InMemoryClipboardStore clipboardStore = InMemoryClipboardStore();
      final DeviceLinkController controller = DeviceLinkController(
        store: store,
        clipboardStore: clipboardStore,
        transferDirectory: directory,
        pwaBaseUrl: null,
        relayBaseUrl: null,
        computerLink: lan,
        computerSessionFactory: (_) {
          final _FakeDeviceLinkSession session = _FakeDeviceLinkSession(
            keepEventsOpenAfterClose: true,
          );
          sessions.add(session);
          return session;
        },
        systemClipboard: systemClipboard,
      );
      addTearDown(() async {
        await controller.shutdown();
        controller.dispose();
        for (final _FakeDeviceLinkSession session in sessions) {
          await session.disposeEvents();
        }
        await directory.delete(recursive: true);
      });

      await controller.start();
      final _FakeDeviceLinkSession oldSession = sessions.single;
      final DevicePairingPayload replacement = DevicePairingPayload(
        room: 'new-computer-room-abcde',
        secret: _secret,
        hostId: existing.id,
        hostName: 'New computer',
        relayUrl: Uri.parse('https://new-relay.example'),
      );
      await lan.onPaired(
        existing.copyWith(
          room: replacement.room,
          name: replacement.hostName,
          secret: replacement.secret,
          transportPreference: DeviceLinkTransportPreference.localNetwork,
        ),
      );
      final _FakeDeviceLinkSession newSession = sessions.last;

      oldSession.emit(
        const DeviceLinkStatusEvent(DeviceConnectionStatus.connected),
      );
      oldSession.emit(
        const DeviceLinkMessageEvent(<String, Object?>{
          'type': 'clipboard.create',
          'content': 'stale payload',
        }),
      );
      await _flushEvents();

      expect(oldSession.closed, isTrue);
      expect(newSession.closed, isFalse);
      expect(controller.devices.single.room, replacement.room);
      expect(
        controller.statusOf(existing.id),
        DeviceConnectionStatus.connecting,
      );
      expect(controller.connectedDeviceCount, 0);
      expect(clipboardStore.list(limit: 10), isEmpty);
      expect(systemClipboard.text, isNull);
    },
  );

  test(
    'concurrent device setting writes merge through one persistence tail',
    () async {
      final Directory directory = await Directory.systemTemp.createTemp(
        'dingdong-device-mutation-test-',
      );
      final LinkedDevice device = LinkedDevice(
        id: 'phone-one',
        name: 'Phone',
        kind: LinkedDeviceKind.phone,
        platform: 'ios-pwa',
        room: 'mutation-room-abcdefghij',
        secret: _secret,
        autoSendClipboard: false,
        receiveAgentNotifications: false,
        vibrationEnabled: true,
        manuallyDisconnected: false,
        pairedAt: DateTime.utc(2026, 8, 8),
      );
      final _BlockingDeviceLinkStore store = _BlockingDeviceLinkStore(
        DeviceLinkDocument(
          localDevice: const LocalDeviceIdentity(
            id: 'desktop-one',
            name: 'Studio',
            platform: 'macos',
          ),
          devices: <LinkedDevice>[device],
        ),
      );
      final DeviceLinkController controller = DeviceLinkController(
        store: store,
        clipboardStore: InMemoryClipboardStore(),
        transferDirectory: directory,
        pwaBaseUrl: null,
        relayBaseUrl: Uri.parse('https://relay.example'),
        sessionFactory: ({required relayUrl, required room, required secret}) =>
            _FakeDeviceLinkSession(),
      );
      addTearDown(() async {
        await controller.shutdown();
        controller.dispose();
        await directory.delete(recursive: true);
      });

      await controller.start();
      final Future<void> autoSend = controller.setAutoSendClipboard(
        device.id,
        true,
      );
      await store.firstSaveStarted.future;
      final Future<void> notifications = controller.setAgentNotifications(
        device.id,
        true,
      );
      store.releaseFirstSave.complete();
      await Future.wait(<Future<void>>[autoSend, notifications]);

      expect(store.document!.devices.single.autoSendClipboard, isTrue);
      expect(store.document!.devices.single.receiveAgentNotifications, isTrue);
    },
  );

  test(
    'manual computer share writes the exact text message protocol',
    () async {
      final _Harness harness = await _connectedHarness(
        autoSend: false,
        deviceKind: LinkedDeviceKind.computer,
      );
      addTearDown(harness.dispose);
      final ClipboardRecord record = _record('computer-share', '  保留空格  ');

      await harness.controller.shareRecord(record, 'phone-one');

      expect(harness.session.sent, hasLength(1));
      expect(harness.session.sent.single['type'], 'clipboard.create');
      expect(harness.session.sent.single['manual'], isTrue);
      expect(harness.session.sent.single['content'], '  保留空格  ');
    },
  );

  test(
    'computer file share fails visibly before recording authorization',
    () async {
      final ClipboardRecord missingFile = ClipboardRecord(
        id: 'missing-file',
        group: 'Files',
        title: 'Missing file',
        content: '/path/that/no-longer-exists.txt',
        tags: const <String>['clipboard', 'file', 'file-url'],
        pinned: false,
        enabled: true,
        activation: 'taskMatch',
        createdAt: DateTime.utc(2026, 8, 8),
        updatedAt: DateTime.utc(2026, 8, 8),
      );
      final _Harness harness = await _connectedHarness(
        autoSend: false,
        deviceKind: LinkedDeviceKind.computer,
        clipboardRecords: <ClipboardRecord>[missingFile],
      );
      addTearDown(harness.dispose);

      await expectLater(
        harness.controller.shareRecord(missingFile, 'phone-one'),
        throwsA(isA<DeviceLinkFileUnavailableException>()),
      );

      expect(harness.session.sent, isEmpty);
      expect(
        harness.store.document!.devices.single.sharedClipboardItemIds,
        isEmpty,
      );
    },
  );

  test(
    'computer file authorization is saved only after every frame sends',
    () async {
      final Directory sourceDirectory = await Directory.systemTemp.createTemp(
        'dingdong-file-share-source-',
      );
      final File source = File('${sourceDirectory.path}/sample.txt');
      await source.writeAsString('computer file payload');
      final ClipboardRecord fileRecord = ClipboardRecord(
        id: 'computer-file',
        group: 'Files',
        title: 'sample.txt',
        content: source.path,
        tags: const <String>['clipboard', 'file', 'file-url'],
        pinned: false,
        enabled: true,
        activation: 'taskMatch',
        createdAt: DateTime.utc(2026, 8, 8),
        updatedAt: DateTime.utc(2026, 8, 8),
      );
      final _Harness harness = await _connectedHarness(
        autoSend: false,
        deviceKind: LinkedDeviceKind.computer,
        clipboardRecords: <ClipboardRecord>[fileRecord],
      );
      addTearDown(() async {
        await harness.dispose();
        await sourceDirectory.delete(recursive: true);
      });
      harness.session.failOnMessageType = 'file.chunk';

      await expectLater(
        harness.controller.shareRecord(fileRecord, 'phone-one'),
        throwsStateError,
      );
      expect(
        harness.store.document!.devices.single.sharedClipboardItemIds,
        isEmpty,
      );

      harness.session
        ..failOnMessageType = null
        ..sent.clear();
      await harness.controller.shareRecord(fileRecord, 'phone-one');

      expect(
        harness.session.sent.map((Map<String, Object?> frame) => frame['type']),
        <Object?>['file.start', 'file.chunk', 'file.end'],
      );
      expect(
        harness.store.document!.devices.single.sharedClipboardItemIds,
        <String>[fileRecord.id],
      );
    },
  );

  test(
    'computer file transfer aborts when transport changes between chunks',
    () async {
      final Directory sourceDirectory = await Directory.systemTemp.createTemp(
        'dingdong-file-transport-change-test-',
      );
      final File source = File('${sourceDirectory.path}/sample.bin');
      await source.writeAsBytes(List<int>.filled(64 * 1024, 7));
      final ClipboardRecord fileRecord = ClipboardRecord(
        id: 'computer-file-transport-change',
        group: 'Files',
        title: 'sample.bin',
        content: source.path,
        tags: const <String>['clipboard', 'file', 'file-url'],
        pinned: false,
        enabled: true,
        activation: 'taskMatch',
        createdAt: DateTime.utc(2026, 8, 8),
        updatedAt: DateTime.utc(2026, 8, 8),
      );
      final _Harness harness = await _connectedHarness(
        autoSend: false,
        deviceKind: LinkedDeviceKind.computer,
        clipboardRecords: <ClipboardRecord>[fileRecord],
      );
      addTearDown(() async {
        await harness.dispose();
        await sourceDirectory.delete(recursive: true);
      });
      harness.session.onSend = (Map<String, Object?> message) {
        if (message['type'] == 'file.chunk') {
          harness.session.activeTransportValue =
              DeviceLinkActiveTransport.serviceRelay;
        }
      };

      await expectLater(
        harness.controller.shareRecord(fileRecord, 'phone-one'),
        throwsStateError,
      );
      expect(
        harness.session.sent.map((Map<String, Object?> frame) => frame['type']),
        <Object?>['file.start', 'file.chunk'],
      );
      expect(
        harness.store.document!.devices.single.sharedClipboardItemIds,
        isEmpty,
      );

      harness.session
        ..onSend = null
        ..sent.clear();
      await harness.controller.shareRecord(fileRecord, 'phone-one');

      expect(
        harness.session.sent.map((Map<String, Object?> frame) => frame['type']),
        <Object?>['file.start', 'file.chunk', 'file.chunk', 'file.end'],
      );
      expect(
        harness.store.document!.devices.single.sharedClipboardItemIds,
        <String>[fileRecord.id],
      );
    },
  );

  test(
    'computer content reaches the system clipboard without a sync loop',
    () async {
      final _MemoryClipboardGateway systemClipboard = _MemoryClipboardGateway();
      final _Harness harness = await _connectedHarness(
        autoSend: true,
        deviceKind: LinkedDeviceKind.computer,
        systemClipboard: systemClipboard,
      );
      addTearDown(harness.dispose);
      harness.session.sent.clear();

      harness.session.emit(
        const DeviceLinkMessageEvent(<String, Object?>{
          'type': 'clipboard.create',
          'content': '  从另一台电脑发送  ',
          'manual': true,
        }),
      );
      await _flushEvents();

      expect(systemClipboard.text, '  从另一台电脑发送  ');
      final ClipboardRecord received = harness.clipboardStore
          .list(limit: 10)
          .single;
      expect(received.tags, contains('device-origin:phone-one'));

      await harness.controller.handleLocalClipboard(received);
      expect(harness.session.sent, isEmpty);
    },
  );

  test('new QR pairing starts with an empty device clipboard list', () async {
    final Directory directory = await Directory.systemTemp.createTemp(
      'dingdong-pairing-test-',
    );
    final _MemoryDeviceLinkStore store = _MemoryDeviceLinkStore();
    final InMemoryClipboardStore clipboardStore = InMemoryClipboardStore(
      <ClipboardRecord>[_record('existing', '电脑主机列表内容')],
    );
    late _FakeDeviceLinkSession session;
    final DeviceLinkController controller = DeviceLinkController(
      store: store,
      clipboardStore: clipboardStore,
      transferDirectory: directory,
      pwaBaseUrl: Uri.parse('https://relay.example/app/'),
      relayBaseUrl: Uri.parse('https://relay.example'),
      sessionFactory: ({required relayUrl, required room, required secret}) {
        session = _FakeDeviceLinkSession();
        return session;
      },
    );
    addTearDown(() async {
      await controller.shutdown();
      controller.dispose();
      await directory.delete(recursive: true);
    });

    await controller.start();
    final PendingDevicePairing pairing = (await controller.beginPairing())!;
    expect(pairing.url.query, isEmpty);
    expect(pairing.url.fragment, startsWith('pair='));
    expect(session.connectCalls, 1);

    session.connectedValue = true;
    session.emit(
      const DeviceLinkMessageEvent(<String, Object?>{
        'type': 'hello',
        'device': <String, Object?>{
          'id': 'new-phone',
          'name': '测试手机',
          'kind': 'phone',
          'platform': 'ios-pwa',
        },
        'agentNotificationsEnabled': false,
        'vibrationEnabled': true,
      }),
    );
    await _flushEvents();

    expect(controller.pendingPairing, isNull);
    expect(controller.devices.single.name, '测试手机');
    expect(controller.devices.single.autoSendClipboard, isFalse);
    expect(controller.devices.single.receiveAgentNotifications, isFalse);
    expect(store.document!.devices.single.relayUrl, pairing.payload.relayUrl);
    expect(
      session.sent.map((Map<String, Object?> value) => value['type']),
      <Object?>['welcome', 'clipboard.snapshot'],
    );
    final Map<String, Object?> snapshot = session.sent.last;
    expect(snapshot['items'], isA<List<Object?>>());
    expect((snapshot['items']! as List<Object?>), isEmpty);
    expect(
      controller.devices.single.sharedClipboardItemIds,
      isEmpty,
      reason: 'Pairing must never authorize pre-connection host history.',
    );
  });

  test(
    'a fresh QR replaces the old room for the same phone identity',
    () async {
      final Directory directory = await Directory.systemTemp.createTemp(
        'dingdong-repairing-test-',
      );
      final LinkedDevice existing = LinkedDevice(
        id: 'same-phone',
        name: '旧手机名称',
        kind: LinkedDeviceKind.phone,
        platform: 'mobile-pwa',
        room: 'old-room-abcdefghijkl',
        secret: _secret,
        autoSendClipboard: false,
        receiveAgentNotifications: true,
        vibrationEnabled: true,
        manuallyDisconnected: false,
        pairedAt: DateTime.utc(2026, 8, 8),
      );
      final _MemoryDeviceLinkStore store = _MemoryDeviceLinkStore(
        DeviceLinkDocument(
          localDevice: const LocalDeviceIdentity(
            id: 'desktop-one',
            name: 'Studio',
            platform: 'macos',
          ),
          devices: <LinkedDevice>[existing],
        ),
      );
      final List<_FakeDeviceLinkSession> sessions = <_FakeDeviceLinkSession>[];
      final DeviceLinkController controller = DeviceLinkController(
        store: store,
        clipboardStore: InMemoryClipboardStore(),
        transferDirectory: directory,
        pwaBaseUrl: Uri.parse('https://relay.example/app/'),
        relayBaseUrl: Uri.parse('https://relay.example'),
        sessionFactory: ({required relayUrl, required room, required secret}) {
          final _FakeDeviceLinkSession session = _FakeDeviceLinkSession();
          sessions.add(session);
          return session;
        },
      );
      addTearDown(() async {
        await controller.shutdown();
        controller.dispose();
        await directory.delete(recursive: true);
      });

      await controller.start();
      final _FakeDeviceLinkSession oldSession = sessions.single;
      final PendingDevicePairing pairing = (await controller.beginPairing())!;
      final _FakeDeviceLinkSession newSession = sessions.last;
      newSession.connectedValue = true;
      newSession.emit(
        const DeviceLinkMessageEvent(<String, Object?>{
          'type': 'hello',
          'device': <String, Object?>{
            'id': 'same-phone',
            'name': '重新连接的手机',
            'kind': 'phone',
            'platform': 'mobile-pwa',
          },
        }),
      );
      await _flushEvents();

      expect(controller.pendingPairing, isNull);
      expect(controller.devices.single.room, pairing.payload.room);
      expect(controller.devices.single.secret, pairing.payload.secret);
      expect(controller.devices.single.name, '重新连接的手机');
      expect(oldSession.closed, isTrue);
    },
  );

  test(
    'reconnect restores only records previously sent to that device',
    () async {
      final ClipboardRecord shared = _record('shared', '已经发给手机');
      final ClipboardRecord unshared = _record('unshared', '从未发给手机');
      final _Harness harness = await _connectedHarness(
        autoSend: false,
        clipboardRecords: <ClipboardRecord>[shared, unshared],
        sharedClipboardItemIds: const <String>['shared'],
      );
      addTearDown(harness.dispose);

      harness.session.emit(
        const DeviceLinkMessageEvent(<String, Object?>{
          'type': 'hello',
          'device': <String, Object?>{
            'id': 'phone-one',
            'name': 'iPhone',
            'kind': 'phone',
            'platform': 'ios-pwa',
          },
        }),
      );
      await _flushEvents();

      expect(
        harness.session.sent.map((Map<String, Object?> value) => value['type']),
        <Object?>['welcome', 'clipboard.snapshot', 'clipboard.upsert'],
      );
      expect(harness.session.sent[1]['items'], isEmpty);
      final Map<Object?, Object?> item =
          harness.session.sent.last['item']! as Map<Object?, Object?>;
      expect(item['id'], 'shared');
      expect(harness.session.sent.last['snapshot'], isTrue);
    },
  );

  test('computer reconnect does not replay clipboard history', () async {
    final ClipboardRecord previouslyShared = _record(
      'computer-shared',
      '只在当时主动发送',
    );
    final _Harness harness = await _connectedHarness(
      autoSend: false,
      deviceKind: LinkedDeviceKind.computer,
      clipboardRecords: <ClipboardRecord>[previouslyShared],
      sharedClipboardItemIds: const <String>['computer-shared'],
    );
    addTearDown(harness.dispose);

    harness.session.emit(
      const DeviceLinkMessageEvent(<String, Object?>{
        'type': 'hello',
        'device': <String, Object?>{
          'id': 'phone-one',
          'name': 'Studio B',
          'kind': 'computer',
          'platform': 'macos',
        },
      }),
    );
    await _flushEvents();

    expect(
      harness.session.sent.map((Map<String, Object?> value) => value['type']),
      <Object?>['welcome'],
    );
  });

  test('reconnect snapshot skips an oversized legacy text item', () async {
    final ClipboardRecord oversized = _record(
      'oversized',
      List<String>.filled(deviceLinkMaximumTextBytes + 1, 'a').join(),
    );
    final ClipboardRecord safe = _record('safe', '仍可恢复的内容');
    final _Harness harness = await _connectedHarness(
      autoSend: false,
      clipboardRecords: <ClipboardRecord>[oversized, safe],
      sharedClipboardItemIds: const <String>['oversized', 'safe'],
    );
    addTearDown(harness.dispose);

    harness.session.emit(
      const DeviceLinkMessageEvent(<String, Object?>{
        'type': 'hello',
        'device': <String, Object?>{
          'id': 'phone-one',
          'name': 'iPhone',
          'kind': 'phone',
          'platform': 'ios-pwa',
        },
      }),
    );
    await _flushEvents();

    expect(
      harness.session.sent.map((Map<String, Object?> value) => value['type']),
      <Object?>['welcome', 'clipboard.snapshot', 'clipboard.upsert'],
    );
    expect(
      (harness.session.sent.last['item']! as Map<Object?, Object?>)['id'],
      'safe',
    );
  });

  test(
    'reconnect hello preserves the desktop route until settings explicitly change it',
    () async {
      final _Harness harness = await _connectedHarness(autoSend: false);
      addTearDown(harness.dispose);
      await harness.controller.setAgentNotifications('phone-one', false);

      harness.session.emit(
        const DeviceLinkMessageEvent(<String, Object?>{
          'type': 'hello',
          'device': <String, Object?>{
            'id': 'phone-one',
            'name': 'iPhone',
            'kind': 'phone',
            'platform': 'ios-pwa',
          },
          'agentNotificationsEnabled': true,
        }),
      );
      await _flushEvents();
      expect(
        harness.controller.devices.single.receiveAgentNotifications,
        isFalse,
      );

      harness.session.emit(
        const DeviceLinkMessageEvent(<String, Object?>{
          'type': 'settings.update',
          'agentNotificationsEnabled': true,
        }),
      );
      await _flushEvents();
      expect(
        harness.controller.devices.single.receiveAgentNotifications,
        isTrue,
      );
    },
  );

  test('reconnect reuses a superseded session handle', () async {
    final _Harness harness = await _connectedHarness(autoSend: false);
    addTearDown(harness.dispose);
    expect(harness.session.connectCalls, 1);

    harness.session.connectedValue = false;
    harness.session.emit(
      const DeviceLinkStatusEvent(DeviceConnectionStatus.disconnected),
    );
    await _flushEvents();
    await harness.controller.reconnect('phone-one');

    expect(harness.session.connectCalls, 2);
    expect(
      harness.store.document!.devices.single.manuallyDisconnected,
      isFalse,
    );
  });

  test(
    'agent state snapshots keep running tasks separate from unread history',
    () async {
      AgentActivity completed = AgentActivity(
        id: 'activity-1',
        source: 'Codex',
        message: '同步已完成',
        startedAt: DateTime.utc(2026, 8, 11, 8),
        completedAt: DateTime.utc(2026, 8, 11, 8, 10),
        unseen: true,
        notificationKind: AgentNotificationKind.attention,
      );
      final AgentTaskRun running = AgentTaskRun(
        id: 'run-2',
        source: 'Codex',
        task: '继续验证手机状态',
        startedAt: DateTime.utc(2026, 8, 11, 8, 11),
      );
      final _Harness harness = await _connectedHarness(
        autoSend: false,
        agentStateProvider: () => (
          activities: <AgentActivity>[completed],
          activeRuns: <AgentTaskRun>[running],
        ),
      );
      addTearDown(harness.dispose);

      await harness.controller.syncAgentState();

      final Map<String, Object?> first = harness.session.sent.single;
      expect(first['type'], 'agent.state');
      expect(
        (first['running'] as List<Object?>).single,
        containsPair('id', 'run-2'),
      );
      expect(
        (first['completed'] as List<Object?>).single,
        allOf(
          containsPair('id', 'activity-1'),
          containsPair('unseen', true),
          containsPair('notificationKind', 'attention'),
          containsPair('needsUserAttention', true),
          containsPair('startedAt', '2026-08-11T08:00:00.000Z'),
          containsPair('completedAt', '2026-08-11T08:10:00.000Z'),
        ),
      );

      completed = completed.seen();
      await harness.controller.syncAgentState();
      expect(
        ((harness.session.sent.last['completed'] as List<Object?>).single
            as Map<String, Object?>)['unseen'],
        isFalse,
      );
    },
  );

  test(
    'clipboard-only devices sync clipboard without exchanging Agent activity',
    () async {
      var clipboardOnly = true;
      var snapshots = 0;
      var acknowledgements = 0;
      final harness = await _connectedHarness(
        autoSend: true,
        clipboardOnly: () => clipboardOnly,
        agentStateProvider: () {
          snapshots++;
          return (activities: [], activeRuns: []);
        },
        onAgentSeen: (_) => acknowledgements++,
      );
      addTearDown(harness.dispose);
      await harness.controller.syncAgentState();
      await _sendTestAgentCompletion(harness);
      const seen = DeviceLinkMessageEvent({
        'type': 'agent.seen',
        'activityIds': ['activity-1'],
      });
      harness.session.emit(seen);
      await harness.controller.handleLocalClipboard(_record('local', 'copied'));
      await _flushEvents();
      expect(snapshots, 0);
      expect(acknowledgements, 0);
      expect(harness.session.sent.map((item) => item['type']), [
        'clipboard.upsert',
      ]);
      expect(
        harness.store.document!.devices.single.receiveAgentNotifications,
        isTrue,
      );
      clipboardOnly = false;
      await harness.controller.syncAgentState();
      harness.session.emit(seen);
      await _flushEvents();
      expect(snapshots, 1);
      expect(acknowledgements, 1);
    },
  );

  test('a linked phone can acknowledge exact Agent activity ids', () async {
    List<String>? acknowledgedIds;
    final _Harness harness = await _connectedHarness(
      autoSend: false,
      onAgentSeen: (List<String> ids) => acknowledgedIds = ids,
    );
    addTearDown(harness.dispose);

    harness.session.emit(
      const DeviceLinkMessageEvent(<String, Object?>{
        'type': 'agent.seen',
        'activityIds': <Object?>[
          ' activity-1 ',
          'activity-1',
          '',
          42,
          'activity-2',
        ],
      }),
    );
    await _flushEvents();

    expect(acknowledgedIds, <String>['activity-1', 'activity-2']);
  });

  test('agent state snapshots send one running item for one chat', () async {
    var id = 0;
    final ActivityController activityController = ActivityController(
      idGenerator: () => 'run-${++id}',
    );
    for (var round = 1; round <= 8; round += 1) {
      activityController.recordTaskStarted(
        source: 'Codex',
        task: '第 $round 轮对话',
        startedAt: DateTime.utc(2026, 8, 11, 9, round),
        workspacePath: '/workspace/dingdong',
      );
    }
    final _Harness harness = await _connectedHarness(
      autoSend: false,
      agentStateProvider: () => (
        activities: activityController.activities,
        activeRuns: activityController.activeRuns,
      ),
    );
    addTearDown(harness.dispose);

    await harness.controller.syncAgentState();

    final List<Object?> running =
        harness.session.sent.single['running']! as List<Object?>;
    expect(running, hasLength(1));
    expect(
      running.single,
      allOf(containsPair('id', 'run-8'), containsPair('task', '第 8 轮对话')),
    );
  });

  test(
    'maximum Agent snapshot stays inside the encrypted relay frame',
    () async {
      final String oversized = List<String>.filled(5000, '状态').join();
      final AgentConversationTarget target = AgentConversationTarget(
        client: AgentClient.codex,
        workspacePath: '/workspace/${List<String>.filled(600, 'x').join()}',
      );
      final List<AgentActivity> activities = List<AgentActivity>.generate(
        deviceLinkAgentHistoryLimit + 5,
        (int index) => AgentActivity(
          id: 'activity-$index',
          source: oversized,
          message: oversized,
          task: oversized,
          detail: oversized,
          startedAt: DateTime.utc(2026, 8, 11, 8),
          completedAt: DateTime.utc(2026, 8, 11, 9),
          unseen: true,
          conversationTarget: target,
        ),
      );
      final List<AgentTaskRun> runs = List<AgentTaskRun>.generate(
        deviceLinkAgentRunningLimit + 5,
        (int index) => AgentTaskRun(
          id: 'run-$index',
          source: oversized,
          task: oversized,
          startedAt: DateTime.utc(2026, 8, 11, 9),
          conversationTarget: target,
        ),
      );
      final _Harness harness = await _connectedHarness(
        autoSend: false,
        agentStateProvider: () => (activities: activities, activeRuns: runs),
      );
      addTearDown(harness.dispose);

      await harness.controller.syncAgentState();

      final Map<String, Object?> message = harness.session.sent.single;
      expect(
        message['running'],
        isA<List<Object?>>().having(
          (List<Object?> items) => items.length,
          'length',
          deviceLinkAgentRunningLimit,
        ),
      );
      expect(
        message['completed'],
        isA<List<Object?>>().having(
          (List<Object?> items) => items.length,
          'length',
          deviceLinkAgentHistoryLimit,
        ),
      );
      final String envelope = await SecureMessageCodec.fromBase64Url(
        _secret,
      ).seal(message);
      expect(
        () => encodeDeviceLinkRelayFrame(type: 'data', envelope: envelope),
        returnsNormally,
      );
    },
  );

  test(
    'agent Web Push is compact, encrypted, and carries its message id',
    () async {
      final HttpServer server = await HttpServer.bind(
        InternetAddress.loopbackIPv4,
        0,
      );
      final Completer<Map<String, Object?>> received =
          Completer<Map<String, Object?>>();
      String? method;
      String? path;
      String? authorization;
      ContentType? contentType;
      server.listen((HttpRequest request) async {
        method = request.method;
        path = request.uri.path;
        authorization = request.headers.value(HttpHeaders.authorizationHeader);
        contentType = request.headers.contentType;
        final String body = await utf8.decoder.bind(request).join();
        received.complete(Map<String, Object?>.from(jsonDecode(body) as Map));
        request.response
          ..statusCode = HttpStatus.ok
          ..headers.contentType = ContentType.json
          ..write('{"accepted":true,"pushStatus":201}');
        await request.response.close();
      });
      final _Harness harness = await _connectedHarness(
        autoSend: false,
        relayBaseUrl: Uri.parse('http://127.0.0.1:${server.port}'),
      );
      addTearDown(() async {
        await harness.dispose();
        await server.close(force: true);
      });
      final String fullDetail = List<String>.filled(
        1400,
        '"\\\n\t\u0001🚀详细结果',
      ).join();

      await harness.controller.sendAgentCompleted(
        DingRequest(
          message: List<String>.filled(500, '"\\\n🚀摘要').join(),
          detail: fullDetail,
          source: List<String>.filled(40, 'Codex"\\').join(),
          notificationKind: AgentNotificationKind.attention,
        ),
        activity: AgentActivity(
          id: 'activity-1',
          source: 'Codex',
          message: '完成摘要',
          startedAt: DateTime.utc(2026, 8, 8, 7, 59),
          completedAt: DateTime.utc(2026, 8, 8, 8),
          unseen: true,
          notificationKind: AgentNotificationKind.attention,
        ),
        notificationId: 'completion-1',
      );

      final Map<String, Object?> body = await received.future;
      final String envelope = body['envelope']! as String;
      final String messageId = body['messageId']! as String;
      final Map<String, Object?> pushMessage =
          await SecureMessageCodec.fromBase64Url(_secret).open(envelope);
      expect(utf8.encode(envelope).length, lessThanOrEqualTo(3500));
      expect(method, 'POST');
      expect(path, '/v1/push/abcdefghijklmnopqrstuvwx');
      expect(contentType?.mimeType, ContentType.json.mimeType);
      expect(authorization, startsWith('Bearer '));
      expect(pushMessage['id'], messageId);
      expect(pushMessage['activityId'], 'activity-1');
      expect(pushMessage['type'], 'agent.completed');
      expect(pushMessage['notificationKind'], 'attention');
      expect(pushMessage['needsUserAttention'], isTrue);
      expect(pushMessage['startedAt'], '2026-08-08T07:59:00.000Z');
      expect((pushMessage['detail']! as String).endsWith('…'), isTrue);
      expect(
        harness.session.sent.single['detail'],
        fullDetail,
        reason:
            'The connected phone still receives the complete realtime detail.',
      );
    },
  );

  test(
    'a kind the phone turned off stays in its list and skips Web Push',
    () async {
      final HttpServer server = await HttpServer.bind(
        InternetAddress.loopbackIPv4,
        0,
      );
      final List<Map<String, Object?>> pushes = <Map<String, Object?>>[];
      server.listen((HttpRequest request) async {
        pushes.add(
          Map<String, Object?>.from(
            jsonDecode(await utf8.decoder.bind(request).join()) as Map,
          ),
        );
        request.response
          ..statusCode = HttpStatus.ok
          ..headers.contentType = ContentType.json
          ..write('{"accepted":true}');
        await request.response.close();
      });
      final _Harness harness = await _connectedHarness(
        autoSend: false,
        relayBaseUrl: Uri.parse('http://127.0.0.1:${server.port}'),
      );
      addTearDown(() async {
        await harness.dispose();
        await server.close(force: true);
      });

      harness.session.emit(
        const DeviceLinkMessageEvent(<String, Object?>{
          'type': 'settings.update',
          'agentNotificationKinds': <Object?>['attention', 'unknown'],
        }),
      );
      await _waitUntil(
        () =>
            harness
                .store
                .document!
                .devices
                .single
                .agentNotificationKinds
                .length ==
            1,
      );
      expect(
        harness.store.document!.devices.single
            .toJson()['agentNotificationKinds'],
        <String>['attention'],
      );

      Future<void> remind(AgentNotificationKind kind, String id) =>
          harness.controller.sendAgentCompleted(
            DingRequest(message: '摘要', source: 'Codex', notificationKind: kind),
            activity: AgentActivity(
              id: 'activity-$id',
              source: 'Codex',
              message: '摘要',
              completedAt: DateTime.utc(2026, 8, 8, 8),
              unseen: true,
              notificationKind: kind,
            ),
            notificationId: id,
          );
      await remind(AgentNotificationKind.completion, 'done');
      await remind(AgentNotificationKind.attention, 'ask');

      final List<Map<String, Object?>> live = harness.session.sent
          .where((Map<String, Object?> m) => m['type'] == 'agent.completed')
          .toList();
      expect(live.map((Map<String, Object?> m) => m['id']), <String>[
        'done',
        'ask',
      ]);
      expect(live.first['silent'], isTrue);
      expect(live.last.containsKey('silent'), isFalse);
      expect(DateTime.tryParse(live.last['sentAt']! as String), isNotNull);
      expect(pushes, hasLength(1));
      expect(pushes.single['messageId'], 'ask');
      expect(pushes.single['ttlSeconds'], agentAttentionPushTtl.inSeconds);
      expect(pushes.single['topic'], 'activity-ask:attention');
    },
  );

  test(
    'clipboard-only mode clears running tasks but keeps phone reminders',
    () async {
      final _Harness harness = await _connectedHarness(
        autoSend: false,
        agentStateProvider: () => (
          activities: <AgentActivity>[
            AgentActivity(
              id: 'kept',
              source: 'Codex',
              message: '之前的提醒',
              completedAt: DateTime.utc(2026, 11, 28, 8),
              unseen: true,
            ),
          ],
          activeRuns: <AgentTaskRun>[],
        ),
      );
      addTearDown(harness.dispose);

      await harness.controller.clearAgentState();

      final Map<String, Object?> state = harness.session.sent.lastWhere(
        (Map<String, Object?> m) => m['type'] == 'agent.state',
      );
      expect(state['running'], isEmpty);
      expect(
        (state['completed']! as List).map((Object? e) => (e! as Map)['id']),
        <String>['kept'],
      );
    },
  );

  test('a silent reminder updates the phone list without Web Push', () async {
    final HttpServer server = await HttpServer.bind(
      InternetAddress.loopbackIPv4,
      0,
    );
    var pushRequests = 0;
    server.listen((HttpRequest request) async {
      pushRequests += 1;
      request.response.statusCode = HttpStatus.ok;
      await request.response.close();
    });
    final _Harness harness = await _connectedHarness(
      autoSend: false,
      relayBaseUrl: Uri.parse('http://127.0.0.1:${server.port}'),
    );
    addTearDown(() async {
      await harness.dispose();
      await server.close(force: true);
    });

    await harness.controller.sendAgentCompleted(
      const DingRequest(message: '完成摘要', source: 'Codex', alertPhone: false),
      activity: AgentActivity(
        id: 'activity-1',
        source: 'Codex',
        message: '完成摘要',
        completedAt: DateTime.utc(2026, 8, 8, 8),
        unseen: true,
      ),
      notificationId: 'completion-1',
    );

    expect(pushRequests, 0);
    expect(harness.session.sent.single['silent'], isTrue);
  });

  test(
    'agent Web Push uses the device relay before the global relay',
    () async {
      final HttpServer globalServer = await HttpServer.bind(
        InternetAddress.loopbackIPv4,
        0,
      );
      final HttpServer deviceServer = await HttpServer.bind(
        InternetAddress.loopbackIPv4,
        0,
      );
      final Completer<Map<String, Object?>> received =
          Completer<Map<String, Object?>>();
      var globalRequestCount = 0;
      globalServer.listen((HttpRequest request) async {
        globalRequestCount += 1;
        await utf8.decoder.bind(request).drain<void>();
        request.response
          ..statusCode = HttpStatus.ok
          ..headers.contentType = ContentType.json
          ..write('{"accepted":true}');
        await request.response.close();
      });
      deviceServer.listen((HttpRequest request) async {
        final String body = await utf8.decoder.bind(request).join();
        received.complete(Map<String, Object?>.from(jsonDecode(body) as Map));
        request.response
          ..statusCode = HttpStatus.ok
          ..headers.contentType = ContentType.json
          ..write('{"accepted":true}');
        await request.response.close();
      });
      final _Harness harness = await _connectedHarness(
        autoSend: false,
        relayBaseUrl: Uri.parse('http://127.0.0.1:${globalServer.port}'),
        deviceRelayUrl: Uri.parse('http://127.0.0.1:${deviceServer.port}'),
      );
      addTearDown(() async {
        await harness.dispose();
        await globalServer.close(force: true);
        await deviceServer.close(force: true);
      });

      await _sendTestAgentCompletion(harness);

      final Map<String, Object?> body = await received.future.timeout(
        const Duration(seconds: 3),
      );
      final Map<String, Object?> pushMessage =
          await SecureMessageCodec.fromBase64Url(
            _secret,
          ).open(body['envelope']! as String);
      expect(globalRequestCount, 0);
      expect(pushMessage['type'], 'agent.completed');
      expect(pushMessage['id'], body['messageId']);
    },
  );

  test(
    'agent Web Push works with a device relay when the global relay is empty',
    () async {
      final HttpServer deviceServer = await HttpServer.bind(
        InternetAddress.loopbackIPv4,
        0,
      );
      final Completer<Map<String, Object?>> received =
          Completer<Map<String, Object?>>();
      deviceServer.listen((HttpRequest request) async {
        final String body = await utf8.decoder.bind(request).join();
        received.complete(Map<String, Object?>.from(jsonDecode(body) as Map));
        request.response
          ..statusCode = HttpStatus.ok
          ..headers.contentType = ContentType.json
          ..write('{"accepted":true}');
        await request.response.close();
      });
      final _Harness harness = await _connectedHarness(
        autoSend: false,
        relayBaseUrl: null,
        useDefaultRelayBaseUrl: false,
        deviceRelayUrl: Uri.parse('http://127.0.0.1:${deviceServer.port}'),
      );
      addTearDown(() async {
        await harness.dispose();
        await deviceServer.close(force: true);
      });

      await _sendTestAgentCompletion(harness);

      final Map<String, Object?> body = await received.future.timeout(
        const Duration(seconds: 3),
      );
      final String envelope = body['envelope']! as String;
      final Map<String, Object?> pushMessage =
          await SecureMessageCodec.fromBase64Url(_secret).open(envelope);
      expect(pushMessage['type'], 'agent.completed');
      expect(pushMessage['id'], body['messageId']);
      expect(utf8.encode(envelope), isNotEmpty);
    },
  );
}

const String _secret = 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc';

Future<_Harness> _connectedHarness({
  required bool autoSend,
  LinkedDeviceKind deviceKind = LinkedDeviceKind.phone,
  List<ClipboardRecord> clipboardRecords = const <ClipboardRecord>[],
  List<String> sharedClipboardItemIds = const <String>[],
  Uri? relayBaseUrl,
  Uri? deviceRelayUrl,
  bool useDefaultRelayBaseUrl = true,
  bool Function()? clipboardOnly,
  AgentStateProvider? agentStateProvider,
  AgentSeenCallback? onAgentSeen,
  ClipboardGateway? systemClipboard,
}) async {
  final Directory directory = await Directory.systemTemp.createTemp(
    'dingdong-device-link-test-',
  );
  final LinkedDevice device = LinkedDevice(
    id: 'phone-one',
    name: 'iPhone',
    kind: deviceKind,
    platform: 'ios-pwa',
    room: 'abcdefghijklmnopqrstuvwx',
    secret: _secret,
    relayUrl: deviceRelayUrl,
    autoSendClipboard: autoSend,
    receiveAgentNotifications: deviceKind == LinkedDeviceKind.phone,
    vibrationEnabled: true,
    manuallyDisconnected: false,
    pairedAt: DateTime.utc(2026, 8, 8),
    sharedClipboardItemIds: sharedClipboardItemIds,
  );
  final _MemoryDeviceLinkStore store = _MemoryDeviceLinkStore(
    DeviceLinkDocument(
      localDevice: const LocalDeviceIdentity(
        id: 'desktop-one',
        name: 'Studio',
        platform: 'macos',
      ),
      devices: <LinkedDevice>[device],
    ),
  );
  final InMemoryClipboardStore clipboardStore = InMemoryClipboardStore(
    clipboardRecords,
  );
  final _FakeDeviceLinkSession session = _FakeDeviceLinkSession();
  final DeviceLinkController controller = DeviceLinkController(
    store: store,
    clipboardStore: clipboardStore,
    transferDirectory: directory,
    pwaBaseUrl: Uri.parse('https://relay.example/app/'),
    relayBaseUrl: useDefaultRelayBaseUrl
        ? relayBaseUrl ?? Uri.parse('https://relay.example')
        : relayBaseUrl,
    sessionFactory: ({required relayUrl, required room, required secret}) =>
        session,
    computerSessionFactory: (_) => session,
    clipboardOnly: clipboardOnly,
    agentStateProvider: agentStateProvider,
    onAgentSeen: onAgentSeen,
    systemClipboard: systemClipboard,
  );
  await controller.start();
  session.connectedValue = true;
  session.emit(const DeviceLinkStatusEvent(DeviceConnectionStatus.connected));
  await _flushEvents();
  return _Harness(
    controller: controller,
    session: session,
    store: store,
    clipboardStore: clipboardStore,
    directory: directory,
  );
}

Future<void> _sendTestAgentCompletion(_Harness harness) async {
  await harness.controller.sendAgentCompleted(
    DingRequest(
      message: '完成摘要',
      detail: '详细结果',
      source: 'Codex',
      notificationKind: AgentNotificationKind.attention,
    ),
    activity: AgentActivity(
      id: 'activity-1',
      source: 'Codex',
      message: '完成摘要',
      startedAt: DateTime.utc(2026, 8, 8, 7, 59),
      completedAt: DateTime.utc(2026, 8, 8, 8),
      unseen: true,
      notificationKind: AgentNotificationKind.attention,
    ),
    notificationId: 'completion-1',
  );
}

ClipboardRecord _record(String id, String content) {
  return ClipboardRecord(
    id: id,
    group: 'Clipboard',
    title: '测试内容',
    content: content,
    tags: const <String>['clipboard', 'text'],
    pinned: false,
    enabled: true,
    activation: 'taskMatch',
    createdAt: DateTime.utc(2026, 8, 8, 8),
    updatedAt: DateTime.utc(2026, 8, 8, 8),
  );
}

Future<void> _flushEvents() async {
  for (var index = 0; index < 5; index += 1) {
    await Future<void>.delayed(Duration.zero);
  }
}

Future<void> _waitUntil(bool Function() condition) async {
  // Real file I/O can exceed 500 ms on a contended CI runner. Wait for the
  // observed result before teardown closes the still-active fake session.
  final Stopwatch elapsed = Stopwatch()..start();
  while (!condition()) {
    if (elapsed.elapsed >= const Duration(seconds: 5)) {
      fail('Timed out waiting for the asynchronous device-link operation.');
    }
    await Future<void>.delayed(const Duration(milliseconds: 5));
  }
}

final class _Harness {
  const _Harness({
    required this.controller,
    required this.session,
    required this.store,
    required this.clipboardStore,
    required this.directory,
  });

  final DeviceLinkController controller;
  final _FakeDeviceLinkSession session;
  final _MemoryDeviceLinkStore store;
  final InMemoryClipboardStore clipboardStore;
  final Directory directory;

  Future<void> dispose() async {
    await controller.shutdown();
    controller.dispose();
    if (await directory.exists()) await directory.delete(recursive: true);
  }
}

final class _FakeDeviceLinkSession
    implements
        DeviceLinkSessionHandle,
        ConfigurableDeviceLinkSessionHandle,
        LanVerifiedDeviceLinkSessionHandle {
  _FakeDeviceLinkSession({this.keepEventsOpenAfterClose = false});
  @override
  Future<bool> verifyLocalNetwork() async =>
      activeTransportValue == DeviceLinkActiveTransport.localNetwork;

  final StreamController<DeviceLinkSessionEvent> _events =
      StreamController<DeviceLinkSessionEvent>.broadcast(sync: true);

  final bool keepEventsOpenAfterClose;
  final List<Map<String, Object?>> sent = <Map<String, Object?>>[];
  bool connectedValue = false;
  bool allowControlPlaneSend = false;
  bool closed = false;
  bool _eventsClosed = false;
  String? failOnMessageType;
  int connectCalls = 0;
  DeviceLinkTransportPreference transportPreferenceValue =
      DeviceLinkTransportPreference.automatic;
  DeviceLinkActiveTransport activeTransportValue =
      DeviceLinkActiveTransport.localNetwork;
  void Function(Map<String, Object?> message)? onSend;

  @override
  bool get connected => connectedValue;

  @override
  DeviceLinkTransportPreference get transportPreference =>
      transportPreferenceValue;

  @override
  set transportPreference(DeviceLinkTransportPreference value) {
    transportPreferenceValue = value;
  }

  @override
  DeviceLinkActiveTransport get activeTransport => activeTransportValue;

  @override
  Stream<DeviceLinkSessionEvent> get events => _events.stream;

  void emit(DeviceLinkSessionEvent event) => _events.add(event);

  @override
  Future<void> connect() async {
    connectCalls += 1;
  }

  @override
  Future<void> send(Map<String, Object?> message) async {
    final bool controlMessage = const <String>{
      'hello',
      'welcome',
      'settings.update',
      'request.rejected',
    }.contains(message['type']);
    if (!connectedValue && !(allowControlPlaneSend && controlMessage)) {
      throw StateError('offline');
    }
    if (message['type'] == failOnMessageType) {
      throw StateError('simulated send failure');
    }
    sent.add(message);
    onSend?.call(message);
  }

  @override
  void updateTransportPreference(DeviceLinkTransportPreference value) {
    transportPreferenceValue = value;
  }

  @override
  Future<void> close() async {
    if (closed) return;
    closed = true;
    connectedValue = false;
    if (!keepEventsOpenAfterClose) await disposeEvents();
  }

  Future<void> disposeEvents() async {
    if (_eventsClosed) return;
    _eventsClosed = true;
    await _events.close();
  }
}

final class _MemoryDeviceLinkStore implements DeviceLinkStore {
  _MemoryDeviceLinkStore([this.document]);

  DeviceLinkDocument? document;

  @override
  Future<DeviceLinkDocument?> load() async => document;

  @override
  Future<void> save(DeviceLinkDocument value) async {
    document = value;
  }
}

final class _BlockingDeviceLinkStore implements DeviceLinkStore {
  _BlockingDeviceLinkStore(this.document);

  DeviceLinkDocument? document;
  final Completer<void> firstSaveStarted = Completer<void>();
  final Completer<void> releaseFirstSave = Completer<void>();
  int _saveCount = 0;

  @override
  Future<DeviceLinkDocument?> load() async => document;

  @override
  Future<void> save(DeviceLinkDocument value) async {
    _saveCount += 1;
    if (_saveCount == 1) {
      firstSaveStarted.complete();
      await releaseFirstSave.future;
    }
    document = value;
  }
}

final class _MemoryClipboardGateway implements ClipboardGateway {
  String? text;
  List<String> files = const <String>[];

  @override
  Future<ClipboardSnapshot> read() async => ClipboardSnapshot(text: text);

  @override
  Future<void> writeFiles(List<String> paths) async {
    files = List<String>.of(paths);
  }

  @override
  Future<void> writeText(String value) async {
    text = value;
  }
}
