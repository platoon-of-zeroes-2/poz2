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
        app.add_systems(PostUpdate, stop_at_the_end.after(UiSystems::Layout));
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
