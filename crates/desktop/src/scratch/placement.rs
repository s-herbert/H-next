//! Pointer state belongs to the stage, never to a character or a tool.
use super::*;
use iced_wgpu::core::Point;

#[derive(Clone, Debug)]
pub enum Gesture {
    Move(Point),
    Press,
    Release,
    Center,
}
#[derive(Default)]
pub(super) struct Placement {
    pub modifier: bool,
    cursor: Point,
    drag: Option<(Point, bool, h_stage::Pose)>,
    pose: h_stage::Pose,
    last: f32,
    centering: bool,
}

impl Placement {
    fn damp(&self, time: f32, reduced: bool) -> h_stage::Pose {
        let mut pose = self.pose;
        if self.drag.is_none() {
            let decay = if reduced {
                0.
            } else {
                (-6. * (time - self.last).max(0.)).exp()
            };
            let fall = |x: f32| {
                if (x * decay).abs() < 0.0005 {
                    0.
                } else {
                    x * decay
                }
            };
            if self.centering {
                pose.offset = pose.offset.map(fall)
            }
            pose.tilt = pose.tilt.map(fall);
        }
        pose
    }
    pub fn handle(&mut self, g: Gesture, time: f32, reduced: bool) {
        use Gesture::*;
        match g {
            Move(pos) => {
                self.cursor = pos;
                if let Some((start, tilt, origin)) = self.drag {
                    let delta = pos - start;
                    if tilt {
                        self.pose.tilt = [
                            (origin.tilt[0] + delta.x * 0.006).clamp(-1.1, 1.1),
                            (origin.tilt[1] + delta.y * 0.006).clamp(-1.1, 1.1),
                        ]
                    } else {
                        self.pose.offset = [origin.offset[0] + delta.x, origin.offset[1] + delta.y];
                    }
                }
            }
            Press => {
                self.pose = self.damp(time, reduced);
                self.centering = false;
                self.drag = Some((self.cursor, self.modifier, self.pose));
            }
            Release => {
                if self.drag.take().is_some() {
                    self.last = time;
                }
            }
            Center => {
                self.pose = self.damp(time, reduced);
                self.drag = None;
                self.centering = true;
                self.last = time;
            }
        }
    }
    pub fn view<'a>(&self, mut screen: h_stage::Scene) -> Element<'a, Input, Theme, Renderer> {
        use Gesture::*;
        screen.pose = self.damp(screen.seconds, screen.reduced);
        iced_widget::mouse_area(screen.view())
            .on_move(|p| Input::Gesture(Move(p)))
            .on_press(Input::Gesture(Press))
            .on_release(Input::Gesture(Release))
            .on_exit(Input::Gesture(Release))
            .on_double_click(Input::Gesture(Center))
            .into()
    }
}
#[test]
fn placement_keeps_translation_and_damps_only_rotation_until_reset() {
    use Gesture::*;
    let mut p = Placement::default();
    p.handle(Press, 0., false);
    p.handle(Move(Point::new(25., 18.)), 0., false);
    p.handle(Release, 0., false);
    p.modifier = true;
    p.handle(Press, 1., false);
    p.handle(Move(Point::new(145., 18.)), 1., false);
    p.handle(Release, 1., false);
    let pose = p.damp(1., false);
    assert!(pose.tilt[0] > 0.5);
    let later = p.damp(4., false);
    assert_eq!(later.tilt, [0.; 2]);
    assert_eq!(later.offset, [25., 18.]);
    p.handle(Center, 4., false);
    assert_eq!(p.damp(4., true), h_stage::Pose::default());
    assert_eq!(p.damp(6., false), h_stage::Pose::default());
}
