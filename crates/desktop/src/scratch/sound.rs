use super::*;
use crate::eleven::directory::{Choice, Directory, Lookup};
use crate::{eleven::Settings, secrets::Secret, voice::Mix};
use iced_wgpu::core::alignment::{Horizontal::Right, Vertical::Center};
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
    // Only the ElevenLabs form has an explicit save step. Never copy the key.
    applied: Settings,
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
            EditAliases(a) => {
                let edited = a.is_edit();
                panel.aliases.perform(a);
                if edited {
                    s.aliases = panel.aliases.text();
                }
            }
            Save => {
                s.aliases = panel.aliases.text();
                let cfg = s.clone();
                let key = panel.key.clone();
                self.db.run(move |e| e.set_voice(cfg, key))?;
                panel.applied.clone_from(s);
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
                panel.applied.enabled = false;
                panel.applied.dictation = false;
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
    fn pending(&self) -> bool {
        !self.key.is_empty() || self.config != self.applied
    }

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
            applied: config.clone(),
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
        use look::{button, heading, hint, section, text_input};

        let cfg = &self.config;
        let captions = section(
            column![
                row![
                    heading("Captions").width(Fill),
                    hint("Saved automatically in this profile")
                ]
                .align_y(Center),
                row![
                    text("Text size").width(124),
                    slider(22..=160, size, Input::CaptionSize),
                    readout(format!("{size} px"))
                ]
                .spacing(14)
                .align_y(Center),
                row![
                    checkbox(!state.caption_hidden)
                        .label("Show captions")
                        .on_toggle(|_| Sound(Subtitles)),
                    checkbox(reduced)
                        .label("Reduce motion")
                        .on_toggle(Input::Motion)
                ]
                .spacing(20)
                .wrap()
            ]
            .spacing(14),
        );

        let mut tuning = column![
            heading("Voice tuning"),
            level(
                7,
                "Stability",
                (cfg.stability * 100.).round() as i32,
                0,
                100,
                1
            )
        ]
        .spacing(14);
        if cfg.has_similarity() {
            tuning = tuning.push(level(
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
                .push(level(
                    9,
                    "Style",
                    (cfg.style * 100.).round() as i32,
                    0,
                    100,
                    1,
                ))
                .push(toggle("Speaker boost", cfg.boost, Boost));
        }
        let tuning =
            section(tuning.push(level(10, "Paragraph gap", cfg.break_ms as i32, 0, 2000, 50)))
                .id("tuning");
        let aliases = section(
            column![
                heading("Pronunciations"),
                hint("Enter one spelling=pronunciation per line. Captions keep the original spelling."),
                text_editor(&self.aliases)
                    .style(look::editor)
                    .placeholder("SQL=sequel")
                    .height(164)
                    .padding(12)
                    .on_action(|a| Sound(EditAliases(a)))
            ].spacing(10)
        ).id("pronunciations");
        let dictation = section(
            column![
                heading("Dictation   ·   ElevenLabs Scribe"),
                toggle("Allow Dictate to use the default microphone", cfg.dictation, Dictation),
                hint("Dictating sends audio and your hint to ElevenLabs and may use credits. Finish adds the transcript to your draft for review. Leaving the window cancels capture."),
                text("Spelling hint   ·   Optional"),
                text_input("Names or context, up to 128 characters", &cfg.hint)
                    .on_input(|s| Sound(Hint(s)))
            ].spacing(10)
        ).id("dictation");
        let shortcuts = section(
            column![
                heading("Stop shortcuts"),
                toggle("Enable across Windows until exit", self.shortcuts.is_some(), Shortcuts),
                hint("Ctrl+Shift+F8 stops the turn. Ctrl+Shift+F9 stops the plugin signal. Both work outside this window.")
            ].spacing(10)
        ).id("shortcuts");

        let pending = self.pending();
        let note = if state.checking_voice {
            "Playing a voice test"
        } else if !idle && pending {
            "Unsaved changes. Finish playback to save."
        } else if !idle {
            "Finish playback before saving or testing."
        } else if pending {
            "Unsaved changes to speech or dictation"
        } else if !state.voice_enabled {
            "Enable and save a voice to test it."
        } else if state.muted || self.mix.master == 0 || self.mix.gain == 0 {
            "Unmute and raise both levels to test."
        } else {
            "The test plays “Hello!” and may use credits."
        };
        let actions = row![
            button("Save ElevenLabs settings")
                .style(look::primary)
                .on_press_maybe(idle.then_some(Sound(Save))),
            button(if state.checking_voice {
                "Stop voice test"
            } else {
                "Test saved voice"
            })
            .on_press_maybe(if state.checking_voice {
                Some(Input::Skip)
            } else {
                (idle
                    && state.voice_enabled
                    && !pending
                    && !state.muted
                    && self.mix.master > 0
                    && self.mix.gain > 0)
                    .then_some(Sound(Test))
            }),
            hint(note)
                .width(Fill)
                .color(if pending { look::ACCENT } else { look::MUTED })
        ]
        .spacing(12)
        .align_y(Center);
        column![
            scrollable(
                column![
                    captions,
                    shortcuts,
                    self.speech(idle),
                    tuning,
                    aliases,
                    dictation,
                    self.playback(state)
                ]
                .spacing(14)
                .padding(iced_wgpu::core::Padding::new(0.).right(14).bottom(8))
            )
            .id("settings-panel")
            .height(Fill),
            actions
        ]
        .spacing(12)
        .height(Fill)
        .into()
    }

    fn speech(&self, idle: bool) -> Element<'_, Input, Theme, Renderer> {
        use Control::*;
        use Input::Sound;
        use look::{button, heading, hint, section, text_input};

        let cfg = &self.config;
        let directory = &self.directory;
        let connection = row![
            text("API key").width(76),
            text_input("Leave blank to keep your saved key", &self.key)
                .secure(true)
                .on_input(|v| Sound(Key(Field(Secret::new(v))))),
            button("Forget key")
                .style(look::danger)
                .on_press_maybe(idle.then_some(Sound(Forget)))
        ]
        .spacing(12)
        .align_y(Center);
        let choices = row![
            button(if self.looking_up() {
                "Cancel lookup"
            } else {
                "Load voices & models"
            })
            .on_press(Sound(Lookup)),
            hint("Use your key to fetch lists from ElevenLabs, or enter IDs below.").width(Fill)
        ]
        .spacing(12)
        .align_y(Center);
        let ids = row![
            column![
                text("Voice ID"),
                text_input("Enter a voice ID", &cfg.voice).on_input(|s| Sound(SetVoice(s))),
                (!directory.voices.is_empty()).then(|| pick_list(
                    directory.voices.as_slice(),
                    directory.voices.iter().find(|v| v.id == cfg.voice).cloned(),
                    |v: Choice| Sound(SetVoice(v.id))
                )
                .placeholder("Choose a saved voice")
                .width(Fill))
            ]
            .spacing(7)
            .width(Fill),
            column![
                text("Model ID"),
                text_input("Enter a model ID", &cfg.model).on_input(|s| Sound(SetModel(s))),
                (!directory.models.is_empty()).then(|| pick_list(
                    directory.models.as_slice(),
                    directory.models.iter().find(|v| v.id == cfg.model).cloned(),
                    |v: Choice| Sound(SetModel(v.id))
                )
                .placeholder("Choose a speech model")
                .width(Fill))
            ]
            .spacing(7)
            .width(Fill)
        ]
        .spacing(14);
        let cache = row![
            column![
                toggle("Cache speech and timing in this profile", cfg.cache, Cache),
                text(format!(
                    "{} clips   ·   {:.1} of 256 MiB",
                    self.usage.0,
                    self.usage.1 as f64 / 1_048_576.
                ))
                .size(13)
                .color(look::MUTED)
            ]
            .spacing(6)
            .width(Fill),
            button("Clear cache")
                .style(look::danger)
                .on_press_maybe(idle.then_some(Sound(Clear)))
        ]
        .spacing(10)
        .align_y(Center);
        section(
            column![
                row![
                    heading("Speech   ·   ElevenLabs").width(Fill),
                    hint("Save for this profile")
                ].align_y(Center),
                hint("Voice replay and autoplay can send dialogue to ElevenLabs and use paid credits. Muting keeps synthesis running."),
                row![
                    toggle("Enable voice", cfg.enabled, Enabled),
                    toggle("Autoplay replies", cfg.autoplay, Auto),
                    toggle("Stream speech", cfg.streaming, Streaming)
                ].spacing(20).wrap(),
                connection,
                choices,
                (!directory.note.is_empty()).then(|| hint(&directory.note).color(look::WARN)),
                ids,
                cache
            ].spacing(14)
        ).id("speech").into()
    }

    fn playback(&self, state: &Snapshot) -> Element<'_, Input, Theme, Renderer> {
        use Control::*;
        use Input::Sound;
        use look::{button, heading, hint, section};

        let mix = self.mix;
        let mut effects = row![].spacing(8);
        for preset in h_call::voice_fx::Preset::ALL {
            let item = button(preset.title());
            effects = effects.push(if preset == state.effect {
                item.style(look::selected)
            } else {
                item.on_press(Sound(Effect(preset)))
            });
        }
        section(
            column![
                row![
                    heading("Playback").width(Fill),
                    text(format!(
                        "{}Peak {:.1}%",
                        if state.voice_gap {
                            "Waiting for speech   ·   "
                        } else {
                            ""
                        },
                        state.voice_peak as f32 / 10.
                    ))
                    .size(13)
                    .color(look::MUTED)
                ]
                .align_y(Center),
                hint("Levels, speed and pitch save automatically in this profile."),
                checkbox(state.muted)
                    .label("Mute voice")
                    .on_toggle(|_| Sound(Mute)),
                level(0, "Voice level", mix.gain as i32, 0, 1000, 10),
                level(1, "Master level", mix.master as i32, 0, 1000, 10),
                level(2, "Speed", mix.tempo as i32, 500, 2000, 25),
                level(3, "Pitch", mix.pitch as i32, 700, 1400, 25),
                text("Voice effect   ·   This conversation"),
                effects.wrap(),
                text("Tone   ·   From the next utterance"),
                level(4, "Presence", mix.color.presence, -100, 100, 1),
                level(5, "Doubles", mix.color.doubles as i32, 0, 100, 1),
                level(6, "Room", mix.color.room as i32, 0, 100, 1)
            ]
            .spacing(14),
        )
        .id("playback")
        .into()
    }
}

fn toggle(
    label: &'static str,
    value: bool,
    action: fn(bool) -> Control,
) -> Element<'static, Input, Theme, Renderer> {
    checkbox(value)
        .label(label)
        .on_toggle(move |v| Input::Sound(action(v)))
        .into()
}

fn readout(value: String) -> Element<'static, Input, Theme, Renderer> {
    text(value)
        .width(74)
        .align_x(Right)
        .color(look::ACCENT)
        .into()
}

fn level(
    index: usize,
    label: &'static str,
    v: i32,
    min: i32,
    max: i32,
    step: i32,
) -> Element<'static, Input, Theme, Renderer> {
    let value = match index {
        0 | 1 => format!("{}%", v / 10),
        2 | 3 => format!("{:.2}×", v as f32 / 1000.),
        4 => format!("{v:+}"),
        10 => format!("{v} ms"),
        _ => format!("{v}%"),
    };
    row![
        text(label).width(124),
        slider(min..=max, v, move |n| Input::Sound(Control::Level(
            index, n
        )))
        .step(step),
        readout(value)
    ]
    .spacing(14)
    .align_y(Center)
    .into()
}

#[test]
fn voice_draft_survives_navigation_and_failed_save_while_playback_is_independent() -> Result<()> {
    use Control::*;
    let mut app = Scratch::new()?;
    app.sound(Open)?;
    app.sound(Level(2, 1250))?;
    assert_eq!(app.db.run(|h| Ok(h.sound().1.tempo))?, 1250);
    assert!(!app.sound.pending());

    app.sound(EditAliases(text_editor::Action::Edit(
        text_editor::Edit::Paste("SQL=sequel".to_owned().into()),
    )))?;
    assert!(app.sound.pending());
    app.sound(Open)?;
    app.sound(Open)?;
    app.sound(Enabled(true))?;
    assert!(app.sound(Save).is_err());
    assert!(app.sound.pending());
    assert!(app.db.run(|h| Ok(h.sound().0.aliases))?.is_empty());
    app.sound(Enabled(false))?;
    app.sound(Save)?;
    assert!(!app.sound.pending());
    assert_eq!(app.db.run(|h| Ok(h.sound().0.aliases))?, "SQL=sequel");
    app.sound(Key(Field(Secret::new("synthetic".into()))))?;
    assert!(app.sound.pending());
    app.sound(Forget)?;
    assert!(!app.sound.pending());
    Ok(())
}
