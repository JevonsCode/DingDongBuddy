#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Line<'a> {
    pub(super) mark: char,
    pub(super) before: Option<usize>,
    pub(super) after: Option<usize>,
    pub(super) text: &'a str,
}

/// Small adapter files use the same stable line ordering as the Flutter LCS diff.
pub(super) fn lines<'a>(before: &'a str, after: &'a str) -> Vec<Line<'a>> {
    let a = before.lines().collect::<Vec<_>>();
    let b = after.lines().collect::<Vec<_>>();
    let mut common = Vec::new();
    lcs(&a, &b, 0, 0, &mut common);
    let mut out = Vec::new();
    let (mut left, mut right) = (0, 0);
    for (i, j) in common
        .into_iter()
        .chain(std::iter::once((a.len(), b.len())))
    {
        while left < i {
            out.push(Line {
                mark: '−',
                before: Some(left + 1),
                after: None,
                text: a[left],
            });
            left += 1;
        }
        while right < j {
            out.push(Line {
                mark: '+',
                before: None,
                after: Some(right + 1),
                text: b[right],
            });
            right += 1;
        }
        if i < a.len() {
            out.push(Line {
                mark: ' ',
                before: Some(i + 1),
                after: Some(j + 1),
                text: a[i],
            });
            left += 1;
            right += 1;
        }
    }
    out
}
fn scores(a: &[&str], b: &[&str], reverse: bool) -> Vec<usize> {
    let mut row = vec![0; b.len() + 1];
    for i in 0..a.len() {
        let x = a[if reverse { a.len() - 1 - i } else { i }];
        let mut last = 0;
        for j in 0..b.len() {
            let old = row[j + 1];
            let y = b[if reverse { b.len() - 1 - j } else { j }];
            row[j + 1] = if x == y {
                last + 1
            } else {
                row[j].max(row[j + 1])
            };
            last = old;
        }
    }
    row
}
fn lcs(a: &[&str], b: &[&str], base_a: usize, base_b: usize, out: &mut Vec<(usize, usize)>) {
    if a.is_empty() || b.is_empty() {
        return;
    }
    if a.len() == 1 {
        if let Some(i) = b.iter().position(|s| *s == a[0]) {
            out.push((base_a, base_b + i));
        }
        return;
    }
    let mid = a.len() / 2;
    let front = scores(&a[..mid], b, false);
    let back = scores(&a[mid..], b, true);
    let split = (0..=b.len())
        .max_by_key(|i| (front[*i] + back[b.len() - *i], std::cmp::Reverse(*i)))
        .unwrap_or(0);
    lcs(&a[..mid], &b[..split], base_a, base_b, out);
    lcs(&a[mid..], &b[split..], base_a + mid, base_b + split, out);
}
