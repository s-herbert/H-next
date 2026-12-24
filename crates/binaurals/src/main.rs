//! This package can only request data changes to the host's stereo bus.
#![forbid(unsafe_code)]
use h_sdk::{Capability, Control, Field, Kind, Manifest, SDK, Signal, Stop, Tool};
use serde_json::{Value, json};

const PLAY: &str = "play_binaural";
const STOP: &str = "stop_binaural";
const PRESETS: [(&str, f64); 5] = [
    ("deep_theta", 5.),
    ("theta", 7.),
    ("alpha", 10.),
    ("delta", 2.),
    ("focus", 14.),
];
const CEILING: f64 = 0.03125;

fn field(description: &str, kind: Kind) -> Field {
    Field {
        description: description.into(),
        kind,
        required: false,
    }
}
fn manifest() -> Manifest {
    Manifest{
        format:1,sdk_min:SDK,sdk_max:SDK,
        id:"binaural".into(),version:env!("CARGO_PKG_VERSION").into(),label:"Binaurals".into(),
        summary:"Two continuous tones in separate channels. Use stereo headphones and listen at a comfortable level.".into(),
        capabilities:vec![Capability::StereoPair],
        tools:vec![
            Tool{
                name:PLAY.into(),description:"Start or smoothly retune two continuous tones. Provide a preset or a custom beat frequency.".into(),replayable:true,
                fields:[
                    ("preset".into(),field("deep_theta 5 Hz, theta 7 Hz, alpha 10 Hz, delta 2 Hz, focus 14 Hz. Overrides beatFreq.",Kind::Choice(PRESETS.map(|(name,_)|name.into()).into()))),
                    ("baseFreq".into(),field("Left channel, 80–250 Hz. Defaults to 130 for presets or 200 for custom tones.",Kind::Number{min:80.,max:250.})),
                    ("beatFreq".into(),field("Right minus left in Hz. Required without a preset.",Kind::Number{min:0.5,max:40.})),
                    ("volume".into(),field("Tone level. Defaults to low.",Kind::Choice(["full","med","low"].map(String::from).into()))),
                ].into(),
                any_of:vec!["preset".into(),"beatFreq".into()],
            },
            Tool{name:STOP.into(),description:"Fade out both binaural tones.".into(),replayable:false,fields:Default::default(),any_of:vec![]}
        ],
        controls: PRESETS.into_iter().map(|(name,beat)|Control{
            label:format!("{}  ·  {beat} Hz",name.replace('_'," ")),tool:PLAY.into(),args:json!({"preset":name})
        }).collect(),
        stop:Stop{tool:STOP.into(),fade_ms:400}
    }
}
fn apply(tool: &str, args: &Value) -> Option<Signal> {
    if tool != PLAY {
        return None;
    }
    let (default, beat) = if let Some(preset) = args["preset"].as_str() {
        (130., PRESETS.iter().find(|(name, _)| *name == preset)?.1)
    } else {
        (200., args["beatFreq"].as_f64()?)
    };
    let base = args["baseFreq"].as_f64().unwrap_or(default);
    let vol = args["volume"].as_str().unwrap_or("low");
    let level = match vol {
        "full" => 0.75,
        "med" => 0.55,
        "low" => 0.42,
        _ => return None,
    } * CEILING;
    let right = base + beat;
    Some(Signal {
        hz: [base, right],
        level,
        ramp_ms: 1500,
        status: format!("L {base:.1} Hz, R {right:.1} Hz, beat {beat:.1} Hz, {vol}"),
    })
}
fn main() -> std::io::Result<()> {
    h_sdk::serve(manifest(), apply)
}

#[test]
fn tools_controls_and_overrides_match_the_same_contract() {
    let doc = manifest();
    assert!(doc.valid() && doc.compatible());
    let play = doc.tool(PLAY).unwrap();
    for c in &doc.controls {
        let s = apply(&c.tool, &c.args).unwrap();
        assert!(s.valid());
        assert_eq!(s.level, 0.42 * CEILING);
        assert_eq!(s.hz[0], 130.);
    }
    assert_eq!(
        apply(PLAY, &json!({"preset":"theta"})).unwrap().hz,
        [130., 137.]
    );
    assert_eq!(
        apply(PLAY, &json!({"beatFreq":0.5})).unwrap().hz,
        [200., 200.5]
    );
    let x = json!({"preset":"focus","baseFreq":175,"beatFreq":1,"volume":"full"});
    assert!(play.accepts(&x));
    let s = apply(PLAY, &x).unwrap();
    assert_eq!(s.hz, [175., 189.]);
    assert_eq!(s.level, 0.75 * CEILING);
    for invalid in [
        json!({}),
        json!({"baseFreq":130}),
        json!({"beatFreq":40.1}),
        json!({"beatFreq":0.1}),
        json!({"preset":"delta","baseFreq":45}),
        json!({"preset":"unknown"}),
    ] {
        assert!(!play.accepts(&invalid));
    }
    assert!(apply(STOP, &json!({})).is_none());
}
