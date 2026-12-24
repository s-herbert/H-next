use super::*;
use crate::eleven::directory::{Choice, Directory, Lookup};
use crate::{eleven::Settings, secrets::Secret, voice::Mix};
use iced_widget::column;
use iced_widget::{checkbox, pick_list, slider};

#[derive(Clone)]
pub struct Field(pub(crate) Secret);
impl std::fmt::Debug for Field {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<secret>")
    }
}

#[derive(Debug, Clone)]
pub enum Control {
    Open,
    Key(Field),
    SetVoice(String),
    Lookup,
    Test,
    SetModel(String),
    Enabled(bool),
    Dictation(bool),
    Hint(String),
    Auto(bool),
    Streaming(bool),
    Cache(bool),
    Boost(bool),
    Level(usize, i32),
    EditAliases(text_editor::Action),
    Save,
    Forget,
    Clear,
    Mute,
    Subtitles,
    Effect(h_call::voice_fx::Preset),
    StopVoice,
    Shortcuts(bool),
}
#[derive(Default)]
pub struct Panel {
    pub open: bool,
    usage: (u64, u64),
    shortcuts: Option<crate::host::Hotkeys>,
    pub config: Settings,
    pub mix: Mix,
    key: Secret,
    lookup: Option<crate::eleven::directory::Lookup>,
    pub(super) directory: Directory,
    pub aliases: text_editor::Content<Renderer>,
}
impl Scratch {
    pub(super) fn sound(&mut self, control: Control) -> Result<()> {
        use Control::*;
        let panel = &mut self.sound;
        let s = &mut panel.config;
        match control {
            Open => {
                panel.open = !panel.open;
                if panel.open {
                    panel.usage = self.db.run(|h| h.db.speech_usage())?;
                }
            }
            Key(v) => {
                panel.lookup = None;
                panel.directory = Directory::default();
                panel.key = v.0;
            }
            Lookup => {
                if panel.lookup.take().is_none() {
                    let key = panel.key.clone();
                    panel.directory = Directory::default();
                    panel.lookup = Some(self.db.run(move |h| h.voice_choices(key))?);
                }
            }
            Test => {
                if !panel.key.is_empty() {
                    return Err(Error::Invalid("Apply the entered key first"));
                }
                let mut expected = s.clone();
                expected.aliases = panel.aliases.text();
                self.db.run(move |h| h.check_voice(expected))?;
            }
            SetVoice(v) => s.voice = v.trim().into(),
            SetModel(v) => s.model = v.trim().into(),
            Enabled(v) => s.enabled = v,
            Dictation(v) => s.dictation = v,
            Hint(v) => s.hint = v,
            Auto(v) => s.autoplay = v,
            Streaming(v) => s.streaming = v,
            Boost(v) => s.boost = v,
            Cache(v) => s.cache = v,
            EditAliases(a) => panel.aliases.perform(a),
            Save => {
                s.aliases = panel.aliases.text();
                let cfg = s.clone();
                let key = panel.key.clone();
                self.db.run(move |e| e.set_voice(cfg, key))?;
                panel.key = Secret::default();
                self.load()?;
                self.active.status = "Voice settings applied".into();
            }
            Forget => {
                panel.lookup = None;
                panel.directory = Directory::default();
                self.db.run(|e| e.forget_voice())?;
                panel.key = Secret::default();
                s.enabled = false;
                s.dictation = false;
                self.load()?;
                self.active.status = "ElevenLabs disconnected".into();
            }
            Clear => {
                self.db.run(|e| e.db.clear_speech_cache())?;
                panel.usage = (0, 0);
                self.active.card.probe = None;
                self.active.card.cached = false;
                self.active.status = "Removed cached speech".into();
            }
            Level(index, value) => {
                let mix = &mut panel.mix;
                match index {
                    0 => mix.gain = value as u32,
                    1 => mix.master = value as u32,
                    2 => mix.tempo = value as u32,
                    3 => mix.pitch = value as u32,
                    4 => mix.color.presence = value,
                    5 => mix.color.doubles = value as u32,
                    6 => mix.color.room = value as u32,
                    7 => s.stability = value as f32 / 100.,
                    8 => s.similarity = value as f32 / 100.,
                    9 => s.style = value as f32 / 100.,
                    10 => s.break_ms = value as u32,
                    _ => return Err(Error::Invalid("Unknown voice control")),
                }
                let mix = *mix;
                if index <= 6 {
                    self.db.run(move |e| {
                        e.mix(mix);
                        e.db.prefer("mix", &mix)
                    })?;
                }
            }
            Effect(preset) => self.db.run(move |h| {
                h.effect(preset);
                Ok(())
            })?,
            Mute => {
                let self_muted = self.state.muted;
                self.db.run(move |e| {
                    e.mute();
                    e.db.prefer("muted", &!self_muted)
                })?
            }
            Subtitles => {
                let hidden = self.state.caption_hidden;
                self.db.run(move |e| {
                    e.captions();
                    e.db.prefer("caption_hidden", &!hidden)
                })?
            }
            Shortcuts(v) => {
                if v && panel.shortcuts.is_none() {
                    panel.shortcuts = Some(crate::host::Hotkeys::register(self.db.stops())?)
                } else if !v {
                    panel.shortcuts = None
                }
            }
            StopVoice => {
                if let Some((turn, _)) = self.state.active {
                    if self.state.replay.is_none() {
                        self.db.cut_voice(self.state.voice_epoch);
                    }
                    self.db.run(move |e| {
                        e.stop_tts(turn);
                        Ok(())
                    })?;
                }
            }
        }
        self.poll()
    }
}
impl Panel {
    pub(super) fn looking_up(&self) -> bool {
        self.lookup.is_some()
    }
    pub(super) fn poll(&mut self) {
        if let Some(list) = self.lookup.as_mut().and_then(Lookup::poll) {
            self.directory = list;
            self.lookup = None;
        }
    }
    pub(super) fn new(config: Settings, mix: Mix) -> Self {
        Self {
            aliases: text_editor::Content::with_text(&config.aliases),
            config,
            mix,
            ..Default::default()
        }
    }
    pub(super) fn view(
        &self,
        idle: bool,
        size: i32,
        reduced: bool,
        state: &Snapshot,
    ) -> Element<'_, Input, Theme, Renderer> {
        use Control::*;
        use Input::Sound;
        let cfg = &self.config;
        let mix = self.mix;
        let control = |index: usize, label: &'static str, v: i32, min: i32, max: i32, step: i32| {
            let value = match index {
                0 | 1 => format!("{}%", v / 10),
                2 | 3 => format!("{:.2}×", v as f32 / 1000.),
                10 => format!("{v} ms"),
                _ => v.to_string(),
            };
            row![
                text(label).width(142),
                slider(min..=max, v, move |n| Sound(Level(index, n))).step(step),
                text(value).width(80)
            ]
            .spacing(12)
        };
        let toggle = |label: &'static str, yes: bool, action: fn(bool) -> Control| {
            checkbox(yes)
                .label(label)
                .on_toggle(move |v| Sound(action(v)))
        };
        let mut tuning = column![control(
            7,
            "Stability",
            (cfg.stability * 100.).round() as i32,
            0,
            100,
            1
        )]
        .spacing(12);
        if cfg.has_similarity() {
            tuning = tuning.push(control(
                8,
                "Similarity",
                (cfg.similarity * 100.).round() as i32,
                0,
                100,
                1,
            ));
        }
        if cfg.has_style_and_boost() {
            tuning = tuning
                .push(control(
                    9,
                    "Style",
                    (cfg.style * 100.).round() as i32,
                    0,
                    100,
                    1,
                ))
                .push(toggle("Speaker boost", cfg.boost, Boost));
        }
        let mut effects = row![].spacing(6);
        for p in h_call::voice_fx::Preset::ALL {
            effects = effects.push(
                button(p.title()).on_press_maybe((p != state.effect).then_some(Sound(Effect(p)))),
            )
        }
        scrollable(column![
            text("Captions").size(24),
            row![text("Size").width(142),slider(22..=160,size,Input::CaptionSize), text(format!("{size} px")).width(80)].spacing(12),
            checkbox(reduced).label("Reduce motion").on_toggle(Input::Motion),
            toggle("Windows-wide stop shortcuts until exit",self.shortcuts.is_some(),Shortcuts),
            text("Ctrl+Shift+F8 stops the live turn. Ctrl+Shift+F9 cuts the plugin signal. These shortcuts also work outside the window.").size(14),
            container(text("Speech   /   ElevenLabs").size(24)).id("speech"),
            text("Enabling voice sends dialogue for synthesis on replay or autoplay and can use paid credits. Muting keeps synthesis running."),
            row![text_input("API key · leave blank to keep", &self.key).secure(true).on_input(|v|Sound(Key(Field(Secret::new(v))))),
                button("Forget key").on_press_maybe(idle.then_some(Sound(Forget)))].spacing(12),
            row![
                button(if self.lookup.is_some(){"Cancel listing"}else{"Load voices and models"}).on_press(Sound(Lookup)),
                pick_list(self.directory.voices.as_slice(),
                    self.directory.voices.iter().find(|v|v.id==cfg.voice).cloned(),
                    |v:Choice|Sound(SetVoice(v.id))).placeholder("Saved voices").width(Fill),
                pick_list(self.directory.models.as_slice(),
                    self.directory.models.iter().find(|v|v.id==cfg.model).cloned(),
                    |v:Choice|Sound(SetModel(v.id))).placeholder("Speech models").width(Fill)
            ].spacing(12),
            text(&self.directory.note).size(14),
            row![text_input("Voice ID",&cfg.voice).on_input(|v|Sound(SetVoice(v))),
                text_input("Model ID",&cfg.model).on_input(|v|Sound(SetModel(v)))].spacing(12),
            row![toggle("Enable voice",cfg.enabled,Enabled),toggle("Autoplay replies",cfg.autoplay,Auto),toggle("Stream each utterance",cfg.streaming,Streaming)].spacing(24),
            row![toggle("Keep speech and timing in this profile (256 MiB)",cfg.cache,Cache),
                text(format!("{} clips · {:.1} MiB",self.usage.0,self.usage.1 as f64 /1_048_576.)).size(14),
                button("Clear cache").on_press_maybe(idle.then_some(Sound(Clear)))].spacing(20),
            container(tuning).id("tuning"),
            control(10,"Paragraph gap",cfg.break_ms as i32,0,2000,50),
            container(text("Pronunciations   ·   One spelling=pronunciation per line")).id("pronunciations"),
            text_editor(&self.aliases).height(100).on_action(|a|Sound(EditAliases(a))),
            container(text("Dictation   /   ElevenLabs Scribe").size(21)).id("dictation"),
            toggle("Allow the Dictate button to start the default microphone",cfg.dictation,Dictation),
            text("While dictating, your microphone and optional hint go to ElevenLabs and may use credits. Finish puts text in your draft for review. Leaving the window cancels capture.").size(14),
            text_input("Optional context for names or spelling",&cfg.hint).on_input(|s|Sound(Hint(s))),
            row![button("Apply speech settings").on_press_maybe(idle.then_some(Sound(Save))),
                button(if state.checking_voice{"Stop voice test"}else{"Test saved voice"}).on_press_maybe(
                    if state.checking_voice {Some(Input::Skip)}else{(idle && state.voice_enabled).then_some(Sound(Test))}),
                text("Plays “Hello!” and may use credits.").size(14)
            ].spacing(12),
            container(text(format!("Playback   ·   {:.1}% peak{}",state.voice_peak as f32/10.,
              if state.voice_gap {"   ·   Waiting for speech"}else{""})).size(21)).id("playback"),
            control(0,"Voice level",mix.gain as i32,0,1000,10),
            control(1,"Master",mix.master as i32,0,1000,10),
            control(2,"Speed",mix.tempo as i32,500,2000,25),
            control(3,"Pitch",mix.pitch as i32,700,1400,25),
            text("Voice effect   ·   This call"),
            effects.wrap(),
            text("Color   ·   Takes effect on the next utterance"),
            control(4,"Presence",mix.color.presence,-100,100,1),
            control(5,"Doubles",mix.color.doubles as i32,0,100,1),
            control(6,"Room",mix.color.room as i32,0,100,1)
        ].spacing(14).padding(12)).id("settings-panel").height(Fill).into()
    }
}
