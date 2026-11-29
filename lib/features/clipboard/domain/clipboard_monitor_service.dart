// ignore_for_file: prefer_initializing_formals

import 'dart:async';

import 'package:dingdong/core/platform/clipboard_change_source.dart';
import 'package:dingdong/features/clipboard/domain/clipboard_capture_service.dart';

/// Lifecycle contract consumed by settings without exposing platform events.
abstract interface class ClipboardMonitoring {
  bool get isRunning;

  Future<void> start();

  Future<void> stop();
}

/// Captures clipboard history only while native change notifications are active.
final class ClipboardMonitorService implements ClipboardMonitoring {
  ClipboardMonitorService({
    required ClipboardChangeSource source,
    required ClipboardCaptureService captureService,
    void Function()? onCopyDetected,
    List<Duration> emptyReadRetryDelays = defaultEmptyReadRetryDelays,
  }) : _source = source,
       _captureService = captureService,
       _onCopyDetected = onCopyDetected,
       _emptyReadRetryDelays = emptyReadRetryDelays;

  /// Screenshot tools may clear the pasteboard and write the encoded image
  /// later without another change notification, so empty reads are retried.
  static const List<Duration> defaultEmptyReadRetryDelays = <Duration>[
    Duration(milliseconds: 150),
    Duration(milliseconds: 350),
    Duration(milliseconds: 750),
    Duration(milliseconds: 1500),
    Duration(milliseconds: 3000),
  ];

  final ClipboardChangeSource _source;
  final ClipboardCaptureService _captureService;
  final void Function()? _onCopyDetected;
  final List<Duration> _emptyReadRetryDelays;
  StreamSubscription<void>? _subscription;
  bool _capturing = false;
  bool _capturePending = false;

  @override
  bool get isRunning => _subscription != null;

  @override
  Future<void> start() async {
    if (isRunning) {
      return;
    }
    _subscription = _source.changes.listen((_) {
      _capturePending = true;
      unawaited(_capture());
      _onCopyDetected?.call();
    });
    await _source.start();
  }

  @override
  Future<void> stop() async {
    final StreamSubscription<void>? subscription = _subscription;
    _subscription = null;
    _capturePending = false;
    await subscription?.cancel();
    await _source.stop();
  }

  Future<void> _capture() async {
    if (!isRunning || _capturing) {
      return;
    }
    _capturing = true;
    try {
      // A platform change is acknowledged before this asynchronous read ends.
      // Read again when a newer change arrived instead of dropping it forever.
      while (isRunning && _capturePending) {
        _capturePending = false;
        var record = await _captureService.capture();
        for (final Duration delay in _emptyReadRetryDelays) {
          if (record != null || !isRunning || _capturePending) break;
          await Future<void>.delayed(delay);
          if (!isRunning || _capturePending) break;
          record = await _captureService.capture();
        }
      }
    } finally {
      _capturing = false;
    }
  }
}
