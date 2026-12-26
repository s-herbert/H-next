//! Acknowledgments live briefly outside the reveal zones. A stationary
//! pointer must not keep them on screen. Only storage trouble stays up.
use super::*;
use iced_wgpu::core::window::RedrawRequest;
use iced_widget::{column, progress_bar};
use std::time::{Duration, Instant};

const HOLD: Duration = Duration::from_millis(2750);
const EXIT: Duration = Duration::from_millis(220);
fn departure(start: Instant, now: Instant, reduced: bool) -> (f32, RedrawRequest) {
    let due = start + HOLD;
    if now < due {
        return (0., RedrawRequest::At(due));
    }
    if reduced || now >= due + EXIT {
        return (1., RedrawRequest::Wait);
    }
    (
        (now - due).as_secs_f32() / EXIT.as_secs_f32(),
        RedrawRequest::NextFrame,
    )
}

impl Scratch {
    pub(in crate::scratch) fn notice_frame(&self) -> RedrawRequest {
        self.state
            .activity
            .iter()
            .map(|a| departure(a.at, self.chrome.now(), self.reduced).1)
            .min()
            .unwrap_or(RedrawRequest::Wait)
    }
    pub(super) fn notices(&self) -> View<'_> {
        let mut entries = column![].spacing(6);
        let status = self.panel_status();
        if !status.is_empty() && (self.chrome.notice() || self.state.saving) {
            let line = text(look::short(status, 230))
                .size(14)
                .color(if self.state.saving { look::WARN } else { INK });
            entries = entries.push(
                container(line)
                    .max_width(400)
                    .padding([9, 13])
                    .style(look::glass),
            );
        }
        for activity in self.state.activity.iter() {
            let (amount, _) = departure(activity.at, self.chrome.now(), self.reduced);
            if amount >= 1. {
                continue;
            }
            let (icon, color, suffix) = match activity.ok {
                Some(true) => (Icon::Check, ACCENT, ""),
                Some(false) => (Icon::Close, look::RED, "Failed"),
                None => (Icon::Tool, MUTED, "Running"),
            };
            let name = look::short(&activity.label, 28).replace('_', " ");
            let body = row![
                glyph(icon, 16., color),
                text(name).size(14).font(STRONG),
                (!suffix.is_empty()).then(|| text(suffix).size(13).color(color))
            ]
            .align_y(Vertical::Center)
            .spacing(8);
            entries = entries.push(shelf(
                Edge::Left,
                amount.powi(2),
                container(body).padding([8, 12]).style(look::glass),
            ));
        }
        entries.into()
    }
    pub(super) fn passage_bar(&self) -> Option<View<'_>> {
        let at = self.state.passage_position()?;
        Some(
            progress_bar(0.0..=1., at)
                .girth(2.)
                .style(|_| progress_bar::Style {
                    background: look::PANEL.into(),
                    bar: ACCENT.into(),
                    border: Default::default(),
                })
                .into(),
        )
    }
}

#[test]
fn notices_sleep_then_leave_even_without_audio_frames() {
    let start = Instant::now();
    assert_eq!(
        departure(start, start, false),
        (0., RedrawRequest::At(start + HOLD))
    );
    assert_eq!(
        departure(start, start + HOLD + EXIT / 2, false).1,
        RedrawRequest::NextFrame
    );
    assert_eq!(
        departure(start, start + HOLD, true),
        (1., RedrawRequest::Wait)
    );
    assert_eq!(
        departure(start, start + HOLD + EXIT, false),
        (1., RedrawRequest::Wait)
    );
}
