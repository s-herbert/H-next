//! Find a setting without reading a draft, an API key, or a connection.
//! The index only contains static UI terms. Opening a result navigates.
//! No setting is applied, network lookup started or shortcut registered.
use super::*;
use iced_widget::column;
use prompts::Tab;

#[derive(Clone, Debug)]
pub enum Control {
    Toggle,
    Filter(String),
    Step(isize),
    Open(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Setup(Tab),
    Voice,
    Plugins,
    Files,
    #[cfg(feature = "media")]
    Player,
}

// A section name also identifies a widget in a scrolling panel.
// Hidden conditional options send the user to their prerequisites.
struct Topic {
    page: Page,
    section: &'static str,
    title: &'static str,
    terms: &'static str,
}
const fn topic(
    page: Page,
    section: &'static str,
    title: &'static str,
    terms: &'static str,
) -> Topic {
    Topic {
        page,
        section,
        title,
        terms,
    }
}
use Page::*;
const TOPICS: &[Topic] = &[
    topic(
        Setup(Tab::Model),
        "saved",
        "Model   /   Saved models",
        "provider switch history remove edit defaults",
    ),
    topic(
        Setup(Tab::Model),
        "connection",
        "Model   /   Provider and API key",
        "connection auth api key local only hosted ollama openai chatgpt openrouter anthropic claude glm kimi deepseek gemini grok xai meta lm studio",
    ),
    topic(
        Setup(Tab::Model),
        "advanced",
        "Model   /   Advanced",
        "endpoint url custom compatibility openrouter routing websocket http protocol privacy",
    ),
    topic(
        Setup(Tab::Model),
        "generation",
        "Model   /   Generation and limits",
        "timeout seconds temperature top p seed max tokens reasoning thinking budget cache effort safety settings",
    ),
    topic(
        Setup(Tab::Model),
        "pricing",
        "Model   /   Token prices",
        "prompt cache read write rates pricing cost usage USD",
    ),
    topic(
        Setup(Tab::Stack),
        "",
        "Prompts   /   Order and enable prompts",
        "instruction stack add preset switch turn on off group history move reorder organize",
    ),
    topic(
        Setup(Tab::Prompts),
        "",
        "Prompts   /   Edit a prompt",
        "instruction text character history marker version revision undo redo",
    ),
    topic(
        Setup(Tab::Rules),
        "",
        "Rules   /   Tags, groups and triggers",
        "keyword scan depth sticky cooldown recursion lorebook XML wrapper conditions selected prompt",
    ),
    topic(
        Setup(Tab::Rules),
        "variants",
        "Rules   /   Model variants for an instruction",
        "provider binding local only exact match restrictions fallback",
    ),
    topic(
        Setup(Tab::Rules),
        "",
        "Rules   /   Select History to set its window",
        "history last messages omit ranges continue change direction steering",
    ),
    topic(
        Setup(Tab::Variables),
        "",
        "Variables   /   Conversation context",
        "attachment expiry tags speaker custom values override name participant",
    ),
    topic(
        Setup(Tab::Presets),
        "",
        "Presets   /   Switch or copy",
        "character update latest retire revision stack",
    ),
    topic(
        Setup(Tab::Presets),
        "shared",
        "Presets   /   Shared prompts",
        "pin link update all latest revision",
    ),
    topic(
        Setup(Tab::Tools),
        "",
        "Tools   /   Permissions and names",
        "actions grant block disable rename alias description arguments",
    ),
    topic(
        Setup(Tab::Preview),
        "",
        "Inspect   /   Preview the next send",
        "check variables compare applied retry assembled prompt",
    ),
    topic(
        Setup(Tab::TextRules),
        "",
        "Text rules   /   Replacements",
        "rewrite regex send display find replace regular expression",
    ),
    topic(
        Setup(Tab::Style),
        "",
        "Style   /   Reply and background colors",
        "appearance theme colours text messages gradient base accent pink blue stage backdrop bg",
    ),
    topic(
        Voice,
        "",
        "Voice   /   Caption size and motion",
        "reduce animation subtitles text shortcuts keyboard hotkeys windows stop",
    ),
    topic(
        Voice,
        "speech",
        "Voice   /   ElevenLabs and autoplay",
        "tts synthesis key api speech streaming model id voices cache enable",
    ),
    topic(
        Voice,
        "tuning",
        "Voice   /   Tuning and paragraph gap",
        "speech stability similarity style speaker boost break silence pause delay utterances",
    ),
    topic(
        Voice,
        "pronunciations",
        "Voice   /   Pronunciations",
        "speech spelling pronunciation alias dictionary",
    ),
    topic(
        Voice,
        "dictation",
        "Voice   /   Dictation",
        "elevenlabs scribe microphone transcribe recording context names",
    ),
    topic(
        Voice,
        "playback",
        "Voice   /   Playback and effects",
        "master level volume mix speed tempo pitch rate peak signal",
    ),
    topic(
        Plugins,
        "packages",
        "Plugins   /   Installed packages",
        "media library index collection binaurals install enable reload disable remove permissions stereo signal beats",
    ),
    topic(
        Plugins,
        "plugin-replay",
        "Plugins   /   Replay an action",
        "manual repeat recent tools binaurals history presets",
    ),
    topic(
        Files,
        "",
        "Conversations   /   Open or rename",
        "new load name find search history conversations titles",
    ),
    topic(
        Files,
        "files-backups",
        "Conversations   /   Backups and interchange",
        "restore import export JSONL SillyTavern delete conversations",
    ),
    #[cfg(feature = "media")]
    topic(
        Player,
        "",
        "Player   /   Local audio and video",
        "media playlists loop volume seek soundtrack sync offset",
    ),
];

pub(super) struct Search {
    results: Vec<usize>,
    query: String,
    selected: usize,
}
impl Default for Search {
    fn default() -> Self {
        Self {
            results: (0..TOPICS.len()).collect(),
            query: String::new(),
            selected: 0,
        }
    }
}
impl Search {
    #[cfg(feature = "media")]
    fn hide_player(&mut self) {
        self.results.retain(|&i| TOPICS[i].page != Player);
    }
    pub(super) fn announcement(&self) -> String {
        self.results.get(self.selected).map_or_else(
            || "No matching setting".to_owned(),
            |&i| {
                format!(
                    "{}   {} of {}",
                    TOPICS[i].title,
                    self.selected + 1,
                    self.results.len()
                )
            },
        )
    }
    fn filter(&mut self, mut input: String) {
        if input.len() > 256 {
            input.truncate(input.floor_char_boundary(256));
        }
        self.query = input;
        self.selected = 0;
        let query = self.query.to_lowercase();
        let tokens: Vec<_> = query.split_whitespace().collect();
        let mut hits = vec![];
        for (i, topic) in TOPICS.iter().enumerate() {
            let title = topic.title.to_lowercase();
            let terms = topic.terms.to_lowercase();
            if tokens
                .iter()
                .all(|&t| title.contains(t) || terms.contains(t))
            {
                let indirect = tokens.iter().filter(|&&t| !title.contains(t)).count();
                hits.push((indirect, i));
            }
        }
        hits.sort_unstable();
        self.results = hits.into_iter().map(|(_, i)| i).collect();
    }
    pub(super) fn view<'a>(&'a self, app: &'a Scratch) -> Element<'a, Input, Theme, Renderer> {
        let state = &app.state;
        use Control::*;
        use Input::Settings;
        use look::{button, text_input};
        let hits = &self.results;
        let mut search = text_input("Search", &self.query)
            .id("settings-search")
            .on_input(|s| Settings(Filter(s)))
            .size(20)
            .padding(12);
        let available = |i: usize| !matches!(TOPICS[i].page, Files) || !state.busy();
        if let Some(&i) = hits.get(self.selected)
            && available(i)
        {
            search = search.on_submit(Settings(Open(i)));
        }
        let mut results = column![].spacing(6);
        if hits.is_empty() {
            results = results.push(text("No matching settings"));
        }
        // Keep keyboard navigation visible even on a small window.
        let page = self.selected / 6;
        for (pos, &i) in hits.iter().enumerate().skip(page * 6).take(6) {
            let item = &TOPICS[i];
            let title = if available(i) {
                item.title
            } else {
                "Conversations   /   Available after the turn"
            };
            let mut pick = button(text(title).size(17))
                .width(Fill)
                .padding(10)
                .on_press_maybe(available(i).then_some(Settings(Open(i))));
            if self.selected == pos && available(i) {
                pick = pick.style(look::selected);
            }
            results = results.push(pick);
        }
        container(
            column![
                row![
                    text("Find settings")
                        .font(look::STRONG)
                        .size(23)
                        .width(Fill),
                    app.workspace_transport(),
                    button("Back   ·   Ctrl+K").on_press(Settings(Toggle)),
                ]
                .spacing(10),
                search,
                scrollable(results).height(Fill),
                state.storage_status().map(|message| text(message).size(15)),
                row![
                    text(format!("{} results", hits.len()))
                        .size(14)
                        .color(look::MUTED)
                        .width(Fill),
                    button("Previous").on_press_maybe((page > 0).then_some(Settings(Step(-6)))),
                    button("Next")
                        .on_press_maybe(((page + 1) * 6 < hits.len()).then_some(Settings(Step(6))))
                ]
                .spacing(8)
            ]
            .spacing(12)
            .height(Fill),
        )
        .padding(22)
        .into()
    }
}
impl Scratch {
    pub(crate) fn finding_setting(&self) -> bool {
        self.settings.is_some()
    }
    pub(crate) fn settings_section(input: &Input) -> Option<&'static str> {
        if let Input::Connection(control) = input {
            use connections::Control::*;
            return match control {
                Edit(_) | Choose(_) | Use | Apply(_) | AllowHosting(_) => Some("connection"),
                ReviewHosting(_) => Some("hosting"),
                _ => None,
            };
        }
        let Input::Settings(Control::Open(i)) = input else {
            return None;
        };
        Some(TOPICS.get(*i)?.section)
    }
    pub(super) fn settings(&mut self, action: Control) -> Result<()> {
        use Control::*;
        if matches!(action, Toggle) {
            if self.settings.take().is_some() {
                return Ok(());
            }
            // Preserve a pending confirmation, file job or microphone session.
            if self.files.modal()
                || self.active.review.is_some()
                || self.map.is_some()
                || self.mic.is_some()
            {
                return Ok(());
            }
            self.forget_find();
            self.settings = Some(Search::default());
            #[cfg(feature = "media")]
            if !self.state.media.enabled.players() {
                self.settings.as_mut().unwrap().hide_player();
            }
            return Ok(());
        }
        let Some(find) = self.settings.as_mut() else {
            return Ok(());
        };
        match action {
            Filter(s) => {
                find.filter(s);
                #[cfg(feature = "media")]
                if !self.state.media.enabled.players() {
                    find.hide_player();
                }
            }
            Step(delta) => {
                find.selected = find
                    .selected
                    .saturating_add_signed(delta)
                    .min(find.results.len().saturating_sub(1))
            }
            Open(i) if find.results.contains(&i) => {
                let result = &TOPICS[i];
                if matches!(result.page, Files) && self.state.busy() {
                    return Err(Error::Invalid("Finish the turn before opening Files"));
                }
                self.settings = None;
                self.open_page(result.page)?;
                if result.page == Page::Setup(Tab::Model) {
                    self.connections.reveal(result.section);
                }
                if result.section == "files-backups" {
                    self.files.show_management();
                }
            }
            _ => (),
        }
        Ok(())
    }
}

#[test]
fn only_matching_controls_open_and_the_query_stays_out_of_the_draft() -> Result<()> {
    use Control::*;
    use Input::Settings;
    let mut scratch = Scratch::new()?;
    scratch.handle(Input::Compose("private first draft".into()))?;
    scratch.handle(Settings(Toggle))?;
    scratch.handle(Settings(Filter("private first".into())))?;
    assert_eq!(
        scratch.settings.as_ref().unwrap().announcement(),
        "No matching setting"
    );
    scratch.handle(Settings(Open(0)))?;
    assert!(scratch.finding_setting());
    scratch.handle(Settings(Filter("TTS cache".into())))?;
    scratch.handle(Settings(Step(6)))?;
    let result = scratch.settings.as_ref().unwrap();
    assert!(result.announcement().contains("ElevenLabs"));
    let i = result.results[result.selected];
    scratch.handle(Settings(Open(i)))?;
    assert!(scratch.sound.open);
    assert!(!scratch.sound.config.enabled);
    scratch.handle(Settings(Toggle))?;
    scratch.handle(Settings(Filter("token PRICES".into())))?;
    let result = scratch.settings.as_ref().unwrap();
    let i = result.results[0];
    assert_eq!(TOPICS[i].section, "pricing");
    scratch.handle(Settings(Open(i)))?;
    assert!(scratch.active.setup);
    assert!(!scratch.sound.open);
    assert_eq!(scratch.active.prompts.tab, Tab::Model);
    scratch.handle(Settings(Toggle))?;
    scratch.handle(Settings(Filter("reorder prompts".into())))?;
    let i = scratch.settings.as_ref().unwrap().results[0];
    scratch.handle(Settings(Open(i)))?;
    assert_eq!(scratch.active.prompts.tab, Tab::Stack);
    scratch.handle(Settings(Toggle))?;
    scratch.handle(Settings(Filter("background".into())))?;
    let i = scratch.settings.as_ref().unwrap().results[0];
    scratch.handle(Settings(Open(i)))?;
    assert_eq!(scratch.workspace_page(), Some(Page::Setup(Tab::Style)));
    assert_eq!(scratch.composed(), "private first draft");
    assert!(!scratch.running());
    Ok(())
}
