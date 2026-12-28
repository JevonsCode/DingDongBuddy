use regex::Regex;
use std::sync::LazyLock;
const FENCE: &str = "```";
const BACKTICK: char = '`';
static PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:#{1,6}\s+|[-*+]\s+|\d+[.)]\s+)").unwrap());
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]+)\]\([^)]+\)").unwrap());
static END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.{8,}?[。！？!?.])(?:\s|$)").unwrap());
static QUOTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"「[^」\n]{0,80}」|『[^』\n]{0,80}』|“[^”\n]{0,80}”|"[^"\n]{0,80}"|《[^》\n]{0,80}》|‘[^’\n]{0,80}’"#).unwrap()
});
static MARK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[^A-Za-z0-9\x{3400}-\x{9fff}]*(?:DingDong|FULI)(?:\s*(?:[·•|｜:：—-].*)?)$")
        .unwrap()
});
fn clean(line: &str) -> Option<String> {
    let line = line.trim();
    if line.is_empty()
        || line.starts_with("::")
        || line.starts_with("![")
        || line.starts_with(FENCE)
    {
        return None;
    }
    let line = PREFIX.replace(line, "");
    let line = LINK
        .replace_all(&line, "$1")
        .replace(['*', '_', BACKTICK], "");
    let value = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if value.is_empty()
        || MARK.is_match(&value)
        || matches!(
            value
                .trim_end_matches([':', '：'])
                .to_ascii_lowercase()
                .as_str(),
            "完成" | "完成情况" | "结果" | "总结" | "结论" | "done" | "result" | "summary"
        )
    {
        return None;
    }
    Some(value)
}
fn bounded(value: &str, limit: usize) -> String {
    let mut chars = value.chars();
    let mut result: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        result.push('…')
    }
    result
}
pub(super) fn display(raw: &str, waiting: bool) -> (Option<String>, Option<String>) {
    let mut lines = raw.lines().filter_map(clean);
    let Some(first) = lines.next() else {
        return (None, None);
    };
    let headline = END
        .captures(&first)
        .and_then(|v| v.get(1))
        .map_or(first.as_str(), |v| v.as_str())
        .trim_end_matches([':', '：'])
        .trim_end();
    let summary = bounded(headline, 96);
    // Preserve a meaningful title, but don't lead a notification about a
    // pending decision with "All tests passed". Keep the full detail below.
    let summary = if waiting && passive_status(&summary) {
        request_sentence(raw).unwrap_or(summary)
    } else {
        summary
    };
    let detail = bounded(
        &std::iter::once(first)
            .chain(lines)
            .collect::<Vec<_>>()
            .join("\n"),
        720,
    );
    let detail = (detail != summary).then_some(detail);
    (Some(summary), detail)
}
// A question mark alone (or "please" in a courtesy line) is not a handoff.
// Match a requested action, a specific human dependency, or a decision.
static ACTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:请|麻烦|烦请|需要|还需|有待|等待|等|等候)(?:你|您|用户|本人|人工|负责人|管理员)?(?:先|重新|手动|亲自|在.{1,18}?(?:里|中|上))?(?:确认|审批|批准|授权|放行|允许|接管|接手|操作|处理|回复|答复|选择|决定|裁决|拍板|提供|补充|输入|粘贴|告诉我|指定|登录|登陆|扫码|验证|解锁|签字|签名|同意|点击|点一下|打开|上传|发送|填写|绑定|连接|插入|完成验证|完成登录|切换账号)",
        r"|(?:需要|还需|等待|等候)(?:你|您|用户|人工|负责人|管理员)(?:的)?(?:帮助|意见|反馈|回应|许可|介入|批准|决定|指示|确认|授权|回复|输入|下一步操作)",
        r"|(?:需要你|需要您|等你|等您|请你|请您).{0,30}(?:才能|才可以|后再|继续|登录|确认|提供|选择|处理|拍板|授权|扫码|批准)",
        r"|(?:请|麻烦)(?:你|您)?(?:用手机|在.{0,14}?(?:设备|弹窗|手机|电脑|浏览器|终端)(?:上|中|里)?)?(?:扫一下|扫描|点选|点\s+后|同意配对|完成验证|完成授权|把.{1,14}(?:填|输|粘贴|复制)到)",
        r"|(?:还缺|就差|只差|仍缺|还差)(?:你|您|用户)(?:的)?(?:批准|授权|回复|确认|选择|决定|签名|操作)",
        r"|(?:你|您)(?:来|负责)(?:决定|选择|确认|批准)|(?:你能|能否|可以请你).{0,28}(?:同意|配对|登录|扫码|输入|验证|批准).{0,12}[?？]",
        r"|(?:要把|要将|我该|你想|你要|你希望|用|选).{1,36}还是.{1,32}[?？]",
        r"|(?:请确定|请先选择|待裁决|等待人工|需确认|等待批准|待你|待您|等你|等您|由你|由您|要你|你确认后|待审批|待授权)(?:确认|决定|选择|拍板|回复|操作|处理|授权|审批|批准|$|[ ，。])",
        r"|(?:卡在|受阻于|需要重新)(?:.{0,12})(?:授权|审批|登录|权限|验证|扫码)",
        r"|(?:需要我|要我|是否|可否|能否|要不要|你想|你希望|你选|你要|你能|用哪|选哪|哪个|哪一个|哪种).{0,46}(?:发布|提交|批准|执行|删除|切换|授权|提供|选择|确认|继续|部署|覆盖|合并|方案|版本|目录|环境|分支|账号|文件|路径|操作|还是).{0,40}[?？]",
        r"|(?:继续|确认|允许|批准|同意|授权|接着做|执行)(?:吗|么)[?？]|(?:你|您)(?:怎么选|选哪个|想选哪个)[?？]",
        r"|(?:选择|选|用|保留|采用|部署到|发布到|切换到).{1,30}还是.{1,30}[?？]",
        r"|\b(?:please|could you|can you|would you|you (?:need to|must)|i need you to) (?:first |manually |re-)?(?:confirm|approve|grant|authorize|allow|choose|select|decide|specify|provide|paste|enter|send|share|reply|answer|tell me|sign in|log in|take over|unlock|click|upload|scan|verify|connect|complete|accept|enable)\b",
        r"|\b(?:need(?:s)?|waiting (?:for|on)|awaiting|requires?) (?:your|user|human|manual) (?:approval|authorization|confirmation|decision|permission|input|reply|response|action|intervention|help|choice|sign.off|consent|review)\b",
        r"|\b(?:waiting for you to|waiting on you|action required|approval required|input required|permission required|sign.in required|blocked (?:on|by) (?:login|approval|authentication))\b",
        r"|\b(?:should i|shall i|can i|may i|do you want me to|would you like me to|which (?:one|option|branch|file|version|folder|account|environment|path|project)|what (?:name|value|file|path|branch|version|account)).{1,90}\?",
        r"|\b(?:blocked|paused|cannot (?:continue|proceed)|can't (?:continue|proceed)|waiting) (?:here )?(?:until|for) you(?: to)? (?:approve|confirm|select|choose|verify|log in|sign in|provide|authorize|grant|unlock|respond|reply|accept)\b",
        r"|\b(?:necesito que|puedes|podrías) (?:iniciar sesión|elegir|elijas|autorizar|autorices|confirmar|confirmes|aprobar|apruebes|seleccionar|selecciones)\b",
        r"|(?:\bnecesito (?:tu|su) (?:aprobación|confirmación|ayuda|autorización)|\bpor favor,? (?:confirma|elige|selecciona|autoriza|inicia sesión)|¿(?:puedo continuar|qué opción|confirmas|autorizas))\b"
    )).unwrap()
});

static NON_ACTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:不需要|不必|无需|无须|不用|不再需要|不用再|不需|不要求|不等待|没有(?:再)?(?:等待|等你|需要|要求)|请勿|请不要|无需再|不再等|已(?:经)?(?:获得|完成)(?:授权|确认))",
        r"|(?:如果|假如|如有|如需|有需要|若需|可选|供参考|示例|举例|比如|仅供|提示语|文案|下次|届时|要不要我顺便|你还需要|还需要我|我会(?:再)?请|请稍候|请稍等|请耐心)",
        r"|(?:已(?:经)?(?:修复|解决|修好|处理完|处理了)|(?:之前|当时|曾经|原先).{0,12}(?:确认|授权|登录|选择)|我还?需要(?:先|再)?(?:确认|检查|验证|查看)|(?:等你|需要你|需要您|需要人).{0,12}时(?:再|才|会|提醒)|(?:登录|授权|确认|选择)(?:的)?(?:问题|提示|流程|逻辑|文案|场景))",
        r"|\b(?:no (?:further |more )?(?:action|approval|input|confirmation|permission|response|intervention|need)|nothing (?:is )?(?:needed|required)|(?:do not|does not|don't|doesn't|didn't|won't) (?:need|require|wait)|no longer|not (?:needed|required|waiting)|if (?:you|needed|necessary)|optional|for example|example:|anything else|would you also like|please wait|already (?:fixed|approved|resolved)|fixed (?:a|the) (?:bug|issue))\b",
        r"|(?:我还?需要(?:先|再|重新|手动)?(?:登录|登陆|授权|连接|输入|选择|提供|处理|审批|批准)|(?:服务|接口|页面|脚本|应用|系统|网站|程序)需要(?:授权|登录|验证)|(?:可能|届时|以后|将来|过会儿|稍后|下次)(?:还|会|将)?需要(?:你|您)?)",
        r"|(?:(?:等|等待|重试)(?:登录|授权|确认|验证)(?:页面|接口|服务|结果|回调|请求|状态)(?:的)?(?:返回|响应|加载|恢复|结束|完成)?)",
        r"|(?:待确认的(?:文字|样式|标签)|(?:需要|需)(?:登录|授权|验证|审批)的(?:页面|接口|功能|用户|问题)|是否需要(?:登录|确认|授权)|已经?自动(?:续期|继续|处理))",
        r"|\b(?:no manual (?:action|approval|input)|no (?:user|human) (?:input|action)|already (?:logged|signed) in|not waiting|currently retrying)\b",
        r"|\b(?:no necesitas|no hace falta|no se requiere|si quieres|si lo deseas|por ejemplo)\b"
    )).unwrap()
});

// An untyped use of the help tool normally means a handoff, but some
// clients send their routine status reports there as well.
static PASSIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:已(?:经)?(?:全部|顺利|成功)?(?:完成|处理完|搞定|结束|通过|修复|提交|发布|部署|保存)|任务完成|全部通过|测试通过|构建成功|进度更新|正在(?:处理|构建|运行|测试|等待|重试)|自动重试|等待\s*(?:服务器|服务响应|测试|构建|网络|队列|ci)|还有什么|还需要我|无需|不需要|不用你|请稍等)",
        r"|\b(?:done|finished|completed|all set|all tests passed|build succeeded|task complete|progress update|working on|in progress|waiting (?:for|on) (?:ci|tests|the build|the server)|retrying|no action|anything else|please wait|tarea completada|sin intervención)\b"
    )).unwrap()
});

pub(super) fn passive_status(raw: &str) -> bool {
    let lower = raw.to_lowercase();
    PASSIVE.is_match(&lower) || NON_ACTION.is_match(&lower) || REFERENCE.is_match(&lower)
}

static INLINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x60[^\x60\n]*\x60|https?://\S+").unwrap());

// Conditional offers and quotations apply to the whole sentence. Other
// negations (e.g. "无需提供密码") apply only to their own clause.
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:如果|假如|如需|如有需要|仅当|可选步骤|举个例子|示例|测试用例|说明文档|文档中|日志中|示范|提示文案|曾提示|之前提示|界面显示|比如)",
        r"|\b(?:if (?:you|needed|necessary)|only if|for example|(?:documentation )?example|the (?:old )?(?:prompt|label|message) (?:said|reads)|si quieres|si lo deseas|por ejemplo)\b"
    )).unwrap()
});

fn needs_handoff(sentence: &str) -> bool {
    if REFERENCE.is_match(sentence) {
        return false;
    }
    // Separate an independent positive request from a resolved step. Keep
    // Spanish "por favor, confirma" together and handle full-width commas.
    let normalized = sentence.replace("por favor, ", "por favor ");
    normalized
        .split([',', '，'])
        .any(|clause| !NON_ACTION.is_match(clause) && ACTION.is_match(clause))
}

pub(super) fn attention(raw: &str) -> bool {
    request_sentence(raw).is_some()
}

fn request_sentence(raw: &str) -> Option<String> {
    let mut code = false;
    for line in raw.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with(FENCE) || trimmed.starts_with("~~~") {
            code = !code;
            continue;
        }
        if code || trimmed.starts_with(['|', '>']) {
            continue;
        }
        let inline = INLINE.replace_all(line, " ");
        if let Some(line) = clean(&inline) {
            let lower = line.to_lowercase();
            if lower.starts_with("fuli ·") || lower.starts_with("dingdong ·") {
                continue;
            }
            let plain = QUOTED.replace_all(&line, " ");
            // A completed step and a pending operation can share a line.
            for sentence in plain.split_inclusive(['。', '！', '？', '；', ';', '!', '?', '.'])
            {
                let sentence = sentence.trim();
                if needs_handoff(&sentence.to_lowercase()) {
                    return Some(if crate::classify::private_title(sentence).is_some() {
                        "请回到当前会话中确认下一步。".to_owned()
                    } else {
                        bounded(sentence, 96)
                    });
                }
            }
        }
    }
    None
}
