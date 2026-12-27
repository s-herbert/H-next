//! A small, consistent line set at a 24-unit grid. Keep the cached handles
//! across frames and DPI changes. No icon font or OS glyph fallback needed.
use super::{Color, Element, INK, Input, Renderer, Theme};
use iced_wgpu::core::image::Handle;
use std::{cell::RefCell, collections::HashMap};
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub(in crate::scratch) enum Icon {
    Play,
    Pause,
    Stop,
    Volume,
    Mute,
    Close,
    More,
    Down,
    Up,
    Left,
    Right,
    Plus,
    Search,
    Info,
    Pen,
    Retry,
    View,
    Hide,
    Delete,
    Map,
    Tune,
    Menu,
    Mic,
    Send,
    Attach,
    Continue,
    Captions,
    Quest,
    Book,
    Wave,
    Plug,
    Prompt,
    Preset,
    Rules,
    Model,
    Tool,
    Values,
    Text,
    Palette,
    Check,
    #[cfg(feature = "media")]
    List,
    #[cfg(feature = "media")]
    Forward,
    #[cfg(feature = "media")]
    Film,
    #[cfg(feature = "media")]
    Music,
    #[cfg(feature = "media")]
    Next,
    #[cfg(feature = "media")]
    Previous,
    #[cfg(feature = "media")]
    Loop,
    #[cfg(feature = "media")]
    Shuffle,
    #[cfg(feature = "media")]
    Fullscreen,
}
type Key = (Icon, [u8; 4]);
thread_local! {
    static IMAGES: RefCell<HashMap<Key, Handle>> = RefCell::new(HashMap::new());
}

pub(in crate::scratch) fn icon(id: Icon) -> Element<'static, Input, Theme, Renderer> {
    glyph(id, 18., INK)
}
pub(in crate::scratch) fn glyph(
    id: Icon,
    size: f32,
    color: Color,
) -> Element<'static, Input, Theme, Renderer> {
    let handle = handle(id, color);
    iced_widget::image(handle)
        .width(size)
        .height(size)
        .opacity(color.a)
        .into()
}

pub(in crate::scratch) fn handle(id: Icon, color: Color) -> Handle {
    // Animated alpha (e.g. while waiting for a reply) changes every
    // frame. Keep a single texture per line color, and fade on the GPU.
    let tint = Color { a: 1., ..color }.into_rgba8();
    IMAGES.with_borrow_mut(|images| {
        images
            .entry((id, tint))
            .or_insert_with(|| raster(id, tint))
            .clone()
    })
}

fn line(path: &mut PathBuilder, xy: &[(i32, i32)]) {
    path.move_to(xy[0].0 as f32, xy[0].1 as f32);
    for &(x, y) in &xy[1..] {
        path.line_to(x as f32, y as f32)
    }
}
fn outline(id: Icon) -> PathBuilder {
    use Icon::*;
    let mut p = PathBuilder::new();
    macro_rules! path {
        ( $($x:expr, $y:expr);+ ) => { line(&mut p, &[$(($x,$y)),+]) };
    }
    match id {
        Play => path!(6,4;20,12;6,20;6,4),
        Pause => {
            path!(8,5;8,19);
            path!(16,5;16,19);
        }
        Stop => path!(6,6;18,6;18,18;6,18;6,6),
        Volume | Mute => {
            path!(3,9;7,9;12,5;12,19;7,15;3,15;3,9);
            if id == Volume {
                p.move_to(16., 9.);
                p.quad_to(19., 12., 16., 15.);
                p.move_to(19., 6.);
                p.quad_to(25., 12., 19., 18.);
            } else {
                path!(16,10;21,15);
                path!(21,10;16,15);
            }
        }
        Up => path!(6,15;12,9;18,15),
        Down => path!(6,9;12,15;18,9),
        Left => path!(15,5;8,12;15,19),
        Right => path!(9,5;16,12;9,19),
        Close => {
            path!(6,6;18,18);
            path!(18,6;6,18);
        }
        More => {
            for x in [5, 12, 19] {
                line(&mut p, &[(x, 12), (x, 13)])
            }
        }
        Plus => {
            path!(5,12;19,12);
            path!(12,5;12,19);
        }
        Menu => {
            path!(3,6;21,6);
            path!(3,12;21,12);
            path!(3,18;16,18);
        }
        Search => {
            p.push_circle(10., 10., 6.5);
            path!(15,15;21,21);
        }
        Info => {
            p.push_circle(12., 12., 9.);
            path!(12,11;12,16);
            path!(12,7;12,8);
        }
        #[cfg(feature = "media")]
        Forward => {
            path!(20,4;20,10;14,10);
            p.move_to(19.5, 9.5);
            p.cubic_to(17., 0., 3., 2.5, 4., 13.);
            p.cubic_to(5., 21., 15., 23., 19., 16.);
        }
        Retry => {
            path!(4,4;4,10;10,10);
            p.move_to(4.5, 9.5);
            p.cubic_to(7., 0., 21., 2.5, 20., 13.);
            p.cubic_to(19., 21., 9., 23., 5., 16.);
        }
        Pen => {
            path!(4,16;16,4;20,8;8,20;3,21;4,16);
            path!(13,7;17,11);
        }
        View | Hide => {
            if id == View {
                p.move_to(2., 12.);
                p.quad_to(12., -3., 22., 12.);
                p.quad_to(12., 27., 2., 12.);
                p.push_circle(12., 12., 3.);
            } else {
                path!(3,3;21,21);
                p.move_to(10., 5.);
                p.quad_to(17., 3., 22., 12.);
                p.line_to(20., 15.);
                p.move_to(6., 7.);
                p.line_to(2., 12.);
                p.quad_to(9., 23., 17., 18.);
            }
        }
        Delete => {
            path!(3,6;21,6);
            path!(9,6;9,3;15,3;15,6);
            path!(5,6;6,21;18,21;19,6);
            path!(10,10;10,17);
            path!(14,10;14,17);
        }
        Map => {
            p.push_circle(6., 5., 2.3);
            p.push_circle(18., 6., 2.3);
            p.push_circle(6., 19., 2.3);
            path!(6,8;6,16);
            p.move_to(6., 15.);
            p.cubic_to(6., 11., 18., 16., 18., 9.);
        }
        Tune => {
            path!(4,7;8,7);
            path!(13,7;20,7);
            path!(4,17;12,17);
            path!(17,17;20,17);
            p.push_circle(10., 7., 2.5);
            p.push_circle(14., 17., 2.5);
        }
        Mic => {
            p.move_to(9., 6.);
            p.cubic_to(9., 2., 15., 2., 15., 6.);
            p.line_to(15., 11.);
            p.cubic_to(15., 15., 9., 15., 9., 11.);
            p.close();
            p.move_to(5., 11.);
            p.cubic_to(5., 20., 19., 20., 19., 11.);
            path!(12,18;12,22);
        }
        Send => {
            path!(5,12;12,5;19,12);
            path!(12,5;12,20);
        }
        Attach => {
            p.move_to(20., 11.);
            p.line_to(11., 20.);
            p.cubic_to(6., 24., 0., 17., 4., 13.);
            p.line_to(14., 3.);
            p.cubic_to(18., -0.5, 23., 5., 19., 9.);
            p.line_to(10., 18.);
            p.cubic_to(8., 20., 5., 17., 7., 15.);
            p.line_to(15., 7.);
        }
        Continue => {
            path!(4,6;10,12;4,18);
            path!(12,6;18,12;12,18);
        }
        Captions => {
            path!(2,5;22,5;22,19;2,19;2,5);
            path!(10,10;7,10;7,14;10,14);
            path!(17,10;14,10;14,14;17,14);
        }
        Quest => {
            path!(3,21;3,5;10,3;14,6;21,4;21,14;14,16;10,13;3,15);
        }
        Book => {
            path!(12,7;7,5;2,5;2,18;7,18;12,20;17,18;22,18;22,5;17,5;12,7;12,20);
        }
        Wave => {
            for (x, h) in [(3, 2), (7, 6), (11, 9), (15, 4), (19, 7), (22, 2)] {
                line(&mut p, &[(x, 12 - h), (x, 12 + h)])
            }
        }
        Plug => {
            path!(8,3;8,8);
            path!(16,3;16,8);
            path!(5,8;19,8;19,11);
            p.cubic_to(19., 20., 5., 20., 5., 11.);
            p.line_to(5., 8.);
            path!(12,18;12,22);
        }
        Prompt => {
            path!(5,4;19,4;19,20;5,20;5,4);
            path!(9,9;15,9);
            path!(9,13;13,13);
        }
        Preset => {
            path!(2,8;12,3;22,8;12,13;2,8);
            path!(2,12;12,17;22,12);
            path!(2,16;12,21;22,16);
        }
        Rules => {
            path!(3,6;8,6;8,11;20,11);
            path!(16,7;20,11;16,15);
            path!(8,8;8,18;13,18);
        }
        Model => {
            path!(3,7;12,2;21,7;21,17;12,22;3,17;3,7;12,12;21,7);
            path!(12,12;12,22);
        }
        Tool => {
            path!(13,5;17,9;21,5);
            p.quad_to(23., 14., 14., 13.);
            path!(14,13;7,20;4,20;4,17;11,10);
            p.quad_to(10., 2., 19., 3.);
        }
        Values => {
            path!(9,4;6,4;6,10;3,12;6,14;6,20;9,20);
            path!(15,4;18,4;18,10;21,12;18,14;18,20;15,20);
        }
        Palette => {
            p.move_to(12., 2.);
            p.cubic_to(6., 2., 2., 6., 2., 12.);
            p.cubic_to(2., 18., 7., 22., 12., 22.);
            p.cubic_to(17., 22., 10., 15., 16., 15.);
            p.cubic_to(26., 16., 22., 2., 12., 2.);
            for (x, y) in [(7., 12.), (10., 7.5), (15.5, 8.)] {
                p.push_circle(x, y, 0.85);
            }
        }
        Text => {
            path!(4,8;4,5;20,5;20,8);
            path!(12,5;12,19);
            path!(8,19;16,19);
        }
        Check => path!(4,12;9,17;20,6),
        #[cfg(feature = "media")]
        List => {
            for y in [6, 12, 18] {
                line(&mut p, &[(4, y), (5, y)]);
                line(&mut p, &[(9, y), (20, y)]);
            }
        }
        #[cfg(feature = "media")]
        Film => {
            path!(3,5;21,5;21,19;3,19;3,5);
            path!(10,9;15,12;10,15;10,9);
        }
        #[cfg(feature = "media")]
        Music => {
            p.push_circle(6., 17., 3.);
            p.push_circle(17., 15., 3.);
            path!(9,17;9,6;20,4;20,15);
            path!(9,10;20,8);
        }
        #[cfg(feature = "media")]
        Previous => {
            path!(18,5;8,12;18,19;18,5);
            path!(5,5;5,19);
        }
        #[cfg(feature = "media")]
        Next => {
            path!(6,5;16,12;6,19;6,5);
            path!(19,5;19,19);
        }
        #[cfg(feature = "media")]
        Loop => {
            path!(3,11;3,7;20,7;16,3);
            path!(16,11;20,7);
            path!(21,13;21,17;4,17;8,21);
            path!(8,13;4,17);
        }
        #[cfg(feature = "media")]
        Shuffle => {
            path!(3,6;7,6;10,10);
            path!(3,18;7,18;16,6;21,6);
            path!(18,3;21,6;18,9);
            path!(14,15;16,18;21,18);
            path!(18,15;21,18;18,21);
        }
        #[cfg(feature = "media")]
        Fullscreen => {
            path!(4,9;4,4;9,4);
            path!(15,4;20,4;20,9);
            path!(4,15;4,20;9,20);
            path!(15,20;20,20;20,15);
        }
    }
    p
}
fn raster(id: Icon, tint: [u8; 4]) -> Handle {
    let mut pixels = Pixmap::new(72, 72).unwrap();
    let path = outline(id).finish().unwrap();
    let stroke = Stroke {
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        width: if matches!(id, Icon::Pause | Icon::More) {
            2.65
        } else {
            1.8
        },
        ..Default::default()
    };
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, tint[3]);
    pixels.stroke_path(&path, &paint, &stroke, Transform::from_scale(3., 3.), None);
    // tiny-skia stores premultiplied pixels. Iced takes straight RGBA.
    for px in pixels.data_mut().as_chunks_mut::<4>().0 {
        px[..3].copy_from_slice(&tint[..3]);
    }
    Handle::from_rgba(72, 72, pixels.take())
}
