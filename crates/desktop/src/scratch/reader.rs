//! Logical call text for assistive clients. Only the call's delivered
//! content may enter this projection. Neither partial provider data nor
//! connection forms, key fields, preedit or raw tool arguments are read.
use super::*;
use accesskit::{
    Action as Act, ActionRequest, Live, Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate,
};
use iced_wgpu::core::widget::Id as WidgetId;

const ROOT: NodeId = NodeId(1);
const USER: NodeId = NodeId(2);
const ANSWER: NodeId = NodeId(3);
const ANNOUNCE: NodeId = NodeId(4);
const INPUT: NodeId = NodeId(5);
const NOTICE: NodeId = NodeId(6);
const STOP: NodeId = NodeId(7);
const PAUSE: NodeId = NodeId(8);
const PROMPT: NodeId = NodeId(9);
const HOLD: NodeId = NodeId(10);
const SEARCH: NodeId = NodeId(11);
const STOP_VOICE: NodeId = NodeId(12);
const SKIP: NodeId = NodeId(13);
const FIND_REPLY: NodeId = NodeId(14);

#[derive(Default)]
struct Spoken {
    reply: Option<(Id, Id)>,
    live: bool,
    previous: String,
    until: usize,
    word: Option<usize>,
}

impl Spoken {
    fn observe(
        &mut self,
        reply: Option<(Id, Id)>,
        live: bool,
        visible: &str,
        cue: Option<&h_call::playback::Cue>,
    ) -> Option<String> {
        let word = cue.map(|c| c.at);
        if self.reply != reply || live && !self.live {
            *self = Self {
                reply,
                live,
                previous: visible.into(),
                word,
                ..Self::default()
            };
            return None;
        }
        if !self.live {
            return None;
        }
        // A switch, scrub or steer can shorten the text. Never expose an
        // undisplayed suffix or re-announce a superseded prefix.
        if !visible.starts_with(&self.previous) {
            self.previous = visible.to_owned();
            self.until = visible.len();
            self.live = live;
            self.word = word;
            return None;
        }
        let end = if !live {
            visible.len()
        } else if word != self.word
            && cue.is_some_and(|c| c.accent_from == 0)
            && self.previous != visible
        {
            self.previous.len()
        } else {
            self.until
        };
        let next = visible
            .get(self.until..end)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        self.until = end;
        visible.clone_into(&mut self.previous);
        self.word = word;
        self.live = live;
        next
    }
}

#[derive(Default)]
pub(crate) struct Reader {
    spoken: Spoken,
    last: Option<Vec<(NodeId, Node)>>,
    announcement: String,
    epoch: u64,
    pub active: bool,
}

fn label(value: &str) -> Node {
    let mut node = Node::new(Role::Label);
    node.set_value(value);
    node
}
fn control(name: &str) -> Node {
    let mut node = Node::new(Role::Button);
    node.set_label(name);
    node.add_action(Act::Click);
    node
}
impl Reader {
    pub fn start(&mut self) {
        *self = Self {
            active: true,
            ..Default::default()
        }
    }
    pub fn action(&self, app: &Scratch, request: &ActionRequest) -> Option<Input> {
        if !self.active || request.target_tree != TreeId::ROOT || request.action != Act::Click {
            return None;
        }
        match request.target_node {
            HOLD if app.state.busy() || app.state.dialogue_held => Some(Input::HoldDialogue),
            STOP if app.state.active.is_some() => Some(Input::Stop),
            SKIP if app.state.replay.is_some() || app.state.checking_voice => Some(Input::Skip),
            STOP_VOICE if app.can_stop_voice() => Some(Input::Sound(sound::Control::StopVoice)),
            PAUSE if app.state.busy() || app.state.paused || app.state.ongoing => {
                Some(Input::Pause)
            }
            _ => None,
        }
    }
    pub fn tree(&mut self, app: &Scratch, focus: Option<&WidgetId>) -> TreeUpdate {
        let view = &app.active;
        let pane = app.pane().1;
        let mut root = Node::new(Role::Window);
        root.set_label(format!("H-next   {}", view.title));
        let mut nodes = Vec::new();
        let mut focused = ROOT;
        if pane == Pane::Call {
            let reply = view.deck.get(view.index).map(|p| (view.call, p.assistant));
            let live = reply.is_some_and(|(_, id)| app.state.presenting() == Some(id));
            if self.spoken.reply != reply || live && !self.spoken.live {
                self.announcement.clear()
            }
            if let Some(line) =
                self.spoken
                    .observe(reply, live, app.displayed(), app.state.cue.as_ref())
            {
                self.announcement = line;
                self.epoch = self.epoch.wrapping_add(1)
            }
            if let Some(a) = &view.card.anchor {
                nodes.push((
                    USER,
                    label(&format!(
                        "{}   Sending after {}  {}",
                        view.card.user,
                        a.role.label(),
                        a.preview
                    )),
                ));
            } else {
                nodes.push((USER, label(&view.card.user)));
            }
            nodes.push((ANSWER, label(app.displayed())));
            let mut announce = Node::new(Role::Status);
            announce.set_live(Live::Polite);
            announce.set_live_atomic();
            if !self.announcement.is_empty() {
                let phrase = NodeId(100 + self.epoch);
                announce.push_child(phrase);
                nodes.push((phrase, label(&self.announcement)));
            }
            nodes.push((ANNOUNCE, announce));
            let mut field = Node::new(Role::MultilineTextInput);
            field.set_label("Message");
            field.set_value(view.composer.text());
            field.set_description("Control L to focus. Shift Enter for a new line.");
            nodes.push((INPUT, field));
            if focus == Some(&WidgetId::new("composer")) {
                focused = INPUT
            }
            if app.search_open() {
                let mut field = Node::new(Role::SearchInput);
                field.set_label("Find in this conversation");
                nodes.push((FIND_REPLY, field));
                if focus == Some(&WidgetId::new("call-search")) {
                    focused = FIND_REPLY;
                }
            }
        } else {
            self.spoken = Spoken::default();
            self.announcement.clear();
            if let Some(find) = &app.settings {
                let mut field = Node::new(Role::SearchInput);
                field.set_label("Find settings");
                field.set_description(
                    "Up and down select results. Enter opens. Control K goes back.",
                );
                nodes.push((SEARCH, field));
                if focus == Some(&WidgetId::new("settings-search")) {
                    focused = SEARCH;
                }
                let mut selected = Node::new(Role::Status);
                selected.set_live(Live::Polite);
                selected.set_value(find.announcement());
                nodes.push((ANNOUNCE, selected));
            }
            if pane == Pane::Prompts {
                let mut field = Node::new(Role::MultilineTextInput);
                field.set_label("Prompt editor");
                field.set_value(view.draft.text());
                nodes.push((PROMPT, field));
                if focus == Some(&WidgetId::new("prompt-editor")) {
                    focused = PROMPT
                }
            }
        }
        if app.state.ongoing || app.state.busy() || app.state.paused {
            nodes.push((
                PAUSE,
                control(if app.state.paused { "Resume" } else { "Pause" }),
            ))
        }
        if app.state.busy() || app.state.dialogue_held {
            nodes.push((
                HOLD,
                control(if app.state.dialogue_held {
                    "Resume reply"
                } else {
                    "Hold reply"
                }),
            ))
        }
        if app.state.replay.is_some() || app.state.checking_voice {
            nodes.push((
                SKIP,
                control(if app.state.checking_voice {
                    "End test"
                } else {
                    "Skip replay"
                }),
            ));
        } else if app.can_stop_voice() {
            nodes.push((STOP_VOICE, control("Stop voice and continue with captions")));
        }
        if app.state.active.is_some() {
            nodes.push((STOP, control("Stop turn")))
        }
        if let Some(status) = app.state.storage_status() {
            let mut notice = label(status);
            notice.set_live(Live::Polite);
            nodes.push((NOTICE, notice));
        } else if pane == Pane::Call {
            nodes.push((NOTICE, label(&view.status)))
        }
        root.set_children(
            nodes
                .iter()
                .map(|(id, _)| *id)
                .filter(|id| id.0 < 100)
                .collect::<Vec<_>>(),
        );
        nodes.insert(0, (ROOT, root));
        let initial = self.last.is_none();
        let mut changes = vec![];
        for (id, node) in &nodes {
            if self
                .last
                .as_ref()
                .is_none_or(|prev| !prev.iter().any(|(key, old)| id == key && node == old))
            {
                changes.push((*id, node.clone()))
            }
        }
        self.last = Some(nodes);
        TreeUpdate {
            nodes: changes,
            tree: initial.then(|| TreeInfo::new(ROOT)),
            tree_id: TreeId::ROOT,
            focus: focused,
        }
    }
}
#[test]
fn live_updates_never_repeat_the_caption_and_cuts_do_not_add_new_words() {
    let mut state = Spoken::default();
    let mut line = |i, accent, live, text: &str| {
        state.observe(
            Some((8, 4)),
            live,
            text,
            Some(&h_call::playback::Cue {
                at: i,
                accent_from: accent,
                ..Default::default()
            }),
        )
    };
    assert_eq!(line(0, 0, true, "One"), None);
    assert_eq!(line(4, 4, true, "One two."), None);
    assert_eq!(
        line(9, 0, true, "One two. Three").as_deref(),
        Some("One two.")
    );
    assert_eq!(line(9, 0, true, "One two. Three"), None);
    assert_eq!(
        line(9, 0, false, "One two. Three.").as_deref(),
        Some("Three.")
    );
    assert_eq!(line(9, 0, false, "One two. Three."), None);
    assert_eq!(line(0, 0, true, "One two."), None);
    assert_eq!(line(0, 0, false, "One"), None);
}
#[test]
fn updates_follow_logical_pair_order_and_ignore_hidden_setup() {
    let mut app = Scratch::new().unwrap();
    let mut reader = Reader::default();
    reader.start();
    app.active.card.user = "مرحبا".into();
    app.active.card.answer = "abc שלום 👋".into();
    app.active.composer = Draft::at_end("Keep this private in setup");
    let update = reader.tree(&app, Some(&WidgetId::new("composer")));
    assert_eq!(update.focus, INPUT);
    assert_eq!(update.nodes[0].1.children()[..2], [USER, ANSWER]);
    assert_eq!(update.nodes[2].1.value(), Some("abc שלום 👋"));
    assert!(reader.tree(&app, None).nodes.is_empty());
    app.update(Input::Setup);
    assert!(!format!("{:?}", reader.tree(&app, None)).contains("private in setup"));
}

#[test]
fn assistive_transport_targets_only_the_current_playback() {
    let mut app = Scratch::new().unwrap();
    let mut reader = Reader::default();
    reader.start();
    let click = |target_node| ActionRequest {
        action: Act::Click,
        target_tree: TreeId::ROOT,
        target_node,
        data: None,
    };
    app.state.active = Some((7, 8));
    app.state.speaking = true;
    let tree = reader.tree(&app, None);
    assert!(tree.nodes[0].1.children().contains(&STOP_VOICE));
    assert!(matches!(
        reader.action(&app, &click(STOP_VOICE)),
        Some(Input::Sound(sound::Control::StopVoice))
    ));
    app.state.replay = Some(1);
    let tree = reader.tree(&app, None);
    assert!(tree.nodes[0].1.children().contains(&SKIP));
    assert!(!tree.nodes[0].1.children().contains(&STOP_VOICE));
    assert!(reader.action(&app, &click(STOP_VOICE)).is_none());
    assert!(matches!(
        reader.action(&app, &click(SKIP)),
        Some(Input::Skip)
    ));
    assert!(matches!(
        reader.action(&app, &click(STOP)),
        Some(Input::Stop)
    ));
    app.toggle_search();
    assert_eq!(
        reader.tree(&app, Some(&WidgetId::new("call-search"))).focus,
        FIND_REPLY
    );
}
