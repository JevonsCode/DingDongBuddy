// Stand-in for the DingDong desktop's relay host, for testing the Android
// companion without the desktop UI. It speaks the real device-link protocol
// (docs/app/app-codecs.js envelopes over the production relay) with message
// shapes taken from lib/features/device_link/ui/device_link_*.dart.
//
// Usage:
//   node mobile/tool/fake_desktop_host.mjs --state <file.json>
//        [--relay https://dingdong.xn--m8txu.com] [--seconds 120]
//        [--local-port 19671]  (loopback only, via adb reverse)
//        [--sequence clipboard,completion,attention,silent,state,threads,workday,reading,interleave,samechat,files]
//        [--out <dir>]   (where files sent by the phone are written)
//        [--every-hello 1]  (replay the sequence after every reconnect)
//        [--language en]    (English workday/interleave fixture text)
//        [--retries 12]     (repeat each interleaved live event with new IDs)
//        [--host-relay <url>]  (the host's own relay URL when the phone needs
//                               a different address, e.g. an emulator's 10.0.2.2)
//
// The state file keeps the room and secret, so a second run reuses the same
// pairing (to test reconnects). The pairing link is printed on start, and
// every message from the phone is logged as `phone -> {...}`.
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  bytesToBase64,
  importAesKey,
  openEnvelope,
  sealEnvelope,
} from "../../docs/app/app-codecs.js";

const args = Object.fromEntries(
  process.argv.slice(2).reduce((pairs, value, index, all) => {
    if (value.startsWith("--")) pairs.push([value.slice(2), all[index + 1]]);
    return pairs;
  }, []),
);
// With --local-port the emulator reaches this process via adb reverse.
// Keep the same encrypted envelopes; never contact a public relay in this mode.
const port = Number(args["local-port"]);
if ("local-port" in args && (!Number.isInteger(port) || port < 1 || port > 65535)) {
  throw new Error("--local-port must be an integer between 1 and 65535");
}
const relay = port ? "http://127.0.0.1:" + port : args.relay || "https://dingdong.xn--m8txu.com";
const seconds = Number(args.seconds || 120);
const sequence = (args.sequence ?? "clipboard,completion,attention,silent,state")
  .split(",")
  .filter(Boolean);
const statePath = args.state;
if (!port && sequence.includes("files")) throw new Error("files requires --local-port");
const outDir = args.out;
const everyHello = Boolean(args["every-hello"]);
const english = port && args.language === "en";
const retries = Number(args.retries ?? 0);
if (!Number.isInteger(retries) || retries < 0 || retries > 100 || (!port && retries)) {
  throw new Error("--retries requires --local-port and an integer from 0 to 100");
}
const demoFileName = english ? "Review checklist.txt" : "下载测试.txt";
if (!statePath) throw new Error("--state <file.json> is required");

const base64Url = (bytes) =>
  bytesToBase64(bytes).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const state = existsSync(statePath)
  ? JSON.parse(readFileSync(statePath, "utf8"))
  : {
      room: base64Url(randomBytes(18)),
      secret: base64Url(randomBytes(32)),
      hostId: randomUUID(),
      hostName: port && args.name ? args.name : "DingDong 测试电脑",
    };
if (sequence.some((step) => ["workday", "reading", "interleave", "samechat"].includes(step)) && !port) {
  throw new Error("design fixtures require --local-port");
}
writeFileSync(statePath, JSON.stringify(state, null, 2));
// Same field names as DevicePairingPayload.encode() on the desktop.
const pair = { v: 1, room: state.room, secret: state.secret, hostId: state.hostId, hostName: state.hostName, relay };
const link = `${relay}/app/#pair=${base64Url(new TextEncoder().encode(JSON.stringify(pair)))}`;
console.log(`PAIRING_LINK ${link}`);

const key = await importAesKey(state.secret);
const url = new URL(args["host-relay"] || relay);
url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
url.pathname = `/v1/rooms/${state.room}`;
url.search = "?side=host";
const log = (...values) => console.log(new Date().toISOString(), ...values);
const uploads = new Map();
const sharedFile = new TextEncoder().encode("DingDong 文件下载测试\n".repeat(4000));
let socket;
let sequenceStarted = false;

async function send(message) {
  socket.send(JSON.stringify({ type: "data", payload: await sealEnvelope(message, key) }));
}

function agentEvent(kind) {
  const attention = kind === "attention";
  return {
    type: "agent.completed",
    id: `fake-${kind}-${Date.now()}`,
    activityId: randomUUID(),
    title: english ? (attention ? "Action required" : "Task complete") : (attention ? "Agent 需要你处理" : "Agent 完成啦"),
    source: "Claude Code",
    summary: attention ? "需要你确认是否继续执行迁移。" : "测试全部通过，改动已提交。",
    detail: attention ? "迁移会修改 3 张表，确认后继续。" : "共 214 个测试通过，耗时 41 秒。",
    task: kind === "silent" ? "静默提醒（不应弹出通知）" : "Android 伴侣联调",
    notificationKind: attention ? "attention" : "completion",
    needsUserAttention: attention,
    unseen: true,
    startedAt: new Date(Date.now() - 95_000).toISOString(),
    completedAt: new Date().toISOString(),
    workspacePath: "T:\\workspace\\dingdong",
    vibrate: true,
    ...(kind === "silent" ? { silent: true } : {}),
  };
}

const steps = {
  // Mixed, purely fictional content for the Android design review. No
  // clipboard access or public relay is needed to populate this screen.
  async workday() {
    const now = Date.now();
    const items = [
      {title: english ? "Friday design review" : "周五的设计评审", kind: "text", sources: [english ? "Notes" : "备忘录"],
        content: english ? "Meet at 3 PM in Studio 4. Bring the new icons and dark mode previews." : "下午三点，白鹭会议室。带上新版图标和深色模式的对照图。"},
      {title: english ? "Motion reference" : "交互动效参考", kind: "url", sources: ["Chrome"],
        content: "https://design.google/library"},
      {title: english ? "Run local preview" : "启动本地预览", kind: "command", sources: [english ? "Terminal" : "终端"],
        content: "flutter run --profile"},
      {id: "fake-file", title: demoFileName, kind: "file", sources: [english ? "Files" : "文件资源管理器"],
        fileName: demoFileName, fileSize: sharedFile.byteLength, downloadable: true},
      {title: english ? "Project folder" : "项目目录", kind: "path", sources: [english ? "Files" : "文件资源管理器"], content: "D:\\Design\\DingDong"},
      {title: "blocked-title", kind: "text", sources: ["blocked-origin"], sensitive: true, content: "blocked-body"},
    ].map((item, index) => ({
      id: "local-" + index, updatedAt: new Date(now - index * 420000).toISOString(), ...item,
    }));
    await send({type: "clipboard.snapshot", items});
  },
  // Search “Orchid” beyond the preview boundary, “review” in a title and
  // “hidden” in a sensitive entry. The latter must have zero results.
  async reading() {
    const now = Date.now();
    const paragraphs = Array.from({length: 44}, (_, i) => {
      if (i === 35) return english
        ? "Orchid room · Friday, 3 PM\nBring the dark mode icon set and the motion samples."
        : "Orchid 会议室 · 周五下午三点\n请带上深色模式图标与动效样片。";
      const subjects = english
        ? ["Keep the screen reader labels brief.", "Check small screens in both orientations.", "Use clear action names for notifications.", "Show the selected device beside its current status."]
        : ["屏幕朗读时使用简洁的操作名称。", "在小屏幕上分别检查横屏与竖屏。", "使用清晰的通知操作名称。", "在当前设备名称旁显示连接状态。"];
      return String(i + 1).padStart(2, "0") + "  " + subjects[i % subjects.length];
    });
    const entries = [
      {id:"notes", kind:"text", title:english ? "Friday design review" : "周五设计评审", sources:[english ? "Notes" : "备忘录"],
       content: paragraphs.join("\n\n") + "\n\n" + paragraphs.slice(0, 16).join("\n\n")},
      {id:"run", kind:"command", title:english ? "Run local preview" : "运行本地预览",
       sources:[english ? "Terminal" : "终端"], content:"flutter run --profile"},
      {id:"private", kind:"text", sensitive:true, title:"hidden", sources:["hidden"], content:"hidden ".repeat(140)},
    ];
    await send({type:"clipboard.snapshot",items:entries.map((entry,i) =>
      ({...entry, updatedAt: new Date(now - i * 60000).toISOString()}))});
  },
  async clipboard() {
    await send({ type: "clipboard.snapshot", items: [] });
    const now = new Date().toISOString();
    await send({
      type: "clipboard.upsert",
      manual: true,
      item: {
        id: "fake-text", title: "构建命令", kind: "command", sensitive: false,
        createdAt: now, updatedAt: now, sources: ["终端"],
        content: "cd mobile && flutter build apk --debug",
      },
    });
    await send({
      type: "clipboard.upsert",
      manual: false,
      item: {
        id: "fake-file", title: "下载测试.txt", kind: "file", sensitive: false,
        createdAt: now, updatedAt: now, sources: ["访达"],
        fileName: "下载测试.txt", fileSize: sharedFile.byteLength, downloadable: true,
      },
    });
  },
  // Request A, request B, completion A. Repeat each update via both
  // snapshot and live notification, as the desktop does.
  async samechat() {
    await steps.interleave(true);
  },
  async interleave(sameChat = false) {
    const now = Date.now();
    const running = [{
      id: "qa-run", source: "Codex", task: english ? "Check dark mode contrast" : "核对深色主题的对比度",
      startedAt: new Date(now - 180000).toISOString(), workspacePath: "D:\\Design\\DingDong",
    }];
    const updates = (english ? [
      {sessionKey: "qa-icons", source: "Codex", summary: "Choose a notification icon", task: "Update notification icons", detail: "I prepared the outlined and filled icons. Which version should we use in dark mode?"},
      {sessionKey: "qa-motion", source: "Claude Code", summary: "Check the page transition", task: "Tune page transitions", detail: "The animation now takes 200 milliseconds. Would you like a faster transition?"},
      {sessionKey: "qa-icons", source: "Codex", summary: "Exported both icon sets", task: "Update notification icons", detail: "Light and dark previews are ready for your review."},
    ] : [
      {sessionKey: "qa-icons", source: "Codex", summary: "请选择一版通知图标", task: "更新通知图标", detail: "已准备轮廓和填色两套图标。想在深色模式下使用哪一版？"},
      {sessionKey: "qa-motion", source: "Claude Code", summary: "请确认切换页面时的动效", task: "调整转场节奏", detail: "已将切换动画调至 200 毫秒。还需要再快一点吗？"},
      {sessionKey: "qa-icons", source: "Codex", summary: "两套图标已导出", task: "更新通知图标", detail: "已生成浅色和深色预览，等待确认最终版本。"},
    ]).map((entry, i) => ({
      ...agentEvent(i === 2 ? "completion" : "attention"), ...entry,
      ...(sameChat ? {
        sessionKey: "qa-same-chat",
        source: "Codex",
        activityId: ["qa-icons", "qa-motion", "qa-export"][i] + "-" + now,
        detail: i === 0 ? entry.detail + " (SVG)" : entry.detail,
      } : {}),
      id: "qa-ab-" + i + "-" + now, completedAt: new Date(now - (2 - i) * 12000).toISOString(),
    }));
    for (const [index, event] of updates.entries()) {
      await send({type: "agent.state", generatedAt: new Date().toISOString(), running, completed: updates.slice(0, index + 1)});
      await send(event);
      for (let retry = 1; retry <= retries; retry++) {
        await send({...event, id: event.id + "-retry-" + retry});
      }
      await new Promise(resolve => setTimeout(resolve, 650));
    }
  },
  async files() {
    // A desktop can initiate a direct transfer without an itemId. Replaying
    // the same transfer should not save a second copy. The unrelated late
    // reply has an itemId but no live phone request, so it must be ignored.
    const transfer = "direct-" + randomUUID();
    for (let i = 0; i < 2; i++) await sendRequestedFile(null, transfer, "QA from computer.txt");
    await sendRequestedFile("fake-file", "late-" + randomUUID(), "QA expired.txt");
  },
  async threads() {
    const now = Date.now();
    const events = [
      {...agentEvent("completion"), id: "qa-check-" + now, sessionKey: "qa-check", source: "Codex", summary: "对齐了桌面与手机的字体和间距。"},
      {...agentEvent("attention"), id: "qa-design-" + now, sessionKey: "qa-android", summary: "请确认新版图标。", detail: "请确认新版图标。"},
      {...agentEvent("attention"), id: "qa-sign-" + now, sessionKey: "qa-android", summary: "需要选择签名方式。", detail: "请确认使用内部测试签名，还是等待正式签名？"},
    ].map((event, i) => ({...event, completedAt: new Date(now - (2-i)*12000).toISOString()}));
    await send({type:"agent.state", completed:[], running:[{id:"run-1", source:"Codex", task:"核对深色主题的对比度", startedAt:new Date(now-180000).toISOString()}]});
    for (const event of events) {
      await send(event);
      await new Promise(resolve => setTimeout(resolve, 750));
    }
  },
  completion: () => send(agentEvent("completion")),
  attention: () => send(agentEvent("attention")),
  silent: () => send(agentEvent("silent")),
  state: () =>
    send({
      type: "agent.state",
      generatedAt: new Date().toISOString(),
      running: [{ id: "run-1", source: "Codex", task: "整理 Android 伴侣的测试报告", startedAt: new Date(Date.now() - 300_000).toISOString(), workspacePath: "T:\\workspace\\dingdong" }],
      completed: [],
    }),
};

async function sendRequestedFile(itemId, transferId = `download-${randomUUID()}`, name = demoFileName) {
  await send({ type: "file.start", transferId, itemId, name, size: sharedFile.byteLength, mime: "text/plain" });
  let index = 0;
  for (let offset = 0; offset < sharedFile.byteLength; offset += 32 * 1024) {
    await send({ type: "file.chunk", transferId, index, data: bytesToBase64(sharedFile.subarray(offset, offset + 32 * 1024)) });
    index += 1;
  }
  await send({ type: "file.end", transferId });
  log("served file", itemId, sharedFile.byteLength, "bytes");
}

async function handlePhone(message) {
  const summary = { ...message };
  if (summary.type === "file.chunk") summary.data = `<${summary.data.length} b64 chars>`;
  log("phone ->", JSON.stringify(summary).slice(0, 400));
  switch (message.type) {
    case "hello":
      await send({
        type: "welcome",
        host: { id: state.hostId, name: state.hostName, kind: "computer", platform: "windows" },
        permissions: { autoSendClipboard: false, receiveAgentNotifications: true, transportPreference: "automatic" },
      });
      if (!sequenceStarted || everyHello) {
        sequenceStarted = true;
        sequence.forEach((step, index) =>
          setTimeout(async () => {
            await steps[step]?.();
            log("sent", step);
          }, 2500 + index * 4000),
        );
      }
      break;
    case "file.request":
      await sendRequestedFile(message.itemId);
      break;
    case "file.start":
      uploads.set(message.transferId, { name: message.name, size: message.size, parts: [] });
      break;
    case "file.chunk":
      uploads.get(message.transferId)?.parts.push(Buffer.from(message.data, "base64"));
      break;
    case "file.end": {
      const upload = uploads.get(message.transferId);
      if (!upload) break;
      const bytes = Buffer.concat(upload.parts);
      log("received file", upload.name, bytes.length, "of", upload.size, "bytes sha256", createHash("sha256").update(bytes).digest("hex"));
      if (outDir) {
        mkdirSync(outDir, { recursive: true });
        writeFileSync(join(outDir, upload.name), bytes);
      }
      break;
    }
  }
}

async function connect() {
  if (port) {
    const {WebSocketServer} = await import("../../device_link_relay/node_modules/ws/wrapper.mjs");
    const server = new WebSocketServer({host:"127.0.0.1", port, path:url.pathname, maxPayload:262144});
    server.on("connection", (peer) => {
      socket?.close();
      socket = peer;
      peer.on("message", async (bytes) => {
        if (bytes.toString() === "ping") return peer.send("pong");
        try {
          const {type, payload} = JSON.parse(bytes.toString());
          if (type === "data") await handlePhone(await openEnvelope(payload, key));
        } catch { peer.close(1008, "Bad frame"); }
      });
      for (const event of ["ready","host_joined"]) peer.send(JSON.stringify({type:"relay",event}));
    });
    return;
  }
  socket = new WebSocket(url);
  socket.addEventListener("open", () => log("relay open", url.pathname));
  socket.addEventListener("close", (event) => log("relay closed", event.code, event.reason));
  socket.addEventListener("message", async (event) => {
    const frame = JSON.parse(event.data);
    if (frame.type === "relay") {
      log("relay event", frame.event);
      return;
    }
    if (frame.type !== "data") return;
    await handlePhone(await openEnvelope(frame.payload, key));
  });
}

await connect();
setTimeout(() => {
  socket?.close(1000, "Fake host finished");
  setTimeout(() => process.exit(0), 500);
}, seconds * 1000);
