use super::*;
use serde_json::json;
use std::{hint::black_box, time::Instant};

fn sample_profile(dir: &Path) -> Result<Store> {
    let mut s = Store::open(dir, false)?;
    let tx = s.db.transaction()?;
    let mut put = tx.prepare_cached(
        "INSERT INTO items(section,id,kind,title,body,groups,source,updated,pinned,enabled,copies)
        VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,1,?10)",
    )?;
    let mut seed = 31u32;
    let phrases = [
        "梳理产品流程",
        "视觉交互设计",
        "记录发布过程",
        "复查工作日志",
        "设计系统评审",
        "昨日工作进度",
        "同步会议安排",
        "提交项目资料",
        "resource documentation",
        "windows terminal output",
        "讨论应用性能",
        "组件颜色配置",
    ];
    for n in 0..60_000 {
        let library = n >= 50_000;
        let section = if library { "library" } else { "clip" };
        let id = format!("{section}-{n:05}");
        let kind = if library {
            ["prompt", "skill", "mcp"][n % 3]
        } else {
            ["text", "url", "code", "command", "json"][n % 5]
        };
        let title = format!("{} {n:05}", phrases[n % phrases.len()]);
        let mut body = String::new();
        for _ in 0..if n % 97 == 0 { 180 } else { 22 } {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            body.push_str(phrases[seed as usize % phrases.len()]);
            body.push(' ');
            body.push_str(&format!("{:04x} ", seed >> 16));
        }
        if n % 497 == 3 {
            body.push_str("交付确认 résumé ÄPFEL 100%_完成");
        }
        let groups = if n % 129 == 0 { r#"["评审"]"# } else { "[]" };
        put.execute(params![
            section,
            id,
            kind,
            title,
            body,
            groups,
            format!("工作站{}", n % 9),
            n as i64 / 7,
            n % 321 == 0,
            (1 + n % 17) as i64
        ])?;
    }
    drop(put);
    tx.commit()?;
    drop(s);
    Store::open(dir, false)
}
fn timing(name: &str, repeats: usize, mut run: impl FnMut() -> Result<Vec<Item>>) -> Result<()> {
    let mut times = Vec::new();
    let mut ids = Vec::new();
    for _ in 0..repeats {
        let start = Instant::now();
        let items = black_box(run()?);
        times.push(start.elapsed().as_secs_f64() * 1000.);
        let observed: Vec<_> = items.iter().map(|i| i.id.clone()).collect();
        if ids.is_empty() {
            ids = observed;
        } else {
            assert_eq!(ids, observed);
        }
    }
    times.sort_by(f64::total_cmp);
    let digest = sha2::Sha256::digest(ids.join("\n"));
    println!(
        "PERF {}",
        json!({"name":name,"p50_ms":times[repeats/2],"p95_ms":times[(repeats*95).div_ceil(100)-1],"rows":ids.len(),"order":format!("{digest:x}")})
    );
    Ok(())
}
#[test]
#[ignore = "release benchmark, creates 50,000 synthetic clipboard records and 10,000 resources"]
fn bench_content_lists() -> Result<()> {
    use super::Section::*;
    let d = tempfile::tempdir()?;
    let start = Instant::now();
    let s = sample_profile(d.path())?;
    println!(
        "DATASET profile_build_ms={} bytes={}",
        start.elapsed().as_millis(),
        std::fs::metadata(d.path().join("dingdong.sqlite3"))?.len()
    );
    let runs = 9;
    timing("clipboard-manager-first-50", 30, || {
        let tx = s.db.unchecked_transaction()?;
        let rows = s.page(Clipboard, &Filters::default(), None, 50)?.rows;
        black_box(s.clipboard_card_details(&rows, true)?);
        tx.commit()?;
        Ok(rows)
    })?;
    // Include the manager projection and the same hit context as PagedList.
    // Keep the plain query below for comparison.
    timing("resource-manager-search-with-context", 30, || {
        let tx = s.db.unchecked_transaction()?;
        let rows = s.filtered_list(Library, "交付", ":configurable", "", false, 50)?;
        black_box(s.resource_card_details(&rows, true)?);
        let hits = s.result_context(&rows, "交付", || false)?.unwrap();
        assert!(!hits.is_empty());
        for (index, line) in &hits {
            assert!(matches!(rows[*index].kind.as_str(), "prompt" | "skill"));
            assert!(line.contains("交付"));
        }
        tx.commit()?;
        Ok(rows)
    })?;
    for (name, sec, query, filter, source, copies) in [
        ("clipboard-first-50", Clipboard, "", "", "", false),
        ("resource-first-50", Library, "", "", "", false),
        ("resource-popup", Library, "", ":configurable", "", false),
        (
            "resource-enabled",
            Library,
            "",
            ":configurable-enabled",
            "",
            false,
        ),
        (
            "resource-pinned",
            Library,
            "",
            ":configurable-pinned",
            "",
            false,
        ),
        ("resource-group", Library, "", ":group:评审", "", false),
        ("common-two-CJK", Clipboard, "设计", "", "", false),
        ("rare-two-CJK", Clipboard, "交付", "", "", false),
        ("rare-four-CJK", Clipboard, "交付确认", "", "", false),
        ("absent-four-CJK", Clipboard, "紫鹭编号", "", "", false),
        (
            "unicode-literal",
            Clipboard,
            "résumé äpfel 100%_",
            "",
            "",
            false,
        ),
        ("type-filter", Clipboard, "", "command", "", false),
        ("source-filter", Clipboard, "", "", "工作站8", false),
        ("count-order", Clipboard, "", "", "", true),
        ("resource-search", Library, "交付", "", "", false),
    ] {
        timing(name, runs, || {
            s.filtered_list(sec, query, filter, source, copies, 50)
        })?;
    }
    let mut overview_ms = Vec::new();
    for _ in 0..runs {
        let start = Instant::now();
        let overview = black_box(s.library_overview()?);
        overview_ms.push(start.elapsed().as_secs_f64() * 1000.);
        assert_eq!((overview.total, overview.enabled), (10000, 10000));
        assert_eq!(
            overview.groups,
            [(
                "评审".into(),
                (50000..60000).filter(|i| i % 129 == 0).count() as i64
            )]
        );
    }
    overview_ms.sort_by(f64::total_cmp);
    println!(
        "PERF {}",
        json!({"name":"resource-overview","p50_ms":overview_ms[runs/2],"p95_ms":overview_ms[(runs*95).div_ceil(100)-1]})
    );
    let mut pages_ms = Vec::new();
    let mut anchor = None;
    let mut ids = Vec::new();
    for _ in 0..200 {
        let t = Instant::now();
        let page = s.page(Clipboard, &Filters::default(), anchor.as_ref(), 50)?;
        pages_ms.push(t.elapsed().as_secs_f64() * 1000.);
        assert_eq!(page.rows.len(), 50);
        ids.extend(page.rows.into_iter().map(|i| i.id));
        anchor = page.next;
        assert!(anchor.is_some());
    }
    let ordered = s.filtered_list(Clipboard, "", "", "", false, 10_000)?;
    assert!(ordered.iter().map(|i| &i.id).eq(&ids));
    let last_ms = pages_ms[199];
    pages_ms.sort_by(f64::total_cmp);
    println!(
        "PAGING {}",
        json!({"rows":ids.len(),"pages":pages_ms.len(),"p50_ms":pages_ms[100],"p95_ms":pages_ms[189],"page200_ms":last_ms,"order":format!("{:x}",sha2::Sha256::digest(ids.join("\n")))})
    );
    Ok(())
}
use sha2::Digest;
