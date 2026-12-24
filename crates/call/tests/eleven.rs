//! H's ElevenLabs contract after SDK decoding, offline and silent.
use h_call::speech::*;

#[test]
fn paragraph_latency_batch_and_tail() {
    let mut d = Detector::new(4, 8);
    assert!(d.feed("Take a breath.").is_empty());
    assert!(d.feed("\n\n").is_empty());
    let early = d.feed("Slowly.\n\n");
    assert_eq!(early[0].spoken, "Take a breath.\n\nSlowly.");
    assert!(
        d.feed("one two three four\n\nfive six seven eight\n\n")
            .is_empty()
    );
    let batch = d.feed("nine ten\n\n");
    assert_eq!(
        batch[0].spoken,
        "one two three four\n\nfive six seven eight"
    );
    assert_eq!(d.finish().unwrap().spoken, "nine ten");
}

#[test]
fn fenced_markup_across_chunks_and_preserved_source() {
    let mut d = Detector::default();
    let first = "**Breathe** in very slowly 🌊\n```\nexample";
    let second = "\n\nnot spoken\n```\n\nRest.";
    assert!(d.feed(first).is_empty());
    let out = d.feed(second);
    assert_eq!(out[0].spoken, "Breathe in very slowly 🌊");
    let joined = format!("{first}{second}");
    assert!(joined[out[0].raw.clone()].contains("not spoken"));
    let tail = d.finish().unwrap();
    assert_eq!(&joined[tail.raw], "Rest.");
    assert!(sanitize("```do not read").is_empty());
}

fn alignment(text: &str, from: usize) -> Alignment {
    let n = text.chars().count();
    Alignment {
        characters: text.chars().map(|c| c.to_string()).collect(),
        character_start_times_seconds: (from..from + n).map(|i| i as f64 / 100.).collect(),
        character_end_times_seconds: (from + 1..=from + n).map(|i| i as f64 / 100.).collect(),
    }
}
#[test]
fn incremental_alignment_silence_and_normalization() {
    let mut track = Stitch::default();
    let a = alignment("[calm] Hé", 0);
    assert!(
        track
            .packet(&[0], Some(&alignment("wrong", 0)), Some(&a))
            .unwrap()
            .is_empty()
    );
    assert!(track.cue(2500).is_none());
    let pcm = track
        .packet(&[128, 0, 64], Some(&alignment("llo ", 9)), None)
        .unwrap();
    assert_eq!(pcm, [-1., 0.5]);
    assert_eq!(track.cue(2500), Some("Héllo"));
    track.packet(&vec![0; 63996], None, None).unwrap();
    let gap = track.between(500).unwrap();
    assert_eq!(gap.len(), 16000);
    assert!(gap.iter().all(|f| *f == 0.));
    assert_eq!(track.frames(), 48000);
    assert_eq!(track.cue(40000), None);
    track
        .packet(&[0; 4096], None, Some(&alignment("息", 0)))
        .unwrap();
    track.seal().unwrap();
    assert_eq!(track.cue(48000), Some("息"));
    assert_eq!(track.text(), "Héllo 息");
    assert_eq!(track.packet(&[0, 0], None, None), Err(Problem::Closed));
}

#[test]
fn malformed_timing_does_not_discard_good_words_or_release_a_broken_sample() {
    let mut track = Stitch::default();
    let mut a = alignment("a x b", 0);
    a.character_end_times_seconds[2] = f64::NAN;
    track.packet(&[0; 4001], Some(&a), None).unwrap();
    assert_eq!(track.seal(), Err(Problem::IncompleteSample));
    track.packet(&[0], None, None).unwrap();
    track.seal().unwrap();
    assert_eq!(track.gaps(), 1);
    assert_eq!(track.cue(0), Some("a"));
    assert_eq!(track.cue(700), None);
    assert_eq!(track.cue(1300), Some("b"));
}
#[test]
fn continuity_is_per_request_and_model() {
    let mut history = Continuity::default();
    for id in ["a", "b", "c", "d"] {
        history.remember(Some(id.into()), id)
    }
    assert_eq!(
        history.previous("fixture"),
        Some((vec!["b", "c", "d"], "a b c d"))
    );
    assert!(history.previous("eleven_v3").is_none());
}

#[test]
fn paragraph_boundaries_do_not_depend_on_transport_packetization() {
    let raw = "Héllo my friend 🌊.\r\n \t\r\nA shorter line.\n\n```rust\n\nprivate\n```\n\nAnother four words here.\n\nOne more long line of words.\n\nEnd";
    let collect = |chunks: &[&str]| {
        let mut d = Detector::new(4, 8);
        let mut all: Vec<_> = chunks.iter().flat_map(|s| d.feed(s)).collect();
        all.extend(d.finish());
        all
    };
    let reference = collect(&[raw]);
    assert!(reference.len() >= 3);
    assert!(
        reference
            .iter()
            .all(|u| !u.spoken.contains("private") && !u.spoken.is_empty())
    );
    for (i, _) in raw.char_indices() {
        assert_eq!(collect(&[&raw[..i], &raw[i..]]), reference, "split at {i}");
    }
    let chars = raw
        .char_indices()
        .map(|(i, c)| &raw[i..i + c.len_utf8()])
        .collect::<Vec<_>>();
    assert_eq!(collect(&chars), reference);
    let mut d = Detector::default();
    assert!(d.feed("first four words here").is_empty());
    assert!(d.feed("\n").is_empty());
    assert_eq!(d.feed("  \r\n")[0].spoken, "first four words here");
}

#[test]
fn many_short_paragraphs_keep_the_last_eligible_group_and_raw_offsets() {
    let mut d = Detector::new(4, 60);
    let mut chunks = vec![];
    let mut original = String::new();
    for _ in 0..10_000 {
        original.push_str("Two words.\n\n");
        chunks.extend(d.feed("Two words.\n\n"));
    }
    chunks.extend(d.finish());
    assert_eq!(chunks[0].spoken.split_whitespace().count(), 4);
    assert_eq!(
        chunks
            .iter()
            .map(|u| u.spoken.split_whitespace().count())
            .sum::<usize>(),
        20_000
    );
    for u in chunks {
        assert_eq!(original[u.raw].trim_end(), u.spoken);
        assert!(u.spoken.split_whitespace().count() <= 60);
    }
}

#[test]
fn streaming_text_only_advances_past_eligible_glyphs() {
    let mut live = h_call::speech::LiveText::default();
    let raw = "    *one*\r\n \t two  ```math\nignore```three\n \n\n \u{2003}🌊  __four__";
    for i in raw.char_indices().map(|(i, _)| i).chain([raw.len()]) {
        live.update(&raw[..i], false);
        assert!("one\ntwo\nthree\n\n🌊 four".starts_with(live.text()));
    }
    assert_eq!(live.text(), "one\ntwo\nthree\n\n🌊 four");
    assert_eq!(live.text(), sanitize(raw));
    live.update("new _start_", true);
    assert_eq!(live.text(), "new start");
}
