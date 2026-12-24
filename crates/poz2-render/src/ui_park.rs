//! Milestone 83: hidden UI screens cost nothing per frame.
//!
//! Measured on Langres (`--fps-bench`, cargo feature `trace`): the UI tree held 7250
//! nodes, 5200 of them in screens that were not shown (the lobby alone 3650, the
//! post-game screen 830, the options and keybind sheets). Bevy 0.15 walks every UI root
//! and all its children each frame, shown or not, in four passes: layout geometry
//! (`ui_layout_system`), clipping, stacking and the target camera. Those four took
//! about 3.3 ms of an 8 ms frame.
//!
//! A screen hidden with `Display::None` is therefore "parked": its root is made a child
//! of a parking node that no UI pass reaches, so the walks start only from the screens
//! that are shown. The moment a parked root's `display` is anything but `None` it is a
//! root again, before that frame's layout. Nothing else about the screen changes: its
//! entities, components and Taffy nodes all stay, so the code that shows and hides
//! screens by writing `Node::display` needs no change.
//!
//! How the parking node stays out of every pass (Bevy 0.15 `bevy_ui`):
//!
//! - The passes start from the UI roots, `(With<Node>, Without<Parent>)`. The parking
//!   node has a parent ([`UiParkingLot::top`], an entity with no `Node`), so it is no
//!   root, and that parent is no UI node, so no walk starts there either.
//! - The parking node keeps `Node` (a parked root's parent must be a UI node, or
//!   `ui_layout_system` warns about a broken hierarchy) but not `ComputedNode`, which
//!   keeps it out of the layout's own child bookkeeping.
//! - A root is parked only after the layout that laid it out as hidden (all sizes zero),
//!   so nothing of it is drawn while it is parked.

use bevy::prelude::*;
use bevy::ui::UiSystem;

/// A UI root that is hidden (`Display::None`) and parked under [`UiParkingLot::node`].
#[derive(Component)]
pub struct ParkedUiRoot;

/// Never park this root. For a root that must stay a root while hidden.
#[derive(Component)]
pub struct NeverParkUi;

/// Where hidden UI roots are kept.
#[derive(Resource, Clone, Copy)]
pub struct UiParkingLot {
    /// Plain entity (no `Node`): the parent that makes [`Self::node`] unreachable.
    #[allow(dead_code)]
    pub top: Entity,
    /// The UI node the hidden roots are children of.
    pub node: Entity,
}

/// Parks hidden UI screens and returns them when they are shown.
pub struct UiParkPlugin;

impl Plugin for UiParkPlugin {
    fn build(&self, app: &mut App) {
        let lot = spawn_parking_lot(app.world_mut());
        app.insert_resource(lot).add_systems(
            PostUpdate,
            (
                unpark_shown_ui_roots.before(UiSystem::Prepare),
                park_hidden_ui_roots.after(UiSystem::Stack),
            ),
        );
    }
}

/// Spawn the parking lot: a plain, visible parent and under it a `Display::None` node
/// without `ComputedNode`.
pub fn spawn_parking_lot(world: &mut World) -> UiParkingLot {
    let top = world.spawn((Transform::default(), Visibility::Visible)).id();
    let node = world
        .spawn(Node { display: Display::None, ..default() })
        .remove::<ComputedNode>()
        .id();
    world.entity_mut(top).add_child(node);
    UiParkingLot { top, node }
}

/// Whether a root with this `display` and laid-out `size` may be parked: hidden, and
/// already laid out as hidden (a hidden node's size is zero), so none of it is on screen.
pub fn may_park(display: Display, size: Vec2) -> bool {
    display == Display::None && size == Vec2::ZERO
}

/// After layout: every hidden UI root goes to the parking lot.
#[allow(clippy::type_complexity)]
pub fn park_hidden_ui_roots(
    mut commands: Commands,
    lot: Res<UiParkingLot>,
    roots: Query<(Entity, &Node, &ComputedNode), (Without<Parent>, Without<NeverParkUi>)>,
) {
    for (root, node, computed) in &roots {
        if may_park(node.display, computed.size()) {
            commands.entity(lot.node).add_child(root);
            commands.entity(root).insert(ParkedUiRoot);
        }
    }
}

/// Before layout: a parked root that is shown again is a root again.
pub fn unpark_shown_ui_roots(
    mut commands: Commands,
    parked: Query<(Entity, &Node), With<ParkedUiRoot>>,
) {
    for (root, node) in &parked {
        if node.display != Display::None {
            commands.entity(root).remove_parent().remove::<ParkedUiRoot>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> (App, UiParkingLot) {
        let mut app = App::new();
        let lot = spawn_parking_lot(app.world_mut());
        app.insert_resource(lot)
            .add_systems(Update, (unpark_shown_ui_roots, park_hidden_ui_roots).chain());
        (app, lot)
    }

    fn screen(app: &mut App, display: Display, children: usize) -> Entity {
        let root = app.world_mut().spawn(Node { display, ..default() }).id();
        for _ in 0..children {
            let child = app.world_mut().spawn(Node::default()).id();
            app.world_mut().entity_mut(root).add_child(child);
        }
        root
    }

    fn ui_roots(app: &mut App) -> Vec<Entity> {
        let mut q = app.world_mut().query_filtered::<Entity, (With<Node>, Without<Parent>)>();
        let mut roots: Vec<Entity> = q.iter(app.world()).collect();
        roots.sort();
        roots
    }

    #[test]
    fn m83_the_parking_node_is_no_ui_root_and_takes_no_part_in_layout() {
        let (mut app, lot) = app();
        app.update();
        assert!(app.world().get::<Node>(lot.top).is_none(), "the top is no UI node");
        assert_eq!(app.world().get::<Parent>(lot.node).map(|p| p.get()), Some(lot.top));
        assert!(app.world().get::<Node>(lot.node).is_some(), "a parked root's parent is a UI node");
        assert!(app.world().get::<ComputedNode>(lot.node).is_none(), "outside the layout's child bookkeeping");
        assert!(ui_roots(&mut app).is_empty(), "no UI pass starts at the parking lot");
    }

    #[test]
    fn m83_a_hidden_screen_is_parked_and_a_shown_one_is_a_root_again() {
        let (mut app, lot) = app();
        let hud = screen(&mut app, Display::Flex, 3);
        let lobby = screen(&mut app, Display::None, 40);
        app.update();
        assert_eq!(ui_roots(&mut app), vec![hud], "only the shown screen is walked");
        assert_eq!(app.world().get::<Parent>(lobby).map(|p| p.get()), Some(lot.node));
        assert!(app.world().get::<ParkedUiRoot>(lobby).is_some());
        assert_eq!(app.world().get::<Children>(lobby).map(|c| c.len()), Some(40), "the screen keeps its children");

        // Shown: a root again in the same frame, before layout runs.
        app.world_mut().get_mut::<Node>(lobby).unwrap().display = Display::Flex;
        app.update();
        assert!(app.world().get::<Parent>(lobby).is_none());
        assert!(app.world().get::<ParkedUiRoot>(lobby).is_none());
        let mut expected = vec![hud, lobby];
        expected.sort();
        assert_eq!(ui_roots(&mut app), expected);

        // Hidden again: parked again.
        app.world_mut().get_mut::<Node>(lobby).unwrap().display = Display::None;
        app.update();
        assert_eq!(ui_roots(&mut app), vec![hud]);
    }

    #[test]
    fn m83_a_hidden_screen_still_on_screen_is_not_parked_until_it_is_laid_out_hidden() {
        // Hidden this frame but the layout has not zeroed its size yet: parking it now
        // would leave its last picture on screen.
        assert!(!may_park(Display::None, Vec2::new(1440.0, 900.0)));
        assert!(may_park(Display::None, Vec2::ZERO));
        assert!(!may_park(Display::Flex, Vec2::ZERO), "a shown screen with no size yet stays a root");
        assert!(!may_park(Display::Grid, Vec2::ZERO));
    }

    #[test]
    fn m83_a_root_marked_never_park_stays_a_root_while_hidden() {
        let (mut app, _) = app();
        let sheet = screen(&mut app, Display::None, 2);
        app.world_mut().entity_mut(sheet).insert(NeverParkUi);
        app.update();
        assert!(app.world().get::<Parent>(sheet).is_none());
        assert!(app.world().get::<ParkedUiRoot>(sheet).is_none());
    }

    #[test]
    fn m83_a_despawned_parked_screen_leaves_the_lot_clean() {
        let (mut app, lot) = app();
        let sheet = screen(&mut app, Display::None, 5);
        app.update();
        assert_eq!(app.world().get::<Children>(lot.node).map(|c| c.len()), Some(1));
        app.world_mut().entity_mut(sheet).despawn_recursive();
        app.update();
        assert!(app.world().get::<Children>(lot.node).is_none_or(|c| c.is_empty()));
    }
}
