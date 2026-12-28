use super::{Res, marker};

type Slots<'a> = [Option<&'a str>; 5];

struct Address<'a> {
    scheme: &'a str,
    slots: Slots<'a>,
}

fn split(raw: &str) -> Option<Address<'_>> {
    let (scheme, tail) = raw.split_once("://")?;
    if scheme != "http" && scheme != "https" {
        return None;
    }

    let (remainder, fragment) = match tail.split_once('#') {
        Some((r, f)) => (r, Some(f)),
        None => (tail, None),
    };

    let (remainder, query) = match remainder.split_once('?') {
        Some((r, q)) => (r, Some(q)),
        None => (remainder, None),
    };

    let (authority, path_after_slash) = match remainder.split_once('/') {
        Some((a, p)) => (a, Some(p)),
        None => (remainder, None),
    };

    let (userinfo, host) = match authority.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, authority),
    };

    if host.is_empty() {
        return None;
    }

    Some(Address {
        scheme,
        slots: [userinfo, Some(host), path_after_slash, query, fragment],
    })
}

fn compose<F>(parts: &Address<'_>, mut field: F) -> Res<String>
where
    F: FnMut(usize, &str) -> Res<String>,
{
    let mut out = format!("{}://", parts.scheme);

    for (i, slot) in parts.slots.iter().enumerate() {
        if let Some(s) = slot {
            let transformed = field(i, s)?;

            if i == 0 {
                out.push_str(&transformed);
                out.push('@');
            } else if i == 1 {
                out.push_str(&transformed);
            } else {
                out.push(match i {
                    2 => '/',
                    3 => '?',
                    4 => '#',
                    _ => unreachable!(),
                });
                out.push_str(&transformed);
            }
        }
    }

    Ok(out)
}

pub(super) fn view(raw: &str, pointer: &str) -> Option<String> {
    let parts = split(raw)?;
    compose(&parts, |i, v| {
        let field = if v.is_empty() {
            String::new()
        } else {
            marker(&format!("{pointer}/@{i}"))
        };
        Ok(field)
    })
    .ok()
}

pub(super) fn merge(raw: &str, draft: &str, pointer: &str) -> Result<String, String> {
    let original = split(raw).ok_or("原地址格式无效")?;
    let Some(new) = split(draft) else {
        return if draft.contains("${DINGDONG_REPLACE_") {
            Err("地址占位符位置已改变".into())
        } else {
            Ok(draft.into())
        };
    };
    compose(&new, |i, component| {
        if component.contains("${DINGDONG_REPLACE_") {
            let expected = marker(&format!("{pointer}/@{i}"));
            if component != expected {
                return Err("地址占位符位置已改变".into());
            }
            return original.slots[i]
                .map(str::to_owned)
                .ok_or_else(|| "原地址字段不存在".into());
        }
        Ok(component.into())
    })
}
