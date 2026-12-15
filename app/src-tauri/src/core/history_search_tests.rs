use super::*;

#[test]
fn date_and_mode_filter_match_before_pagination_and_include_unfinished_sources() {
    let mut store = Store::in_memory().unwrap();
    let chat = store.mode_snapshot("chat", None).unwrap();
    for i in 0..45 {
        let id = format!("event-{i:02}");
        let mut meta = seed(&id, StoragePolicy::History);
        if i >= 42 { meta.end_local_date = "2026-10-05".into(); }
        if i % 2 == 0 { meta.mode_snapshot = chat.clone(); }
        store.checkpoint_source(meta, source(&id)).unwrap();
        if i != 40 {
            let mut revision = output(&id);
            if i % 2 == 0 { revision.mode_snapshot = chat.clone(); }
            store.commit_ready(revision).unwrap();
        }
    }
    let mut filter: HistoryFilter = serde_json::from_str(
        r#"{"fromDate":"2026-10-04","throughDate":"2026-10-04","modeId":"chat"}"#
    ).unwrap();
    let first = store.filtered_history(" Ｈｅｌｌｏ ", 0, 20, &filter).unwrap();
    assert_eq!((first.total, first.next_cursor), (21, Some(20)));
    assert_eq!(first.items[0].session_id, "event-40");
    assert_eq!(first.items[0].current_revision_id, None);
    let last = store.filtered_history("hello", 20, 20, &filter).unwrap();
    assert_eq!(last.items[0].session_id, "event-00");
    assert_eq!(last.next_cursor, None);
    assert_eq!(store.filtered_history("没找到", 0, 20, &filter).unwrap().total, 0);
    filter.mode_id = None;
    assert_eq!(store.filtered_history("", 0, 20, &filter).unwrap().total, 42);
    filter.from_date = Some("2026-10-05".parse().unwrap());
    assert!(store.filtered_history("", 0, 20, &filter).is_err());
    filter.through_date = None;
    assert_eq!(store.filtered_history("", 0, 20, &filter).unwrap().total, 3);
    assert!(serde_json::from_str::<HistoryFilter>(r#"{"fromDate":"2026-02-30"}"#).is_err());
}

fn assert_same_page(a: &HistoryPage, b: &HistoryPage) {
    assert_eq!(a.total, b.total);
    assert_eq!(a.next_cursor, b.next_cursor);
    assert_eq!(a.items, b.items);
}

#[test]
fn search_window_and_recent_index_agree_with_full_scan_across_page_boundaries() {
    let mut store = Store::in_memory().unwrap();
    for i in 0..811 {
        let id = format!("row-{i:04}");
        let mut meta = seed(&id, StoragePolicy::History);
        meta.ended_at = format!("2026-10-04T10:00:{:02}+08:00", 12 + i % 5);
        let mut src = source(&id);
        if i % 19 != 0 {
            src.items[0].text.push_str("跳页 %_ Straße 👋");
        }
        if i % 3 == 0 {
            src.items[0].text.push_str("稀疏");
        }
        store.checkpoint_source(meta, src).unwrap();
    }
    for term in ["", "  ", "hello", "跳页", "稀疏", " %_ ＳＴＲＡＳＳＥ 👋 ", "没找到"] {
        for (cursor, limit) in [(0, 20), (20, 20), (40, 80), (251, 10), (274, 50), (24, 0), (311, 1), (810, 50), (900, 50)] {
            let expected = store.history_list_baseline(term, cursor, limit).unwrap();
            let page = store.history_list(term, cursor, limit).unwrap();
            assert_same_page(&page, &expected);
        }
    }
    for term in ["", "hello", "different"] {
        let page = store.history_list(term, 1_000, 10).unwrap();
        assert_same_page(&page, &store.history_list_baseline(term, 1_000, 10).unwrap());
        assert!(matches!(store.history_list(term, u64::MAX, 1), Err(StoreError::Invalid(_))));
    }
    assert!(matches!(store.history_list(&"测".repeat(4001), 0, 1), Err(StoreError::Invalid(_))));
}

#[test]
fn search_window_invalidates_on_rollback_edits_undo_and_external_rowid_reuse() {
    let file = path();
    {
        let mut store = Store::open(&file).unwrap();
        let original = ready(&mut store, "before", StoragePolicy::History).output.unwrap();
        assert_eq!(store.history_list("编辑后", 0, 1).unwrap().total, 0);
        let mut blocks = original.blocks.clone();
        blocks[0].text = "编辑后".into();
        let next = store.edit_output("before", &original.id, blocks, "now").unwrap().output.unwrap();
        assert_eq!(store.history_list("编辑后", 0, 1).unwrap().items[0].current_revision_id.as_ref(), Some(&next.id));
        store.undo_output("before", &next.id, "later").unwrap();
        assert_eq!(store.history_list("编辑后", 0, 1).unwrap().total, 0);

        let db = store.test_connection();
        db.execute_batch("BEGIN; UPDATE sessions SET search_text = 'pending';").unwrap();
        assert_eq!(store.history_list("pending", 0, 1).unwrap().total, 1);
        db.execute_batch("ROLLBACK").unwrap();
        assert_eq!(store.history_list("pending", 0, 1).unwrap().total, 0);

        assert_eq!(store.history_list("hello", 0, 1).unwrap().items[0].session_id, "before");
        let mut other = Store::open(&file).unwrap();
        other.delete_history("before").unwrap();
        let mut replacement = source("after");
        replacement.items[0].text = "换了个主题".into();
        other.checkpoint_source(seed("after", StoragePolicy::History), replacement).unwrap();
        let page = store.history_list("ＨＥＬＬＯ", 0, 1).unwrap();
        assert_eq!(page.total, 0);
        assert!(page.items.is_empty());
        ready(&mut other, "newest", StoragePolicy::History);
        assert_eq!(store.history_list("hello", 0, 1).unwrap().items[0].session_id, "newest");

        other.test_connection().execute("UPDATE sessions SET output_id='missing' WHERE id='newest'", []).unwrap();
        assert!(matches!(store.history_list("hello", 0, 1), Err(StoreError::NotFound)));
    }
    fs::remove_file(file).unwrap();
}

#[test]
#[ignore = "manual in-memory history benchmark, synthetic text only"]
fn benchmark_history_pages() {
    use std::time::Instant;
    let mut store = Store::in_memory().unwrap();
    let phrase = "请在下午三点半之前检查会议的材料，明确日期、地点和参会人员，并把讨论结果发给同事。".repeat(8);
    for i in 0..10_000 {
        let id = format!("row-{i:05}");
        let mut src = source(&id);
        src.items[0].text = phrase.clone();
        if i % 150 == 0 { src.items[0].text.push_str("偶尔出现"); }
        if i % 931 == 0 { src.items[0].text.push_str("少见词"); }
        store.checkpoint_source(seed(&id, StoragePolicy::History), src).unwrap();
        let mut out = output(&id);
        out.blocks[0].text = phrase.clone();
        store.commit_ready(out).unwrap();
    }
    let bytes: i64 = store.test_connection().query_row(
        "SELECT SUM(length(CAST(search_text AS BLOB))) FROM sessions", [], |r| r.get(0)
    ).unwrap();
    println!("SQLite {}, sessions=10000, search_bytes={bytes}, page_size=20, repeats=11", rusqlite::version());
    let run = |old: bool, term, cursor| {
        store.read_consistent(|db| if old {
            db.history_list_baseline(term, cursor, 20)
        } else {
            db.history_list(term, cursor, 20)
        }).unwrap()
    };
    for (label, term, cursor, primed) in [
        ("recent", "", 0, false),
        ("recent-deep", "", 9500, false),
        ("missing", "没有这个词", 0, false),
        ("sparse", "少见词", 0, false),
        ("medium", "偶尔出现", 0, false),
        ("medium-page-2", "偶尔出现", 20, true),
        ("common", "会议", 0, false),
        ("common-page-2", "会议", 20, true),
        ("common-deep", "会议", 9500, false),
    ] {
        let expected = run(true, term, cursor);
        let mut times = [Vec::new(), Vec::new()];
        for iteration in 0..11 {
            for old in [iteration % 2 == 0, iteration % 2 == 1] {
                if !term.is_empty() {
                    run(false, "", 0); // reset the search window outside the timer
                    if primed { run(old, term, 0); }
                }
                let started = Instant::now();
                let page = run(old, term, cursor);
                times[usize::from(!old)].push(started.elapsed().as_micros());
                assert_same_page(&page, &expected);
            }
        }
        for values in &mut times { values.sort_unstable(); }
        println!("{label}: matches={}, offset={cursor}, before_us={}, after_us={}, samples_us={times:?}",
                 expected.total, times[0][5], times[1][5]);
    }
}
