//! Rules our screens are drawn by and Bevy's own layout does not keep.
//!
//! - A screen that is told to be as wide as the window is as wide as the window. A root's share
//!   of the window counts for nothing while Bevy looks for the least room its content takes, so a
//!   window too small for a row makes the whole screen wider, and what was centred in it leaves
//!   the window. A least size of nothing says that the share is meant.
//! - A line of words that was measured to fit is not broken. The layout measures in fractions of a
//!   pixel, rounds the box, and Bevy breaks the lines at the rounded width: words that fit with
//!   half a pixel to spare got a second line, under a box one line high.
//! - A line with no words takes no room. Bevy gives it the room of a blank in a font of its own
//!   choice, and what stands below a line that is still to be filled moves down.
//! - What does not fit a box ends where the padding begins. Bevy lets it run through the padding, and
//!   a list slides up behind the heading above it. [`FillsThePadding`] is for a box that wants that.
//! - A picture fills its box, border and padding and all: the plates and frames of our panels and
//!   buttons lie under what is in them. Bevy keeps a picture inside the padding, and in the shape
//!   it was painted in.

use bevy::ecs::entity::EntityHashSet;
use bevy::prelude::*;
use bevy::text::ComputedTextBlock;
use bevy::ui::widget::{ImageNodeSize, TextNodeFlags, TextUiReader, measure_text_system};
use bevy::ui::{ContentSize, UiSystems, VisualBox};

pub(crate) struct UiLayoutFixesPlugin;

impl Plugin for UiLayoutFixesPlugin {
    fn build(&self, app: &mut App) {
        app.register_required_components::<ImageNode, SetAside>();
        app.init_resource::<RoundedWidths>().init_resource::<Wordless>().add_systems(Last, (fill_the_border, swap_picture_sizes)).add_systems(
            PostUpdate,
            (
                (fill_the_border, swap_picture_sizes).before(UiSystems::Prepare),
                measure_new_words.after(UiSystems::Prepare).before(measure_text_system),
                give_no_words_no_room.after(measure_text_system).before(UiSystems::Layout),
                end_at_the_padding.after(UiSystems::Prepare).before(UiSystems::Layout),
                hold_screens_to_the_window.after(UiSystems::Prepare).before(UiSystems::Layout),
                lend_the_fraction.after(UiSystems::Layout).before(UiSystems::PostLayout),
                take_the_fraction_back.after(UiSystems::PostLayout),
            ),
        );
    }
}

/// Texts are left alone: their least size is the size they are measured at.
#[allow(clippy::type_complexity)]
fn hold_screens_to_the_window(mut roots: Query<&mut Node, (Without<ChildOf>, Without<Text>, Changed<Node>)>) {
    for mut root in &mut roots {
        let share = |size: Val, least: Val| matches!(size, Val::Percent(_)) && least == Val::Auto;
        if share(root.width, root.min_width) {
            root.min_width = Val::Px(0.0);
        }
        if share(root.height, root.min_height) {
            root.min_height = Val::Px(0.0);
        }
    }
}

/// A box whose content is cut off at the outer edge of its padding.
#[derive(Component)]
pub(crate) struct FillsThePadding;

/// Not a change of the layout, so none is noted.
#[allow(clippy::type_complexity)]
fn end_at_the_padding(mut boxes: Query<&mut Node, (Changed<Node>, Without<FillsThePadding>)>) {
    for mut node in &mut boxes {
        if node.overflow != Overflow::visible() {
            node.bypass_change_detection().overflow_clip_margin = OverflowClipMargin::content_box();
        }
    }
}

/// The texts that [`give_no_words_no_room`] took the room of.
#[derive(Resource, Default)]
struct Wordless(EntityHashSet);

fn wordless(words: &mut TextUiReader, text: Entity) -> bool {
    words.iter(text).all(|(_, _, part)| matches!(part, bevy::text::TextElement::Text { text: "", .. }))
}

fn give_no_words_no_room(
    mut without: ResMut<Wordless>,
    mut words: TextUiReader,
    mut texts: Query<(Entity, &mut ContentSize), (With<Text>, Changed<ComputedTextBlock>)>,
) {
    for (text, mut room) in &mut texts {
        if wordless(&mut words, text) && (without.0.insert(text) || room.is_changed()) {
            *room = ContentSize::fixed_size(Vec2::ZERO);
        }
    }
}

/// Bevy keeps in mind how large it measured a line, and not that its room was taken: words just as
/// large as the blank would get none.
fn measure_new_words(mut without: ResMut<Wordless>, mut words: TextUiReader, mut texts: Query<&mut TextNodeFlags>) {
    without.0.retain(|text| {
        let Ok(mut measured) = texts.get_mut(*text) else { return false };
        let still = wordless(&mut words, *text);
        if !still {
            *measured = TextNodeFlags::default();
        }
        still
    });
}

/// What [`lend_the_fraction`] took the place of.
#[derive(Resource, Default)]
struct RoundedWidths(Vec<(Entity, f32)>);

/// While the texts are set, a box that was rounded down is as wide as it was measured.
fn lend_the_fraction(mut rounded: ResMut<RoundedWidths>, mut texts: Query<(Entity, &mut ComputedNode), With<Text>>) {
    for (text, mut node) in &mut texts {
        if node.size.x < node.unrounded_size.x {
            rounded.0.push((text, node.size.x));
            let node = node.bypass_change_detection();
            node.size.x = node.unrounded_size.x;
        }
    }
}

fn take_the_fraction_back(mut rounded: ResMut<RoundedWidths>, mut texts: Query<&mut ComputedNode>) {
    for (text, width) in rounded.0.drain(..) {
        if let Ok(mut node) = texts.get_mut(text) {
            node.bypass_change_detection().size.x = width;
        }
    }
}

/// Runs before the layout and before the frame is drawn, for pictures that are put up in between.
#[allow(clippy::type_complexity)]
fn fill_the_border(mut pictures: Query<&mut ImageNode, Changed<ImageNode>>) {
    for mut picture in &mut pictures {
        picture.bypass_change_detection().visual_box = VisualBox::BorderBox;
    }
}

/// How large a picture is by itself, while a frame is drawn. The layout asks for it; a picture
/// drawn without it takes the shape of its box.
#[derive(Component, Default)]
struct SetAside(ImageNodeSize);

/// Sets the sizes aside at the end of a frame, and puts them back before the next layout.
fn swap_picture_sizes(mut pictures: Query<(&mut ImageNodeSize, &mut SetAside)>) {
    for (mut size, mut aside) in &mut pictures {
        std::mem::swap(size.bypass_change_detection(), &mut aside.bypass_change_detection().0);
    }
}

#[cfg(test)]
mod tests {
    use bevy::text::{LineHeight, TextLayoutInfo};

    use super::*;

    /// A line pushed up out of a list is gone before it reaches the heading over the list.
    #[test]
    fn a_list_ends_where_its_padding_begins() {
        let mut app = crate::ui_chrome_tests::ui_app(1920.0, 1080.0);
        let list = Node { padding: UiRect::all(Val::Px(20.0)), width: Val::Px(300.0), height: Val::Px(100.0), overflow: Overflow::scroll_y(), ..default() };
        let mut top = |fills: bool| {
            let list = app.world_mut().spawn(list.clone()).id();
            if fills {
                app.world_mut().entity_mut(list).insert(FillsThePadding);
            }
            let line = app.world_mut().spawn((Node { height: Val::Px(500.0), ..default() }, ChildOf(list))).id();
            (0..2).for_each(|_| app.update());
            crate::engine_helpers::clip_box(app.world().get(line).unwrap()).min.y
        };
        assert_eq!((top(false), top(true)), (20.0, 0.0));
    }

    /// A notice under a line that is still to be filled stands where that line would.
    #[test]
    fn a_line_takes_room_once_it_has_words() {
        let mut app = crate::ui_chrome_tests::ui_app(1920.0, 1080.0);
        app.add_plugins(crate::ui_font::UiFontPlugin { choice: crate::ui_font::load_ui_font(None) });
        let page = app.world_mut().spawn(Node { flex_direction: FlexDirection::Column, ..default() }).id();
        let line = app.world_mut().spawn((Text::default(), TextLayout::no_wrap(), ChildOf(page))).id();
        let notice = app.world_mut().spawn((Text::new("Rejoin available"), ChildOf(page))).id();
        let top = |app: &mut App| {
            (0..3).for_each(|_| app.update());
            let middle = app.world().get::<UiGlobalTransform>(notice).unwrap().translation;
            (middle - app.world().get::<ComputedNode>(notice).unwrap().size / 2.0).y
        };
        assert_eq!(top(&mut app), 0.0);

        // A blank that is just as large as Bevy takes no words to be.
        let blank = app.world().get::<TextLayoutInfo>(line).unwrap().size;
        assert!(blank.y > 0.0, "Bevy's own size for no words: {blank}");
        app.world_mut().entity_mut(line).insert((
            Text::new(" "),
            TextFont { font_size: FontSize::Px(16.0), ..default() },
            LineHeight::Px(blank.y),
        ));
        assert_eq!(top(&mut app), blank.y);
        app.world_mut().get_mut::<Text>(line).unwrap().0.clear();
        assert_eq!(top(&mut app), 0.0, "and none when the words are gone");
    }
}
