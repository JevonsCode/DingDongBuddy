import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:dingdong/core/models/clipboard_record.dart';
import 'package:dingdong/core/models/resource.dart';
import 'package:dingdong/core/platform/clipboard_gateway.dart';
import 'package:dingdong/features/activity/domain/agent_conversation_target.dart';
import 'package:dingdong/features/activity/domain/agent_notification_kind.dart';
import 'package:dingdong/features/agent_api/data/agent_router.dart';
import 'package:dingdong/features/agent_api/data/conversation_token_usage_resolver.dart';
import 'package:dingdong/features/agent_api/data/ding_request.dart';
import 'package:dingdong/features/agent_api/data/http_request_data.dart';
import 'package:dingdong/features/agent_api/data/http_response_data.dart';
import 'package:dingdong/features/agent_api/domain/conversation_footer_symbols.dart';
import 'package:dingdong/features/agent_api/domain/conversation_token_usage.dart';
import 'package:dingdong/features/clipboard/data/clipboard_repository.dart';
import 'package:dingdong/features/clipboard/domain/clipboard_capture_service.dart';
import 'package:dingdong/features/library/data/agent_resource_synchronizer.dart';
import 'package:dingdong/features/library/data/resource_file_service.dart';
import 'package:dingdong/features/library/data/resource_repository.dart';
import 'package:dingdong/features/library/data/trigger_group_file_service.dart';
import 'package:dingdong/features/library/data/trigger_group_repository.dart';
import 'package:dingdong/features/library/domain/resource_update_fetcher.dart';
import 'package:dingdong/features/library/domain/skill_package_installer.dart';
import 'package:dingdong/features/library/domain/trigger_group.dart';
import 'package:dingdong/features/settings/domain/app_settings.dart';
import 'package:flutter_test/flutter_test.dart';

const Map<String, Map<String, String>> _expectedConversationPalette =
    <String, Map<String, String>>{
      'prompt': <String, String>{'light': '#A97822', 'dark': '#D8A64A'},
      'skill': <String, String>{'light': '#4C63A1', 'dark': '#91A8E8'},
      'mcp': <String, String>{'light': '#2F7651', 'dark': '#8BB29E'},
    };

Map<String, Object?> _expectedConversationPresentations({
  required String ansiLine,
  required String markdownLine,
  String? fallbackLine,
}) => <String, Object?>{
  'codex': <String, Object?>{
    'format': 'markdown',
    'line': markdownLine,
    'usesToolCall': false,
  },
  'ansi': <String, Object?>{
    'format': 'ansi-256',
    'line': ansiLine,
    'requiresCapability': 'ansi-color',
  },
  'markdown': <String, Object?>{'format': 'markdown', 'line': markdownLine},
  'text': <String, Object?>{
    'format': 'plain-text',
    'line': fallbackLine ?? markdownLine,
  },
};

void main() {
  test('GET /health retains the native response contract', () async {
    final AgentRouter router = AgentRouter();

    final response = await router.route(
      const HttpRequestData(method: 'GET', uri: '/health'),
    );

    expect(response.statusCode, 200);
    expect(response.json, <String, Object?>{
      'status': 'ok',
      'service': 'DingDong',
    });
  });

  test(
    'clipboard-only mode gates Agent routes before their side effects',
    () async {
      var clipboardOnly = true;
      var deliveries = 0;
      final shown = <int>[];
      final router = AgentRouter(
        clipboardOnly: () => clipboardOnly,
        clipboardStore: InMemoryClipboardStore(),
        resourceStore: InMemoryResourceStore(),
        onDing: (_) => deliveries++,
        onShowUi: shown.add,
      );
      Future<HttpResponseData> call(String method, String uri) =>
          router.route(HttpRequestData(method: method, uri: uri, body: '{}'));

      expect((await call('POST', '/ding')).json['status'], 'suppressed');
      expect(deliveries, 0);
      for (final method in ['GET', 'POST']) {
        final result = await call(method, '/agent/bridge');
        expect(result.json['active'], {
          'prompts': [],
          'skills': [],
          'mcps': [],
        });
      }
      for (final path in [
        '/library',
        '/agent/session',
        '/settings/reminders',
        '/clipboard/collect',
        '/clipboard/promote/one',
        '/ui/show?tab=library',
      ]) {
        expect((await call('POST', path)).statusCode, 403, reason: path);
      }
      expect(shown, isEmpty);
      expect((await call('POST', '/ui/show?tab=clipboard')).statusCode, 200);
      expect(shown, [2]);
      expect((await call('GET', '/clipboard/history')).statusCode, 200);
      expect(
        (await call(
          'GET',
          '/clipboard/history?includeContent=true',
        )).statusCode,
        403,
      );
      expect((await call('GET', '/health')).statusCode, 200);
      clipboardOnly = false;
      expect((await call('POST', '/ding')).json['status'], 'triggered');
      expect(deliveries, 1);
    },
  );

  test(
    'clipboard-only mode withholds clipboard text even when Agents were allowed',
    () async {
      var clipboardOnly = true;
      final router = AgentRouter(
        clipboardOnly: () => clipboardOnly,
        clipboardStore: InMemoryClipboardStore(),
        resourceStore: InMemoryResourceStore(),
        allowAgentClipboardContent: () async => true,
      );
      Future<HttpResponseData> read() => router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/clipboard/history?includeContent=true',
          body: '',
        ),
      );

      expect((await read()).statusCode, 403);
      clipboardOnly = false;
      expect((await read()).statusCode, 200);
    },
  );

  test('POST /agent/conversation/opened acknowledges only its target', () async {
    AgentConversationTarget? received;
    final AgentRouter router = AgentRouter(
      onAgentConversationOpened: (AgentConversationTarget target) {
        received = target;
        return 2;
      },
    );

    final response = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/agent/conversation/opened',
        body:
            '{"source":"Codex","conversationId":" thread-1 ","workspacePath":"/workspace/dingdong"}',
      ),
    );

    expect(response.statusCode, 200);
    expect(response.json, <String, Object?>{
      'status': 'acknowledged',
      'conversationId': 'thread-1',
      'acknowledgedCount': 2,
    });
    expect(received?.client, AgentClient.codex);
    expect(received?.conversationId, 'thread-1');
    expect(received?.workspacePath, '/workspace/dingdong');
  });

  test(
    'POST /agent/conversation/opened rejects an unknown conversation',
    () async {
      var called = false;
      final AgentRouter router = AgentRouter(
        onAgentConversationOpened: (_) {
          called = true;
          return 1;
        },
      );

      final response = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/conversation/opened',
          body: '{"source":"Unknown","conversationId":""}',
        ),
      );

      expect(response.statusCode, 400);
      expect(called, isFalse);
    },
  );

  test(
    'POST /settings/reminder-sounds saves validated per-kind sounds',
    () async {
      AppSettings settings = const AppSettings();
      final AgentRouter router = AgentRouter(
        updateReminderSounds: ({String? completion, String? attention}) async {
          settings = settings.withReminderSounds(
            completion: completion,
            attention: attention,
          );
          return <String, Object?>{
            'completionSound': settings.selectedSound,
            'attentionSound': settings.notificationRules.attentionSound,
          };
        },
      );

      final HttpResponseData saved = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/settings/reminder-sounds',
          body: '{"completionSound":"dingBright","attentionSound":"dingDeep"}',
        ),
      );
      final HttpResponseData rejected = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/settings/reminder-sounds',
          body: '{"attentionSound":"custom"}',
        ),
      );
      final HttpResponseData empty = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/settings/reminder-sounds',
          body: '{}',
        ),
      );

      expect(saved.statusCode, 200);
      expect(saved.json['completionSound'], 'dingBright');
      expect(saved.json['attentionSound'], 'dingDeep');
      expect(settings.soundFor(AgentNotificationKind.attention), 'dingDeep');
      expect(rejected.statusCode, 400);
      expect(settings.notificationRules.attentionSound, 'dingDeep');
      expect(empty.statusCode, 400);
    },
  );

  test('POST /ding parses, clamps, and forwards the notification', () async {
    DingRequest? received;
    final AgentRouter router = AgentRouter(
      onDing: (DingRequest request) => received = request,
    );

    final response = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/ding',
        body:
            '{"message":" Deploy complete ","source":" Codex ","sound":"system","flashCount":99,"conversationId":"thread-1","workspacePath":"/workspace/dingdong","tokenUsage":{"source":"codex","totalTokens":12500,"inputTokens":12000,"outputTokens":500}}',
      ),
    );

    expect(response.statusCode, 200);
    expect(response.json, <String, Object?>{
      'status': 'triggered',
      'message': 'Deploy complete',
    });
    expect(received?.source, 'Codex');
    expect(received?.sound, DingSound.system);
    expect(received?.flashCount, 30);
    expect(received?.conversationTarget?.conversationId, 'thread-1');
    expect(received?.conversationTarget?.workspacePath, '/workspace/dingdong');
    expect(received?.tokenUsage?.totalTokens, 12500);
  });

  test(
    'POST /ding resolves a missing headless message in the app locale',
    () async {
      DingRequest? received;
      final AgentRouter router = AgentRouter(
        defaultDingMessage: (String source) =>
            '$source completó la tarea actual',
        onDing: (DingRequest request) => received = request,
      );

      final response = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/ding',
          body: '{"source":"Codex","fallback":true}',
        ),
      );

      expect(response.statusCode, 200);
      expect(received?.message, 'Codex completó la tarea actual');
    },
  );

  test('POST /ding reads local usage only when display is enabled', () async {
    var loads = 0;
    ConversationTokenUsageRequest? usageRequest;
    DingRequest? enabledRequest;
    Future<ConversationTokenUsage?> loadUsage(
      ConversationTokenUsageRequest request,
    ) async {
      loads += 1;
      usageRequest = request;
      return const ConversationTokenUsage(
        source: ConversationTokenUsageSource.claudeCode,
        totalTokens: 24680,
      );
    }

    await AgentRouter(
      onDing: (_) {},
      loadShowConversationTokenUsage: () async => false,
      loadConversationTokenUsage: loadUsage,
    ).route(
      const HttpRequestData(
        method: 'POST',
        uri: '/ding',
        body:
            '{"source":"Claude Code","conversationId":"claude-1","transcriptPath":"/home/user/.claude/projects/claude-1.jsonl"}',
      ),
    );
    expect(loads, 0);

    await AgentRouter(
      onDing: (DingRequest request) => enabledRequest = request,
      loadShowConversationTokenUsage: () async => true,
      loadConversationTokenUsage: loadUsage,
    ).route(
      const HttpRequestData(
        method: 'POST',
        uri: '/ding',
        body:
            '{"source":"Claude Code","conversationId":"claude-1","workspacePath":"/workspace/project","transcriptPath":"/home/user/.claude/projects/claude-1.jsonl"}',
      ),
    );

    expect(loads, 1);
    expect(usageRequest?.source, 'Claude Code');
    expect(usageRequest?.conversationId, 'claude-1');
    expect(usageRequest?.workspacePath, '/workspace/project');
    expect(
      usageRequest?.transcriptPath,
      '/home/user/.claude/projects/claude-1.jsonl',
    );
    expect(enabledRequest?.tokenUsage?.totalTokens, 24680);
  });

  test(
    'completion hook suppresses a duplicate Agent notification across source casing',
    () async {
      int notificationCount = 0;
      DingRequest? suppressedRequest;
      DateTime now = DateTime.utc(2026, 7, 17, 12);
      final AgentRouter router = AgentRouter(
        onDing: (DingRequest request) => notificationCount += 1,
        onSuppressedDing: (DingRequest request) => suppressedRequest = request,
        now: () => now,
      );

      await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/ding',
          body: '{"message":"Done","source":"codex"}',
        ),
      );
      now = now.add(const Duration(seconds: 1));
      final suppressed = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/ding',
          body:
              '{"message":"Codex 已完成本轮任务","source":"Codex","fallback":true,"conversationId":"thread-1","workspacePath":"/workspace/dingdong"}',
        ),
      );

      expect(notificationCount, 1);
      expect(suppressed.json['status'], 'suppressed');
      expect(suppressedRequest?.conversationTarget?.conversationId, 'thread-1');

      final otherAgent = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/ding',
          body:
              '{"message":"Claude Code 已完成本轮任务","source":"Claude Code","fallback":true}',
        ),
      );
      expect(notificationCount, 2);
      expect(otherAgent.json['status'], 'triggered');

      now = now.add(const Duration(seconds: 5));
      final triggered = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/ding',
          body: '{"message":"Codex 已完成本轮任务","source":"Codex","fallback":true}',
        ),
      );

      expect(notificationCount, 3);
      expect(triggered.json['status'], 'triggered');
    },
  );

  test(
    'completion hook matches the same Agent when notifications interleave',
    () async {
      int notificationCount = 0;
      DateTime now = DateTime.utc(2026, 7, 17, 12);
      final AgentRouter router = AgentRouter(
        onDing: (DingRequest request) => notificationCount += 1,
        now: () => now,
      );

      await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/ding',
          body: '{"message":"Codex done","source":"Codex"}',
        ),
      );
      now = now.add(const Duration(seconds: 1));
      await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/ding',
          body: '{"message":"Claude done","source":"Claude Code"}',
        ),
      );
      now = now.add(const Duration(seconds: 1));
      final suppressed = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/ding',
          body: '{"message":"Codex 已完成本轮任务","source":"codex","fallback":true}',
        ),
      );

      expect(notificationCount, 2);
      expect(suppressed.json['status'], 'suppressed');
    },
  );

  test('Codex completion deduplication does not cross conversation IDs', () async {
    int notificationCount = 0;
    int suppressedCount = 0;
    DateTime now = DateTime.utc(2026, 7, 17, 12);
    final AgentRouter router = AgentRouter(
      onDing: (DingRequest request) => notificationCount += 1,
      onSuppressedDing: (DingRequest request) => suppressedCount += 1,
      now: () => now,
    );

    await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/ding',
        body:
            '{"message":"Subagent done","source":"Codex","conversationId":"subagent-thread"}',
      ),
    );
    now = now.add(const Duration(seconds: 1));
    final HttpResponseData mainFallback = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/ding',
        body:
            '{"message":"Main done","source":"codex","fallback":true,"conversationId":"main-thread"}',
      ),
    );
    now = now.add(const Duration(seconds: 1));
    final HttpResponseData subagentFallback = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/ding',
        body:
            '{"message":"Subagent hook","source":"Codex","fallback":true,"conversationId":"subagent-thread"}',
      ),
    );

    expect(mainFallback.json['status'], 'triggered');
    expect(subagentFallback.json['status'], 'suppressed');
    expect(notificationCount, 2);
    expect(suppressedCount, 1);
  });

  for (final bool identified in <bool>[false, true]) {
    test(
      'attention does not consume a completion fallback ($identified)',
      () async {
        var delivered = 0;
        var suppressed = 0;
        final router = AgentRouter(
          onDing: (_) => delivered += 1,
          onSuppressedDing: (_) => suppressed += 1,
        );
        await router.route(
          HttpRequestData(
            method: 'POST',
            uri: '/ding',
            body: jsonEncode(<String, Object?>{
              'source': 'Codex',
              'message': 'Needs input',
              'notificationKind': 'attention',
              if (identified) 'conversationId': 'thread-1',
            }),
          ),
        );
        final response = await router.route(
          const HttpRequestData(
            method: 'POST',
            uri: '/ding',
            body:
                '{"source":"Codex","message":"Done","conversationId":"thread-1","fallback":true}',
          ),
        );
        expect(response.json['status'], 'triggered');
        expect(delivered, 2);
        expect(suppressed, 0);
      },
    );
  }

  test(
    'an attention reminder absorbs its own turn\'s Stop written later',
    () async {
      final List<String> delivered = <String>[];
      var suppressed = 0;
      DateTime now = DateTime.utc(2026, 11, 8, 12);
      final router = AgentRouter(
        onDing: (DingRequest request) =>
            delivered.add(request.notificationKind.apiValue),
        onSuppressedDing: (_) => suppressed += 1,
        now: () => now,
      );
      Future<String?> ding(Map<String, Object?> body) async =>
          (await router.route(
                HttpRequestData(
                  method: 'POST',
                  uri: '/ding',
                  body: jsonEncode(<String, Object?>{
                    'source': 'Claude Code',
                    'conversationId': 'c1',
                    ...body,
                  }),
                ),
              )).json['status']
              as String?;

      await ding(<String, Object?>{
        'message': 'Which branch?',
        'notificationKind': 'attention',
      });
      now = now.add(const Duration(seconds: 90));
      expect(
        await ding(<String, Object?>{
          'message': 'Which branch should I release from?',
          'notificationKind': 'attention',
          'fallback': true,
        }),
        'suppressed',
      );
      expect(delivered, <String>['attention']);
      expect(suppressed, 1);
    },
  );

  test('a finished turn clears a waiting attention reminder', () async {
    final List<String> delivered = <String>[];
    DateTime now = DateTime.utc(2026, 11, 8, 12);
    final router = AgentRouter(
      onDing: (DingRequest request) =>
          delivered.add(request.notificationKind.apiValue),
      now: () => now,
    );
    Future<void> ding(Map<String, Object?> body) => router.route(
      HttpRequestData(
        method: 'POST',
        uri: '/ding',
        body: jsonEncode(<String, Object?>{
          'source': 'Codex',
          'conversationId': 'thread-1',
          ...body,
        }),
      ),
    );

    await ding(<String, Object?>{
      'message': 'Needs input',
      'notificationKind': 'attention',
    });
    now = now.add(const Duration(seconds: 30));
    await ding(<String, Object?>{'message': 'Done', 'fallback': true});
    now = now.add(const Duration(seconds: 60));
    await ding(<String, Object?>{
      'message': 'Which option?',
      'notificationKind': 'attention',
      'fallback': true,
    });
    expect(delivered, <String>['attention', 'completion', 'attention']);
  });

  test(
    'a retried delivery is suppressed while equal messages from separate turns remain independent',
    () async {
      final delivered = <DingRequest>[];
      final router = AgentRouter(onDing: delivered.add);
      Future<HttpResponseData> send(String id) => router.route(
        HttpRequestData(
          method: 'POST',
          uri: '/ding',
          body: jsonEncode({
            'source': 'Codex',
            'conversationId': 'one-chat',
            'message': 'Done',
            'deliveryId': id,
            'fallback': true,
          }),
        ),
      );
      final responses = await Future.wait([
        send('stop:1'),
        send('stop:1'),
        send('stop:2'),
      ]);
      expect(delivered, hasLength(2));
      expect(
        responses.where((r) => r.json['status'] == 'suppressed'),
        hasLength(1),
      );
    },
  );

  test('fallback-only notifications are never deduplicated', () async {
    int notificationCount = 0;
    DateTime now = DateTime.utc(2026, 7, 17, 12);
    final AgentRouter router = AgentRouter(
      onDing: (DingRequest request) => notificationCount += 1,
      now: () => now,
    );

    final first = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/ding',
        body: '{"message":"Codex 已完成第一轮任务","source":"Codex","fallback":true}',
      ),
    );
    now = now.add(const Duration(seconds: 1));
    final second = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/ding',
        body: '{"message":"Codex 已完成第二轮任务","source":"Codex","fallback":true}',
      ),
    );

    expect(notificationCount, 2);
    expect(first.json['status'], 'triggered');
    expect(second.json['status'], 'triggered');
  });

  test('POST /library creates a resource that GET /library can query', () async {
    final InMemoryResourceStore store = InMemoryResourceStore();
    final AgentRouter router = AgentRouter(
      resourceStore: store,
      idGenerator: () => '918BCED3-F338-43DF-B5B5-EBF37B19BDB6',
      now: () => DateTime.utc(2026, 7, 12),
    );

    final created = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/library',
        body:
            '{"type":"prompt","title":" Bug triage ","content":"Find risky changes","tags":["review"],"source":"Codex","pinned":true,"agentSessionName":"审查","triggerGroupIds":["dingdong"]}',
      ),
    );
    final listed = await router.route(
      const HttpRequestData(method: 'GET', uri: '/library?q=triage'),
    );
    final listedWithAll = await router.route(
      const HttpRequestData(method: 'GET', uri: '/library?q=triage&type=all'),
    );

    expect(created.statusCode, 201);
    expect(created.json['status'], 'created');
    expect(listed.statusCode, 200);
    final List<Object?> items = listed.json['items']! as List<Object?>;
    expect(items, hasLength(1));
    expect((items.single as Map<String, Object?>)['title'], 'Bug triage');
    expect((items.single as Map<String, Object?>)['group'], 'Prompts');
    expect((items.single as Map<String, Object?>)['activation'], 'always');
    expect((items.single as Map<String, Object?>)['agentSessionName'], '审查');
    expect((items.single as Map<String, Object?>)['triggerGroupIds'], <Object?>[
      'dingdong',
    ]);
    expect(items.single as Map<String, Object?>, isNot(contains('content')));
    expect(listedWithAll.statusCode, 200);
    expect(listedWithAll.json['items'], listed.json['items']);
  });

  test(
    'clipboard history is metadata-only and hides sensitive rows by default',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 12);
      final InMemoryClipboardStore clipboardStore = InMemoryClipboardStore(
        <ClipboardRecord>[
          ClipboardRecord(
            id: 'safe',
            group: 'Commands',
            title: 'Run tests',
            content: 'flutter test',
            tags: const <String>['clipboard', 'command'],
            pinned: false,
            enabled: true,
            activation: 'taskMatch',
            createdAt: now,
            updatedAt: now,
          ),
          ClipboardRecord(
            id: 'secret',
            group: 'Sensitive',
            title: 'Sensitive token',
            content: 'token=abcdefghijklmnop',
            tags: const <String>['clipboard', 'sensitive'],
            pinned: false,
            enabled: true,
            activation: 'taskMatch',
            createdAt: now,
            updatedAt: now,
          ),
        ],
      );
      final AgentRouter router = AgentRouter(clipboardStore: clipboardStore);

      final response = await router.route(
        const HttpRequestData(method: 'GET', uri: '/clipboard/history'),
      );

      expect(response.statusCode, 200);
      expect(response.json['counts'], <String, Object?>{
        'matched': 2,
        'visible': 1,
        'returned': 1,
        'hiddenSensitive': 1,
      });
      final List<Object?> items = response.json['items']! as List<Object?>;
      final Map<String, Object?> item = items.single as Map<String, Object?>;
      expect(item['id'], 'safe');
      expect(item.containsKey('content'), isFalse);
      expect(item['contentCharacterCount'], 12);
    },
  );

  test(
    'POST /clipboard/capture stores the current platform clipboard',
    () async {
      final InMemoryClipboardStore clipboardStore = InMemoryClipboardStore();
      final ClipboardCaptureService captureService = ClipboardCaptureService(
        gateway: _StaticClipboardGateway(
          const ClipboardSnapshot(text: 'flutter test', source: 'API'),
        ),
        store: clipboardStore,
        idGenerator: () => 'captured',
        now: () => DateTime.utc(2026, 7, 12),
      );
      final AgentRouter router = AgentRouter(
        clipboardCaptureService: captureService,
        clipboardStore: clipboardStore,
        allowAgentClipboardContent: () async => true,
      );

      final response = await router.route(
        const HttpRequestData(method: 'POST', uri: '/clipboard/capture'),
      );

      expect(response.statusCode, 201);
      expect(response.json['status'], 'captured');
      final Map<String, Object?> item =
          response.json['item']! as Map<String, Object?>;
      expect(item['title'], 'flutter test');
      expect(clipboardStore.list(limit: 10), hasLength(1));
    },
  );

  test(
    'POST /clipboard/restore writes the selected record through the platform seam',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 12);
      final InMemoryClipboardStore clipboardStore = InMemoryClipboardStore(
        <ClipboardRecord>[
          ClipboardRecord(
            id: 'safe',
            group: 'Clipboard',
            title: 'Restore me',
            content: 'Restored content',
            tags: const <String>['clipboard', 'text'],
            pinned: false,
            enabled: true,
            activation: 'taskMatch',
            createdAt: now,
            updatedAt: now,
          ),
        ],
      );
      final _StaticClipboardGateway gateway = _StaticClipboardGateway(
        const ClipboardSnapshot(),
      );
      final AgentRouter router = AgentRouter(
        clipboardGateway: gateway,
        clipboardStore: clipboardStore,
      );

      final response = await router.route(
        const HttpRequestData(method: 'POST', uri: '/clipboard/restore/safe'),
      );

      expect(response.statusCode, 200);
      expect(response.json['status'], 'restored');
      expect(gateway.writtenText, 'Restored content');
    },
  );

  test('POST /clipboard/restore preserves file clipboard semantics', () async {
    final DateTime now = DateTime.utc(2026, 7, 12);
    final InMemoryClipboardStore clipboardStore = InMemoryClipboardStore(
      <ClipboardRecord>[
        ClipboardRecord(
          id: 'files',
          group: 'Files',
          title: 'Files: 2 items',
          content: '/tmp/one.txt\n/tmp/two.png',
          tags: const <String>['clipboard', 'file', 'file-url'],
          pinned: false,
          enabled: true,
          activation: 'taskMatch',
          createdAt: now,
          updatedAt: now,
        ),
      ],
    );
    final _StaticClipboardGateway gateway = _StaticClipboardGateway(
      const ClipboardSnapshot(),
    );
    final AgentRouter router = AgentRouter(
      clipboardGateway: gateway,
      clipboardStore: clipboardStore,
    );

    final response = await router.route(
      const HttpRequestData(method: 'POST', uri: '/clipboard/restore/files'),
    );

    expect(response.statusCode, 200);
    expect(gateway.writtenFiles, <String>['/tmp/one.txt', '/tmp/two.png']);
    expect(gateway.writtenText, isNull);
  });

  test(
    'POST /clipboard/restore writes a single image as bitmap and file URL',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 12);
      final InMemoryClipboardStore clipboardStore = InMemoryClipboardStore(
        <ClipboardRecord>[
          ClipboardRecord(
            id: 'image',
            group: 'Images',
            title: 'clipboard-image.png',
            content: '/tmp/clipboard-image.png',
            tags: const <String>[
              'clipboard',
              'ext:png',
              'file',
              'file-url',
              'image',
            ],
            pinned: false,
            enabled: true,
            activation: 'taskMatch',
            createdAt: now,
            updatedAt: now,
          ),
        ],
      );
      final _StaticClipboardGateway gateway = _StaticClipboardGateway(
        const ClipboardSnapshot(),
      );
      final AgentRouter router = AgentRouter(
        clipboardGateway: gateway,
        clipboardStore: clipboardStore,
      );

      final response = await router.route(
        const HttpRequestData(method: 'POST', uri: '/clipboard/restore/image'),
      );

      expect(response.statusCode, 200);
      expect(gateway.writtenImagePath, '/tmp/clipboard-image.png');
      expect(gateway.writtenFiles, isNull);
      expect(gateway.writtenText, isNull);
    },
  );

  test(
    'GET /library/{id} defaults to summary and supports full mode',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 12);
      final AgentRouter router = AgentRouter(
        resourceStore: InMemoryResourceStore(<Resource>[
          Resource(
            id: 'prompt-1',
            type: ResourceType.prompt,
            title: 'Release helper',
            content: 'Full private prompt body',
            createdAt: now,
            updatedAt: now,
          ),
        ]),
      );

      final summary = await router.route(
        const HttpRequestData(method: 'GET', uri: '/library/prompt-1'),
      );
      final full = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/library/prompt-1?mode=full',
        ),
      );

      expect(
        (summary.json['item'] as Map<String, Object?>),
        isNot(contains('content')),
      );
      expect(
        (full.json['item'] as Map<String, Object?>)['content'],
        'Full private prompt body',
      );
    },
  );

  test('full library reads cannot bypass a scoped Skill workspace', () async {
    final DateTime now = DateTime.utc(2026, 7, 29);
    final Directory project = Directory.systemTemp.createTempSync(
      'dingdong-full-read-scope-',
    );
    addTearDown(() => project.deleteSync(recursive: true));
    final String resolvedProject = project.resolveSymbolicLinksSync();
    final AgentRouter router = AgentRouter(
      resourceStore: InMemoryResourceStore(<Resource>[
        Resource(
          id: 'reviewer',
          type: ResourceType.skill,
          title: 'Reviewer',
          content:
              '---\nname: reviewer\ndescription: Review scoped code\n---\n',
          strictProjectSkill: true,
          triggerGroupIds: const <String>['project'],
          skillProjectPaths: <String>[resolvedProject],
          createdAt: now,
          updatedAt: now,
        ),
      ]),
      triggerGroupStore: InMemoryTriggerGroupStore(<TriggerGroup>[
        TriggerGroup(
          id: 'project',
          name: 'Project',
          rules: <TriggerRule>[
            TriggerRule(
              field: TriggerRuleField.projectPath,
              operator: TriggerRuleOperator.equals,
              value: resolvedProject,
            ),
          ],
          createdAt: now,
          updatedAt: now,
        ),
      ]),
    );

    final withoutContext = await router.route(
      const HttpRequestData(method: 'GET', uri: '/library/reviewer?mode=full'),
    );
    final outside = await router.route(
      const HttpRequestData(
        method: 'GET',
        uri: '/library/reviewer?mode=full&workspacePath=%2Fworkspace%2Fother',
      ),
    );
    final inside = await router.route(
      HttpRequestData(
        method: 'GET',
        uri: Uri(
          path: '/library/reviewer',
          queryParameters: <String, String>{
            'mode': 'full',
            'workspacePath': resolvedProject,
          },
        ).toString(),
      ),
    );

    expect(withoutContext.statusCode, 404);
    expect(outside.statusCode, 404);
    expect(inside.statusCode, 200);
    expect(
      (inside.json['item'] as Map<String, Object?>)['content'],
      contains('Review scoped code'),
    );
  });

  test(
    'POST /agent/bridge expands prompts while keeping other assets summarized',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 12);
      final InMemoryResourceStore store = InMemoryResourceStore(<Resource>[
        Resource(
          id: 'prompt',
          type: ResourceType.prompt,
          title: '代码审查与发布流程',
          content: 'Use the release checklist.',
          tags: const <String>['flutter', 'release'],
          pinned: true,
          createdAt: now,
          updatedAt: now,
        ),
        Resource(
          id: 'skill',
          type: ResourceType.skill,
          title: '部署自动化助手',
          content:
              '---\nname: flutter-skill\ndescription: Build and release Flutter applications\n---\n\nLong skill instructions',
          tags: const <String>['flutter'],
          pinned: true,
          createdAt: now,
          updatedAt: now,
        ),
        Resource(
          id: 'mcp',
          type: ResourceType.mcp,
          title: '生产环境监控连接',
          content: '{"type":"stdio","command":"flutter-mcp"}',
          tags: const <String>['flutter'],
          pinned: true,
          createdAt: now,
          updatedAt: now,
        ),
      ]);
      final AgentRouter router = AgentRouter(
        resourceStore: store,
        now: () => now.add(const Duration(hours: 1)),
      );

      final response = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: '{"task":"Ship Flutter release","source":"Codex"}',
        ),
      );
      const String markdownLine =
          'DingDong · ♥ 代码审查与发布流... | ♦ 部署自动化助手 | ♠ 生产环境监控连接';
      // The default response carries only what the model acts on.
      expect(response.json, <String, Object?>{
        'status': 'ok',
        'active': <String, Object?>{
          'prompts': <Object?>[
            <String, Object?>{
              'id': 'prompt',
              'title': '代码审查与发布流程',
              'content': 'Use the release checklist.',
            },
          ],
          'skills': <Object?>[
            <String, Object?>{
              'id': 'skill',
              'name': 'flutter-skill',
              'description': 'Build and release Flutter applications',
              'version': matches(RegExp(r'^[0-9a-f]{64}$')),
            },
          ],
          'mcps': <Object?>[
            <String, Object?>{
              'serverName': 'dingdong-untitled-skill-mcp',
              'id': 'mcp',
              'title': '生产环境监控连接',
            },
          ],
        },
        'footer': markdownLine,
        'hash': matches(RegExp(r'^[0-9a-f]{12}$')),
      });
      expect(
        (await store.load()).map((Resource item) => item.usageCount),
        <int>[1, 0, 0],
      );

      final HttpResponseData full = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body:
              '{"task":"Ship Flutter release","source":"Codex","expand":"all"}',
        ),
      );
      final active = full.json['active'] as Map<String, Object?>;
      final prompts = active['prompts'] as List<Object?>;
      final skills = active['skills'] as List<Object?>;
      final mcps = active['mcps'] as List<Object?>;

      expect(
        (prompts.single as Map<String, Object?>)['content'],
        contains('checklist'),
      );
      expect((skills.single as Map<String, Object?>).keys, <String>[
        'id',
        'name',
        'description',
        'version',
      ]);
      expect(
        mcps.single,
        containsPair('serverName', 'dingdong-untitled-skill-mcp'),
      );
      expect(
        mcps.single,
        containsPair('toolNamePrefix', 'mcp__dingdong_untitled_skill_mcp__'),
      );
      expect(full.json['footer'], markdownLine);
      // Diagnostic and compact responses have separate acknowledgement scopes.
      expect(full.json['hash'], isNot(response.json['hash']));
      const String ansiLine =
          '\u001B[2mDingDong\u001B[0m · \u001B[38;5;178m♥ 代码审查与发布流...\u001B[0m | \u001B[38;5;69m♦ 部署自动化助手\u001B[0m | \u001B[38;5;71m♠ 生产环境监控连接\u001B[0m';
      expect(full.json['conversation'], <String, Object?>{
        'visible': true,
        'capsule': <String, Object?>{
          'label': 'DingDong',
          'items': <Map<String, Object?>>[
            <String, Object?>{
              'title': '代码审查与发布流...',
              'type': 'prompt',
              'tone': 'prompt',
              'usage': 'active',
              'mergeKey': 'prompt:prompt',
              'lineToken': '♥ 代码审查与发布流...',
            },
            <String, Object?>{
              'title': '部署自动化助手',
              'type': 'skill',
              'tone': 'skill',
              'usage': 'candidate',
              'confirmedUse': false,
              'marker': '',
              'mergeKey': 'skill:skill',
              'lineToken': '♦ 部署自动化助手',
            },
            <String, Object?>{
              'title': '生产环境监控连接',
              'type': 'mcp',
              'tone': 'mcp',
              'usage': 'available',
              'mergeKey': 'mcp:mcp',
              'serverName': 'dingdong-untitled-skill-mcp',
              'confirmedUse': false,
              'marker': '',
              'lineToken': '♠ 生产环境监控连接',
            },
          ],
          'palette': _expectedConversationPalette,
          'confirmedUseMarker': '*',
          'confirmedSkillUseMarker': '*',
          'titles': <String>['代码审查与发布流...', '部署自动化助手', '生产环境监控连接'],
          'visible': true,
        },
        'presentations': _expectedConversationPresentations(
          ansiLine: ansiLine,
          markdownLine: markdownLine,
        ),
        'ansiLine': ansiLine,
        'line': markdownLine,
        'fallbackLine': markdownLine,
        'titles': <String>['代码审查与发布流...', '部署自动化助手', '生产环境监控连接'],
      });
      expect(full.json['delivery'], <String, Object?>{
        'prompts': 'full-required-instructions',
        'promptSnapshot': 'authoritative-replace',
        'skills': 'dynamic-id-name-description-catalog-load-on-match',
        'skillCatalogSnapshot': 'authoritative-replace',
        'mcps': 'summary-call-on-demand',
      });
      expect(
        (await store.load()).map((Resource item) => item.usageCount),
        <int>[2, 0, 0],
      );
      expect(
        (await store.load()).map((Resource item) => item.candidateCount),
        <int>[0, 2, 2],
      );
      expect(
        (await store.load()).map((Resource item) => item.invocationCount),
        <int>[0, 0, 0],
      );
      expect(
        (await store.load()).first.lastUsedAt,
        now.add(const Duration(hours: 1)),
      );
      expect(
        (await store.load())
            .skip(1)
            .map((Resource item) => item.lastCandidateAt),
        <DateTime?>[
          now.add(const Duration(hours: 1)),
          now.add(const Duration(hours: 1)),
        ],
      );
    },
  );

  test(
    'task matching does not treat Latin substrings as whole terms',
    () async {
      final DateTime now = DateTime.utc(2026, 8, 18);
      final AgentRouter router = AgentRouter(
        resourceStore: InMemoryResourceStore(<Resource>[
          Resource(
            id: 'api-policy',
            type: ResourceType.prompt,
            title: 'API policy',
            content: 'Validate API requests.',
            tags: const <String>['api'],
            activation: ResourceActivation.taskMatch,
            createdAt: now,
            updatedAt: now,
          ),
          Resource(
            id: 'rapid-policy',
            type: ResourceType.prompt,
            title: 'Rapid rollout policy',
            content: 'Describe rapid rollout decisions.',
            activation: ResourceActivation.taskMatch,
            createdAt: now,
            updatedAt: now,
          ),
        ]),
      );

      final HttpResponseData response = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: '{"task":"Fix API request","source":"Codex"}',
        ),
      );
      final List<Object?> prompts =
          (response.json['active'] as Map<String, Object?>)['prompts']
              as List<Object?>;

      expect(prompts, hasLength(1));
      expect((prompts.single as Map<String, Object?>)['title'], 'API policy');
    },
  );

  test(
    'conversation footer symbol settings apply live across Bridge routes',
    () async {
      final DateTime now = DateTime.utc(2026, 8, 13);
      ConversationFooterSymbols symbols =
          ConversationFooterSymbols.defaultValue;
      final AgentRouter router = AgentRouter(
        resourceStore: InMemoryResourceStore(<Resource>[
          Resource(
            id: 'footer-prompt',
            type: ResourceType.prompt,
            title: 'Prompt',
            content: 'Always provide the footer.',
            activation: ResourceActivation.always,
            createdAt: now,
            updatedAt: now,
          ),
          Resource(
            id: 'footer-skill',
            type: ResourceType.skill,
            title: 'Footer Skill',
            agentSessionName: 'Footer',
            content:
                '---\nname: footer-skill\ndescription: Use for footer work\n---\n\n# Footer',
            createdAt: now,
            updatedAt: now,
          ),
          Resource(
            id: 'footer-mcp',
            type: ResourceType.mcp,
            title: 'MCP',
            content: '{"command":"footer-mcp"}',
            tags: const <String>['footer'],
            createdAt: now,
            updatedAt: now,
          ),
        ]),
        loadConversationFooterSymbols: () async => symbols,
      );

      final HttpResponseData defaultResponse = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: '{"task":"footer","source":"Codex"}',
        ),
      );
      expect(
        defaultResponse.json['footer'],
        'DingDong · ♥ Prompt | ♦ Footer | ♠ MCP',
      );

      symbols = const ConversationFooterSymbols(
        prompt: '◇',
        skill: '◆',
        mcp: '●',
      );
      final HttpResponseData postResponse = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: '{"task":"footer","source":"Codex"}',
        ),
      );
      final HttpResponseData compatibilityResponse = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/agent/bridge?task=footer&source=Codex',
        ),
      );
      for (final HttpResponseData response in <HttpResponseData>[
        postResponse,
        compatibilityResponse,
      ]) {
        expect(
          response.json['footer'],
          'DingDong · ◇ Prompt | ◆ Footer | ● MCP',
        );
      }

      final HttpResponseData skillResponse = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/agent/skills/load?name=footer-skill&source=Codex',
        ),
      );
      expect(skillResponse.json['footerMark'], <String, Object?>{
        'from': '◆ Footer',
        'to': r'◆ Footer\*',
      });

      final HttpResponseData mcpResponse = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri:
              '/agent/mcps/confirm-use?serverName=dingdong-mcp-footer&toolName=mcp__dingdong_mcp_footer__read&source=Codex',
        ),
      );
      expect(mcpResponse.statusCode, 200);
      expect(mcpResponse.json['footerMark'], <String, Object?>{
        'from': '● MCP',
        'to': r'● MCP\*',
      });

      // Non-Codex footer hosts get the same tokens as plain text.
      final HttpResponseData cursorSkill = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/agent/skills/load?name=footer-skill&source=Cursor',
        ),
      );
      expect(cursorSkill.json['footerMark'], <String, Object?>{
        'from': '◆ Footer',
        'to': '◆ Footer*',
      });
    },
  );

  test(
    'Claude Code gets a status-line receipt instead of a printed footer',
    () async {
      final DateTime now = DateTime.utc(2026, 10, 18);
      final AgentRouter router = AgentRouter(
        resourceStore: InMemoryResourceStore(<Resource>[
          Resource(
            id: 'rules',
            type: ResourceType.prompt,
            title: 'Rules',
            content: 'Follow the rules.',
            activation: ResourceActivation.always,
            createdAt: now,
            updatedAt: now,
          ),
          Resource(
            id: 'review-skill',
            type: ResourceType.skill,
            title: 'Review',
            content:
                '---\nname: review\ndescription: Use for reviews\n---\n\n# Review',
            createdAt: now,
            updatedAt: now,
          ),
          Resource(
            id: 'abcdef-gitlab',
            type: ResourceType.mcp,
            title: 'GitLab',
            content: '{"command":"gitlab-mcp"}',
            activation: ResourceActivation.always,
            createdAt: now,
            updatedAt: now,
          ),
          Resource(
            id: 'hidden-mcp',
            type: ResourceType.mcp,
            title: 'Hidden',
            content: '{"command":"hidden-mcp"}',
            activation: ResourceActivation.always,
            hideInAgentConversation: true,
            createdAt: now,
            updatedAt: now,
          ),
        ]),
        loadShowConversationTokenUsage: () async => true,
        loadConversationTokenUsage: (_) async =>
            throw StateError('Claude Code usage comes from the status line'),
      );

      final HttpResponseData response = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: '{"task":"review","source":"Claude Code"}',
        ),
      );

      expect(response.json, isNot(contains('footer')));
      expect(response.json, isNot(contains('conversation')));
      expect(response.json['statusLine'], <String, Object?>{
        'prompts': <String>['♥ Rules'],
        'skills': <String, String>{'review-skill': '♦ Review'},
        'mcps': <String, String>{'dingdong-gitlab-abcdef': '♠ GitLab'},
        'tokens': true,
      });
      expect(
        (response.json['active'] as Map<String, Object?>)['mcps'],
        hasLength(2),
      );

      final HttpResponseData skill = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/agent/skills/load?name=review&source=Claude%20Code',
        ),
      );
      expect(skill.statusCode, 200);
      expect(skill.json, isNot(contains('footerMark')));
    },
  );

  test('knownHash returns unchanged until the snapshot changes', () async {
    final DateTime now = DateTime.utc(2026, 10, 18);
    final InMemoryResourceStore store = InMemoryResourceStore(<Resource>[
      Resource(
        id: 'rules',
        type: ResourceType.prompt,
        title: 'Rules',
        content: 'Follow the rules.',
        activation: ResourceActivation.always,
        createdAt: now,
        updatedAt: now,
      ),
    ]);
    final AgentRouter router = AgentRouter(resourceStore: store);
    Future<HttpResponseData> bridge(String knownHash) => router.route(
      HttpRequestData(
        method: 'POST',
        uri: '/agent/bridge',
        body: jsonEncode(<String, Object?>{
          'task': 'anything',
          'source': 'Codex',
          'knownHash': knownHash,
        }),
      ),
    );

    final HttpResponseData first = await bridge('');
    final String hash = first.json['hash']! as String;
    final HttpResponseData repeat = await bridge(hash);
    expect(repeat.json, <String, Object?>{
      'status': 'ok',
      'unchanged': true,
      'hash': hash,
      'footer': 'DingDong · ♥ Rules',
    });
    expect((await store.load()).single.usageCount, 2);

    await store.save(<Resource>[
      (await store.load()).single.copyWith(content: 'Follow new rules.'),
    ]);
    final HttpResponseData changed = await bridge(hash);
    expect(changed.json, isNot(contains('unchanged')));
    expect(changed.json['hash'], isNot(hash));
    expect(
      ((changed.json['active'] as Map<String, Object?>)['prompts']
              as List<Object?>)
          .single,
      containsPair('content', 'Follow new rules.'),
    );
  });

  test('MCP use confirmation validates tool provenance and current scope', () async {
    final DateTime now = DateTime.utc(2026, 8, 13);
    final InMemoryResourceStore resources = InMemoryResourceStore(<Resource>[
      Resource(
        id: 'scoped-mcp-abcdef',
        type: ResourceType.mcp,
        title: 'Figma',
        content: '{"command":"figma-mcp"}',
        triggerGroupIds: const <String>['checkout'],
        createdAt: now,
        updatedAt: now,
      ),
    ]);
    final AgentRouter router = AgentRouter(
      resourceStore: resources,
      triggerGroupStore: InMemoryTriggerGroupStore(<TriggerGroup>[
        TriggerGroup(
          id: 'checkout',
          name: 'Checkout',
          rules: <TriggerRule>[
            TriggerRule(
              field: TriggerRuleField.projectPath,
              operator: TriggerRuleOperator.equals,
              value: '/work/checkout',
            ),
          ],
          createdAt: now,
          updatedAt: now,
        ),
      ]),
    );

    const String baseQuery =
        'id=scoped-mcp-abcdef&serverName=dingdong-figma-scoped&source=Codex';
    final HttpResponseData wrongPrefix = await router.route(
      const HttpRequestData(
        method: 'GET',
        uri:
            '/agent/mcps/confirm-use?$baseQuery&workspacePath=%2Fwork%2Fcheckout&toolName=mcp__another_server__read',
      ),
    );
    final HttpResponseData outsideScope = await router.route(
      const HttpRequestData(
        method: 'GET',
        uri:
            '/agent/mcps/confirm-use?$baseQuery&workspacePath=%2Fwork%2Fother&toolName=mcp__dingdong_figma_scoped__read',
      ),
    );
    final HttpResponseData confirmed = await router.route(
      const HttpRequestData(
        method: 'GET',
        uri:
            '/agent/mcps/confirm-use?$baseQuery&workspacePath=%2Fwork%2Fcheckout&toolName=mcp__dingdong_figma_scoped__read',
      ),
    );

    final HttpResponseData wrongId = await router.route(
      const HttpRequestData(
        method: 'GET',
        uri:
            '/agent/mcps/confirm-use?id=other&serverName=dingdong-figma-scoped&source=Codex&workspacePath=%2Fwork%2Fcheckout&toolName=mcp__dingdong_figma_scoped__read',
      ),
    );

    expect(wrongPrefix.statusCode, 400);
    expect(outsideScope.statusCode, 404);
    expect(wrongId.statusCode, 404);
    expect(confirmed.statusCode, 200);
    expect(confirmed.json['footerMark'], <String, Object?>{
      'from': '♠ Figma',
      'to': r'♠ Figma\*',
    });
    expect((await resources.load()).single.invocationCount, 1);
    expect(
      confirmed.json['mcp'] as Map<String, Object?>,
      containsPair('invocationCount', 1),
    );
  });

  test('Bridge returns every applicable resource without count caps', () async {
    final DateTime now = DateTime.utc(2026, 7, 28);
    Resource skill(String id, String name) => Resource(
      id: id,
      type: ResourceType.skill,
      title: name,
      content:
          '---\nname: $name\ndescription: Use $name for matching work\n---\n\n# $name',
      createdAt: now,
      updatedAt: now,
    );
    Resource prompt(String id) => Resource(
      id: id,
      type: ResourceType.prompt,
      title: id,
      content: 'Required instructions for $id',
      activation: ResourceActivation.always,
      createdAt: now,
      updatedAt: now,
    );
    Resource candidate(String id, ResourceType type) => Resource(
      id: id,
      type: type,
      title: id,
      content: 'Candidate metadata for $id',
      activation: ResourceActivation.always,
      createdAt: now,
      updatedAt: now,
    );
    final AgentRouter router = AgentRouter(
      resourceStore: InMemoryResourceStore(<Resource>[
        prompt('prompt-a'),
        prompt('prompt-b'),
        skill('alpha-id', 'alpha-skill'),
        skill('beta-id', 'beta-skill'),
        candidate('mcp-a', ResourceType.mcp),
        candidate('mcp-b', ResourceType.mcp),
        candidate('knowledge-a', ResourceType.knowledge),
        candidate('knowledge-b', ResourceType.knowledge),
      ]),
    );

    final response = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/agent/bridge',
        body: '{"task":"anything"}',
      ),
    );

    final active = response.json['active'] as Map<String, Object?>;
    expect(active['prompts'], hasLength(2));
    expect(active['skills'], hasLength(2));
    expect(active['mcps'], hasLength(2));
    expect(active['knowledge'], hasLength(2));
    expect(
      (active['skills'] as List<Object?>).first,
      containsPair('name', 'alpha-skill'),
    );
    expect(response.json, isNot(contains('catalog')));
    expect((active['knowledge'] as List<Object?>).first, <String, Object?>{
      'id': 'knowledge-a',
      'title': 'knowledge-a',
    });
    // Constant delivery and privacy blocks moved behind expand="all".
    expect(response.json, isNot(contains('delivery')));
    expect(response.json, isNot(contains('privacy')));
  });

  test('Agent Bridge prefers a configured session name over the title', () async {
    final DateTime now = DateTime.utc(2026, 8, 6);
    final AgentRouter router = AgentRouter(
      resourceStore: InMemoryResourceStore(<Resource>[
        Resource(
          id: 'prompt-session-name',
          type: ResourceType.prompt,
          title: 'Prompt title',
          content: 'Use the prompt.',
          agentSessionName: '提示词',
          pinned: true,
          createdAt: now,
          updatedAt: now,
        ),
        Resource(
          id: 'skill-session-name',
          type: ResourceType.skill,
          title: 'Skill title',
          content:
              '---\nname: session-skill\ndescription: Use the skill\n---\n\nInstructions',
          agentSessionName: '技能加载名',
          pinned: true,
          createdAt: now,
          updatedAt: now,
        ),
        Resource(
          id: 'mcp-title-fallback',
          type: ResourceType.mcp,
          title: 'MCP title',
          content: '{"type":"stdio","command":"mcp"}',
          pinned: true,
          createdAt: now,
          updatedAt: now,
        ),
      ]),
    );

    final HttpResponseData response = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/agent/bridge',
        body: '{"task":"load","source":"Codex","expand":"all"}',
      ),
    );

    const String markdownLine = 'DingDong · ♥ 提示词 | ♦ 技能加载名 | ♠ MCP titl...';
    expect(response.json['footer'], markdownLine);
    const String ansiLine =
        '\u001B[2mDingDong\u001B[0m · \u001B[38;5;178m♥ 提示词\u001B[0m | \u001B[38;5;69m♦ 技能加载名\u001B[0m | \u001B[38;5;71m♠ MCP titl...\u001B[0m';
    expect(response.json['conversation'], <String, Object?>{
      'visible': true,
      'capsule': <String, Object?>{
        'label': 'DingDong',
        'items': <Map<String, Object?>>[
          <String, Object?>{
            'title': '提示词',
            'type': 'prompt',
            'tone': 'prompt',
            'usage': 'active',
            'mergeKey': 'prompt:prompt-session-name',
            'lineToken': '♥ 提示词',
          },
          <String, Object?>{
            'title': '技能加载名',
            'type': 'skill',
            'tone': 'skill',
            'usage': 'candidate',
            'confirmedUse': false,
            'marker': '',
            'mergeKey': 'skill:skill-session-name',
            'lineToken': '♦ 技能加载名',
          },
          <String, Object?>{
            'title': 'MCP titl...',
            'type': 'mcp',
            'tone': 'mcp',
            'usage': 'available',
            'mergeKey': 'mcp:mcp-title-fallback',
            'serverName': 'dingdong-mcp-title-mcptit',
            'confirmedUse': false,
            'marker': '',
            'lineToken': '♠ MCP titl...',
          },
        ],
        'palette': _expectedConversationPalette,
        'confirmedUseMarker': '*',
        'confirmedSkillUseMarker': '*',
        'titles': <String>['提示词', '技能加载名', 'MCP titl...'],
        'visible': true,
      },
      'presentations': _expectedConversationPresentations(
        ansiLine: ansiLine,
        markdownLine: markdownLine,
      ),
      'ansiLine': ansiLine,
      'line': markdownLine,
      'fallbackLine': markdownLine,
      'titles': <String>['提示词', '技能加载名', 'MCP titl...'],
    });
  });

  test(
    'Agent Bridge loads hidden resources without showing their names',
    () async {
      final DateTime now = DateTime.utc(2026, 8, 6);
      final AgentRouter router = AgentRouter(
        resourceStore: InMemoryResourceStore(<Resource>[
          Resource(
            id: 'hidden-prompt',
            type: ResourceType.prompt,
            title: 'Hidden prompt',
            content: 'Keep this prompt active.',
            hideInAgentConversation: true,
            pinned: true,
            createdAt: now,
            updatedAt: now,
          ),
          Resource(
            id: 'hidden-skill',
            type: ResourceType.skill,
            title: 'Hidden skill',
            content:
                '---\nname: hidden-skill\ndescription: Keep it loaded\n---\n\nInstructions',
            hideInAgentConversation: true,
            pinned: true,
            createdAt: now,
            updatedAt: now,
          ),
          Resource(
            id: 'visible-mcp',
            type: ResourceType.mcp,
            title: 'Visible MCP',
            content: '{"type":"stdio","command":"mcp"}',
            pinned: true,
            createdAt: now,
            updatedAt: now,
          ),
        ]),
      );

      final HttpResponseData response = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: '{"task":"load","source":"Codex"}',
        ),
      );
      final Map<String, Object?> active =
          response.json['active']! as Map<String, Object?>;

      expect(active['prompts'], hasLength(1));
      expect(active['skills'], hasLength(1));
      expect(active['mcps'], hasLength(1));
      expect(
        (active['prompts'] as List<Object?>).single,
        containsPair('title', 'Hidden prompt'),
      );
      expect(response.json['footer'], 'DingDong · ♠ Visible ...');
      final HttpResponseData hiddenLoad = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/agent/skills/load?id=hidden-skill',
        ),
      );
      expect(hiddenLoad.statusCode, 200);
      expect(hiddenLoad.json, isNot(contains('conversation')));
    },
  );

  test(
    'Skill delivery suppresses different artifacts that share one name',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 28);
      Resource skill(String id, String description) => Resource(
        id: id,
        type: ResourceType.skill,
        title: id,
        content: '---\nname: reviewer\ndescription: $description\n---\n\n# $id',
        createdAt: now,
        updatedAt: now,
      );
      final AgentRouter router = AgentRouter(
        resourceStore: InMemoryResourceStore(<Resource>[
          skill('reviewer-a', 'Review application code'),
          skill('reviewer-b', 'Review release documentation'),
        ]),
      );

      final ambiguous = await router.route(
        const HttpRequestData(method: 'GET', uri: '/skill?name=reviewer'),
      );
      expect(ambiguous.statusCode, 409);
      expect(ambiguous.json['candidateIds'], <Object?>[
        'reviewer-a',
        'reviewer-b',
      ]);

      final HttpResponseData bridge = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: '{"task":"review","expand":"all"}',
        ),
      );
      final Map<String, Object?> bridgeConversation =
          bridge.json['conversation']! as Map<String, Object?>;
      final Map<String, Object?> active =
          bridge.json['active']! as Map<String, Object?>;
      final Map<String, Object?> bridgeCapsule =
          bridgeConversation['capsule']! as Map<String, Object?>;
      final List<Map<String, Object?>> bridgeItems =
          (bridgeCapsule['items']! as List<Object?>)
              .cast<Map<String, Object?>>();
      expect(
        bridgeItems.map((Map<String, Object?> item) => item['title']).toSet(),
        isEmpty,
      );
      expect(active['skillConflicts'], <Object?>[
        <String, Object?>{
          'name': 'reviewer',
          'candidateIds': <String>['reviewer-a', 'reviewer-b'],
          'reason': 'different-artifacts-share-one-skill-name',
        },
      ]);

      final selected = await router.route(
        const HttpRequestData(method: 'GET', uri: '/skill?id=reviewer-b'),
      );
      expect(selected.statusCode, 409);
      expect(selected.json['candidateIds'], <Object?>[
        'reviewer-a',
        'reviewer-b',
      ]);
    },
  );

  test('Bridge reports why a managed native Skill is not dynamic', () async {
    final DateTime now = DateTime.utc(2026, 7, 28);
    final AgentRouter router = AgentRouter(
      resourceStore: InMemoryResourceStore(<Resource>[
        Resource(
          id: 'native-reviewer',
          type: ResourceType.skill,
          title: 'Native reviewer',
          content:
              '---\nname: reviewer\ndescription: Review application code\n---\n',
          skillDeliveryByAgent: const <String, SkillDeliveryMode>{
            'codex': SkillDeliveryMode.nativeProject,
          },
          createdAt: now,
          updatedAt: now,
        ),
      ]),
    );

    final HttpResponseData bridge = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/agent/bridge',
        body:
            '{"task":"review","source":"Codex","workspacePath":"/work/app","expand":"all"}',
      ),
    );

    final Map<String, Object?> active =
        bridge.json['active']! as Map<String, Object?>;
    expect(active['skills'], isEmpty);
    expect(active['skillSuppressions'], <Object?>[
      <String, Object?>{
        'resourceId': 'native-reviewer',
        'reason': 'nativeDelivery',
      },
    ]);
  });

  test('POST /agent/bridge stops returning a disabled global prompt', () async {
    final DateTime now = DateTime.utc(2026, 7, 12);
    final InMemoryResourceStore store = InMemoryResourceStore(<Resource>[
      Resource(
        id: 'global-prompt',
        type: ResourceType.prompt,
        title: 'Global response rule',
        content: 'Add a marker to every response.',
        activation: ResourceActivation.always,
        createdAt: now,
        updatedAt: now,
      ),
    ]);
    final AgentRouter router = AgentRouter(resourceStore: store);

    final enabled = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/agent/bridge',
        body: '{"task":"Answer the user"}',
      ),
    );
    expect(
      ((enabled.json['active'] as Map<String, Object?>)['prompts'] as List),
      hasLength(1),
    );

    final prompt = (await store.load()).single;
    await store.save(<Resource>[prompt.copyWith(enabled: false)]);
    final disabled = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/agent/bridge',
        body: '{"task":"Answer the user"}',
      ),
    );

    expect(
      ((disabled.json['active'] as Map<String, Object?>)['prompts'] as List),
      isEmpty,
    );
    expect(disabled.json['hash'], isNot(enabled.json['hash']));
  });

  test('POST /agent/bridge never auto-activates manual resources', () async {
    final DateTime now = DateTime.utc(2026, 7, 12);
    final AgentRouter router = AgentRouter(
      resourceStore: InMemoryResourceStore(<Resource>[
        Resource(
          id: 'manual-prompt',
          type: ResourceType.prompt,
          title: 'Release checklist',
          content: 'Only load this checklist manually.',
          activation: ResourceActivation.manual,
          createdAt: now,
          updatedAt: now,
        ),
      ]),
    );

    final response = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/agent/bridge',
        body: '{"task":"Use the release checklist"}',
      ),
    );
    final active = response.json['active'] as Map<String, Object?>;

    expect(active['prompts'], isEmpty);
  });

  test('POST /agent/bridge applies reusable project trigger groups', () async {
    final DateTime now = DateTime.utc(2026, 7, 16);
    final InMemoryResourceStore resources = InMemoryResourceStore(<Resource>[
      Resource(
        id: 'scoped',
        type: ResourceType.skill,
        title: 'DingDong skill',
        content:
            '---\nname: dingdong-skill\ndescription: Only use inside DingDong\n---\n',
        pinned: true,
        triggerGroupIds: const <String>['dingdong'],
        createdAt: now,
        updatedAt: now,
      ),
      Resource(
        id: 'global',
        type: ResourceType.skill,
        title: 'Global skill',
        content:
            '---\nname: global-skill\ndescription: Available everywhere\n---\n',
        pinned: true,
        createdAt: now,
        updatedAt: now,
      ),
    ]);
    final AgentRouter router = AgentRouter(
      resourceStore: resources,
      triggerGroupStore: InMemoryTriggerGroupStore(<TriggerGroup>[
        TriggerGroup(
          id: 'dingdong',
          name: 'DingDong projects',
          rules: <TriggerRule>[
            TriggerRule(
              field: TriggerRuleField.projectPath,
              operator: TriggerRuleOperator.contains,
              value: 'dingdong',
            ),
          ],
          createdAt: now,
          updatedAt: now,
        ),
      ]),
    );

    final outside = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/agent/bridge',
        body: '{"task":"work","workspacePath":"/workspace/other"}',
      ),
    );
    final inside = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/agent/bridge',
        body:
            '{"task":"work","workspacePath":"/workspace/dingdong","expand":"all"}',
      ),
    );

    List<Object?> skills(Map<String, Object?> json) =>
        (json['active'] as Map<String, Object?>)['skills'] as List<Object?>;
    expect(skills(outside.json), hasLength(1));
    expect(skills(inside.json), hasLength(2));
    expect(
      (inside.json['context']
          as Map<String, Object?>)['matchedTriggerGroupIds'],
      <Object?>['dingdong'],
    );
  });

  test(
    'source trigger groups route every resource type and Skill loading',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 16);
      final InMemoryResourceStore resources = InMemoryResourceStore(<Resource>[
        Resource(
          id: 'source-prompt',
          type: ResourceType.prompt,
          title: 'Codex prompt',
          content: 'Use the Codex checklist.',
          activation: ResourceActivation.always,
          triggerGroupIds: const <String>['codex-cursor'],
          createdAt: now,
          updatedAt: now,
        ),
        Resource(
          id: 'source-skill',
          type: ResourceType.skill,
          title: 'Codex skill',
          content:
              '---\nname: codex-skill\ndescription: Use from Codex\n---\n\n# Codex',
          activation: ResourceActivation.manual,
          triggerGroupIds: const <String>['codex-cursor'],
          createdAt: now,
          updatedAt: now,
        ),
        Resource(
          id: 'source-mcp',
          type: ResourceType.mcp,
          title: 'Codex MCP',
          content: '{"type":"stdio","command":"codex-mcp"}',
          activation: ResourceActivation.always,
          triggerGroupIds: const <String>['codex-cursor'],
          createdAt: now,
          updatedAt: now,
        ),
      ]);
      final AgentRouter router = AgentRouter(
        resourceStore: resources,
        triggerGroupStore: InMemoryTriggerGroupStore(<TriggerGroup>[
          TriggerGroup(
            id: 'codex-cursor',
            name: 'Codex and Cursor',
            rules: <TriggerRule>[
              TriggerRule(
                field: TriggerRuleField.source,
                operator: TriggerRuleOperator.equals,
                value: 'Codex',
              ),
              TriggerRule(
                field: TriggerRuleField.source,
                operator: TriggerRuleOperator.equals,
                value: 'Cursor',
              ),
            ],
            createdAt: now,
            updatedAt: now,
          ),
        ]),
      );

      final outside = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: '{"task":"work","source":"Claude Code"}',
        ),
      );
      final inside = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: '{"task":"work","source":"Codex","expand":"all"}',
        ),
      );

      List<Object?> active(Map<String, Object?> json, String type) =>
          (json['active'] as Map<String, Object?>)[type] as List<Object?>;
      expect(active(outside.json, 'prompts'), isEmpty);
      expect(active(outside.json, 'skills'), isEmpty);
      expect(active(outside.json, 'mcps'), isEmpty);
      expect(active(inside.json, 'prompts'), hasLength(1));
      expect(active(inside.json, 'skills'), hasLength(1));
      expect(active(inside.json, 'mcps'), hasLength(1));
      expect(
        (inside.json['context'] as Map<String, Object?>)['source'],
        'Codex',
      );

      final loadedInside = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/skill?id=source-skill&source=Cursor',
        ),
      );
      final loadedOutside = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/skill?id=source-skill&source=Claude%20Code',
        ),
      );
      expect(loadedInside.statusCode, 200);
      expect(loadedOutside.statusCode, 404);
    },
  );

  test(
    'dynamic Skill catalog and load enforce enabled state and workspace scope',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 28);
      final Directory temp = Directory.systemTemp.createTempSync(
        'dingdong-dynamic-skill-',
      );
      addTearDown(() => temp.deleteSync(recursive: true));
      final Directory package = Directory('${temp.path}/reviewer')
        ..createSync();
      const String document =
          '---\nname: reviewer\ndescription: Review DingDong changes\n---\n\n# Review\n\nRead `references/policy.md`.';
      File('${package.path}/SKILL.md').writeAsStringSync(document);
      File('${package.path}/references/policy.md')
        ..createSync(recursive: true)
        ..writeAsStringSync('Require tests.');
      final InMemoryResourceStore resources = InMemoryResourceStore(<Resource>[
        Resource(
          id: 'reviewer-id',
          type: ResourceType.skill,
          title: 'Reviewer',
          content: document,
          packagePath: package.path,
          activation: ResourceActivation.manual,
          triggerGroupIds: const <String>['dingdong'],
          createdAt: now,
          updatedAt: now,
        ),
      ]);
      final AgentRouter router = AgentRouter(
        resourceStore: resources,
        triggerGroupStore: InMemoryTriggerGroupStore(<TriggerGroup>[
          TriggerGroup(
            id: 'dingdong',
            name: 'DingDong',
            rules: <TriggerRule>[
              TriggerRule(
                field: TriggerRuleField.projectPath,
                operator: TriggerRuleOperator.contains,
                value: 'dingdong',
              ),
            ],
            createdAt: now,
            updatedAt: now,
          ),
        ]),
        now: () => now.add(const Duration(hours: 1)),
      );

      final outside = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: '{"task":"review","workspacePath":"/workspace/other"}',
        ),
      );
      final inside = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: '{"task":"unrelated","workspacePath":"/workspace/dingdong"}',
        ),
      );
      List<Object?> skills(HttpResponseData response) =>
          (response.json['active'] as Map<String, Object?>)['skills']
              as List<Object?>;
      expect(skills(outside), isEmpty);
      expect(skills(inside), <Object?>[
        <String, Object?>{
          'id': 'reviewer-id',
          'name': 'reviewer',
          'description': 'Review DingDong changes',
          'version': matches(RegExp(r'^[0-9a-f]{64}$')),
        },
      ]);

      final loaded = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/skill?name=reviewer&workspacePath=%2Fworkspace%2Fdingdong',
        ),
      );
      expect(loaded.statusCode, 200);
      final skill = loaded.json['skill'] as Map<String, Object?>;
      expect(skill['content'], document);
      expect(
        ((skill['package'] as Map<String, Object?>)['files'] as List<Object?>)
            .single,
        <String, Object?>{'path': 'references/policy.md', 'byteCount': 14},
      );
      expect((await resources.load()).single.usageCount, 1);

      final file = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri:
              '/agent/skills/file?name=reviewer&path=references%2Fpolicy.md&workspacePath=%2Fworkspace%2Fdingdong',
        ),
      );
      expect(file.statusCode, 200);
      expect(
        (file.json['file'] as Map<String, Object?>)['content'],
        'Require tests.',
      );
      final escaped = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri:
              '/agent/skills/file?name=reviewer&path=..%2Fsecret&workspacePath=%2Fworkspace%2Fdingdong',
        ),
      );
      expect(escaped.statusCode, 400);

      final outOfScopeLoad = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/skill?name=reviewer&workspacePath=%2Fworkspace%2Fother',
        ),
      );
      expect(outOfScopeLoad.statusCode, 404);

      final resource = (await resources.load()).single;
      await resources.save(<Resource>[resource.copyWith(enabled: false)]);
      final disabledLoad = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/skill?name=reviewer&workspacePath=%2Fworkspace%2Fdingdong',
        ),
      );
      expect(disabledLoad.statusCode, 404);
      final disabledCatalog = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: '{"task":"review","workspacePath":"/workspace/dingdong"}',
        ),
      );
      expect(skills(disabledCatalog), isEmpty);
    },
  );

  test(
    'Agent API creates and updates project trigger groups for scoped resources',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 19);
      final InMemoryResourceStore resources = InMemoryResourceStore();
      final InMemoryTriggerGroupStore groups = InMemoryTriggerGroupStore();
      final AgentRouter router = AgentRouter(
        resourceStore: resources,
        triggerGroupStore: groups,
        idGenerator: () => 'checkout-scope',
        now: () => now,
      );

      final rejectedUnknownScope = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/library',
          body:
              '{"type":"prompt","title":"Broken policy","content":"Must not save","triggerGroupIds":["missing-scope"]}',
        ),
      );

      final createdGroup = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/library/trigger-groups',
          body:
              '{"name":"Checkout","rules":[{"field":"projectPath","operator":"contains","value":"/checkout/"},{"field":"repositoryUrl","operator":"equals","value":"https://github.com/acme/checkout.git"}]}',
        ),
      );
      final createdResource = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/library',
          body:
              '{"type":"prompt","title":"SKU sku-pro policy","content":"Check region and effective date before changing price.","tags":["sku:sku-pro","policy"],"triggerGroupIds":["checkout-scope"],"activation":"always"}',
        ),
      );
      final rejectedUnknownScopePatch = await router.route(
        const HttpRequestData(
          method: 'PATCH',
          uri: '/library/checkout-scope',
          body: '{"triggerGroupIds":["missing-scope"]}',
        ),
      );
      final listed = await router.route(
        const HttpRequestData(method: 'GET', uri: '/library/trigger-groups'),
      );
      final capabilities = await router.route(
        const HttpRequestData(method: 'GET', uri: '/agent/capabilities'),
      );

      expect(rejectedUnknownScope.statusCode, 400);
      expect(
        rejectedUnknownScope.json['message'],
        'Unknown trigger group IDs: missing-scope',
      );
      expect(createdGroup.statusCode, 201);
      expect(createdResource.statusCode, 201);
      expect(rejectedUnknownScopePatch.statusCode, 400);
      expect(listed.statusCode, 200);
      expect(listed.json['groups'], hasLength(1));
      final group =
          (listed.json['groups'] as List<Object?>).single
              as Map<String, Object?>;
      expect(group['id'], 'checkout-scope');
      expect(group['name'], 'Checkout');
      expect(group['rules'], hasLength(2));
      expect(
        capabilities.json['features'],
        contains('triggerGroupConfiguration'),
      );
      expect(
        capabilities.json['endpoints'],
        contains(
          predicate<Map<String, Object?>>(
            (Map<String, Object?> endpoint) =>
                endpoint['method'] == 'POST' &&
                endpoint['path'] == '/library/trigger-groups',
          ),
        ),
      );

      final updated = await router.route(
        const HttpRequestData(
          method: 'PATCH',
          uri: '/library/trigger-groups/checkout-scope',
          body:
              '{"name":"Checkout production","rules":[{"field":"repositoryUrl","operator":"equals","value":"https://github.com/acme/checkout.git"}]}',
        ),
      );
      expect(updated.statusCode, 200);
      expect(
        (updated.json['group'] as Map<String, Object?>)['name'],
        'Checkout production',
      );

      final outside = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body:
              '{"task":"change sku-pro price","workspacePath":"/work/checkout/","repositoryUrl":"https://github.com/acme/other.git","expand":"prompts"}',
        ),
      );
      final inside = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body:
              '{"task":"change sku-pro price","repositoryUrl":"https://github.com/acme/checkout.git","expand":"prompts"}',
        ),
      );
      List<Object?> prompts(Map<String, Object?> json) =>
          (json['active'] as Map<String, Object?>)['prompts'] as List<Object?>;
      expect(prompts(outside.json), isEmpty);
      expect(prompts(inside.json), hasLength(1));
    },
  );

  test('Agent API installs an online Skill idempotently', () async {
    final Directory temp = Directory.systemTemp.createTempSync(
      'dingdong-http-skill-',
    );
    addTearDown(() => temp.deleteSync(recursive: true));
    final Directory package = Directory('${temp.path}/reviewer')..createSync();
    const String document =
        '---\nname: reviewer\ndescription: Review checkout changes\n---\n\n# Review';
    File('${package.path}/SKILL.md').writeAsStringSync(document);
    File('${package.path}/reference.md').writeAsStringSync('policy');
    final _UnmodifiableLoadResourceStore resources =
        _UnmodifiableLoadResourceStore();
    final AgentRouter router = AgentRouter(
      resourceStore: resources,
      skillPackageInstaller: _StaticSkillInstaller(package, document),
      idGenerator: () => 'reviewer-resource',
      now: () => DateTime.utc(2026, 7, 21),
    );
    const String body =
        '{"source":"https://github.com/acme/skills/tree/main/reviewer","title":"Checkout reviewer"}';

    final created = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/library/skills/install',
        body: body,
      ),
    );
    final updated = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/library/skills/install',
        body: body,
      ),
    );

    expect(created.statusCode, 201);
    expect(created.json['status'], 'created');
    expect(updated.statusCode, 200);
    expect(updated.json['status'], 'updated');
    expect(await resources.load(), hasLength(1));
    final Resource resource = (await resources.load()).single;
    expect(resource.type, ResourceType.skill);
    expect(resource.content, document);
    expect(resource.enabled, isFalse);
    expect(
      resource.updateUrl,
      'https://github.com/acme/skills/tree/main/reviewer',
    );
    expect(resource.packagePath, package.path);
  });

  test(
    'staged local Skill installation preserves its original source',
    () async {
      final Directory temp = Directory.systemTemp.createTempSync(
        'dingdong-http-staged-skill-',
      );
      addTearDown(() => temp.deleteSync(recursive: true));
      final Directory package = Directory('${temp.path}/local-probe')
        ..createSync();
      const String document =
          '---\n'
          'name: local-probe\n'
          'description: Use when testing local Skill sources.\n'
          '---\n\n'
          '# Local Probe';
      File('${package.path}/SKILL.md').writeAsStringSync(document);
      final _UnmodifiableLoadResourceStore resources =
          _UnmodifiableLoadResourceStore();
      final AgentRouter router = AgentRouter(
        resourceStore: resources,
        skillPackageInstaller: _StaticSkillInstaller(package, document),
        idGenerator: () => 'local-probe-resource',
        now: () => DateTime.utc(2026, 7, 21),
      );

      final installed = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/library/skills/install',
          body:
              '{"source":"file:///tmp/dingdong-staged/local-probe",'
              '"sourceReference":"/Users/example/Documents/local-probe"}',
        ),
      );

      expect(installed.statusCode, 201);
      expect(
        (await resources.load()).single.updateUrl,
        'file:///Users/example/Documents/local-probe',
      );
    },
  );

  test('Agent API upserts one exact project trigger group', () async {
    final InMemoryTriggerGroupStore groups = InMemoryTriggerGroupStore();
    final AgentRouter router = AgentRouter(
      triggerGroupStore: groups,
      idGenerator: () => 'checkout-scope',
      now: () => DateTime.utc(2026, 7, 21),
    );

    final created = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/library/trigger-groups/upsert',
        body:
            '{"name":"Checkout","projectPath":"/work/checkout","repositoryUrl":"https://github.com/acme/checkout.git"}',
      ),
    );
    final updated = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/library/trigger-groups/upsert',
        body: '{"name":" checkout ","projectPath":"/work/checkout-v2"}',
      ),
    );

    expect(created.statusCode, 201);
    expect(updated.statusCode, 200);
    expect(await groups.load(), hasLength(1));
    final TriggerGroup group = (await groups.load()).single;
    expect(group.id, 'checkout-scope');
    expect(group.rules, hasLength(1));
    expect(group.rules.single.field, TriggerRuleField.projectPath);
    expect(group.rules.single.operator, TriggerRuleOperator.equals);
    expect(group.rules.single.value, '/work/checkout-v2');
  });

  test('Agent API upserts a source trigger group', () async {
    final InMemoryTriggerGroupStore groups = InMemoryTriggerGroupStore();
    final AgentRouter router = AgentRouter(
      triggerGroupStore: groups,
      idGenerator: () => 'codex-scope',
      now: () => DateTime.utc(2026, 7, 21),
    );

    final response = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/library/trigger-groups/upsert',
        body: '{"name":"Codex","source":"Codex"}',
      ),
    );

    expect(response.statusCode, 201);
    final TriggerGroup group = (await groups.load()).single;
    expect(group.rules.single.field, TriggerRuleField.source);
    expect(group.rules.single.operator, TriggerRuleOperator.equals);
    expect(group.rules.single.value, 'Codex');
  });

  test(
    'Bridge resolves and normalizes repository scope from workspace',
    () async {
      final Directory project = Directory.systemTemp.createTempSync(
        'dingdong-repository-scope-',
      );
      final Directory unrelated = Directory.systemTemp.createTempSync(
        'dingdong-unrelated-scope-',
      );
      addTearDown(() => project.deleteSync(recursive: true));
      addTearDown(() => unrelated.deleteSync(recursive: true));
      expect(
        (await Process.run('git', <String>[
          'init',
        ], workingDirectory: project.path)).exitCode,
        0,
      );
      expect(
        (await Process.run('git', <String>[
          'remote',
          'add',
          'origin',
          'git@github.com:acme/checkout.git',
        ], workingDirectory: project.path)).exitCode,
        0,
      );
      final DateTime now = DateTime.utc(2026, 8, 18);
      final InMemoryResourceStore resources = InMemoryResourceStore(<Resource>[
        Resource(
          id: 'repository-policy',
          type: ResourceType.prompt,
          title: 'Repository policy',
          content: 'Apply only in the checkout repository.',
          activation: ResourceActivation.always,
          triggerGroupIds: const <String>['checkout-repository'],
          createdAt: now,
          updatedAt: now,
        ),
      ]);
      final InMemoryTriggerGroupStore groups = InMemoryTriggerGroupStore(
        <TriggerGroup>[
          TriggerGroup(
            id: 'checkout-repository',
            name: 'Checkout repository',
            rules: <TriggerRule>[
              TriggerRule(
                field: TriggerRuleField.repositoryUrl,
                operator: TriggerRuleOperator.equals,
                value: 'https://github.com/acme/checkout',
              ),
            ],
            createdAt: now,
            updatedAt: now,
          ),
        ],
      );
      final AgentRouter router = AgentRouter(
        resourceStore: resources,
        triggerGroupStore: groups,
        now: () => now,
      );

      final HttpResponseData matching = await router.route(
        HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: jsonEncode(<String, Object?>{
            'task': 'review checkout',
            'workspacePath': project.path,
            'source': 'Pi',
            'expand': 'all',
          }),
        ),
      );
      final HttpResponseData nonMatching = await router.route(
        HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: jsonEncode(<String, Object?>{
            'task': 'review checkout',
            'workspacePath': unrelated.path,
            'source': 'Pi',
          }),
        ),
      );

      expect(matching.statusCode, 200);
      expect(
        (matching.json['context'] as Map<String, Object?>)['repositoryUrl'],
        'git@github.com:acme/checkout.git',
      );
      expect(
        (matching.json['context']
            as Map<String, Object?>)['matchedTriggerGroupIds'],
        <String>['checkout-repository'],
      );
      expect(
        ((matching.json['active'] as Map<String, Object?>)['prompts'] as List),
        hasLength(1),
      );
      expect(
        ((nonMatching.json['active'] as Map<String, Object?>)['prompts']
            as List),
        isEmpty,
      );
    },
  );

  test('concurrent trigger-group writes preserve both API requests', () async {
    final InMemoryTriggerGroupStore groups = InMemoryTriggerGroupStore();
    var nextId = 0;
    final AgentRouter router = AgentRouter(
      triggerGroupStore: groups,
      idGenerator: () => 'scope-${++nextId}',
      now: () => DateTime.utc(2026, 8, 18),
    );

    final List<HttpResponseData>
    responses = await Future.wait(<Future<HttpResponseData>>[
      router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/library/trigger-groups',
          body:
              '{"name":"Codex","rules":[{"field":"source","operator":"equals","value":"Codex"}]}',
        ),
      ),
      router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/library/trigger-groups',
          body:
              '{"name":"Pi","rules":[{"field":"source","operator":"equals","value":"Pi"}]}',
        ),
      ),
    ]);

    expect(
      responses.map((HttpResponseData response) => response.statusCode),
      everyElement(201),
    );
    expect(
      (await groups.load()).map((TriggerGroup group) => group.name).toSet(),
      <String>{'Codex', 'Pi'},
    );
  });

  test(
    'trigger-group updates do not overwrite a concurrent resource mutation',
    () async {
      final Directory firstProject = Directory.systemTemp.createTempSync(
        'dingdong-scope-first-',
      );
      final Directory secondProject = Directory.systemTemp.createTempSync(
        'dingdong-scope-second-',
      );
      addTearDown(() => firstProject.deleteSync(recursive: true));
      addTearDown(() => secondProject.deleteSync(recursive: true));
      final DateTime now = DateTime.utc(2026, 8, 18);
      final InMemoryResourceStore resources = InMemoryResourceStore(<Resource>[
        Resource(
          id: 'reviewer',
          type: ResourceType.skill,
          title: 'Reviewer',
          content:
              '---\nname: reviewer\ndescription: Original description\n---\n',
          strictProjectSkill: true,
          triggerGroupIds: const <String>['project'],
          skillProjectPaths: <String>[firstProject.path],
          createdAt: now,
          updatedAt: now,
        ),
      ]);
      final InMemoryTriggerGroupStore groups = InMemoryTriggerGroupStore(
        <TriggerGroup>[
          TriggerGroup(
            id: 'project',
            name: 'Project',
            rules: <TriggerRule>[
              TriggerRule(
                field: TriggerRuleField.projectPath,
                operator: TriggerRuleOperator.equals,
                value: firstProject.path,
              ),
            ],
            createdAt: now,
            updatedAt: now,
          ),
        ],
      );
      final AgentRouter router = AgentRouter(
        resourceStore: resources,
        triggerGroupStore: groups,
        now: () => now.add(const Duration(minutes: 1)),
      );
      final Completer<void> resourceRead = Completer<void>();
      final Completer<void> releaseResourceWrite = Completer<void>();

      final Future<void> editResource = resources.exclusiveMutation(() async {
        final List<Resource> current = await resources.load();
        resourceRead.complete();
        await releaseResourceWrite.future;
        await resources.save(<Resource>[
          current.single.copyWith(
            content:
                '---\nname: reviewer\ndescription: Updated description\n---\n',
          ),
        ]);
      });
      await resourceRead.future;
      final Future<HttpResponseData> moveScope = router.route(
        HttpRequestData(
          method: 'PATCH',
          uri: '/library/trigger-groups/project',
          body: jsonEncode(<String, Object?>{
            'rules': <Object?>[
              <String, Object?>{
                'field': 'projectPath',
                'operator': 'equals',
                'value': secondProject.path,
              },
            ],
          }),
        ),
      );
      await Future<void>.delayed(const Duration(milliseconds: 20));
      releaseResourceWrite.complete();

      await editResource;
      expect((await moveScope).statusCode, 200);
      final Resource result = (await resources.load()).single;
      expect(result.content, contains('Updated description'));
      expect(result.skillProjectPaths, <String>[
        secondProject.resolveSymbolicLinksSync(),
      ]);
    },
  );

  test(
    'an interrupted scope transaction is recovered before the next write',
    () async {
      final Directory directory = Directory.systemTemp.createTempSync(
        'dingdong-scope-transaction-',
      );
      final Directory firstProject = Directory('${directory.path}/first')
        ..createSync();
      final Directory secondProject = Directory('${directory.path}/second')
        ..createSync();
      addTearDown(() => directory.deleteSync(recursive: true));
      final String firstPath = firstProject.resolveSymbolicLinksSync();
      final String secondPath = secondProject.resolveSymbolicLinksSync();
      final ResourceRepository baseResources = ResourceRepository(
        ResourceFileService(File('${directory.path}/resources.json')),
      );
      final TriggerGroupRepository groups = TriggerGroupRepository(
        TriggerGroupFileService(File('${directory.path}/trigger-groups.json')),
      );
      final DateTime now = DateTime.utc(2026, 8, 18);
      await baseResources.save(<Resource>[
        Resource(
          id: 'reviewer',
          type: ResourceType.skill,
          title: 'Reviewer',
          content:
              '---\nname: reviewer\ndescription: Review one project\n---\n',
          strictProjectSkill: true,
          triggerGroupIds: const <String>['project'],
          skillProjectPaths: <String>[firstPath],
          createdAt: now,
          updatedAt: now,
        ),
      ]);
      await groups.save(<TriggerGroup>[
        TriggerGroup(
          id: 'project',
          name: 'Project',
          rules: <TriggerRule>[
            TriggerRule(
              field: TriggerRuleField.projectPath,
              operator: TriggerRuleOperator.equals,
              value: firstPath,
            ),
          ],
          createdAt: now,
          updatedAt: now,
        ),
      ]);
      final _FailingAfterWriteResourceStore interruptedResources =
          _FailingAfterWriteResourceStore(baseResources);
      final AgentRouter interrupted = AgentRouter(
        resourceStore: interruptedResources,
        triggerGroupStore: groups,
        now: () => now.add(const Duration(minutes: 1)),
      );

      final HttpResponseData failed = await interrupted.route(
        HttpRequestData(
          method: 'PATCH',
          uri: '/library/trigger-groups/project',
          body: jsonEncode(<String, Object?>{
            'rules': <Object?>[
              <String, Object?>{
                'field': 'projectPath',
                'operator': 'equals',
                'value': secondPath,
              },
            ],
          }),
        ),
      );
      expect(failed.statusCode, 400, reason: failed.json.toString());
      expect(interruptedResources.saveCount, 2, reason: failed.json.toString());
      expect((await baseResources.load()).single.skillProjectPaths, <String>[
        secondPath,
      ]);

      final AgentRouter recovered = AgentRouter(
        resourceStore: baseResources,
        triggerGroupStore: groups,
        idGenerator: () => 'codex',
        now: () => now.add(const Duration(minutes: 2)),
      );
      final HttpResponseData nextWrite = await recovered.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/library/trigger-groups',
          body:
              '{"name":"Codex","rules":[{"field":"source","operator":"equals","value":"Codex"}]}',
        ),
      );

      expect(nextWrite.statusCode, 201);
      expect((await baseResources.load()).single.skillProjectPaths, <String>[
        firstPath,
      ]);
      expect(
        (await groups.load())
            .singleWhere((TriggerGroup group) => group.id == 'project')
            .rules
            .single
            .value,
        firstPath,
      );
    },
  );

  test('strict Skill scope binds only exact existing project paths', () async {
    final Directory project = Directory.systemTemp.createTempSync(
      'dingdong-scope-',
    );
    addTearDown(() => project.deleteSync(recursive: true));
    final DateTime now = DateTime.utc(2026, 7, 21);
    final _UnmodifiableLoadResourceStore
    resources = _UnmodifiableLoadResourceStore(<Resource>[
      Resource(
        id: 'reviewer',
        type: ResourceType.skill,
        title: 'Reviewer',
        content:
            '---\nname: reviewer\ndescription: Review checkout changes\n---\n',
        enabled: false,
        createdAt: now,
        updatedAt: now,
      ),
    ]);
    final InMemoryTriggerGroupStore groups = InMemoryTriggerGroupStore(
      <TriggerGroup>[
        TriggerGroup(
          id: 'checkout',
          name: 'Checkout',
          rules: <TriggerRule>[
            TriggerRule(
              field: TriggerRuleField.projectPath,
              operator: TriggerRuleOperator.equals,
              value: project.path,
            ),
          ],
          createdAt: now,
          updatedAt: now,
        ),
        TriggerGroup(
          id: 'broad',
          name: 'Broad checkout',
          rules: <TriggerRule>[
            TriggerRule(
              field: TriggerRuleField.projectPath,
              operator: TriggerRuleOperator.contains,
              value: 'checkout',
            ),
          ],
          createdAt: now,
          updatedAt: now,
        ),
      ],
    );
    final AgentRouter router = AgentRouter(
      resourceStore: resources,
      triggerGroupStore: groups,
      now: () => now.add(const Duration(minutes: 1)),
    );

    final rejected = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/library/reviewer/scope',
        body: '{"triggerGroupIds":["broad"],"strictProjectSkill":true}',
      ),
    );
    final bound = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/library/reviewer/scope',
        body: '{"triggerGroupIds":["checkout"],"strictProjectSkill":true}',
      ),
    );

    expect(rejected.statusCode, 400);
    expect(rejected.json['message'], contains('exact absolute projectPath'));
    expect(bound.statusCode, 200);
    expect((await resources.load()).single.triggerGroupIds, <String>[
      'checkout',
    ]);
    final String resolvedProjectPath = await project.resolveSymbolicLinks();
    expect((await resources.load()).single.skillProjectPaths, <String>[
      resolvedProjectPath,
    ]);
    expect((await resources.load()).single.enabled, isTrue);
    expect((await resources.load()).single.strictProjectSkill, isTrue);
    expect(
      (bound.json['item'] as Map<String, Object?>)['skillProjectPaths'],
      <String>[resolvedProjectPath],
    );
    expect(
      (bound.json['item'] as Map<String, Object?>)['strictProjectSkill'],
      isTrue,
    );
  });

  test(
    'strict Skill trigger groups reject broadening and refresh exact paths',
    () async {
      final Directory firstProject = Directory.systemTemp.createTempSync(
        'dingdong-strict-first-',
      );
      final Directory secondProject = Directory.systemTemp.createTempSync(
        'dingdong-strict-second-',
      );
      addTearDown(() => firstProject.deleteSync(recursive: true));
      addTearDown(() => secondProject.deleteSync(recursive: true));
      final DateTime now = DateTime.utc(2026, 7, 29);
      final String firstPath = firstProject.resolveSymbolicLinksSync();
      final String secondPath = secondProject.resolveSymbolicLinksSync();
      final InMemoryResourceStore resources = InMemoryResourceStore(<Resource>[
        Resource(
          id: 'reviewer',
          type: ResourceType.skill,
          title: 'Reviewer',
          content:
              '---\nname: reviewer\ndescription: Review one project\n---\n',
          strictProjectSkill: true,
          triggerGroupIds: const <String>['project'],
          skillProjectPaths: <String>[firstPath],
          createdAt: now,
          updatedAt: now,
        ),
      ]);
      final InMemoryTriggerGroupStore groups = InMemoryTriggerGroupStore(
        <TriggerGroup>[
          TriggerGroup(
            id: 'project',
            name: 'Project',
            rules: <TriggerRule>[
              TriggerRule(
                field: TriggerRuleField.projectPath,
                operator: TriggerRuleOperator.equals,
                value: firstPath,
              ),
            ],
            createdAt: now,
            updatedAt: now,
          ),
        ],
      );
      final AgentRouter router = AgentRouter(
        resourceStore: resources,
        triggerGroupStore: groups,
        now: () => now.add(const Duration(minutes: 1)),
      );

      final broadened = await router.route(
        const HttpRequestData(
          method: 'PATCH',
          uri: '/library/trigger-groups/project',
          body:
              '{"rules":[{"field":"projectPath","operator":"contains","value":"dingdong"}]}',
        ),
      );
      final moved = await router.route(
        HttpRequestData(
          method: 'PATCH',
          uri: '/library/trigger-groups/project',
          body: jsonEncode(<String, Object?>{
            'rules': <Object?>[
              <String, Object?>{
                'field': 'projectPath',
                'operator': 'equals',
                'value': secondPath,
              },
            ],
          }),
        ),
      );

      expect(broadened.statusCode, 400);
      expect(broadened.json['message'], contains('strict project Skill'));
      expect(moved.statusCode, 200);
      expect((await resources.load()).single.skillProjectPaths, <String>[
        secondPath,
      ]);
    },
  );

  test(
    'MCP write workflow exposes a scoped Skill only through dynamic loading',
    () async {
      final Directory temp = Directory.systemTemp.createTempSync(
        'dingdong-scoped-workflow-',
      );
      addTearDown(() => temp.deleteSync(recursive: true));
      final Directory package = Directory('${temp.path}/source/reviewer')
        ..createSync(recursive: true);
      final Directory project = Directory('${temp.path}/project')..createSync();
      final Directory globalSkills = Directory('${temp.path}/global-skills');
      const String document =
          '---\nname: reviewer\ndescription: Review checkout changes\n---\n';
      File('${package.path}/SKILL.md').writeAsStringSync(document);
      File('${package.path}/scripts/check.dart')
        ..createSync(recursive: true)
        ..writeAsStringSync('void main() {}');
      final InMemoryResourceStore baseResources = InMemoryResourceStore();
      final ResourceStore resources = SynchronizedResourceStore(
        baseResources,
        AgentResourceSynchronizer(
          packageRoot: Directory('${temp.path}/managed-packages'),
          skillRoots: <Directory>[globalSkills],
          projectSkillRoots: <String>['.agents/skills'],
          mcpTargets: const <AgentMcpTarget>[],
          managedStateFile: File('${temp.path}/sync-state.json'),
          skillPackageInstaller: _StaticSkillInstaller(package, document),
        ),
      );
      final InMemoryTriggerGroupStore groups = InMemoryTriggerGroupStore();
      var nextId = 0;
      final AgentRouter router = AgentRouter(
        resourceStore: resources,
        triggerGroupStore: groups,
        skillPackageInstaller: _StaticSkillInstaller(package, document),
        idGenerator: () => 'generated-${++nextId}',
        now: () => DateTime.utc(2026, 7, 21),
      );

      final installed = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/library/skills/install',
          body:
              '{"source":"https://github.com/acme/skills/tree/main/reviewer"}',
        ),
      );
      expect(installed.statusCode, 201);
      expect(Directory('${globalSkills.path}/reviewer').existsSync(), isFalse);

      final scoped = await router.route(
        HttpRequestData(
          method: 'POST',
          uri: '/library/trigger-groups/upsert',
          body: jsonEncode(<String, Object?>{
            'name': 'Checkout',
            'projectPath': project.path,
          }),
        ),
      );
      final String resourceId =
          (installed.json['item'] as Map<String, Object?>)['id']! as String;
      final String groupId =
          (scoped.json['group'] as Map<String, Object?>)['id']! as String;
      final bound = await router.route(
        HttpRequestData(
          method: 'POST',
          uri: '/library/$resourceId/scope',
          body: jsonEncode(<String, Object?>{
            'triggerGroupIds': <String>[groupId],
            'strictProjectSkill': true,
          }),
        ),
      );

      expect(bound.statusCode, 200);
      expect(Directory('${globalSkills.path}/reviewer').existsSync(), isFalse);
      final String resolvedProject = await project.resolveSymbolicLinks();
      expect(
        File('$resolvedProject/.agents/skills/reviewer/SKILL.md').existsSync(),
        isFalse,
      );
      expect(
        File(
          '$resolvedProject/.agents/skills/reviewer/scripts/check.dart',
        ).existsSync(),
        isFalse,
      );

      final matchingBridge = await router.route(
        HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: jsonEncode(<String, Object?>{
            'task': 'review',
            'workspacePath': resolvedProject,
          }),
        ),
      );
      final unrelatedBridge = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bridge',
          body: '{"task":"review","workspacePath":"/unrelated"}',
        ),
      );
      List<Object?> candidates(HttpResponseData response) =>
          (response.json['active'] as Map<String, Object?>)['skills']
              as List<Object?>;
      expect(
        candidates(matchingBridge),
        hasLength(1),
        reason:
            'bridge=${matchingBridge.json} resources=${(await resources.load()).map((Resource item) => item.toApiJson()).toList()} groups=${(await groups.load()).map((TriggerGroup group) => group.toJson()).toList()}',
      );
      expect(candidates(unrelatedBridge), isEmpty);

      final matchingLoad = await router.route(
        HttpRequestData(
          method: 'GET',
          uri: Uri(
            path: '/agent/skills/load',
            queryParameters: <String, String>{
              'name': 'reviewer',
              'workspacePath': resolvedProject,
            },
          ).toString(),
        ),
      );
      final unrelatedLoad = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/agent/skills/load?name=reviewer&workspacePath=%2Funrelated',
        ),
      );
      expect(matchingLoad.statusCode, 200);
      expect(
        (matchingLoad.json['skill'] as Map<String, Object?>)['content'],
        document,
      );
      final Map<String, Object?> footerMark =
          matchingLoad.json['footerMark']! as Map<String, Object?>;
      expect(
        matchingBridge.json['footer'],
        endsWith(' · ${footerMark['from']}'),
      );
      expect(footerMark['from'], startsWith('♦ '));
      expect(footerMark['to'], '${footerMark['from']}*');
      expect(
        (matchingLoad.json['skill'] as Map<String, Object?>)['id'],
        resourceId,
      );
      expect(unrelatedLoad.statusCode, 404);
    },
  );

  test('deleting a trigger group detaches it from resources', () async {
    final DateTime now = DateTime.utc(2026, 7, 19);
    final InMemoryResourceStore resources = InMemoryResourceStore(<Resource>[
      Resource(
        id: 'policy',
        type: ResourceType.prompt,
        title: 'Policy',
        content: 'Policy body',
        triggerGroupIds: const <String>['checkout', 'shared'],
        createdAt: now,
        updatedAt: now,
      ),
      Resource(
        id: 'reviewer',
        type: ResourceType.skill,
        title: 'Reviewer',
        content:
            '---\nname: reviewer\ndescription: Review checkout changes\n---\n',
        strictProjectSkill: true,
        triggerGroupIds: const <String>['checkout'],
        skillProjectPaths: const <String>['/work/checkout'],
        createdAt: now,
        updatedAt: now,
      ),
    ]);
    final InMemoryTriggerGroupStore groups = InMemoryTriggerGroupStore(
      <TriggerGroup>[
        TriggerGroup(
          id: 'checkout',
          name: 'Checkout',
          rules: <TriggerRule>[
            TriggerRule(
              field: TriggerRuleField.projectPath,
              operator: TriggerRuleOperator.contains,
              value: 'checkout',
            ),
          ],
          createdAt: now,
          updatedAt: now,
        ),
      ],
    );
    final AgentRouter router = AgentRouter(
      resourceStore: resources,
      triggerGroupStore: groups,
      now: () => now.add(const Duration(minutes: 1)),
    );

    final response = await router.route(
      const HttpRequestData(
        method: 'DELETE',
        uri: '/library/trigger-groups/checkout',
      ),
    );

    expect(response.statusCode, 200);
    expect(await groups.load(), isEmpty);
    final List<Resource> detached = await resources.load();
    expect(
      detached
          .singleWhere((Resource item) => item.id == 'policy')
          .triggerGroupIds,
      <String>['shared'],
    );
    final Resource skill = detached.singleWhere(
      (Resource item) => item.id == 'reviewer',
    );
    expect(skill.triggerGroupIds, isEmpty);
    expect(skill.skillProjectPaths, isEmpty);
    expect(skill.strictProjectSkill, isTrue);
    expect(skill.enabled, isFalse);
    final bridge = await router.route(
      const HttpRequestData(
        method: 'POST',
        uri: '/agent/bridge',
        body: '{"task":"review","workspacePath":"/work/checkout"}',
      ),
    );
    expect((bridge.json['active'] as Map<String, Object?>)['skills'], isEmpty);
    final load = await router.route(
      const HttpRequestData(
        method: 'GET',
        uri:
            '/agent/skills/load?name=reviewer&workspacePath=%2Fwork%2Fcheckout',
      ),
    );
    expect(load.statusCode, 404);
    expect(
      detached.singleWhere((Resource item) => item.id == 'policy').updatedAt,
      now.add(const Duration(minutes: 1)),
    );
  });

  test(
    'tracked full reads increment usage while ordinary reads do not',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 13);
      final _UnmodifiableLoadResourceStore store =
          _UnmodifiableLoadResourceStore(<Resource>[
            Resource(
              id: 'skill-1',
              type: ResourceType.skill,
              title: 'Review skill',
              content: 'Review carefully.',
              createdAt: now,
              updatedAt: now,
            ),
          ]);
      final AgentRouter router = AgentRouter(
        resourceStore: store,
        now: () => now.add(const Duration(minutes: 5)),
      );

      await router.route(
        const HttpRequestData(method: 'GET', uri: '/library/skill-1'),
      );
      final tracked = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/library/skill-1?mode=full&trackUsage=true',
        ),
      );

      expect((await store.load()).single.usageCount, 1);
      expect((tracked.json['item'] as Map<String, Object?>)['usageCount'], 1);
    },
  );

  test(
    'library groups, patch, export, and delete preserve the public contract',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 12);
      final _UnmodifiableLoadResourceStore store =
          _UnmodifiableLoadResourceStore(<Resource>[
            Resource(
              id: 'resource-1',
              type: ResourceType.prompt,
              group: 'Release',
              title: 'Release prompt',
              content: 'Original',
              createdAt: now,
              updatedAt: now,
            ),
          ]);
      final AgentRouter router = AgentRouter(resourceStore: store);

      final groups = await router.route(
        const HttpRequestData(method: 'GET', uri: '/library/groups'),
      );
      final updated = await router.route(
        const HttpRequestData(
          method: 'PATCH',
          uri: '/library/resource-1',
          body:
              '{"title":"Updated prompt","pinned":true,"triggerGroupIds":["release-project"]}',
        ),
      );
      final exported = await router.route(
        const HttpRequestData(method: 'GET', uri: '/library/export'),
      );
      final deleted = await router.route(
        const HttpRequestData(method: 'DELETE', uri: '/library/resource-1'),
      );

      expect((groups.json['groups'] as List<Object?>), hasLength(1));
      expect(
        (updated.json['item'] as Map<String, Object?>)['title'],
        'Updated prompt',
      );
      expect(
        (updated.json['item'] as Map<String, Object?>)['triggerGroupIds'],
        <Object?>['release-project'],
      );
      expect((exported.json['items'] as List<Object?>), hasLength(1));
      expect(deleted.json['status'], 'deleted');
      expect(await store.load(), isEmpty);
    },
  );

  test(
    'library export returns all items with usage and duplicate analysis',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 13);
      final List<Resource> resources = List<Resource>.generate(
        550,
        (int index) => Resource(
          id: 'resource-$index',
          type: index.isEven ? ResourceType.prompt : ResourceType.skill,
          title: 'Resource $index',
          content: index == 0 || index == 2 ? 'duplicate body' : 'body $index',
          usageCount: index == 0 ? 3 : 0,
          createdAt: now,
          updatedAt: now,
        ),
      );
      final AgentRouter router = AgentRouter(
        resourceStore: InMemoryResourceStore(resources),
        now: () => now,
      );

      final all = await router.route(
        const HttpRequestData(method: 'GET', uri: '/library/export'),
      );
      final selected = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/library/export?type=skill&ids=resource-1,resource-3',
        ),
      );

      expect(all.json['schemaVersion'], 2);
      expect(all.json['items'] as List<Object?>, hasLength(550));
      expect(
        (all.json['analysis'] as Map<String, Object?>)['unusedIds']
            as List<Object?>,
        hasLength(549),
      );
      expect(
        (all.json['analysis'] as Map<String, Object?>)['duplicateGroups']
            as List<Object?>,
        hasLength(1),
      );
      expect(selected.json['items'] as List<Object?>, hasLength(2));
    },
  );

  test(
    'bundle import preserves IDs and deduplicates repeated imports',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 13);
      final InMemoryResourceStore store = InMemoryResourceStore();
      final AgentRouter router = AgentRouter(resourceStore: store);
      final Map<String, Object?> item = Resource(
        id: 'shared-skill',
        type: ResourceType.skill,
        title: 'Shared skill',
        content: 'Shared instructions',
        createdAt: now,
        updatedAt: now,
      ).toJson();
      final String body = jsonEncode(<String, Object?>{
        'schemaVersion': 2,
        'selectedIds': <String>['shared-skill'],
        'items': <Object?>[item],
      });

      final first = await router.route(
        HttpRequestData(method: 'POST', uri: '/library/import', body: body),
      );
      final second = await router.route(
        HttpRequestData(method: 'POST', uri: '/library/import', body: body),
      );

      expect(first.json['importedCount'], 1);
      expect(second.json['importedCount'], 0);
      expect(second.json['duplicateIds'], <String>['shared-skill']);
      expect((await store.load()).single.id, 'shared-skill');
    },
  );

  test('API library export keeps online resources as links', () async {
    final DateTime now = DateTime.utc(2026, 7, 13);
    const String link = 'https://example.com/online.md';
    final InMemoryResourceStore source = InMemoryResourceStore(<Resource>[
      Resource(
        id: 'online-resource',
        type: ResourceType.skill,
        title: 'Online resource',
        content: 'private local snapshot',
        updateUrl: link,
        createdAt: now,
        updatedAt: now,
      ),
    ]);
    final AgentRouter sourceRouter = AgentRouter(resourceStore: source);
    final HttpResponseData exported = await sourceRouter.route(
      const HttpRequestData(method: 'GET', uri: '/library/export'),
    );
    final Map<String, Object?> exportedItem =
        (exported.json['items'] as List<Object?>).single
            as Map<String, Object?>;

    expect(exportedItem['content'], isNull);
    expect(exportedItem['contentURL'], link);
    expect(
      jsonEncode(exported.json),
      isNot(contains('private local snapshot')),
    );

    final InMemoryResourceStore imported = InMemoryResourceStore();
    final AgentRouter importedRouter = AgentRouter(
      resourceStore: imported,
      updateFetcher: _RoutingUpdateFetcher(<String, String>{
        link: '# fetched online resource',
      }),
    );
    final HttpResponseData response = await importedRouter.route(
      HttpRequestData(
        method: 'POST',
        uri: '/library/import',
        body: jsonEncode(exported.json),
      ),
    );

    expect(response.json['importedCount'], 1);
    expect((await imported.load()).single.content, '# fetched online resource');
    expect((await imported.load()).single.updateUrl, link);
  });

  test(
    'clipboard overview, groups, and organization patch preserve the public contract',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 12);
      final InMemoryClipboardStore store = InMemoryClipboardStore(
        <ClipboardRecord>[
          ClipboardRecord(
            id: 'clip-1',
            group: 'Work',
            title: 'Deploy command',
            content: 'flutter build macos',
            tags: const <String>['clipboard', 'command'],
            pinned: false,
            enabled: true,
            activation: 'taskMatch',
            createdAt: now,
            updatedAt: now,
          ),
        ],
      );
      final AgentRouter router = AgentRouter(
        clipboardStore: store,
        now: () => now.add(const Duration(minutes: 1)),
      );

      final overview = await router.route(
        const HttpRequestData(method: 'GET', uri: '/clipboard/overview'),
      );
      final groups = await router.route(
        const HttpRequestData(method: 'GET', uri: '/clipboard/groups'),
      );
      final updated = await router.route(
        const HttpRequestData(
          method: 'PATCH',
          uri: '/clipboard/clip-1',
          body: '{"group":"Release","tags":["alias:build"],"pinned":true}',
        ),
      );

      expect((overview.json['overview'] as Map<String, Object?>)['total'], 1);
      expect((groups.json['groups'] as List<Object?>), hasLength(1));
      final item = updated.json['item'] as Map<String, Object?>;
      expect(item['group'], 'Release');
      expect(item['pinned'], isTrue);
      expect(item['tags'], containsAll(<String>['command', 'alias:build']));
    },
  );

  test(
    'clipboard snippets, digest, insights, and promotion preserve workflows',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 12);
      final InMemoryClipboardStore clipboard = InMemoryClipboardStore(
        <ClipboardRecord>[
          ClipboardRecord(
            id: 'clip-1',
            group: 'Commands',
            title: 'Build desktop',
            content: 'flutter build windows',
            tags: const <String>['clipboard', 'command', 'alias:build'],
            pinned: true,
            enabled: true,
            activation: 'always',
            createdAt: now,
            updatedAt: now,
          ),
        ],
      );
      final InMemoryResourceStore resources = InMemoryResourceStore();
      final _StaticClipboardGateway gateway = _StaticClipboardGateway(
        const ClipboardSnapshot(),
      );
      final AgentRouter router = AgentRouter(
        clipboardStore: clipboard,
        clipboardGateway: gateway,
        resourceStore: resources,
        allowAgentClipboardContent: () async => true,
        idGenerator: () => 'promoted-1',
        now: () => now,
      );

      final snippets = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/clipboard/snippets?alias=build&includeContent=true',
        ),
      );
      final digest = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/clipboard/digest?q=windows',
        ),
      );
      final insights = await router.route(
        const HttpRequestData(method: 'GET', uri: '/clipboard/insights'),
      );
      final restored = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/clipboard/snippet/build/restore',
        ),
      );
      final promoted = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/clipboard/promote/clip-1',
          body: '{"targetType":"knowledge"}',
        ),
      );

      expect((snippets.json['items'] as List<Object?>), hasLength(1));
      expect((digest.json['candidates'] as List<Object?>), hasLength(1));
      expect(insights.json['status'], 'ok');
      expect(restored.json['status'], 'restored');
      expect(gateway.writtenText, 'flutter build windows');
      expect(promoted.statusCode, 201);
      expect((await resources.load()).single.type, ResourceType.knowledge);
    },
  );

  test(
    'library import, knowledge index, and seed routes remain available',
    () async {
      final Directory directory = await Directory.systemTemp.createTemp(
        'dingdong-http-library-',
      );
      addTearDown(() => directory.delete(recursive: true));
      await File(
        '${directory.path}/review.md',
      ).writeAsString('# Review\nCheck risk.');
      final InMemoryResourceStore store = InMemoryResourceStore();
      final AgentRouter router = AgentRouter(
        resourceStore: store,
        idGenerator: () => 'imported-1',
        now: () => DateTime.utc(2026, 7, 12),
      );

      final imported = await router.route(
        HttpRequestData(
          method: 'POST',
          uri: '/library/import',
          body: jsonEncode(<String, Object?>{
            'type': 'prompt',
            'path': directory.path,
          }),
        ),
      );
      final indexed = await router.route(
        HttpRequestData(
          method: 'GET',
          uri:
              '/knowledge/index?root=${Uri.encodeQueryComponent(directory.path)}',
        ),
      );
      final seeded = await router.route(
        const HttpRequestData(method: 'POST', uri: '/library/seed-defaults'),
      );

      expect(imported.json['importedCount'], 1);
      expect((indexed.json['files'] as List<Object?>), hasLength(1));
      expect(seeded.json['inserted'], 1);
      expect(
        (await store.load()).any(
          (Resource resource) => resource.content == '每次完整回复的最后加一个「🌟」',
        ),
        isTrue,
      );
    },
  );

  test(
    'agent discovery and task context routes retain public availability',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 12);
      final AgentRouter router = AgentRouter(
        resourceStore: InMemoryResourceStore(<Resource>[
          Resource(
            id: 'prompt-1',
            type: ResourceType.prompt,
            title: 'Review changes',
            content: 'Check risky changes',
            tags: const <String>['review'],
            pinned: true,
            createdAt: now,
            updatedAt: now,
          ),
        ]),
        clipboardStore: InMemoryClipboardStore(),
        now: () => now,
      );
      const List<String> paths = <String>[
        '/agent/capabilities',
        '/agent/manifest',
        '/.well-known/dingdong-agent.json',
        '/system/status',
        '/agent/bridge?task=review&source=Codex',
      ];

      for (final String path in paths) {
        final response = await router.route(
          HttpRequestData(method: 'GET', uri: path),
        );
        expect(response.statusCode, isNot(404), reason: path);
        expect(
          response.json['status'] ?? response.json['service'],
          isNotNull,
          reason: path,
        );
      }
      final manifest = await router.route(
        const HttpRequestData(method: 'GET', uri: '/agent/manifest'),
      );
      expect(
        (manifest.json['entrypoints'] as Map<String, Object?>)['bridge'],
        '/agent/bridge?source=AGENT&task=TASK',
      );
      expect(manifest.json['features'], contains('mcpUseConfirmation'));
      expect(
        (manifest.json['endpoints'] as List<Object?>).any(
          (Object? endpoint) =>
              endpoint is Map<String, Object?> &&
              endpoint['method'] == 'GET' &&
              endpoint['path'] == '/agent/mcps/confirm-use',
        ),
        isTrue,
      );
    },
  );

  test(
    'clipboard metadata hides content-derived text until access is allowed',
    () async {
      final DateTime now = DateTime.utc(2026, 7, 12);
      final InMemoryClipboardStore clipboard = InMemoryClipboardStore(
        <ClipboardRecord>[
          ClipboardRecord(
            id: 'secret-note',
            group: 'Notes',
            title: 'deploy password hunter2',
            content: 'deploy password hunter2',
            tags: const <String>['clipboard', 'text', 'alias:deploy'],
            pinned: false,
            enabled: true,
            activation: 'taskMatch',
            createdAt: now,
            updatedAt: now,
          ),
        ],
      );
      Future<Map<String, Object?>> get(
        String uri, {
        required bool allow,
      }) async {
        final AgentRouter router = AgentRouter(
          resourceStore: InMemoryResourceStore(),
          clipboardStore: clipboard,
          allowAgentClipboardContent: () async => allow,
          now: () => now,
        );
        final response = await router.route(
          HttpRequestData(method: 'GET', uri: uri),
        );
        expect(response.statusCode, 200, reason: uri);
        return response.json;
      }

      List<Map<String, Object?>> items(Map<String, Object?> json, String key) =>
          (json[key]! as List<Object?>).cast<Map<String, Object?>>();

      for (final (String uri, String key) in const <(String, String)>[
        ('/clipboard/history', 'items'),
        ('/clipboard/snippets', 'items'),
        ('/clipboard/digest?q=alias', 'candidates'),
        ('/clipboard/insights', 'snippetCandidates'),
      ]) {
        final List<Map<String, Object?>> hidden = items(
          await get(uri, allow: false),
          key,
        );
        expect(hidden, hasLength(1), reason: uri);
        expect(hidden.single, isNot(contains('title')), reason: uri);
        expect(
          items(await get(uri, allow: true), key).single['title'],
          'deploy password hunter2',
          reason: uri,
        );
      }

      // Search must not act as an oracle for clipboard text either.
      expect(
        items(await get('/clipboard/history?q=hunter2', allow: false), 'items'),
        isEmpty,
      );
      expect(
        items(await get('/clipboard/history?q=alias', allow: false), 'items'),
        hasLength(1),
      );
      expect(
        items(await get('/clipboard/history?q=hunter2', allow: true), 'items'),
        hasLength(1),
      );
    },
  );

  test('retired task-pack routes are gone and never record usage', () async {
    final DateTime now = DateTime.utc(2026, 7, 12);
    final InMemoryResourceStore resources = InMemoryResourceStore(<Resource>[
      Resource(
        id: 'prompt-1',
        type: ResourceType.prompt,
        title: 'Review changes',
        content: 'Check risky changes',
        tags: const <String>['review'],
        pinned: true,
        createdAt: now,
        updatedAt: now,
      ),
    ]);
    final AgentRouter router = AgentRouter(
      resourceStore: resources,
      clipboardStore: InMemoryClipboardStore(),
      now: () => now,
    );

    for (final String path in const <String>[
      '/agent/templates',
      '/agent/toolkit',
      '/agent/startup?task=review',
      '/agent/prepare?task=review',
      '/agent/workbench?task=review',
      '/agent/instructions?task=review',
      '/agent/brief',
      '/agent/recommend?q=review',
      '/agent/resolve?q=review',
      '/agent/resource/prompt-1?mode=full',
      '/agent/context?q=review',
      '/events',
    ]) {
      final response = await router.route(
        HttpRequestData(method: 'GET', uri: path),
      );
      expect(response.statusCode, 404, reason: path);
    }
    expect((await resources.load()).single.usageCount, 0);
  });

  test(
    'agent presence, sessions, memories, bundles, and handoffs coordinate state',
    () async {
      var sequence = 0;
      final _UnmodifiableLoadResourceStore resources =
          _UnmodifiableLoadResourceStore();
      final AgentRouter router = AgentRouter(
        resourceStore: resources,
        idGenerator: () => 'state-${++sequence}',
        now: () => DateTime.utc(2026, 7, 12),
      );

      final presence = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/presence',
          body: '{"source":"Codex","status":"active","task":"Refactor"}',
        ),
      );
      final session = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/session',
          body: '{"task":"Refactor","summary":"Flutter migration"}',
        ),
      );
      final memory = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/memory',
          body:
              '{"title":"Testing rule","content":"Run tests first","kind":"rule","source":"Codex"}',
        ),
      );
      final bundle = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/bundle',
          body: '{"title":"Refactor bundle","task":"Refactor"}',
        ),
      );
      final handoff = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/agent/handoff',
          body:
              '{"title":"Continue refactor","summary":"Finish QA","source":"Codex"}',
        ),
      );
      final patchedSession = await router.route(
        const HttpRequestData(
          method: 'PATCH',
          uri: '/agent/session/state-1',
          body: '{"status":"complete"}',
        ),
      );
      final sessions = await router.route(
        const HttpRequestData(method: 'GET', uri: '/agent/sessions'),
      );
      final memories = await router.route(
        const HttpRequestData(method: 'GET', uri: '/agent/memories'),
      );
      final handoffs = await router.route(
        const HttpRequestData(method: 'GET', uri: '/agent/handoffs'),
      );

      expect(presence.json['status'], 'active');
      expect(session.statusCode, 201);
      expect(memory.statusCode, 201);
      expect(bundle.statusCode, 201);
      expect(handoff.statusCode, 201);
      expect(patchedSession.statusCode, 200);
      expect((sessions.json['sessions'] as List<Object?>), hasLength(1));
      expect((memories.json['memories'] as List<Object?>), hasLength(1));
      expect((handoffs.json['handoffs'] as List<Object?>), hasLength(1));
    },
  );

  test(
    'desktop control and clipboard collection routes invoke application seams',
    () async {
      bool? monitoring;
      int? shownWorkspace;
      final DateTime now = DateTime.utc(2026, 7, 12);
      final InMemoryResourceStore resources = InMemoryResourceStore();
      final AgentRouter router = AgentRouter(
        clipboardStore: InMemoryClipboardStore(<ClipboardRecord>[
          ClipboardRecord(
            id: 'clip-1',
            group: 'Commands',
            title: 'Flutter test',
            content: 'flutter test',
            tags: const <String>['clipboard', 'command'],
            pinned: false,
            enabled: true,
            activation: 'taskMatch',
            createdAt: now,
            updatedAt: now,
          ),
        ]),
        resourceStore: resources,
        allowAgentClipboardContent: () async => true,
        onClipboardMonitoring: (bool value) => monitoring = value,
        onShowUi: (int index) => shownWorkspace = index,
        idGenerator: () => 'collection-1',
        now: () => now,
      );

      final monitor = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/clipboard/monitor',
          body: '{"enabled":true}',
        ),
      );
      final shown = await router.route(
        const HttpRequestData(method: 'POST', uri: '/ui/show?tab=clipboard'),
      );
      final collected = await router.route(
        const HttpRequestData(
          method: 'POST',
          uri: '/clipboard/collect',
          body: '{"title":"Flutter commands","task":"flutter"}',
        ),
      );

      expect(monitor.json['status'], 'enabled');
      expect(monitoring, isTrue);
      expect(shown.json['tab'], 'clipboard');
      expect(shownWorkspace, 2);
      expect(collected.statusCode, 201);
      expect((await resources.load()).single.id, 'collection-1');
    },
  );

  test(
    'clipboard body access is denied until the DingDong setting allows it',
    () async {
      var allowed = false;
      final DateTime now = DateTime.utc(2026, 7, 12);
      final InMemoryClipboardStore clipboard = InMemoryClipboardStore(
        <ClipboardRecord>[
          ClipboardRecord(
            id: 'clip-1',
            group: 'Commands',
            title: 'Build desktop',
            content: 'flutter build windows',
            tags: const <String>['clipboard', 'command', 'alias:build'],
            pinned: false,
            enabled: true,
            activation: 'taskMatch',
            createdAt: now,
            updatedAt: now,
          ),
        ],
      );
      final AgentRouter router = AgentRouter(
        clipboardStore: clipboard,
        resourceStore: InMemoryResourceStore(),
        clipboardCaptureService: ClipboardCaptureService(
          gateway: _StaticClipboardGateway(
            const ClipboardSnapshot(text: 'new content'),
          ),
          store: clipboard,
        ),
        allowAgentClipboardContent: () async => allowed,
      );

      final metadata = await router.route(
        const HttpRequestData(method: 'GET', uri: '/clipboard/history'),
      );
      final List<HttpRequestData> bodyRequests = <HttpRequestData>[
        const HttpRequestData(
          method: 'GET',
          uri: '/clipboard/history?includeContent=true',
        ),
        const HttpRequestData(
          method: 'GET',
          uri: '/clipboard/snippets?includeContent=true',
        ),
        const HttpRequestData(method: 'POST', uri: '/clipboard/capture'),
        const HttpRequestData(
          method: 'POST',
          uri: '/clipboard/collect',
          body: '{"title":"Collection","ids":["clip-1"]}',
        ),
        const HttpRequestData(method: 'POST', uri: '/clipboard/promote/clip-1'),
      ];

      expect(metadata.statusCode, 200);
      expect(
        ((metadata.json['items'] as List<Object?>).single
                as Map<String, Object?>)
            .containsKey('content'),
        isFalse,
      );
      for (final HttpRequestData request in bodyRequests) {
        final HttpResponseData response = await router.route(request);
        expect(response.statusCode, 403, reason: request.uri);
      }

      allowed = true;
      final HttpResponseData content = await router.route(
        const HttpRequestData(
          method: 'GET',
          uri: '/clipboard/history?includeContent=true',
        ),
      );
      expect(content.statusCode, 200);
      expect(
        ((content.json['items'] as List<Object?>).single
            as Map<String, Object?>)['content'],
        'flutter build windows',
      );
    },
  );
}

final class _UnmodifiableLoadResourceStore implements ResourceStore {
  _UnmodifiableLoadResourceStore([
    List<Resource> resources = const <Resource>[],
  ]) : _delegate = InMemoryResourceStore(resources);

  final InMemoryResourceStore _delegate;

  @override
  Future<List<Resource>> load() async =>
      List<Resource>.unmodifiable(await _delegate.load());

  @override
  Future<void> save(List<Resource> resources) => _delegate.save(resources);
}

final class _FailingAfterWriteResourceStore
    implements ResourceStore, ExclusiveResourceStore, ResourceFileLocator {
  _FailingAfterWriteResourceStore(this._delegate);

  final ResourceRepository _delegate;
  var _saveCount = 0;

  int get saveCount => _saveCount;

  @override
  File get resourceFile => _delegate.resourceFile;

  @override
  Future<T> exclusiveMutation<T>(Future<T> Function() action) =>
      _delegate.exclusiveMutation(action);

  @override
  Future<List<Resource>> load() => _delegate.load();

  @override
  Future<void> save(List<Resource> resources) async {
    _saveCount += 1;
    if (_saveCount == 1) {
      await _delegate.save(resources);
      throw StateError('Simulated interruption after the resource write.');
    }
    throw StateError('Simulated failed rollback.');
  }
}

final class _StaticClipboardGateway
    implements ClipboardGateway, ImageClipboardGateway {
  _StaticClipboardGateway(this.snapshot);

  final ClipboardSnapshot snapshot;
  String? writtenText;
  List<String>? writtenFiles;
  String? writtenImagePath;

  @override
  Future<ClipboardSnapshot> read() async => snapshot;

  @override
  Future<void> writeText(String text) async {
    writtenText = text;
  }

  @override
  Future<void> writeFiles(List<String> paths) async {
    writtenFiles = paths;
  }

  @override
  Future<bool> writeImageFile(String path) async {
    writtenImagePath = path;
    return true;
  }
}

final class _StaticSkillInstaller implements SkillPackageInstaller {
  const _StaticSkillInstaller(this.directory, this.document);

  final Directory directory;
  final String document;

  @override
  Future<SkillPackageInstallResult> install(Uri source) async {
    return SkillPackageInstallResult(
      skillDocument: document,
      directoryPath: directory.path,
    );
  }
}

final class _RoutingUpdateFetcher implements ResourceUpdateFetcher {
  _RoutingUpdateFetcher(this.values);

  final Map<String, String> values;

  @override
  Future<String> fetch(Uri uri) async {
    final String? value = values[uri.toString()];
    if (value == null) {
      throw StateError('Unexpected fetch: $uri');
    }
    return value;
  }
}
