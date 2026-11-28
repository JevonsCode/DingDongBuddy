import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:cryptography/cryptography.dart';
import 'package:dingdong/app/app_localizations.dart';
import 'package:dingdong/core/models/clipboard_record.dart';
import 'package:dingdong/core/platform/clipboard_gateway.dart';
import 'package:dingdong/features/activity/domain/agent_activity.dart';
import 'package:dingdong/features/activity/domain/agent_notification_kind.dart';
import 'package:dingdong/features/activity/domain/agent_task_run.dart';
import 'package:dingdong/features/agent_api/data/ding_request.dart';
import 'package:dingdong/features/clipboard/data/clipboard_repository.dart';
import 'package:dingdong/features/clipboard/domain/clipboard_classifier.dart';
import 'package:dingdong/features/clipboard/domain/clipboard_device_source.dart';
import 'package:dingdong/features/clipboard/domain/clipboard_share_gateway.dart';
import 'package:dingdong/features/device_link/data/device_link_session.dart';
import 'package:dingdong/features/device_link/data/device_link_store.dart';
import 'package:dingdong/features/device_link/data/file_transfer_history.dart';
import 'package:dingdong/features/device_link/data/lan_computer_link.dart';
import 'package:dingdong/features/device_link/data/resumable_file_transfer.dart';
import 'package:dingdong/features/device_link/data/secure_message_codec.dart';
import 'package:dingdong/features/device_link/domain/device_link_management.dart';
import 'package:dingdong/features/device_link/domain/device_link_models.dart';
import 'package:dingdong/features/device_link/domain/file_transfer.dart';
import 'package:dingdong/features/device_link/domain/lan_computer_management.dart';
import 'package:dingdong/features/library/domain/library_share_gateway.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart' show Locale;
import 'package:path/path.dart' as path;

// Protocol, transfer, Agent, and persistence concerns are private parts of the
// controller library; the public DeviceLinkController API remains centralized.
part 'device_link_agent_sync.dart';
part 'device_link_file_transfer.dart';
part 'device_link_persistence.dart';
part 'device_link_resumable_transfer.dart';
part 'device_link_session_protocol.dart';
part 'device_link_support.dart';

const int deviceLinkMaximumFileBytes = 25 * 1024 * 1024;
const int deviceLinkMaximumTextBytes = 128 * 1024;
const int deviceLinkAgentRunningLimit = 25;
const int deviceLinkAgentHistoryLimit = 40;
const int deviceLinkMaximumConcurrentFileUploads = 3;
const int _fileChunkBytes = 32 * 1024;
const Duration _incomingFileUploadIdleTimeout = Duration(minutes: 5);

typedef AgentStateProvider =
    ({List<AgentActivity> activities, List<AgentTaskRun> activeRuns})
    Function();
typedef AgentSeenCallback = void Function(List<String> activityIds);

/// Which reminder kinds this computer currently pushes to phones, so a phone
/// can show "the computer does not send this kind" next to its own switch.
typedef AgentDeliveryProvider =
    ({bool completion, bool attention, bool clipboardOnly}) Function();

final class DeviceLinkTextTooLargeException implements Exception {
  const DeviceLinkTextTooLargeException({
    required this.actualBytes,
    this.maximumBytes = deviceLinkMaximumTextBytes,
  });

  final int actualBytes;
  final int maximumBytes;

  @override
  String toString() =>
      'DeviceLinkTextTooLargeException: text is $actualBytes bytes; maximum '
      'is $maximumBytes bytes.';
}

final class DeviceLinkFileUnavailableException implements Exception {
  const DeviceLinkFileUnavailableException();

  @override
  String toString() =>
      'DeviceLinkFileUnavailableException: the local file is unavailable.';
}

final class DeviceLinkFileTooLargeException implements Exception {
  const DeviceLinkFileTooLargeException({
    required this.actualBytes,
    this.maximumBytes = deviceLinkMaximumFileBytes,
  });

  final int actualBytes;
  final int maximumBytes;

  @override
  String toString() =>
      'DeviceLinkFileTooLargeException: file is $actualBytes bytes; maximum '
      'is $maximumBytes bytes.';
}

final class DeviceLinkController extends ChangeNotifier
    implements
        DeviceLinkManagement,
        FileTransferManagement,
        LanComputerManagement {
  factory DeviceLinkController({
    required DeviceLinkStore store,
    required ClipboardStore clipboardStore,
    required Directory transferDirectory,
    required Uri? pwaBaseUrl,
    required Uri? relayBaseUrl,
    DeviceLinkSessionFactory sessionFactory = createDeviceLinkSession,
    DeviceLinkSessionFactory peerSessionFactory = createPeerDeviceLinkSession,
    LanComputerLink? computerLink,
    @visibleForTesting
    DeviceLinkSessionHandle Function(LinkedDevice)? computerSessionFactory,
    ClipboardGateway? systemClipboard,
    VoidCallback? onClipboardReceived,
    Future<void> Function(String id, String sender, File file)?
    onLibraryBundleReceived,
    bool Function()? clipboardOnly,
    AgentStateProvider? agentStateProvider,
    AgentSeenCallback? onAgentSeen,
    AgentDeliveryProvider? agentDelivery,
    DingDongLocalizations Function()? localizations,
  }) => DeviceLinkController._(
    store: store,
    clipboardStore: clipboardStore,
    transferDirectory: transferDirectory,
    pwaBaseUrl: pwaBaseUrl,
    relayBaseUrl: relayBaseUrl,
    sessionFactory: sessionFactory,
    peerSessionFactory: peerSessionFactory,
    computerLink: computerLink,
    computerSessionFactory: computerSessionFactory,
    systemClipboard: systemClipboard,
    onClipboardReceived: onClipboardReceived,
    onLibraryBundleReceived: onLibraryBundleReceived,
    clipboardOnly: clipboardOnly,
    agentStateProvider: agentStateProvider,
    onAgentSeen: onAgentSeen,
    agentDelivery: agentDelivery,
    localizations: localizations,
  );

  DeviceLinkController._({
    required this._store,
    required this._clipboardStore,
    required this._transferDirectory,
    required this._pwaBaseUrl,
    required this._relayBaseUrl,
    required this._sessionFactory,
    required this._peerSessionFactory,
    LanComputerLink? computerLink,
    this._computerSessionFactory,
    this._systemClipboard,
    this.onClipboardReceived,
    this.onLibraryBundleReceived,
    this._clipboardOnly,
    this._agentStateProvider,
    this._onAgentSeen,
    this._agentDelivery,
    DingDongLocalizations Function()? localizations,
  }) : _computerLink =
           computerLink ?? LanComputerLink(discoveryBaseUrl: _relayBaseUrl),
       _localizations =
           localizations ??
           (() => lookupDingDongLocalizations(const Locale('en')));

  final DeviceLinkStore _store;
  final ClipboardStore _clipboardStore;
  final Directory _transferDirectory;
  final Uri? _pwaBaseUrl;
  final Uri? _relayBaseUrl;
  final DeviceLinkSessionFactory _sessionFactory;
  final DeviceLinkSessionFactory _peerSessionFactory;
  final LanComputerLink _computerLink;
  final DeviceLinkSessionHandle Function(LinkedDevice)? _computerSessionFactory;
  final ClipboardGateway? _systemClipboard;
  final VoidCallback? onClipboardReceived;
  final Future<void> Function(String id, String sender, File file)?
  onLibraryBundleReceived;
  final bool Function()? _clipboardOnly;
  @override
  bool get clipboardOnly => _clipboardOnly?.call() == true;
  final AgentStateProvider? _agentStateProvider;
  final AgentDeliveryProvider? _agentDelivery;

  /// The `agentDelivery` block of `welcome` for phones.
  Map<String, Object?> agentDelivery() {
    final delivery = _agentDelivery?.call();
    final bool silenced = clipboardOnly || delivery?.clipboardOnly == true;
    return <String, Object?>{
      'completion': !silenced && (delivery?.completion ?? true),
      'attention': !silenced && (delivery?.attention ?? true),
      if (silenced) 'clipboardOnly': true,
    };
  }

  final AgentSeenCallback? _onAgentSeen;
  final DingDongLocalizations Function() _localizations;
  final Map<String, _ManagedDeviceSession> _sessionsByRoom =
      <String, _ManagedDeviceSession>{};
  final Map<String, DeviceConnectionStatus> _statuses =
      <String, DeviceConnectionStatus>{};
  final Map<String, DeviceLinkActiveTransport> _transports =
      <String, DeviceLinkActiveTransport>{};
  final Map<String, _IncomingFileUpload> _incomingFiles =
      <String, _IncomingFileUpload>{};

  late LocalDeviceIdentity _localDevice;
  String _computerName = '';
  List<LinkedDevice> _devices = const <LinkedDevice>[];
  PendingDevicePairing? _pendingPairing;
  DeviceConnectionStatus _pairingStatus = DeviceConnectionStatus.disconnected;
  ClipboardRecord? _pendingShare;
  int _shareRequestRevision = 0;
  bool _started = false;
  bool _disposed = false;
  Timer? _fileMaintenance;
  Timer? _fileProgressNotification;
  late final ResumableFileTransfers _resumableFiles = ResumableFileTransfers(
    directory: _transferDirectory,
    send: (peer, message) => _sessionForDevice(peer).handle.send(message),
    isLan: _verifiedLan,
    onChange: _notifyFileProgress,
    onReceived: _receiveResumableFile,
    acceptItem: (id) => id != libraryBundleTransferItemId || !clipboardOnly,
  );
  late final FileTransferHistory _fileHistory = FileTransferHistory(
    File(path.join(_transferDirectory.path, '.history', 'transfers.json')),
  );

  void _rememberFileTransfer(FileTransfer transfer) {
    final name =
        _devices
            .where((device) => device.id == transfer.deviceId)
            .firstOrNull
            ?.name ??
        transfer.deviceId;
    _fileHistory.remember(transfer, name);
  }

  @override
  List<FileTransfer> get fileTransfers {
    final current = _resumableFiles.transfers
        .where((view) => !view.terminal)
        .toList();
    final keys = current.map(FileTransferHistory.key).toSet();
    return List.unmodifiable([
      ...current,
      ..._fileHistory.records.where(
        (record) => !keys.contains(FileTransferHistory.key(record)),
      ),
    ]);
  }

  @override
  Future<void> controlFileTransfer(String id, String deviceId, String action) =>
      _resumableFiles.control(deviceId, id, action);

  void _notifyFileProgress() {
    for (final transfer in _resumableFiles.transfers) {
      _rememberFileTransfer(transfer);
    }
    if (_disposed || _fileProgressNotification != null) return;
    _fileProgressNotification = Timer(const Duration(milliseconds: 120), () {
      _fileProgressNotification = null;
      _notifyIfActive();
    });
  }

  Future<void> _agentSyncTail = Future<void>.value();
  Future<void> _deviceMutationTail = Future<void>.value();

  @override
  LocalDeviceIdentity get localDevice => _localDevice;
  @override
  List<LinkedDevice> get devices => List<LinkedDevice>.unmodifiable(_devices);
  int get connectedDeviceCount =>
      _devices.where((LinkedDevice device) => isConnected(device.id)).length;

  @override
  PendingDevicePairing? get pendingPairing => _pendingPairing;
  @override
  DeviceConnectionStatus get pairingStatus => _pairingStatus;
  ClipboardRecord? get pendingShare => _pendingShare;
  int get shareRequestRevision => _shareRequestRevision;
  @override
  bool get canPair => _pwaBaseUrl != null && _relayBaseUrl != null;

  @override
  DeviceConnectionStatus statusOf(String deviceId) =>
      _statuses[deviceId] ?? DeviceConnectionStatus.disconnected;

  @override
  DeviceLinkActiveTransport transportOf(String deviceId) =>
      _transports[deviceId] ?? DeviceLinkActiveTransport.none;

  @override
  bool isConnected(String deviceId) =>
      statusOf(deviceId) == DeviceConnectionStatus.connected;

  List<LibraryShareTarget> get libraryShareTargets => [
    for (final device in _devices)
      if (_canShareLibraryWith(device))
        (
          id: device.id,
          name: device.remark.isEmpty ? device.name : device.remark,
        ),
  ];

  bool _canShareLibraryWith(LinkedDevice device) {
    final session = _sessionsByRoom[device.room];
    return !clipboardOnly &&
        device.kind == LinkedDeviceKind.computer &&
        isConnected(device.id) &&
        session != null &&
        session.fileProtocol >= 2 &&
        session.libraryBundleSupport;
  }

  Future<String> sendLibraryBundle(String deviceId, String contents) async {
    if (!_canShareLibraryWith(_device(deviceId))) {
      throw StateError('Resource sharing requires a compatible computer.');
    }
    final bytes = utf8.encode(contents);
    if (bytes.length > relayFileLimit) return 'bundle_too_large';

    final staging = await Directory.systemTemp.createTemp(
      'dingdong-resources-',
    );
    Future<void> removeStaging() async {
      try {
        await staging.delete(recursive: true);
      } on FileSystemException catch (error) {
        debugPrint(
          'DingDong could not remove temporary resource bundle: $error',
        );
      }
    }

    try {
      final file = File(path.join(staging.path, libraryBundleTransferName));
      await file.writeAsBytes(bytes, flush: true);
      final transfer = await _resumableFiles.sendFile(
        deviceId,
        file,
        name: libraryBundleTransferName,
        itemId: libraryBundleTransferItemId,
        onFinished: removeStaging,
      );
      return transfer.status;
    } on Object {
      await removeStaging();
      rethrow;
    }
  }

  Future<void> start() async {
    if (_started) return;
    _started = true;
    final DeviceLinkDocument? document = await _store.load();
    _localDevice = document?.localDevice ?? _newLocalIdentity(_localizations());
    _computerName = document?.computerName ?? '';
    _devices = List<LinkedDevice>.unmodifiable(
      (document?.devices ?? const <LinkedDevice>[]).map(
        (device) => device.kind == LinkedDeviceKind.computer
            ? device.copyWith(
                transportPreference: DeviceLinkTransportPreference.localNetwork,
              )
            : device,
      ),
    );
    await _fileHistory.load();
    _computerLink.identity = _computerIdentity;
    _computerLink.onPaired = _saveComputerPair;
    _computerLink.addListener(_notifyIfActive);
    if (document == null) await _persist();
    _fileMaintenance = Timer.periodic(const Duration(seconds: 2), (_) {
      for (final managed in _sessionsByRoom.values.toList()) {
        if (managed.fileProtocol >= 2 && managed.handle.connected) {
          unawaited(_announceFileCapabilities(managed));
          if (managed.deviceId != null) {
            _resumableFiles.retryWaiting(managed.deviceId!);
          }
        }
      }
    });
    for (final LinkedDevice device in _devices) {
      _statuses[device.id] = DeviceConnectionStatus.disconnected;
      _transports[device.id] = DeviceLinkActiveTransport.none;
      if (!device.manuallyDisconnected &&
          (device.kind == LinkedDeviceKind.computer ||
              (device.relayUrl ?? _relayBaseUrl) != null)) {
        _attachDeviceSession(device);
      }
    }
    notifyListeners();
  }

  @override
  String get localComputerName =>
      _computerName.isEmpty ? _localDevice.name : _computerName;

  LocalDeviceIdentity get _computerIdentity => LocalDeviceIdentity(
    id: _localDevice.id,
    name: localComputerName,
    platform: _localDevice.platform,
  );

  @override
  Future<void> setLocalComputerName(String value) async {
    final name = _validateComputerLabel(value);
    await _serializeDeviceMutation(() async {
      if (_computerName == name) return;
      await _persist(computerName: name);
      _computerName = name;
      _computerLink.identity = _computerIdentity;
      _notifyIfActive();
    });
  }

  @override
  Future<void> setComputerRemark(String deviceId, String value) async {
    final remark = _validateComputerLabel(value);
    await _serializeDeviceMutation(() async {
      final device = _device(deviceId);
      if (device.kind != LinkedDeviceKind.computer) {
        throw const FormatException('A computer is required.');
      }
      if (device.remark == remark) return;
      final devices = List<LinkedDevice>.unmodifiable(
        _devices.map(
          (item) => item.id == deviceId ? item.copyWith(remark: remark) : item,
        ),
      );
      await _persist(devices: devices);
      _devices = devices;
      _notifyIfActive();
    });
  }

  @override
  List<String> get localComputerAddresses => _computerLink.localAddresses;
  @override
  String? computerAddressOf(String deviceId) =>
      _computerLink.connectedAddressOf(deviceId) ??
      _device(deviceId).lanAddress;

  @override
  Future<void> setComputerAddress(String deviceId, String value) async {
    final paired = _device(deviceId);
    if (paired.kind != LinkedDeviceKind.computer) {
      throw const FormatException('Computer address required');
    }
    final address = await _computerLink.validateLocalAddress(
      value,
      allowRouted: paired.lanRouted,
    );
    await _updateDevice(
      deviceId,
      (device) =>
          device.copyWith(lanAddress: address, manuallyDisconnected: false),
    );
    final device = _device(deviceId);
    await _removeSession(device.room);
    if (_disposed) return;
    _statuses[deviceId] = DeviceConnectionStatus.disconnected;
    _attachDeviceSession(device);
    _notifyIfActive();
  }

  @override
  List<NearbyComputer> get nearbyComputers => _computerLink.nearby;
  @override
  String? get computerPairingCode => _computerLink.pairingCode;
  @override
  bool get codeLookupAvailable => _computerLink.codeLookupAvailable;
  @override
  String? get computerDiscoveryError => _computerLink.error;
  @override
  Future<void> refreshComputers() => _computerLink.refresh();

  @override
  Future<void> discoverComputerAddress(String address) =>
      _computerLink.discoverAddress(address);
  @override
  Future<void> beginComputerPairing() => _computerLink.beginPairing();
  @override
  Future<void> cancelComputerPairing() async => _computerLink.cancelPairing();
  @override
  Future<void> joinNearbyComputer(String deviceId, String code) =>
      _computerLink.join(deviceId, code);

  Future<void> _saveComputerPair(LinkedDevice device) async {
    if (_disposed) throw StateError('Controller closed');
    for (final previous in _devices.where((d) => d.id == device.id)) {
      await _removeSession(previous.room);
    }
    await _upsertDevice(
      device.id,
      (current) => device.copyWith(
        remark: current?.remark,
        autoSendClipboard: current?.autoSendClipboard ?? false,
        sharedClipboardItemIds: current?.sharedClipboardItemIds ?? const [],
      ),
    );
    if (_disposed) return;
    _statuses[device.id] = DeviceConnectionStatus.connecting;
    _attachDeviceSession(_device(device.id));
    _notifyIfActive();
  }

  @override
  Future<PendingDevicePairing?> beginPairing() async {
    if (!canPair) return null;
    await cancelPairing();
    final DevicePairingPayload payload = DevicePairingPayload(
      room: _randomToken(18),
      secret: _randomToken(32),
      hostId: _localDevice.id,
      hostName: _localDevice.name,
      relayUrl: _relayBaseUrl!,
    );
    _pendingPairing = PendingDevicePairing(
      payload: payload,
      url: _pwaBaseUrl!.replace(fragment: 'pair=${payload.encode()}'),
      createdAt: DateTime.now().toUtc(),
    );
    _pairingStatus = DeviceConnectionStatus.connecting;
    _attachSession(payload.room);
    notifyListeners();
    return _pendingPairing;
  }

  @override
  Future<void> cancelPairing() async {
    final PendingDevicePairing? pairing = _pendingPairing;
    _pendingPairing = null;
    _pairingStatus = DeviceConnectionStatus.disconnected;
    if (pairing != null) {
      await _removeSession(pairing.payload.room);
    }
    if (!_disposed) notifyListeners();
  }

  @override
  Future<void> joinComputer(String code) async {
    if (!RegExp(r'^\d{6}$').hasMatch(code)) {
      throw const FormatException('Enter the six-digit LAN pairing code.');
    }
    await _computerLink.joinByCode(code);
  }

  void requestShare(ClipboardRecord record) {
    _pendingShare = record;
    _shareRequestRevision += 1;
    notifyListeners();
  }

  void clearPendingShare() {
    if (_pendingShare == null) return;
    _pendingShare = null;
    notifyListeners();
  }

  Future<void> shareRecord(ClipboardRecord record, String deviceId) async {
    await _sendClipboardRecord(record, deviceId, manual: true);
  }

  Future<void> handleLocalClipboard(ClipboardRecord record) async {
    if (record.sensitive ||
        record.tags.any((tag) => tag.startsWith(clipboardDeviceOriginPrefix))) {
      return;
    }
    final List<Future<void>> sends = <Future<void>>[];
    for (final LinkedDevice device in _devices) {
      if (!device.autoSendClipboard || !isConnected(device.id)) continue;
      if (record.updatedAt.isBefore(device.pairedAt)) continue;
      sends.add(
        _sendClipboardRecord(record, device.id, manual: false).catchError((_) {
          // A disconnect between capture and send will update through the
          // session state; the local clipboard capture remains successful.
        }),
      );
    }
    await Future.wait(sends);
  }

  Future<void> sendAgentCompleted(
    DingRequest request, {
    required AgentActivity activity,
    required String notificationId,
  }) async {
    final bool needsUserAttention =
        request.notificationKind == AgentNotificationKind.attention;
    for (final LinkedDevice device in _devices) {
      if (clipboardOnly) return;
      if (device.kind == LinkedDeviceKind.computer) continue;
      // A kind the phone turned off still updates its list, silently.
      final bool kindWanted = device.agentNotificationKinds.contains(
        request.notificationKind,
      );
      final bool alert = request.alertPhone && kindWanted;
      final Map<String, Object?> message = <String, Object?>{
        'type': 'agent.completed',
        'id': notificationId,
        'activityId': activity.id,
        'title': needsUserAttention
            ? _localizations().agentNeedsYourAttention
            : _localizations().agentCompleted,
        'source': activity.source,
        'summary': activity.message,
        'detail': request.detail ?? activity.detail ?? activity.message,
        'notificationKind': request.notificationKind.apiValue,
        'needsUserAttention': needsUserAttention,
        'unseen': activity.unseen,
        if (activity.task != null) 'task': activity.task,
        if (activity.startedAt != null)
          'startedAt': activity.startedAt!.toUtc().toIso8601String(),
        'completedAt': activity.completedAt.toUtc().toIso8601String(),
        // When this computer handed the reminder to the connection. Phones
        // compare it with their own receive time to report delivery delay.
        'sentAt': DateTime.now().toUtc().toIso8601String(),
        'vibrate': device.vibrationEnabled,
        // The user's reminder colors, so phone cards match the desktop.
        'reminderColors': agentReminderColorHexes(activity),
        // The phone keeps its list current but raises no system notification.
        if (!alert) 'silent': true,
        if (activity.conversationTarget?.workspacePath != null)
          'workspacePath': activity.conversationTarget!.workspacePath,
        if (activity.conversationTarget?.conversationId != null)
          'conversationId': activity.conversationTarget!.conversationId,
      };
      if (isConnected(device.id)) {
        try {
          await _sessionForDevice(
            device.id,
          ).handle.send(message).timeout(const Duration(seconds: 10));
        } on Object {
          // The encrypted Web Push below is the background fallback.
        }
      }
      if (clipboardOnly) return;
      if (!device.receiveAgentNotifications || !alert) continue;
      try {
        await _sendPushWithRetry(device, message);
      } on Object catch (error, stackTrace) {
        debugPrint('DingDong Web Push failed for ${device.id}: $error');
        debugPrintStack(stackTrace: stackTrace);
        // The desktop notification remains durable locally if Web Push is not
        // configured yet or the phone revoked its subscription.
      }
    }
  }

  /// Tells connected phones that no Agent task is running while only the
  /// clipboard is shared. Their reminder history stays as it is: removing
  /// reminders is left to the user.
  Future<void> clearAgentState() {
    final Future<void> next = _agentSyncTail.then((_) async {
      final AgentStateProvider? provider = _agentStateProvider;
      final List<AgentActivity> history = provider == null
          ? const <AgentActivity>[]
          : provider().activities;
      for (final LinkedDevice device in _devices) {
        if (device.kind == LinkedDeviceKind.computer) continue;
        if (!isConnected(device.id)) continue;
        try {
          await _sessionForDevice(device.id).handle.send(<String, Object?>{
            'type': 'agent.state',
            'generatedAt': DateTime.now().toUtc().toIso8601String(),
            'running': const <Object?>[],
            'completed': history
                .take(deviceLinkAgentHistoryLimit)
                .map(_agentActivityPayload)
                .toList(growable: false),
            'agentDelivery': agentDelivery(),
          });
        } on Object {
          // A phone that reconnects later keeps its own saved list.
        }
      }
    });
    _agentSyncTail = next.catchError((Object _) {});
    return next;
  }

  /// Broadcasts the authoritative in-app Agent state immediately. This does
  /// not alter or retract any system notification already shown by the phone.
  Future<void> syncAgentState() {
    if (clipboardOnly || _agentStateProvider == null) {
      return Future<void>.value();
    }
    final Future<void> next = _agentSyncTail.then(
      (_) => _broadcastAgentState(),
    );
    _agentSyncTail = next;
    return next;
  }

  @override
  Future<void> setAutoSendClipboard(String deviceId, bool value) async {
    await _updateDevice(
      deviceId,
      (LinkedDevice device) => device.copyWith(autoSendClipboard: value),
    );
  }

  @override
  Future<void> setAgentNotifications(String deviceId, bool value) async {
    if (clipboardOnly) return;
    await _updateDevice(
      deviceId,
      (LinkedDevice device) =>
          device.copyWith(receiveAgentNotifications: value),
    );
  }

  @override
  Future<void> setTransportPreference(
    String deviceId,
    DeviceLinkTransportPreference value,
  ) async {
    final LinkedDevice device = _device(deviceId);
    if (device.kind == LinkedDeviceKind.computer) {
      value = DeviceLinkTransportPreference.localNetwork;
    }
    if (device.transportPreference == value) return;
    await _updateDevice(
      deviceId,
      (LinkedDevice current) => current.copyWith(transportPreference: value),
    );
    final LinkedDevice current = _device(deviceId);
    final _ManagedDeviceSession? managed = _sessionsByRoom[current.room];
    if (current.kind == LinkedDeviceKind.computer && managed != null) {
      try {
        await managed.handle.send(<String, Object?>{
          'type': 'settings.update',
          'transportPreference': value.name,
        });
      } on Object {
        // The local preference remains durable and will apply on reconnect.
      }
    }
    final DeviceLinkSessionHandle? handle = managed?.handle;
    if (handle is ConfigurableDeviceLinkSessionHandle) {
      final ConfigurableDeviceLinkSessionHandle configurable =
          handle as ConfigurableDeviceLinkSessionHandle;
      configurable.updateTransportPreference(value);
      _transports[deviceId] = configurable.activeTransport;
    }
    _notifyIfActive();
  }

  @override
  Future<void> disconnect(String deviceId) async {
    final LinkedDevice device = _device(deviceId);
    await _removeSession(device.room);
    _statuses[deviceId] = DeviceConnectionStatus.disconnected;
    _transports[deviceId] = DeviceLinkActiveTransport.none;
    await _updateDevice(
      deviceId,
      (LinkedDevice value) => value.copyWith(manuallyDisconnected: true),
    );
  }

  @override
  Future<void> reconnect(String deviceId) async {
    await _updateDevice(
      deviceId,
      (LinkedDevice value) => value.copyWith(manuallyDisconnected: false),
    );
    final LinkedDevice current = _device(deviceId);
    if (current.kind != LinkedDeviceKind.computer &&
        (current.relayUrl ?? _relayBaseUrl) == null) {
      return;
    }
    final _ManagedDeviceSession? session = _sessionsByRoom[current.room];
    if (session != null) {
      unawaited(session.handle.connect());
      return;
    }
    _attachDeviceSession(current);
  }

  @override
  Future<void> deleteDevice(String deviceId) async {
    await _resumableFiles.forgetPeer(deviceId);
    _fileHistory.forgetDevice(deviceId);
    final LinkedDevice device = _device(deviceId);
    await _removeSession(device.room);
    _statuses.remove(deviceId);
    _transports.remove(deviceId);
    await _deletePersistedDevice(deviceId);
  }

  /// Gives private controller parts a safe notification boundary without
  /// calling ChangeNotifier's protected member from extension code.
  void _notifyIfActive() {
    if (!_disposed) notifyListeners();
  }

  Future<void> shutdown() async {
    _computerLink.removeListener(_notifyIfActive);
    await _computerLink.close();
    _fileMaintenance?.cancel();
    _fileProgressNotification?.cancel();
    await _resumableFiles.dispose();
    await _fileHistory.flush();
    final List<String> rooms = _sessionsByRoom.keys.toList(growable: false);
    for (final String room in rooms) {
      await _removeSession(room);
    }
    final List<String> transferKeys = _incomingFiles.keys.toList(
      growable: false,
    );
    for (final String key in transferKeys) {
      await _discardIncomingFileUpload(key);
    }
  }

  @override
  void dispose() {
    _disposed = true;
    unawaited(shutdown());
    super.dispose();
  }
}
