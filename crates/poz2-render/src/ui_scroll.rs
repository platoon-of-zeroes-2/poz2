//! A list that was sent past its end stands at its end.
//!
//! Bevy draws such a list at its end and leaves the number where it was sent: a wheel that was
//! turned on at the bottom has to be turned back as far before anything moves, and nobody who
//! reads the number knows what is in view. Our screens jump to the last line by sending a list
//! very far, and go on from there.

use bevy::prelude::*;
use bevy::ui::{OverflowAxis, UiSystems};

pub(crate) struct UiScrollPlugin;

impl Plugin for UiScrollPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, (stop_at_the_end, move_thumbs).chain().after(UiSystems::Layout));
        #[cfg(any(test, debug_assertions))]
        app.add_systems(PostUpdate, crate::engine_helpers::find_texts_with_a_least_size.before(UiSystems::Layout));
    }
}

#[allow(clippy::type_complexity)]
fn stop_at_the_end(
    mut lists: Query<(&mut ScrollPosition, &ComputedNode, &Node), Or<(Changed<ScrollPosition>, Changed<ComputedNode>)>>,
) {
    for (mut sent, laid_out, node) in &mut lists {
        let scale = laid_out.inverse_scale_factor();
        let mut stands = sent.0;
        for (axis, overflow) in [node.overflow.x, node.overflow.y].into_iter().enumerate() {
            // The layout drops what is less than a pixel. What is off by more is past an end.
            let off = (sent.0[axis] - laid_out.scroll_position[axis] * scale) / scale;
            if overflow == OverflowAxis::Scroll && !(-0.1..1.1).contains(&off) {
                stands[axis] = laid_out.scroll_position[axis] * scale;
            }
        }
        if stands != sent.0 {
            sent.0 = stands;
        }
    }
}

/// Beside a list that scrolls, as its next sibling: how far, while there is more than fits.
#[derive(Component)]
pub(crate) struct ScrollThumb;

/// A longer list has a shorter thumb, but never one too short to see.
const LEAST_THUMB: f32 = 28.0;

/// Top and height of the thumb of a list `view` high that is `at` its way down `content`.
fn thumb(view: f32, content: f32, at: f32) -> Option<(f32, f32)> {
    let hidden = content - view;
    if view <= 0.0 || hidden <= 1.0 {
        return None;
    }
    let height = (view * view / content).max(LEAST_THUMB).min(view);
    Some(((view - height) * (at / hidden).clamp(0.0, 1.0), height))
}

fn move_thumbs(
    mut thumbs: Query<(&mut Node, &ChildOf), With<ScrollThumb>>,
    parents: Query<&Children>,
    lists: Query<&ComputedNode, With<ScrollPosition>>,
) {
    for (mut node, parent) in &mut thumbs {
        let Some(list) = parents.get(parent.parent()).ok().and_then(|all| all.iter().find_map(|e| lists.get(e).ok())) else { continue };
        let k = list.inverse_scale_factor();
        let stands = thumb(list.size().y * k, list.content_size().y * k, list.scroll_position.y * k);
        crate::lobby::set_display(&mut node, stands.is_some());
        if let Some((top, height)) = stands
            && (node.top, node.height) != (Val::Px(top), Val::Px(height))
        {
            (node.top, node.height) = (Val::Px(top), Val::Px(height));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thumb_is_there_only_while_a_list_is_longer_than_its_room() {
        assert_eq!(thumb(400.0, 400.0, 0.0), None);
        assert_eq!(thumb(0.0, 400.0, 0.0), None);
        assert_eq!(thumb(400.0, 800.0, 0.0), Some((0.0, 200.0)));
        assert_eq!(thumb(400.0, 800.0, 400.0), Some((200.0, 200.0)), "at the end it touches the end");
        assert_eq!(thumb(400.0, 1.0e6, 0.0), Some((0.0, LEAST_THUMB)));
    }
}
