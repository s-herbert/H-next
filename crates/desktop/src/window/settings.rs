//! An explicit settings jump scrolls once, using laid-out coordinates.
//! Deriving the offset here keeps it independent of wrapping, zoom or the
//! number of saved connections. Ordinary tab switches never move the panel.
use super::*;
use iced_wgpu::core::{
    Rectangle, Vector,
    widget::operation::{Scrollable, focusable, scrollable},
};

struct Location {
    target: WidgetId,
    top: Option<f32>,
    y: Option<f32>,
    #[cfg(test)]
    visible: std::ops::Range<f32>,
}
impl WidgetOperation for Location {
    fn traverse(&mut self, f: &mut dyn FnMut(&mut dyn WidgetOperation)) {
        f(self)
    }
    fn scrollable(
        &mut self,
        id: Option<&WidgetId>,
        bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        _: &mut dyn Scrollable,
    ) {
        if id == Some(&WidgetId::new("settings-panel")) {
            self.top = Some(content.y);
            #[cfg(test)]
            {
                self.visible = bounds.y + translation.y..bounds.y + translation.y + bounds.height;
            }
            #[cfg(not(test))]
            let _ = (bounds, translation);
        }
    }
    fn container(&mut self, id: Option<&WidgetId>, rect: Rectangle) {
        if id == Some(&self.target) {
            self.y = Some(rect.y);
        }
    }
}
#[derive(Default)]
pub(super) struct Navigation {
    pub open: bool,
    pub focus: Option<&'static str>,
    pub section: Option<&'static str>,
    offsets: Vec<(Pane, f32)>,
    resume: Option<f32>,
}
impl Navigation {
    /// Remember only the scroll position of settings pages. Iced text
    /// state may include a credential. Never retain it to restore a view.
    pub fn change(
        &mut self,
        from: (h_call::store::Id, Pane),
        to: (h_call::store::Id, Pane),
        offset: Option<f32>,
    ) {
        use crate::scratch::settings::Page;
        if from.0 != to.0 {
            self.offsets.clear();
        } else if let Pane::Workspace(page) = from.1
            && page != Page::Files
            && let Some(y) = offset
        {
            self.offsets.retain(|(p, _)| *p != from.1);
            self.offsets.push((from.1, y));
        }
        self.resume = self
            .offsets
            .iter()
            .find(|(p, _)| *p == to.1)
            .map(|(_, y)| *y);
    }
    pub fn apply(
        &mut self,
        ui: &mut UserInterface<'_, Input, Theme, Renderer>,
        renderer: &mut Renderer,
    ) {
        if let Some(id) = self.focus.take() {
            ui.operate(renderer, &mut focusable::focus(WidgetId::new(id)));
        }
        if std::mem::take(&mut self.open) {
            ui.operate(
                renderer,
                &mut focusable::focus(WidgetId::new("settings-search")),
            );
        }
        let mut destination = self.resume.take();
        if let Some(section) = self.section.take() {
            let mut position = Location {
                target: WidgetId::new(section),
                top: None,
                y: None,
                #[cfg(test)]
                visible: 0.0..0.0,
            };
            ui.operate(renderer, &mut position);
            destination = position
                .top
                .map(|top| (position.y.unwrap_or(top) - top - 8.).max(0.));
        }
        if let Some(y) = destination {
            ui.operate(
                renderer,
                &mut scrollable::scroll_to(
                    WidgetId::new("settings-panel"),
                    scrollable::AbsoluteOffset {
                        x: None,
                        y: Some(y),
                    },
                ),
            );
        }
    }
}

#[cfg(test)]
pub(super) fn assert_visible(
    ui: &mut UserInterface<'_, Input, Theme, Renderer>,
    renderer: &mut Renderer,
    section: &'static str,
) {
    let mut position = Location {
        target: WidgetId::new(section),
        top: None,
        y: None,
        visible: 0.0..0.0,
    };
    ui.operate(renderer, &mut position);
    let start = position.y.unwrap();
    assert!(
        position.visible.contains(&start),
        "section {section} at {start} outside {:?}",
        position.visible
    );
}
