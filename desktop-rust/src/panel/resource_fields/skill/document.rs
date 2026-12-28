use anyhow::{Context, Result, ensure};
pub(super) fn slug(input: &str) -> String {
    let ascii = input.to_lowercase();
    let mut out = String::new();
    let mut separator = false;
    for ch in ascii.chars() {
        if ch.is_ascii_alphanumeric() {
            if separator && !out.is_empty() {
                out.push('-');
            }
            out.push(ch);
            separator = false;
        } else {
            separator = true;
        }
    }
    if out.is_empty() {
        "untitled-skill".into()
    } else {
        out
    }
}
pub(super) fn template(title: &str) -> String {
    let s = slug(title);
    let name = s
        .split('-')
        .map(|word| {
            let mut text = word.to_owned();
            text[0..1].make_ascii_uppercase();
            text
        })
        .collect::<Vec<_>>()
        .join(" ");
    format!("---\nname: {s}\ndescription: \"\"\n---\n\n# {name}")
}
struct Parsed<'a> {
    name: Option<String>,
    description: Option<String>,
    kept: Vec<&'a str>,
    instructions: String,
}
fn scalar(value: &str) -> String {
    if let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        return serde_json::from_str::<String>(value).unwrap_or_else(|_| inner.into());
    }
    if let Some(inner) = value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
        return inner.replace("''", "'");
    }
    value.into()
}
fn block(marker: &str, lines: &[&str]) -> String {
    let indent = lines
        .iter()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.chars().take_while(|v| v.is_whitespace()).count())
        .min()
        .unwrap_or_default();
    let lines = lines
        .iter()
        .map(|s| s.chars().skip(indent).collect::<String>())
        .collect::<Vec<_>>();
    if marker.starts_with('|') {
        return lines.join("\n").trim_end().into();
    }
    let mut text = String::new();
    let mut paragraph = false;
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            paragraph = true;
            continue;
        }
        if !text.is_empty() {
            text.push(if paragraph { '\n' } else { ' ' });
        }
        text.push_str(line);
        paragraph = false;
    }
    text
}
fn parse(s: &str) -> Option<Parsed<'_>> {
    let mut lines = s.trim_start_matches('\u{feff}').trim().lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let mut head = Vec::new();
    loop {
        let line = lines.next()?;
        if line.trim() == "---" {
            break;
        }
        head.push(line);
    }
    let mut read = Parsed {
        name: None,
        description: None,
        kept: vec![],
        instructions: lines.collect::<Vec<_>>().join("\n"),
    };
    let mut iter = head.into_iter().peekable();
    while let Some(line) = iter.next() {
        let Some((key, value)) = line
            .split_once(':')
            .filter(|(k, _)| matches!(k.trim_end(), "name" | "description"))
        else {
            if !line.trim().is_empty() {
                read.kept.push(line);
            }
            continue;
        };
        let value = value.trim();
        let text = if matches!(value, ">" | "|" | ">+" | ">-" | "|+" | "|-") {
            let mut rows = vec![];
            while iter
                .peek()
                .is_some_and(|v| v.is_empty() || v.starts_with([' ', '\t']))
            {
                rows.push(iter.next().unwrap());
            }
            block(value, &rows)
        } else {
            scalar(value)
        };
        if key.trim_end() == "name" {
            read.name = Some(text);
        } else {
            read.description = Some(text);
        }
    }
    Some(read)
}
pub(super) fn metadata(s: &str) -> Option<(String, String)> {
    let text = s.replace("\r\n", "\n");
    let doc = parse(&text)?;
    Some((doc.name?.trim().into(), doc.description?.trim().into()))
}
pub(super) fn encode(title: &str, body: &str) -> Result<String> {
    let body = body.replace("\r\n", "\n");
    let doc = parse(&body).context("SKILL.md 需要 YAML 头部和使用说明")?;
    let description = doc.description.as_deref().unwrap_or("").trim();
    ensure!(!description.is_empty(), "Skill 使用说明不能为空");
    let mut out = vec![
        "---".into(),
        format!("name: {}", slug(title)),
        format!("description: {}", serde_json::to_string(description)?),
    ];
    out.extend(doc.kept.into_iter().map(str::to_owned));
    out.extend(["---".into(), String::new(), doc.instructions.trim().into()]);
    Ok(out.join("\n").trim_end().into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_frontmatter_preserves_unknown_maps_and_unicode() {
        let input = "---\r\nname: old\r\ndescription: >-\r\n  检查\r\n  release\r\nmetadata:\r\n  brackets: '[ok]'\r\n---\r\n\r\nInstructions 中文.";
        let text = encode(" Next Tool ", input).unwrap();
        assert_eq!(
            metadata(&text),
            Some(("next-tool".into(), "检查 release".into()))
        );
        assert!(text.contains("metadata:\n  brackets: '[ok]'"));
        assert!(text.ends_with("Instructions 中文."));
        assert_eq!(slug("星 星"), "untitled-skill");
        let compatible=encode("One"," --- \nname : old\ndescription: first\ndescription : 123\nunknown: quoted value\n---\ndemo").unwrap();
        assert_eq!(metadata(&compatible), Some(("one".into(), "123".into())));
        assert!(compatible.contains("unknown: quoted value"));
        assert!(encode("Tool", &template("Tool")).is_err());
    }
}
