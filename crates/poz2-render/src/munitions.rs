//! The retail munition behind every indirect round, rocket and off-map shell.
//!
//! Retail hangs a round's impact effect, ground scar, camera shake and sounds off one name,
//! `weapon_bag.fx_munition_name` (`mortar`, `shell_75mm`, `shell_artillery`,
//! `280mm_rocket`, ...). The sim's seven yield tiers (`m55::OrdnanceClass`) are coarser: a
//! 75 mm pack howitzer and a 152 mm shell share one, a Walking Stuka's 280 mm rocket burst
//! as a mortar bomb, and a Commander's 500 lb bomb as a 105 mm shell. [`munition_of_round`]
//! names the munition of a round in the air, [`RoundMemory`] keeps it until the round has
//! burst, and [`munition_fx_recipe`] draws a burst of that calibre.
//!
//! The table was read off the installed game (`attrib/weapon/**`, 2026-12-22);
//! `ordnance_audit` checks it against the mounted archives. No retail file is stored.

use crate::battle_fx::{ExplosionFxRecipe, FxLayerSpec};
use crate::units::ExplosionFxLayer;
use poz2_sim::combat::ordnance_classes::{ClassifiedExplosion, OrdnanceClass};
use poz2_sim::construction::emplacement_abilities::RoundKind;
use poz2_sim::{ActiveGrenade, GrenadePayload, SIM_DT, SimWorld, SquadRole};
use std::collections::HashMap;

/// What an indirect round bursts as, by its retail `fx_munition_name`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Munition {
    /// `mortar`: 60 mm, 81/82 mm and 3-inch bombs, the 75 mm light support gun.
    Mortar,
    /// `mortar_heavy`: the 120 mm bomb and the 3-inch 10 lb bomb.
    MortarHeavy,
    /// `shell_75mm`: pack howitzer, le.IG 18, M8A1.
    Shell75,
    /// `shell_light_artillery`: ZiS-3 and SU-76 barrages, the Sherman's 105 mm.
    LightArtillery,
    /// `shell_heavy_he`: delayed-fuse bombs, hollow-charge and heavy HE rounds.
    HeavyHe,
    /// `shell_artillery`: 25-pounder, 105, 150, 152 and 155 mm shells.
    Artillery,
    /// `shell_heavy_artillery`: the 203 mm B-4.
    HeavyArtillery,
    /// `shell_railway_artillery`: the 240 mm howitzer and the 80 cm railway gun.
    Railway,
    /// `airburst`: a shell fused to burst over the ground.
    Airburst,
    /// `rocket_nebelwerfer`: Katyusha, Panzerwerfer, Calliope, Land Mattress.
    Rocket,
    /// `280mm_rocket`: Walking Stuka and the off-map rocket barrage.
    Rocket280,
    /// `380mm_rocket`: the Sturmtiger.
    Rocket380,
    /// `shell_heavy_he` from a wing: P-47, Typhoon and IL-2 rockets.
    AircraftRocket,
    /// A level or shallow-dive bomber's bomb (`shell_artillery` in the retail tables).
    Bomb,
    /// `bomb_heavy`: the Stuka's 500 lb bomb.
    BombHeavy,
    /// `antitank_light` / `mine_anti_personnel`: PTAB and fragmentation bomblets.
    Bomblet,
    /// `20mmshell` / `flak`: a strafing cannon round.
    StrafeCannon,
    /// `hmg_large`: a strafing machine-gun round.
    StrafeGun,
    /// `mortarincendiary`: napalm rockets, incendiary bombs and shells.
    Incendiary,
    /// `shell_white_phosphorous`.
    WhitePhosphorus,
    /// `artillery_propaganda`: leaflets, no blast damage.
    Propaganda,
}

/// How a munition's burst looks and feels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MunitionSpec {
    /// Retail `fx_munition_name`.
    pub retail: &'static str,
    /// Size of the burst; an 81 mm bomb is 1.
    pub scale: f32,
    /// Camera trauma at the burst (retail `camera_shake` intensity and reach).
    pub shake: f32,
    /// Retail ground splat across (m).
    pub splat_m: f32,
    /// Sprite counts: fireball, dirt crown, dirt column, smoke, sparks.
    pub fire: usize,
    pub crown: usize,
    pub column: usize,
    pub smoke: usize,
    pub sparks: usize,
    /// A flat shockwave ring over the ground.
    pub ring: bool,
    /// Clods and splinters thrown out.
    pub debris: usize,
    /// Height (m) the round bursts at (airburst, leaflets).
    pub burst_m: f32,
}

impl Munition {
    #[cfg(test)]
    pub(crate) const ALL: [Munition; 21] = [
        Munition::Mortar,
        Munition::MortarHeavy,
        Munition::Shell75,
        Munition::LightArtillery,
        Munition::HeavyHe,
        Munition::Artillery,
        Munition::HeavyArtillery,
        Munition::Railway,
        Munition::Airburst,
        Munition::Rocket,
        Munition::Rocket280,
        Munition::Rocket380,
        Munition::AircraftRocket,
        Munition::Bomb,
        Munition::BombHeavy,
        Munition::Bomblet,
        Munition::StrafeCannon,
        Munition::StrafeGun,
        Munition::Incendiary,
        Munition::WhitePhosphorus,
        Munition::Propaganda,
    ];

    /// Whether a round of this kind is worth "Enemy artillery!" (#90): howitzers, railway guns
    /// and rocket salvos. Mortars, 75 mm guns and what a plane drops are not.
    pub(crate) fn is_heavy_barrage(self) -> bool {
        matches!(
            self,
            Self::Artillery
                | Self::HeavyArtillery
                | Self::Railway
                | Self::Airburst
                | Self::Rocket
                | Self::Rocket280
                | Self::Rocket380
        )
    }

    pub(crate) fn spec(self) -> MunitionSpec {
        // Scale follows the retail effects' own sizes (`dirt_mortar_hit` throws a 12 m
        // column, `artillery_dirt_hit` 13 m with twice the smoke, the railway shell and
        // the 500 lb bomb 34 m); shake is the retail 0.4 / 0.5 / 0.6 / 1.0 intensity,
        // eased so a mortar team does not rattle the camera all match.
        let s = |retail, scale, shake, splat_m, n: [usize; 5], ring, debris, burst_m| MunitionSpec {
            retail,
            scale,
            shake,
            splat_m,
            fire: n[0],
            crown: n[1],
            column: n[2],
            smoke: n[3],
            sparks: n[4],
            ring,
            debris,
            burst_m,
        };
        match self {
            Self::Mortar => s("mortar", 1.0, 0.0, 8.0, [1, 3, 1, 2, 1], false, 2, 0.0),
            Self::MortarHeavy => s("mortar_heavy", 1.5, 0.12, 10.0, [1, 4, 2, 3, 2], false, 5, 0.0),
            Self::Shell75 => s("shell_75mm", 1.2, 0.0, 5.0, [1, 3, 1, 2, 2], false, 3, 0.0),
            Self::LightArtillery => s("shell_light_artillery", 1.5, 0.1, 8.0, [2, 3, 2, 3, 2], false, 5, 0.0),
            Self::HeavyHe => s("shell_heavy_he", 1.7, 0.16, 10.0, [2, 4, 2, 3, 3], true, 6, 0.0),
            Self::Artillery => s("shell_artillery", 2.5, 0.3, 9.0, [3, 5, 3, 5, 3], true, 10, 0.0),
            Self::HeavyArtillery => s("shell_heavy_artillery", 3.3, 0.45, 10.0, [4, 6, 4, 6, 4], true, 14, 0.0),
            Self::Railway => s("shell_railway_artillery", 5.0, 1.0, 11.0, [6, 9, 6, 9, 5], true, 24, 0.0),
            Self::Airburst => s("airburst", 1.8, 0.2, 12.0, [3, 0, 0, 5, 5], false, 0, 9.0),
            Self::Rocket => s("rocket_nebelwerfer", 1.75, 0.1, 8.0, [2, 3, 2, 3, 3], false, 4, 0.0),
            Self::Rocket280 => s("280mm_rocket", 3.9, 0.55, 22.5, [6, 7, 5, 7, 6], true, 16, 0.0),
            Self::Rocket380 => s("380mm_rocket", 4.4, 0.8, 30.0, [6, 8, 5, 8, 6], true, 20, 0.0),
            Self::AircraftRocket => s("shell_heavy_he", 1.4, 0.08, 10.0, [2, 3, 1, 2, 3], false, 4, 0.0),
            Self::Bomb => s("shell_artillery", 3.1, 0.35, 9.0, [4, 6, 4, 6, 3], true, 12, 0.0),
            Self::BombHeavy => s("bomb_heavy", 5.2, 1.0, 20.0, [7, 9, 6, 9, 5], true, 24, 0.0),
            Self::Bomblet => s("antitank_light", 0.85, 0.0, 4.0, [1, 2, 1, 1, 2], false, 1, 0.0),
            Self::StrafeCannon => s("20mmshell", 0.55, 0.0, 1.5, [0, 1, 1, 0, 1], false, 0, 0.0),
            Self::StrafeGun => s("hmg_large", 0.4, 0.0, 1.0, [0, 1, 0, 0, 0], false, 0, 0.0),
            Self::Incendiary => s("mortarincendiary", 1.9, 0.08, 25.0, [6, 1, 0, 3, 6], false, 0, 0.0),
            Self::WhitePhosphorus => s("shell_white_phosphorous", 1.3, 0.0, 12.0, [1, 1, 0, 5, 7], false, 0, 0.0),
            Self::Propaganda => s("artillery_propaganda", 1.0, 0.0, 0.0, [1, 0, 0, 3, 1], false, 0, 9.0),
        }
    }

    /// The sim tier this munition is nearest to, for code that still sorts blasts by tier.
    pub(crate) fn class(self) -> OrdnanceClass {
        use OrdnanceClass as C;
        match self {
            Self::StrafeGun => C::SmallArms,
            Self::Mortar | Self::MortarHeavy | Self::WhitePhosphorus | Self::Bomblet | Self::Propaganda => {
                C::MortarOrGrenade
            }
            Self::Shell75 | Self::LightArtillery | Self::HeavyHe | Self::StrafeCannon => C::CannonShell,
            Self::Rocket | Self::AircraftRocket | Self::Incendiary => C::RocketSalvo,
            Self::Artillery | Self::HeavyArtillery | Self::Airburst | Self::Rocket280 => C::HeavyArtillery,
            Self::Railway | Self::Rocket380 | Self::Bomb | Self::BombHeavy => C::Colossal,
        }
    }

    pub(crate) fn is_rocket(self) -> bool {
        matches!(self, Self::Rocket | Self::Rocket280 | Self::Rocket380 | Self::AircraftRocket)
    }

    /// Fired or dropped by a plane.
    pub(crate) fn is_aircraft_ordnance(self) -> bool {
        self.is_bomb() || self.is_strafe() || self == Self::AircraftRocket
    }

    /// A strafing plane's cannon or machine-gun round.
    pub(crate) fn is_strafe(self) -> bool {
        matches!(self, Self::StrafeCannon | Self::StrafeGun)
    }

    pub(crate) fn is_bomb(self) -> bool {
        matches!(self, Self::Bomb | Self::BombHeavy | Self::Bomblet)
    }

    /// How hard its burst heaves up the ground (`spawn_he_burst` strength), for the calibres
    /// that do; `None` below a 105 mm.
    pub(crate) fn upheaval(self) -> Option<f32> {
        let k = self.spec().scale;
        (k >= 2.3).then_some((0.5 + 0.28 * k).min(2.0))
    }

    /// Whether its burst throws the ground's own plume (snow, mud, dust, water): a strafing
    /// round only flicks up its own dirt, and a leaflet shell or an airburst never touches it.
    pub(crate) fn throws_plume(self) -> bool {
        !matches!(self, Self::StrafeGun | Self::StrafeCannon | Self::Propaganda | Self::Airburst)
    }
}

/// The parts of a round or blast its munition is worked out from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RoundSource<'a> {
    pub name: &'a str,
    pub role: SquadRole,
    pub radius_m: f32,
    pub damage: f32,
    /// The sim's `IncendiaryShell` payload.
    pub incendiary: bool,
    pub mortar: bool,
    /// Fired by a squad on the map (not off-map, a card or a plane).
    pub squad: bool,
}

/// The munition named by a round's source: a weapon's crew or vehicle, a commander card, a
/// squad's off-map call. `None` when the name says nothing.
pub(crate) fn munition_by_name(src: &RoundSource<'_>) -> Option<Munition> {
    use Munition as M;
    let n = src.name.to_lowercase();
    if n.is_empty() {
        return None;
    }
    let has = |needles: &[&str]| needles.iter().any(|k| n.contains(k));
    let (r, d) = (src.radius_m, src.damage);
    // ---- commander cards -----------------------------------------------------------------
    if has(&["240mm", "railway artillery"]) {
        return Some(M::Railway);
    }
    if has(&["stuka bombing strike"]) {
        return Some(M::BombHeavy);
    }
    if has(&["close the pocket"]) {
        // One card fires four retail weapons: 500 lb bombs, 105 mm guns, Panzerwerfer
        // rockets and 81 mm mortars.
        return Some(if r >= 12.0 {
            M::BombHeavy
        } else if d >= 150.0 {
            M::Artillery
        } else if r >= 5.5 {
            M::Rocket
        } else {
            M::Mortar
        });
    }
    if has(&["concentration barrage"]) {
        return Some(M::Airburst);
    }
    if has(&["rocket barrage"]) {
        return Some(M::Rocket280);
    }
    if has(&["fear propaganda"]) {
        return Some(M::Propaganda);
    }
    if has(&["incendiary", "flame mortar", "concentrated fire"]) || src.incendiary {
        return Some(M::Incendiary);
    }
    if has(&["anti-tank overwatch"]) {
        return Some(M::Artillery);
    }
    if has(&["perimeter overwatch"]) {
        return Some(if d >= 150.0 { M::Artillery } else { M::Mortar });
    }
    if has(&["mortar cover"]) {
        return Some(M::Mortar);
    }
    if has(&["light artillery barrage"]) {
        // The card's guns burst as `mortar`; a ZiS-3 crew's own barrage of that name is
        // its 76 mm shell.
        return Some(if src.squad { M::LightArtillery } else { M::Mortar });
    }
    // `heavy_mortar_barrage_officer`: the officer spots for a 120 mm mortar.
    if has(&["artillery field officer"]) {
        return Some(M::MortarHeavy);
    }
    // ---- aircraft ------------------------------------------------------------------------
    if has(&["fragmentation bomb", "ptab"]) {
        return Some(M::Bomblet);
    }
    if has(&["rocket run", "rocket strike"]) {
        return Some(M::AircraftRocket);
    }
    // One card flies several planes: the blast tells a rocket or a bomb from the guns.
    if has(&["bombing", "break supply", "air supremacy"]) {
        // The Typhoon that clears the way strafes.
        return Some(if r <= 1.5 { M::StrafeCannon } else { M::Bomb });
    }
    if has(&["anti-infantry strafe", "airborne assault", "sector assault"]) {
        // Two MG 17; the anti-tank Stukas that follow carry 37 mm cannon.
        return Some(if r <= 1.5 { M::StrafeGun } else { M::StrafeCannon });
    }
    if has(&["strafe", "strafing", "close air support", "sturmovik", "hold the line"]) {
        return Some(match crate::battle_fx::patrol_ordnance(r, d) {
            crate::battle_fx::StrikeOrdnanceKind::Rockets => M::AircraftRocket,
            crate::battle_fx::StrikeOrdnanceKind::Bombs => M::Bomb,
            crate::battle_fx::StrikeOrdnanceKind::Guns => M::StrafeCannon,
        });
    }
    // ---- rocket artillery (before the guns: `Stuka zu Fuß` is a rocket half-track) --------
    if has(&["sturmtiger"]) {
        return Some(M::Rocket380);
    }
    if has(&["stuka zu fu", "walking stuka"]) {
        return Some(if d <= 20.0 { M::Incendiary } else { M::Rocket280 });
    }
    if has(&["mattress"]) {
        return Some(if d <= 40.0 { M::WhitePhosphorus } else { M::Rocket });
    }
    if has(&["katyusha", "bm-13", "panzerwerfer", "nebelwerfer", "calliope"]) {
        return Some(M::Rocket);
    }
    // ---- guns and mortars ----------------------------------------------------------------
    if has(&["b-4", "203mm"]) {
        return Some(M::HeavyArtillery);
    }
    if has(&["pack howitzer"]) {
        return Some(if d >= 150.0 {
            M::HeavyHe
        } else if d <= 20.0 {
            M::WhitePhosphorus
        } else {
            M::Shell75
        });
    }
    if has(&["ig 18", "ig18", "m8a1"]) {
        return Some(M::Shell75);
    }
    if has(&["zis-3", "su-76", "bulldozer"]) {
        return Some(M::LightArtillery);
    }
    if has(&["jagdtiger"]) {
        return Some(M::HeavyHe);
    }
    if has(&[
        "lefh",
        "ml-20",
        "isu-152",
        "sexton",
        "25-pounder",
        "25 pounder",
        "25_pounder",
        "priest",
        "m7b1",
        "brummb",
        "artillery",
        "howitzer",
        "barrage",
        "valentine",
        "major",
    ]) {
        return Some(M::Artillery);
    }
    if has(&["hm-38", "120mm", "m21 mortar", "250/7", "3-inch", "mortar", "grw 34"]) {
        // The delayed-fuse bomb and the phosphorus or incendiary bomb share the crew.
        return Some(if d >= 150.0 {
            M::HeavyHe
        } else if d <= 10.0 {
            M::WhitePhosphorus
        } else if d <= 20.0 {
            M::Incendiary
        } else if has(&["hm-38", "120mm"]) || r >= 5.5 {
            M::MortarHeavy
        } else {
            M::Mortar
        });
    }
    None
}

/// The munition of a round whose name says nothing, by what fired it and its blast.
fn munition_by_shape(src: &RoundSource<'_>) -> Munition {
    use Munition as M;
    if src.incendiary {
        return M::Incendiary;
    }
    match src.role {
        SquadRole::RocketArtillery if !src.mortar => return M::Rocket,
        SquadRole::Mortar if src.squad => return M::Mortar,
        SquadRole::AtGun | SquadRole::AssaultGun | SquadRole::TankDestroyer | SquadRole::LightTank if src.squad => {
            return if src.damage >= 150.0 { M::Artillery } else { M::LightArtillery };
        }
        _ => {}
    }
    if src.radius_m >= 12.0 {
        M::Railway
    } else if src.radius_m >= 7.5 && src.damage >= 180.0 {
        M::HeavyArtillery
    } else if src.damage >= 120.0 {
        M::Artillery
    } else {
        M::Mortar
    }
}

/// Whether `g` is an indirect round: a mortar bomb, shell, rocket or off-map shell, not
/// something thrown, a rifle grenade or a satchel charge.
pub(crate) fn is_indirect_round(g: &ActiveGrenade) -> bool {
    match g.payload {
        GrenadePayload::Shell { .. } | GrenadePayload::IncendiaryShell => true,
        // A mortar's own fire uses the plain blast payload, and so do the shells of the
        // built-in commanders.
        GrenadePayload::Blast => {
            g.source_mortar || g.source_role == SquadRole::Mortar || crate::is_offmap_artillery_shell(g)
        }
        _ => false,
    }
}

/// The retail munition of a round in the air, or `None` for a thrown grenade or satchel.
pub(crate) fn munition_of_round(g: &ActiveGrenade) -> Option<Munition> {
    if !is_indirect_round(g) {
        return None;
    }
    let (radius_m, damage) = match g.payload {
        GrenadePayload::Shell { radius_dm, damage } => (f32::from(radius_dm) * 0.1, f32::from(damage)),
        // A mortar team's own fire: the 81 mm bomb's 4 m and 80 damage (the 120 mm is told
        // apart by name).
        _ => (4.0, 80.0),
    };
    let src = RoundSource {
        name: &g.source_name,
        role: g.source_role,
        radius_m,
        damage,
        incendiary: matches!(g.payload, GrenadePayload::IncendiaryShell),
        mortar: g.source_mortar,
        squad: g.source_squad.is_some(),
    };
    Some(munition_by_name(&src).unwrap_or_else(|| munition_by_shape(&src)))
}

/// What the plane of a directional strike fires or drops, by its `attrib/weapon` stem.
pub(crate) fn munition_of_strike(weapon: &str) -> Munition {
    let w = weapon.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|k| w.contains(k));
    if has(&["mg_17", "50cal"]) {
        Munition::StrafeGun
    } else if has(&["cannon"]) {
        // `hawker_typhoon_20mm_hispano_cannons_strategic_bombing` is a gun, whatever its name.
        Munition::StrafeCannon
    } else if has(&["incendiary"]) {
        Munition::Incendiary
    } else if has(&["anti_tank_bomb", "ptab", "fragmentation"]) {
        Munition::Bomblet
    } else if has(&["bomb", "il2_rockets"]) {
        // `il2_rockets_mp`, the Precision Bombing Strike, throws `soviet_fab50_aerial_bomb`.
        Munition::Bomb
    } else if has(&["rocket"]) {
        Munition::AircraftRocket
    } else {
        Munition::StrafeCannon
    }
}

/// [`munition_of_round`], with a strike's rounds told by the plane's weapon, the Anvil
/// airbursts told apart from the base guns' shells and a gun's lob named by the weapon that
/// fired it.
pub(crate) fn munition_in_world(world: &SimWorld, g: &ActiveGrenade) -> Option<Munition> {
    let munition = munition_of_round(g)?;
    if g.source_squad.is_none()
        && let Some(s) = world.active_directional_strikes().iter().find(|s| crate::battle_fx::is_round_of_strike(s, g))
    {
        return Some(munition_of_strike(crate::battle_fx::strike_weapon(&s.ability)));
    }
    if g.source_squad.is_none()
        && let Some(gun) = world
            .m57
            .loiters
            .iter()
            .filter(|l| crate::battle_fx::is_round_of_patrol(l, g))
            .find_map(|l| crate::battle_fx::patrol_gun(l, g))
    {
        return Some(munition_of_strike(gun));
    }
    if crate::ordnance_flight::is_anvil_airburst(world, g) {
        return Some(Munition::Airburst);
    }
    Some(world.shell_arc(g.id).and_then(|a| munition_by_projectile(&a.projectile_stem)).unwrap_or(munition))
}

/// Whether `g` is part of a heavy barrage (#90): by its munition, or fire shells and heavy bombs
/// from beyond the map. A howitzer tank's aimed shot is no barrage, and what a plane on the map
/// drops is called out as an air strike.
pub(crate) fn is_heavy_barrage_round(world: &SimWorld, g: &ActiveGrenade) -> bool {
    let from_a_plane = || {
        g.source_squad.is_none()
            && (world.active_directional_strikes().iter().any(|s| crate::battle_fx::is_round_of_strike(s, g))
                || world.m57.loiters.iter().any(|l| crate::battle_fx::is_round_of_patrol(l, g)))
    };
    !crate::is_tank_lob_shell(g, world.shell_arc(g.id))
        && munition_in_world(world, g).is_some_and(|m| {
            m.is_heavy_barrage()
                || matches!(m, Munition::Incendiary | Munition::BombHeavy)
                    && crate::ordnance_flight::falls_from_offmap(g)
                    && !from_a_plane()
        })
}

/// The munition behind a lobbed tank or field-gun shell's retail projectile. A crew's name
/// says "StuG" whether it fires the 75 mm or a Brummbaer's 150 mm.
pub(crate) fn munition_by_projectile(stem: &str) -> Option<Munition> {
    let s = stem.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|k| s.contains(k));
    if has(&["203"]) {
        Some(Munition::HeavyArtillery)
    } else if has(&["150mm", "152mm", "155mm", "brummb"]) {
        Some(Munition::Artillery)
    } else if has(&["105mm", "95mm", "zis", "76mm", "su_76", "su76"]) {
        Some(Munition::LightArtillery)
    } else if has(&["75mm"]) {
        Some(Munition::Shell75)
    } else {
        None
    }
}

/// The munition of a burst the sim noted this tick with no round seen in the air (one that
/// was queued and landed within a frame); `None` for a thrown grenade, a tank's direct shot,
/// a satchel or a mine, which keep their own tiers. A squad's name says what it is, not what
/// went off (a Major throws grenades, a ZiS-3 fires at tanks), so only a heavy blast counts.
pub(crate) fn munition_of_blast(b: &ClassifiedExplosion) -> Option<Munition> {
    use OrdnanceClass as C;
    if !matches!(b.class, C::RocketSalvo | C::HeavyArtillery | C::Colossal) || b.radius < 3.0 {
        return None;
    }
    let src = RoundSource {
        name: &b.source_name,
        role: SquadRole::LineInfantry,
        radius_m: b.radius,
        damage: b.damage,
        incendiary: false,
        mortar: false,
        squad: false,
    };
    munition_by_name(&src)
}

// ---------------------------------------------------------------------------------------
// Rounds remembered until they burst
// ---------------------------------------------------------------------------------------

/// A round seen in the air.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TrackedRound {
    pub x: f32,
    pub z: f32,
    pub munition: Munition,
    /// Seconds since it left `world.grenades`; `None` while it flies.
    pub landed_secs: Option<f32>,
}

/// The retail munition of a round a British emplacement or a tank fires that is no grenade of the
/// simulation, by its weapon's `fx_munition_name`; `None` for smoke, which does not burst.
pub(crate) fn munition_of_emplacement_round(kind: RoundKind) -> Option<Munition> {
    match kind {
        RoundKind::MortarHe | RoundKind::MortarAutoHe => Some(Munition::Mortar),
        RoundKind::MortarHeavyHe => Some(Munition::MortarHeavy),
        RoundKind::MortarPhosphorus => Some(Munition::WhitePhosphorus),
        RoundKind::BoforsSuppressive => Some(Munition::StrafeCannon),
        RoundKind::MortarSmoke | RoundKind::TankSmoke => None,
    }
}

/// Which round: a grenade by its id, an emplacement's by its gun and landing point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum RoundKey {
    Grenade(u32),
    Emplacement(u32, u32, u32),
}

/// Every indirect round in the air, and for a moment after it lands what it was: the
/// sim's `explosions` say where and how wide, not what burst there.
#[derive(Debug, Default, Clone)]
pub(crate) struct RoundMemory {
    rounds: HashMap<RoundKey, TrackedRound>,
}

/// Seconds a landed round is remembered.
const ROUND_MEMORY_SECS: f32 = 0.8;
/// How far (m) a burst may be from where its round was aimed.
const ROUND_BURST_MATCH_M: f32 = 1.5;

impl RoundMemory {
    /// Note every round in the air and age the landed ones by `dt` seconds.
    pub(crate) fn track(&mut self, world: &SimWorld, dt: f32) {
        for r in self.rounds.values_mut() {
            r.landed_secs = Some(r.landed_secs.unwrap_or(-dt.max(0.0)) + dt.max(0.0));
        }
        for g in &world.grenades {
            // Known by its id and aim (ids start over in a new match).
            if let Some(r) = self.rounds.get_mut(&RoundKey::Grenade(g.id))
                && r.x == g.target_x
                && r.z == g.target_z
            {
                r.landed_secs = None;
            } else if let Some(munition) = munition_in_world(world, g) {
                let round = TrackedRound { x: g.target_x, z: g.target_z, munition, landed_secs: None };
                self.rounds.insert(RoundKey::Grenade(g.id), round);
            }
        }
        // The pits' shells burst as mortar bombs too (#54): they are no grenades.
        for r in world.emplacement_rounds_in_flight() {
            let Some(munition) = munition_of_emplacement_round(r.kind) else { continue };
            let (x, z) = r.at;
            let key = RoundKey::Emplacement(r.defense_id, x.to_bits(), z.to_bits());
            self.rounds.insert(key, TrackedRound { x, z, munition, landed_secs: None });
        }
        self.rounds.retain(|_, r| r.landed_secs.is_none_or(|t| t <= ROUND_MEMORY_SECS));
    }

    /// What burst at `(x, z)`, if a round just landed there.
    pub(crate) fn landed_at(&self, x: f32, z: f32) -> Option<Munition> {
        self.rounds
            .iter()
            .filter(|(_, r)| r.landed_secs.is_some())
            .map(|(id, r)| ((r.x - x).powi(2) + (r.z - z).powi(2), *id, r.munition))
            .filter(|(d2, _, _)| *d2 <= ROUND_BURST_MATCH_M * ROUND_BURST_MATCH_M)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|(_, _, m)| m)
    }

    /// What burst at `(x, z)`: the round that just landed there, else the sim's own note of
    /// this tick's blasts.
    pub(crate) fn munition_at(&self, world: &SimWorld, x: f32, z: f32) -> Option<Munition> {
        self.landed_at(x, z).or_else(|| {
            world
                .last_explosion_classes()
                .iter()
                .map(|c| ((c.x - x).powi(2) + (c.z - z).powi(2), c))
                .filter(|(d2, _)| *d2 <= 0.25)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .and_then(|(_, c)| munition_of_blast(c))
        })
    }

    /// How many rounds of `munition` are falling or just fell within `reach` m of `(x, z)`:
    /// one mortar bomb makes its whole cloud, the rockets of a salvo share theirs.
    pub(crate) fn salvo_at(&self, munition: Munition, x: f32, z: f32, reach: f32) -> usize {
        let near = |r: &TrackedRound| (r.x - x).hypot(r.z - z) <= reach;
        self.rounds.values().filter(|r| r.munition == munition && near(r)).count()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.rounds.len()
    }
}

/// Seconds a blast stays in `world.explosions` (the sim's own starting value).
pub(crate) const BLAST_LIFE_SECS: f32 = 0.65;

/// Finds the blasts that are new since the last look, however many sim steps ran between.
/// The drawing loop looked at the last tick only and the sound looked at the list's length,
/// so a frame that ran two steps, or a blast landing as another expired, went missing.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct BlastWatch {
    last_tick: Option<u64>,
}

impl BlastWatch {
    /// The least `remaining_secs` a blast new since the last look can have, or `None` when
    /// no tick has run. A world that jumped back (a new match, a replay seek) counts one.
    pub(crate) fn fresh_floor(&mut self, tick: u64) -> Option<f32> {
        let steps = match self.last_tick.replace(tick) {
            Some(last) if last == tick => return None,
            Some(last) if tick > last => (tick - last).min(5),
            _ => 1,
        };
        Some(BLAST_LIFE_SECS + 0.005 - steps as f32 * SIM_DT)
    }
}

// ---------------------------------------------------------------------------------------
// The burst itself
// ---------------------------------------------------------------------------------------

/// The layered sprites of a burst of `munition`: a flash, a fireball, a crown of dirt
/// thrown out and a column thrown up, smoke that hangs, sparks, a ground shockwave for the
/// heavy calibres and clods. Its size comes from the munition alone, so a 105 mm shell
/// looks the same whichever card or crew fired it.
pub(crate) fn munition_fx_recipe(munition: Munition, snow: bool) -> ExplosionFxRecipe {
    use ExplosionFxLayer as L;
    let spec = munition.spec();
    let k = spec.scale;
    let lift = spec.burst_m;
    let layer = |layer, count, size_m, grow, life_secs, rise_mps, spread_mps, delay_secs, gravity, lift_m| FxLayerSpec {
        layer,
        count,
        size_m,
        grow,
        life_secs,
        rise_mps,
        spread_mps,
        delay_secs,
        gravity,
        lift_m,
    };
    let ground = if snow { L::SnowBlast } else { L::DirtBlast };
    let mut layers = vec![layer(
        L::Flash,
        1,
        2.3 * k,
        1.6,
        0.09 + 0.03 * k,
        0.0,
        0.0,
        0.0,
        0.0,
        lift + (0.8 * k).min(3.2),
    )];
    // The big rockets carry oil as much as explosive.
    let oil = matches!(munition, Munition::Rocket280 | Munition::Rocket380);
    let fire_life = if munition == Munition::Incendiary || oil { 1.0 } else { 0.32 + 0.12 * k };
    layers.push(layer(L::Fireball, spec.fire, 1.35 * k, 2.0, fire_life, 1.4 + 0.6 * k, 0.9 * k, 0.0, 0.0, lift + 0.7 * k));
    if oil {
        // A skirt of fire racing out along the ground behind the shockwave.
        layers.push(layer(L::Fireball, 6, 0.85 * k, 2.2, 0.55, 0.6, 3.4 * k, 0.04, 0.0, 0.25 * k));
    }
    layers.push(layer(ground, spec.crown, 1.15 * k, 2.6, 1.0 + 0.25 * k, 4.2 * k.sqrt(), 2.2 * k, 0.02, 5.0, 0.35));
    if !snow {
        // M87: crumbs and grit flying through the crown, sharp where the cloud is soft.
        layers.push(layer(L::SoilSpray, spec.crown.div_ceil(2), 1.25 * k, 2.3, 0.8 + 0.2 * k, 6.0 * k.sqrt(), 1.3 * k, 0.0, 9.0, 0.5));
    }
    // The jet of earth a shell throws straight up, taller with the calibre.
    layers.push(layer(ground, spec.column, 0.8 * k, 2.2, 1.0 + 0.22 * k, 9.5 * k.sqrt(), 0.45 * k, 0.0, 9.0, 0.5));
    layers.push(layer(
        L::SmokeCloud,
        spec.smoke,
        1.7 * k,
        2.4,
        3.0 + 1.3 * k,
        0.9 + 0.25 * k,
        0.7 * k,
        0.08,
        0.0,
        lift + 1.0 * k,
    ));
    let (spark_life, spark_fall) = match munition {
        // Burning phosphorus and napalm streamers arc out and hang.
        Munition::WhitePhosphorus | Munition::Incendiary => (1.3, 5.0),
        _ => (0.35 + 0.06 * k, 3.0),
    };
    layers.push(layer(L::Sparks, spec.sparks, 1.05 * k, 1.7, spark_life, 2.0 * k + 1.5, 3.0 * k, 0.0, spark_fall, lift + 0.6 * k));
    if spec.ring {
        layers.push(layer(L::Shockwave, 1, 0.9 * k, 7.0, 0.42 + 0.05 * k, 0.0, 0.0, 0.0, 0.0, 0.15));
    }
    layers.retain(|l| l.count > 0);
    ExplosionFxRecipe {
        class: munition.class(),
        layers,
        debris: spec.debris,
        flash_scale: k.clamp(0.4, 3.0),
        shake: spec.shake,
        debris_scale: k,
    }
}

/// Radius (m) the surface plume (dust, splinters, snow, water) of a burst is sized to.
pub(crate) fn munition_plume_radius(munition: Munition) -> f32 {
    (2.6 + 1.5 * munition.spec().scale).clamp(2.5, 10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(name: &str, role: SquadRole, radius_dm: u16, damage: u16, mortar: bool, squad: bool) -> ActiveGrenade {
        ActiveGrenade {
            id: 7,
            owner_team: 0,
            start_x: 0.0,
            start_z: 0.0,
            target_x: 40.0,
            target_z: 30.0,
            fuse_total: 2.0,
            fuse_remaining: 2.0,
            payload: GrenadePayload::Shell { radius_dm, damage },
            source_player: 0,
            source_name: name.to_string(),
            source_role: role,
            source_mortar: mortar,
            source_squad: squad.then_some(3),
        }
    }

    #[test]
    fn every_weapon_bursts_as_its_retail_munition() {
        use SquadRole as R;
        for (name, role, r, d, mortar, squad, want) in [
            ("GrW 34 Mortar Team", R::Mortar, 40, 80, true, true, Munition::Mortar),
            ("HM-38 120mm Mortar Squad", R::MachineGun, 60, 80, true, true, Munition::MortarHeavy),
            ("HM-38 120mm Mortar Squad", R::MachineGun, 50, 160, true, true, Munition::HeavyHe),
            ("M21 Mortar Half-track", R::RocketArtillery, 40, 80, true, true, Munition::Mortar),
            ("3-Inch Mortar Emplacement", R::Mortar, 60, 80, true, true, Munition::MortarHeavy),
            ("7.5cm le.IG 18 Infantry Support Gun", R::Mortar, 40, 80, true, true, Munition::Shell75),
            ("M1 75mm Pack Howitzer", R::Mortar, 50, 80, true, true, Munition::Shell75),
            ("ZiS-3 76mm Divisional Field Gun", R::AtGun, 60, 80, true, true, Munition::LightArtillery),
            ("10.5cm leFH 18 Artillery", R::Mortar, 80, 160, true, true, Munition::Artillery),
            ("ML-20 152mm Gun-Howitzer", R::Mortar, 80, 200, true, true, Munition::Artillery),
            ("Sexton Self-Propelled Artillery", R::RocketArtillery, 60, 160, true, true, Munition::Artillery),
            ("B-4 203mm Howitzer", R::Mortar, 120, 400, true, true, Munition::HeavyArtillery),
            ("BM-13 Katyusha Rocket Truck", R::RocketArtillery, 60, 80, false, true, Munition::Rocket),
            ("SdKfz 251 \"Stuka zu Fuß\" Half-track", R::RocketArtillery, 55, 95, false, true, Munition::Rocket280),
            ("SdKfz 251 \"Stuka zu Fuß\" Half-track", R::RocketArtillery, 100, 10, false, true, Munition::Incendiary),
            ("Sturmtiger", R::RocketArtillery, 140, 580, false, true, Munition::Rocket380),
            ("240mm Howitzer Barrage", R::LineInfantry, 100, 400, true, false, Munition::Railway),
            ("Railway Artillery Support", R::LineInfantry, 120, 600, true, false, Munition::Railway),
            ("Stuka Bombing Strike", R::LineInfantry, 150, 400, true, false, Munition::BombHeavy),
            ("Rocket Barrage", R::LineInfantry, 80, 160, true, false, Munition::Rocket280),
            ("Light Artillery Barrage", R::LineInfantry, 50, 30, true, false, Munition::Mortar),
            ("Light Artillery Barrage", R::AtGun, 60, 80, true, true, Munition::LightArtillery),
            ("Artillery Field Officer", R::EliteInfantry, 60, 80, false, true, Munition::MortarHeavy),
            ("Sector Artillery", R::LineInfantry, 60, 160, true, false, Munition::Artillery),
            ("Close the Pocket", R::LineInfantry, 150, 400, true, false, Munition::BombHeavy),
            ("Close the Pocket", R::LineInfantry, 40, 80, true, false, Munition::Mortar),
            ("Close the Pocket", R::LineInfantry, 60, 80, true, false, Munition::Rocket),
        ] {
            let g = shell(name, role, r, d, mortar, squad);
            assert_eq!(munition_of_round(&g), Some(want), "{name} r{r} d{d}");
        }
    }

    #[test]
    fn thrown_grenades_and_satchels_are_not_indirect_rounds() {
        let mut g = shell("Conscripts", SquadRole::LineInfantry, 40, 80, false, true);
        for p in [GrenadePayload::Molotov, GrenadePayload::SatchelCharge, GrenadePayload::RifleGrenade, GrenadePayload::Blast] {
            g.payload = p;
            assert_eq!(munition_of_round(&g), None, "{p:?}");
        }
        g.source_mortar = true;
        g.payload = GrenadePayload::Blast;
        assert_eq!(munition_of_round(&g), Some(Munition::Mortar), "a mortar's own fire");
    }

    #[test]
    fn a_bigger_calibre_bursts_bigger_in_every_way() {
        let ladder = [
            Munition::StrafeGun,
            Munition::StrafeCannon,
            Munition::Bomblet,
            Munition::Mortar,
            Munition::MortarHeavy,
            Munition::Rocket,
            Munition::Artillery,
            Munition::HeavyArtillery,
            Munition::Rocket280,
            Munition::Rocket380,
        ];
        for pair in ladder.windows(2) {
            let (a, b) = (munition_fx_recipe(pair[0], false), munition_fx_recipe(pair[1], false));
            assert!(b.max_size_m() > a.max_size_m(), "{:?} < {:?}", pair[0], pair[1]);
            assert!(b.sprite_count() >= a.sprite_count(), "{:?} vs {:?}", pair[0], pair[1]);
            assert!(b.flash_scale >= a.flash_scale && b.shake >= a.shake - 0.1);
        }
        let (rocket, railway) = (munition_fx_recipe(Munition::Rocket380, false), munition_fx_recipe(Munition::Railway, false));
        assert!(railway.max_size_m() > rocket.max_size_m() && railway.shake > rocket.shake);
        let fire = |m: Munition| -> usize {
            let r = munition_fx_recipe(m, false);
            r.layers.iter().filter(|l| l.layer == ExplosionFxLayer::Fireball).map(|l| l.count).sum()
        };
        assert!(fire(Munition::Rocket280) >= 2 * fire(Munition::HeavyArtillery), "a Walking Stuka burns");
        let k = |m: Munition| m.spec().scale;
        assert!(k(Munition::Artillery) > 1.8 * k(Munition::Mortar), "a 105 mm is no mortar bomb");
        assert!(k(Munition::HeavyArtillery) > 1.25 * k(Munition::Artillery), "a 203 mm outsizes a 105 mm");
        assert!(k(Munition::BombHeavy) > 1.5 * k(Munition::Bomb), "a 500 lb bomb outsizes a FAB-50");
        assert!(k(Munition::Shell75) < 0.6 * k(Munition::Artillery), "a 75 mm is not a 105 mm");
    }

    /// A burst is a stack of high-resolution sprites, never one fat blob: the tallest layer
    /// of a mortar bomb stays under 10 m, and the railway shell's over 20 m.
    #[test]
    fn burst_sizes_match_the_retail_effect_heights() {
        // The shockwave lies flat on the ground: it is no part of the height.
        let top = |m: Munition| {
            let r = munition_fx_recipe(m, false);
            r.layers.iter().filter(|l| l.layer != ExplosionFxLayer::Shockwave).map(|l| l.size_m * l.grow).fold(0.0, f32::max)
        };
        assert!((3.0..6.0).contains(&top(Munition::Mortar)), "{}", top(Munition::Mortar));
        assert!((8.0..13.0).contains(&top(Munition::Artillery)), "{}", top(Munition::Artillery));
        assert!((18.0..26.0).contains(&top(Munition::Railway)), "{}", top(Munition::Railway));
        for m in Munition::ALL {
            let r = munition_fx_recipe(m, false);
            assert!(r.sprite_count() >= 2 && r.sprite_count() <= 45, "{m:?}: {} sprites", r.sprite_count());
            assert!(r.layers.iter().all(|l| l.count > 0 && l.size_m > 0.0 && l.life_secs > 0.0), "{m:?}");
        }
        assert!(munition_fx_recipe(Munition::Airburst, false).layers[0].lift_m > 6.0, "bursts overhead");
        assert!(munition_fx_recipe(Munition::Artillery, true).layer(ExplosionFxLayer::SnowBlast).is_some());
    }

    /// A shell that bursts in a river throws up no earth, and burns and smokes as on land.
    #[test]
    fn m85_a_burst_in_water_throws_no_earth() {
        use ExplosionFxLayer as L;
        for m in Munition::ALL {
            for snow in [false, true] {
                let dry = munition_fx_recipe(m, snow);
                let mut wet = dry.clone();
                wet.drown();
                let earth = |l: &&FxLayerSpec| matches!(l.layer, L::DirtBlast | L::SoilSpray | L::SnowBlast);
                assert!(wet.debris == 0 && !wet.layers.iter().any(|l| earth(&l)), "{m:?}");
                let rest: Vec<&FxLayerSpec> = dry.layers.iter().filter(|l| !earth(l)).collect();
                assert_eq!(wet.layers.iter().collect::<Vec<_>>(), rest, "{m:?}");
                assert!((wet.flash_scale, wet.shake) == (dry.flash_scale, dry.shake) && !rest.is_empty(), "{m:?}");
            }
        }
    }

    #[test]
    fn a_frame_that_ran_three_ticks_still_sees_every_blast() {
        let mut w = BlastWatch::default();
        assert!((w.fresh_floor(10).unwrap() - 0.53).abs() < 1.0e-4, "first look takes this tick's");
        assert_eq!(w.fresh_floor(10), None, "the same tick is not looked at twice");
        let one = w.fresh_floor(11).unwrap();
        assert!(BLAST_LIFE_SECS >= one && BLAST_LIFE_SECS - SIM_DT < one, "one step: only the newest");
        let three = w.fresh_floor(14).unwrap();
        for age in 0..3 {
            assert!(BLAST_LIFE_SECS - age as f32 * SIM_DT >= three, "a blast {age} ticks old is new");
        }
        assert!(BLAST_LIFE_SECS - 3.0 * SIM_DT < three, "one already drawn is not");
        assert!((w.fresh_floor(2).unwrap() - 0.53).abs() < 1.0e-4, "a new match starts over");
    }
}
