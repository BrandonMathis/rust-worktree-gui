//! Adds pointer drag-and-drop to a column of sidebar items: the projects, and
//! the worktree rows inside each expanded project.

use super::Message;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::widget::Column;
use iced::{Color, Element, Event, Fill, Length, Point, Rectangle, Renderer, Size, Theme, Vector};
use iced::{keyboard, mouse, window};
use std::collections::BTreeMap;

/// Leftmost part of a project header, reserved for the drag grip.
pub(super) const GRIP_WIDTH: u32 = 22;
/// Rightmost part of a worktree row, where its ⋮ menu appears on hover. A
/// press there never starts a drag.
const ROW_MENU_WIDTH: f32 = 28.0;
/// How far a pressed row must move before it is dragged rather than clicked.
const DRAG_THRESHOLD: f32 = 4.0;
/// Thickness of the insertion line, which is also the gap the list leaves
/// between and around its items so the line has room.
pub(super) const LINE_HEIGHT: f32 = 2.0;

/// Which part of an item starts a drag. Either way it is the item's first
/// child (a project's header, a worktree's row), so controls that follow it,
/// such as a rename field, never do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Grab {
    /// Only the grip at the left edge; a press there drags at once.
    Grip,
    /// The whole row except its ⋮ menu. A press still clicks the row, unless
    /// the pointer moves [`DRAG_THRESHOLD`] before it is released.
    Row,
}

/// Where a dragged item was dropped: before an item, or after the last one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Slot<K> {
    Before(K),
    After(K),
}

/// Wraps `items` (each with a stable key) in a column whose items can be
/// dragged into a new order. A drop publishes `on_drop(source, slot)`; the
/// app decides what to save, and the view shows the new order on its next
/// render. `K` is the key type: `ProjectId` for projects, the worktree's
/// path for worktrees.
pub(super) fn reorderable<'a, K>(
    items: Vec<(K, Element<'a, Message>)>,
    grab: Grab,
    on_drop: impl Fn(K, Slot<K>) -> Message + 'a,
    accent: Color,
) -> Element<'a, Message>
where
    // `'static` lets the key live in the widget tree's type-tagged state.
    K: Clone + Ord + 'static,
{
    let (ids, items) = items.into_iter().unzip();
    Element::new(Reorderable {
        ids,
        column: Column::from_vec(items)
            .width(Fill)
            .spacing(LINE_HEIGHT)
            .padding(iced::padding::top(LINE_HEIGHT).bottom(LINE_HEIGHT)),
        grab,
        on_drop: Box::new(on_drop),
        accent,
    })
}

struct Reorderable<'a, K> {
    ids: Vec<K>,
    column: Column<'a, Message>,
    grab: Grab,
    on_drop: Box<dyn Fn(K, Slot<K>) -> Message + 'a>,
    accent: Color,
}

/// What the pointer is doing with the list, kept in the widget tree between
/// renders (like a component's `useState`).
enum Drag<K> {
    Idle,
    /// A row was pressed but hasn't moved far enough to be dragged yet.
    Pressed {
        id: K,
        origin: Point,
    },
    Dragging(K),
    /// A row drag was cancelled before the button came up. The release that
    /// follows must not click the row it started on.
    Cancelled,
}

impl<K> Drag<K> {
    fn dragging(&self) -> Option<&K> {
        match self {
            Self::Dragging(id) => Some(id),
            _ => None,
        }
    }

    /// Whether the items below should not see the pointer: they shouldn't
    /// hover, show tooltips or click while something is dragged.
    fn hides_cursor(&self) -> bool {
        matches!(self, Self::Dragging(_) | Self::Cancelled)
    }
}

struct State<K> {
    ids: Vec<K>,
    drag: Drag<K>,
}

impl<K: Clone + Ord> Reorderable<'_, K> {
    fn grab_at(&self, layout: Layout<'_>, cursor: mouse::Cursor, viewport: Rectangle) -> Option<K> {
        let point = cursor.position_over(viewport)?;
        self.ids
            .iter()
            .zip(layout.children())
            .find_map(|(id, item)| {
                let mut handle = item.children().next()?.bounds();
                match self.grab {
                    Grab::Grip => handle.width = GRIP_WIDTH as f32,
                    Grab::Row => handle.width -= ROW_MENU_WIDTH,
                }
                handle.contains(point).then(|| id.clone())
            })
    }

    /// Find the insertion gap using whole items (a project with its worktrees).
    /// The scrollable supplies the cursor and viewport in the same coordinates as the content.
    fn drop_slot(
        &self,
        source: &K,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: Rectangle,
    ) -> Option<(Slot<K>, f32)> {
        let point = cursor.position_over(viewport)?;
        let bounds = layout.bounds();
        if point.x < bounds.x || point.x >= bounds.x + bounds.width {
            return None;
        }
        let source_index = self.ids.iter().position(|id| id == source)?;
        let (index, line_y) = layout
            .children()
            .enumerate()
            .map(|(i, item)| (i, item.bounds()))
            .find(|(_, item)| point.y < item.center_y())
            .map_or(
                (self.ids.len(), bounds.y + bounds.height - LINE_HEIGHT),
                |(i, item)| (i, item.y - LINE_HEIGHT),
            );
        if index == source_index || index == source_index + 1 {
            return None;
        }
        let slot = match self.ids.get(index) {
            Some(id) => Slot::Before(id.clone()),
            None => Slot::After(self.ids.last()?.clone()),
        };
        Some((slot, line_y))
    }
}

impl<K: Clone + Ord + 'static> Widget<Message, Theme, Renderer> for Reorderable<'_, K> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State<K>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            ids: self.ids.clone(),
            drag: Drag::<K>::Idle,
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(
            &self.column as &dyn Widget<Message, Theme, Renderer>,
        )]
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State<K>>();
        let column = &mut tree.children[0];
        if state.ids != self.ids {
            // Columns diff by position. Keep focus and other local widget state with
            // the item that moved, rather than with the old slot in the list.
            let mut old = state
                .ids
                .iter()
                .cloned()
                .zip(std::mem::take(&mut column.children))
                .collect::<BTreeMap<_, _>>();
            column.children = self
                .ids
                .iter()
                .map(|id| old.remove(id).unwrap_or_else(Tree::empty))
                .collect();
            state.ids.clone_from(&self.ids);
            let gone = match &state.drag {
                Drag::Pressed { id, .. } | Drag::Dragging(id) => !self.ids.contains(id),
                _ => false,
            };
            if gone {
                state.drag = Drag::Idle;
            }
        }
        column.diff(&self.column as &dyn Widget<Message, Theme, Renderer>);
    }

    fn size(&self) -> Size<Length> {
        self.column.size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.column.layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.column
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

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
        let state = tree.state.downcast_mut::<State<K>>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                state.drag = Drag::Idle;
                if self.ids.len() > 1
                    && !shell.is_event_captured()
                    && let Some(id) = self.grab_at(layout, cursor, *viewport)
                {
                    match self.grab {
                        Grab::Grip => {
                            state.drag = Drag::Dragging(id);
                            shell.capture_event();
                            shell.request_redraw();
                            return;
                        }
                        // The row's button still gets the press, so a
                        // release without a drag clicks it as usual.
                        Grab::Row => {
                            if let Some(origin) = cursor.position() {
                                state.drag = Drag::Pressed { id, origin };
                            }
                        }
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                match std::mem::replace(&mut state.drag, Drag::Idle) {
                    Drag::Dragging(source) => {
                        if let Some((slot, _)) = self.drop_slot(&source, layout, cursor, *viewport)
                        {
                            shell.publish((self.on_drop)(source, slot));
                        }
                    }
                    Drag::Cancelled => {}
                    Drag::Idle | Drag::Pressed { .. } => {
                        self.column.update(
                            &mut tree.children[0],
                            event,
                            layout,
                            cursor,
                            renderer,
                            clipboard,
                            shell,
                            viewport,
                        );
                        return;
                    }
                }
                // A row pressed before its drag lets go without clicking:
                // the levitating cursor is over nothing.
                self.column.update(
                    &mut tree.children[0],
                    event,
                    layout,
                    cursor.levitate(),
                    renderer,
                    clipboard,
                    shell,
                    viewport,
                );
                shell.capture_event();
                shell.request_redraw();
                return;
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) => match state.drag {
                Drag::Dragging(_) => {
                    state.drag = self.cancelled();
                    shell.capture_event();
                    shell.request_redraw();
                    return;
                }
                Drag::Pressed { .. } => state.drag = Drag::Idle,
                Drag::Idle | Drag::Cancelled => {}
            },
            Event::Window(window::Event::Unfocused) | Event::Mouse(mouse::Event::CursorLeft) => {
                match state.drag {
                    Drag::Dragging(_) => {
                        state.drag = self.cancelled();
                        shell.request_redraw();
                    }
                    Drag::Pressed { .. } => state.drag = Drag::Idle,
                    Drag::Idle | Drag::Cancelled => {}
                }
            }
            // Measure the movement with `cursor`, as the press was. The event
            // carries the position in the window, but the scrollable around
            // the list shifts `cursor` by how far it is scrolled, so the two
            // differ in a scrolled list and every click there looked like a
            // drag. `land` keeps the position readable once the pointer has
            // left the list.
            Event::Mouse(mouse::Event::CursorMoved { .. }) => match &state.drag {
                Drag::Pressed { id, origin }
                    if cursor
                        .land()
                        .position()
                        .is_some_and(|point| origin.distance(point) > DRAG_THRESHOLD) =>
                {
                    state.drag = Drag::Dragging(id.clone());
                    shell.request_redraw();
                }
                Drag::Dragging(_) => shell.request_redraw(),
                _ => {}
            },
            _ => {}
        }
        // Wheel events still reach the scrollable. Other controls don't
        // hover under the drag, and never see a grip's press/release.
        let cursor = if state.drag.hides_cursor() {
            cursor.levitate()
        } else {
            cursor
        };
        self.column.update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State<K>>();
        if state.drag.dragging().is_some() && cursor.is_over(*viewport) {
            mouse::Interaction::Grabbing
        } else if self.grab == Grab::Grip
            && self.ids.len() > 1
            && self.grab_at(layout, cursor, *viewport).is_some()
        {
            mouse::Interaction::Grab
        } else {
            self.column
                .mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
        }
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
        use iced::advanced::Renderer as _;

        let drag = &tree.state.downcast_ref::<State<K>>().drag;
        self.column.draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            if drag.hides_cursor() {
                cursor.levitate()
            } else {
                cursor
            },
            viewport,
        );
        if let Some((_, line_y)) = drag
            .dragging()
            .and_then(|source| self.drop_slot(source, layout, cursor, *viewport))
        {
            let bounds = layout.bounds();
            // A scroll position may clip part of an expanded group. In that case
            // show the insertion line at the visible edge of the viewport.
            if viewport.height >= LINE_HEIGHT {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: bounds.x,
                            y: line_y.clamp(viewport.y, viewport.y + viewport.height - LINE_HEIGHT),
                            width: bounds.width,
                            height: LINE_HEIGHT,
                        },
                        border: iced::border::rounded(1),
                        ..Default::default()
                    },
                    self.accent,
                );
            }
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
        self.column.overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<K> Reorderable<'_, K> {
    /// The state after a drag is cancelled. A row's button saw the press, so
    /// its release must be swallowed; a grip's press never reached anything.
    fn cancelled(&self) -> Drag<K> {
        match self.grab {
            Grab::Grip => Drag::Idle,
            Grab::Row => Drag::Cancelled,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ProjectId;
    use iced::advanced::renderer::Headless;
    use iced::widget::{Space, button, column, scrollable};
    use iced::{Font, Point};

    /// Lays `content` out in a 192×180 scrollable and returns a function that
    /// sends it an event with the cursor at (x, y) and returns what it published.
    fn harness<'a>(
        content: Element<'a, Message>,
    ) -> impl FnMut(Event, f32, f32) -> Vec<Message> + 'a {
        let renderer = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(Renderer::new(Font::DEFAULT, 13.into(), Some("tiny-skia")))
            .unwrap();
        let mut list: Element<'_, Message> = scrollable(content).width(Fill).height(Fill).into();
        let viewport = Rectangle::with_size(Size::new(192.0, 180.0));
        let mut tree = Tree::new(list.as_widget());
        let node = list.as_widget_mut().layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, viewport.size()),
        );
        // `move` hands ownership of the widget and its state to the closure.
        move |event: Event, x, y| {
            let mut messages = Vec::new();
            list.as_widget_mut().update(
                &mut tree,
                &event,
                Layout::new(&node),
                mouse::Cursor::Available(Point::new(x, y)),
                &renderer,
                &mut iced::advanced::clipboard::Null,
                &mut Shell::new(&mut messages),
                &viewport,
            );
            messages
        }
    }

    #[test]
    fn dragging_a_project_only_reorders_on_a_valid_drop() {
        let [first, second, third, last] = [ProjectId(1), ProjectId(2), ProjectId(3), ProjectId(4)];
        let header = |id| {
            button(Space::new())
                .height(24)
                .width(Fill)
                .on_press(Message::ToggleProject(id))
        };
        let projects = vec![
            (
                first,
                column![header(first), Space::new().height(64)].into(),
            ),
            (second, column![header(second)].into()),
            (third, column![header(third)].into()),
            (last, column![header(last), Space::new().height(90)].into()),
        ];
        let mut send = harness(reorderable(
            projects,
            Grab::Grip,
            |source, slot| Message::ReorderProject {
                source,
                before: match slot {
                    Slot::Before(id) => Some(id),
                    Slot::After(_) => None,
                },
            },
            Color::WHITE,
        ));
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));

        // A click on the header still toggles; a click on the grip does neither.
        assert!(send(press.clone(), 50.0, 100.0).is_empty());
        assert!(
            matches!(&send(release.clone(), 50.0, 100.0)[..], [Message::ToggleProject(id)] if *id == second)
        );
        assert!(send(press.clone(), 10.0, 125.0).is_empty());
        assert!(send(release.clone(), 10.0, 125.0).is_empty());

        // The upper half of an expanded group's worktree area belongs before
        // that group, not before or after one of its individual worktrees.
        assert!(send(press.clone(), 10.0, 125.0).is_empty());
        assert!(
            matches!(&send(release.clone(), 50.0, 34.0)[..], [Message::ReorderProject { source, before: Some(before) }] if *source == third && *before == first)
        );
        assert!(send(press.clone(), 10.0, 100.0).is_empty());
        assert!(send(release.clone(), 210.0, 30.0).is_empty());

        let escape = keyboard::Key::Named(keyboard::key::Named::Escape);
        assert!(send(press.clone(), 10.0, 100.0).is_empty());
        assert!(
            send(
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: escape.clone(),
                    modified_key: escape,
                    physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Escape),
                    location: keyboard::Location::Standard,
                    modifiers: keyboard::Modifiers::empty(),
                    text: None,
                    repeat: false,
                }),
                10.0,
                32.0
            )
            .is_empty()
        );
        assert!(send(release.clone(), 10.0, 32.0).is_empty());

        // Scroll while holding the grip to reach the end of a list that
        // doesn't fit on screen. The drop uses the new scroll position.
        assert!(send(press, 10.0, 100.0).is_empty());
        assert!(
            send(
                Event::Mouse(mouse::Event::WheelScrolled {
                    delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -100.0 },
                }),
                50.0,
                169.0,
            )
            .is_empty()
        );
        assert!(
            matches!(&send(release, 50.0, 169.0)[..], [Message::ReorderProject { source, before: None }] if *source == second)
        );
    }

    #[test]
    fn a_worktree_row_clicks_unless_it_is_dragged_past_the_threshold() {
        use std::path::PathBuf;

        let project = ProjectId(1);
        let [a, b, c] = ["/a", "/b", "/c"].map(PathBuf::from);
        // Rows are 24px tall below the 2px padding, 2px apart: a is at y 2–26
        // (center 14), b at 28–52 (40) and c at 54–78 (66).
        let row = |path: &PathBuf| {
            column![
                button(Space::new())
                    .height(24)
                    .width(Fill)
                    .on_press(Message::SelectWorktree(project, path.clone()))
            ]
            .into()
        };
        let rows = [&a, &b, &c].map(|path| (path.clone(), row(path)));
        let mut send = harness(reorderable(
            rows.into(),
            Grab::Row,
            move |source, slot| Message::ReorderWorktree {
                project,
                source,
                slot,
            },
            Color::WHITE,
        ));
        let press = || Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let release = || Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        let moved = |x, y| {
            Event::Mouse(mouse::Event::CursorMoved {
                position: Point::new(x, y),
            })
        };
        let selected = |messages: &[Message], path: &PathBuf| matches!(messages, [Message::SelectWorktree(_, selected)] if selected == path);
        let dropped = |messages: &[Message], source: &PathBuf, slot: Slot<PathBuf>| matches!(messages, [Message::ReorderWorktree { source: s, slot: d, .. }] if s == source && *d == slot);

        // A click, or a press that wobbles less than the threshold, selects.
        send(press(), 50.0, 14.0);
        assert!(selected(&send(release(), 50.0, 14.0), &a));
        send(press(), 50.0, 40.0);
        send(moved(52.0, 42.0), 52.0, 42.0);
        assert!(selected(&send(release(), 52.0, 42.0), &b));

        // A drag moves the row, and doesn't also select it.
        send(press(), 50.0, 14.0);
        send(moved(50.0, 70.0), 50.0, 70.0);
        assert!(dropped(
            &send(release(), 50.0, 70.0),
            &a,
            Slot::After(c.clone())
        ));
        send(press(), 50.0, 66.0);
        send(moved(50.0, 10.0), 50.0, 10.0);
        assert!(dropped(
            &send(release(), 50.0, 10.0),
            &c,
            Slot::Before(a.clone())
        ));

        // Dropping back in its own slot does nothing at all.
        send(press(), 50.0, 40.0);
        send(moved(50.0, 20.0), 50.0, 20.0);
        assert!(send(release(), 50.0, 20.0).is_empty());

        // Escape cancels the drag, and the release that follows doesn't click.
        let escape = keyboard::Key::Named(keyboard::key::Named::Escape);
        send(press(), 50.0, 14.0);
        send(moved(50.0, 70.0), 50.0, 70.0);
        send(
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: escape.clone(),
                modified_key: escape,
                physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Escape),
                location: keyboard::Location::Standard,
                modifiers: keyboard::Modifiers::empty(),
                text: None,
                repeat: false,
            }),
            50.0,
            70.0,
        );
        send(moved(50.0, 14.0), 50.0, 14.0);
        assert!(send(release(), 50.0, 14.0).is_empty());

        // The right edge belongs to the row's ⋮ menu and never starts a drag.
        send(press(), 180.0, 14.0);
        send(moved(180.0, 70.0), 180.0, 70.0);
        assert!(send(release(), 180.0, 70.0).is_empty());
        send(press(), 180.0, 14.0);
        assert!(selected(&send(release(), 180.0, 14.0), &a));
    }

    #[test]
    fn a_row_in_a_scrolled_list_still_clicks() {
        use std::path::PathBuf;

        let project = ProjectId(1);
        // Twelve 24px rows don't fit in the 180px harness, so the list scrolls.
        let paths: Vec<PathBuf> = (0..12).map(|n| PathBuf::from(format!("/{n}"))).collect();
        let rows = paths
            .iter()
            .map(|path| {
                let row = button(Space::new())
                    .height(24)
                    .width(Fill)
                    .on_press(Message::SelectWorktree(project, path.clone()));
                (path.clone(), column![row].into())
            })
            .collect();
        let mut send = harness(reorderable(
            rows,
            Grab::Row,
            move |source, slot| Message::ReorderWorktree {
                project,
                source,
                slot,
            },
            Color::WHITE,
        ));
        let press = || Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let release = || Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        // The event carries the pointer's position in the window, as the real
        // runtime sends it, whatever the scroll position.
        let moved = |x, y| {
            Event::Mouse(mouse::Event::CursorMoved {
                position: Point::new(x, y),
            })
        };
        send(
            Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -78.0 },
            }),
            50.0,
            40.0,
        );

        // Scrolled 78px, row 4 is at y 28–52. macOS reports the pointer's
        // position again before the release, even when it hasn't moved.
        send(press(), 50.0, 40.0);
        send(moved(50.0, 40.0), 50.0, 40.0);
        let clicked = send(release(), 50.0, 40.0);
        assert!(
            matches!(&clicked[..], [Message::SelectWorktree(_, path)] if *path == paths[4]),
            "{clicked:?}"
        );

        // A real drag there still moves the row: y 100 is the lower half of
        // row 6, so it lands before row 7.
        send(press(), 50.0, 40.0);
        send(moved(50.0, 100.0), 50.0, 100.0);
        let dropped = send(release(), 50.0, 100.0);
        assert!(
            matches!(&dropped[..], [Message::ReorderWorktree { source, slot, .. }]
                if *source == paths[4] && *slot == Slot::Before(paths[7].clone())),
            "{dropped:?}"
        );
    }
}
