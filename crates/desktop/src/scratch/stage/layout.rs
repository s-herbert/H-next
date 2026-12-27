//! Default placement lives here, outside the controls and the scene.
//! Each group owns its content and interaction. Keep future user placement
//! in this layer so moving a group cannot change its playback ownership.
use super::*;
use iced_wgpu::core::gradient;
use iced_widget::column;

const COMPOSER_WIDTH: f32 = 736.;
const GAP: f32 = 16.;
const CORNER_WIDTH: f32 = 218.;

fn compose_area(width: f32, listening: bool) -> Padding {
    // Center first. Move only as far as needed to clear the music deck.
    let left = if listening {
        GAP + CORNER_WIDTH + 12.
    } else {
        GAP
    };
    Padding {
        left,
        right: (width - COMPOSER_WIDTH - left).clamp(GAP, left),
        bottom: 12.,
        top: 0.,
    }
}

fn wash(top: bool, amount: f32) -> View<'static> {
    let opacity = 0.82 * (1. - amount);
    container(Space::new().width(Fill).height(114))
        .style(move |_| {
            let direction = if top { std::f32::consts::PI } else { 0. };
            let surface = gradient::Linear::new(direction)
                .add_stop(0., Color::BLACK.scale_alpha(opacity))
                .add_stop(1., Color::TRANSPARENT);
            container::Style::default().background(surface)
        })
        .into()
}
impl Scratch {
    pub(in crate::scratch) fn stage(&self) -> View<'_> {
        #[cfg(feature = "media")]
        let deck = self.listening_controls();
        #[cfg(not(feature = "media"))]
        let deck: Option<View> = None;
        let padding = compose_area(self.chrome.width(), deck.is_some());
        let narrow = self.chrome.width() - padding.x() < 692.;
        let top = column![self.passage_bar(), self.upper()];
        let bottom = container(self.lower(narrow))
            .width(Fill)
            .max_width(COMPOSER_WIDTH);
        let bottom = container(bottom).center_x(Fill).padding(padding);
        let mut layers = stack![self.scene()].width(Fill).height(Fill);
        #[cfg(feature = "media")]
        let video = self.state.media.picture.is_some();
        #[cfg(not(feature = "media"))]
        let video = false;
        // Keep stable slots whether or not video is currently available.
        layers = layers.push(if video {
            stack![
                wash(true, self.chrome.top()),
                container(wash(false, self.chrome.bottom())).align_bottom(Fill)
            ]
            .width(Fill)
            .height(Fill)
            .into()
        } else {
            View::from(Space::new())
        });
        layers = layers
            .push(shelf(Edge::Top, self.chrome.top(), top))
            .push(container(shelf(Edge::Bottom, self.chrome.bottom(), bottom)).align_bottom(Fill));

        if self.active.card.alternatives.len() > 1 && !self.running() {
            for (edge, side, id, dir) in [
                (Edge::Left, Horizontal::Left, Icon::Left, -1),
                (Edge::Right, Horizontal::Right, Icon::Right, 1),
            ] {
                let arrow = button(glyph(id, 24., self.stage_ink(INK)))
                    .padding(10)
                    .style(look::ghost)
                    .on_press(Input::Swipe(dir));
                layers = layers.push(
                    container(shelf(edge, self.chrome.sides(), arrow))
                        .align_x(side)
                        .width(Fill)
                        .center_y(Fill)
                        .padding(12),
                );
            }
        }
        #[cfg(feature = "media")]
        if let Some(deck) = deck {
            layers = layers.push(
                container(shelf(Edge::Bottom, self.chrome.bottom(), deck))
                    .align_bottom(Fill)
                    .padding(Padding {
                        left: 6.,
                        bottom: 12.,
                        ..Default::default()
                    }),
            );
            if let Some(seek) = self.listening_seek() {
                layers = layers.push(
                    container(shelf(Edge::Bottom, self.chrome.bottom(), seek)).align_bottom(Fill),
                );
            }
        }
        let expanded = self.extra_transport_room()
            || (self.state.busy() && self.shown() != self.state.presenting());
        let offset = if self.chrome.top() >= 1. {
            20.
        } else {
            76. + if expanded { 55. } else { 0. } + if self.chrome.search { 58. } else { 0. }
        };
        layers
            .push(container(self.notices()).padding(Padding {
                top: offset,
                left: 20.,
                ..Default::default()
            }))
            .into()
    }
}

#[test]
fn composer_recenters_as_soon_as_it_clears_the_player() {
    for width in [820., 920., 1050., 1228., 1600., 2400.] {
        let p = compose_area(width, true);
        let span = (width - p.x()).min(COMPOSER_WIDTH);
        assert!(span >= 550.);
        let center = p.left + (width - p.x()) * 0.5;
        assert!(center - span * 0.5 >= GAP + CORNER_WIDTH + 12.);
        if width >= 1228. {
            assert_eq!(center, width * 0.5);
        }
        let plain = compose_area(width, false);
        assert_eq!(plain.left, plain.right);
    }
}
