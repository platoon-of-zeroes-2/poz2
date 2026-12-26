//! The cover shield beside an infantry squad's overhead banner: green in heavy cover, yellow
//! in light cover, red on an open road, and none in the open or on a vehicle. It is the
//! shield of the squad's card, so a colorblind palette recolours both alike.

use bevy::prelude::*;
use poz2_sim::SquadId;

use crate::gui::{self, UiIconBank};
use crate::input::PlayerControlState;
use crate::ice_surface::SurfaceHeight;
use crate::{RtsCamera, SimResource, accessibility};

/// The cover shield of one squad's banner.
#[derive(Component)]
pub(crate) struct OverheadCoverShield {
    pub(crate) squad_id: SquadId,
}

/// Its size, and its corner measured from the banner shield's: at the left shoulder, clear of
/// a selected banner's gold frame, over the capture spin. As on the squad cards it is about
/// half as wide as the shield it belongs to.
pub(crate) const COVER_SHIELD_PX: f32 = 15.0;
pub(crate) const COVER_SHIELD_AT: Vec2 = Vec2::new(-19.0, 0.0);

/// Hang a hidden cover shield on the banner shield `parent` is building.
pub(crate) fn spawn_overhead_cover(parent: &mut ChildBuilder, squad_id: SquadId) {
    parent
        .spawn((
            ImageNode::default(),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(COVER_SHIELD_AT.x),
                top: Val::Px(COVER_SHIELD_AT.y),
                width: Val::Px(COVER_SHIELD_PX),
                height: Val::Px(COVER_SHIELD_PX),
                display: Display::None,
                ..default()
            },
            PickingBehavior::IGNORE,
            OverheadCoverShield { squad_id },
        ))
        .with_children(|badge| accessibility::spawn_cover_mark(badge, squad_id));
}

/// Show each squad's cover as it is now. The banner itself hides squads out of sight; the
/// shield fades with it over distance.
pub(crate) fn sync_overhead_cover(
    sim: Res<SimResource>,
    ctrl: Res<PlayerControlState>,
    icons: Res<UiIconBank>,
    cameras: Query<&GlobalTransform, With<RtsCamera>>,
    mut badges: Query<(&OverheadCoverShield, &mut Node, &mut ImageNode)>,
) {
    let eye = cameras.get_single().ok().map(GlobalTransform::translation);
    for (badge, mut node, mut image) in &mut badges {
        let shown = sim.world.squads.get(&badge.squad_id).and_then(|sq| {
            let shield = gui::squad_cover_shield(sq)?;
            Some((sq, shield.color, gui::cover_shield_image(&icons, shield)?))
        });
        let display = if shown.is_some() { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
        let Some((sq, color, art)) = shown else { continue };
        let alpha = eye.map_or(1.0, |eye| {
            let at = Vec3::new(sq.x, sim.world.surface_at(sq.x, sq.z), sq.z);
            gui::decorator_alpha(eye.distance(at), ctrl.selected.contains(&sq.id))
        });
        let color = color.with_alpha(alpha);
        if image.color != color {
            image.color = color;
        }
        if image.image != art {
            image.image = art;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accessibility::{ColorPalette, with_palette};
    use crate::gui::CoverTier;
    use poz2_sim::{CoverLevel, SquadRole};

    /// What squad `id`'s banner shows: its colour, or nothing.
    fn shown(world: &mut World, id: SquadId) -> Option<Color> {
        world.run_system_cached(sync_overhead_cover).unwrap();
        let mut badges = world.query::<(&OverheadCoverShield, &Node, &ImageNode)>();
        let (_, node, image) = badges.iter(world).find(|(b, ..)| b.squad_id == id).unwrap();
        (node.display == Display::Flex).then_some(image.color)
    }

    fn stage() -> (World, SquadId) {
        let mut sim = crate::attack_stance::tests::world();
        let id = sim.spawn_squad(0, SquadRole::LineInfantry).expect("a section");
        let mut world = World::new();
        world.insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(sim));
        world.init_resource::<PlayerControlState>();
        let handles = [(gui::COVER_ICON_HEAVY.to_string(), Handle::default())].into();
        world.insert_resource(UiIconBank { handles });
        world.commands().spawn(Node::default()).with_children(|p| spawn_overhead_cover(p, id));
        world.flush();
        (world, id)
    }

    fn stand_in(world: &mut World, id: SquadId, tier: CoverTier) {
        let mut sim = world.resource_mut::<SimResource>();
        let sq = sim.world.squads.get_mut(&id).unwrap();
        sq.negative_cover = tier == CoverTier::Negative;
        sq.cover = match tier {
            CoverTier::Heavy => CoverLevel::Heavy,
            CoverTier::Light => CoverLevel::Light,
            CoverTier::Open | CoverTier::Negative => CoverLevel::Open,
        };
    }

    #[test]
    fn the_banner_shield_follows_the_squads_cover_live() {
        let (mut world, id) = stage();
        assert_eq!(shown(&mut world, id), None, "nothing in the open");
        stand_in(&mut world, id, CoverTier::Heavy);
        let green = shown(&mut world, id).unwrap().to_srgba();
        assert!(green.green > 0.9 && green.red < 0.5, "{green:?}");
        stand_in(&mut world, id, CoverTier::Light);
        let yellow = shown(&mut world, id).unwrap().to_srgba();
        assert!(yellow.green > 0.8 && yellow.red > 0.9 && yellow.blue < 0.4, "{yellow:?}");
        stand_in(&mut world, id, CoverTier::Negative);
        let red = shown(&mut world, id).unwrap().to_srgba();
        assert!(red.red > 0.9 && red.green < 0.3, "{red:?}");
        stand_in(&mut world, id, CoverTier::Open);
        assert_eq!(shown(&mut world, id), None, "and it goes with the cover");
        // A vehicle takes no cover.
        stand_in(&mut world, id, CoverTier::Heavy);
        world.resource_mut::<SimResource>().world.squads.get_mut(&id).unwrap().role = SquadRole::LightTank;
        assert_eq!(shown(&mut world, id), None);
    }

    #[test]
    fn the_banner_shield_wears_the_chosen_palette() {
        let (mut world, id) = stage();
        for palette in ColorPalette::ALL.into_iter().filter(|p| *p != ColorPalette::Default) {
            for tier in [CoverTier::Heavy, CoverTier::Light, CoverTier::Negative] {
                stand_in(&mut world, id, tier);
                let (got, want) =
                    with_palette(palette, || (shown(&mut world, id), accessibility::cover_color(tier)));
                assert_eq!(got, want, "{palette:?} {tier:?}");
            }
        }
    }

    #[test]
    fn the_banner_shield_sits_beside_the_banner_and_over_nothing() {
        let (side, ..) = crate::select_frame_insets(false);
        assert!(COVER_SHIELD_AT.x + COVER_SHIELD_PX <= -side, "clear of the selection frame");
        assert!(COVER_SHIELD_AT.y + COVER_SHIELD_PX <= crate::OVERHEAD_CAPTURE_BADGE_TOP_PX);
        assert!((0.4..=0.55).contains(&(COVER_SHIELD_PX / crate::OVERHEAD_SHIELD_PX.0)));
    }
}
