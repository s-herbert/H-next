use h_call::{prompt::*, store::*};

fn prompt(id: u32, name: &str, marked: bool) -> Block {
    let mut b = Block::new(
        id,
        name,
        Kind::Instruction {
            role: Role::System,
            text: name.to_owned(),
        },
    );
    b.options.character = marked;
    b
}
fn stack() -> Preset {
    Preset {
        blocks: vec![
            prompt(1, "context", false),
            Block::new(2, "slot", Kind::CharacterMarker),
            Block::new(
                3,
                "history",
                Kind::History {
                    welcome: "My intro".into(),
                },
            ),
            prompt(4, "end", false),
        ],
        ..Default::default()
    }
}
fn order(doc: &Preset) -> Vec<&str> {
    doc.blocks.iter().map(|b| b.name.as_str()).collect()
}

#[test]
fn swap_keeps_placement_relative_to_the_target_and_reloads_only_marked_prompts() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("placements.sqlite");
    let mut db = Store::create(&path)?;
    let dest = db.new_preset("base")?;
    let base = stack();
    db.revise(dest, &base)?;
    let foo = db.new_preset("foo")?;
    let mut a = stack();
    a.blocks.insert(0, prompt(5, "Foo one", true));
    a.blocks.push(prompt(6, "Foo two", true));
    a.tools.insert(
        "private".into(),
        ToolSetting {
            enabled: true,
            ..Default::default()
        },
    );
    let pin = db.publish_prompt(&mut a.blocks[0])?;
    let foo1 = db.revise(foo, &a)?;
    let bar = db.new_preset("bar")?;
    let mut b = stack();
    b.blocks.push(prompt(5, "Bar", true));
    let bar1 = db.revise(bar, &b)?;

    let mut placed = db.character_draft(dest, &base, foo1)?;
    assert_eq!(
        order(&placed),
        ["context", "slot", "Foo one", "Foo two", "history", "end"]
    );
    assert!(placed.tools.is_empty());
    assert_eq!(placed.blocks[2].options.pin, Some(pin));
    placed.blocks[2].enabled = false;
    let first = placed.blocks[2].id;
    let last = placed.blocks[3].id;
    placed.move_block(first, None, 1)?;
    placed.move_block(last, None, 5)?;
    let saved = db.revise(dest, &placed)?;
    let mut other = db.character_draft(dest, &placed, bar1)?;
    assert_eq!(order(&other), ["context", "slot", "Bar", "history", "end"]);
    other.move_block(1, None, 4)?;
    db.revise(dest, &other)?;
    a.blocks.push(prompt(7, "Foo new", true));
    let foo2 = db.revise(foo, &a)?;
    drop(db);

    let mut db = Store::reopen(&path)?;
    let back = db.character_draft(dest, &other, foo2)?;
    assert_eq!(
        order(&back),
        [
            "slot", "Foo new", "history", "end", "Foo two", "context", "Foo one"
        ]
    );
    assert_eq!(back.blocks[4].id, last);
    assert_eq!(back.blocks[6].id, first);
    assert!(!back.blocks[6].enabled);
    assert_eq!(back.blocks[6].options.pin, Some(pin));
    assert_eq!(db.inspect(saved)?, placed);
    assert_eq!(
        db.inspect(foo1)?,
        Preset {
            blocks: a.blocks[..a.blocks.len() - 1].to_vec(),
            ..a.clone()
        }
    );
    assert_eq!(
        order(&db.character_draft(dest, &other, saved)?),
        ["slot", "history", "end", "Foo two", "context", "Foo one"]
    );

    other.blocks.retain(|b| b.id != 4);
    let fresh = other.next_block_id()?;
    other.blocks.push(prompt(fresh, "unrelated", false));
    db.revise(dest, &other)?;
    let fallback = db.character_draft(dest, &other, foo2)?;
    assert_eq!(
        order(&fallback),
        [
            "slot",
            "Foo two",
            "Foo new",
            "history",
            "context",
            "Foo one",
            "unrelated"
        ]
    );
    assert_eq!(
        order(&fallback.without_character()),
        ["slot", "history", "context", "unrelated"]
    );
    db.retire(foo)?;
    assert!(db.character_draft(dest, &other, foo1).is_err());
    assert_eq!(
        order(&db.character_draft(dest, &other, saved)?),
        [
            "slot",
            "Foo two",
            "history",
            "context",
            "Foo one",
            "unrelated"
        ]
    );
    Ok(())
}

#[test]
fn character_swap_respects_preset_restrictions_and_keeps_group_conditions() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Store::create(&root.path().join("profile.sqlite"))?;
    let dest = db.new_preset("work")?;
    let mut local = stack();
    let source = db.new_preset("source")?;
    let mut a = stack();
    a.local_only = true;
    let mut p = prompt(6, "member", true);
    p.group = Some(5);
    let mut group = Block::new(5, "group", Kind::Group);
    group.require = vec!["indoors".into()];
    a.blocks[0].group = Some(5);
    a.blocks.extend([p, group]);
    let r = db.revise(source, &a)?;
    assert!(db.character_draft(dest, &local, r).is_err());
    local.local_only = true;
    let mut copy = db.character_draft(dest, &local, r)?;
    assert_eq!(
        order(&copy),
        ["context", "slot", "member", "group", "history", "end"]
    );
    assert_eq!(copy.blocks[2].group, Some(copy.blocks[3].id));
    assert_eq!(copy.blocks[3].require, ["indoors"]);
    assert!(copy.blocks[0].group.is_none());
    assert_eq!(order(&copy.without_character()), order(&local));
    copy.blocks[0].group = Some(copy.blocks[3].id);
    let mut cleared = copy.without_character();
    assert_eq!(
        order(&cleared),
        ["context", "slot", "group", "history", "end"]
    );
    assert_eq!(cleared.blocks[0].group, Some(cleared.blocks[2].id));
    cleared.blocks.remove(1);
    assert!(db.character_draft(dest, &cleared, r).is_err());
    Ok(())
}
