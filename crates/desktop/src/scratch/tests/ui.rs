//! Offline desktop walkthroughs. The optional PNGs contain fixtures only.
use super::*;
use crate::window::probe::Display;
use prompts::Tab;
use settings::Page;

pub(super) fn frame(
    screen: &mut Display,
    app: &mut Scratch,
    now: Instant,
    width: u32,
    name: &str,
) -> Vec<u8> {
    let bytes = screen.frame(app, now, "ui-frame");
    assert!(
        bytes.as_chunks::<4>().0.iter().any(|px| px[1] > 175),
        "{name} was blank"
    );
    if std::env::var_os("H_NEXT_SAVE_TRACE").is_some() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../target/ui-{width}-{name}.png"));
        image::save_buffer(
            path,
            &bytes,
            width,
            bytes.len() as u32 / 4 / width,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
    bytes
}

#[test]
#[ignore = "offscreen GPU, synthetic workspace"]
fn workspace_pages() -> Result<()> {
    for (width, height) in [(820, 560), (1280, 820)] {
        let mut screen = Display::new(width, height);
        let mut app = Scratch::new()?;
        conversation(&mut app)?;
        app.handle(Input::Compose("Keep this draft".into()))?;
        for (name, page) in [
            ("conversations", Page::Files),
            ("model", Page::Setup(Tab::Model)),
            ("presets", Page::Setup(Tab::Presets)),
            ("stack", Page::Setup(Tab::Stack)),
            ("prompts", Page::Setup(Tab::Prompts)),
            ("rules", Page::Setup(Tab::Rules)),
            ("variables", Page::Setup(Tab::Variables)),
            ("tools", Page::Setup(Tab::Tools)),
            ("inspect", Page::Setup(Tab::Preview)),
            ("text", Page::Setup(Tab::TextRules)),
            ("style", Page::Setup(Tab::Style)),
            ("voice", Page::Voice),
            ("plugins", Page::Plugins),
            #[cfg(feature = "media")]
            ("player", Page::Player),
        ] {
            app.handle(Input::Section(page))?;
            assert_eq!(app.workspace_page(), Some(page));
            frame(&mut screen, &mut app, Instant::now(), width, name);
            if page == Page::Setup(Tab::Stack) {
                app.prompt(prompts::Control::Arrange(true))?;
                frame(&mut screen, &mut app, Instant::now(), width, "organize");
                app.prompt(prompts::Control::Arrange(false))?;
            }
            if page == Page::Setup(Tab::Model) {
                use connections::{Control, Service};
                app.handle(Input::Connection(Control::Choose(Service::Claude)))?;
                app.handle(Input::Connection(Control::SelectModel(
                    "claude-sonnet-4-6".into(),
                )))?;
                frame(
                    &mut screen,
                    &mut app,
                    Instant::now(),
                    width,
                    "local-permission",
                );
                let revision = app.active.plan.revision;
                if width == 820 {
                    click(&mut screen, &mut app, 642., 493.);
                } else {
                    app.handle(Input::Connection(Control::ReviewHosting(revision)))?;
                }
                frame(
                    &mut screen,
                    &mut app,
                    Instant::now(),
                    width,
                    "review-permission",
                );
                app.handle(Input::Connection(Control::AllowHosting(revision)))?;
                app.active.status.clear();
                frame(&mut screen, &mut app, Instant::now(), width, "claude");
                app.handle(Input::Connection(Control::Advanced))?;
                frame(&mut screen, &mut app, Instant::now(), width, "advanced");
                app.handle(Input::Connection(Control::Choose(Service::Ollama)))?;
                frame(&mut screen, &mut app, Instant::now(), width, "local");
                // A mixed stack makes the on/off distinction and grouping
                // visible without requiring a user's own presets.
                let mut draft = app.active.doc();
                draft.blocks.insert(1, Block::new(3, "Pacing", Kind::Group));
                for (index, id, title, text) in [
                    (2, 4, "Breathing cues", "Let the listener set the pace."),
                    (3, 5, "Longer pauses", "Pause between exercises."),
                    (4, 6, "Check in", "Ask how the pace feels before moving on."),
                ] {
                    let mut block = Block::new(
                        id,
                        title,
                        Kind::Instruction {
                            role: Role::System,
                            text: text.into(),
                        },
                    );
                    block.enabled = id != 5;
                    block.group = (id != 6).then_some(3);
                    draft.blocks.insert(index, block);
                }
                app.active.draft.open(draft, Some(1), None);
                app.handle(Input::Save)?;
                app.active.status.clear();
            }
        }
        app.handle(Input::ReturnToStage)?;
        assert_eq!(app.composed(), "Keep this draft");
        assert!(!app.editing());
    }
    Ok(())
}

fn conversation(app: &mut Scratch) -> Result<(Id, Id)> {
    let call = app.active.call;
    let (first, last) = app.db.run(move |h| {
        let entry = |role, text| Line {
            role,
            text,
            name: "Fixture",
            speaker: None,
            stamp: 1,
        };
        h.db.append(call, entry(Role::User, "Can we slow down a little?"))?;
        let a = h.db.append(
            call,
            entry(
                Role::Assistant,
                "Of course. We can stay right here for a minute.",
            ),
        )?;
        h.db.append(
            call,
            entry(Role::User, "I’ve got a few minutes. What should we try?"),
        )?;
        let b = h.db.append(
            call,
            entry(
                Role::Assistant,
                "Let your shoulders drop.\n\nTake a breath with me, as slowly as you like.",
            ),
        )?;
        h.db.alternative(
            b,
            entry(Role::Assistant, "Just sit with me for a moment."),
            false,
        )?;
        h.db.select(call, b)?;
        Ok((a, b))
    })?;
    app.refresh(last)?;
    app.active.title = "A quiet moment".into();
    app.active.status.clear();
    Ok((first, last))
}

#[test]
#[ignore = "isolated reply colors, native offscreen GPU"]
fn reply_color_walkthrough() -> Result<()> {
    use style::Control;
    let mut screen = Display::new(1280, 820);
    let mut app = Scratch::new()?;
    app.handle(Input::Section(Page::Setup(Tab::Style)))?;
    frame(&mut screen, &mut app, Instant::now(), 1280, "style-empty");
    assert_eq!(app.shown(), None);
    app.handle(Input::ReturnToStage)?;
    conversation(&mut app)?;
    let words = "Let your shoulders drop. That’s it.\n\n\
        Take a slow breath in through your nose, just until it feels comfortable. \
        Let it out as if you’re trying to cool a spoonful of tea.\n\n\
        Can you hear the rain behind me? Stay with that sound for a little while. \
        I’ll keep time for us.\n\n\
        One more breath in. And slowly, all the way out.\n\n\
        How does that feel?";
    app.active.card.answer = words.into();
    app.active.card.projected.take();
    let now = Instant::now();
    app.chrome.welcome();
    let default = frame(&mut screen, &mut app, now, 1280, "long");
    let count = |pixels: &[u8], predicate: fn(&[u8; 4]) -> bool| {
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| predicate(p))
            .count()
    };
    let pink = |p: &[u8; 4]| p[0] > 239 && p[1] < 185 && p[2] > 193;
    let sky = |p: &[u8; 4]| p[0] < 144 && p[1] > 185 && p[2] > 238;
    assert!(count(&default, sky) > 500);
    assert!(count(&default, pink) > 200);
    app.handle(Input::Section(Page::Setup(Tab::Style)))?;
    frame(&mut screen, &mut app, now, 1280, "style-live");
    click(&mut screen, &mut app, 954., 451.); // plum
    let preview = frame(&mut screen, &mut app, now, 1280, "style-background");
    let plum = [42, 29, 62, 255];
    assert_eq!(preview[..4], plum);
    app.handle(Input::ReturnToStage)?;
    let colored = frame(&mut screen, &mut app, now, 1280, "background");
    assert_eq!(colored[..4], plum);
    assert!(count(&colored, sky) > 500 && count(&colored, pink) > 200);
    app.handle(Input::Section(Page::Setup(Tab::Style)))?;
    screen.paint(&app);
    click(&mut screen, &mut app, 831., 451.); // black
    assert_eq!(app.style.background(), iced_wgpu::core::Color::BLACK);
    app.handle(Input::Style(Control::Balance(0)))?;
    app.handle(Input::Style(Control::Release))?;
    app.handle(Input::ReturnToStage)?;
    let solid = frame(&mut screen, &mut app, now, 1280, "solid");
    assert!(count(&solid, sky) > count(&default, sky));
    assert_eq!(count(&solid, pink), 0);
    app.handle(Input::Section(Page::Setup(Tab::Style)))?;
    screen.paint(&app);
    click(&mut screen, &mut app, 1118., 187.); // mint
    click(&mut screen, &mut app, 1077., 284.); // gold
    click(&mut screen, &mut app, 989., 363.); // balance
    assert!(app.style.save.is_none());
    let custom = frame(&mut screen, &mut app, now, 1280, "style-custom");
    let mint = |p: &[u8; 4]| p[0] < 133 && p[1] > 227 && p[2] > 201;
    let gold = |p: &[u8; 4]| p[0] > 245 && p[1] > 208 && p[2] < 160;
    let on_stage = |test| {
        custom
            .as_chunks::<{ 1280 * 4 }>()
            .0
            .iter()
            .map(|row| count(&row[..790 * 4], test))
            .sum::<usize>()
    };
    assert!(on_stage(mint) > 500 && on_stage(gold) > 500);
    click(&mut screen, &mut app, 1147., 90.); // reset
    app.handle(Input::ReturnToStage)?;
    assert_eq!(app.displayed(), words);
    let reset = screen.frame(&mut app, now, "reset");
    let body = 1280 * 4 * 110..1280 * 4 * 675;
    assert!(default[body.clone()] == reset[body]);

    app.handle(Input::Section(Page::Setup(Tab::Style)))?;
    for (part, value) in [
        (style::Part::Background, "#FDF4EF"),
        (style::Part::Base, "#194673"),
        (style::Part::Accent, "#892254"),
    ] {
        app.handle(Input::Style(Control::Set(part, value.into())))?;
    }
    app.handle(Input::ReturnToStage)?;
    let light = frame(&mut screen, &mut app, now, 1280, "background-light");
    assert_eq!(light[..4], [253, 244, 239, 255]);
    let title_pixels = light.as_chunks::<{ 1280 * 4 }>().0[15..60]
        .iter()
        .map(|row| count(&row[..205 * 4], |p| p[0] < 75 && p[1] < 75 && p[2] < 75))
        .sum::<usize>();
    assert!(
        title_pixels > 100,
        "navigation vanished on a light background"
    );
    Ok(())
}

fn mint(bytes: &[u8]) -> usize {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] < 180 && p[1] > 215 && p[2] > 190)
        .count()
}

#[test]
#[ignore = "isolated stage, native offscreen GPU"]
fn receding_stage_and_playback() -> Result<()> {
    for (width, height) in [(820, 560), (1280, 820)] {
        let mut screen = Display::new(width, height);
        let mut app = Scratch::new()?;
        app.active.plan.route.provider = "unconfigured".into();
        let start = Instant::now();
        frame(&mut screen, &mut app, start, width, "start");
        app.handle(Input::Script(false))?;
        let (first, last) = conversation(&mut app)?;
        let now = Instant::now();
        app.chrome.welcome();
        let read = frame(&mut screen, &mut app, now, width, "stage");
        // A rebuild between RedrawRequested and draw used to render every
        // enabled button with the disabled palette. Check the actual fill.
        let bottom = 4 * (width * (height - 100)) as usize;
        assert!(mint(&read[bottom..]) < 400, "empty draft");
        app.handle(Input::Compose("I’m here.".into()))?;
        let ready = frame(&mut screen, &mut app, now, width, "ready");
        assert!(mint(&ready[bottom..]) > 400, "enabled Send should be mint");
        app.handle(Input::Compose(String::new()))?;
        let rest = frame(
            &mut screen,
            &mut app,
            now + Duration::from_secs(6),
            width,
            "rest",
        );
        assert_eq!(mint(&rest[bottom..]), 0);
        assert_eq!(app.chrome.top(), 1.);
        assert_eq!(app.chrome.bottom(), 1.);
        // Ignore the alternative arrows at the left/right edges.
        let stride = 4 * width as usize;
        assert!(
            read.chunks_exact(stride)
                .zip(rest.chunks_exact(stride))
                .skip(160)
                .take(height as usize - 320)
                .all(|(a, b)| a[256..stride - 256] == b[256..stride - 256]),
            "revealing controls moved text"
        );
        app.chrome.welcome();
        app.handle(Input::Compose("Before I forget…".into()))?;
        app.handle(Input::Page(-1))?;
        assert_eq!(app.shown(), Some(first));
        let now = now + Duration::from_secs(6);
        // The first frame still contains the outgoing reply. Judge the
        // preview against the text after the pair transition finishes.
        screen.frame(&mut app, now, "changing-pairs");
        let earlier = frame(
            &mut screen,
            &mut app,
            now + Duration::from_millis(420),
            width,
            "earlier",
        );
        let mid = 160 * stride..(height as usize - 160) * stride;
        assert!(
            earlier[mid.clone()]
                .chunks_exact(stride)
                .zip(read[mid].chunks_exact(stride))
                .any(|(a, b)| a[256..stride - 256] != b[256..stride - 256])
        );
        app.handle(Input::Quick(quick::Control::Toggle))?;
        frame(
            &mut screen,
            &mut app,
            now + Duration::from_millis(600),
            width,
            "quick",
        );
        app.handle(Input::Section(Page::Voice))?;
        app.handle(Input::CaptionSize(56))?;
        app.handle(Input::ReturnToStage)?;
        assert_eq!(app.shown(), Some(first));
        assert_eq!(app.composed(), "Before I forget…");
        assert_eq!(app.active.card.user, "Can we slow down a little?");
        app.handle(Input::Page(1))?;
        assert_eq!(app.shown(), Some(last));
        app.handle(Input::Replay)?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.has_cue() {
            assert!(Instant::now() < deadline, "missing cue");
            std::thread::sleep(Duration::from_millis(10));
            app.tick();
        }
        app.handle(Input::Pause)?;
        assert!(app.state.paused);
        frame(
            &mut screen,
            &mut app,
            now + Duration::from_secs(1),
            width,
            "paused",
        );
        app.handle(Input::Pause)?;
        app.handle(Input::Skip)?;
        assert!(!app.running());
        frame(
            &mut screen,
            &mut app,
            now + Duration::from_secs(2),
            width,
            "after",
        );
    }
    Ok(())
}

use iced_wgpu::core::{
    Event, Point,
    keyboard::{self, Key, Modifiers, key::Code},
    mouse,
};
fn pointer(x: f32, y: f32) -> Event {
    Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(x, y),
    })
}
pub(super) fn click(screen: &mut Display, app: &mut Scratch, x: f32, y: f32) {
    for event in [
        pointer(x, y),
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ] {
        screen.input(app, event);
    }
}
fn key(text: &'static str, code: Code, modifiers: Modifiers) -> Event {
    let character = Key::Character(text.into());
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: character.clone(),
        modified_key: character,
        physical_key: keyboard::key::Physical::Code(code),
        location: keyboard::Location::Standard,
        modifiers,
        text: Some(text.into()),
        repeat: false,
    })
}

#[test]
#[ignore = "isolated native pointer and keyboard navigation"]
fn conversation_menu_clicks_and_search_keep_the_draft() -> Result<()> {
    let mut screen = Display::new(820, 560);
    let mut app = Scratch::new()?;
    let original = app.active.call;
    let (first, last) = conversation(&mut app)?;
    // Start with all controls out of sight. Ordinary typing opens the
    // composer and keeps the very first character. No click needed.
    let at = Instant::now() + Duration::from_secs(5);
    screen.frame(&mut app, at, "idle");
    assert_eq!(app.chrome.bottom(), 1.);
    for (letter, code) in [("i", Code::KeyI), ("s", Code::KeyS)] {
        screen.input(&mut app, key(letter, code, Modifiers::empty()));
    }
    assert_eq!(app.composed(), "is");
    let later = at + Duration::from_secs(8);
    screen.frame(&mut app, later, "writing");
    assert_eq!(app.chrome.bottom(), 0.);
    assert_eq!(app.chrome.top(), 1.);
    let scroll = |x, y| {
        Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x, y },
        })
    };
    screen.input(&mut app, pointer(390., 270.));
    screen.input(&mut app, scroll(0., 1.));
    assert_eq!(app.shown(), Some(first));
    assert_eq!(app.active.card.user, "Can we slow down a little?");
    screen.input(&mut app, scroll(0., -1.));
    assert_eq!(app.shown(), Some(last));
    screen.input(&mut app, scroll(-1., 0.12));
    assert_ne!(app.shown(), Some(last));
    assert_eq!(app.active.index, 1);
    screen.input(&mut app, scroll(1., -0.1));
    assert_eq!(app.shown(), Some(last));
    screen.input(&mut app, pointer(12., 12.));
    screen.frame(&mut app, later + Duration::from_millis(350), "menu-hover");
    assert_eq!(app.chrome.top(), 0.);
    click(&mut screen, &mut app, 37., 38.);
    assert_eq!(app.workspace_page(), Some(Page::Files));
    click(&mut screen, &mut app, 633., 74.);
    assert!(!app.editing());
    assert_ne!(app.active.call, original);
    assert!(app.composed().is_empty());
    let created = app.active.call;
    click(&mut screen, &mut app, 36., 38.);
    assert_eq!(app.workspace_page(), Some(Page::Files));
    click(&mut screen, &mut app, 315., 118.);
    screen.input(
        &mut app,
        Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::CTRL)),
    );
    screen.input(&mut app, key("a", Code::KeyA, Modifiers::CTRL));
    screen.input(
        &mut app,
        Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::empty())),
    );
    screen.input(&mut app, key("N", Code::KeyN, Modifiers::empty()));
    screen.input(&mut app, key("2", Code::Digit2, Modifiers::empty()));
    click(&mut screen, &mut app, 587., 118.);
    assert_eq!(app.active.title, "N2");
    assert_eq!(app.db.run(move |h| Ok(h.db.locate(created)?.name))?, "N2");
    screen.input(&mut app, pointer(16., 549.));
    frame(&mut screen, &mut app, later, 820, "library");
    click(&mut screen, &mut app, 396., 298.);
    assert!(!app.editing());
    assert_eq!(app.active.call, original);
    assert_eq!(app.composed(), "is");
    assert_eq!(app.shown(), Some(last));
    click(&mut screen, &mut app, 666., 37.);
    assert!(app.search_open());
    screen.input(&mut app, key("s", Code::KeyS, Modifiers::empty()));
    assert_eq!(app.search_term(), "s");
    assert_eq!(app.composed(), "is");
    screen.input(&mut app, pointer(540., 230.));
    frame(&mut screen, &mut app, later, 820, "search");
    app.escape();
    assert!(!app.search_open());
    app.escape();
    assert_eq!(app.workspace_page(), Some(Page::Files));
    app.escape();
    assert!(!app.editing());
    assert_eq!(app.composed(), "is");
    Ok(())
}

#[test]
#[ignore = "isolated native reply actions and dialogs"]
fn reply_actions_and_editors_are_scoped_to_the_selected_pair() -> Result<()> {
    let mut screen = Display::new(820, 560);
    let mut app = Scratch::new()?;
    let (first, last) = conversation(&mut app)?;
    app.handle(Input::Page(-1))?;
    app.handle(Input::Compose("Keep this draft".into()))?;
    let at = Instant::now();
    screen.frame(&mut app, at, "reply-tools");
    click(&mut screen, &mut app, 394., 36.);
    assert!(app.active.card.hidden);
    assert!(app.db.run(move |h| Ok(h.db.message(first)?.hidden))?);
    assert!(!app.db.run(move |h| Ok(h.db.message(last)?.hidden))?);
    click(&mut screen, &mut app, 394., 36.);
    assert!(!app.active.card.hidden);
    click(&mut screen, &mut app, 429., 36.);
    assert!(app.files.modal());
    frame(&mut screen, &mut app, at, 820, "delete");
    app.handle(Input::Files(files::Action::Cancel))?;
    assert!(!app.editing());
    assert_eq!(app.shown(), Some(first));
    click(&mut screen, &mut app, 356., 36.);
    assert!(app.active.review.is_some());
    frame(&mut screen, &mut app, at, 820, "edit");
    app.escape();
    assert!(!app.editing());
    click(&mut screen, &mut app, 230., 444.);
    assert!(app.active.review.is_some());
    frame(&mut screen, &mut app, at, 820, "user");
    app.escape();
    app.handle(Input::Review(review::Action::Open(Target::Entry)))?;
    frame(&mut screen, &mut app, at, 820, "sidequest");
    app.escape();
    open_map(&mut app)?;
    frame(&mut screen, &mut app, at, 820, "branches");
    app.escape();
    assert_eq!(app.composed(), "Keep this draft");
    assert_eq!(app.shown(), Some(first));
    app.handle(Input::ToggleHidden(last))?;
    app.handle(Input::DeleteReply(last))?;
    assert!(!app.active.card.hidden && !app.editing());
    Ok(())
}

#[test]
fn leaving_dictation_controls_always_stops_recording() -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread().build()?;
    let mut app = Scratch::new()?;
    let (_, last) = conversation(&mut app)?;
    for action in [
        Input::Inspect,
        Input::DeleteReply(last),
        Input::Section(Page::Voice),
        Input::Section(Page::Files),
    ] {
        let (session, stopped) = crate::dictation::Session::simulated(&rt);
        app.mic = Some(session);
        app.handle(action)?;
        assert!(app.editing() && app.mic.is_none());
        assert!(stopped.load(std::sync::atomic::Ordering::Acquire));
        app.escape();
        assert!(!app.editing());
    }
    Ok(())
}

fn named_key(n: keyboard::key::Named, code: Code) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Named(n),
        modified_key: Key::Named(n),
        physical_key: keyboard::key::Physical::Code(code),
        location: keyboard::Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat: false,
    })
}

#[test]
#[ignore = "offscreen arrow, swipe and scrolling ownership"]
fn navigation_respects_the_focused_control() -> Result<()> {
    use keyboard::key::Named;
    let mut screen = Display::new(820, 560);
    let mut app = Scratch::new()?;
    let (first, last) = conversation(&mut app)?;
    let now = Instant::now();
    screen.frame(&mut app, now, "nav");
    click(&mut screen, &mut app, 180., 478.);
    assert!(app.chrome.focus_composer);
    let at = now + Duration::from_secs(5);
    screen.frame(&mut app, at, "nav-rest");
    assert_eq!(app.chrome.bottom(), 1.);
    screen.input(&mut app, named_key(Named::ArrowUp, Code::ArrowUp));
    assert_eq!(app.shown(), Some(first));
    screen.input(&mut app, named_key(Named::ArrowDown, Code::ArrowDown));
    assert_eq!(app.shown(), Some(last));
    screen.input(&mut app, key("x", Code::KeyX, Modifiers::empty()));
    screen.input(&mut app, named_key(Named::ArrowUp, Code::ArrowUp));
    screen.input(&mut app, named_key(Named::ArrowLeft, Code::ArrowLeft));
    assert_eq!(app.composed(), "x");
    assert_eq!(app.shown(), Some(last), "the caret owns these keys");
    screen.input(&mut app, key("f", Code::KeyF, Modifiers::CTRL));
    assert!(app.search_open());
    screen.input(&mut app, key("g", Code::KeyG, Modifiers::empty()));
    assert_eq!(app.active.query, "g");
    screen.input(&mut app, named_key(Named::ArrowUp, Code::ArrowUp));
    assert_eq!(app.shown(), Some(last));
    assert_eq!(app.db.selected(app.active.call)?, Some(last));
    app.escape();
    app.handle(Input::Quick(quick::Control::Toggle))?;
    click(&mut screen, &mut app, 135., 388.);
    screen.input(&mut app, key("2", Code::Digit2, Modifiers::empty()));
    assert_eq!(app.quick.count, "2");
    screen.input(&mut app, named_key(Named::ArrowUp, Code::ArrowUp));
    assert_eq!(app.shown(), Some(last));
    assert_eq!(app.db.selected(app.active.call)?, Some(last));
    screen.input(&mut app, pointer(166., 335.));
    for (x, y) in [(0., 1.), (-1., 0.), (1., 0.), (0., -1.)] {
        screen.input(
            &mut app,
            Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x, y },
            }),
        );
        assert_eq!(
            app.shown(),
            Some(last),
            "wheel passed through Quick settings"
        );
    }
    app.escape();
    for event in [
        pointer(455., 263.),
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        pointer(370., 265.),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ] {
        screen.input(&mut app, event);
    }
    assert_ne!(app.shown(), Some(last));
    assert_eq!(app.active.index, 1);
    assert_eq!(app.composed(), "x");
    Ok(())
}

#[test]
#[ignore = "offscreen transport, synthesized captions, no audio device"]
fn playback_buttons_follow_the_playing_reply() -> Result<()> {
    let mut screen = Display::new(820, 560);
    let mut app = Scratch::new()?;
    let (first, last) = conversation(&mut app)?;
    let now = Instant::now();
    screen.frame(&mut app, now, "listen");
    click(&mut screen, &mut app, 502., 38.);
    let deadline = now + Duration::from_secs(6);
    loop {
        app.tick();
        if app.state.passage_position().is_some_and(|p| p > 0.07) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no progress on replay, {}",
            app.active.status
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.state.presenting(), Some(last));
    click(&mut screen, &mut app, 306., 38.);
    assert!(app.state.paused);
    let position = app.state.passage_position().unwrap();
    // Advancing UI time must never move a suspended speech clock.
    let later = Instant::now() + Duration::from_secs(5);
    screen.input(&mut app, pointer(593., 271.));
    frame(&mut screen, &mut app, later, 820, "caption-only");
    assert_eq!(app.chrome.top(), 1.);
    app.tick();
    assert_eq!(app.state.passage_position(), Some(position));
    screen.input(&mut app, pointer(315., 36.));
    let at = later + Duration::from_millis(500);
    let expanded = frame(&mut screen, &mut app, at, 820, "transport");
    assert!(mint(&expanded[..820 * 4 * 2]) > 30, "missing passage bar");
    app.handle(Input::Page(-1))?;
    assert_eq!(app.shown(), Some(first));
    assert_eq!(app.state.presenting(), Some(last));
    app.handle(Input::Replay)?;
    assert!(app.state.waiting.contains(&first));
    frame(&mut screen, &mut app, at, 820, "queued-replay");
    app.handle(Input::Replay)?;
    assert!(!app.state.waiting.contains(&first));
    app.handle(Input::Page(1))?;
    click(&mut screen, &mut app, 306., 38.);
    assert!(!app.state.paused);
    click(&mut screen, &mut app, 492., 38.);
    assert!(!app.running());
    assert!(app.state.passage_position().is_none());
    assert!(app.state.activity.is_empty());
    Ok(())
}

#[test]
#[ignore = "offscreen controls, isolated conversation, no provider requests"]
fn drawers_keep_reply_and_prompt_draft_with_native_model_picker() -> Result<()> {
    let mut screen = Display::new(820, 560);
    let mut app = Scratch::new()?;
    let (_, last) = conversation(&mut app)?;
    app.handle(Input::Compose("Pick this up later".into()))?;
    app.chrome.welcome();
    screen.frame(&mut app, Instant::now(), "open-prompts");
    click(&mut screen, &mut app, 742., 37.);
    assert_eq!(app.workspace_page(), Some(Page::Setup(Tab::Stack)));
    let original = app.active.doc();
    click(&mut screen, &mut app, 385., 136.);
    assert!(!app.active.doc().blocks[0].enabled);
    click(&mut screen, &mut app, 699., 136.);
    assert_eq!(app.active.doc().blocks[0].id, original.blocks[1].id);
    assert!(app.active.doc().blocks[0].enabled);
    click(&mut screen, &mut app, 451., 187.);
    assert_eq!(app.workspace_page(), Some(Page::Setup(Tab::Prompts)));
    assert_eq!(app.active.draft.selected(), original.blocks[0].id);
    let edited = app.active.doc();
    click(&mut screen, &mut app, 778., 105.);
    assert_eq!(app.workspace_page(), Some(Page::Setup(Tab::Model)));
    click(&mut screen, &mut app, 415., 187.);
    click(&mut screen, &mut app, 658., 222.);
    frame(&mut screen, &mut app, Instant::now(), 820, "picker");
    click(&mut screen, &mut app, 447., 266.);
    assert!(app.connections.list.is_empty());
    assert_eq!(app.active.plan.route.provider, "script");
    frame(&mut screen, &mut app, Instant::now(), 820, "picked");
    // Verify the actual pointer selection, including its saved wire ID.
    // Saving never authorizes a local-only preset to leave this machine.
    app.connection(connections::Control::Key(sound::Field(
        crate::secrets::Secret::new("fixture-only".into()),
    )))?;
    app.connection(connections::Control::Save)?;
    let saved = &app.connections.list[0].route;
    assert_eq!(saved.provider, "claude");
    assert_eq!(saved.model, "claude-fable-5-1");
    assert_eq!(app.active.plan.route.provider, "script");
    click(&mut screen, &mut app, 121., 285.);
    assert!(!app.editing());
    assert_eq!(app.shown(), Some(last));
    assert_eq!(app.composed(), "Pick this up later");
    assert_eq!(app.active.doc(), edited);
    click(&mut screen, &mut app, 742., 37.);
    assert_eq!(app.workspace_page(), Some(Page::Setup(Tab::Stack)));
    assert_eq!(app.active.doc(), edited);
    app.handle(Input::Undo)?;
    app.handle(Input::Undo)?;
    assert_eq!(app.active.doc(), original);
    Ok(())
}

#[test]
#[ignore = "offscreen first-run picker and disposable credentials"]
fn first_provider_from_a_blank_conversation() -> Result<()> {
    let mut screen = Display::new(820, 560);
    let mut app = Scratch::new()?;
    // Real first-conversation defaults, still using scratch storage and
    // its in-memory vault. Never begin inference or contact the provider.
    app.active = CallView::new(&app.db, false, None)?;
    app.load_call()?;
    let original = app.active.plan.clone();
    let call = app.active.call;
    assert_eq!(original.route.provider, "unconfigured");
    frame(&mut screen, &mut app, Instant::now(), 820, "first");
    // The blank center is presentation only. The normal model selector
    // stays reachable below the composer even after the idle timeout.
    click(&mut screen, &mut app, 345., 337.);
    assert!(!app.editing());
    let later = Instant::now() + Duration::from_secs(6);
    let idle = screen.frame(&mut app, later, "first-idle");
    assert_eq!(app.chrome.bottom(), 0.);
    screen.input(&mut app, pointer(104., 531.));
    let hover = frame(&mut screen, &mut app, later, 820, "first-hover");
    // Hover may light up the selector, but must leave the entire
    // composer untouched, including the first words and the paperclip.
    let composer = 4 * 820 * 450..4 * 820 * 508;
    assert!(idle[composer.clone()] == hover[composer]);
    click(&mut screen, &mut app, 104., 531.);
    assert_eq!(app.workspace_page(), Some(Page::Setup(Tab::Model)));
    app.handle(Input::ReturnToStage)?;
    app.handle(Input::Compose("I’m here.".into()))?;
    app.update(Input::Send);
    assert_eq!(app.workspace_page(), Some(Page::Setup(Tab::Model)));
    assert_eq!(app.composed(), "I’m here.");
    assert!(!app.running());
    frame(
        &mut screen,
        &mut app,
        Instant::now(),
        820,
        "first-providers",
    );
    click(&mut screen, &mut app, 396., 110.);
    click(&mut screen, &mut app, 544., 186.);
    click(&mut screen, &mut app, 452., 226.);
    frame(&mut screen, &mut app, Instant::now(), 820, "first-choice");
    click(&mut screen, &mut app, 459., 307.);
    screen.input(&mut app, key("x", Code::KeyX, Modifiers::empty()));
    assert_eq!(app.composed(), "I’m here.");
    click(&mut screen, &mut app, 643., 495.);
    frame(&mut screen, &mut app, Instant::now(), 820, "first-review");
    assert!(app.active.prompts.applied_local);
    assert!(app.connections.list.is_empty());
    click(&mut screen, &mut app, 449., 395.);
    frame(&mut screen, &mut app, Instant::now(), 820, "first-approved");
    assert!(!app.active.prompts.applied_local);
    assert_ne!(app.active.plan.revision, original.revision);
    assert_eq!(app.active.plan.route, original.route);
    assert!(app.connections.list.is_empty());
    click(&mut screen, &mut app, 655., 493.);
    frame(&mut screen, &mut app, Instant::now(), 820, "first-saved");
    assert_eq!(app.active.plan.route.provider, "openai");
    assert_eq!(app.active.plan.route.model, "gpt-6.3-astra");
    assert_eq!(app.connections.list.len(), 1);
    assert_eq!(app.active.call, call);
    assert!(!app.running());
    click(&mut screen, &mut app, 120., 234.);
    assert!(!app.editing());
    assert_eq!(app.composed(), "I’m here.");
    assert!(app.db.deck(call)?.is_empty());
    Ok(())
}
