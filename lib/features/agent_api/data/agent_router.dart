// ignore_for_file: prefer_initializing_formals

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:dingdong/core/models/clipboard_record.dart';
import 'package:dingdong/core/models/resource.dart';
import 'package:dingdong/core/platform/clipboard_gateway.dart';
import 'package:dingdong/core/utils/uuid.dart';
import 'package:dingdong/features/activity/domain/agent_conversation_target.dart';
import 'package:dingdong/features/activity/domain/agent_notification_kind.dart';
import 'package:dingdong/features/agent_api/data/agent_bridge.dart';
import 'package:dingdong/features/agent_api/data/agent_compatibility_routes.dart';
import 'package:dingdong/features/agent_api/data/agent_source_identity.dart';
import 'package:dingdong/features/agent_api/data/agent_state_routes.dart';
import 'package:dingdong/features/agent_api/data/bridge_snapshot_cache.dart';
import 'package:dingdong/features/agent_api/data/claude_mcp_use_recorder.dart';
import 'package:dingdong/features/agent_api/data/clipboard_collection_routes.dart';
import 'package:dingdong/features/agent_api/data/clipboard_routes.dart';
import 'package:dingdong/features/agent_api/data/clipboard_workflow_routes.dart';
import 'package:dingdong/features/agent_api/data/conversation_token_usage_resolver.dart';
import 'package:dingdong/features/agent_api/data/desktop_control_routes.dart';
import 'package:dingdong/features/agent_api/data/ding_request.dart';
import 'package:dingdong/features/agent_api/data/http_request_data.dart';
import 'package:dingdong/features/agent_api/data/http_response_data.dart';
import 'package:dingdong/features/agent_api/data/library_routes.dart';
import 'package:dingdong/features/agent_api/data/resource_query_utils.dart';
import 'package:dingdong/features/agent_api/data/trigger_group_routes.dart';
import 'package:dingdong/features/agent_api/domain/bridge_resource_selection.dart';
import 'package:dingdong/features/agent_api/domain/conversation_footer_symbols.dart';
import 'package:dingdong/features/clipboard/data/clipboard_repository.dart';
import 'package:dingdong/features/clipboard/domain/clipboard_capture_service.dart';
import 'package:dingdong/features/library/data/resource_repository.dart';
import 'package:dingdong/features/library/data/skill_deployment_store.dart';
import 'package:dingdong/features/library/data/trigger_group_repository.dart';
import 'package:dingdong/features/library/domain/resource_scope_policy.dart';
import 'package:dingdong/features/library/domain/resource_update_fetcher.dart';
import 'package:dingdong/features/library/domain/skill_package_installer.dart';
import 'package:dingdong/features/library/domain/trigger_group.dart';
import 'package:dingdong/features/settings/domain/reminder_profile.dart';

part 'agent_router_resource_handlers.dart';

/// Routes DingDong's stable loopback API without depending on socket IO.
/// Saves the per-kind reminder sounds an Agent chose on the user's behalf and
/// returns the resulting sounds.
typedef ReminderSoundUpdater =
    Future<Map<String, Object?>> Function({
      String? completion,
      String? attention,
    });

final class AgentRouter {
  AgentRouter({
    this.clipboardOnly,
    this.reminderSettings,
    void Function(DingRequest request)? onDing,
    void Function(DingRequest request)? onSuppressedDing,
    FutureOr<void> Function(AgentBridgeTaskStart start)? onAgentTaskStarted,
    FutureOr<int> Function(AgentConversationTarget target)?
    onAgentConversationOpened,
    ClipboardCaptureService? clipboardCaptureService,
    ClipboardGateway? clipboardGateway,
    ClipboardStore? clipboardStore,
    ResourceStore? resourceStore,
    TriggerGroupStore? triggerGroupStore,
    SkillPackageInstaller? skillPackageInstaller,
    SkillDeploymentStore? skillDeploymentStore,
    ResourceUpdateFetcher? updateFetcher,
    String Function()? idGenerator,
    DateTime Function()? now,
    Future<bool> Function()? allowAgentClipboardContent,
    Future<ConversationFooterSymbols> Function()? loadConversationFooterSymbols,
    Future<bool> Function()? loadShowConversationTokenUsage,
    ConversationTokenUsageLoader? loadConversationTokenUsage,
    this.selectBridgeResources,
    FutureOr<String> Function(String source)? defaultDingMessage,
    void Function(bool value)? onClipboardMonitoring,
    void Function(int index)? onShowUi,
    ReminderSoundUpdater? updateReminderSounds,
    ClaudeMcpUseRecorder? claudeMcpUseRecorder,
  }) : _onDing = onDing ?? _ignoreDing,
       _updateReminderSounds = updateReminderSounds,
       _onSuppressedDing = onSuppressedDing ?? _ignoreDing,
       _claudeMcpUseRecorder = claudeMcpUseRecorder ?? ClaudeMcpUseRecorder(),
       _onAgentTaskStarted = onAgentTaskStarted,
       _onAgentConversationOpened = onAgentConversationOpened,
       _clipboardCaptureService = clipboardCaptureService,
       _clipboardGateway = clipboardGateway,
       _clipboardRoutes = clipboardStore == null
           ? null
           : ClipboardRoutes(clipboardStore, now: now),
       _clipboardWorkflowRoutes = clipboardStore == null
           ? null
           : ClipboardWorkflowRoutes(
               store: clipboardStore,
               gateway: clipboardGateway,
               resourceStore: resourceStore,
               idGenerator: idGenerator,
               now: now,
             ),
       _libraryRoutes = resourceStore == null
           ? null
           : LibraryRoutes(
               resourceStore,
               triggerGroupStore: triggerGroupStore,
               skillPackageInstaller: skillPackageInstaller,
               skillDeploymentStore: skillDeploymentStore,
               updateFetcher: updateFetcher,
               now: now,
               idGenerator: idGenerator,
             ),
       _triggerGroupRoutes = triggerGroupStore == null
           ? null
           : TriggerGroupRoutes(
               store: triggerGroupStore,
               resourceStore: resourceStore,
               idGenerator: idGenerator ?? generateUuid,
               now: now ?? DateTime.now,
             ),
       _agentCompatibilityRoutes = resourceStore == null
           ? null
           : AgentCompatibilityRoutes(
               resourceStore: resourceStore,
               clipboardStore: clipboardStore,
               triggerGroupStore: triggerGroupStore,
               querySkillDeploymentPresence:
                   skillDeploymentStore?.queryPresence,
               loadConversationFooterSymbols: loadConversationFooterSymbols,
               loadShowConversationTokenUsage: loadShowConversationTokenUsage,
               loadConversationTokenUsage: loadConversationTokenUsage,
               selectBridgeResources: selectBridgeResources,
               now: now,
             ),
       _agentStateRoutes = resourceStore == null
           ? null
           : AgentStateRoutes(
               resourceStore: resourceStore,
               idGenerator: idGenerator ?? generateUuid,
               now: now ?? DateTime.now,
             ),
       _clipboardCollectionRoutes =
           clipboardStore == null || resourceStore == null
           ? null
           : ClipboardCollectionRoutes(
               clipboardStore: clipboardStore,
               resourceStore: resourceStore,
               idGenerator: idGenerator ?? generateUuid,
               now: now ?? DateTime.now,
             ),
       _desktopControlRoutes = DesktopControlRoutes(
         onClipboardMonitoring: onClipboardMonitoring,
         onShowUi: onShowUi,
       ),
       _resourceStore = resourceStore,
       _triggerGroupStore = triggerGroupStore,
       _skillDeploymentStore = skillDeploymentStore,
       _idGenerator = idGenerator ?? generateUuid,
       _now = now ?? DateTime.now,
       _allowAgentClipboardContent =
           allowAgentClipboardContent ?? _denyClipboardContent,
       _loadConversationFooterSymbols =
           loadConversationFooterSymbols ?? _defaultConversationFooterSymbols,
       _loadShowConversationTokenUsage =
           loadShowConversationTokenUsage ?? _hideConversationTokenUsage,
       _loadConversationTokenUsage = loadConversationTokenUsage,
       _defaultDingMessage = defaultDingMessage ?? _englishDefaultDingMessage;

  final Future<Map<String, Object?>> Function(Map<String, Object?> command)?
  reminderSettings;
  final BridgeResourceSelector? selectBridgeResources;
  final void Function(DingRequest request) _onDing;
  final void Function(DingRequest request) _onSuppressedDing;
  final ClaudeMcpUseRecorder _claudeMcpUseRecorder;
  final FutureOr<void> Function(AgentBridgeTaskStart start)?
  _onAgentTaskStarted;
  final FutureOr<int> Function(AgentConversationTarget target)?
  _onAgentConversationOpened;
  final ClipboardCaptureService? _clipboardCaptureService;
  final ClipboardGateway? _clipboardGateway;
  final ClipboardRoutes? _clipboardRoutes;
  final ClipboardWorkflowRoutes? _clipboardWorkflowRoutes;
  final LibraryRoutes? _libraryRoutes;
  final TriggerGroupRoutes? _triggerGroupRoutes;
  final AgentCompatibilityRoutes? _agentCompatibilityRoutes;
  final AgentStateRoutes? _agentStateRoutes;
  final ClipboardCollectionRoutes? _clipboardCollectionRoutes;
  final DesktopControlRoutes _desktopControlRoutes;
  final ResourceStore? _resourceStore;
  final BridgeSnapshotCache _bridgeSnapshots = BridgeSnapshotCache();
  final TriggerGroupStore? _triggerGroupStore;
  final SkillDeploymentStore? _skillDeploymentStore;
  final String Function() _idGenerator;
  final bool Function()? clipboardOnly;
  final DateTime Function() _now;
  final Future<bool> Function() _allowAgentClipboardContent;
  final Future<ConversationFooterSymbols> Function()
  _loadConversationFooterSymbols;
  final Future<bool> Function() _loadShowConversationTokenUsage;
  final ConversationTokenUsageLoader? _loadConversationTokenUsage;
  final FutureOr<String> Function(String source) _defaultDingMessage;
  final ReminderSoundUpdater? _updateReminderSounds;
  final Map<_NotificationDeduplicationKey, DateTime> _recentPrimaryDings =
      <_NotificationDeduplicationKey, DateTime>{};

  // Hook and MCP senders timestamp each original payload before transport.
  // Keep only fingerprints so a retry cannot replay a sound or consume a profile twice.
  final Set<String> _recentDeliveryKeys = <String>{};

  static const Duration _completionHookDeduplicationWindow = Duration(
    seconds: 5,
  );

  /// An Agent that asks for attention with dingdong_notify usually ends its
  /// turn with that question, and the Stop hook then reports the same turn.
  /// Writing the last reply takes far longer than five seconds, so an
  /// identified conversation's attention reminder absorbs the matching
  /// attention fallback for longer.
  static const Duration _attentionHookDeduplicationWindow = Duration(
    minutes: 10,
  );

  static Duration _deduplicationWindow(_NotificationDeduplicationKey key) =>
      key.notificationKind == AgentNotificationKind.attention &&
          key.conversationId != null
      ? _attentionHookDeduplicationWindow
      : _completionHookDeduplicationWindow;

  Future<HttpResponseData> _reminderSounds(String body) async {
    final ReminderSoundUpdater? update = _updateReminderSounds;
    if (update == null) {
      return const HttpResponseData(
        statusCode: 503,
        json: <String, Object?>{
          'status': 'unavailable',
          'message': 'Reminder sound settings are not available.',
        },
      );
    }
    final Object? decoded;
    try {
      decoded = body.trim().isEmpty ? null : jsonDecode(body);
    } on FormatException {
      return HttpResponseData.badRequest('The body must be a JSON object.');
    }
    final Map<Object?, Object?> json = decoded is Map
        ? decoded
        : const <Object?, Object?>{};
    final Object? completion = json['completionSound'];
    final Object? attention = json['attentionSound'];
    if ((completion != null && completion is! String) ||
        (attention != null && attention is! String) ||
        (completion == null && attention == null)) {
      return HttpResponseData.badRequest(
        'Provide completionSound and/or attentionSound.',
      );
    }
    try {
      return HttpResponseData(
        statusCode: 200,
        json: <String, Object?>{
          'status': 'ok',
          ...await update(
            completion: completion as String?,
            attention: attention as String?,
          ),
        },
      );
    } on FormatException catch (error) {
      return HttpResponseData.badRequest(error.message);
    }
  }

  void updateBaseUri(Uri value) {
    _agentCompatibilityRoutes?.updateBaseUri(value);
  }

  Future<HttpResponseData> route(HttpRequestData request) async {
    final onlyClipboard = clipboardOnly?.call() == true;
    if (onlyClipboard) {
      final response = _clipboardOnlyResponse(request);
      if (response != null) return response;
    }
    if (_requestsClipboardContent(request) &&
        !await _isAgentClipboardContentAllowed()) {
      return const HttpResponseData(
        statusCode: 403,
        json: <String, Object?>{
          'status': 'forbidden',
          'message':
              'Clipboard content access is disabled in DingDong Settings.',
          'setting': 'allowAgentClipboardContent',
        },
      );
    }
    final HttpResponseData? desktopResponse = _desktopControlRoutes.route(
      clipboardOnly: onlyClipboard,
      method: request.method,
      path: request.parsedUri.path,
      query: request.parsedUri.queryParameters,
      body: request.body,
    );
    if (desktopResponse != null) {
      return desktopResponse;
    }
    if (request.method == 'POST' &&
        request.parsedUri.path == '/clipboard/collect') {
      final ClipboardCollectionRoutes? routes = _clipboardCollectionRoutes;
      return routes == null
          ? _resourceUnavailable()
          : routes.collect(request.body);
    }
    final HttpResponseData? stateResponse = await _agentStateRoutes?.route(
      method: request.method,
      path: request.parsedUri.path,
      query: request.parsedUri.queryParameters,
      body: request.body,
    );
    if (stateResponse != null) {
      return stateResponse;
    }
    if (request.method == 'GET') {
      final HttpResponseData? compatibility = await _agentCompatibilityRoutes
          ?.get(request.parsedUri.path, request.parsedUri.queryParameters);
      if (compatibility != null) {
        return compatibility;
      }
    }
    if (request.method == 'GET' && request.parsedUri.path == '/health') {
      return HttpResponseData.ok(const <String, Object?>{});
    }
    if (request.method == 'POST' &&
        request.parsedUri.path == '/agent/conversation/opened') {
      final Object? decoded;
      try {
        decoded = jsonDecode(request.body);
      } on Object {
        return _invalidConversationOpenedBody();
      }
      if (decoded is! Map<String, Object?>) {
        return _invalidConversationOpenedBody();
      }
      final AgentClient client = AgentClient.parse(
        decoded['client'] ?? decoded['source'],
      );
      final String? conversationId = _trimmedText(
        decoded['conversationId'] ??
            decoded['conversation_id'] ??
            decoded['sessionId'] ??
            decoded['session_id'] ??
            decoded['threadId'] ??
            decoded['thread_id'],
      );
      if (client == AgentClient.unknown || conversationId == null) {
        return _invalidConversationOpenedBody();
      }
      final AgentConversationTarget target = AgentConversationTarget(
        client: client,
        conversationId: conversationId,
        workspacePath: _trimmedText(
          decoded['workspacePath'] ??
              decoded['workspace_path'] ??
              decoded['cwd'],
        ),
      );
      final int acknowledged =
          await _onAgentConversationOpened?.call(target) ?? 0;
      return HttpResponseData(
        statusCode: 200,
        json: <String, Object?>{
          'status': acknowledged > 0 ? 'acknowledged' : 'unchanged',
          'conversationId': conversationId,
          'acknowledgedCount': acknowledged,
        },
      );
    }
    if (request.parsedUri.path == '/settings/reminders' &&
        (request.method == 'GET' || request.method == 'POST')) {
      if (reminderSettings == null) {
        return const HttpResponseData(
          statusCode: 503,
          json: {'status': 'unavailable'},
        );
      }
      try {
        final decoded = request.method == 'GET'
            ? <String, Object?>{'action': 'list'}
            : jsonDecode(request.body);
        if (decoded is! Map<String, Object?>) {
          throw const FormatException('Provide a JSON object.');
        }
        return HttpResponseData(
          statusCode: 200,
          json: await reminderSettings!(decoded),
        );
      } on FormatException catch (error) {
        return HttpResponseData.badRequest(error.message);
      } on FileSystemException {
        return HttpResponseData.badRequest(
          'Cannot read or save this local audio file.',
        );
      }
    }
    if (request.method == 'POST' &&
        request.parsedUri.path == '/settings/reminder-sounds') {
      return _reminderSounds(request.body);
    }
    if (request.method == 'POST' && request.parsedUri.path == '/ding') {
      try {
        final DateTime now = _now();
        DingRequest parsed = DingRequest.parse(
          request.body,
          fallbackMessage: '',
        ).copyWith(receivedAt: now.toUtc());
        final String? deliveryKey = parsed.deliveryId != null
            ? sha256
                  .convert(
                    utf8.encode(
                      jsonEncode([
                        parsed.source,
                        parsed.conversationTarget?.conversationId,
                        parsed.deliveryId,
                      ]),
                    ),
                  )
                  .toString()
            : parsed.createdAt == null
            ? null
            : sha256.convert(utf8.encode(request.body)).toString();
        if (deliveryKey != null && _recentDeliveryKeys.contains(deliveryKey)) {
          return const HttpResponseData(
            statusCode: 200,
            json: {'status': 'suppressed'},
          );
        }
        if (parsed.reminderId != null) {
          if (reminderSettings == null) {
            throw const FormatException('Reminder profiles are unavailable.');
          }
          final state = await reminderSettings!({'action': 'list'});
          final profiles = (state['reminders'] as List)
              .cast<Map<String, Object?>>();
          final matches = profiles.where((x) => x['id'] == parsed.reminderId);
          if (matches.isEmpty) {
            throw const FormatException(
              'Unknown reminderId. List reminders first.',
            );
          }
          parsed = parsed.copyWith(
            reminder: ReminderProfile.fromJson(matches.first),
            notificationKind: AgentNotificationKind.parse(
              matches.first['kind'],
            ),
          );
        }
        if (parsed.message.isEmpty) {
          parsed = parsed.copyWith(
            message: await _defaultDingMessage(parsed.source ?? 'Agent'),
          );
        }
        final DingRequest dingRequest = await _withConversationTokenUsage(
          parsed,
        );
        await _recordClaudeMcpUse(dingRequest, now.toUtc());
        // Recheck after asynchronous profile and usage lookups for concurrent retries.
        if (deliveryKey != null) {
          if (!_recentDeliveryKeys.add(deliveryKey)) {
            return const HttpResponseData(
              statusCode: 200,
              json: {'status': 'suppressed'},
            );
          }
          if (_recentDeliveryKeys.length > 2048) {
            _recentDeliveryKeys.remove(_recentDeliveryKeys.first);
          }
        }
        final _NotificationDeduplicationKey notificationKey =
            _notificationDeduplicationKey(dingRequest);
        _recentPrimaryDings.removeWhere((
          _NotificationDeduplicationKey key,
          DateTime recordedAt,
        ) {
          final Duration age = now.difference(recordedAt);
          return age.isNegative || age >= _deduplicationWindow(key);
        });
        if (dingRequest.fallback) {
          DateTime? primaryDingAt = _recentPrimaryDings.remove(notificationKey);
          if (primaryDingAt == null && notificationKey.conversationId != null) {
            // Older clients may send the primary notification without a
            // conversation ID. Preserve that compatibility without letting
            // identified Codex conversations consume each other's entries.
            primaryDingAt = _recentPrimaryDings.remove((
              source: notificationKey.source,
              conversationId: null,
              notificationKind: notificationKey.notificationKind,
            ));
          }
          if (notificationKey.conversationId != null) {
            // The Stop hook ends this conversation's turn. A longer-lived
            // attention entry must not swallow a later turn's reminder.
            _recentPrimaryDings.removeWhere(
              (_NotificationDeduplicationKey key, DateTime _) =>
                  key.source == notificationKey.source &&
                  key.conversationId == notificationKey.conversationId,
            );
          }
          if (primaryDingAt != null) {
            _onSuppressedDing(dingRequest);
            return HttpResponseData(
              statusCode: 200,
              json: <String, Object?>{
                'status': 'suppressed',
                'message': dingRequest.message,
              },
            );
          }
        } else {
          _recentPrimaryDings[notificationKey] = now;
        }
        _onDing(dingRequest);
        return HttpResponseData(
          statusCode: 200,
          json: <String, Object?>{
            'status': 'triggered',
            'message': dingRequest.message,
          },
        );
      } on Object {
        return HttpResponseData.badRequest('Invalid JSON body');
      }
    }
    if (request.method == 'POST' && request.parsedUri.path == '/library') {
      return _createResource(request.body);
    }
    if (request.method == 'POST' &&
        request.parsedUri.path == '/library/skills/install') {
      final LibraryRoutes? routes = _libraryRoutes;
      return routes == null
          ? _resourceUnavailable()
          : routes.installSkill(request.body);
    }
    final Map<String, String> query = request.parsedUri.queryParameters;
    final Future<HttpResponseData> Function(AgentBridge bridge)? bridgeRoute =
        switch ((request.method, request.parsedUri.path)) {
          ('POST', '/agent/bridge') => (AgentBridge bridge) => bridge.respond(
            request.body,
          ),
          ('GET', '/agent/skills/load' || '/skill') =>
            (AgentBridge bridge) => bridge.loadSkill(query),
          ('GET', '/agent/mcps/confirm-use') =>
            (AgentBridge bridge) => bridge.confirmMcpUse(query),
          ('GET', '/agent/skills/file') =>
            (AgentBridge bridge) => bridge.readSkillFile(query),
          _ => null,
        };
    if (bridgeRoute != null) {
      final ResourceStore? store = _resourceStore;
      return store == null
          ? _resourceUnavailable()
          : bridgeRoute(
              AgentBridge(
                store,
                snapshots: _bridgeSnapshots,
                triggerGroupStore: _triggerGroupStore,
                querySkillDeploymentPresence:
                    _skillDeploymentStore?.queryPresence,
                now: _now,
                onTaskStarted: _onAgentTaskStarted,
                loadConversationFooterSymbols: _loadConversationFooterSymbols,
                loadShowConversationTokenUsage: _loadShowConversationTokenUsage,
                loadConversationTokenUsage: _loadConversationTokenUsage,
                selectBridgeResources: selectBridgeResources,
              ),
            );
    }
    if (request.method == 'GET' && request.parsedUri.path == '/library') {
      return _listResources(request.parsedUri.queryParameters);
    }
    if (request.parsedUri.path == '/library/trigger-groups') {
      final TriggerGroupRoutes? routes = _triggerGroupRoutes;
      if (routes == null) {
        return _resourceUnavailable();
      }
      if (request.method == 'GET') {
        return routes.list();
      }
      if (request.method == 'POST') {
        return routes.create(request.body);
      }
    }
    if (request.method == 'POST' &&
        request.parsedUri.path == '/library/trigger-groups/upsert') {
      final TriggerGroupRoutes? routes = _triggerGroupRoutes;
      return routes == null
          ? _resourceUnavailable()
          : routes.upsert(request.body);
    }
    if (request.method == 'POST' &&
        request.parsedUri.pathSegments.length == 3 &&
        request.parsedUri.pathSegments[0] == 'library' &&
        request.parsedUri.pathSegments[2] == 'scope') {
      final LibraryRoutes? routes = _libraryRoutes;
      return routes == null
          ? _resourceUnavailable()
          : routes.bindScope(request.parsedUri.pathSegments[1], request.body);
    }
    if (request.parsedUri.pathSegments.length == 4 &&
        request.parsedUri.pathSegments[0] == 'library' &&
        request.parsedUri.pathSegments[1] == 'skills') {
      final LibraryRoutes? routes = _libraryRoutes;
      if (routes == null) {
        return _resourceUnavailable();
      }
      final String resourceId = request.parsedUri.pathSegments[2];
      final String action = request.parsedUri.pathSegments[3];
      if (request.method == 'PUT' && action == 'delivery') {
        return routes.setSkillDelivery(resourceId, request.body);
      }
      if (request.method == 'GET' && action == 'deployments') {
        return routes.skillDeployments(resourceId);
      }
      if (request.method == 'POST' && action == 'reconcile') {
        return routes.reconcileSkill(resourceId);
      }
    }
    if ((request.method == 'PATCH' || request.method == 'DELETE') &&
        request.parsedUri.pathSegments.length == 3 &&
        request.parsedUri.pathSegments[0] == 'library' &&
        request.parsedUri.pathSegments[1] == 'trigger-groups') {
      final TriggerGroupRoutes? routes = _triggerGroupRoutes;
      if (routes == null) {
        return _resourceUnavailable();
      }
      final String id = request.parsedUri.pathSegments[2];
      return request.method == 'PATCH'
          ? routes.update(id, request.body)
          : routes.delete(id);
    }
    if (request.method == 'GET' &&
        request.parsedUri.path == '/library/groups') {
      final LibraryRoutes? routes = _libraryRoutes;
      return routes == null
          ? _resourceUnavailable()
          : routes.groups(request.parsedUri.queryParameters);
    }
    if (request.method == 'GET' &&
        request.parsedUri.path == '/library/export') {
      final LibraryRoutes? routes = _libraryRoutes;
      return routes == null
          ? _resourceUnavailable()
          : routes.export(request.parsedUri.queryParameters);
    }
    if (request.method == 'POST' &&
        request.parsedUri.path == '/library/import') {
      final LibraryRoutes? routes = _libraryRoutes;
      return routes == null
          ? _resourceUnavailable()
          : routes.importResources(request.body);
    }
    if (request.method == 'POST' &&
        request.parsedUri.path == '/library/seed-defaults') {
      final LibraryRoutes? routes = _libraryRoutes;
      return routes == null ? _resourceUnavailable() : routes.seedDefaults();
    }
    if (request.method == 'GET' &&
        request.parsedUri.path == '/knowledge/index') {
      final LibraryRoutes? routes = _libraryRoutes;
      return routes == null
          ? _resourceUnavailable()
          : routes.knowledgeIndex(request.parsedUri.queryParameters);
    }
    if ((request.method == 'PATCH' || request.method == 'DELETE') &&
        request.parsedUri.pathSegments.length == 2 &&
        request.parsedUri.pathSegments.first == 'library') {
      final LibraryRoutes? routes = _libraryRoutes;
      if (routes == null) {
        return _resourceUnavailable();
      }
      final String id = request.parsedUri.pathSegments.last;
      return request.method == 'PATCH'
          ? routes.update(id, request.body)
          : routes.delete(id);
    }
    if (request.method == 'GET' &&
        request.parsedUri.pathSegments.length == 2 &&
        request.parsedUri.pathSegments.first == 'library') {
      return _getResource(
        request.parsedUri.pathSegments.last,
        request.parsedUri.queryParameters,
      );
    }
    if (request.method == 'GET' &&
        request.parsedUri.path == '/clipboard/history') {
      final ClipboardRoutes? routes = _clipboardRoutes;
      if (routes == null) {
        return _resourceUnavailable();
      }
      return routes.history(
        request.parsedUri.queryParameters,
        revealText: await _isAgentClipboardContentAllowed(),
      );
    }
    if (request.method == 'GET' &&
        request.parsedUri.path == '/clipboard/overview') {
      final ClipboardRoutes? routes = _clipboardRoutes;
      return routes == null ? _resourceUnavailable() : routes.overview();
    }
    if (request.method == 'GET' &&
        request.parsedUri.path == '/clipboard/groups') {
      final ClipboardRoutes? routes = _clipboardRoutes;
      return routes == null ? _resourceUnavailable() : routes.groups();
    }
    if (request.method == 'GET' &&
        request.parsedUri.path == '/clipboard/snippets') {
      final ClipboardWorkflowRoutes? routes = _clipboardWorkflowRoutes;
      return routes == null
          ? _resourceUnavailable()
          : routes.snippets(
              request.parsedUri.queryParameters,
              revealText: await _isAgentClipboardContentAllowed(),
            );
    }
    if (request.method == 'GET' &&
        request.parsedUri.path == '/clipboard/digest') {
      final ClipboardWorkflowRoutes? routes = _clipboardWorkflowRoutes;
      return routes == null
          ? _resourceUnavailable()
          : routes.digest(
              request.parsedUri.queryParameters,
              revealText: await _isAgentClipboardContentAllowed(),
            );
    }
    if (request.method == 'GET' &&
        request.parsedUri.path == '/clipboard/insights') {
      final ClipboardWorkflowRoutes? routes = _clipboardWorkflowRoutes;
      return routes == null
          ? _resourceUnavailable()
          : routes.insights(
              request.parsedUri.queryParameters,
              revealText: await _isAgentClipboardContentAllowed(),
            );
    }
    if (request.method == 'POST' &&
        request.parsedUri.pathSegments.length == 4 &&
        request.parsedUri.pathSegments[0] == 'clipboard' &&
        request.parsedUri.pathSegments[1] == 'snippet' &&
        request.parsedUri.pathSegments[3] == 'restore') {
      final ClipboardWorkflowRoutes? routes = _clipboardWorkflowRoutes;
      return routes == null
          ? _resourceUnavailable()
          : routes.restoreSnippet(
              request.parsedUri.pathSegments[2],
              request.parsedUri.queryParameters,
            );
    }
    if (request.method == 'POST' &&
        request.parsedUri.pathSegments.length == 3 &&
        request.parsedUri.pathSegments[0] == 'clipboard' &&
        request.parsedUri.pathSegments[1] == 'promote') {
      final ClipboardWorkflowRoutes? routes = _clipboardWorkflowRoutes;
      return routes == null
          ? _resourceUnavailable()
          : routes.promote(request.parsedUri.pathSegments[2], request.body);
    }
    if (request.method == 'PATCH' &&
        request.parsedUri.pathSegments.length == 2 &&
        request.parsedUri.pathSegments.first == 'clipboard') {
      final ClipboardRoutes? routes = _clipboardRoutes;
      return routes == null
          ? _resourceUnavailable()
          : routes.update(request.parsedUri.pathSegments.last, request.body);
    }
    if (request.method == 'POST' &&
        request.parsedUri.path == '/clipboard/capture') {
      final ClipboardCaptureService? service = _clipboardCaptureService;
      if (service == null) {
        return HttpResponseData.error(
          503,
          'Clipboard capture is not available',
        );
      }
      final ClipboardRecord? captured = await service.capture();
      if (captured == null) {
        return const HttpResponseData(
          statusCode: 204,
          json: <String, Object?>{
            'status': 'empty',
            'message': 'Clipboard has no text',
          },
        );
      }
      return HttpResponseData(
        statusCode: 201,
        json: <String, Object?>{
          'status': 'captured',
          'item': captured.toResourceApiJson(),
        },
      );
    }
    if (request.method == 'POST' &&
        request.parsedUri.path.startsWith('/clipboard/restore/')) {
      final ClipboardRoutes? routes = _clipboardRoutes;
      if (routes == null) {
        return _resourceUnavailable();
      }
      final ClipboardRecord? record = routes.findById(
        request.parsedUri.pathSegments.last,
      );
      if (record == null) {
        return HttpResponseData.notFound('Clipboard record not found');
      }
      final ClipboardGateway? gateway = _clipboardGateway;
      if (gateway == null) {
        return HttpResponseData.error(500, 'Could not restore clipboard');
      }
      if (record.tags.contains('file-url')) {
        final List<String> paths = record.content
            .split('\n')
            .map((String value) => value.trim())
            .where((String value) => value.isNotEmpty)
            .toList(growable: false);
        if (paths.isNotEmpty) {
          bool imageWritten = false;
          if (record.kind == ClipboardKind.image &&
              paths.length == 1 &&
              gateway is ImageClipboardGateway) {
            final ImageClipboardGateway imageGateway =
                gateway as ImageClipboardGateway;
            imageWritten = await imageGateway.writeImageFile(paths.single);
          }
          if (!imageWritten) {
            await gateway.writeFiles(paths);
          }
        } else {
          await gateway.writeText(record.content);
        }
      } else {
        await gateway.writeText(record.content);
      }
      return HttpResponseData(
        statusCode: 200,
        json: <String, Object?>{
          'status': 'restored',
          'id': record.id,
          'title': record.title,
          'contentCharacterCount': record.content.length,
        },
      );
    }
    return HttpResponseData.notFound('Route not found');
  }

  Future<bool> _isAgentClipboardContentAllowed() async {
    try {
      return await _allowAgentClipboardContent();
    } on Object {
      return false;
    }
  }

  /// Claude Code's Stop hook passes its transcript; managed MCP calls in the
  /// finished turn are counted from there instead of a confirmation call.
  Future<void> _recordClaudeMcpUse(DingRequest request, DateTime at) async {
    final ResourceStore? store = _resourceStore;
    final String? transcriptPath = request.transcriptPath;
    if (store == null ||
        transcriptPath == null ||
        resolveAgentAdapterId(request.source ?? '') != 'claude-code') {
      return;
    }
    try {
      await _claudeMcpUseRecorder.record(
        transcriptPath: transcriptPath,
        store: store,
        invokedAt: at,
      );
    } on Object {
      // Usage accounting must never block the completion notification.
    }
  }

  Future<DingRequest> _withConversationTokenUsage(DingRequest request) async {
    if (request.tokenUsage != null || _loadConversationTokenUsage == null) {
      return request;
    }
    try {
      if (!await _loadShowConversationTokenUsage()) {
        return request;
      }
      final ConversationTokenUsageRequest usageRequest =
          ConversationTokenUsageRequest(
            source: request.source ?? 'Agent',
            conversationId: request.conversationTarget?.conversationId,
            workspacePath: request.conversationTarget?.workspacePath,
            transcriptPath: request.transcriptPath,
          );
      final usage = await _loadConversationTokenUsage(usageRequest);
      return usage == null ? request : request.copyWith(tokenUsage: usage);
    } on Object {
      return request;
    }
  }
}

/// Acknowledge installed hooks quietly while clipboard routes retain their
/// normal content permissions and error handling.
HttpResponseData? _clipboardOnlyResponse(HttpRequestData request) {
  final uri = request.parsedUri;
  if (uri.path == '/agent/bridge' &&
      (request.method == 'POST' || request.method == 'GET')) {
    // Replace previously delivered resources even for clients holding a hash.
    return const HttpResponseData(
      statusCode: 200,
      json: {
        'status': 'ok',
        'hash': 'clipboard-only',
        'active': {'prompts': [], 'skills': [], 'mcps': []},
      },
    );
  }
  if (request.method == 'POST' && uri.path == '/ding') {
    return const HttpResponseData(
      statusCode: 200,
      json: {'status': 'suppressed'},
    );
  }
  if (request.method == 'POST' && uri.path == '/agent/conversation/opened') {
    return const HttpResponseData(
      statusCode: 200,
      json: {'status': 'unchanged', 'acknowledgedCount': 0},
    );
  }
  final parts = uri.pathSegments;
  final writesLibrary =
      request.method == 'POST' &&
      (uri.path == '/clipboard/collect' ||
          (parts.length == 3 && parts[1] == 'promote'));
  // Settings hides the Agent clipboard-content switch in this mode, so an
  // earlier "allow" must not keep handing clipboard text to Agents.
  if (request.method == 'GET' && _requestsClipboardContent(request)) {
    return HttpResponseData.error(
      403,
      'Clipboard content access is unavailable in clipboard-only mode.',
    );
  }
  if (parts.firstOrNull == 'clipboard' && !writesLibrary) return null;
  if (uri.path == '/health' || uri.path == '/ui/show') return null;
  return HttpResponseData.error(403, 'Unavailable in clipboard-only mode.');
}

Future<bool> _hideConversationTokenUsage() async => false;

String _englishDefaultDingMessage(String source) =>
    '$source completed the current task';

String? _notificationSourceKey(String? source) => source?.trim().toLowerCase();

String? _trimmedText(Object? value) {
  if (value is! String) {
    return null;
  }
  final String trimmed = value.trim();
  return trimmed.isEmpty ? null : trimmed;
}

typedef _NotificationDeduplicationKey = ({
  String? source,
  String? conversationId,
  AgentNotificationKind notificationKind,
});

_NotificationDeduplicationKey _notificationDeduplicationKey(
  DingRequest request,
) {
  final String? rawConversationId = request.conversationTarget?.conversationId;
  final String? conversationId =
      rawConversationId == null || rawConversationId.trim().isEmpty
      ? null
      : rawConversationId.trim();
  return (
    source: _notificationSourceKey(request.source),
    conversationId: conversationId,
    notificationKind: request.notificationKind,
  );
}

void _ignoreDing(DingRequest request) {}

Future<bool> _denyClipboardContent() async => false;

Future<ConversationFooterSymbols> _defaultConversationFooterSymbols() async =>
    ConversationFooterSymbols.defaultValue;

bool _requestsClipboardContent(HttpRequestData request) {
  final Uri uri = request.parsedUri;
  if (request.method == 'GET' &&
      const <String>{
        '/clipboard/history',
        '/clipboard/snippets',
        '/clipboard/digest',
      }.contains(uri.path)) {
    return parseQueryBool(uri.queryParameters['includeContent']) ?? false;
  }
  if (request.method != 'POST') {
    return false;
  }
  if (uri.path == '/clipboard/capture' || uri.path == '/clipboard/collect') {
    return true;
  }
  return uri.pathSegments.length == 3 &&
      uri.pathSegments[0] == 'clipboard' &&
      uri.pathSegments[1] == 'promote';
}

HttpResponseData _resourceUnavailable() {
  return HttpResponseData.error(503, 'Resource library is not available');
}

HttpResponseData _invalidConversationOpenedBody() {
  return HttpResponseData.badRequest(
    'A known Agent client and conversation ID are required',
  );
}

HttpResponseData _invalidResourceType() {
  return HttpResponseData.badRequest('Invalid resource type');
}
