//! A status badge in a sidebar row's ⋮ slot.
//!
//! Every sidebar row keeps a slot on its right for the ⋮ menu, which only
//! appears while the row is hovered (see `widgets::with_row_menu`). Rather
//! than leave that slot empty, a worktree row shows its session or agent
//! badge there, and the ⋮ takes its place while the pointer is over the row
//! or its menu is open, so the two never draw on top of each other.
//!
//! iced's `hover` can only draw something *while* hovered; this is the
//! opposite (draw *unless* hovered), so it's a small custom widget. Like a
//! React component that renders `{!hovered && badge}`, except iced widgets
//! read the cursor while drawing instead of keeping hover in state.

use super::Message;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::widget::container;
use iced::{Element, Event, Fill, Length, Point, Rectangle, Renderer, Size, Theme, Vector, mouse};

/// The ⋮ trigger's width and its inset from the row's right edge
/// (`row_menu` and `widgets::with_row_menu`), so the badge sits where the ⋮
/// will appear.
const SLOT_WIDTH: f32 = 22.0;
const SLOT_INSET: f32 = 3.0;

/// Shows `badge` in `row`'s ⋮ slot whenever the ⋮ itself isn't showing.
/// `row` is the whole row, already wrapped by `with_row_menu`; it must keep
/// the slot clear (a 22px space at its right end) so the name never runs
/// under the badge.
pub(super) fn with_badge<'a>(
    row: impl Into<Element<'a, Message>>,
    badge: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(RowBadge {
        row: row.into(),
        badge: container(badge).center_x(SLOT_WIDTH).center_y(Fill).into(),
    })
}

struct RowBadge<'a> {
    row: Element<'a, Message>,
    badge: Element<'a, Message>,
}

/// Whether the row's ⋮ menu is open, recorded when iced asks for overlays so
/// `draw` (which only gets `&Tree`) can keep the badge hidden meanwhile.
#[derive(Default)]
struct State {
    menu_open: bool,
}

impl Widget<Message, Theme, Renderer> for RowBadge<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.row), Tree::new(&self.badge)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.row, &self.badge]);
    }

    fn size(&self) -> Size<Length> {
        self.row.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.row.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let row = self
            .row
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        let size = row.size();
        let badge = self
            .badge
            .as_widget_mut()
            .layout(
                &mut tree.children[1],
                renderer,
                &layout::Limits::new(Size::ZERO, Size::new(SLOT_WIDTH, size.height)),
            )
            .move_to(Point::new(
                (size.width - SLOT_INSET - SLOT_WIDTH).max(0.0),
                0.0,
            ));
        layout::Node::with_children(size, vec![row, badge])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(row_layout) = layout.children().next() {
            self.row.as_widget_mut().operate(
                &mut tree.children[0],
                row_layout,
                renderer,
                operation,
            );
        }
    }

    // The badge is decoration: events, the cursor and overlays all belong to
    // the row underneath it.
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Some(row_layout) = layout.children().next() {
            self.row.as_widget_mut().update(
                &mut tree.children[0],
                event,
                row_layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        layout
            .children()
            .next()
            .map_or(mouse::Interaction::None, |row_layout| {
                self.row.as_widget().mouse_interaction(
                    &tree.children[0],
                    row_layout,
                    cursor,
                    viewport,
                    renderer,
                )
            })
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let mut children = layout.children();
        let (Some(row_layout), Some(badge_layout)) = (children.next(), children.next()) else {
            return;
        };
        self.row.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            row_layout,
            cursor,
            viewport,
        );
        // Same test `hover` uses to show the ⋮, so exactly one of them draws.
        let menu_showing =
            cursor.is_over(layout.bounds()) || tree.state.downcast_ref::<State>().menu_open;
        if !menu_showing {
            self.badge.as_widget().draw(
                &tree.children[1],
                renderer,
                theme,
                style,
                badge_layout,
                cursor,
                viewport,
            );
        }
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        // Destructuring borrows the state and the children separately, so the
        // flag can be written while the row's overlay borrows its subtree.
        let Tree {
            state, children, ..
        } = tree;
        let row_layout = layout.children().next()?;
        let menu = self.row.as_widget_mut().overlay(
            &mut children[0],
            row_layout,
            renderer,
            viewport,
            translation,
        );
        state.downcast_mut::<State>().menu_open = menu.is_some();
        menu
    }
}
