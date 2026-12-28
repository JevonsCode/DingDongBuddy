use super::Repository;
use crate::session_launch::codex_rpc;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Review {
    #[default]
    Unchecked,
    Unavailable,
    Missing,
    Mismatch,
    Untrusted,
    Modified,
    Trusted,
    Managed,
    Failed,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Receipt {
    pub(super) key: String,
    pub(super) hash: String,
}
#[derive(Clone, Debug, Default)]
pub(super) struct Status {
    pub(super) review: Review,
    pub(super) enabled: bool,
    pub(super) receipt: Option<Receipt>,
    pub(super) detail: String,
}
impl Status {
    fn state(review: Review) -> Self {
        Self {
            review,
            ..Self::default()
        }
    }
    fn operational(&self) -> bool {
        self.enabled && matches!(self.review, Review::Trusted | Review::Managed)
    }
    pub(super) fn repairable(&self) -> bool {
        self.receipt.is_some()
            && !self.operational()
            && matches!(
                self.review,
                Review::Untrusted | Review::Modified | Review::Trusted
            )
    }
    pub(super) fn caption(&self) -> &'static str {
        match self.review {
            Review::Unchecked => "尚未检查",
            Review::Unavailable => "未发现 Codex App Server",
            Review::Missing => "未配置完成 Hook",
            Review::Mismatch => "完成 Hook 与当前应用不匹配",
            Review::Untrusted => "等待信任",
            Review::Modified => "完成 Hook 已更改",
            Review::Trusted if self.enabled => "已信任并启用",
            Review::Trusted => "已信任，当前停用",
            Review::Managed if self.enabled => "策略托管，已启用",
            Review::Managed => "策略托管，已停用",
            Review::Failed => "检查失败",
        }
    }
}
#[derive(Clone)]
struct Expected {
    exe: PathBuf,
    profile: PathBuf,
    home: PathBuf,
    default_profile: bool,
}

/// Only compare fixed arguments. The inventoried command is never executed.
fn command_words(raw: &str) -> Option<Vec<String>> {
    if raw.contains(['\0', '\r', '\n']) {
        return None;
    }
    let mut out = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut present = false;
    for ch in raw.chars() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                if q == '"' && (matches!(ch, '$' | '`') || cfg!(windows) && matches!(ch, '%' | '!'))
                {
                    return None;
                }
                word.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
            present = true;
        } else if ch.is_whitespace() {
            if present {
                out.push(std::mem::take(&mut word));
                present = false;
            }
        } else if matches!(
            ch,
            '&' | '|' | ';' | '<' | '>' | '$' | '`' | '(' | ')' | '^' | '%' | '!' | '*' | '?'
        ) {
            return None;
        } else {
            word.push(ch);
            present = true;
        }
    }
    if quote.is_some() {
        return None;
    }
    if present {
        out.push(word);
    }
    Some(out)
}
fn same_path(a: &Path, b: &Path) -> bool {
    a.is_absolute() && b.is_absolute() && a.components().eq(b.components())
}
impl Expected {
    fn exact_command(&self, raw: &str) -> bool {
        let Some(words) = command_words(raw) else {
            return false;
        };
        let Some(exe) = words.first() else {
            return false;
        };
        if !same_path(Path::new(exe), &self.exe) {
            return false;
        }
        match &words[1..] {
            [opt, profile, stop, source, name] => {
                opt == "--profile"
                    && same_path(Path::new(profile), &self.profile)
                    && stop == "--notify-stop"
                    && source == "--source"
                    && name == "Codex"
            }
            [stop, source, name] => {
                self.default_profile
                    && stop == "--notify-stop"
                    && source == "--source"
                    && name == "Codex"
            }
            _ => false,
        }
    }
    fn inspect(&self, response: &Value) -> Result<Status> {
        let hooks = response["data"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|r| r["hooks"].as_array())
            .context("Codex 没有返回可验证的 Hook 状态。")?;
        let mut family = hooks.iter().filter(|v| {
            let command = v["command"].as_str().unwrap_or_default();
            v["eventName"]
                .as_str()
                .is_some_and(|s| s.replace('_', "").eq_ignore_ascii_case("stop"))
                && v["handlerType"] == "command"
                && (self.exact_command(command)
                    || command.to_ascii_lowercase().contains("dingdong")
                        && command.contains("--notify-stop"))
        });
        let Some(row) = family.next() else {
            return Ok(Status::state(Review::Missing));
        };
        ensure!(
            family.next().is_none(),
            "检测到多条 DingDong 完成 Hook，请核对重复项。"
        );
        let source = row["sourcePath"].as_str().map(Path::new);
        if row["source"] != "user"
            || !source.is_some_and(|p| same_path(p, &self.home.join(".codex/config.toml")))
            || !self.exact_command(row["command"].as_str().unwrap_or_default())
        {
            return Ok(Status::state(Review::Mismatch));
        }
        let review = if row["isManaged"] == true || row["trustStatus"] == "managed" {
            Review::Managed
        } else {
            match row["trustStatus"].as_str() {
                Some("trusted") => Review::Trusted,
                Some("untrusted") => Review::Untrusted,
                Some("modified") => Review::Modified,
                _ => Review::Failed,
            }
        };
        let field = |key: &str| {
            row[key]
                .as_str()
                .filter(|v| {
                    !v.trim().is_empty() && v.len() <= 1024 && !v.chars().any(char::is_control)
                })
                .map(str::to_owned)
        };
        let receipt = field("key")
            .zip(field("currentHash"))
            .map(|(key, hash)| Receipt { key, hash });
        Ok(Status {
            review,
            enabled: row["enabled"] == true,
            receipt,
            detail: String::new(),
        })
    }
    fn exchange(
        &self,
        reader: impl Read,
        writer: impl Write,
        expected: Option<&Receipt>,
        preview: bool,
    ) -> Result<Status> {
        let mut rpc = codex_rpc::Connection::start(
            reader,
            writer,
            json!({"experimentalApi":true,"requestAttestation":false}),
        )?;
        let query = json!({"cwds":[self.home]});
        let mut current = self.inspect(&rpc.request("hooks/list", query.clone())?)?;
        let Some(expected) = expected else {
            return Ok(current);
        };
        if !current.repairable() {
            return Ok(current);
        }
        if current.receipt.as_ref() != Some(expected) {
            current.review = Review::Modified;
            current.detail = crate::locale::ui("复核后 Hook 已变更，请核对新哈希。").into();
            return Ok(current);
        }
        if preview {
            current.detail = crate::locale::ui("DEV 预览：将信任并启用这个哈希。").into();
            return Ok(current);
        }
        rpc.request("config/batchWrite",json!({"edits":[{"keyPath":"hooks.state","value":{(expected.key.clone()):{"enabled":true,"trusted_hash":expected.hash}},"mergeStrategy":"upsert"}],"reloadUserConfig":true}))?;
        let after = self.inspect(&rpc.request("hooks/list", query)?)?;
        ensure!(
            after.operational() && after.receipt.as_ref() == Some(expected),
            "Codex 未确认已启用并信任同一 Hook。"
        );
        Ok(after)
    }
}

pub(super) fn check(repo: &Repository, expected: Option<Receipt>) -> Status {
    let program = std::env::var_os("CODEX_CLI_PATH")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
        .or_else(|| crate::session_launch::executable("codex"));
    let Some(program) = program else {
        return Status::state(Review::Unavailable);
    };
    let result = (|| {
        let root = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("XDG_DATA_HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| repo.home.join(".local/share"));
        let default = root.join(if cfg!(feature = "preview") {
            "DingDong GPUI Preview/Rust-R10"
        } else {
            "DingDong Native"
        });
        let policy = Expected {
            exe: std::env::current_exe()?,
            profile: repo.profile.clone(),
            home: repo.home.clone(),
            default_profile: same_path(&default, &repo.profile),
        };
        codex_rpc::run(
            &program,
            Some(&repo.home),
            Duration::from_secs(10),
            move |reader, writer| {
                policy.exchange(reader, writer, expected.as_ref(), cfg!(feature = "preview"))
            },
        )
    })();
    result.unwrap_or_else(|e| Status {
        review: Review::Failed,
        detail: e.to_string(),
        ..Default::default()
    })
}
#[cfg(test)]
mod tests;
