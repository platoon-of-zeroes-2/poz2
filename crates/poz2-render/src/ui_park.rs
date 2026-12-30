//! Milestone 83: hidden UI screens cost nothing per frame.
//!
//! Measured on Langres (`--fps-bench`, cargo feature `trace`): the UI tree held 7250
//! nodes, 5200 of them in screens that were not shown (the lobby alone 3650, the
//! post-game screen 830, the options and keybind sheets). Bevy walks every UI root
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
//! How the parking node stays out of every pass (`bevy_ui`):
//!
//! - The passes start from the UI roots, `(With<Node>, Without<ChildOf>)`. The parking
//!   node has a parent ([`UiParkingLot::top`], an entity with no `Node`), so it is no
//!   root, and that parent is no UI node, so no walk starts there either.
//! - The parking node keeps `Node` (a parked root's parent must be a UI node, or
//!   `ui_layout_system` warns about a broken hierarchy) but not `ComputedNode`, which
//!   keeps it out of the layout's own child bookkeeping.
//! - A root is parked only after the layout that laid it out as hidden (all sizes zero),
//!   so nothing of it is drawn while it is parked.
//!
//! What a parked screen misses, and [`unpark_shown_ui_roots`] makes up for by marking its
//! nodes and texts as changed when it opens:
//!
//! - The UI scale. Only the layout walk writes a node's scale factor, but `text_system`
//!   shapes every changed text, parked or not, at the factor its node has. When `UiScale`
//!   changed under a parked screen, its texts were measured at the new scale and then shaped
//!   into the same buffer at the old one. On opening, a label whose width the layout settles
//!   got the height of the old, smaller line, and the text at its new size did not fit: no
//!   glyph of it was drawn (the Options and Hotkeys windows at 4K).
//! - Its styles, when no UI root at all was shown for a while: the layout then resets every
//!   node to the default style, and puts back only the nodes that change.
//! - What was hung into it. The layout learns of a node's new children on its walk from the
//!   roots, in the very frame they are new: a screen that was put up hidden opened as an empty
//!   box.
//!
//! Every node has its camera and its scale from its root ([`Inherited`]). The parking node
//! hands on those of the main view, so that nothing changes in a screen that comes or goes:
//! taking them off its thousands of nodes and putting them back would hold up the frame.

use crate::ui_button::Interaction;
use bevy::app::{Inherited, Propagate};
use bevy::prelude::*;
use bevy::ui::{ComputedUiRenderTargetInfo, ComputedUiTargetCamera, UiSystems, UiTargetCamera};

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
                unpark_shown_ui_roots.before(UiSystems::Prepare),
                show_the_lot_the_view.after(UiSystems::Prepare).before(UiSystems::Propagate),
                park_hidden_ui_roots.after(UiSystems::Stack),
            ),
        );
    }
}

/// Spawn the parking lot: a plain, visible parent and under it a `Display::None` node
/// without `ComputedNode`.
pub fn spawn_parking_lot(world: &mut World) -> UiParkingLot {
    let top = world.spawn(Visibility::Visible).id();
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
    roots: Query<(Entity, &Node, &ComputedNode), (Without<ChildOf>, Without<NeverParkUi>)>,
    children: Query<&Children>,
    mut interactions: Query<&mut Interaction>,
) {
    for (root, node, computed) in &roots {
        if may_park(node.display, computed.size()) {
            // The focus pass never visits a parked node again, so a button hidden under the
            // pointer would stay hovered for good and keep the mouse from the battlefield.
            for entity in std::iter::once(root).chain(children.iter_descendants(root)) {
                if let Ok(mut interaction) = interactions.get_mut(entity) {
                    interaction.set_if_neq(Interaction::None);
                }
            }
            commands.entity(lot.node).add_child(root);
            commands.entity(root).insert(ParkedUiRoot);
        }
    }
}

/// What a parked screen would have from its own root: the camera of the main view and its scale.
#[allow(clippy::type_complexity)]
fn show_the_lot_the_view(
    mut commands: Commands,
    lot: Res<UiParkingLot>,
    roots: Query<
        (&Propagate<ComputedUiTargetCamera>, &Propagate<ComputedUiRenderTargetInfo>),
        (With<Node>, Without<ChildOf>, Without<UiTargetCamera>),
    >,
    now: Query<(&Inherited<ComputedUiTargetCamera>, &Inherited<ComputedUiRenderTargetInfo>)>,
) {
    let Some((camera, view)) = roots.iter().next() else { return };
    if now.get(lot.node).is_ok_and(|(had, was)| had.0 == camera.0 && was.0 == view.0) {
        return;
    }
    commands.entity(lot.node).insert((Inherited(camera.0), Inherited(view.0)));
}

/// Before layout: a parked root that is shown again is a root again, and everything in it is
/// laid out anew (what a parked screen misses: see the module's notes).
pub fn unpark_shown_ui_roots(
    mut commands: Commands,
    parked: Query<Entity, With<ParkedUiRoot>>,
    mut children: Query<&mut Children>,
    mut nodes: Query<(&mut Node, Option<&mut TextLayout>)>,
) {
    for root in &parked {
        if nodes.get(root).is_ok_and(|(node, _)| node.display == Display::None) {
            continue;
        }
        commands.entity(root).remove::<ChildOf>().remove::<ParkedUiRoot>();
        let mut next = vec![root];
        while let Some(entity) = next.pop() {
            if let Ok(mut hung) = children.get_mut(entity) {
                hung.set_changed();
                next.extend(hung.iter());
            }
            let Ok((mut node, text)) = nodes.get_mut(entity) else { continue };
            node.set_changed();
            if let Some(mut text) = text {
                text.set_changed();
            }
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
        let mut q = app.world_mut().query_filtered::<Entity, (With<Node>, Without<ChildOf>)>();
        let mut roots: Vec<Entity> = q.iter(app.world()).collect();
        roots.sort();
        roots
    }

    #[test]
    fn m83_the_parking_node_is_no_ui_root_and_takes_no_part_in_layout() {
        let (mut app, lot) = app();
        app.update();
        assert!(app.world().get::<Node>(lot.top).is_none(), "the top is no UI node");
        assert_eq!(app.world().get::<ChildOf>(lot.node).map(|p| p.parent()), Some(lot.top));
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
        assert_eq!(app.world().get::<ChildOf>(lobby).map(|p| p.parent()), Some(lot.node));
        assert!(app.world().get::<ParkedUiRoot>(lobby).is_some());
        assert_eq!(app.world().get::<Children>(lobby).map(|c| c.len()), Some(40), "the screen keeps its children");

        // Shown: a root again in the same frame, before layout runs.
        app.world_mut().get_mut::<Node>(lobby).unwrap().display = Display::Flex;
        app.update();
        assert!(app.world().get::<ChildOf>(lobby).is_none());
        assert!(app.world().get::<ParkedUiRoot>(lobby).is_none());
        let mut expected = vec![hud, lobby];
        expected.sort();
        assert_eq!(ui_roots(&mut app), expected);

        // Hidden again: parked again.
        app.world_mut().get_mut::<Node>(lobby).unwrap().display = Display::None;
        app.update();
        assert_eq!(ui_roots(&mut app), vec![hud]);
    }

    /// Every text of a screen that opens is laid out anew, however deep it is; a screen that
    /// stays hidden, or shown, costs nothing.
    #[test]
    fn a_screen_that_opens_has_its_texts_laid_out_anew() {
        #[derive(Resource, Default)]
        struct Anew(Vec<Entity>);
        let (mut app, _) = app();
        app.init_resource::<Anew>().add_systems(
            Update,
            (|texts: Query<Entity, Changed<TextLayout>>, mut anew: ResMut<Anew>| anew.0 = texts.iter().collect())
                .after(unpark_shown_ui_roots)
                .before(park_hidden_ui_roots),
        );
        let text = |app: &mut App, root: Entity| {
            let label = app.world_mut().spawn(Text::new("label")).id();
            let row = app.world_mut().spawn(Node::default()).add_child(label).id();
            app.world_mut().entity_mut(root).add_child(row);
            label
        };
        let sheet = screen(&mut app, Display::None, 1);
        let other = screen(&mut app, Display::None, 1);
        let (label, _) = (text(&mut app, sheet), text(&mut app, other));
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(app.world().resource::<Anew>().0, [], "hidden");
        app.world_mut().get_mut::<Node>(sheet).unwrap().display = Display::Flex;
        app.update();
        assert_eq!(app.world().resource::<Anew>().0, [label], "it opens");
        app.update();
        assert_eq!(app.world().resource::<Anew>().0, [], "it stays open");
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
        assert!(app.world().get::<ChildOf>(sheet).is_none());
        assert!(app.world().get::<ParkedUiRoot>(sheet).is_none());
    }

    #[test]
    fn m83_a_despawned_parked_screen_leaves_the_lot_clean() {
        let (mut app, lot) = app();
        let sheet = screen(&mut app, Display::None, 5);
        app.update();
        assert_eq!(app.world().get::<Children>(lot.node).map(|c| c.len()), Some(1));
        app.world_mut().entity_mut(sheet).despawn();
        app.update();
        assert!(app.world().get::<Children>(lot.node).is_none_or(|c| c.is_empty()));
    }
}
