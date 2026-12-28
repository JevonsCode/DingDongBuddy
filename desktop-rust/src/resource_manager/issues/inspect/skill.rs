use serde::Deserialize;

#[derive(Deserialize)]
struct Frontmatter {
    name: Option<String>,
    description: Option<String>,
}

pub(in crate::resource_manager::issues) fn skill_name(body: &str) -> Result<String, &'static str> {
    let body = body.strip_prefix('\u{feff}').unwrap_or(body);

    let mut lines = body.split_inclusive('\n');
    if lines.next().map(|line| line.trim_end_matches(['\r', '\n'])) != Some("---") {
        return Err("缺少 YAML 前置元数据");
    }
    let yaml_start = body.find('\n').ok_or("前置元数据未闭合")? + 1;
    let mut end = yaml_start;
    loop {
        let line = lines.next().ok_or("前置元数据未闭合")?;
        if line.trim_end_matches(['\r', '\n']) == "---" {
            break;
        }
        end += line.len();
    }
    let yaml = &body[yaml_start..end];
    let fm: Frontmatter = serde_yaml::from_str(yaml).map_err(|_| "前置元数据解析失败")?;

    let name = fm.name.unwrap_or_default().trim().to_owned();
    let desc = fm.description.unwrap_or_default().trim().to_owned();

    if name.is_empty() {
        return Err("name 不能为空");
    }
    if name.len() > 64 {
        return Err("name 长度不能超过 64");
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err("name 只能包含小写字母、数字和连字符");
    }
    if name.starts_with('-') || name.ends_with('-') {
        return Err("name 不能以连字符开头或结尾");
    }
    if name.contains("--") {
        return Err("name 不能包含连续连字符");
    }

    if desc.is_empty() {
        return Err("description 不能为空");
    }
    if desc.encode_utf16().count() > 1024 {
        return Err("description 长度不能超过 1024");
    }

    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_unicode_and_multiline() {
        let body = "---\nname: hello-world\n\
            description: |\n  你好\n  world\n---";
        assert_eq!(skill_name(body).unwrap(), "hello-world");
    }

    #[test]
    fn invalid_delimiters() {
        assert_eq!(skill_name("hello"), Err("缺少 YAML 前置元数据"));
        assert_eq!(skill_name("---\nname: x\n"), Err("前置元数据未闭合"));
        assert_eq!(
            skill_name("---\nname: x\n---\nnot yaml"),
            Err("description 不能为空")
        );
    }

    #[test]
    fn invalid_name() {
        assert_eq!(
            skill_name("---\nname: -bad\n---"),
            Err("name 不能以连字符开头或结尾")
        );
        assert_eq!(
            skill_name("---\nname: a--b\n---"),
            Err("name 不能包含连续连字符")
        );
        assert_eq!(
            skill_name("---\nname: Bad\n---"),
            Err("name 只能包含小写字母、数字和连字符")
        );
    }

    #[test]
    fn invalid_description() {
        assert_eq!(
            skill_name("---\nname: ok\n---"),
            Err("description 不能为空")
        );
        let long = "a".repeat(1025);
        assert_eq!(
            skill_name(&format!("---\nname: ok\ndescription: {}\n---", long)),
            Err("description 长度不能超过 1024")
        );
    }
}
