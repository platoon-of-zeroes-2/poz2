//! What Bevy's UI passes may leave out in a frame that changed nothing they read. A match shows
//! some two thousand nodes, and each pass goes over all of them.

use bevy::picking::PickingSystems;
use bevy::prelude::*;
use bevy::ui::{ComputedStackIndex, UiSystems};

/// The order of the nodes is sorted out again only after something it is made of has changed, and
/// nobody asks for Bevy's picking: every button here goes by its `Interaction`.
pub(crate) struct UiRestPlugin;

impl Plugin for UiRestPlugin {
    fn build(&self, app: &mut App) {
        app.configure_sets(PostUpdate, UiSystems::Stack.run_if(the_order_may_differ))
            .configure_sets(PreUpdate, PickingSystems::Backend.run_if(|| false));
    }
}

/// Something new in what `ui_stack_system` reads: the trees, and the depths given to nodes.
type NewInTheOrder = (
    With<ComputedStackIndex>,
    Or<(Added<ComputedStackIndex>, Changed<Children>, Changed<ChildOf>, Changed<ZIndex>, Changed<GlobalZIndex>)>,
);

fn the_order_may_differ(
    new: Query<(), NewInTheOrder>,
    mut nodes: RemovedComponents<ComputedStackIndex>,
    mut parents: RemovedComponents<Children>,
    mut children: RemovedComponents<ChildOf>,
    mut depths: RemovedComponents<ZIndex>,
    mut layers: RemovedComponents<GlobalZIndex>,
) -> bool {
    let gone = [
        nodes.read().count(),
        parents.read().count(),
        children.read().count(),
        depths.read().count(),
        layers.read().count(),
    ];
    gone.iter().any(|&n| n > 0) || !new.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ui::UiStack;

    /// Bevy's interface without a window or a graphics card.
    fn ui(app: &mut App) {
        app.add_plugins((
            MinimalPlugins,
            bevy::transform::TransformPlugin,
            AssetPlugin::default(),
            bevy::input::InputPlugin,
            WindowPlugin { primary_window: None, exit_condition: bevy::window::ExitCondition::DontExit, ..default() },
            bevy::image::ImagePlugin::default(),
            bevy::image::TextureAtlasPlugin,
            bevy::text::TextPlugin,
            bevy::picking::DefaultPickingPlugins,
            bevy::ui::UiPlugin,
        ));
    }

    /// The order after each kind of change is the order Bevy works out on its own.
    #[test]
    fn the_order_is_bevys_after_every_change() {
        let app = |rests: bool| {
            let mut app = App::new();
            app.add_plugins(ui);
            if rests {
                app.add_plugins(UiRestPlugin);
            }
            app
        };
        let (mut rests, mut always) = (app(true), app(false));
        let mut step = |change: &dyn Fn(&mut World) -> Vec<Entity>| {
            let (a, b) = (change(rests.world_mut()), change(always.world_mut()));
            assert_eq!(a, b, "the two worlds hand out the same entities");
            for _ in 0..2 {
                rests.update();
                always.update();
                let order = |app: &App| app.world().resource::<UiStack>().uinodes.clone();
                assert_eq!(order(&rests), order(&always));
            }
            a
        };
        let made = step(&|w| {
            let a = w.spawn(Node::default()).id();
            w.spawn((Node::default(), ChildOf(a)));
            w.spawn((Node::default(), ZIndex(-1), ChildOf(a)));
            vec![a, w.spawn(Node::default()).id(), w.spawn(Node::default()).id()]
        });
        let [a, b, c] = made[..] else { unreachable!() };
        step(&|w| vec![w.entity_mut(a).insert(GlobalZIndex(3)).id()]);
        step(&|w| vec![w.entity_mut(c).insert(ZIndex(2)).id()]);
        step(&|w| vec![w.entity_mut(b).insert(ChildOf(a)).id()]);
        step(&|w| vec![w.entity_mut(a).remove::<GlobalZIndex>().id()]);
        step(&|w| vec![w.entity_mut(b).remove::<ChildOf>().id()]);
        step(&|w| {
            w.entity_mut(c).despawn();
            vec![]
        });
        step(&|w| vec![w.spawn((Node::default(), GlobalZIndex(-1))).id()]);
    }

    /// A frame with no change leaves the order alone.
    #[test]
    fn a_still_frame_does_no_work() {
        let mut app = App::new();
        app.add_plugins(ui).add_plugins(UiRestPlugin);
        let sorted = |app: &App| app.world().get_resource_ref::<UiStack>().unwrap().last_changed();
        app.world_mut().spawn(Node::default());
        app.update();
        let first = sorted(&app);
        app.update();
        assert_eq!(sorted(&app), first, "it was sorted out again");
        app.world_mut().spawn(Node::default());
        app.update();
        assert_ne!(sorted(&app), first);
        assert_eq!(app.world().resource::<UiStack>().uinodes.len(), 2);
    }
}
