use super::*;

fn order(tracks: &[usize], current: usize) -> Vec<usize> {
    let index = tracks.iter().position(|&i| i == current).unwrap();
    tracks[index + 1..]
        .iter()
        .chain(&tracks[..index])
        .rev()
        .chain(&tracks[index..=index])
        .copied()
        .collect()
}

#[test]
fn drops_match_the_visible_order_even_across_a_wrap() {
    for n in 2..10 {
        let tracks: Vec<_> = (0..n).collect();
        for current in 0..n {
            for from in (0..n).filter(|i| *i != current) {
                for target in (0..n).filter(|i| *i != from) {
                    let mut desired = order(&tracks, current);
                    desired.retain(|&i| i != from);
                    let slot = desired.iter().position(|&i| i == target).unwrap();
                    desired.insert(slot, from);
                    let mut moved = tracks.clone();
                    moved.remove(from);
                    moved.insert(drop_index(n, from, target), from);
                    assert_eq!(order(&moved, current), desired);
                }
            }
        }
    }
}

fn deck() -> Deck {
    Deck {
        labels: vec!["one".to_owned(), "two".to_owned(), "three".to_owned()].into(),
        position: 14_000_000,
        ..Deck::default()
    }
}

fn visible(deck: &Deck) -> Listening<'_> {
    Listening {
        deck,
        position: deck.position,
        remaining: false,
        pinned: true,
        hovering: false,
        rows: 2,
        offset: 0,
    }
}

fn bounds() -> Rectangle {
    Rectangle::new(Point::ORIGIN, Size::new(WIDTH, BUTTON + 4. * ROW))
}

fn button_position(slot: usize) -> Point {
    Point::new((slot as f32 + 0.5) * BUTTON, bounds().height - BUTTON / 2.)
}

fn press_at(view: &Listening<'_>, point: Point, start: Instant) -> Press {
    Press {
        hit: view.hit(bounds(), point).expect("interactive spot"),
        point,
        start,
        dragging: false,
    }
}

#[test]
fn taps_seek_but_holds_change_songs() {
    let deck = deck();
    let view = visible(&deck);
    let mut gestures = Gestures::default();
    gestures.sync(&view);
    let mut tap = |slot, duration| {
        let point = button_position(slot);
        let now = Instant::now();
        gestures.press = Some(press_at(&view, point, now));
        match view.release(&mut gestures, bounds(), point, now + duration) {
            Some(Input::Media(Control::Listening(_, 0, cmd))) => cmd,
            _ => panic!("expected a transport action"),
        }
    };
    assert!(matches!(tap(1, Duration::ZERO), Command::Seek(4_000_000)));
    assert!(matches!(
        tap(3, HOLD - Duration::from_millis(1)),
        Command::Seek(24_000_000)
    ));
    assert!(matches!(tap(1, HOLD), Command::Prev));
    assert!(matches!(tap(3, HOLD), Command::Next));
}

#[test]
fn double_clicks_require_the_same_song_and_clear_needs_confirmation() {
    let mut deck = deck();
    let now = Instant::now();
    let mut gestures = Gestures::default();
    let track = Point::new(28., bounds().height - BUTTON - 1.5 * ROW);
    let clear = button_position(0);
    let mut tap = |deck: &Deck, point, at| {
        let view = visible(deck);
        gestures.sync(&view);
        gestures.press = Some(press_at(&view, point, at));
        view.release(&mut gestures, bounds(), point, at)
    };
    assert!(tap(&deck, track, now).is_none());
    assert!(tap(&deck, track, now + DOUBLE).is_none());
    deck.index = 1;
    assert!(tap(&deck, track, now + DOUBLE).is_none());
    assert!(matches!(
        tap(&deck, track, now + DOUBLE),
        Some(Input::Media(Control::Listening(_, 1, Command::Choose(2))))
    ));
    assert!(tap(&deck, clear, now + DOUBLE).is_none());
    deck.labels = deck.labels.to_vec().into();
    assert!(tap(&deck, clear, now + DOUBLE).is_none());
    assert!(tap(&deck, clear, now + Duration::from_secs(3)).is_none());
    assert!(matches!(
        tap(&deck, clear, now + Duration::from_secs(4)),
        Some(Input::Media(Control::Listening(_, 1, Command::Clear)))
    ));
}

#[test]
fn removal_requires_a_deliberate_drag_from_the_same_open_queue() {
    let mut deck = deck();
    let mut state = Gestures::default();
    let row = Point::new(40., bounds().height - BUTTON - 1.5 * ROW);
    let start = Instant::now();
    let drag = |state: &mut Gestures, deck: &Deck| {
        let view = visible(deck);
        state.sync(&view);
        state.press = Some(Press {
            dragging: true,
            ..press_at(&view, row, start)
        });
    };
    let release = |state: &mut Gestures, deck: &Deck, point| {
        let view = visible(deck);
        state.sync(&view);
        view.release(state, bounds(), point, start)
    };
    let outside = Point::new(WIDTH + 25., row.y);
    for point in [Point::ORIGIN, Point::new(WIDTH + 23., row.y)] {
        drag(&mut state, &deck);
        assert!(release(&mut state, &deck, point).is_none());
    }
    drag(&mut state, &deck);
    state.sync(&Listening {
        pinned: false,
        ..visible(&deck)
    });
    assert!(release(&mut state, &deck, outside).is_none());
    drag(&mut state, &deck);
    deck.index = 1;
    assert!(release(&mut state, &deck, outside).is_none());
    drag(&mut state, &deck);
    assert!(matches!(
        release(&mut state, &deck, outside),
        Some(Input::Media(Control::Listening(_, 1, Command::Remove(2))))
    ));
}
