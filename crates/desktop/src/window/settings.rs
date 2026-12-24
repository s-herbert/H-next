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
    pub section: Option<&'static str>,
}
impl Navigation {
    pub fn apply(
        &mut self,
        ui: &mut UserInterface<'_, Input, Theme, Renderer>,
        renderer: &mut Renderer,
    ) {
        if std::mem::take(&mut self.open) {
            ui.operate(
                renderer,
                &mut focusable::focus(WidgetId::new("settings-search")),
            );
        }
        let Some(section) = self.section.take() else {
            return;
        };
        let mut position = Location {
            target: WidgetId::new(section),
            top: None,
            y: None,
            #[cfg(test)]
            visible: 0.0..0.0,
        };
        ui.operate(renderer, &mut position);
        if let Some(top) = position.top {
            let y = (position.y.unwrap_or(top) - top - 8.).max(0.);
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
