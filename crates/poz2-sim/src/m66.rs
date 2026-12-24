//! Milestone 66 lane A: JD's 2026-12-14 playtest (BUG-222..248), the sim side.
//!
//! Retail sources (patch 4.0.24336.0, read from `AttribArchive.sga`):
//!
//! * **Repair (BUG-243).** Every engineer repair ability runs a `delay` of 1 s whose
//!   `heal_action/amount` heals that many hit points per soldier:
//!   `soviet_repair_ability_mp` (Combat Engineers *and* Ostheer Pioneers) 1.6, +1.0 at
//!   veterancy 2, +0.3 with a minesweeper or the Breakthrough package;
//!   `aef_repair_ability_rear_echelon_mp` 1.6, +0.5 at vet 2;
//!   `brit_repair_ability_sappers_mp` 1.6, +0.5 at vet 2 (Heavy Engineers: the hub keeps
//!   the `construction_rate` x2 JD asked for); `brit_repair_ability_tommys_mp` 2.0;
//!   `west_german_repair_ability_mp` (Sturmpioneers) 2.0, +0.75 at vet 2. The sim used to
//!   heal a flat 18 HP/s per full squad, three times the retail 6.4 of four Engineers.
use std::collections::{BTreeMap, BTreeSet};

use crate::{Faction, SimWorld, Squad};

/// Retail per-soldier repair rate (HP/s) of `soviet_repair_ability_mp`,
/// `aef_repair_ability_rear_echelon_mp` and `brit_repair_ability_sappers_mp`.
pub const REPAIR_HP_PER_MAN_SEC: f32 = 1.6;
/// Retail per-soldier repair rate of `west_german_repair_ability_mp` and
/// `brit_repair_ability_tommys_mp`.
pub const REPAIR_HP_PER_MAN_SEC_FAST: f32 = 2.0;

/// The per-soldier veterancy-2 repair bonus of a faction's engineer repair ability.
pub fn repair_vet2_bonus(faction: Faction) -> f32 {
    match faction {
        Faction::Soviet | Faction::Wehrmacht => 1.0,
        Faction::Okw => 0.75,
        Faction::UsForces | Faction::British => 0.5,
    }
}

impl SimWorld {
    /// Hit points per second the engineer squad `sq` repairs a vehicle or building at:
    /// the retail per-soldier `heal_action/amount` times the soldiers left, with the
    /// veterancy-2 and minesweeper bonuses, and x2 for Heavy Engineers (BUG-243).
    pub fn engineer_repair_rate(&self, sq: &Squad) -> f32 {
        let faction = self
            .players
            .get(sq.owner as usize)
            .map(|p| p.faction)
            .unwrap_or(sq.origin_faction);
        // Line infantry mends at its own rate and learns nothing at veterancy 2: the
        // `heal_action/amount` of each squad's own ability (Milestone 72, BUG-360).
        let line = [
            ("conscript", 1.06),
            ("penal", 1.06),
            ("volksgrenadier", 1.25),
            ("panzer_grenadier", 1.4),
        ]
        .into_iter()
        .find(|(squad, _)| sq.retail_squad.starts_with(squad));
        if let Some((_, rate)) = line {
            return rate * sq.models as f32;
        }
        let mut per_man = if faction == Faction::Okw || sq.retail_squad.starts_with("tommy") {
            REPAIR_HP_PER_MAN_SEC_FAST
        } else {
            REPAIR_HP_PER_MAN_SEC
        };
        if sq.vet_level >= 2 {
            per_man += repair_vet2_bonus(faction);
        }
        if sq.has_minesweeper && matches!(faction, Faction::Soviet | Faction::Wehrmacht) {
            per_man += 0.3;
        }
        let mut rate = per_man * sq.models as f32;
        if sq
            .commander_upgrades
            .contains(&crate::CommanderSquadUpgrade::HeavyEngineers)
        {
            rate *= crate::HEAVY_ENGINEER_REPAIR_MULT;
        }
        rate
    }
}

// ---- BUG-235: mortars do not suppress ------------------------------------------------------

/// Whether a detonating shell came from a mortar (a squad mortar, a mortar pit, a mortar
/// half-track): retail `m1_81mm_mortar_team_mp`, `grw34_81mm_mortar_mp` and the other
/// mortar weapons author no `suppression/amount`, only `area_effect/suppression`
/// multipliers (1.0 / 0.75 / 0.5) of that zero, so their shells suppress no one (BUG-235).
/// Rocket artillery (`is_mortar` in the sim's sense too) keeps its own authored amount.
pub fn is_mortar_shell(is_mortar: bool, role: crate::SquadRole, name: &str) -> bool {
    if role == crate::SquadRole::Mortar {
        return true;
    }
    is_mortar
        && role != crate::SquadRole::RocketArtillery
        && name.to_ascii_lowercase().contains("mortar")
}

// ---- BUG-236 / BUG-237: the Company Post's specialization tanks -----------------------------

/// The two tanks the British Company Post (`british_building_2_mp`, the sim's Motor Pool)
/// trains once its specialization is researched (BUG-236): `spawner_ext` slot 31
/// `comet_tank_squad_mp` behind `company_hammer_mp`, slot 32 `churchill_default_squad_mp`
/// behind `company_anvil_mp`. Prices are the retail `squad_cost_ext` (Comet 480 MP / 175
/// fuel, Churchill 490 / 165), both 60 s and 18 popcap. The gate is
/// [`crate::BuildingTech::unlocks_sbps`]. The M5 half-track and the Land Mattress are not
/// on the stock spawner (commander call-ins only, BUG-233/237).
///
/// The Centaur AA (BUG-146, M72) stands first: spawner item and ui slot 11 of the same
/// post, with no specialization gate, 320 MP / 100 fuel, 55 s, 10 popcap.
pub static BRITISH_SPEC_ROSTER: &[crate::RetailRosterUnit] = &[
    crate::RetailRosterUnit {
        faction: Faction::British,
        sbps: "centaur_aa_mk2_squad_mp",
        sbps_path: "attrib/sbps/races/british/vehicles/centaur_squad_mp/centaur_aa_mk2_squad_mp.rgd",
        name: "Centaur AA Mk. II",
        role: crate::SquadRole::LightTank,
        building: crate::BuildingKind::MotorPool,
        requires: None,
        manpower: 320.0,
        munitions: 0.0,
        fuel: 100.0,
        popcap: 10,
        build_secs: 55.0,
        models: 1,
    },
    crate::RetailRosterUnit {
        faction: Faction::British,
        sbps: "comet_tank_squad_mp",
        sbps_path: "attrib/sbps/races/british/vehicles/comet_tank_squad_mp/comet_tank_squad_mp.rgd",
        name: "Comet Heavy Cruiser Tank",
        role: crate::SquadRole::LightTank,
        building: crate::BuildingKind::MotorPool,
        requires: None,
        manpower: 480.0,
        munitions: 0.0,
        fuel: 175.0,
        popcap: 18,
        build_secs: 60.0,
        models: 1,
    },
    crate::RetailRosterUnit {
        faction: Faction::British,
        sbps: "churchill_default_squad_mp",
        sbps_path: "attrib/sbps/races/british/vehicles/churchill_squad/churchill_default_squad_mp.rgd",
        name: "Churchill Mk. VII Infantry Tank",
        role: crate::SquadRole::LightTank,
        building: crate::BuildingKind::MotorPool,
        requires: None,
        manpower: 490.0,
        munitions: 0.0,
        fuel: 165.0,
        popcap: 18,
        build_secs: 60.0,
        models: 1,
    },
];

/// The [`BRITISH_SPEC_ROSTER`] row of `sbps`, if it is one.
pub fn british_spec_unit(sbps: &str) -> Option<&'static crate::RetailRosterUnit> {
    BRITISH_SPEC_ROSTER.iter().find(|u| u.sbps == sbps)
}

impl SimWorld {
    /// The Company Post tanks `player_id` may train now (the Centaur at once, the Comet
    /// after Hammer, the Churchill after Anvil, with the Company Post standing). Render shows them as Company Post
    /// cards and orders them with [`crate::SimCommand::ProduceRetail`].
    pub fn british_company_post_spec_units(
        &self,
        player_id: crate::PlayerId,
    ) -> Vec<&'static crate::RetailRosterUnit> {
        BRITISH_SPEC_ROSTER
            .iter()
            .filter(|u| self.roster_unit_unlocked(player_id, u))
            .collect()
    }
}

// ---- BUG-245: British emplacements stay in friendly territory -------------------------------

/// Where a construction may stand (retail `construction_ext` flags, BUG-245).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerritoryRule {
    /// No territory rule.
    Anywhere,
    /// `must_be_in_territory`: a sector the builder's team owns (slit trenches).
    Friendly,
    /// `must_be_in_supply_territory` (and for the Forward Assembly `must_be_in_territory`):
    /// a sector the team owns and keeps connected to its HQ.
    FriendlySupplied,
    /// `must_be_in_supply_territory` with `must_not_be_in_command_territory`: supplied, but
    /// outside every base sector of the team (emplaced guns).
    SuppliedOutsideBase,
    /// `must_be_in_command_territory`: the builder's own base sector (base buildings).
    OwnBase,
}

/// The territory rule of a field construction of `faction`, from each blueprint's live
/// `construction_ext` flags (patch 4.0.24336.0). Milestone 69 (BUG-281): every army has
/// rules, not only the British.
///
/// * Bunkers, fighting positions, the DShK nest and the forward headquarters
///   (`bunker_mp`, `bunker_westgerman_mp`, `fighting_position_mp`, `brit_forward_hq_mp`):
///   `must_be_in_supply_territory`.
/// * Emplaced guns (`pak43_88mm_at_gun_mp`, the British mortar pit, Bofors and 17-pounder):
///   supplied ground, and `must_not_be_in_command_territory`.
/// * Slit trenches (`slit_trench_german_mp`, `slit_trench_sapper_mp`): `must_be_in_territory`.
/// * Sandbags, wire, tank traps and mines go anywhere; caches stand on their own points.
pub fn defense_territory_rule(kind: crate::FieldDefenseKind) -> TerritoryRule {
    use crate::FieldDefenseKind as K;
    match kind {
        K::MortarPit | K::Bofors | K::SeventeenPounder | K::Pak43 => {
            TerritoryRule::SuppliedOutsideBase
        }
        K::Bunker => TerritoryRule::FriendlySupplied,
        K::SlitTrench => TerritoryRule::Friendly,
        _ => TerritoryRule::Anywhere,
    }
}

impl SimWorld {
    /// Whether `player_id` may place a `kind` at `(x, z)` by its territory rule (BUG-245).
    /// Render asks this to tint the placement ghost. Maps without territory allow it.
    pub fn field_defense_territory_ok(
        &self,
        player_id: crate::PlayerId,
        kind: crate::FieldDefenseKind,
        x: f32,
        z: f32,
    ) -> bool {
        self.field_defense_territory_block(player_id, kind, x, z)
            .is_none()
    }
}

// ---- M66 state -----------------------------------------------------------------------------

/// Milestone 66 sim state: Forward Assembly research, emplacement abilities.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct M66State {
    /// Forward Assembly research under way, by field defense id.
    #[serde(default)]
    pub(crate) fa_research: BTreeMap<u32, FaResearch>,
    /// Forward Assembly upgrades finished, by field defense id.
    #[serde(default)]
    pub(crate) fa_done: BTreeMap<u32, ForwardAssemblyUpgrade>,
    /// Emplacement ability recharges left (s), by (field defense id, ability).
    #[serde(default)]
    pub(crate) ability_cooldowns: BTreeMap<(u32, EmplacementAbility), f32>,
    /// Emplacements told to hold their fire (`usf_hold_fire_mp`).
    #[serde(default)]
    pub(crate) hold_fire: BTreeSet<u32>,
    /// 17-pounders with the piercing shell loaded: seconds left.
    #[serde(default)]
    pub(crate) piercing: BTreeMap<u32, f32>,
    /// Emplacement rounds in the air or waiting their turn.
    #[serde(default)]
    pub(crate) rounds: Vec<EmplacementRound>,
    /// The tick each squad's current throw wind-up began (BUG-244): a move order in that
    /// same batch does not call it off.
    #[serde(default)]
    pub(crate) throw_started: BTreeMap<crate::SquadId, u64>,
    /// Set while a wound-up kit snare fires, so the kit runs its effect.
    #[serde(skip)]
    pub(crate) releasing_snare: bool,
}

/// A Forward Assembly upgrade under way.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FaResearch {
    pub upgrade: ForwardAssemblyUpgrade,
    pub remaining_secs: f32,
    pub total_secs: f32,
}

/// One emplacement round: it lands after `delay_secs`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EmplacementRound {
    pub defense_id: u32,
    pub owner: crate::PlayerId,
    pub team: crate::TeamId,
    pub x: f32,
    pub z: f32,
    pub delay_secs: f32,
    /// Seconds of those it spends in the air: until then it is still in the gun (M85).
    #[serde(default)]
    pub flight_secs: f32,
    pub kind: RoundKind,
    /// Where the gun stands whose shot event still has to be shown (a tank's smoke shell
    /// fired from a command, outside the tick): the next tick emits it.
    #[serde(default)]
    pub shot_from: Option<(f32, f32)>,
}

/// What an [`EmplacementRound`] does when it lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RoundKind {
    /// 3-inch light HE of a barrage ([`crate::m74`]), no suppression (BUG-235).
    MortarHe,
    /// 3-inch smoke.
    MortarSmoke,
    /// 40 mm suppressive round (`bofors_suppressive_barrage_round_item_mp`).
    BoforsSuppressive,
    /// A tank gun's smoke shell (Cromwell `cromwell_smoke_shell_shot_mp`, BUG-242): a
    /// smoke cloud where it lands.
    TankSmoke,
    /// The 10 lb shell of a mortar pit's heavy barrage (M74).
    MortarHeavyHe,
    /// A mortar pit's auto-fire shell (M74): no barrage, so no artillery zone warns of it.
    MortarAutoHe,
}

// ---- BUG-228: Forward Assembly upgrades -----------------------------------------------------

/// The two stock Forward Assembly (`brit_forward_hq_mp`) upgrades, mutually exclusive.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum ForwardAssemblyUpgrade {
    /// `fwd_hq_retreat_mp`: 200 MP, 30 s. Infantry retreat here when it is nearer than
    /// the HQ.
    RetreatPoint,
    /// `advanced_assembly_research_medics_mp`: 60 munitions, 25 s. Two medics heal nearby
    /// infantry.
    MedicStation,
}

impl ForwardAssemblyUpgrade {
    /// Retail `(manpower, munitions, seconds)`.
    pub fn terms(self) -> (f32, f32, f32) {
        match self {
            Self::RetreatPoint => (200.0, 0.0, 30.0),
            Self::MedicStation => (0.0, 60.0, 25.0),
        }
    }

    /// The bunker upgrade a render card for it sends ([`crate::SimCommand::UpgradeBunker`]):
    /// `Mg` stands for the retreat point (the Forward Assembly carries no MG).
    pub fn from_bunker(upgrade: crate::BunkerUpgrade) -> Option<Self> {
        match upgrade {
            crate::BunkerUpgrade::Mg => Some(Self::RetreatPoint),
            crate::BunkerUpgrade::Medic => Some(Self::MedicStation),
            crate::BunkerUpgrade::Command | crate::BunkerUpgrade::None => None,
        }
    }
}

/// What render shows on a Forward Assembly's upgrade card.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ForwardAssemblyStatus {
    /// The upgrade researched or under way, if any.
    pub upgrade: Option<ForwardAssemblyUpgrade>,
    /// 0..1 while researching, 1 once done.
    pub progress: f32,
    pub done: bool,
}

/// Whether placed construction `ebp` is a British Forward Assembly.
pub fn is_forward_assembly_ebp(ebp: &str) -> bool {
    ebp == "brit_forward_hq_mp" || ebp == "brit_forward_hq_commander_mp"
}

impl SimWorld {
    /// Whether field defense `id` is a British Forward Assembly.
    pub fn is_forward_assembly(&self, defense_id: u32) -> bool {
        self.retail_placed
            .get(&defense_id)
            .is_some_and(|p| is_forward_assembly_ebp(&p.ebp))
    }

    /// The Forward Assembly upgrade state of field defense `id` (BUG-228).
    pub fn forward_assembly_status(&self, defense_id: u32) -> ForwardAssemblyStatus {
        if let Some(&u) = self.m66.fa_done.get(&defense_id) {
            return ForwardAssemblyStatus {
                upgrade: Some(u),
                progress: 1.0,
                done: true,
            };
        }
        if let Some(r) = self.m66.fa_research.get(&defense_id) {
            let progress = (1.0 - r.remaining_secs / r.total_secs.max(0.01)).clamp(0.0, 1.0);
            return ForwardAssemblyStatus {
                upgrade: Some(r.upgrade),
                progress,
                done: false,
            };
        }
        ForwardAssemblyStatus {
            upgrade: None,
            progress: 0.0,
            done: false,
        }
    }

    /// Start a Forward Assembly upgrade: paid now, ready after its retail research time.
    /// Refused while another is under way or done (they are exclusive). Returns whether it
    /// started.
    pub(crate) fn start_forward_assembly_upgrade(
        &mut self,
        player_id: crate::PlayerId,
        defense_id: u32,
        upgrade: ForwardAssemblyUpgrade,
    ) -> bool {
        let Some((x, z)) = self
            .field_defenses
            .iter()
            .find(|d| {
                d.id == defense_id
                    && d.owner == player_id
                    && !d.destroyed
                    && d.hp > 0.0
                    && d.build_progress >= 0.999
            })
            .map(|d| (d.x, d.z))
        else {
            return false;
        };
        if !self.is_forward_assembly(defense_id)
            || self.m66.fa_done.contains_key(&defense_id)
            || self.m66.fa_research.contains_key(&defense_id)
            || self.m72.cards.assemblies.contains_key(&defense_id)
        {
            return false;
        }
        let (mp, mun, secs) = upgrade.terms();
        let Some(p) = self.players.get_mut(player_id as usize) else {
            return false;
        };
        if p.resources.manpower < mp || p.resources.munitions < mun {
            self.note_resource_denied(player_id, mp, mun, 0.0, 0);
            return false;
        }
        p.resources.manpower -= mp;
        p.resources.munitions -= mun;
        self.m66.fa_research.insert(
            defense_id,
            FaResearch {
                upgrade,
                remaining_secs: secs,
                total_secs: secs,
            },
        );
        self.push_ticker(x, z, "RESEARCHING", crate::TickerKind::Xp);
        true
    }

    fn step_forward_assembly_research(&mut self) {
        // A destroyed assembly loses its research and its upgrade.
        let gone: Vec<u32> = self
            .m66
            .fa_research
            .keys()
            .chain(self.m66.fa_done.keys())
            .copied()
            .filter(|id| {
                !self
                    .field_defenses
                    .iter()
                    .any(|d| d.id == *id && !d.destroyed && d.hp > 0.0)
            })
            .collect();
        for id in gone {
            self.m66.fa_research.remove(&id);
            self.m66.fa_done.remove(&id);
        }
        let mut finished = Vec::new();
        for (id, r) in &mut self.m66.fa_research {
            r.remaining_secs -= crate::SIM_DT;
            if r.remaining_secs <= 0.0 {
                finished.push((*id, r.upgrade));
            }
        }
        for (id, upgrade) in finished {
            self.m66.fa_research.remove(&id);
            self.m66.fa_done.insert(id, upgrade);
            if let Some(d) = self.field_defenses.iter().find(|d| d.id == id) {
                let (x, z) = (d.x, d.z);
                let label = match upgrade {
                    ForwardAssemblyUpgrade::RetreatPoint => "RETREAT POINT READY!",
                    ForwardAssemblyUpgrade::MedicStation => "MEDICAL STATION READY!",
                };
                self.push_ticker(x, z, label, crate::TickerKind::Xp);
            }
        }
    }

    /// Whether Forward Assembly `id` has finished `upgrade`.
    pub(crate) fn forward_assembly_has(
        &self,
        defense_id: u32,
        upgrade: ForwardAssemblyUpgrade,
    ) -> bool {
        self.m66.fa_done.get(&defense_id) == Some(&upgrade)
    }

    /// Forward Assemblies with a finished retreat point `player_id`'s infantry may retreat
    /// to: `(x, z)`.
    pub fn forward_assembly_retreat_points(&self, player_id: crate::PlayerId) -> Vec<(f32, f32)> {
        self.m66
            .fa_done
            .iter()
            .filter(|(_, u)| **u == ForwardAssemblyUpgrade::RetreatPoint)
            .filter_map(|(id, _)| {
                self.field_defenses
                    .iter()
                    .find(|d| d.id == *id && d.owner == player_id && !d.destroyed && d.hp > 0.0)
                    .map(|d| (d.x, d.z))
            })
            .chain(self.m72_retreat_posts(player_id))
            .collect()
    }
}

// ---- BUG-239 / 248: emplacement abilities ---------------------------------------------------

/// `brit_17_pounder_piercing_shell_ability_mp`: 60 munitions, 34 s, 90 s recharge. The
/// piercing round (`17_pounder_piercing_shot_mp`) deals its retail 320.
pub const PIERCING_SHOT_DAMAGE: f32 = 320.0;

/// The British emplacement abilities (BUG-239, BUG-248). Brace is
/// [`crate::SimCommand::BraceEmplacement`]; hold fire is
/// [`crate::SimCommand::ToggleEmplacementHoldFire`].
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum EmplacementAbility {
    /// Mortar pit `brit_3_inch_mortar_emplacement_barrage_mp`: 3 shells per tube, range
    /// 120 m, 20 s recharge, free.
    MortarBarrage,
    /// Mortar pit `brit_3_inch_mortar_emplacement_barrage_heavy_twin_mp`: 4 shells per
    /// tube, range 150 m, 100 s recharge, free, with Anvil or Hammer chosen (BUG-511).
    MortarHeavyBarrage,
    /// Mortar pit `brit_3_inch_mortar_emplacement_smoke_barrage_mp`: a creeping barrage of
    /// 5 smoke rounds along a 20 x 8 m box, range 150 m, 40 s recharge.
    MortarSmokeBarrage,
    /// Bofors `bofors_suppressive_barrage_ability_mp`: 25 rounds in a 2-10 m reticule,
    /// range 80 m, 80 s recharge.
    BoforsSuppressionBarrage,
    /// 17-pounder `brit_17_pounder_piercing_shell_ability_mp`: 60 munitions; 34 s of
    /// piercing rounds, 90 s recharge.
    PiercingShot,
}

/// What render shows on an emplacement ability card.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EmplacementAbilityView {
    pub ability: EmplacementAbility,
    pub cost_mun: f32,
    pub range_m: f32,
    pub recharge_secs: f32,
    /// Seconds of recharge left (0 = ready).
    pub cooldown_secs: f32,
    /// Seconds the effect still runs (piercing rounds loaded).
    pub active_secs: f32,
    /// Whether it needs a ground target.
    pub targeted: bool,
}

impl EmplacementAbility {
    /// The field defense that carries it.
    pub fn emplacement(self) -> crate::FieldDefenseKind {
        use crate::FieldDefenseKind as K;
        match self {
            Self::MortarBarrage | Self::MortarHeavyBarrage | Self::MortarSmokeBarrage => {
                K::MortarPit
            }
            Self::BoforsSuppressionBarrage => K::Bofors,
            Self::PiercingShot => K::SeventeenPounder,
        }
    }

    /// Retail `(munitions, range m, recharge s)`.
    pub fn terms(self) -> (f32, f32, f32) {
        match self {
            Self::MortarBarrage => (0.0, 120.0, 20.0),
            Self::MortarHeavyBarrage => (0.0, 150.0, 100.0),
            Self::MortarSmokeBarrage => (0.0, 150.0, 40.0),
            Self::BoforsSuppressionBarrage => (0.0, 80.0, 80.0),
            Self::PiercingShot => (60.0, 0.0, 90.0),
        }
    }

    pub fn targeted(self) -> bool {
        self != Self::PiercingShot
    }

    /// The abilities of an emplacement kind, in card order.
    pub fn for_kind(kind: crate::FieldDefenseKind) -> &'static [EmplacementAbility] {
        use crate::FieldDefenseKind as K;
        match kind {
            K::MortarPit => &[
                Self::MortarBarrage,
                Self::MortarHeavyBarrage,
                Self::MortarSmokeBarrage,
            ],
            K::Bofors => &[Self::BoforsSuppressionBarrage],
            K::SeventeenPounder => &[Self::PiercingShot],
            _ => &[],
        }
    }
}

impl SimWorld {
    /// The abilities of British emplacement `defense_id`, with their recharge (BUG-239/248).
    pub fn emplacement_abilities(&self, defense_id: u32) -> Vec<EmplacementAbilityView> {
        let Some(d) = self
            .field_defenses
            .iter()
            .find(|d| d.id == defense_id && !d.destroyed)
        else {
            return Vec::new();
        };
        if d.faction != Faction::British {
            return Vec::new();
        }
        EmplacementAbility::for_kind(d.kind)
            .iter()
            .filter(|a| self.emplacement_ability_unlocked(d.owner, **a))
            .map(|&a| {
                let (cost_mun, range_m, recharge_secs) = a.terms();
                EmplacementAbilityView {
                    ability: a,
                    cost_mun,
                    range_m,
                    recharge_secs,
                    cooldown_secs: self
                        .m66
                        .ability_cooldowns
                        .get(&(defense_id, a))
                        .copied()
                        .unwrap_or(0.0),
                    active_secs: if a == EmplacementAbility::PiercingShot {
                        self.m66.piercing.get(&defense_id).copied().unwrap_or(0.0)
                    } else {
                        0.0
                    },
                    targeted: a.targeted(),
                }
            })
            .collect()
    }

    /// Whether `player_id` may use `ability` yet: the pit's 10 lb shells come with
    /// `company_anvil_mp` or `company_hammer_mp` (M85, BUG-511).
    fn emplacement_ability_unlocked(
        &self,
        player_id: crate::PlayerId,
        ability: EmplacementAbility,
    ) -> bool {
        use crate::BuildingTech as T;
        ability != EmplacementAbility::MortarHeavyBarrage
            || self.has_building_tech(player_id, T::BritishAnvilSpec)
            || self.has_building_tech(player_id, T::BritishHammerSpec)
    }

    /// Whether emplacement `defense_id` is busy with a barrage.
    pub(crate) fn emplacement_barraging(&self, defense_id: u32) -> bool {
        (self.m66.rounds.iter())
            .any(|r| r.defense_id == defense_id && r.kind != RoundKind::MortarAutoHe)
    }

    /// Whether emplacement `defense_id` holds its fire.
    pub fn emplacement_hold_fire(&self, defense_id: u32) -> bool {
        self.m66.hold_fire.contains(&defense_id)
    }

    /// Seconds of piercing rounds the 17-pounder `defense_id` has left.
    pub fn piercing_shot_secs(&self, defense_id: u32) -> f32 {
        self.m66.piercing.get(&defense_id).copied().unwrap_or(0.0)
    }

    /// Toggle hold fire on a British Bofors, 17-pounder or mortar pit.
    pub(crate) fn toggle_emplacement_hold_fire(
        &mut self,
        player_id: crate::PlayerId,
        defense_id: u32,
    ) -> bool {
        use crate::FieldDefenseKind as K;
        let ok = self.field_defenses.iter().any(|d| {
            d.id == defense_id
                && d.owner == player_id
                && !d.destroyed
                && d.faction == Faction::British
                && matches!(d.kind, K::Bofors | K::SeventeenPounder | K::MortarPit)
        });
        if !ok {
            return false;
        }
        if !self.m66.hold_fire.remove(&defense_id) {
            self.m66.hold_fire.insert(defense_id);
        }
        true
    }

    /// Fire emplacement ability `ability` of `defense_id` at `(x, z)`. Returns whether it
    /// fired.
    pub(crate) fn use_emplacement_ability(
        &mut self,
        player_id: crate::PlayerId,
        defense_id: u32,
        ability: EmplacementAbility,
        x: f32,
        z: f32,
    ) -> bool {
        let Some((dx, dz, team)) = self
            .field_defenses
            .iter()
            .find(|d| {
                d.id == defense_id
                    && d.owner == player_id
                    && !d.destroyed
                    && d.hp > 0.0
                    && d.build_progress >= 0.999
                    && d.faction == Faction::British
                    && d.kind == ability.emplacement()
            })
            .map(|d| (d.x, d.z, d.team))
        else {
            return false;
        };
        if self
            .m66
            .ability_cooldowns
            .get(&(defense_id, ability))
            .is_some_and(|cd| *cd > 0.0)
        {
            return false;
        }
        // A braced emplacement holds every weapon (`enable_weapon_modifier` -1).
        if self.defense_braced(defense_id) {
            return false;
        }
        if !self.emplacement_ability_unlocked(player_id, ability) {
            return false;
        }
        let (cost_mun, range, recharge) = ability.terms();
        let dist = crate::dist_sq(dx, dz, x, z).sqrt();
        if ability.targeted() && dist > range {
            return false;
        }
        // Milestone 85 (BUG-516): the barrage weapon's own minimum range.
        if ability.targeted() && dist < self.m85_emplacement_min_range(defense_id, ability) {
            self.push_ticker(x, z, "TOO CLOSE: MINIMUM RANGE", crate::TickerKind::Bounce);
            return false;
        }
        let Some(p) = self.players.get_mut(player_id as usize) else {
            return false;
        };
        if p.resources.munitions < cost_mun {
            self.note_resource_denied(player_id, 0.0, cost_mun, 0.0, 0);
            return false;
        }
        p.resources.munitions -= cost_mun;
        self.m66
            .ability_cooldowns
            .insert((defense_id, ability), recharge);
        if ability == EmplacementAbility::PiercingShot {
            self.m66.piercing.insert(defense_id, 34.0);
            self.push_ticker(dx, dz, "PIERCING SHOT", crate::TickerKind::Xp);
        } else {
            self.m85_emplacement_barrage(player_id, team, defense_id, ability, (dx, dz), (x, z));
        }
        true
    }

    fn step_emplacement_abilities(&mut self) {
        let dt = crate::SIM_DT;
        self.m66.ability_cooldowns.retain(|_, cd| {
            *cd -= dt;
            *cd > 0.0
        });
        self.m66.piercing.retain(|_, s| {
            *s -= dt;
            *s > 0.0
        });
        let alive: BTreeSet<u32> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.hp > 0.0)
            .map(|d| d.id)
            .collect();
        self.m66.hold_fire.retain(|id| alive.contains(id));
        if self.m66.rounds.is_empty() {
            return;
        }
        // Milestone 85 (BUG-516): a round still in a gun that is destroyed or braced is never
        // fired.
        let silent: BTreeSet<u32> = (self.m66.rounds.iter())
            .map(|r| r.defense_id)
            .filter(|id| !alive.contains(id) || self.defense_braced(*id))
            .collect();
        self.m66.rounds.retain(|r| {
            r.kind == RoundKind::TankSmoke
                || r.delay_secs <= r.flight_secs
                || !silent.contains(&r.defense_id)
        });
        let guns: BTreeMap<u32, (f32, f32)> = self
            .field_defenses
            .iter()
            .map(|d| (d.id, (d.x, d.z)))
            .collect();
        // The gun's shot shows on the tick after a command fired it.
        for r in &mut self.m66.rounds {
            if let Some(from) = r.shot_from.take() {
                self.last_shots.push(crate::ShotEvent {
                    from,
                    to: (r.x, r.z),
                    team: r.team,
                    is_cannon: true,
                    hit: true,
                    penetrated: false,
                    is_sniper: false,
                    sniper_kill: false,
                    weapon_stem: crate::m36::WeaponStem::EMPTY,
                });
            }
        }
        let mut landed = Vec::new();
        let mut i = 0;
        while i < self.m66.rounds.len() {
            let r = &mut self.m66.rounds[i];
            let in_gun = r.delay_secs > r.flight_secs;
            r.delay_secs -= dt;
            if in_gun
                && r.delay_secs <= r.flight_secs
                && let Some(&from) = guns.get(&r.defense_id)
            {
                self.last_shots.push(crate::ShotEvent {
                    from,
                    to: (r.x, r.z),
                    team: r.team,
                    is_cannon: true,
                    hit: true,
                    penetrated: true,
                    is_sniper: false,
                    sniper_kill: false,
                    weapon_stem: crate::m36::WeaponStem::EMPTY,
                });
            }
            if self.m66.rounds[i].delay_secs <= 0.0 {
                landed.push(self.m66.rounds.remove(i));
            } else {
                i += 1;
            }
        }
        for r in landed {
            match r.kind {
                RoundKind::MortarHe
                | RoundKind::MortarHeavyHe
                | RoundKind::MortarAutoHe
                | RoundKind::BoforsSuppressive => self.m85_land_emplacement_shell(&r),
                RoundKind::MortarSmoke | RoundKind::TankSmoke => {
                    let (radius, secs) = if r.kind == RoundKind::TankSmoke {
                        (crate::SMOKE_ZONE_RADIUS, crate::SMOKE_ZONE_SECS)
                    } else {
                        (
                            crate::m50::SMOKE_ROUND_RADIUS_M,
                            crate::m50::OFFMAP_SMOKE_SECS,
                        )
                    };
                    let id = self.next_fx_id;
                    self.next_fx_id += 1;
                    self.smoke_clouds.push(crate::SmokeCloud {
                        id,
                        x: r.x,
                        z: r.z,
                        radius,
                        remaining_secs: secs,
                    });
                }
            }
        }
    }

    /// Damage a 17-pounder shot deals: the retail piercing round while loaded.
    pub(crate) fn seventeen_pounder_damage(&self, defense_id: u32, base: f32) -> f32 {
        if self.m66.piercing.get(&defense_id).is_some_and(|s| *s > 0.0) {
            PIERCING_SHOT_DAMAGE.max(base)
        } else {
            base
        }
    }

    /// Per tick (before combat): Forward Assembly research, emplacement abilities, AT
    /// snares that finish their wind-up.
    pub(crate) fn step_m66(&mut self) {
        self.step_forward_assembly_research();
        self.step_emplacement_abilities();
        self.step_pending_snares();
    }

    /// Words of the M66 state for [`SimWorld::state_hash`].
    pub(crate) fn m66_hash_words(&self) -> Vec<u64> {
        let mut out = Vec::new();
        for (id, r) in &self.m66.fa_research {
            out.push(
                u64::from(*id)
                    ^ (u64::from(r.remaining_secs.to_bits()) << 24)
                    ^ 0x6601_0000_0000_0000,
            );
        }
        for (id, u) in &self.m66.fa_done {
            out.push(u64::from(*id) ^ ((*u as u64) << 40) ^ 0x6602_0000_0000_0000);
        }
        for ((id, a), cd) in &self.m66.ability_cooldowns {
            out.push(
                u64::from(*id)
                    ^ ((*a as u64) << 32)
                    ^ (u64::from(cd.to_bits()) << 8)
                    ^ 0x6603_0000_0000_0000,
            );
        }
        for id in &self.m66.hold_fire {
            out.push(u64::from(*id) ^ 0x6604_0000_0000_0000);
        }
        for (id, s) in &self.m66.piercing {
            out.push(u64::from(*id) ^ (u64::from(s.to_bits()) << 16) ^ 0x6605_0000_0000_0000);
        }
        for (id, t) in &self.m66.throw_started {
            out.push(u64::from(*id) ^ (*t << 24) ^ 0x6607_0000_0000_0000);
        }
        for sq in self.squads.values() {
            if let Some(p) = &sq.pending_snare {
                out.push(
                    u64::from(sq.id)
                        ^ (u64::from(p.windup_remaining.to_bits()) << 24)
                        ^ 0x6608_0000_0000_0000,
                );
            }
        }
        for r in &self.m66.rounds {
            out.push(
                u64::from(r.defense_id)
                    ^ (u64::from(r.x.to_bits()) << 8)
                    ^ (u64::from(r.z.to_bits()) << 24)
                    ^ (u64::from(r.delay_secs.to_bits()) << 32)
                    ^ 0x6606_0000_0000_0000,
            );
        }
        out
    }
}

// ---- BUG-247: Firefly Tulip rockets are a paid upgrade --------------------------------------

/// The Firefly's retail Tulip upgrade (`upgrade/british/firefly_tulip_rocket`): 30
/// munitions, 10 s, in supply; it fits `brit_firefly_tulip_slot_item` and opens
/// `firefly_tulip_rocket_barrage_skill_shot_mp` (gate `squad:firefly_tulip_rocket`).
pub const FIREFLY_TULIP_UPGRADE: &str = "firefly_tulip_rocket";
/// Upgrades the hub put on a squad card against the archive, by JD's call: the Firefly's
/// Tulip rockets are a paid upgrade (BUG-247). Squad-kit audits treat them as intended.
pub const SIM_ADDED_UPGRADES: &[&str] = &[FIREFLY_TULIP_UPGRADE];
pub const FIREFLY_TULIP_COST_MUN: f32 = 30.0;
pub const FIREFLY_TULIP_SECS: f32 = 10.0;
/// `firefly_tulip_rocket_barrage_skill_shot_mp`: two `artillery_attack` actions
/// (hardpoints 3 and 4, one salvo each): a two-rocket volley. 80 munitions, 80 s recharge.
pub const FIREFLY_TULIP_ABILITY: &str = "firefly_tulip_rocket_barrage_skill_shot_mp";
pub const FIREFLY_TULIP_ROCKETS: u8 = 2;
pub const FIREFLY_TULIP_INTERVAL_SECS: f32 = 0.35;

/// Repair a retail kit the extractor cannot read whole (BUG-247): the Firefly's kit lists
/// only the Tank Commander upgrade, so its Tulip gate passed as an unmodeled marker and the
/// rockets were always on, one rocket a volley. This adds the Tulip upgrade and the
/// two-rocket volley. Other kits pass unchanged.
pub fn patch_retail_kit(kit: &mut crate::squad_kits::RetailSquadKit) {
    if !kit
        .abilities
        .iter()
        .any(|a| a.stem == FIREFLY_TULIP_ABILITY)
    {
        return;
    }
    if !kit.upgrades.iter().any(|u| u.stem == FIREFLY_TULIP_UPGRADE) {
        kit.upgrades
            .push(crate::squad_kits::RetailSquadUpgradeSpec {
                stem: FIREFLY_TULIP_UPGRADE.into(),
                display_name: "Tulip Rockets".into(),
                icon_name: "Icons_upgrades_icon_upgrade_british_tulip_rockets".into(),
                ui_pos_raw: 2,
                cost_mun: FIREFLY_TULIP_COST_MUN,
                time_secs: FIREFLY_TULIP_SECS,
                grants_slot_items: vec!["brit_firefly_tulip_slot_item".into()],
                ..Default::default()
            });
    }
    for a in &mut kit.abilities {
        if a.stem == FIREFLY_TULIP_ABILITY {
            a.shells = FIREFLY_TULIP_ROCKETS;
            a.shell_interval_secs = FIREFLY_TULIP_INTERVAL_SECS;
            if !a.gates.iter().any(|g| g == "squad:firefly_tulip_rocket") {
                a.gates.push("squad:firefly_tulip_rocket".into());
            }
        }
    }
}

impl Squad {
    /// Whether this Firefly has bought its Tulip rockets (BUG-247): render shows the
    /// rocket rails once it has.
    pub fn has_tulip_rockets(&self) -> bool {
        self.installed_upgrades
            .iter()
            .any(|u| u == FIREFLY_TULIP_UPGRADE)
    }
}

// ---- BUG-242: the Cromwell's smoke is a main-gun shell ------------------------------------

/// Flight of a tank's smoke shell before the cloud blooms.
pub const TANK_SMOKE_SHELL_FLIGHT_SECS: f32 = 0.5;

impl SimWorld {
    /// Fire a smoke shell from `squad_id`'s main gun at `aim` (clamped to `range_m`): the
    /// turret turns, the gun fires (a cannon [`crate::ShotEvent`]) and smoke blooms where
    /// the shell lands, not on the tank (retail `cromwell_smoke_shell_shot_mp`: 20 MU,
    /// range 45, 15 s recharge, BUG-242).
    pub(crate) fn fire_tank_smoke_shell(
        &mut self,
        squad_id: crate::SquadId,
        aim: (f32, f32),
        range_m: f32,
    ) {
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        let (sx, sz, owner, team) = (sq.x, sq.z, sq.owner, sq.team);
        let d = crate::dist_sq(sx, sz, aim.0, aim.1).sqrt();
        let aim = if range_m > 0.0 && d > range_m {
            (
                sx + (aim.0 - sx) / d * range_m,
                sz + (aim.1 - sz) / d * range_m,
            )
        } else {
            aim
        };
        sq.turret_yaw = (aim.0 - sx).atan2(aim.1 - sz);
        self.m66.rounds.push(EmplacementRound {
            defense_id: 0,
            owner,
            team,
            x: aim.0,
            z: aim.1,
            delay_secs: TANK_SMOKE_SHELL_FLIGHT_SECS,
            flight_secs: TANK_SMOKE_SHELL_FLIGHT_SECS,
            kind: RoundKind::TankSmoke,
            shot_from: Some((sx, sz)),
        });
    }
}

// ---- BUG-244: throw wind-ups -----------------------------------------------------------------

/// Retail `panzerfaust_atw_mp`: `fire/wind_up` 1.53 s plus `ready_aim_time` and
/// `fire_aim_time` 0.125 s each, the 1.655 s the Grenadier and Volksgrenadier kits author.
pub const PANZERFAUST_WINDUP_SECS: f32 = 1.655;
/// A snare whose kit authors no wind-up.
pub const DEFAULT_SNARE_WINDUP_SECS: f32 = 1.0;

/// An AT snare being readied (BUG-244).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PendingSnare {
    /// The vehicle aimed at, when there is one.
    pub target_squad: Option<crate::SquadId>,
    /// The point aimed at (followed when the target moves).
    pub x: f32,
    pub z: f32,
    pub windup_remaining: f32,
    pub windup_total: f32,
    /// The kit ability that fires (`None`: the legacy [`crate::SimCommand::ThrowAtGrenade`]).
    #[serde(default)]
    pub kit_spec: Option<Box<crate::squad_kits::RetailAbilitySpec>>,
}

/// What a squad is winding up (BUG-244), for render's kneel / load / aim / throw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThrowWindupKind {
    /// A hand grenade, Molotov, bundle or satchel.
    Grenade,
    /// A rifle grenade.
    RifleGrenade,
    /// A Panzerfaust, RPG, AT rifle grenade or HEAT grenade.
    AtSnare,
}

/// A throw being wound up (BUG-244).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThrowWindup {
    pub kind: ThrowWindupKind,
    pub target: (f32, f32),
    pub remaining_secs: f32,
    /// The whole wind-up, when known (snares; grenades report `None`).
    pub total_secs: Option<f32>,
}

impl Squad {
    /// The throw this squad is winding up, if any (BUG-244): it stands, loads and aims
    /// until `remaining_secs` runs out, then the grenade or snare flies. Dying, retreating
    /// or a move order calls it off.
    pub fn active_throw_windup(&self) -> Option<ThrowWindup> {
        if let Some(p) = &self.pending_snare {
            return Some(ThrowWindup {
                kind: ThrowWindupKind::AtSnare,
                target: (p.x, p.z),
                remaining_secs: p.windup_remaining.max(0.0),
                total_secs: Some(p.windup_total),
            });
        }
        self.pending_throw.map(|t| ThrowWindup {
            kind: if t.payload == crate::GrenadePayload::RifleGrenade {
                ThrowWindupKind::RifleGrenade
            } else {
                ThrowWindupKind::Grenade
            },
            target: (t.target_x, t.target_z),
            remaining_secs: t.windup_remaining.max(0.0),
            total_secs: None,
        })
    }
}

impl SimWorld {
    /// The retail wind-up of the snare `sq` throws: its kit ability's `windup_secs`, else
    /// the Panzerfaust's 1.655 s for a Panzerfaust, else 1 s.
    pub fn snare_windup_secs(&self, sq: &Squad) -> f32 {
        let faction = self
            .players
            .get(sq.owner as usize)
            .map_or(sq.origin_faction, |p| p.faction);
        let snare = crate::stats::retail_at_snare_for_squad(faction, &sq.retail_squad);
        if let Some(w) = self
            .squad_kit(sq)
            .and_then(|k| k.ability(snare.ability))
            .map(|a| a.windup_secs)
            .filter(|w| *w > 0.0)
        {
            return w;
        }
        if snare.weapon.contains("panzerfaust") {
            PANZERFAUST_WINDUP_SECS
        } else {
            DEFAULT_SNARE_WINDUP_SECS
        }
    }

    /// [`crate::SimCommand::ThrowAtGrenade`]: when the squad may throw and a vehicle is in
    /// reach, it stops and aims; [`Self::step_pending_snares`] fires it after the wind-up
    /// (paying then, with every check run again).
    pub(crate) fn queue_at_snare(
        &mut self,
        player_id: crate::PlayerId,
        squad_id: crate::SquadId,
        x: f32,
        z: f32,
    ) {
        let Some(faction) = self.players.get(player_id as usize).map(|p| p.faction) else {
            return;
        };
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        if sq.owner != player_id
            || sq.models == 0
            || sq.retreating
            || sq.pending_snare.is_some()
            || sq.at_grenade_cooldown_ticks > 0
            || !crate::m60::snare_role(faction, sq.role)
            || !self.m60_snare_unlocked(player_id)
            || self.players[player_id as usize].resources.munitions < self.m60_snare_cost(player_id)
        {
            return;
        }
        let snare = *crate::stats::retail_at_snare_for_squad(faction, &sq.retail_squad);
        let reach = snare.range
            * self.bulletin_target_mult(
                player_id,
                snare.ability,
                crate::BulletinStat::AbilityRange,
            );
        let (sx, sz, team) = (sq.x, sq.z, sq.team);
        let target = self
            .squads
            .values()
            .filter(|t| t.team != team && t.models > 0 && t.role.is_vehicle())
            .filter(|t| crate::dist_sq(sx, sz, t.x, t.z) <= reach * reach)
            .min_by(|a, b| {
                crate::dist_sq(x, z, a.x, a.z).total_cmp(&crate::dist_sq(x, z, b.x, b.z))
            })
            .map(|t| (t.id, t.x, t.z));
        let Some((tid, tx, tz)) = target else {
            return;
        };
        let windup = self.snare_windup_secs(sq);
        self.begin_snare(squad_id, Some(tid), (tx, tz), windup, None);
    }

    /// A kit AT snare ([`crate::squad_kits::AbilityArchetype::AtGrenade`]): aim now, fire
    /// after the kit's `windup_secs`.
    pub(crate) fn queue_kit_snare(
        &mut self,
        squad_id: crate::SquadId,
        spec: &crate::squad_kits::RetailAbilitySpec,
        aim: (f32, f32),
        target_squad: Option<crate::SquadId>,
    ) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        if sq.pending_snare.is_some() || sq.models == 0 || sq.retreating {
            return false;
        }
        let windup = if spec.windup_secs > 0.0 {
            spec.windup_secs
        } else {
            self.snare_windup_secs(sq)
        };
        self.begin_snare(
            squad_id,
            target_squad,
            aim,
            windup,
            Some(Box::new(spec.clone())),
        );
        true
    }

    fn begin_snare(
        &mut self,
        squad_id: crate::SquadId,
        target_squad: Option<crate::SquadId>,
        aim: (f32, f32),
        windup: f32,
        kit_spec: Option<Box<crate::squad_kits::RetailAbilitySpec>>,
    ) {
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        sq.waypoints.clear();
        sq.target_pos = None;
        sq.cur_speed = 0.0;
        crate::m26::face_or_turn(sq, (aim.0 - sq.x).atan2(aim.1 - sq.z));
        sq.pending_snare = Some(PendingSnare {
            target_squad,
            x: aim.0,
            z: aim.1,
            windup_remaining: windup,
            windup_total: windup,
            kit_spec,
        });
    }

    /// Wind AT snares up; fire the ones that are ready. A dead or retreating thrower drops
    /// its snare unpaid.
    fn step_pending_snares(&mut self) {
        let mut ready = Vec::new();
        for sq in self.squads.values_mut() {
            let Some(p) = sq.pending_snare.as_mut() else {
                continue;
            };
            if sq.models == 0 || sq.retreating {
                sq.pending_snare = None;
                continue;
            }
            p.windup_remaining -= crate::SIM_DT;
            sq.cur_speed = 0.0;
            if p.windup_remaining <= 0.0 {
                ready.push((sq.id, sq.owner, sq.pending_snare.take().expect("checked")));
            }
        }
        let started = &mut self.m66.throw_started;
        let squads = &self.squads;
        started.retain(|id, _| {
            squads
                .get(id)
                .is_some_and(|s| s.pending_throw.is_some() || s.pending_snare.is_some())
        });
        for (id, owner, p) in ready {
            // BUG-474 (M84): a snare whose wind-up has begun follows the vehicle it was aimed
            // at out to its leash (cast range + 12 m): backing off does not cancel it. A
            // target beyond the leash, or dead, calls it off unpaid.
            let leash = self.snare_leash_m(id, p.kit_spec.as_deref());
            if let Some(t) = p.target_squad
                && !self.m84_snare_in_leash(id, t, leash)
            {
                if let Some(sq) = self.squads.get(&id) {
                    let (x, z) = (sq.x, sq.z);
                    self.push_ticker(x, z, "TARGET OUT OF RANGE", crate::TickerKind::Bounce);
                }
                continue;
            }
            // Follow the target.
            let aim = p
                .target_squad
                .and_then(|t| self.squads.get(&t))
                .filter(|t| t.models > 0)
                .map_or((p.x, p.z), |t| (t.x, t.z));
            self.m84.release = Some(crate::m84::SnareRelease {
                target: p.target_squad,
                leash_m: leash,
            });
            match p.kit_spec {
                Some(spec) => {
                    self.m66.releasing_snare = true;
                    self.execute_kit_ability(id, &spec, aim, p.target_squad, None);
                    self.m66.releasing_snare = false;
                }
                None => {
                    // BUG-448 (M79): the wound-up snare is in the air: it homes on its target
                    // out to the weapon's reach, never misses for range.
                    self.m66.releasing_snare = true;
                    self.try_throw_at_grenade(owner, id, aim.0, aim.1);
                    self.m66.releasing_snare = false;
                }
            }
            self.m84.release = None;
        }
    }

    /// An order to move, retreat, capture or stop calls off a wind-up begun on an earlier
    /// tick (BUG-244); the snare is not paid.
    pub(crate) fn m66_cancel_throw_on_move(
        &mut self,
        player_id: crate::PlayerId,
        cmd: &crate::SimCommand,
    ) {
        use crate::SimCommand as C;
        let id = match cmd {
            C::Move { squad_id, .. }
            | C::AttackMove { squad_id, .. }
            | C::Retreat { squad_id }
            | C::Capture { squad_id, .. }
            | C::Stop { squad_id } => *squad_id,
            _ => return,
        };
        if self.m66.throw_started.get(&id) == Some(&self.tick) {
            return;
        }
        if let Some(sq) = self.squads.get_mut(&id).filter(|s| s.owner == player_id) {
            sq.pending_throw = None;
            sq.pending_snare = None;
            self.m66.throw_started.remove(&id);
            self.m58.pending_volleys.remove(&id);
        }
    }
}

// ---- BUG-232: British caches on the Infantry Section ----------------------------------------

/// Constructions the hub moved to another builder against the archive, by JD's call
/// (BUG-232): the British munitions and fuel caches are on `sapper_squad_mp`'s retail menu
/// (ui 31 / 32) and the sim puts them on the Infantry Section (`tommy_squad_mp`).
/// `(ebp, retail builder, sim builder)`.
pub const MOVED_CONSTRUCTIONS: &[(&str, &str, &str)] = &[
    (
        "observation_post_munition_british_mp",
        "sapper_squad_mp",
        "tommy_squad_mp",
    ),
    (
        "observation_post_fuel_british_mp",
        "sapper_squad_mp",
        "tommy_squad_mp",
    ),
];

/// The Infantry Section's own two retail caches: the same buildings as the Sappers' that
/// [`MOVED_CONSTRUCTIONS`] already puts on its menu.
pub const SECTION_CACHES: [&str; 2] = ["observation_post_munition_mp", "observation_post_fuel_mp"];

#[cfg(test)]
impl SimWorld {
    /// Tests: run every AT snare wind-up to its end now (BUG-244), as if its 1-2 s passed
    /// with the world standing still.
    pub(crate) fn finish_snare_windups(&mut self) {
        for sq in self.squads.values_mut() {
            if let Some(p) = sq.pending_snare.as_mut() {
                p.windup_remaining = 0.0;
            }
        }
        self.step_pending_snares();
    }
}

// ---- BUG-246 / BUG-241: what the AI sees of armour and artillery --------------------------

/// A squad whose weapons reach this near-range penetration can hurt a tank: a Panzerschreck,
/// bazooka, PIAT or PTRS (an MG42's 2-3 or a rifle's 1 cannot).
pub const ANTI_TANK_PEN_MIN: f32 = 50.0;
/// Seen enemy artillery zones never shrink below this radius (m).
pub const ARTILLERY_ZONE_MIN_RADIUS_M: f32 = 8.0;
/// Off-map shells landing this near the first shell of a group count as one strike (m).
const ARTILLERY_CLUSTER_M: f32 = 30.0;

/// Whether an enemy of `role` is a tank: a cannon on tracks that bare infantry cannot hurt.
pub fn is_tank_role(role: crate::SquadRole) -> bool {
    matches!(
        role,
        crate::SquadRole::AssaultGun
            | crate::SquadRole::LightTank
            | crate::SquadRole::TankDestroyer
    )
}

/// Whether `sq` can hurt armour on its own: an AT gun or armed vehicle, or a squad
/// carrying a launcher or AT rifle ([`ANTI_TANK_PEN_MIN`]).
pub fn squad_is_anti_tank(sq: &Squad) -> bool {
    use crate::SquadRole as R;
    matches!(
        sq.role,
        R::AtGun | R::AssaultGun | R::LightTank | R::TankDestroyer
    ) || sq.max_penetration() >= ANTI_TANK_PEN_MIN
}

/// An enemy artillery strike the observer's team can see land or aim: shells will fall
/// inside `radius` of `(x, z)` for about `secs_left` more seconds (BUG-241).
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct ArtilleryZone {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub secs_left: f32,
}

impl ArtilleryZone {
    /// Whether `(x, z)` lies within `margin` of the zone.
    pub fn covers(&self, x: f32, z: f32, margin: f32) -> bool {
        crate::dist_sq(x, z, self.x, self.z) <= (self.radius + margin).powi(2)
    }
}

/// Milestone 66 observation fields ([`crate::PlayerObservation::m66`]).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct M66Observation {
    /// Own squads that can hurt armour ([`squad_is_anti_tank`]).
    #[serde(default)]
    pub anti_tank: Vec<crate::SquadId>,
    /// Enemy artillery strikes in the team's sight: off-map barrages (commander calls and
    /// kit off-map calls), on-map kit barrages, rocket artillery salvos, emplacement
    /// barrages and strafing runs.
    #[serde(default)]
    pub artillery: Vec<ArtilleryZone>,
}

impl SimWorld {
    /// The [`M66Observation`] of `player_id`.
    pub(crate) fn m66_observation(&self, player_id: crate::PlayerId) -> M66Observation {
        let Some(player) = self.players.get(player_id as usize) else {
            return M66Observation::default();
        };
        let team = player.team;
        let anti_tank = self
            .squads
            .values()
            .filter(|s| s.owner == player_id && s.models > 0 && squad_is_anti_tank(s))
            .map(|s| s.id)
            .collect();
        M66Observation {
            anti_tank,
            artillery: self.seen_artillery_zones(team),
        }
    }

    /// Enemy artillery zones `team` can see ([`ArtilleryZone`]).
    pub fn seen_artillery_zones(&self, team: crate::TeamId) -> Vec<ArtilleryZone> {
        let seen = |x: f32, z: f32| self.is_point_visible_to_team(team, x, z);
        let mut zones: Vec<ArtilleryZone> = Vec::new();

        // Off-map shells (commander barrages and kit off-map calls): no firing squad.
        // Grouped by caller and call name, then by distance to the group's first shell.
        struct Cluster<'a> {
            key: (crate::PlayerId, &'a str),
            first: (f32, f32),
            shells: Vec<(f32, f32, f32, f32)>,
        }
        let mut clusters: Vec<Cluster> = Vec::new();
        for g in self.grenades.iter().filter(|g| {
            g.owner_team != team
                && g.source_mortar
                && g.source_squad.is_none()
                && g.fuse_remaining > 0.0
        }) {
            let key = (g.source_player, g.source_name.as_str());
            let shell = (
                g.target_x,
                g.target_z,
                g.payload.blast().0,
                g.fuse_remaining,
            );
            match clusters.iter_mut().find(|c| {
                c.key == key
                    && crate::dist_sq(c.first.0, c.first.1, g.target_x, g.target_z)
                        <= ARTILLERY_CLUSTER_M.powi(2)
            }) {
                Some(c) => c.shells.push(shell),
                None => clusters.push(Cluster {
                    key,
                    first: (g.target_x, g.target_z),
                    shells: vec![shell],
                }),
            }
        }
        for c in &clusters {
            if !c.shells.iter().any(|s| seen(s.0, s.1)) {
                continue;
            }
            zones.push(zone_of(&c.shells));
        }

        // On-map kit barrages (mortar and howitzer barrage abilities).
        for b in self
            .m23
            .barrages
            .iter()
            .filter(|b| b.team != team && b.shells_remaining > 0)
        {
            let secs = b.next_shell_secs.max(0.0)
                + b.interval_secs * (b.shells_remaining.saturating_sub(1)) as f32;
            if let Some(z) = line_zone(b.target, b.creep_end, b.radius + b.scatter, secs + 2.0)
                && (seen(b.target.0, b.target.1) || b.creep_end.is_some_and(|e| seen(e.0, e.1)))
            {
                zones.push(z);
            }
        }

        // Rocket artillery salvos.
        for sq in self
            .squads
            .values()
            .filter(|s| s.team != team && s.models > 0)
        {
            let Some(b) = sq.active_barrage.as_ref() else {
                continue;
            };
            if b.rockets_remaining == 0 {
                continue;
            }
            let secs = b.windup_remaining.max(0.0)
                + b.next_rocket_secs.max(0.0)
                + b.interval_secs * (b.rockets_remaining.saturating_sub(1)) as f32;
            let target = (b.target_x, b.target_z);
            if let Some(z) = line_zone(target, b.creep_end, b.radius + b.scatter, secs + 2.0)
                && (seen(target.0, target.1) || b.creep_end.is_some_and(|e| seen(e.0, e.1)))
            {
                zones.push(z);
            }
        }

        // Emplacement barrages (BUG-239): high-explosive and suppressive rounds, per gun.
        let mut by_gun: BTreeMap<u32, Vec<(f32, f32, f32, f32)>> = BTreeMap::new();
        for r in self.m66.rounds.iter().filter(|r| r.team != team) {
            let harmless = matches!(r.kind, RoundKind::MortarSmoke | RoundKind::MortarAutoHe);
            let Some(blast) = r
                .kind
                .weapon()
                .filter(|_| !harmless)
                .and_then(|w| self.indirect_shell(w))
                .map(|s| s.aoe_radius)
            else {
                continue;
            };
            by_gun
                .entry(r.defense_id)
                .or_default()
                .push((r.x, r.z, blast, r.delay_secs));
        }
        for shells in by_gun.values() {
            if shells.iter().any(|s| seen(s.0, s.1)) {
                zones.push(zone_of(shells));
            }
        }

        // Milestone 85 (BUG-517): the red signal smoke of a British base barrage stands on
        // its target from the call to the last shell. No one read it.
        for s in &self.m84.signal_smokes {
            let hostile = self
                .players
                .get(s.owner as usize)
                .is_some_and(|p| p.team != team);
            if hostile && seen(s.x, s.z) {
                zones.push(ArtilleryZone {
                    x: s.x,
                    z: s.z,
                    radius: crate::m84b::SIGNAL_SMOKE_ZONE_M,
                    secs_left: s.secs_left,
                });
            }
        }

        // Strafing runs and bombing corridors (BUG-096): a row of discs along the corridor.
        for s in self
            .m55
            .strikes
            .iter()
            .filter(|s| s.team != team && s.elapsed_secs < s.last_impact_secs)
        {
            let (a, b) = (s.corridor_start(), s.corridor_end());
            if !(seen(a.0, a.1) || seen(b.0, b.1) || seen(s.x, s.z)) {
                continue;
            }
            let len = crate::dist_sq(a.0, a.1, b.0, b.1).sqrt();
            let hw = s.corridor_half_width_m.max(1.0);
            let n = ((len / (2.0 * hw)).ceil() as usize).clamp(1, 8);
            let radius = (len / (2.0 * n as f32)).max(hw) * 1.1;
            let secs = s.last_impact_secs - s.elapsed_secs;
            for i in 0..n {
                let t = (i as f32 + 0.5) / n as f32;
                zones.push(ArtilleryZone {
                    x: a.0 + (b.0 - a.0) * t,
                    z: a.1 + (b.1 - a.1) * t,
                    radius: radius.max(ARTILLERY_ZONE_MIN_RADIUS_M),
                    secs_left: secs,
                });
            }
        }
        zones
    }
}

/// The disc around a group of shells `(x, z, blast radius, secs left)`.
fn zone_of(shells: &[(f32, f32, f32, f32)]) -> ArtilleryZone {
    let n = shells.len().max(1) as f32;
    let cx = shells.iter().map(|s| s.0).sum::<f32>() / n;
    let cz = shells.iter().map(|s| s.1).sum::<f32>() / n;
    let radius = shells
        .iter()
        .map(|s| crate::dist_sq(cx, cz, s.0, s.1).sqrt() + s.2)
        .fold(0.0f32, f32::max);
    let secs_left = shells.iter().map(|s| s.3).fold(0.0f32, f32::max);
    ArtilleryZone {
        x: cx,
        z: cz,
        radius: radius.max(ARTILLERY_ZONE_MIN_RADIUS_M),
        secs_left,
    }
}

/// The disc over a barrage aimed at `target`, walking to `creep_end` when it creeps.
fn line_zone(
    target: (f32, f32),
    creep_end: Option<(f32, f32)>,
    spread: f32,
    secs_left: f32,
) -> Option<ArtilleryZone> {
    let (x, z, half) = match creep_end {
        Some(e) => {
            let half = crate::dist_sq(target.0, target.1, e.0, e.1).sqrt() / 2.0;
            ((target.0 + e.0) / 2.0, (target.1 + e.1) / 2.0, half)
        }
        None => (target.0, target.1, 0.0),
    };
    (x.is_finite() && z.is_finite()).then_some(ArtilleryZone {
        x,
        z,
        radius: (half + spread).max(ARTILLERY_ZONE_MIN_RADIUS_M),
        secs_left,
    })
}

// ---- BUG-229: wire on the enemy face of a sandbag wall --------------------------------------

/// Retail barbed wire half extents (m): `barbed_wire_fence_mp` `entity_blueprint_ext/simbox/
/// scale` `x 0.5, y 0.925, z 2.126`. The sim lays wire along its yaw like a sandbag wall, so
/// the long extent runs along the line and the short one across it.
pub const WIRE_HALF_LEN_M: f32 = 2.126;
pub const WIRE_HALF_DEPTH_M: f32 = 0.5;
/// A cover slot this near a wire's centre line, across it, is inside the wire (m): its half
/// depth and a soldier's half width.
pub const WIRE_COVER_DENIAL_M: f32 = WIRE_HALF_DEPTH_M + 0.5;

/// Whether a soldier at `(px, pz)` would stand in the barbed wire at `(wx, wz)` laid along
/// `yaw`: such a spot is no cover slot (BUG-229), so no one takes a sandbag wall's cover
/// from its wired face.
pub fn wire_denies_cover(wx: f32, wz: f32, yaw: f32, px: f32, pz: f32) -> bool {
    let (tx, tz) = crate::protocol::defense_axis(yaw);
    let (nx, nz) = crate::protocol::defense_normal(yaw);
    let (dx, dz) = (px - wx, pz - wz);
    let along = dx * tx + dz * tz;
    let side = dx * nx + dz * nz;
    along.abs() <= WIRE_HALF_LEN_M + 0.5 && side.abs() <= WIRE_COVER_DENIAL_M
}
