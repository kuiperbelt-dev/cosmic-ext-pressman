//! A column whose rows keep their widget state, the keyboard's focus above all, by key: rows that
//! come, go or change places take it with them. iced's own keyed column follows a row only when
//! one is taken off the top, and in libcosmic it can panic when rows of different shapes move.

use cosmic::iced::core::widget::{Operation, Tree, tree};
use cosmic::iced::core::{
    Clipboard, Event, Layout, Length, Rectangle, Shell, Size, Vector, Widget, layout, mouse,
    overlay, renderer,
};
use cosmic::widget::Column;
use cosmic::{Element, Renderer, Theme};

pub struct ByKey<'a, Message> {
    keys: Vec<i32>,
    content: Element<'a, Message>,
}

#[derive(Default)]
struct Keys(Vec<i32>);

/// `rows` as a column of the width given; a key is that of the row at its place.
pub fn column<'a, Message: 'a>(
    rows: Vec<(i32, Element<'a, Message>)>,
    width: Length,
) -> Element<'a, Message> {
    let (keys, rows): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
    Element::new(ByKey {
        keys,
        content: Column::with_children(rows).width(width).into(),
    })
}

/// Puts what was kept for the keys `old` in the places of the keys `new`. A key that is new gets
/// nothing, which the diff that follows fills.
fn rearrange<T: Default>(kept: &mut Vec<T>, old: &[i32], new: &[i32]) {
    let mut before: Vec<Option<(i32, T)>> =
        old.iter().copied().zip(kept.drain(..)).map(Some).collect();
    kept.extend(new.iter().map(|key| {
        before
            .iter_mut()
            .find(|b| b.as_ref().is_some_and(|(k, _)| k == key))
            .and_then(Option::take)
            .map_or_else(T::default, |(_, t)| t)
    }));
}

/// A place in the tree with nothing in it yet.
struct Place(Tree);

impl Default for Place {
    fn default() -> Self {
        Place(Tree::empty())
    }
}

impl<Message> Widget<Message, Theme, Renderer> for ByKey<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Keys>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Keys(self.keys.clone()))
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&mut self, tree: &mut Tree) {
        let keys = &mut tree.state.downcast_mut::<Keys>().0;
        if *keys != self.keys {
            if let Some(column) = tree.children.first_mut() {
                let mut places: Vec<Place> = column.children.drain(..).map(Place).collect();
                rearrange(&mut places, keys, &self.keys);
                column.children = places.into_iter().map(|p| p.0).collect();
            }
            keys.clone_from(&self.keys);
        }
        tree.diff_children(std::slice::from_mut(&mut self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let content = self.content.as_widget_mut();
        content.layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let content = self.content.as_widget_mut();
        content.operate(&mut tree.children[0], layout, renderer, operation);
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
        self.content.as_widget_mut().update(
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
        let content = self.content.as_widget();
        content.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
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
        let content = self.content.as_widget();
        content.draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let content = self.content.as_widget_mut();
        content.overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::rearrange;

    #[test]
    fn what_is_kept_goes_with_its_key() {
        let after = |new: &[i32]| {
            let mut kept = vec!["a", "b", "c"];
            rearrange(&mut kept, &[1, 2, 3], new);
            kept
        };
        // Gone from the top, the middle and the end.
        assert_eq!(after(&[2, 3]), ["b", "c"]);
        assert_eq!(after(&[1, 3]), ["a", "c"]);
        assert_eq!(after(&[1, 2]), ["a", "b"]);
        // Moved, and new ones between.
        assert_eq!(after(&[3, 1, 2]), ["c", "a", "b"]);
        assert_eq!(after(&[1, 0, 2, 4, 3]), ["a", "", "b", "", "c"]);
    }
}
