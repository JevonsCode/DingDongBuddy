---
version: alpha
name: DingDong
description: 保留用户工作位置的剪贴板、AI 资源库与会话提醒。
colors:
  light:
    bg: "#FFFFFF"
    surface: "#FFFFFF"
    field: "#F4F6F8"
    border: "#DCE2E9"
    divider: "#E9EDF1"
    ink: "#202833"
    sub: "#4D5B6B"
    dim: "#5F6C7B"
    primary: "#0865C6"
    on-primary: "#FFFFFF"
    primary-hover: "#054E9F"
    selection: "#EDF6FF"
    success: "#107354"
    success-bg: "#E6F6EF"
    attention: "#AC4800"
    attention-bg: "#FFF1E3"
    match-bg: "#FFEBC6"
    marker: "#F47715"
    danger: "#B63D43"
    danger-bg: "#FFEBEB"
  dark:
    bg: "#14191F"
    surface: "#1C232C"
    field: "#272F39"
    border: "#414D5B"
    divider: "#303944"
    ink: "#F3F6FA"
    sub: "#C6D0DD"
    dim: "#ACBAC9"
    primary: "#75BAFF"
    on-primary: "#0C1B2A"
    primary-hover: "#ABD5FF"
    selection: "#1C3852"
    success: "#82DBB3"
    success-bg: "#183D35"
    attention: "#FFB165"
    attention-bg: "#492E1A"
    match-bg: "#50351C"
    marker: "#FFAC55"
    danger: "#FFABA5"
    danger-bg: "#4B2C39"
  resources:
    prompt: "{colors.light.attention}"
    prompt-soft: "{colors.light.attention-bg}"
    skill: "{colors.light.primary}"
    skill-soft: "{colors.light.selection}"
    mcp: "{colors.light.sub}"
    mcp-soft: "{colors.light.field}"
    prompt-dark: "{colors.dark.attention}"
    prompt-dark-soft: "{colors.dark.attention-bg}"
    skill-dark: "{colors.dark.primary}"
    skill-dark-soft: "{colors.dark.selection}"
    mcp-dark: "{colors.dark.sub}"
    mcp-dark-soft: "{colors.dark.field}"
typography:
  heading:
    fontFamily: "Segoe UI Variable Display"
    fontSize: 18.5px
    fontWeight: 500
    lineHeight: 23.5px
  section:
    fontFamily: "Segoe UI Variable Text"
    fontSize: 17px
    fontWeight: 500
    lineHeight: 22px
  title:
    fontFamily: "Segoe UI Variable Text"
    fontSize: 15px
    fontWeight: 400
    lineHeight: 20px
  body:
    fontFamily: "Segoe UI Variable Text"
    fontSize: 14px
    fontWeight: 400
    lineHeight: 22px
  control:
    fontFamily: "Segoe UI Variable Text"
    fontSize: 13px
    fontWeight: 400
    lineHeight: 18px
  meta:
    fontFamily: "Segoe UI Variable Text"
    fontSize: 12px
    fontWeight: 400
    lineHeight: 17px
rounded:
  key: 6px
  icon: 8px
  control: 9px
  field: 10px
  row: 12px
  card: 12px
  group: 16px
  dialog: 18px
spacing:
  xs: 4px
  sm: 8px
  md: 12px
  lg: 16px
  xl: 24px
motion:
  navigate:
    duration: 180ms
    timingFunction: cubic-bezier(0.3333,1,0.6667,1)
  copied:
    duration: 1600ms
    timingFunction: linear
components:
  action:
    backgroundColor: "{colors.light.primary}"
    textColor: "{colors.light.on-primary}"
    typography: "{typography.control}"
    rounded: "{rounded.control}"
    height: 32px
  action-dark:
    backgroundColor: "{colors.dark.primary}"
    textColor: "{colors.dark.on-primary}"
    typography: "{typography.control}"
    rounded: "{rounded.control}"
    height: 32px
  selected-row:
    backgroundColor: "{colors.light.selection}"
    textColor: "{colors.light.ink}"
    rounded: "{rounded.row}"
    height: 54px
  attention:
    backgroundColor: "{colors.light.attention-bg}"
    textColor: "{colors.light.attention}"
    typography: "{typography.meta}"
    rounded: "{rounded.icon}"
  resource:
    backgroundColor: "{colors.light.surface}"
    textColor: "{colors.light.ink}"
    rounded: "{rounded.card}"
    height: 88px
  workspace:
    backgroundColor: "{colors.light.bg}"
    textColor: "{colors.light.ink}"
    padding: "{spacing.lg}"
    typography: "{typography.heading}"
  group:
    backgroundColor: "{colors.light.surface}"
    textColor: "{colors.light.sub}"
    rounded: "{rounded.group}"
    typography: "{typography.section}"
  input:
    backgroundColor: "{colors.light.surface}"
    textColor: "{colors.light.ink}"
    rounded: "{rounded.field}"
  shortcut:
    backgroundColor: "{colors.light.field}"
    textColor: "{colors.light.sub}"
    typography: "{typography.meta}"
    rounded: "{rounded.key}"
  match:
    backgroundColor: "{colors.light.match-bg}"
    textColor: "{colors.light.primary-hover}"
  copy-feedback:
    backgroundColor: "{colors.light.success-bg}"
    textColor: "{colors.light.success}"
    rounded: "{rounded.icon}"
  error:
    backgroundColor: "{colors.light.danger-bg}"
    textColor: "{colors.light.danger}"
    typography: "{typography.control}"
  attention-dot:
    backgroundColor: "{colors.light.marker}"
    height: 6px
  attention-dot-dark:
    backgroundColor: "{colors.dark.marker}"
    height: 6px
  current-tab:
    backgroundColor: "{colors.light.primary}"
    textColor: "{colors.light.on-primary}"
    typography: "{typography.control}"
  notification:
    backgroundColor: "{colors.light.surface}"
    textColor: "{colors.light.ink}"
    typography: "{typography.body}"
    rounded: "{rounded.card}"
  prompt-tile:
    backgroundColor: "{colors.resources.prompt-soft}"
    textColor: "{colors.resources.prompt}"
    rounded: "{rounded.field}"
    size: "36px"
  skill-tile:
    backgroundColor: "{colors.resources.skill-soft}"
    textColor: "{colors.resources.skill}"
    rounded: "{rounded.field}"
    size: "36px"
  mcp-tile:
    backgroundColor: "{colors.resources.mcp-soft}"
    textColor: "{colors.resources.mcp}"
    rounded: "{rounded.field}"
    size: "36px"
  settings-dark:
    backgroundColor: "{colors.dark.bg}"
    textColor: "{colors.dark.ink}"
  workspace-dark:
    backgroundColor: "{colors.dark.surface}"
    textColor: "{colors.dark.ink}"
    padding: "{spacing.lg}"
    typography: "{typography.heading}"
  group-dark:
    backgroundColor: "{colors.dark.surface}"
    textColor: "{colors.dark.sub}"
    rounded: "{rounded.group}"
    typography: "{typography.section}"
  input-dark:
    backgroundColor: "{colors.dark.surface}"
    textColor: "{colors.dark.ink}"
    rounded: "{rounded.field}"
  shortcut-dark:
    backgroundColor: "{colors.dark.field}"
    textColor: "{colors.dark.sub}"
    typography: "{typography.meta}"
    rounded: "{rounded.key}"
  match-dark:
    backgroundColor: "{colors.dark.match-bg}"
    textColor: "{colors.dark.primary-hover}"
  copy-feedback-dark:
    backgroundColor: "{colors.dark.success-bg}"
    textColor: "{colors.dark.success}"
    rounded: "{rounded.icon}"
  error-dark:
    backgroundColor: "{colors.dark.danger-bg}"
    textColor: "{colors.dark.danger}"
    typography: "{typography.control}"
  current-tab-dark:
    backgroundColor: "{colors.dark.primary}"
    textColor: "{colors.dark.on-primary}"
    typography: "{typography.control}"
  notification-dark:
    backgroundColor: "{colors.dark.surface}"
    textColor: "{colors.dark.ink}"
    typography: "{typography.body}"
    rounded: "{rounded.card}"
  prompt-tile-dark:
    backgroundColor: "{colors.resources.prompt-dark-soft}"
    textColor: "{colors.resources.prompt-dark}"
    rounded: "{rounded.field}"
    size: "36px"
  skill-tile-dark:
    backgroundColor: "{colors.resources.skill-dark-soft}"
    textColor: "{colors.resources.skill-dark}"
    rounded: "{rounded.field}"
    size: "36px"
  mcp-tile-dark:
    backgroundColor: "{colors.resources.mcp-dark-soft}"
    textColor: "{colors.resources.mcp-dark}"
    rounded: "{rounded.field}"
    size: "36px"
  attention-dark:
    backgroundColor: "{colors.dark.attention-bg}"
    textColor: "{colors.dark.attention}"
    typography: "{typography.meta}"
    rounded: "{rounded.icon}"
  selected-row-dark:
    backgroundColor: "{colors.dark.selection}"
    textColor: "{colors.dark.ink}"
    rounded: "{rounded.row}"
    height: "54px"
  section-rule:
    backgroundColor: "{colors.light.divider}"
    height: 1px
  input-outline:
    backgroundColor: "{colors.light.border}"
    height: 1px
  time-label:
    backgroundColor: "{colors.light.surface}"
    textColor: "{colors.light.dim}"
    typography: "{typography.meta}"
  section-rule-dark:
    backgroundColor: "{colors.dark.divider}"
    height: 1px
  input-outline-dark:
    backgroundColor: "{colors.dark.border}"
    height: 1px
  time-label-dark:
    backgroundColor: "{colors.dark.surface}"
    textColor: "{colors.dark.dim}"
    typography: "{typography.meta}"
---

# DingDong · 叮咚

## Overview

叮咚是每天会打开几十次的小窗口。用户常常一手还放在键盘上，正在另一款应用里写东西。打开后应该一眼找到刚才复制的内容、惯用的提示词，或一条需要自己回答的请求。复制成功，焦点和视线都应该留在原来的位置。

桌面保留「动态 / 资源库 / 剪贴板」顺序和单独的剪贴板模式。左上角沿用小熊猫的五种表情。窗口和任务栏图标都保留原有角色。先在 [UED 交互稿](docs/UED.html) 并排核对三个页面的层级、对齐与交互，再用真实窗口走查。设计文件依照 [Google DESIGN.md](https://github.com/google-labs-code/design.md/blob/main/docs/spec.md) 组织，当前基准为 Rust GPUI Windows 预览版。手机延续相同的语义，触控尺寸与导航采用 Android 规则。

## Colors

浅色主题使用不透明的纯白面板。输入框和分组用中性灰细线分隔。用户设置透明度后按其选择显示。深色主题使用深灰底与略亮的内容表面。主窗、设置、管理器和设备配对页共用 `@src/design.rs` 的颜色。

- 蓝色用于交互与焦点，底部当前页和列表选中行都用浅蓝底，当前页图标和文字用蓝色。命中搜索的文字用淡橙底，保留正文字重。
- 橙色圆点提示更新或待处理。需要接手的通知使用橙色提示图标和文字。绿色对勾表示复制成功或任务完成，红色用于删除、失败或敏感内容。
- 资源类型用文字与不同轮廓的图标辨别。Prompt、Skill 和 MCP 使用统一蓝色和不同轮廓。停用状态保留可读标题并加「已停用」。
- 小字按 [WCAG 对比度说明](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html) 在实际使用的纯色背景上至少达到 4.5:1。透明窗体、图像和用户自定义背景另做实测。避免在正文底下铺插画、半透明高光或彩虹渐变。

## Typography

Windows 用 Segoe UI Variable。品牌与数值用 Display，内容用 Text。中文优先回退到已安装的 Noto Sans SC 和 Microsoft YaHei UI。其他平台优先系统字体。较长的通知正文给 22 px 行高。桌面剪贴板正文用 13 px 常规字重，补充信息用 12 px，时间和次数用小号次要色。主导航、资源标题和会话内容使用常规字重，字号、间距和颜色表达层级。11 px 用于时间、次数、按键提示和角标。正文不要整段加粗。

标题过长时保持一行，保留时间和操作的完整宽度。允许摘要缩略，详情允许正常换行和滚动。中文、重音字母、组合表情不能截半个。用户的原文、文件名、命令和快捷键按原样显示。

## Layout

以 390 × 725 的主窗为常用起点。在 350 × 466 的可用区验证最短布局。保留 15–16 px 左右边距，组内间距 4–8 px，跨组 12–16 px。列表伸缩，头部、主标签和当前任务的操作栏保持可见。首屏优先展示真实内容。

- 主面板的 64 px 顶栏整条可拖。左键移动达到 4 个逻辑像素开始拖动，松开不触发原按钮。已有搜索词时，横向拖动选择文字，纵向达到 8 个逻辑像素才移动窗口。右键小熊猫查看快捷键、试听和更新。三个页面从底部切换，底栏预留独立空间。仅剪贴板模式隐藏底栏。窗口变窄时，长翻译可切换到带悬浮提示的图标。
- 设置默认 872 × 640，设备默认 560 × 462，按主窗口所在屏幕的可用面积收缩。语言切换器保留语言原名。设备窗口不足 530 px 宽时，二维码与操作上下排列。
- 剪贴板筛选的第一行是范围与排序，第二行放分组、类型、来源和分类。中文默认分组宽 74 px。排序始终靠右，清除靠左出现。图片和文本图标使用 30 × 30 px 的点击区，图片在 30 px 预览框内居中裁切，圆角 7 px。详情窗口按原始比例显示。
- 列表的左图标、标题、时间和最右侧动作沿同一竖线排列。剪贴板行高 54 px、步长 56 px。资源行高 88 px、步长 92 px。动态时间线的步长为 68 px。调整行高时同步更新虚拟列表与快捷键选行逻辑。
- 手机给拇指留出触控区域，优先让内容换行。系统大字体、横屏、软键盘弹出和离线时仍能操作主要按钮。

## Elevation & Depth

用背景与间距分组。剪贴板、资源列表和会话时间线都在连续底色上阅读。边线主要用在输入框、分栏、焦点和提醒状态。底栏与窗口一体，顶部用一条细线分区。反馈和浮动面板用轻投影。打开操作面板时遮罩拦截点击，避免误触下面的正文。

## Shapes

主窗图标按钮直径 30 px，搜索框高 38 px，筛选圆钮四周留 4 px。焦点用 1.5 px 的蓝色内描边。工具栏高 39 px。行底圆角 12 px，图标中心距左边 33 px，剪贴板正文距左边 56 px。正文按钮高 32 px、圆角 9 px。图标 16–19 px，圆点只表达连接、未读等状态。圆角随容器大小增加，长文和表格不套多层圆角卡。

## Motion & Micro-interaction

底部导航的蓝色选中背景在 180 ms 内滑到目标，快速切换时从当前位置继续。跟随系统减少动画设置。复制的对勾在约 1.6 秒后复原，连点以最近一次成功为准。取消拼接后留约 6.5 秒撤销。按钮点击区域始终保留，悬停只改变样式。不要用闪烁、循环呼吸或播放声音来吸引日常注意力。

## Voice & Content Strategy

用动词告诉用户下一步能做什么，例如「打开会话」「继续选择」「选择文件夹」。连接失败要给出能执行的恢复动作。区分已复制、已经发出粘贴指令、已送达设备和对方已查看。无法确定目标时给出手动粘贴的提示。

AI 能继续工作时保持安静。明确需要授权、补充信息或接手时再突出请求。同一会话的普通完成消息不能挡住仍未读的请求。参考 [Google PAIR 的人工控制建议](https://pair.withgoogle.com/guidebook-v2/patterns) 和 [Apple 的生成式 AI 交互指南](https://developer.apple.com/design/human-interface-guidelines/generative-ai)。

## Components

### 剪贴板与资源库

剪贴板一条内容只显示一次。无标题图片优先显示原始尺寸，下一行标记格式与大小。命名图片优先保留文件名或备注，命中的搜索片段优先于参数。所有预览按可见范围在后台加载，不改变行高。普通文本使用中性图标，蓝色留给链接、选中和操作。自动标题和原文相同时只显示正文，最多两行。代码用等宽字体。固定记录完全滚出视口后，最多两条非敏感记录可在计数位置直接复制。搜索、筛选和拼接都保留各自的操作区。手机把来源和时间放在内容下方，收藏与复制靠右，分隔线对齐正文。字号放大时优先保证按键可用。

按 Ctrl+F 搜索。修改查询后从第一条有效结果开始，方向键移动当前项。复制列有常驻按钮。右键与 Ctrl+K 共用操作定义。敏感记录和 MCP 配置的私密部分不得进入摘要、命中片段、操作面板标题或调试截图。拼接保留跨搜索的选择顺序，复制前可预览并重排。分页只改变阅读视口，复制使用整份正文。筛选可以组合，在窄窗里保留清除入口。切页后恢复草稿时，先核对每条内容和可用范围。参见 `@src/workspace/commands.rs` 与 `@src/design/matches.rs`。

### 动态

默认按来源客户端与会话合并。未读请求优先，保留历史前后翻阅和返回原会话。查找旧消息时展开单条记录保持已读标志原样。新消息到达不能套用旧消息的正文或旧的点击动作。分别标识同一会话里仍未读的其他请求。手机按打开时看到的事件 ID 发送已读，搜索查看时保留原状态。参见 `@src/activity_feed/view.rs` 与 `@src/store/activity_page.sql`。

### 图标与次级窗口

图标统一引用 `@src/design/glyphs.rs`，使用 Lucide 的轮廓资产，随包保留 `@assets/licenses/lucide.txt`。同一内容嵌入管理器时不重复窗口标题。独立编辑窗口按关闭按钮、Esc、Alt+F4 时遵守同一套未保存保护。Windows 可缩放标题必须在第二击抬起后发送缩放命令。移动达到 4 个逻辑像素后进入原生拖动，不得同时缩放。测试时模拟按住 20–80 毫秒再抬起，并确认输入框仍能双击选词。

## Do's and Don'ts

- 每个新增入口先说明用户要完成的具体任务。低频选项可以进入上下文操作面板，保留完整设置路径。
- 每次改动都在浅色、深色、窄窗、长中文、英文和西语界面复核。要覆盖首用、空数据、无匹配、载入、失败与离线状态。
- 测试鼠标快速点击、Tab、方向键、回车、Esc、中文输入法组合文字与系统减少动画。用独立数据验证复制和回粘，避免误改真实剪贴板。
- 不拿装饰、AI 生成长文或重复统计填充留白。不要为展示新功能而更改用户现有监听、通知、配对和同步偏好。
