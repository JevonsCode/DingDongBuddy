//! Regression examples for automatic, untyped, cleaned final replies.
//! Explicit permission and progress events must win over prose.
use super::{message, needs_attention, untyped_help};
use serde_json::json;

const REQUESTS: &[&str] = &[
    "已修好检索，现在请授权发布。",
    "已解决权限问题，不过还需要你确认目标目录。",
    "不需要重装，现在请登录才能继续。",
    "我现在停在双重验证页面，请在手机上点一下允许。",
    "还差一步，请把验证码填到当前浏览器里。",
    "等你选一个目录我才能继续。",
    "等你决定下一步怎么做。",
    "需要你在电脑端批准配对。",
    "请在另一台设备完成验证。",
    "已经到授权页了，请你点「允许」后回复我。",
    "请用手机扫一下二维码，验证后我再继续。",
    "你想保留哪份文件？",
    "要把这个包发到测试环境还是正式环境？",
    "你能在手机上同意配对吗？",
    "我这边已经就绪，还缺你的确认。",
    "你来决定用方案一还是方案二。",
    "请你选择测试账号，无需提供密码。",
    "确认后我才能继续，麻烦你授权。",
    "I’m paused until you approve this operation.",
    "I’m blocked until you select an account.",
    "Please sign in on your phone to continue.",
    "Could you paste the code into the sign-in form?",
    "The tests passed, but I still need your approval.",
    "Please approve the deployment, no password required.",
    "I need you to enter the verification code.",
    "Can you authorize this on your phone?",
    "¿Puedes iniciar sesión para continuar?",
    "Necesito que elijas la carpeta de destino.",
    "Para continuar, por favor, confirma el acceso.",
];
const ROUTINE: &[&str] = &[
    "这是我准备继续做的检查，我需要登录测试账号。",
    "我需要先登录再检查，接下来会自动执行。",
    "服务需要授权访问，正在自动续期。",
    "配置选择已完成，正在等待后台处理。",
    "下次需要授权时，我会再提醒你。",
    "已经不需要你扫码了。",
    "仅当你需要登录时才会出现这个提示。",
    "授权已完成，现在可以继续运行。",
    "过会儿可能需要你确认。",
    "如需恢复，请登录后再试。",
    "以后如果需要你授权，我会再问。",
    "请在需要时登录管理后台。",
    "需要登录的页面都做了样式调整。",
    "我已经确认是否需要登录，测试通过。",
    "测试用例：请确认目标路径。",
    "这是说明文档中的步骤：请点击允许。",
    "系统曾提示请确认，然后已经自动继续了。",
    "已关闭弹窗里要求用户点击确认的按钮。",
    "我正在等登录接口返回，不用操作。",
    "关于权限的问题已经解决，无需再登录。",
    "构建还在运行，请稍等，我会继续。",
    "如果感兴趣，你可以选择另一种样式。",
    "Please log in only if you want to try this manually.",
    "I need to sign in again, retrying automatically.",
    "The demo includes a ‘Please approve’ label.",
    "The old prompt said: Please choose a file.",
    "Documentation example: please log in.",
    "You don’t need to approve anything.",
    "The app no longer requires your input.",
    "No manual action required.",
    "I am not waiting for your approval.",
    "Your approval is no longer required.",
    "No necesitas iniciar sesión.",
    "Si lo deseas, por favor, elige otro ejemplo.",
];
#[test]
fn requests_are_not_masked_by_an_unrelated_status() {
    let missed = REQUESTS
        .iter()
        .filter(|x| !message::attention(x))
        .collect::<Vec<_>>();
    assert!(missed.is_empty(), "{missed:?}");
}
#[test]
fn examples_self_actions_and_future_requests_remain_quiet() {
    let false_alarms = ROUTINE
        .iter()
        .filter(|x| message::attention(x))
        .collect::<Vec<_>>();
    assert!(false_alarms.is_empty(), "{false_alarms:?}");
}
#[test]
fn explicit_event_and_message_types_have_priority() {
    for key in ["notificationKind", "kind", "notification_type"] {
        for (kind, expected) in [
            ("approval_request", true),
            ("request_user_input", true),
            ("completion", false),
            ("progress", false),
        ] {
            assert_eq!(
                needs_attention(
                    &json!({(key):kind,"message":if expected {"完成"}else{"请批准发布"}})
                ),
                expected
            );
        }
    }
    assert!(untyped_help(&json!({})));
    assert!(untyped_help(
        &json!({"message":"等待 CI。","detail":"请批准发布。"})
    ));
}

#[test]
fn actionable_headline_replaces_routine_status_but_not_a_deliberate_title() {
    let text = "所有测试通过。\n请在手机上确认登录。";
    let (headline, detail) = message::display(text, true);
    assert_eq!(headline.as_deref(), Some("请在手机上确认登录。"));
    assert_eq!(detail.as_deref(), Some(text));
    let english = "All tests passed. Please choose the target.";
    assert_eq!(
        message::display(english, true).0.as_deref(),
        Some("Please choose the target.")
    );
    assert_eq!(
        message::display(english, false).0.as_deref(),
        Some("All tests passed.")
    );
    assert_eq!(
        message::display("**部署确认**\n请授权发布。", true)
            .0
            .as_deref(),
        Some("部署确认")
    );
    let input = "所有测试通过。\n请确认 \x60INTERNAL_DRAFT_CODE\x60 后继续。";
    assert!(
        !message::display(input, true)
            .0
            .unwrap()
            .contains("INTERNAL")
    );
}
#[test]
fn structured_status_reports_and_examples_do_not_call_the_user() {
    for line in [
        "测试用例：请同意。",
        "No manual action required.",
        "Si lo deseas, por favor, elige otra opción.",
        "The old prompt said: Please approve.",
    ] {
        assert!(!untyped_help(&json!({"message":line})), "{line}");
    }
}
