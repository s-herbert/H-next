//! Cross-panel acceptance. All provider traffic is loopback, no device is opened.
use super::*;
use crate::{
    plugins::{Review, fixture},
    window::probe::Display,
};
use connections::{Control as Model, Field};
use plugins::Control as Plugin;
use prompts::Control as Prompt;
use std::{io::Write, net::TcpListener};

const WIDTH: usize = 1280;
const HEIGHT: usize = 850;

/// Changes within the text area, ignoring window chrome, new model labels
/// and request status. Comparing to a different scroll offset demonstrates
/// that the crop actually sees different rows.
fn changed(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), 4 * WIDTH * HEIGHT);
    (355..620)
        .map(|y| {
            let start = 4 * (y * WIDTH + 380);
            let end = start + 4 * 730;
            a[start..end]
                .as_chunks::<4>()
                .0
                .iter()
                .zip(b[start..end].as_chunks::<4>().0.iter())
                .filter(|(a, b)| a != b)
                .count()
        })
        .sum()
}

#[test]
#[ignore = "isolated offscreen desktop, package and simulated output"]
fn setup_to_call_and_back_keeps_the_same_edit_and_model_ownership() -> Result<()> {
    let mut screen = Display::new(WIDTH as u32, HEIGHT as u32);
    let mut app = Scratch::new()?;
    let mut output = app.db.run(|h| Ok(h.fake_output()))?;
    let socket = TcpListener::bind(("127.0.0.1", 0))?;
    let address = format!("http://{}/chat", socket.local_addr()?);
    let root = app.db.run(|h| Ok(h.plugins.root.clone()))?;
    let package = Review::read(fixture())?.install(&root)?;
    app.db
        .run(move |h| h.plugins.register(&mut h.db, package))?;

    app.handle(Input::Setup)?;
    for change in [
        Model::Set(Field::Model, "first".into()),
        Model::Set(Field::Provider, "mock".into()),
        Model::Set(Field::Destination, "wrong endpoint".into()),
        Model::Modern(true),
        Model::Set(Field::Tokens, "20".into()),
        Model::Plain(true),
        Model::Transport(Transport::HttpJson),
    ] {
        app.handle(Input::Connection(change))?;
    }
    app.update(Input::Connection(Model::Save));
    assert!(app.active.status.contains("endpoint"));
    screen.paint(&app);
    for change in [
        Model::Set(Field::Destination, address),
        Model::Save,
        Model::Set(Field::Model, "next".into()),
        Model::Save,
        Model::Apply(0),
    ] {
        app.handle(Input::Connection(change))?;
    }
    app.open_prompt_editor();
    let lines = (0..188)
        .map(|i| {
            format!(
                "Instruction {i} for {{{{user}}}}. {}",
                "word ".repeat(i % 8)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    replace_prompt(&mut app, &lines)?;
    app.handle(Input::Prompt(Prompt::Move(1)))?;
    assert_eq!(app.active.doc().blocks[0].id, 2);
    app.handle(Input::Save)?;
    let revision = app.active.plan.revision;
    replace_prompt(&mut app, "unintended")?;
    app.handle(Input::Undo)?;
    assert_eq!(app.prompt_text(), lines);
    let draft = lines.replace("Instruction 86", "Still editing this");
    replace_prompt(&mut app, &draft)?;
    screen.focus(&app, "prompt-editor");
    screen.paint(&app);
    assert!(app.active.draft.find("Still editing this", false));
    screen.paint(&app);
    let base = screen.editor(&app);
    app.handle(Input::Edit(Action::Scroll { lines: -4 }))?;
    screen.paint(&app);
    let scrolled = screen.editor(&app);
    let delta = changed(&base, &scrolled);
    assert!(delta > 1000, "no visual evidence of scroll {delta}");
    let cursor = app.active.draft.content.cursor();

    let mut advance = |app: &mut Scratch, until: fn(&Scratch) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            output.write(&mut [0.; 960], 10_000_000);
            app.tick();
            if until(app) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{} {:?}",
                app.active.status,
                app.state.plugin.problem
            );
            std::thread::sleep(Duration::from_millis(8));
        }
    };
    app.handle(Input::Setup)?;
    screen.paint(&app);
    app.handle(Input::Plugin(Plugin::Open))?;
    app.handle(Input::Plugin(Plugin::Enable("binaural".into())))?;
    advance(&mut app, |a| a.state.plugin.manifest.is_some());
    screen.paint(&app);
    let owner = app.state.plugin.activation;
    let button = &app.state.plugin.manifest.as_ref().unwrap().controls[0];
    let command = Plugin::Invoke(owner, button.tool.clone(), button.args.clone());
    app.handle(Input::Plugin(command))?;
    advance(&mut app, |a| a.state.plugin.audible);
    app.handle(Input::Plugin(Plugin::Close))?;
    let (tx, rx) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        for (i, model) in ["first", "next"].into_iter().enumerate() {
            let mut c = fixture_connection(&socket);
            let body = read_request(&mut c, "/chat", None)?;
            assert_eq!(body["model"], model);
            assert_eq!(body["max_completion_tokens"], 20);
            let history = body["messages"].to_string();
            assert!(history.contains("Instruction 86 for You"));
            assert!(!history.contains("Still editing this"));
            if i == 0 {
                rx.recv_timeout(Duration::from_secs(5)).unwrap();
            } else {
                assert!(history.contains("Here 0."));
            }
            let response=serde_json::json!({"model":model,"choices":[{"finish_reason":"stop","message":{"content":format!("Here {i}.")}}]}).to_string();
            write!(
                c,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                response.len()
            )?;
        }
        Ok(())
    });

    app.handle(Input::Compose("Hello".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Quick(quick::Control::Toggle))?;
    screen.paint(&app);
    app.handle(Input::Connection(Model::Apply(1)))?;
    app.handle(Input::CaptionSize(57))?;
    app.stop_signal();
    advance(&mut app, |a| !a.state.plugin.audible);
    app.handle(Input::Quick(quick::Control::Toggle))?;
    assert!(app.pane().1 == Pane::Call);
    tx.send(()).unwrap();
    advance(&mut app, |a| a.has_cue());
    screen.paint(&app);
    assert_eq!(app.size, 57);
    advance(&mut app, |a| !a.running());
    assert_eq!(app.active.card.answer, "Here 0.");
    app.handle(Input::Compose("Again".into()))?;
    app.handle(Input::Send)?;
    advance(&mut app, |a| !a.running());
    server.join().unwrap()?;
    assert_eq!(app.active.card.answer, "Here 1.");
    for (item, expected) in app.active.deck.iter().zip(["first", "next"]) {
        let id = item.assistant;
        let saved = app.db.run(move |h| Ok(h.db.provenance(id)?.remove(0)))?;
        assert_eq!(saved.plan.revision, revision);
        assert_eq!(saved.plan.route.model, expected);
        assert_eq!(saved.model.as_deref(), Some(expected));
    }
    assert_eq!(app.active.deck.len(), 2);
    assert!(app.pane().1 == Pane::Call);

    app.handle(Input::Setup)?;
    assert!(app.pane().1 == Pane::Prompts);
    screen.paint(&app);
    let returned = screen.editor(&app);
    let different = changed(&scrolled, &returned);
    assert!(
        different < delta / 10,
        "{different} changed pixels after return vs {delta} when scrolling"
    );
    assert_eq!(app.prompt_text(), draft);
    assert_eq!(app.active.draft.content.cursor(), cursor);
    assert_eq!(
        app.active.draft.content.selection().as_deref(),
        Some("Still editing this")
    );
    app.handle(Input::Undo)?;
    assert_eq!(app.prompt_text(), lines);
    app.handle(Input::Redo)?;
    assert_eq!(app.prompt_text(), draft);
    eprintln!(
        "0 forced setup visits during both turns. {different} different editor pixels on return vs {delta} after scrolling"
    );
    Ok(())
}

#[test]
fn text_rules_preview_display_and_reopen_leave_raw_prose_and_history_intact() -> Result<()> {
    use prose::Control::*;
    let dir = tempfile::tempdir()?;
    let profile = crate::profile::Profile::parse(dir.path(), std::iter::empty(), false)?;
    let mut app = Scratch::profile(profile.clone())?;
    let socket = TcpListener::bind(("127.0.0.1", 0))?;
    app.handle(Input::Model("private".into()))?;
    app.handle(Input::Endpoint(format!(
        "http://{}/chat",
        socket.local_addr()?
    )))?;
    app.handle(Input::Local)?;
    for command in [
        SendPattern("your|there".into()),
        SendText("new".into()),
        DisplayPattern("/there/i".into()),
        DisplayText("along".into()),
        Apply,
    ] {
        app.handle(Input::Prose(command))?;
    }
    app.handle(Input::Prose(SendPattern("[".into())))?;
    assert!(app.handle(Input::Prose(Apply)).is_err());
    app.handle(Input::Prose(Restore))?;
    app.handle(Input::Compose("Hello there".into()))?;
    app.handle(Input::Preview)?;
    wait_report(&mut app)?;
    assert!(
        app.active.preview.contains("Hello new"),
        "{}",
        app.active.preview
    );
    assert_eq!(app.composed(), "Hello there");
    let peer = std::thread::spawn(move || -> std::io::Result<()> {
        let mut c = fixture_connection(&socket);
        let b = read_request(&mut c, "/chat", None)?;
        assert!(b["messages"].to_string().contains("Hello new"));
        let body=serde_json::json!({"choices":[{"message":{"content":"There we go."},"finish_reason":"stop"}]}).to_string();
        write!(
            c,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )?;
        Ok(())
    });
    app.handle(Input::Send)?;
    drain(&mut app);
    peer.join().unwrap()?;
    assert_eq!(app.active.card.answer, "There we go.");
    assert_eq!(app.displayed(), "along we go.");
    let reply = app.active.deck[0].assistant;
    drop(app);
    let mut app = Scratch::profile(profile)?;
    assert_eq!(app.displayed(), "along we go.");
    assert_eq!(app.db.message(reply)?.text, "There we go.");
    let row = app.db.run(move |h| Ok(h.db.provenance(reply)?.remove(0)))?;
    assert_eq!(
        row.generation.unwrap().send_rule.unwrap().replacement,
        "new"
    );
    app.handle(Input::Prose(DisplayPattern(String::new())))?;
    app.handle(Input::Prose(Apply))?;
    assert_eq!(app.displayed(), "There we go.");
    Ok(())
}

#[test]
#[ignore = "offscreen GPU, isolated call history"]
fn settled_deck_changes_depth_swipes_searches_and_releases_departing_words() -> Result<()> {
    use iced_wgpu::core::{Event, Point, mouse};
    let mut screen = Display::new(WIDTH as u32, HEIGHT as u32);
    let mut app = Scratch::new()?;
    let call = app.active.call;
    let (a, b, other, long) = app.db.run(move |h| {
        fn line(role: Role, text: &str) -> Line<'_> {
            Line {
                role,
                text,
                name: "Companion",
                speaker: None,
                stamp: 1,
            }
        }
        h.db.append(call, line(Role::User, "Did you hear me?"))?;
        let a =
            h.db.append(call, line(Role::Assistant, "I did. We can take a minute."))?;
        h.db.append(call, line(Role::User, "Should I move?"))?;
        let b = h.db.append(
            call,
            line(
                Role::Assistant,
                "Only if you’re uncomfortable.\n\nCan you still hear me from there?",
            ),
        )?;
        let ask = format!(
            "{} Check the last step, please.",
            "Earlier comments. ".repeat(13)
        );
        h.db.append(call, line(Role::User, &ask))?;
        let body = format!(
            "{}Look closer at this waterline.{}",
            "One more breath.\n".repeat(96),
            "\nThere’s no rush.".repeat(5)
        );
        let long = h.db.append(call, line(Role::Assistant, &body))?;
        let other = h.db.alternative(
            a,
            line(Role::Assistant, "Yes, I’m right here. Can you hear me too?"),
            false,
        )?;
        h.db.select(call, b)?;
        Ok((a, b, other, long))
    })?;
    app.refresh(b)?;
    let start = Instant::now();
    let b_pixels = screen.frame(&mut app, start, "settled");
    app.handle(Input::Page(-1))?;
    let old = screen.frame(&mut app, start, "outgoing");
    let middle = screen.frame(&mut app, start + Duration::from_millis(34), "depth");
    let a_pixels = screen.frame(&mut app, start + Duration::from_millis(410), "older");
    assert_eq!(
        changed(&old, &b_pixels),
        0,
        "first draw must retain outgoing words"
    );
    assert!(changed(&middle, &old) > 800 && changed(&middle, &a_pixels) > 800);
    assert!(changed(&a_pixels, &old) > 800);
    assert_eq!(app.db.selected(call)?, Some(a));
    let t = start + Duration::from_secs(1);
    app.handle(Input::Swipe(1))?;
    assert_eq!(app.db.selected(call)?, Some(other));
    let old = screen.frame(&mut app, t, "swiping");
    let half = screen.frame(&mut app, t + Duration::from_millis(62), "side");
    let next = screen.frame(&mut app, t + Duration::from_millis(340), "alternative");
    assert_eq!(changed(&old, &a_pixels), 0);
    assert!(changed(&half, &old) > 800 && changed(&half, &next) > 800);
    app.handle(Input::Motion(true))?;
    app.handle(Input::Swipe(-1))?;
    let fresh = screen.frame(&mut app, t, "reduced");
    assert_eq!(changed(&fresh, &a_pixels), 0);
    app.handle(Input::Page(2))?;
    assert_eq!(app.db.selected(call)?, Some(long));
    let initial = screen.frame(&mut app, t, "long");
    screen.input(
        &mut app,
        Event::Mouse(mouse::Event::CursorMoved {
            position: Point::new(610., 380.),
        }),
    );
    let wheel = || {
        Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0., y: -1. },
        })
    };
    screen.input(&mut app, wheel());
    let scrolled = screen.frame(&mut app, t, "scroll");
    assert!(changed(&initial, &scrolled) > 200);
    assert_eq!(app.db.selected(call)?, Some(long));
    app.handle(Input::Query("last step".into()))?;
    find_and_wait(&mut app, 1)?;
    assert!(app.active.card.user.contains("last step"));
    app.handle(Input::Prose(prose::Control::DisplayPattern(
        "waterline".into(),
    )))?;
    app.handle(Input::Prose(prose::Control::DisplayText("水際".into())))?;
    app.handle(Input::Prose(prose::Control::Apply))?;
    app.handle(Input::Query("WATERline".into()))?;
    find_and_wait(&mut app, 1)?;
    let matched = screen.frame(&mut app, t, "match");
    assert_eq!(&app.displayed()[app.active.card.hits[0].clone()], "水際");
    let highlighted = matched
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|c| c[0] > 100 && c[1] > 70 && c[2] < 98 && c[0] > c[1])
        .count();
    assert!(
        highlighted > 100,
        "expected a visible match below the initial viewport, got {highlighted} gold pixels"
    );
    app.handle(Input::Motion(false))?;
    app.handle(Input::Page(-1))?;
    screen.frame(&mut app, t, "before-switch");
    app.handle(Input::NewCall)?;
    let new_call = screen.frame(&mut app, t, "after-switch");
    let settled = screen.frame(&mut app, t + Duration::from_secs(1), "after-idle");
    assert_eq!(changed(&new_call, &settled), 0);
    assert!(app.active.card.answer.is_empty());
    Ok(())
}

#[test]
fn adjacent_inputs_keep_the_actual_branch_and_offer_the_right_edit() -> Result<()> {
    let mut app = Scratch::new()?;
    let call = app.active.call;
    let (a, b, reply) = app.db.run(move |h| {
        let entry = |role, text| Line {
            role,
            text,
            name: "Fixture",
            speaker: None,
            stamp: 1,
        };
        let question = format!("{} here be dragons", "input ".repeat(150));
        let a = h.db.append(call, entry(Role::User, &question))?;
        let b = h.db.append(call, entry(Role::User, "one more detail"))?;
        let reply = h.db.append(call, entry(Role::Assistant, "Right."))?;
        Ok((a, b, reply))
    })?;
    app.refresh(reply)?;
    app.handle(Input::Query("dragons".into()))?;
    find_and_wait(&mut app, 1)?;
    assert_eq!(app.db.selected(call)?, Some(a));
    assert_eq!(app.active.card.user, "one more detail");
    assert_eq!(app.active.card.answer, "Right.");
    assert!(
        app.active
            .card
            .anchor
            .as_ref()
            .unwrap()
            .preview
            .contains("dragons")
    );
    app.handle(Input::Query(String::new()))?;
    assert!(
        !app.active
            .card
            .anchor
            .as_ref()
            .unwrap()
            .preview
            .contains("dragons")
    );
    app.handle(Input::Review(review::Action::Open(Target::User)))?;
    app.handle(Input::Review(review::Action::Hide))?;
    assert!(app.db.message(a)?.hidden);
    assert!(!app.db.message(b)?.hidden);
    app.handle(Input::Review(review::Action::Open(Target::User)))?;
    app.handle(Input::Review(review::Action::Hide))?;
    app.handle(Input::Page(0))?;
    assert_eq!(app.db.selected(call)?, Some(reply));
    assert!(app.active.card.anchor.is_none());
    app.land(a)?;
    app.handle(Input::NewCall)?;
    app.handle(Input::Switch)?;
    assert_eq!(app.active.card.anchor.as_ref().unwrap().id, a);
    app.handle(Input::Compose("new branch".into()))?;
    app.handle(Input::Send)?;
    assert_eq!(
        app.db.message(app.active.deck[0].user.unwrap())?.parent,
        Some(a)
    );
    app.handle(Input::Stop)?;
    app.land(b)?;
    assert_eq!(app.db.selected(call)?, Some(reply));
    assert!(app.active.card.anchor.is_none());
    let id = app.db.run(move |h| {
        h.db.append(
            call,
            Line {
                role: Role::User,
                text: "still waiting",
                name: "Fixture",
                speaker: None,
                stamp: 2,
            },
        )
    })?;
    app.land(id)?;
    app.handle(Input::Page(1))?;
    assert_eq!(app.db.selected(call)?, Some(id));
    assert_eq!(
        app.active.card.anchor.as_ref().unwrap().preview,
        "still waiting"
    );
    app.handle(Input::Review(review::Action::Open(Target::User)))?;
    app.handle(Input::Review(review::Action::Resend))?;
    let input = app.active.deck.last().unwrap().user.unwrap();
    assert_eq!(app.db.message(input)?.parent, Some(reply));
    assert_eq!(app.db.message(input)?.text, "still waiting");
    app.handle(Input::Stop)?;
    Ok(())
}

#[test]
fn single_unanswered_input_keeps_its_own_editor_and_map() -> Result<()> {
    let mut app = Scratch::new()?;
    let call = app.active.call;
    let pending = app.db.run(move |h| {
        h.db.append(
            call,
            Line {
                role: Role::User,
                text: "first question",
                name: "Fixture",
                speaker: None,
                stamp: 2,
            },
        )
    })?;
    app.land(pending)?;
    assert!(app.active.deck.is_empty());
    assert_eq!(app.active.card.anchor.as_ref().unwrap().id, pending);
    app.handle(Input::Review(review::Action::Open(Target::User)))?;
    app.handle(Input::Review(review::Action::Cancel))?;
    open_map(&mut app)?;
    app.navigate(map::Action::Jump)?;
    assert_eq!(app.db.selected(call)?, Some(pending));
    app.handle(Input::Review(review::Action::Open(Target::User)))?;
    app.handle(Input::Review(review::Action::Resend))?;
    assert_eq!(app.active.card.user, "first question");
    assert!(app.active.card.anchor.is_none());
    app.handle(Input::Stop)?;
    Ok(())
}

#[test]
fn review_a_character_in_the_editor_then_use_it_for_one_swipe_and_restore_only_its_prompts()
-> Result<()> {
    use Input::Prompt;
    use prompts::{Control::*, Flag, Tab};
    let mut app = Scratch::new()?;
    app.handle(Input::Setup)?;
    replace_prompt(&mut app, "Keep this across every swap.")?;
    app.handle(Prompt(Add(Kind::CharacterMarker)))?;
    app.handle(Input::Save)?;
    let original = app.active.plan.clone();
    let preset = app.active.preset;
    app.handle(Input::Compose("Hello".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Stop)?;
    let first = app.active.deck[0].assistant;

    app.handle(Prompt(Name("For rehearsal".into())))?;
    app.handle(Prompt(Copy(true)))?;
    replace_prompt(&mut app, "You are the coach.")?;
    app.handle(Prompt(Toggle(Flag::Character, true)))?;
    app.handle(Prompt(Share))?;
    app.handle(Input::Save)?;
    let from = app.active.plan.revision;
    let pin = app.active.draft.block().unwrap().options.pin;
    assert!(pin.is_some());
    app.handle(Prompt(Switch(original.revision)))?;
    app.handle(Prompt(Show(Tab::Presets)))?;
    let before = app.active.doc();
    app.handle(Prompt(ReviewMarked(Some(from))))?;
    assert_eq!(app.active.doc(), before);
    app.handle(Prompt(CancelMarked))?;
    app.handle(Prompt(ApplyMarked))?;
    assert_eq!(app.active.doc(), before);
    app.handle(Prompt(ReviewMarked(Some(from))))?;
    app.handle(Prompt(ApplyMarked))?;
    assert_eq!(app.active.preset, preset);
    assert_eq!(app.active.draft.block().unwrap().options.pin, pin);
    assert_eq!(app.active.draft.content.text(), "You are the coach.");
    assert_eq!(app.active.plan.revision, original.revision);
    app.handle(Input::Undo)?;
    assert_eq!(app.active.doc(), before);
    app.handle(Input::Redo)?;
    app.handle(Prompt(Move(-1)))?;
    app.handle(Prompt(Move(-1)))?;
    app.handle(Input::Save)?;
    let after = app.active.plan.revision;
    app.handle(Input::Retry)?;
    let second = app.active.deck[0].assistant;
    app.handle(Input::Stop)?;
    let plans = app.db.run(move |h| {
        Ok([
            h.db.provenance(first)?[0].plan.clone(),
            h.db.provenance(second)?[0].plan.clone(),
        ])
    })?;
    assert_eq!(plans[0].revision, original.revision);
    assert_eq!(plans[1].revision, after);
    assert_eq!(plans[0].speaker, plans[1].speaker);
    assert_eq!(app.active.card.alternatives.len(), 2);

    app.handle(Prompt(ReviewMarked(None)))?;
    app.handle(Prompt(ApplyMarked))?;
    app.handle(Prompt(Select(1)))?;
    replace_prompt(&mut app, "Changed after the swap.")?;
    app.handle(Input::Save)?;
    app.handle(Prompt(CharacterRevision(from.to_string())))?;
    assert!(app.handle(Prompt(ReviewEarlier)).is_err());
    app.handle(Prompt(CharacterRevision(format!("r{after}"))))?;
    app.handle(Prompt(ReviewEarlier))?;
    app.handle(Prompt(ApplyMarked))?;
    let restored = app.active.doc();
    assert_eq!(restored.blocks[1].options.pin, pin);
    assert_eq!(
        restored.blocks[0].kind,
        Kind::Instruction {
            role: h_call::store::Role::System,
            text: "Changed after the swap.".into()
        }
    );
    assert_eq!(app.active.deck[0].assistant, second);
    Ok(())
}

#[test]
fn inspect_uses_the_original_model_and_trigger_decisions_even_after_an_edit() -> Result<()> {
    let mut app = Scratch::new()?;
    let call = app.active.call;
    let target = app.active.preset;
    let route = app.active.plan.clone();
    let mut doc = app.active.doc();
    doc.blocks[0].options.variants.push(Variant {
        provider: route.route.provider.clone(),
        model: route.route.model.clone(),
        text: "Model-specific base".into(),
        local_only: true,
    });
    let mut gated = Block::new(
        7,
        "Trigger",
        Kind::Instruction {
            role: Role::System,
            text: "Only with the keyword".into(),
        },
    );
    gated.condition = Some(Condition {
        keywords: "beach".into(),
        depth: 1,
        sticky: 0,
        cooldown: 0,
        prevent_recursion: false,
        exclude_recursion: false,
        recursion_depth: None,
    });
    doc.blocks.push(gated);
    app.active.plan = app
        .db
        .run(move |h| h.db.revise_and_bind(call, target, &doc, &route))?;
    app.handle(Input::Compose("beach".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Stop)?;
    let first = app.active.deck[0];
    app.db
        .run(move |h| h.db.edit(first.user.unwrap(), "home"))?;
    app.handle(Input::Script(true))?;
    app.handle(Input::Retry)?;
    app.handle(Input::Stop)?;
    app.db.run(move |h| {
        let id = h.db.provenance(first.assistant)?[0].request;
        assert!(h.db.report(id, "background search", "result from the first swipe")?);
        Ok(())
    })?;
    inspect(&mut app)?;
    assert!(!app.active.preview.contains("result from the first swipe"));
    let chosen = app.active.preview.split("Settings").next().unwrap();
    assert!(chosen.contains("Default fallback"), "{chosen}");
    assert!(!chosen.contains("Only with the keyword") && !chosen.contains("Model-specific base"));
    app.handle(Input::Setup)?;
    app.handle(Input::Swipe(-1))?;
    inspect(&mut app)?;
    assert_eq!(
        app.active
            .preview
            .matches("result from the first swipe")
            .count(),
        1
    );
    let chosen = app.active.preview.split("Settings").next().unwrap();
    assert!(
        chosen.contains("Only with the keyword") && chosen.contains("Model-specific base"),
        "{chosen}"
    );
    app.db.run(move |h| {
        let other = h.db.new_call("imported")?;
        let imported = h.db.append(
            other,
            Line {
                role: Role::Assistant,
                name: "Unknown",
                text: "History",
                speaker: None,
                stamp: 10,
            },
        )?;
        assert!(
            inspection::report(h.db.reader()?.inspect_turn(imported, Default::default())?)?
                .contains("unknown")
        );
        Ok(())
    })
}

#[test]
fn a_late_inspection_cannot_replace_a_new_preview_or_claim_muted_words() -> Result<()> {
    let mut app = Scratch::new()?;
    app.handle(Input::Compose("test".into()))?;
    app.handle(Input::Send)?;
    let assistant = app.state.reply.unwrap();
    app.handle(Input::Stop)?;
    app.handle(Input::Inspect)?;
    assert!(app.inspection.is_some());
    app.active.preview = "Different revision".into();
    app.poll()?;
    assert!(app.inspection.is_none());
    assert_eq!(app.active.preview.as_ref(), "Different revision");
    let reader = app.db.run(|h| h.db.reader())?;
    assert!(matches!(
        reader.inspect_turn(
            assistant,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true))
        ),
        Err(Error::Cancelled)
    ));
    let mut saved = reader.inspect_turn(assistant, Default::default())?.unwrap();
    let text = "hello silence 風・echo stop now";
    let end = text.find(" now").unwrap();
    let start = text.find('風').unwrap();
    saved.attempts[0].delivery = Some(Progress {
        displayed: text.into(),
        voiced: vec![0..5, start..start + 3],
        partial_word: Some("echo".into()),
        interrupted: true,
        speech_cut: Some(SpeechCut {
            requested_ms: 1000,
            estimated_output_end_ms: Some(1012),
        }),
        flushed_from: Some(end),
    });
    let receipt = inspection::report(Some(saved))?;
    assert!(receipt.contains("Estimated complete words   hello … 風\n"));
    assert!(receipt.contains("Estimated partial word   echo\n"));
    assert!(receipt.contains("Estimated output tail   12 ms"));
    assert!(receipt.contains("Revealed by Stop\n now"));
    Ok(())
}

#[test]
fn moving_groups_preserves_member_order_history_and_the_original_revision() -> Result<()> {
    use Input::Prompt;
    use prompts::Control::*;
    let mut app = Scratch::new()?;
    app.handle(Input::Setup)?;
    let revision = app.active.plan.revision;
    let original = app.active.doc();
    let ids = |app: &Scratch| {
        app.active
            .doc()
            .blocks
            .into_iter()
            .map(|b| b.id)
            .collect::<Vec<_>>()
    };
    let mut apply = |ops: Vec<prompts::Control>| -> Result<()> {
        for op in ops {
            app.handle(Prompt(op))?;
        }
        Ok(())
    };
    let instruction = |text: &str| {
        Add(Kind::Instruction {
            role: h_call::store::Role::System,
            text: text.into(),
        })
    };
    apply(vec![
        Add(Kind::Group),
        instruction("one"),
        instruction("two"),
        instruction("three"),
        instruction("out of group"),
        Mark(6, true),
        Mark(4, true),
        Select(3),
        Place(BlockPlacement::InGroup),
    ])?;
    assert_eq!(ids(&app), [1, 2, 3, 4, 6, 5, 7]);
    let group = app.active.doc();
    assert!(
        group
            .blocks
            .iter()
            .filter(|b| [4, 6].contains(&b.id))
            .all(|b| b.group == Some(3))
    );
    app.handle(Prompt(Move(-1)))?;
    assert_eq!(ids(&app), [1, 3, 4, 6, 2, 5, 7]);
    app.handle(Input::Undo)?;
    assert_eq!(app.active.doc(), group);
    app.handle(Input::Redo)?;
    app.handle(Prompt(Select(2)))?;
    app.handle(Prompt(Move(-1)))?;
    assert_eq!(ids(&app), [1, 2, 3, 4, 6, 5, 7]);
    app.handle(Prompt(Mark(2, true)))?;
    app.handle(Prompt(Select(3)))?;
    assert!(app.handle(Prompt(Place(BlockPlacement::InGroup))).is_err());
    assert_eq!(app.active.doc(), group);
    app.handle(Prompt(ClearMarks))?;
    app.handle(Prompt(Select(6)))?;
    app.handle(Prompt(Move(-1)))?;
    assert_eq!(ids(&app), [1, 2, 3, 6, 4, 5, 7]);
    app.handle(Prompt(Select(4)))?;
    app.handle(Prompt(Move(1)))?;
    assert_eq!(ids(&app), [1, 2, 3, 6, 5, 4, 7]);
    app.handle(Prompt(Mark(7, true)))?;
    app.handle(Prompt(Mark(3, true)))?;
    app.handle(Prompt(Select(4)))?;
    assert!(app.handle(Prompt(Place(BlockPlacement::Before))).is_err());
    app.handle(Prompt(Filter("history".into())))?;
    app.handle(Prompt(Select(2)))?;
    app.handle(Prompt(Place(BlockPlacement::Before)))?;
    assert_eq!(ids(&app), [1, 3, 6, 4, 7, 2, 5]);
    app.handle(Input::Save)?;
    let saved = app.active.plan.revision;
    assert_ne!(saved, revision);
    let doc = app.active.doc();
    app.db.run(move |h| {
        assert_eq!(h.db.inspect(revision)?, original);
        assert_eq!(h.db.inspect(saved)?, doc);
        Ok(())
    })
}

#[test]
fn changing_staged_files_retires_completed_and_pending_previews() -> Result<()> {
    let mut app = Scratch::new()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("sample.jpg");
    std::fs::write(&path, [0xff, 0xd8, 0xff, 0x11])?;
    app.handle(Input::Compose("Look at this".into()))?;
    app.handle(Input::Setup)?;
    app.handle(Input::Preview)?;
    wait_report(&mut app)?;
    assert!(app.active.preview.contains("Look at this"));
    app.handle(Input::Files(files::Action::Drop(path)))?;
    settle_files(&mut app)?;
    assert!(app.active.preview.is_empty());
    app.handle(Input::Preview)?;
    wait_report(&mut app)?;
    assert!(app.active.preview.contains("[1 attached]"));
    app.handle(Input::Preview)?;
    assert!(app.inspection.is_some());
    app.handle(Input::Files(files::Action::Remove(0)))?;
    wait_report(&mut app)?;
    assert!(app.active.preview.is_empty());
    assert_eq!(app.composed(), "Look at this");
    Ok(())
}

#[test]
fn preview_matches_steer_files_sent_after_model_changes_and_expiry() -> Result<()> {
    let mut app = Scratch::new()?;
    app.handle(Input::Compose("Start".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Pause)?;
    // A file-only steer belongs to a request inside the reply. Later
    // models can still receive both files.
    for byte in [1, 2] {
        app.active.files.push(("image/png".into(), vec![byte]));
    }
    app.handle(Input::Send)?;
    app.handle(Input::Send)?;
    app.handle(Input::Stop)?;

    let server = TcpListener::bind(("127.0.0.1", 0))?;
    app.handle(Input::Setup)?;
    app.handle(Input::Prompt(Prompt::Expiry("2".into())))?;
    app.handle(Input::Prompt(Prompt::SaveCall))?;
    for change in [
        Model::Set(Field::Provider, "mock".into()),
        Model::Set(
            Field::Destination,
            format!("http://{}/chat", server.local_addr()?),
        ),
        Model::Transport(Transport::HttpJson),
        Model::Plain(true),
        Model::Set(Field::Model, "images".into()),
        Model::Save,
        Model::Set(Field::Model, "text".into()),
        Model::TextOnly(true),
        Model::Save,
    ] {
        app.handle(Input::Connection(change))?;
    }
    for (model, marker, images, labels) in [
        (0, "User steer  [2 attached]", 2, 0),
        (1, "User steer  [2 attachment labels only]", 0, 2),
        (0, "User steer", 0, 0),
    ] {
        app.handle(Input::Connection(Model::Apply(model)))?;
        app.handle(Input::Compose("Next".into()))?;
        app.handle(Input::Preview)?;
        wait_report(&mut app)?;
        let steer = app
            .active
            .preview
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("User steer"));
        assert_eq!(steer, Some(marker), "{}", app.active.preview);
        assert!(!app.active.preview.contains("data:image"));
        app.handle(Input::Setup)?;
        app.handle(Input::Send)?;
        let mut socket = fixture_connection(&server);
        let sent = read_request(&mut socket, "/chat", None)?["messages"].to_string();
        assert_eq!(sent.matches("data:image/png;base64,").count(), images);
        assert_eq!(sent.matches("[image attachment omitted]").count(), labels);
        let response = r#"{"choices":[{"finish_reason":"stop","message":{"content":"OK"}}]}"#;
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        )?;
        drain(&mut app);
        assert_eq!(app.active.card.answer, "OK");
        app.handle(Input::Setup)?;
    }
    Ok(())
}

#[test]
fn previews_stay_bound_to_the_draft_and_branch_across_reads_and_switches() -> Result<()> {
    let mut app = Scratch::new()?;
    let original = app.active.call;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("long.jsonl");
    let mut data = String::new();
    for i in 0..6000 {
        data.push_str(&format!("{{\"name\":\"Pat\",\"is_user\":true,\"mes\":\"question {i}\"}}\n{{\"name\":\"Jules\",\"is_user\":false,\"mes\":\"response {i}\"}}\n"));
    }
    std::fs::write(&path, data)?;
    app.handle(Input::Files(files::Action::Drop(path)))?;
    settle_files(&mut app)?;
    let call = app.active.call;
    assert_ne!(call, original);
    let tip = app.db.run(move |h| h.db.selected(call))?;
    app.handle(Input::Compose("provisional".into()))?;
    app.handle(Input::Setup)?;
    app.handle(Input::Preview)?;
    assert!(app.inspection.is_some());
    app.handle(Input::Compose("second draft".into()))?;
    wait_report(&mut app)?;
    assert!(app.active.preview.is_empty());
    app.handle(Input::Preview)?;
    app.handle(Input::Prompt(Prompt::Show(prompts::Tab::Prompts)))?;
    wait_report(&mut app)?;
    assert!(app.active.preview.is_empty());
    app.handle(Input::Preview)?;
    app.handle(Input::Switch)?;
    assert_eq!(app.active.call, original);
    assert!(app.inspection.is_none());
    app.handle(Input::Switch)?;
    assert_eq!(app.active.call, call);
    assert!(app.active.preview.is_empty());
    app.handle(Input::Preview)?;
    app.handle(Input::Prompt(Prompt::RetryPreview))?;
    wait_report(&mut app)?;
    assert!(app.active.preview.contains("question 5999"));
    assert!(!app.active.preview.contains("response 5999"));
    assert!(!app.active.preview.contains("second draft"));
    app.handle(Input::Preview)?;
    wait_report(&mut app)?;
    assert!(app.active.preview.contains("response 5999"));
    assert!(app.active.preview.contains("second draft"));
    assert!(!app.active.preview.contains("provisional"));
    assert_eq!(app.db.run(move |h| h.db.selected(call))?, tip);
    assert_eq!(app.composed(), "second draft");
    app.handle(Input::Preview)?;
    app.handle(Input::Setup)?;
    assert!(app.inspection.is_none());
    assert!(app.active.preview.is_empty());
    Ok(())
}
