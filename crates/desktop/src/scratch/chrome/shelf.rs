//! Slide only the floating controls. Keep their child tree (caret,
//! undo, picker state) and the deck's layout stable through idle periods.
use super::super::{Element, Input, Renderer, Theme};
use iced_wgpu::core::{
    Clipboard, Event, Layout, Length, Rectangle, Shell, Size, Vector, Widget, layout, mouse,
    overlay, renderer,
    widget::{Operation, Tree},
};
type View<'a> = Element<'a, Input, Theme, Renderer>;
pub(in crate::scratch) enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}
pub(in crate::scratch) fn shelf<'a>(
    edge: Edge,
    inset: f32,
    child: impl Into<View<'a>>,
) -> View<'a> {
    Element::new(Shelf {
        child: child.into(),
        edge,
        inset,
    })
}
struct Shelf<'a> {
    edge: Edge,
    inset: f32,
    child: View<'a>,
}
impl Widget<Input, Theme, Renderer> for Shelf<'_> {
    fn size(&self) -> Size<Length> {
        self.child.as_widget().size()
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.child)]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.child));
    }
    fn layout(&mut self, tree: &mut Tree, r: &Renderer, limits: &layout::Limits) -> layout::Node {
        let inner = self
            .child
            .as_widget_mut()
            .layout(&mut tree.children[0], r, limits);
        let size = inner.size();
        let x = (size.width + 40.) * self.inset;
        let y = (size.height + 40.) * self.inset;
        let offset = match self.edge {
            Edge::Top => Vector::new(0., -y),
            Edge::Bottom => Vector::new(0., y),
            Edge::Left => Vector::new(-x, 0.),
            Edge::Right => Vector::new(x, 0.),
        };
        layout::Node::with_children(size, vec![inner.translate(offset)])
    }
    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        r: &Renderer,
        op: &mut dyn Operation,
    ) {
        self.child.as_widget_mut().operate(
            &mut tree.children[0],
            layout.children().next().unwrap(),
            r,
            op,
        )
    }
    fn draw(
        &self,
        tree: &Tree,
        r: &mut Renderer,
        t: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        view: &Rectangle,
    ) {
        if self.inset < 1. {
            self.child.as_widget().draw(
                &tree.children[0],
                r,
                t,
                style,
                layout.children().next().unwrap(),
                cursor,
                view,
            )
        }
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        r: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Input>,
        view: &Rectangle,
    ) {
        if self.inset < 1.
            || matches!(
                event,
                Event::Keyboard(_)
                    | Event::InputMethod(_)
                    | Event::Window(iced_wgpu::core::window::Event::Unfocused)
            )
        {
            self.child.as_widget_mut().update(
                &mut tree.children[0],
                event,
                layout.children().next().unwrap(),
                cursor,
                r,
                clipboard,
                shell,
                view,
            );
        }
    }
    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        view: &Rectangle,
        r: &Renderer,
    ) -> mouse::Interaction {
        if self.inset >= 1. {
            return mouse::Interaction::None;
        }
        self.child.as_widget().mouse_interaction(
            &tree.children[0],
            layout.children().next().unwrap(),
            cursor,
            view,
            r,
        )
    }
    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        r: &Renderer,
        view: &Rectangle,
        offset: Vector,
    ) -> Option<overlay::Element<'a, Input, Theme, Renderer>> {
        if self.inset >= 1. {
            return None;
        }
        self.child.as_widget_mut().overlay(
            &mut tree.children[0],
            layout.children().next().unwrap(),
            r,
            view,
            offset,
        )
    }
}
