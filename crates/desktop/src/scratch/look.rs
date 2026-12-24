//! Shared provisional treatment for the call controls. Keep it independent
//! of the character, the video plane and the eventual theme system.
use super::{Element, Input, Renderer, Theme};
use iced_wgpu::core::{Border, Color};
use iced_widget::{Button, TextInput, button as action, text_input as edit};
fn edge(width: f32, opacity: f32) -> Border {
    Border {
        radius: 8.0.into(),
        width,
        color: Color::from_rgba(0.85, 0.92, 1., opacity),
    }
}
pub(super) fn button<'a>(
    content: impl Into<Element<'a, Input, Theme, Renderer>>,
) -> Button<'a, Input, Theme, Renderer> {
    action(content).style(|_, s| {
        use iced_widget::button::Status::*;
        let (amount, foreground) = match s {
            Disabled => (0.018, 0.47),
            Hovered => (0.14, 1.0),
            Pressed => (0.21, 1.0),
            Active => (0.065, 0.9),
        };
        iced_widget::button::Style {
            text_color: Color::from_rgba(0.93, 0.96, 0.98, foreground),
            background: Some(Color::from_rgba(0.74, 0.85, 0.88, amount).into()),
            border: edge(1., amount * 1.8),
            ..Default::default()
        }
    })
}
pub(super) fn text_input<'a>(label: &str, content: &str) -> TextInput<'a, Input, Theme, Renderer> {
    edit(label, content).style(|theme, status| {
        let focused = matches!(status, iced_widget::text_input::Status::Focused { .. });
        iced_widget::text_input::Style {
            background: Color::from_rgba(0.86, 0.94, 1.0, 0.045).into(),
            border: edge(1., if focused { 0.45 } else { 0.14 }),
            placeholder: Color::from_rgb(0.62, 0.68, 0.71),
            value: Color::from_rgb(0.95, 0.97, 0.98),
            ..iced_widget::text_input::default(theme, status)
        }
    })
}
pub(super) fn primary(
    _: &Theme,
    status: iced_widget::button::Status,
) -> iced_widget::button::Style {
    let amount = match status {
        iced_widget::button::Status::Hovered => 0.98,
        iced_widget::button::Status::Pressed => 0.7,
        _ => 0.86,
    };
    iced_widget::button::Style {
        text_color: Color::from_rgb(0.04, 0.11, 0.12),
        background: Some(Color::from_rgba(0.78, 0.93, 0.92, amount).into()),
        border: edge(1., 0.23),
        ..Default::default()
    }
}

pub(super) fn editor(
    theme: &Theme,
    status: iced_widget::text_editor::Status,
) -> iced_widget::text_editor::Style {
    let focused = matches!(status, iced_widget::text_editor::Status::Focused { .. });
    iced_widget::text_editor::Style {
        background: Color::from_rgba(0.86, 0.94, 1.0, 0.045).into(),
        border: edge(1., if focused { 0.45 } else { 0.14 }),
        placeholder: Color::from_rgb(0.62, 0.68, 0.71),
        value: Color::from_rgb(0.95, 0.97, 0.98),
        ..iced_widget::text_editor::default(theme, status)
    }
}
