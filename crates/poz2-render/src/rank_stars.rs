//! #92: one, two or three golden stars that rise over a squad when it gains a rank, in place of
//! the words "VETERANCY 2". They hang on the squad's own overhead badge, so they follow it and
//! hide in the fog with it.

use std::collections::HashMap;

use bevy::prelude::*;
use poz2_sim::{SIM_DT, SimWorld, SquadId};

use crate::gui::{UiIconBank, VET_STAR_ICON};
use crate::lobby::GameOptions;
use crate::{OverheadHealthBarUi, SimPoseInterpolation, SimResource, VET_STAR_GOLD};

const STAR_PX: f32 = 22.0;
const STAR_GAP_PX: f32 = 2.0;
const MAX_STARS: u8 = 3;
/// Width of the row the stars are centred in, and of the badge below it.
const ROW_PX: f32 = 80.0;
const BADGE_PX: f32 = 45.0;
const RISE_PX: f32 = 28.0;
/// As long as a battle ticker lives.
const LIFE_SECS: f32 = 1.75;
/// A longer step (ticks) between two looks was a seek, not a moment that passed.
const WATCHED_GAP_TICKS: u64 = 40;

#[derive(Component)]
pub(crate) struct RankStars {
    squad: SquadId,
    born: u64,
}

#[derive(Default)]
pub(crate) struct RankWatch {
    tick: Option<u64>,
    ranks: HashMap<SquadId, u8>,
}

impl RankWatch {
    /// Squads that ranked up since the last look, with the rank reached.
    fn promoted(&mut self, world: &SimWorld) -> Vec<(SquadId, u8)> {
        if self.tick == Some(world.tick) {
            return Vec::new();
        }
        let last = self.tick.replace(world.tick);
        let watched = last.and_then(|t| world.tick.checked_sub(t)).is_some_and(|t| t <= WATCHED_GAP_TICKS);
        let now = world.squads.iter().filter(|(_, s)| s.models > 0).map(|(&id, s)| (id, s.vet_level)).collect();
        let was = std::mem::replace(&mut self.ranks, now);
        if !watched {
            return Vec::new();
        }
        world
            .squads
            .iter()
            .filter(|(id, s)| s.models > 0 && was.get(id).is_some_and(|&r| s.vet_level > r))
            .map(|(&id, s)| (id, s.vet_level))
            .collect()
    }
}

/// Height above the badge (px) and opacity, `p` of the way through.
fn rise(p: f32) -> (f32, f32) {
    let p = p.clamp(0.0, 1.0);
    (RISE_PX * (1.0 - (1.0 - p).powi(2)), ((1.0 - p) / 0.3).min(1.0))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_rank_stars(
    mut commands: Commands,
    sim: Res<SimResource>,
    options: Option<Res<GameOptions>>,
    icons: Res<UiIconBank>,
    interp: Res<SimPoseInterpolation>,
    mut watch: Local<RankWatch>,
    roots: Query<(Entity, &OverheadHealthBarUi)>,
    mut rising: Query<(Entity, &RankStars, &mut Node, &Children)>,
    mut images: Query<&mut ImageNode>,
) {
    let promoted = watch.promoted(&sim.world);
    for (row, stars, mut node, kids) in &mut rising {
        // The sim ticks 8 times a second: the frame's share of the tick keeps the rise smooth.
        let ticks = sim.world.tick.saturating_sub(stars.born) as f32 + interp.alpha;
        let p = ticks * SIM_DT / LIFE_SECS;
        if p >= 1.0 || promoted.iter().any(|(id, _)| *id == stars.squad) {
            commands.entity(row).despawn_recursive();
            continue;
        }
        let (up, alpha) = rise(p);
        node.top = Val::Px(-(STAR_PX + 4.0) - up);
        for kid in kids {
            if let Ok(mut img) = images.get_mut(*kid) {
                img.color = VET_STAR_GOLD.with_alpha(alpha);
            }
        }
    }
    if !options.is_none_or(|o| o.xp_kickers) {
        return;
    }
    let Some(star) = icons.get(VET_STAR_ICON) else { return };
    for (squad, rank) in promoted {
        let Some((root, _)) = roots.iter().find(|(_, r)| r.squad_id == squad) else { continue };
        commands.entity(root).with_children(|parent| {
            parent.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px((BADGE_PX - ROW_PX) * 0.5),
                    width: Val::Px(ROW_PX),
                    top: Val::Px(-(STAR_PX + 4.0)),
                    justify_content: JustifyContent::Center,
                    column_gap: Val::Px(STAR_GAP_PX),
                    ..default()
                },
                PickingBehavior::IGNORE,
                RankStars { squad, born: sim.world.tick },
            )).with_children(|row| {
                for _ in 0..rank.clamp(1, MAX_STARS) {
                    row.spawn((
                        ImageNode::new(star.clone()).with_color(VET_STAR_GOLD),
                        Node { width: Val::Px(STAR_PX), height: Val::Px(STAR_PX), ..default() },
                        PickingBehavior::IGNORE,
                    ));
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_sim::SquadRole;

    /// The rows of stars on the field: how many stars, how far above the badge, how opaque.
    fn rows(world: &mut World) -> Vec<(usize, f32, f32)> {
        let kids: Vec<(f32, Vec<Entity>)> = world
            .query_filtered::<(&Node, &Children), With<RankStars>>()
            .iter(world)
            .map(|(n, c)| (if let Val::Px(top) = n.top { -top } else { f32::NAN }, c.to_vec()))
            .collect();
        kids.into_iter()
            .map(|(up, kids)| {
                let alpha = world.get::<ImageNode>(kids[0]).expect("a star").color.alpha();
                (kids.len(), up, alpha)
            })
            .collect()
    }

    #[test]
    fn a_squad_that_ranks_up_gets_that_many_rising_stars() {
        let mut w = crate::m20_replay_tests::flat_world(5);
        let id = w.spawn_squad(0, SquadRole::LineInfantry).expect("squad");
        w.tick = 100;
        let mut world = World::new();
        world.insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(w));
        world.insert_resource(SimPoseInterpolation::default());
        world.insert_resource(UiIconBank {
            handles: HashMap::from([(VET_STAR_ICON.to_string(), Handle::weak_from_u128(92))]),
        });
        world.spawn((Node::default(), OverheadHealthBarUi { squad_id: id }));
        let mut looks = Schedule::default();
        looks.add_systems(sync_rank_stars);
        let mut look = |world: &mut World, ticks: i64, rank: u8| {
            let sim = &mut world.resource_mut::<SimResource>().world;
            sim.tick = sim.tick.saturating_add_signed(ticks);
            sim.squads.get_mut(&id).unwrap().vet_level = rank;
            looks.run(world);
            rows(world)
        };
        assert!(look(&mut world, 0, 0).is_empty(), "the first look only learns");
        for rank in 1..=3u8 {
            let born = look(&mut world, 1, rank);
            assert_eq!(born.len(), 1, "rank {rank}");
            assert_eq!(born[0].0, usize::from(rank));
            let mid = look(&mut world, 5, rank);
            assert!(mid[0].1 > born[0].1 + 8.0, "it rises: {born:?} {mid:?}");
            let late = look(&mut world, 7, rank);
            assert!(late[0].1 > mid[0].1 && late[0].2 < 1.0, "and fades: {late:?}");
            assert!(look(&mut world, 3, rank).is_empty(), "then it is gone");
        }
        // A replay that is wound on or back shows no ranks of the skipped time.
        look(&mut world, 1, 0);
        assert!(look(&mut world, WATCHED_GAP_TICKS as i64 + 1, 2).is_empty());
        assert!(look(&mut world, -30, 3).is_empty());
    }
}
