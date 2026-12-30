//! Listening queue and independent ambient sources.
use super::*;
pub(super) fn context(decks: &[Deck; DECKS], o: &mut h_call::prompt::Observations, paused: bool) {
    describe(&decks[1], "listening", "queue", o, paused);
    let ambient = &decks[2..];
    let clock = format_time;
    let values = &mut o.values;
    if ambient.iter().any(|d| d.status(paused) == "playing") {
        o.tags.insert("audio-playing".into());
    }
    let mut tracks = vec![];
    for (index, deck) in ambient.iter().enumerate() {
        let i = index + 1;
        if let Some(item) = deck.list.current() {
            let vol = match deck.list.level {
                1000 => "full",
                750.. => "med",
                _ => "low",
            };
            let muted = if deck.list.muted { "muted" } else { vol };
            let looping = if deck.list.repeat == Repeat::Off {
                ""
            } else {
                " [looping]"
            };
            let remaining = deck
                .duration
                .map_or_else(|| "?".into(), |t| clock(t - deck.list.position_us));
            tracks.push(format!(
                "{i}. {}, {muted}, {}, {}/{remaining}{looping}",
                deck.status(paused),
                item.title(),
                clock(deck.list.position_us)
            ));
        }
    }
    for (key, value) in [
        ("audio.trackCount", tracks.len().to_string()),
        (
            "audio.tracks",
            if tracks.is_empty() {
                "none".into()
            } else {
                tracks.join("\n")
            },
        ),
    ] {
        values.insert(key.into(), value);
    }
}
pub(super) fn slot(args: &serde_json::Value) -> Result<usize> {
    match args["track"].as_str() {
        Some("listening") => Ok(1),
        Some("ambient_1") => Ok(2),
        Some("ambient_2") => Ok(3),
        _ => Err(Error::Invalid("Unknown audio track")),
    }
}
pub(super) fn controls(id: u64) -> crate::tools::Entry {
    use h_sdk::{Field, Kind as Type};
    let mut entry = actions::controls(Member::Audio, id);
    let fields = &mut entry.spec.fields;
    fields.insert(
        "track".into(),
        Field {
            description: "The listening player or one of two ambient tracks.".into(),
            required: true,
            kind: Type::Choice(
                ["listening", "ambient_1", "ambient_2"]
                    .map(String::from)
                    .into(),
            ),
        },
    );
    entry
}
