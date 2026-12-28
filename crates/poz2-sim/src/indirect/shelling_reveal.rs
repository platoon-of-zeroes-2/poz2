//! A shell that draws blood gives away the gun that lobbed it.
//!
//! Indirect fire stays hidden in the fog while it fires and while it misses. When a shell of a
//! mortar, a howitzer, a rocket launcher, a mortar half-track or a mortar pit hurts a squad,
//! vehicle or structure of the other side, that side sees the piece for
//! [`SHELLING_REVEAL_SECS`], through [`crate::Squad::firing_reveal_ticks`] as for a squad that
//! gives itself away with its muzzle flash. Fires a shell lights do not count.

use crate::{DamageSource, GrenadePayload, SIM_TICK_HZ, SimWorld, SquadId, SquadRole, TeamId};

/// How long the side a shell hurt sees the piece that fired it (s).
pub const SHELLING_REVEAL_SECS: f32 = 4.0;
/// [`SHELLING_REVEAL_SECS`] in ticks.
pub const SHELLING_REVEAL_TICKS: u32 = SHELLING_REVEAL_SECS as u32 * SIM_TICK_HZ;
/// Retail `tuning.rgd` `fog_of_war.attacker_fow_area_reveal_radius` (m): the ground round an
/// emplacement that is seen with it.
const EMPLACEMENT_REVEAL_M: f32 = 5.0;

/// The piece whose shell the next blast is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellPiece {
    Squad(SquadId),
    /// A field defense (the mortar pit).
    Emplacement(u32),
}

/// The squad behind a round that came down in an arc; `None` for a thrown grenade or a round
/// nobody on the field fired.
pub(crate) fn shelling_squad(source: &DamageSource, payload: GrenadePayload) -> Option<ShellPiece> {
    let shell = matches!(
        payload,
        GrenadePayload::Shell { .. } | GrenadePayload::Blast | GrenadePayload::IncendiaryShell
    );
    let gun = source.is_mortar
        || source.role.is_vehicle()
        || matches!(
            source.role,
            SquadRole::Mortar | SquadRole::RocketArtillery | SquadRole::AtGun
        );
    source
        .squad_id
        .filter(|_| shell && gun)
        .map(ShellPiece::Squad)
}

impl SimWorld {
    /// `piece` has hurt someone of `victim`: that side sees it for [`SHELLING_REVEAL_SECS`].
    pub(crate) fn reveal_shelling(&mut self, piece: ShellPiece, victim: TeamId) {
        match piece {
            ShellPiece::Squad(id) => {
                if let Some(sq) = self.squads.get_mut(&id).filter(|s| s.team != victim) {
                    sq.firing_reveal_ticks = sq.firing_reveal_ticks.max(SHELLING_REVEAL_TICKS);
                }
            }
            ShellPiece::Emplacement(id) => {
                let Some((x, z)) = self
                    .field_defenses
                    .iter()
                    .find(|d| d.id == id && !d.destroyed && d.team != victim)
                    .map(|d| (d.x, d.z))
                else {
                    return;
                };
                // Shells in quick succession keep one patch of ground lit, not one each.
                if let Some(l) = self.fow_lingers.iter_mut().find(|l| {
                    l.team == victim && (l.x, l.z, l.radius) == (x, z, EMPLACEMENT_REVEAL_M)
                }) {
                    l.remaining_secs = SHELLING_REVEAL_SECS;
                    return;
                }
                self.add_fow_linger(victim, x, z, EMPLACEMENT_REVEAL_M);
                if let Some(l) = self.fow_lingers.last_mut() {
                    l.remaining_secs = SHELLING_REVEAL_SECS;
                }
            }
        }
    }
}
