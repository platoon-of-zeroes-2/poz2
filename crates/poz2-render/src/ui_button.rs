//! The buttons of the interface: a marker, and what the pointer does to it.
//!
//! Bevy 0.20 deprecates its own `Button` and the name `Interaction` for the headless widgets
//! of `bevy_ui_widgets`, which work by observers. Every screen here polls: a button is
//! [`Interaction::Pressed`] from the frame the mouse goes down on it. `bevy_ui` still works that
//! out each frame for the component under its new name, so the component stays Bevy's and the
//! marker is ours, with what a screen reader is told about it.

use bevy::a11y::AccessibilityNode;
use accesskit::{Node as Accessible, Role};
use bevy::prelude::{App, Changed, Children, Commands, Component, Entity, Node, Plugin, PostUpdate, Query, Text};
use bevy::ui::FocusPolicy;

/// What the pointer does to a box: pressed, over it or neither. Kept by `bevy::ui::ui_focus_system`.
pub use bevy::ui::DeprecatedInteraction as Interaction;

/// A box that can be pressed.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[require(Node, FocusPolicy::Block, Interaction)]
pub struct Button;

/// Tells screen readers of every new [`Button`], under the words on it.
pub struct ButtonPlugin;

impl Plugin for ButtonPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, name_new_buttons);
    }
}

fn name_new_buttons(
    mut commands: Commands,
    mut buttons: Query<(Entity, Option<&mut AccessibilityNode>, Option<&Children>), Changed<Button>>,
    texts: Query<&Text>,
) {
    for (button, known, children) in &mut buttons {
        let mut words = children.into_iter().flatten().filter_map(|child| texts.get(*child).ok()).map(|text| text.0.as_str());
        // The last caption names it, as Bevy's own did.
        let label = words.next_back();
        let describe = |node: &mut Accessible| {
            node.set_role(Role::Button);
            match label {
                Some(label) => node.set_label(label),
                None => node.clear_label(),
            }
        };
        if let Some(mut known) = known {
            describe(&mut known);
        } else {
            let mut node = Accessible::new(Role::Button);
            describe(&mut node);
            commands.entity(button).try_insert(AccessibilityNode::from(node));
        }
    }
}
