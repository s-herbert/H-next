use h_call::store::*;
use serde_json::{Value, json};

fn text(role: Role, s: &str) -> Line<'_> {
    Line {
        role,
        name: if role == Role::User { "Me" } else { "Guide" },
        speaker: Some(role.label()),
        text: s,
        stamp: 1,
    }
}
fn profile() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let db = Store::create(&dir.path().join("session.sqlite")).unwrap();
    (dir, db)
}

#[test]
fn exact_hit_deck_retry_edit_and_relaunch() -> Result<()> {
    let (dir, mut db) = profile();
    let call = db.new_call("First")?;
    let u = db.append(call, text(Role::User, "original"))?;
    let asset = db.attach(u, "text/plain", b"abc")?;
    let a = db.append(call, text(Role::Assistant, "reply"))?;
    let v = db.append(call, text(Role::User, "future"))?;
    let b = db.append(call, text(Role::Assistant, "descendant"))?;
    let retry = db.alternative(a, text(Role::Assistant, "alt"), false)?;
    assert_eq!(db.path(retry, 10)?.len(), 2);
    let root = db.alternative(u, text(Role::User, "edit"), true)?;
    assert_eq!(db.attachments(root)?, [asset]);
    let other = db.append(call, text(Role::Assistant, "other"))?;
    db.edit(u, "changed")?;
    assert!(db.search("original", None)?.is_empty());
    db.select(call, a)?;
    assert_eq!(
        db.deck(call)?,
        [
            Pair {
                user: Some(u),
                assistant: a
            },
            Pair {
                user: Some(v),
                assistant: b
            }
        ]
    );
    assert_eq!(db.path(a, 10)?.len(), 2);
    let map = db.branches(call)?;
    assert_eq!(map.roots.len(), 2);
    let ai = map.index(a).unwrap();
    assert_eq!(map.siblings(ai), [ai, map.index(retry).unwrap()]);
    assert_eq!(map.selected, Some(ai));
    assert_eq!(
        map.nodes
            .iter()
            .filter(|n| n.active)
            .map(|n| n.id)
            .collect::<Vec<_>>(),
        [u, a]
    );
    assert_eq!(map.nodes[map.index(b).unwrap()].depth, 3);
    assert_eq!(db.selected(call)?, Some(a));
    let foreign = db.new_call("another")?;
    assert!(db.select(foreign, a).is_err());
    drop(db);
    let mut db = Store::reopen(&dir.path().join("session.sqlite"))?;
    assert_eq!(db.selected(call)?, Some(a));
    assert_eq!(db.follow(a)?, b);
    assert_eq!(db.swipes(a)?, [a, retry]);
    assert_eq!(db.swipes(u)?, [u, root]);
    db.delete(other, false)?;
    assert!(db.message(root).is_err());
    assert_eq!(db.attachments(u)?, [asset]);
    db.select(call, retry)?;
    db.delete(retry, false)?;
    assert_eq!(db.selected(call)?, Some(a));
    db.select(call, b)?;
    db.delete(a, false)?;
    assert!(db.message(u).is_err());
    assert_eq!(db.message(v)?.parent, None);
    assert_eq!(db.selected(call)?, Some(b));
    Ok(())
}

#[test]
fn anchored_return_hides_future_and_own_summary() -> Result<()> {
    let (_dir, mut db) = profile();
    let main = db.new_call("main")?;
    let u = db.append(main, text(Role::User, "guide"))?;
    let a = db.append(main, text(Role::Assistant, "begin"))?;
    let future = db.append(main, text(Role::User, "future"))?;
    let child = db.launch(a, "quiet")?;
    db.inherit(child, Inheritance::Full)?;
    assert_eq!(db.enter(main)?, child);
    let b = db.append(child, text(Role::Assistant, "inhale"))?;
    let map = db.branches(main)?;
    assert_eq!(
        map.nodes[map.index(a).unwrap()].quest,
        Some(QuestState::Active)
    );
    assert_eq!(map.index(b), None);
    assert!(db.launch(b, "nested").is_err());
    db.transition(child, QuestState::Paused, None)?;
    assert_eq!(db.enter(main)?, main);
    db.transition(child, QuestState::Active, None)?;
    db.transition(child, QuestState::Ended, Some("summary"))?;
    db.transition(child, QuestState::Ended, Some("revised"))?;
    let context = db.context(main, Some(future), 10)?;
    assert_eq!(context.len(), 4);
    assert_eq!(
        context[2],
        ContextItem::Checkpoint {
            child,
            summary: "revised".into()
        }
    );
    assert_eq!(
        db.context(child, Some(b), 10)?,
        [u, a, b].map(|id| ContextItem::Line(db.message(id).unwrap()))
    );
    let transcript = db.reader()?.export(main, Default::default())?;
    assert_eq!(transcript.checkpoints, 1);
    assert_eq!(transcript.rows, 4);
    assert!(!transcript.jsonl.contains("inhale"));
    assert!(transcript.jsonl.contains("revised"));
    assert!(db.search("inhale", None)?.is_empty());
    assert_eq!(db.search("inhale", Some(child))?, [b]);
    let retry = db.alternative(a, text(Role::Assistant, "retry"), false)?;
    assert_eq!(db.context(main, Some(retry), 10)?.len(), 2);
    db.hide(a, true)?;
    assert_eq!(db.context(main, Some(future), 10)?.len(), 2);
    assert!(db.search("begin", None)?.is_empty());
    db.hide(a, false)?;
    assert!(db.delete(a, false).is_err());
    assert_eq!(db.search("begin", None)?, [a]);
    db.delete(a, true)?;
    assert!(db.message(b).is_err());
    assert!(db.search("begin", None)?.is_empty());
    Ok(())
}

#[test]
fn import_is_atomic_and_preserves_selected_text() -> Result<()> {
    let (_dir, mut db) = profile();
    let input = [
        json!({"chat_metadata":{},"user_name":"unused"}),
        json!({"mes":"one\n二","name":"Me","is_user":true}),
        json!({"mes":"edited","swipe_id":1,"swipes":["alternate","stale"],"swipe_info":[{"send_date":123},{"send_date":"old"}],"name":"Guide",
            "is_user":false,"send_date":"2026-01-01T00:00:00Z"}),
    ]
    .map(|row| row.to_string())
    .join("\r\n");
    assert!(db.import_chat(&format!("{input}\nx"), || false).is_err());
    let mut n = 0;
    assert!(matches!(
        db.import_chat(&input, || {
            n += 1;
            n > 5
        }),
        Err(Error::Cancelled)
    ));
    assert!(db.search("edited", None)?.is_empty());
    let call = db.import_chat(&input, || false)?;
    let selected = db.selected(call)?.unwrap();
    let alt = db.swipes(selected)?[0];
    db.select(call, alt)?;
    db.append(call, text(Role::User, "orphaned continuation"))?;
    db.select(call, selected)?;
    let export = db.export_chat(call)?;
    assert_eq!(export.omitted_messages, 1);
    let rows: Vec<Value> = export
        .jsonl
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(rows[0]["character_name"], "Guide");
    assert_eq!(rows[1]["mes"], "one\n二");
    assert_eq!(rows[2]["swipe_id"], 1);
    assert_eq!(rows[2]["swipe_info"][0]["send_date"], 123);
    assert_eq!(rows[2]["swipe_info"][1]["send_date"], rows[2]["send_date"]);
    assert_eq!(rows[2]["swipes"], json!(["alternate", "edited"]));
    assert_eq!(rows[2]["send_date"], "2026-01-01T00:00:00Z");
    assert_eq!(db.search("二", None)?.len(), 1);
    db.hide(alt, true)?;
    let safe = db.export_chat(call)?;
    assert_eq!(safe.hidden, 1);
    assert!(!safe.jsonl.contains("alternate"));
    let copy = db.import_chat(&export.jsonl, || false)?;
    assert_eq!(db.message(db.selected(copy)?.unwrap())?.text, "edited");
    Ok(())
}

#[test]
fn deep_path_is_iterative() -> Result<()> {
    let (_dir, mut db) = profile();
    let mut data = String::new();
    for i in 0..12000 {
        data.push_str(&json!({"mes":"text","is_user":i%2==0,"name":"speaker"}).to_string());
        data.push('\n');
    }
    let draft = Import::parse(&data, || false)?;
    let mut inserted = 0;
    assert!(matches!(
        db.commit_import(draft, || {
            inserted += 1;
            inserted >= 3000
        }),
        Err(Error::Cancelled)
    ));
    assert!(db.calls()?.is_empty());
    assert!(db.search("text", None)?.is_empty());
    let call = db.import_chat(&data, || false)?;
    let report = db.reader()?.export(call, Default::default())?;
    assert_eq!(report.rows, 12_000);
    assert_eq!(report.omitted_messages, 0);
    assert_eq!(report.jsonl.lines().count(), 12_001);
    assert!(matches!(
        db.reader()?.export(call, std::sync::Arc::new(true.into())),
        Err(Error::Cancelled)
    ));
    let end = db.selected(call)?.unwrap();
    let path = db.path(end, usize::MAX)?;
    assert_eq!(path.len(), 12000);
    let map = db.branches(call)?;
    assert_eq!(map.nodes.len(), 12000);
    assert_eq!(map.nodes[11999].depth, 11999);
    assert!(map.nodes.iter().all(|n| n.active));
    db.select(call, path[0].id)?;
    assert_eq!(db.deck(call)?.len(), 6000);
    assert_eq!(db.selected(call)?, Some(path[0].id));
    assert_eq!(db.path(end, 4)?.len(), 4);
    Ok(())
}

#[test]
fn refuse_foreign_database_and_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("foreign");
    std::fs::write(&p, b"unrelated").unwrap();
    assert!(Store::create(&p).is_err());
    assert!(Store::reopen(&p).is_err());
    assert_eq!(std::fs::read(p).unwrap(), b"unrelated");
}

#[test]
fn entry_summary_is_independent_of_the_live_path_and_return() -> Result<()> {
    let (dir, mut db) = profile();
    let main = db.new_call("main")?;
    let mut ids = vec![];
    for i in 1..=21 {
        ids.push(db.append(
            main,
            text(
                if i % 2 == 0 {
                    Role::Assistant
                } else {
                    Role::User
                },
                &format!("line{i}"),
            ),
        )?);
    }
    let child = db.launch(ids[19], "session")?;
    assert_eq!(db.entry(child)?.mode, Inheritance::Summary);
    assert!(db.context(child, None, 99).is_err());
    db.regenerate_entry(child, |s| {
        assert_eq!(s.len(), 20);
        Ok("first".into())
    })?;
    db.transition(child, QuestState::Paused, Some("return"))?;
    db.edit(ids[11], "changed")?;
    db.hide(ids[9], true)?;
    db.alternative(ids[19], text(Role::Assistant, "elsewhere"), false)?;
    drop(db);
    let mut db = Store::reopen(&dir.path().join("session.sqlite"))?;
    assert_eq!(
        db.context(child, None, 99)?,
        [ContextItem::Entry {
            child,
            summary: "first".into()
        }]
    );
    db.inherit(child, Inheritance::Full)?;
    let live = db.context(child, None, 99)?;
    assert_eq!(live.len(), 19);
    assert_eq!(live[10], ContextItem::Line(db.message(ids[11])?));
    assert_eq!(live.last(), Some(&ContextItem::Line(db.message(ids[19])?)));
    db.save_entry(child, "manual")?;
    db.inherit(child, Inheritance::Summary)?;
    assert!(
        db.regenerate_entry(child, |_| Err(Error::Cancelled))
            .is_err()
    );
    assert_eq!(db.entry(child)?.summary.as_deref(), Some("manual"));
    db.regenerate_entry(child, |s| {
        assert_eq!(s, live);
        Ok("updated".into())
    })?;
    assert_eq!(
        db.context(child, None, 99)?,
        [ContextItem::Entry {
            child,
            summary: "updated".into()
        }]
    );
    assert_eq!(
        db.context(main, Some(ids[19]), 99)?.last(),
        Some(&ContextItem::Checkpoint {
            child,
            summary: "return".into()
        })
    );
    Ok(())
}

#[test]
fn imported_clocks_and_swipes_are_independent_of_order_and_hidden_context() -> Result<()> {
    let (_dir, mut db) = profile();
    let input=[
        json!({"user_name":"Lee","character_name":"unused","chat_metadata":{}}),
        json!({"mes":"start","is_user":true,"send_date":1750000000123i64}),
        json!({"mes":"kept","name":"Sky","is_user":false,"send_date":"2026-01-01T02:00:00.321+02:00",
               "swipes":["later","old"],"swipe_id":1,"swipe_info":[{"send_date":"2026-09-05T00:00:00Z"},null]}),
        json!({"name":"Lee","mes":"hidden user direction","is_user":true,"is_system":true}),
        json!({"name":"System","mes":"hidden system or tool","is_user":false,"is_system":true,"extra":{"tool_invocations":[{"name":"do_it"}]}}),
        json!({"name":"A","mes":"visible","is_user":false,"send_date":"old string"}),
    ].map(|r|r.to_string()).join("\n");
    let draft = Import::parse(&input, || false)?;
    assert_eq!(draft.hidden_rows(), 2);
    let call = db.commit_import(draft, || false)?;
    let tip = db.selected(call)?.unwrap();
    let path = db.path(tip, 10)?;
    assert_eq!(path.len(), 5);
    assert_eq!(path[0].stamp, 1750000000123);
    assert_eq!(path[1].stamp, 1767225600321);
    assert_eq!(path[1].text, "kept");
    assert!(path[2].hidden && path[3].hidden);
    assert_eq!(path[2].role, Role::User);
    assert_eq!(db.context(call, Some(tip), 10)?.len(), 3);
    assert!(db.search("hidden", None)?.is_empty());
    let first = path[0].id;
    db.select(call, first)?;
    assert_eq!(db.deck(call)?[0].assistant, path[1].id);
    assert_eq!(db.follow(first)?, tip);
    let export = db.reader()?.export(call, Default::default())?;
    assert_eq!(
        (export.hidden, export.omitted_messages, export.rows),
        (2, 0, 3)
    );
    assert!(!export.jsonl.contains("hidden"));
    assert!(export.jsonl.contains("old string"));
    assert_eq!(db.export_chat(call)?.jsonl, export.jsonl);
    Ok(())
}

#[test]
fn short_search_uses_unicode_and_contextual_excerpts_across_reader_and_writer() -> Result<()> {
    let (_dir, mut db) = profile();
    let call = db.new_call("first")?;
    let a = db.append(
        call,
        text(
            Role::Assistant,
            &format!("{}ÈÅ привет \"hi\" {}", "海".repeat(200), "🪔".repeat(150)),
        ),
    )?;
    let call2 = db.new_call("second")?;
    let b = db.append(call2, text(Role::User, "Èå"))?;
    let reader = db.reader()?;
    assert_eq!(db.search("èå", None)?, [b, a]);
    for q in ["èå", "ПРИВЕТ", r#""hi""#] {
        assert_eq!(db.search(q, Some(call))?, [a]);
        let hits = reader.search(q, Some(call), Default::default())?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, a);
        assert!(hits[0].excerpt.contains("ÈÅ привет"));
        assert!(hits[0].excerpt.starts_with('…') && hits[0].excerpt.ends_with('…'));
    }
    db.hide(a, true)?;
    assert!(
        reader
            .search("èå", Some(call), Default::default())?
            .is_empty()
    );
    assert!(matches!(
        reader.search("abc", None, std::sync::Arc::new(true.into())),
        Err(Error::Cancelled)
    ));
    Ok(())
}

#[test]
fn call_navigation_keeps_all_ranked_ids_with_the_same_bounded_short_window() -> Result<()> {
    let (_dir, mut db) = profile();
    let a = db.new_call("A")?;
    let b = db.new_call("B")?;
    let mut visible = Vec::new();
    for n in 0..250 {
        let id = db.append(a, text(Role::Assistant, "some text 海面"))?;
        if n % 6 == 0 {
            db.hide(id, true)?;
        } else {
            visible.push(id);
        }
    }
    db.append(b, text(Role::User, "some text 海面"))?;
    visible.reverse();
    let reader = db.reader()?;
    for q in ["海面", "text"] {
        assert_eq!(reader.find_in_call(q, a, Default::default())?, visible);
        assert_eq!(db.search(q, Some(a))?, visible[..100]);
        assert!(matches!(
            reader.find_in_call(q, a, std::sync::Arc::new(true.into())),
            Err(Error::Cancelled)
        ));
    }
    Ok(())
}
