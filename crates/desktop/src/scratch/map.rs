//! Branch navigation is read-only until the user explicitly jumps. The
//! tree contains IDs and flags, and the inspector loads one message.
use super::query::Query;
use super::{Element, Fill, Host, Input, Renderer, Scratch, Theme, files};
use h_call::store::{Branches, Error, Id, Message, Result, Role};
use iced_wgpu::core::{
    Border, Clipboard, Color, Event, Layout, Length, Point, Rectangle, Shell, Size, Widget, layout,
    mouse,
    renderer::{self, Renderer as _},
    widget::Tree,
};
use iced_widget::{column, row, scrollable, text};
use std::sync::atomic::Ordering;

pub(super) enum View {
    Loading(Query<Map>),
    Ready(Box<Map>),
}
impl View {
    pub(super) fn loading(&self) -> bool {
        matches!(self, Self::Loading(..))
    }
    pub(super) fn view(&self) -> Element<'_, Input, Theme, Renderer> {
        match self {
            Self::Loading(..) => column![
                text("Preparing branches…"),
                super::look::button("Cancel").on_press(Input::Navigate(Action::Toggle))
            ]
            .spacing(12)
            .height(Fill)
            .into(),
            Self::Ready(m) => m.view(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Action {
    Toggle,
    Current,
    Hit,
    Parent,
    Child,
    Sibling(isize),
    Down(Point),
    Move(Point),
    Release,
    Zoom(f32),
    Fit,
    Jump,
    Remove,
}

#[derive(Clone, Copy)]
struct Location {
    x: f32,
    y: f32,
}
pub(super) struct Map {
    tree: Branches,
    pos: Vec<Location>,
    by_depth: Vec<usize>,
    hits: Vec<usize>,
    rank: Vec<usize>,
    selected: usize,
    message: Message,
    extent: Location,
    center: Location,
    zoom: f32,
    drag: Option<(Point, Point, Location)>,
    viewport: std::cell::Cell<Size>,
}

impl Map {
    fn new(tree: Branches, found: &[Id], message: Message) -> Result<Self> {
        let selected = tree
            .index(message.id)
            .ok_or(Error::Invalid("Choose a message in this conversation"))?;
        let hits = found
            .iter()
            .filter_map(|&id| tree.index(id))
            .collect::<Vec<_>>();
        let mut rank = vec![0; tree.nodes.len()];
        for (index, &node) in hits.iter().enumerate() {
            rank[node] = index + 1;
        }
        // Every child has a larger ID. Accumulate subtree widths in
        // reverse order, then allocate a non-overlapping strip per fork.
        let mut widths = vec![0usize; tree.nodes.len()];
        for (i, n) in tree.nodes.iter().enumerate().rev() {
            widths[i] = n.children.iter().map(|&c| widths[c]).sum::<usize>().max(1);
        }
        let mut starts = vec![0usize; tree.nodes.len()];
        let mut width = 0;
        for &i in &tree.roots {
            starts[i] = width;
            width += widths[i];
        }
        let mut pos = Vec::with_capacity(tree.nodes.len());
        let mut height = 0.;
        for (i, n) in tree.nodes.iter().enumerate() {
            let mut left = starts[i];
            for &c in &n.children {
                starts[c] = left;
                left += widths[c];
            }
            let y = n.depth as f32 * 43.;
            height = f32::max(height, y);
            pos.push(Location {
                x: (starts[i] as f32 + (widths[i] - 1) as f32 / 2.) * 68.,
                y,
            })
        }
        let mut by_depth = (0..pos.len()).collect::<Vec<_>>();
        by_depth.sort_unstable_by_key(|&i| tree.nodes[i].depth);
        Ok(Self {
            center: pos[selected],
            tree,
            pos,
            by_depth,
            hits,
            rank,
            selected,
            message,
            extent: Location {
                x: (width - 1) as f32 * 68.,
                y: height,
            },
            zoom: 1.,
            drag: None,
            viewport: std::cell::Cell::new(Size::new(368., 300.)),
        })
    }
    fn point(&self, i: usize) -> Point {
        let p = self.pos[i];
        Point::new(
            (p.x - self.center.x) * self.zoom,
            (p.y - self.center.y) * self.zoom,
        )
    }
    fn visible(&self, half: f32) -> &[usize] {
        let spread = half + 45. * self.zoom;
        let lo = self
            .by_depth
            .partition_point(|&i| self.point(i).y < -spread);
        let hi = self
            .by_depth
            .partition_point(|&i| self.point(i).y <= spread);
        &self.by_depth[lo..hi]
    }
    fn pick(&self, p: Point) -> Option<usize> {
        self.visible(p.y.abs() + 18.)
            .iter()
            .copied()
            .map(|i| (i, self.point(i).distance(p)))
            .filter(|(_, d)| *d <= 16.)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|v| v.0)
    }
    fn go(&mut self, db: &Host, i: usize) -> Result<()> {
        let n = self
            .tree
            .nodes
            .get(i)
            .ok_or(Error::Invalid("Branch changed"))?;
        let message = db.message(n.id)?;
        if message.conversation != self.message.conversation {
            return Err(Error::Invalid("Branch belongs to another conversation"));
        }
        self.message = message;
        self.selected = i;
        self.drag = None;
        self.center = self.pos[i];
        self.zoom = self.zoom.max(0.8);
        Ok(())
    }
    pub(super) fn view(&self) -> Element<'_, Input, Theme, Renderer> {
        use super::look::{MUTED, STRONG, button};
        use Action::*;
        use iced_wgpu::core::alignment::Vertical::Center;
        let send = Input::Navigate;
        let m = &self.message;
        let n = &self.tree.nodes[self.selected];
        let peers = self.tree.siblings(self.selected);
        let which = peers.iter().position(|i| *i == self.selected).unwrap_or(0);
        let hit = self.rank[self.selected];
        let status = n
            .quest
            .map(|s| format!("   ·   Sidequest {s:?}"))
            .unwrap_or_default();
        let inspector = column![
            text(format!("{}    ·    #{}", m.role.label(), m.id))
                .size(14)
                .color(MUTED),
            text(super::look::short(&m.name, 48)).font(STRONG).size(20),
            text(format!(
                "Depth {}   ·   {} replies{}{}",
                n.depth,
                n.children.len(),
                if m.hidden { "   ·   Hidden" } else { "" },
                status
            ))
            .size(14),
            scrollable(
                text(if m.text.is_empty() {
                    "(no text)"
                } else {
                    &m.text
                })
                .size(16)
            )
            .height(Fill),
            row![
                button("Parent").on_press_maybe(n.parent.map(|_| send(Parent))),
                button("Child").on_press_maybe((!n.children.is_empty()).then_some(send(Child))),
            ]
            .spacing(6),
            row![
                button("Previous").on_press_maybe((peers.len() > 1).then_some(send(Sibling(-1)))),
                text(format!("{} / {}", which + 1, peers.len())),
                button("Next").on_press_maybe((peers.len() > 1).then_some(send(Sibling(1)))),
            ]
            .spacing(8),
            row![
                button("Go to pair")
                    .style(super::look::primary)
                    .on_press(send(Jump)),
                button("Delete reply…")
                    .style(super::look::danger)
                    .on_press_maybe((m.role == Role::Assistant).then_some(send(Remove))),
            ]
            .spacing(6),
        ]
        .spacing(10)
        .width(292);
        let canvas: Element<'_, Input, Theme, Renderer> = Element::new(Graph(self));
        column![
            row![
                text("Branches").size(22).font(STRONG),
                text(format!("{} messages",self.pos.len())).size(14).color(MUTED).width(Fill),
                button("Current").on_press(send(Current)),
                (!self.hits.is_empty()).then(||button(text(format!("Match  {hit} / {}",self.hits.len()))).on_press(send(Hit))),
                button("−").on_press(send(Zoom(0.8))),
                button("+").on_press(send(Zoom(1.25))),
                button("Fit").on_press(send(Fit)),
                button("Close").on_press(send(Toggle))
            ].align_y(Center).spacing(8),
            row![canvas,inspector].spacing(18).height(Fill),
            text("Drag to pan, scroll to zoom. Bright lines follow the active path. Pink marks a match and gold marks a sidequest.").size(13).color(MUTED)
        ].spacing(14).height(Fill).into()
    }
}

struct Graph<'a>(&'a Map);
impl Widget<Input, Theme, Renderer> for Graph<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }
    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }
    fn update(
        &mut self,
        _: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Input>,
        _: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let pos = cursor.position().map(|p| {
            let v = p - bounds.center();
            Point::new(v.x, v.y)
        });
        let message = match event {
            Event::Mouse(
                mouse::Event::ButtonReleased(mouse::Button::Left) | mouse::Event::CursorLeft,
            ) if self.0.drag.is_some() => Action::Release,
            Event::Mouse(mouse::Event::CursorMoved { .. })
                if self.0.drag.is_some() && pos.is_some() =>
            {
                Action::Move(pos.unwrap())
            }
            _ if !cursor.is_over(bounds) => return,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                Action::Down(pos.unwrap())
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let step = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y,
                    mouse::ScrollDelta::Pixels { y, .. } => *y * 0.025,
                };
                Action::Zoom((step * 0.15).clamp(-1., 1.).exp())
            }
            _ => return,
        };
        shell.publish(Input::Navigate(message));
        shell.capture_event();
    }
    fn draw(
        &self,
        _: &Tree,
        r: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let m = self.0;
        m.viewport.set(bounds.size());
        r.with_layer(bounds, |r| {
            let tile = |r: &mut Renderer, x: f32, y: f32, w: f32, h: f32, radius: f32, c: Color| {
                let rect = Rectangle {
                    x: bounds.center_x() + x,
                    y: bounds.center_y() + y,
                    width: w,
                    height: h,
                };
                if rect.intersects(&bounds) {
                    r.fill_quad(
                        renderer::Quad {
                            bounds: rect,
                            border: Border::default().rounded(radius),
                            ..Default::default()
                        },
                        c,
                    )
                }
            };
            let path = Color::from_rgb(0.55, 0.85, 0.87);
            let quiet = Color::from_rgb(0.21, 0.25, 0.29);
            let white = Color::from_rgb(0.95, 0.98, 1.);
            let rows = m.visible(bounds.height / 2.);
            for &i in rows {
                let n = &m.tree.nodes[i];
                let Some(p) = n.parent else { continue };
                let a = m.point(p);
                let b = m.point(i);
                let color = if n.active { path } else { quiet };
                let t = if n.active { 2. } else { 1. };
                let mid = (a.y + b.y) / 2.;
                tile(r, a.x - t / 2., a.y, t, mid - a.y + t, 0., color);
                tile(r, a.x.min(b.x), mid, (b.x - a.x).abs() + t, t, 0., color);
                tile(r, b.x - t / 2., mid, t, b.y - mid, 0., color);
            }
            for &i in rows {
                let p = m.point(i);
                if p.x.abs() > bounds.width / 2. + 20. {
                    continue;
                }
                let n = &m.tree.nodes[i];
                let size = if n.role == Role::Assistant { 7. } else { 4. };
                let size: f32 = (size * m.zoom.sqrt()).clamp(1., 13.);
                let dot = |r: &mut Renderer, radius: f32, c: Color| {
                    tile(
                        r,
                        p.x - radius,
                        p.y - radius,
                        2. * radius,
                        2. * radius,
                        radius,
                        c,
                    )
                };
                if i == m.selected {
                    dot(r, size + 5., path);
                    dot(r, size + 3., Color::BLACK)
                }
                let c = if m.rank[i] != 0 {
                    Color::from_rgb(0.98, 0.49, 0.72)
                } else if n.hidden {
                    quiet
                } else if m.tree.selected == Some(i) {
                    path
                } else if n.role == Role::Assistant {
                    white
                } else {
                    Color::from_rgb(0.58, 0.63, 0.67)
                };
                dot(r, size, c);
                if n.quest.is_some() {
                    tile(
                        r,
                        p.x + size,
                        p.y - size - 6.,
                        7.,
                        7.,
                        3.5,
                        Color::from_rgb(1., 0.76, 0.3),
                    );
                }
            }
        })
    }
}
impl Scratch {
    pub(crate) fn toggle_map(&mut self) {
        self.update(Input::Navigate(Action::Toggle))
    }
    #[cfg(test)]
    pub(crate) fn search_term(&self) -> &str {
        &self.active.query
    }
    pub(crate) fn show_search(&mut self) -> bool {
        if self.editing() {
            return false;
        }
        self.chrome.search = true;
        true
    }
    pub(super) fn poll_map(&mut self) -> Result<()> {
        if let Some(View::Loading(reader)) = &self.map
            && let Some(result) = reader.poll()
        {
            self.map = None;
            let map = result?;
            if map.message.conversation == self.active.call && !self.running() {
                self.map = Some(View::Ready(Box::new(map)));
            }
        }
        Ok(())
    }

    pub(super) fn navigate(&mut self, action: Action) -> Result<()> {
        use Action::*;
        let call = self.active.call;
        if matches!(action, Toggle) {
            if self.map.take().is_some() || self.editing() || self.running() {
                return Ok(());
            }
            let query = self.active.query.clone();
            let hit = self.active.hit;
            let reader = self.db.run(|h| h.db.reader())?;
            let read = Query::start("branch-map", move |flag| {
                let (tree, hits, message) = reader.branch_map(call, &query, hit, flag.clone())?;
                if flag.load(Ordering::Acquire) {
                    return Err(Error::Cancelled);
                }
                Map::new(tree, &hits, message)
            })?;
            self.map = Some(View::Loading(read));
            return Ok(());
        }
        let Some(View::Ready(m)) = &mut self.map else {
            return Ok(());
        };
        let mut to = None;
        let i = m.selected;
        match action {
            Toggle => (),
            Current => to = m.tree.selected,
            Parent => to = m.tree.nodes[i].parent,
            Child => {
                to = m.tree.nodes[i]
                    .children
                    .iter()
                    .copied()
                    .find(|&c| m.tree.nodes[c].active)
                    .or_else(|| m.tree.nodes[i].children.first().copied())
            }
            Sibling(delta) => {
                let peers = m.tree.siblings(i);
                if let Some(k) = peers.iter().position(|&index| index == i) {
                    to =
                        Some(peers[(k as isize + delta).rem_euclid(peers.len() as isize) as usize]);
                }
            }
            Hit => {
                if !m.hits.is_empty() {
                    let j = m.rank[i] % m.hits.len();
                    to = Some(m.hits[j]);
                }
            }
            Fit => {
                let size = m.viewport.get();
                m.zoom = ((size.width - 40.) / m.extent.x.max(1.))
                    .min((size.height - 40.) / m.extent.y.max(1.))
                    .clamp(0.00001, 1.5);
                m.center = Location {
                    x: m.extent.x / 2.,
                    y: m.extent.y / 2.,
                };
            }
            Down(p) => m.drag = Some((p, p, m.center)),
            Move(p) => {
                if let Some((start, prev, at)) = &mut m.drag {
                    *prev = p;
                    let d = p - *start;
                    if d.x.abs().max(d.y.abs()) > 3. {
                        m.center = Location {
                            x: at.x - d.x / m.zoom,
                            y: at.y - d.y / m.zoom,
                        };
                    }
                }
            }
            Release => {
                if let Some((start, end, _)) = m.drag.take()
                    && start.distance(end) < 4.
                {
                    to = m.pick(end)
                }
            }
            Zoom(amount) => m.zoom = (m.zoom * amount).clamp(0.00001, 3.5),
            Jump | Remove => {
                let id = m.message.id;
                if matches!(action, Remove) {
                    if m.message.role != Role::Assistant {
                        return Err(Error::Invalid("Choose a reply"));
                    }
                    self.files(files::Action::Open)?;
                    self.request_reply_delete(id)?;
                } else {
                    self.active.hit = Some(id);
                    self.land(id)?;
                }
                self.map = None;
            }
        }
        if let Some(i) = to
            && let Some(View::Ready(m)) = &mut self.map
        {
            m.go(&self.db, i)?
        }
        Ok(())
    }
}
