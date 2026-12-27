//! The desktop palette is independent of a conversation, voice or plugin.
//! Controls over a movie have their own dark backing. A disabled control
//! must remain distinct even when the video underneath is bright.
use super::{Element, Input, Renderer, Theme};
use iced_wgpu::core::{
    Border, Color, Font, Length::Fill, Shadow, Vector, font, gradient, theme::Palette,
};
use iced_widget::{
    Button, Container, Text, TextInput, button as action, container, text, text_input as edit,
};
use std::sync::LazyLock;
mod icons;
#[cfg(feature = "media")]
pub(super) use icons::handle;
pub(super) use icons::{Icon, glyph, icon};

pub(crate) const BASE: Color = Color::from_rgb8(13, 17, 23);
pub(crate) const INK: Color = Color::from_rgb8(235, 241, 245);
pub(super) const MUTED: Color = Color::from_rgb8(163, 178, 191);
pub(super) const ACCENT: Color = Color::from_rgb8(147, 234, 215);
pub(super) const WARN: Color = Color::from_rgb8(255, 211, 148);
pub(super) const RED: Color = Color::from_rgb8(255, 163, 162);
pub(super) const DIM: Color = Color::from_rgb8(121, 139, 153);
pub(super) const PANEL: Color = Color::from_rgb8(25, 31, 40);
pub(super) const DEEP: Color = Color::from_rgb8(13, 37, 37);

pub(crate) static THEME: LazyLock<Theme> = LazyLock::new(|| {
    Theme::custom(
        "H-next",
        Palette {
            background: BASE,
            text: INK,
            primary: ACCENT,
            success: ACCENT,
            warning: WARN,
            danger: RED,
        },
    )
});

pub(crate) const FONT: Font = if cfg!(windows) {
    Font::with_name("Segoe UI")
} else {
    Font::DEFAULT
};
pub(super) const STRONG: Font = Font {
    weight: font::Weight::Semibold,
    ..FONT
};

pub(super) fn heading(s: &str) -> Text<'_, Theme, Renderer> {
    text(s).size(17).font(STRONG).color(INK)
}
pub(super) fn hint(s: &str) -> Text<'_, Theme, Renderer> {
    text(s).size(13).color(MUTED)
}
pub(super) fn eyebrow(s: &str) -> Text<'_, Theme, Renderer> {
    text(s).size(11).font(STRONG).color(DIM)
}

/// Cap untrusted labels by visual clusters (e.g. a joined emoji or accent).
pub(super) fn short(s: &str, max: usize) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let mut it = s.graphemes(true);
    let mut label = it
        .by_ref()
        .take(max)
        .collect::<String>()
        .replace(['\n', '\r', '\t'], " ");
    if it.next().is_some() {
        label.push('…')
    }
    label
}

pub(super) fn edge(radius: f32, opacity: f32) -> Border {
    Border {
        radius: radius.into(),
        width: 1.,
        color: INK.scale_alpha(opacity),
    }
}
pub(super) fn section<'a>(
    content: impl Into<Element<'a, Input, Theme, Renderer>>,
) -> Container<'a, Input, Theme, Renderer> {
    container(content).width(Fill).padding(16).style(|_| {
        container::Style::default()
            .background(PANEL)
            .border(edge(14., 0.033))
    })
}
pub(super) fn glass(_: &Theme) -> container::Style {
    let surface = gradient::Linear::new(std::f32::consts::PI)
        .add_stop(0., Color::from_rgba8(37, 47, 58, 0.89))
        .add_stop(1., Color::from_rgba8(19, 25, 34, 0.88));
    container::Style::default()
        .background(surface)
        .border(edge(17., 0.062))
        .shadow(Shadow {
            color: Color::BLACK.scale_alpha(0.28),
            offset: Vector::new(0., 5.),
            blur_radius: 22.,
        })
}
// Editors and floating settings can overlap bright captions. Give
// those surfaces a denser backing than the smaller transport controls.
pub(super) fn floating(theme: &Theme) -> container::Style {
    glass(theme).background(
        gradient::Linear::new(std::f32::consts::PI)
            .add_stop(0., Color::from_rgb8(29, 38, 49))
            .add_stop(1., Color::from_rgb8(20, 27, 35)),
    )
}
pub(super) fn tooltip<'a>(
    child: impl Into<Element<'a, Input, Theme, Renderer>>,
    label: impl Into<std::borrow::Cow<'a, str>>,
    above: bool,
) -> Element<'a, Input, Theme, Renderer> {
    use iced_widget::tooltip::Position;
    let label: std::borrow::Cow<'a, str> = label.into();
    iced_widget::tooltip(
        child,
        text(label).size(13),
        if above {
            Position::Top
        } else {
            Position::Bottom
        },
    )
    // Only retain tips for controls where scope or consequences are
    // unclear. A pointer passing over the stage should not summon one.
    .delay(std::time::Duration::from_millis(900))
    .padding(8)
    .gap(7)
    .snap_within_viewport(true)
    .style(|_| {
        container::Style::default()
            .background(BASE)
            .color(INK)
            .border(edge(8., 0.09))
    })
    .into()
}

use action::{Status, Style};
pub(super) fn button<'a>(
    content: impl Into<Element<'a, Input, Theme, Renderer>>,
) -> Button<'a, Input, Theme, Renderer> {
    action(content).padding([7, 12]).style(secondary)
}
fn tint(s: Status, color: Color, fill: f32) -> Style {
    use Status::*;
    let (amount, foreground) = match s {
        Disabled => (fill * 0.44, 0.39),
        Hovered => (fill + 0.047, 1.0),
        Pressed => (fill + 0.09, 1.0),
        Active => (fill, 1.0),
    };
    Style {
        text_color: color.scale_alpha(foreground),
        background: Some(color.scale_alpha(amount).into()),
        border: Border {
            color: color.scale_alpha(amount * 1.6),
            ..edge(9., 0.)
        },
        ..Default::default()
    }
}
fn secondary(_: &Theme, s: Status) -> Style {
    tint(s, INK, 0.022)
}
pub(super) fn ghost(_: &Theme, s: Status) -> Style {
    tint(s, INK, 0.)
}
pub(super) fn selected(_: &Theme, s: Status) -> Style {
    tint(
        if matches!(s, Status::Disabled) {
            Status::Active
        } else {
            s
        },
        ACCENT,
        0.059,
    )
}
pub(super) fn danger(_: &Theme, s: Status) -> Style {
    tint(s, RED, 0.055)
}
pub(super) fn primary(_: &Theme, status: Status) -> Style {
    let base = match status {
        Status::Hovered => Color::from_rgb8(181, 251, 233),
        Status::Pressed => Color::from_rgb8(109, 202, 183),
        Status::Disabled => return tint(status, ACCENT, 0.115),
        Status::Active => ACCENT,
    };
    Style {
        text_color: DEEP,
        background: Some(base.into()),
        border: edge(10., 0.10),
        ..Default::default()
    }
}

fn field_edge(focused: bool, over: bool) -> Border {
    if focused {
        Border {
            color: ACCENT.scale_alpha(0.75),
            ..edge(9., 1.)
        }
    } else {
        edge(9., if over { 0.129 } else { 0.06 })
    }
}
pub(super) fn text_input<'a>(label: &str, content: &str) -> TextInput<'a, Input, Theme, Renderer> {
    edit(label, content)
        .padding([8, 11])
        .style(|theme, status| {
            use iced_widget::text_input::Status::*;
            iced_widget::text_input::Style {
                background: BASE.scale_alpha(0.70).into(),
                border: field_edge(matches!(status, Focused { .. }), matches!(status, Hovered)),
                placeholder: Color::from_rgb8(145, 162, 176),
                value: INK,
                selection: ACCENT.scale_alpha(0.35),
                ..iced_widget::text_input::default(theme, status)
            }
        })
}

pub(super) fn select(
    _: &Theme,
    state: iced_widget::pick_list::Status,
) -> iced_widget::pick_list::Style {
    use iced_widget::pick_list::Status;
    iced_widget::pick_list::Style {
        background: if matches!(state, Status::Active) {
            PANEL.into()
        } else {
            Color::from_rgb8(35, 44, 54).into()
        },
        text_color: INK,
        placeholder_color: MUTED,
        handle_color: ACCENT,
        border: Border {
            radius: 9.into(),
            ..Default::default()
        },
    }
}

pub(super) fn editor(
    _theme: &Theme,
    status: iced_widget::text_editor::Status,
) -> iced_widget::text_editor::Style {
    use iced_widget::text_editor::Status::*;
    iced_widget::text_editor::Style {
        background: BASE.scale_alpha(0.68).into(),
        border: field_edge(matches!(status, Focused { .. }), matches!(status, Hovered)),
        placeholder: Color::from_rgb8(145, 162, 176),
        value: INK,
        selection: ACCENT.scale_alpha(0.35),
    }
}
pub(super) fn writing(
    theme: &Theme,
    status: iced_widget::text_editor::Status,
) -> iced_widget::text_editor::Style {
    iced_widget::text_editor::Style {
        background: Color::TRANSPARENT.into(),
        border: Border::default(),
        ..editor(theme, status)
    }
}
