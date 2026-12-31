//! Milestone 86 AI rules: what separates a beginner from an expert, and the team play of the
//! retail game. Every rule has a name ([`RULES`]) and can be switched on and off, so that
//! `poz2 ai-rubric` plays the same army with and without it and says what it is worth.
//!
//! Everything is read from the [`PlayerObservation`] in id order: the same observation always
//! gives the same orders, and nothing hidden by the fog is used.

use std::collections::{BTreeMap, BTreeSet};

pub use crate::ai::ai_elite::strategies_for;
use crate::ai_objectives::Clock;
use crate::squad_kits::{AbilityArchetype, AbilityTargetMode};
use crate::{
    Faction, FieldDefenseKind, PlayerId, PlayerObservation, PointId, PointKind,
    SIM_TICK_HZ, SimCommand, SimWorld, SquadId, SquadRole, TeamId, dist_sq,
};

pub(crate) const SEC: u64 = SIM_TICK_HZ as u64;

// ---------------------------------------------------------------------------- the rule book

/// A rule of this module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Rule {
    MetaCommander,
    ModeStrategy,
    Slips,
    ReadyCards,
    SpecialRounds,
    MarkTarget,
    FieldCare,
    SmokeGun,
    CircleShell,
    Window,
    TimeOnTarget,
    FieldRefill,
    GunAmbush,
    Camo,
    CasOffset,
    Ram,
    SecondBarrage,
    Breach,
    CoverDenial,
    Wire,
    VanishFire,
    DenyWeapon,
    VpClock,
    SniperEscort,
    Flares,
    Officers,
    ForwardTrucks,
    KubelScout,
    MapContacts,
    RakRaids,
    GunDepth,
    TankReserve,
    ArmorFirst,
    LightHunt,
    SmokeOut,
    ForwardRepair,
    MendFirst,
    TouchRepair,
    ReserveShells,
    EarlyCarrier,
    CommandEscort,
    HullDown,
    AtOverwatch,
    LeaveOverwatch,
    BatteryGuard,
    IdleRecap,
    FinishDecap,
    LastStand,
    Bulletins,
    CounterCommander,
    CoverBreach,
    WireTraps,
    Ambush,
    SpotterFlares,
    GunVolley,
    SmokeAssault,
    SmokeCancel,
    SmokeCap,
    DoubleShell,
    Pincer,
    HeavyPick,
    BlindOverwatch,
    RefillInTurn,
    GoShort,
    GunScreen,
    FairEars,
    ProbeFlares,
    AmbushSteal,
    ArmyMix,
    GunAnswer,
    BlobRockets,
    GrabWeapons,
    SkeletonCrew,
    LateMerge,
    LeadThrow,
    ForwardRetreat,
    WireCut,
    OverwatchFirst,
    ChainBarrage,
    DecisionModel,
    CloseOut,
    GroundFirst,
    OnTheWay,
    LeanTech,
    FreshBooks,
    PressHome,
    ArmourOut,
    EarlyArmour,
}

/// What a rule is called, the levels that play it, and what it does. A rule no level plays
/// ([`RuleInfo::is_off`]) is one the rubric found no use for; a bench can still ask for it.
#[derive(Debug, Clone, Copy)]
pub struct RuleInfo {
    pub rule: Rule,
    pub key: &'static str,
    pub from: u8,
    pub to: u8,
    pub about: &'static str,
}

impl RuleInfo {
    pub fn is_off(&self) -> bool {
        self.to == OFF
    }
}

/// The level of a rule that no level plays (they start at 1).
const OFF: u8 = 0;

const fn rule(rule: Rule, key: &'static str, from: u8, to: u8, about: &'static str) -> RuleInfo {
    RuleInfo {
        rule,
        key,
        from,
        to,
        about,
    }
}

/// Every rule, in [`Rule`] order.
pub static RULES: [RuleInfo; 88] = [
    rule(
        Rule::MetaCommander,
        "meta-commander",
        5,
        20,
        "commander by game size, from all of the army's",
    ),
    rule(
        Rule::ModeStrategy,
        "mode-strategy",
        10,
        20,
        "build order by game size, enemy armies and team mates",
    ),
    rule(
        Rule::Slips,
        "slips",
        1,
        4,
        "beginner's mistakes: idle squads, late retreats, engineers under fire",
    ),
    rule(
        Rule::ReadyCards,
        "ready-cards",
        5,
        20,
        "doctrine cards are played when they are ready, not on a timer",
    ),
    rule(
        Rule::SpecialRounds,
        "special-rounds",
        8,
        20,
        "machine guns and anti-tank guns load their special rounds",
    ),
    rule(
        Rule::MarkTarget,
        "mark-target",
        10,
        20,
        "tanks are marked and shot at the tracks for the guns behind",
    ),
    rule(
        Rule::FieldCare,
        "field-care",
        8,
        20,
        "medkits, smoke launchers, repairs, officers' orders",
    ),
    rule(
        Rule::SmokeGun,
        "smoke-gun",
        8,
        20,
        "mortars blind the machine gun that pins a squad",
    ),
    rule(
        Rule::CircleShell,
        "circle-shell",
        12,
        20,
        "shells on a point somebody unseen is taking",
    ),
    rule(
        Rule::Window,
        "window",
        10,
        20,
        "ground whose defenders ran home counts as empty",
    ),
    rule(
        Rule::TimeOnTarget,
        "time-on-target",
        // Nothing to be gained: 49.7 +-0.2 of the rubric one against one, 50.2 +-0.6 four
        // against four.
        OFF,
        OFF,
        "all guns shell one target in the same moment",
    ),
    rule(
        Rule::FieldRefill,
        "field-refill",
        5,
        20,
        "squads take replacements beside any half-track, truck or ambulance",
    ),
    rule(
        Rule::GunAmbush,
        "gun-ambush",
        15,
        20,
        "anti-tank guns hold their fire until a tank is deep in range",
    ),
    rule(
        Rule::Camo,
        "camo",
        10,
        20,
        "camouflage goes on, and hidden guns wait",
    ),
    rule(
        Rule::CasOffset,
        "cas-offset",
        16,
        20,
        "recon beside the target, the strafe along its hull",
    ),
    rule(
        Rule::Ram,
        "ram",
        10,
        20,
        "a dying T-34 rams the tank the guns are shooting at",
    ),
    rule(
        Rule::SecondBarrage,
        "second-barrage",
        12,
        20,
        "the other barrages while the main one recharges",
    ),
    rule(
        Rule::Breach,
        "breach",
        10,
        20,
        "emplacements are smoked and shelled",
    ),
    rule(
        Rule::CoverDenial,
        "cover-denial",
        15,
        20,
        "guns, and tanks in an attack, shoot up the enemy's sandbags and wire",
    ),
    rule(
        Rule::Wire,
        "wire",
        15,
        20,
        "barbed wire on the enemy side of victory points",
    ),
    rule(
        Rule::VanishFire,
        "vanish-fire",
        12,
        20,
        "shots at the spot where a hurt vehicle drove out of sight",
    ),
    rule(
        Rule::DenyWeapon,
        "deny-weapon",
        10,
        20,
        "an abandoned gun the enemy would get is destroyed",
    ),
    rule(
        Rule::VpClock,
        "vp-clock",
        10,
        20,
        "two points are held patiently; low on tickets everything goes for a third",
    ),
    rule(
        Rule::SniperEscort,
        "sniper-escort",
        12,
        20,
        "a squad with a Panzerfaust walks beside the sniper",
    ),
    rule(
        Rule::Flares,
        "flares",
        14,
        20,
        "flares for artillery that has nothing to shoot at",
    ),
    rule(
        Rule::Officers,
        "officers",
        10,
        20,
        "US officers count as line squads: the ambulance comes in time",
    ),
    rule(
        Rule::ForwardTrucks,
        "forward-trucks",
        10,
        20,
        "the later headquarters trucks set up behind the front, where replays have them",
    ),
    rule(
        Rule::KubelScout,
        "kubel-scout",
        10,
        20,
        "a Kubelwagen after three squads: it takes empty ground, and from Vet 1 it scouts",
    ),
    rule(
        Rule::MapContacts,
        "map-contacts",
        10,
        20,
        "hidden infantry on the minimap is shelled and hunted; team mates share from level 15",
    ),
    rule(
        Rule::RakRaids,
        "rak-raids",
        10,
        20,
        "the Raketenwerfer goes in close behind the infantry, and into houses",
    ),
    rule(
        Rule::GunDepth,
        "gun-depth",
        10,
        20,
        "infantry guns and pack howitzers, which cannot run, stand further back and leave earlier",
    ),
    rule(
        Rule::TankReserve,
        "tank-reserve",
        10,
        20,
        "tank destroyers wait behind the infantry at the reach of their guns",
    ),
    rule(
        Rule::ArmorFirst,
        "armor-first",
        10,
        20,
        "guns that go through armor shoot at vehicles while one is near",
    ),
    rule(
        Rule::LightHunt,
        "light-hunt",
        10,
        20,
        "light vehicles with a gun hunt the light armor they beat",
    ),
    rule(
        Rule::SmokeOut,
        "smoke-out",
        10,
        20,
        "a hurt vehicle covers its way out with smoke at once",
    ),
    rule(
        Rule::ForwardRepair,
        "forward-repair",
        10,
        20,
        "a hurt vehicle is mended behind the line, not in the yard",
    ),
    rule(
        Rule::MendFirst,
        "mend-first",
        10,
        20,
        "engineers leave their errands for a vehicle that waits for them, two at a time",
    ),
    rule(
        Rule::TouchRepair,
        "touch-repair",
        10,
        20,
        "a few hit points for a tank that they save from the last shot",
    ),
    rule(
        Rule::ReserveShells,
        "reserve-shells",
        10,
        20,
        "a tank destroyer in reserve shells the guns that stand still",
    ),
    rule(
        Rule::EarlyCarrier,
        "early-carrier",
        10,
        20,
        "Universal Carriers are bought in the first minutes, before guns and armor are out",
    ),
    rule(
        Rule::CommandEscort,
        "command-escort",
        10,
        20,
        "command tanks and commissars stay behind the units their aura helps",
    ),
    rule(
        Rule::HullDown,
        "hull-down",
        10,
        20,
        "a tank that waits for tanks digs in, and gets out when infantry or shells come",
    ),
    rule(
        Rule::AtOverwatch,
        "at-overwatch",
        10,
        20,
        "Anti-Tank Overwatch on slow, lame or massed armor, and a squad that keeps it in sight",
    ),
    rule(
        Rule::LeaveOverwatch,
        "leave-overwatch",
        10,
        20,
        "out of the circles the enemy's off-map guns watch",
    ),
    rule(
        Rule::BatteryGuard,
        "battery-guard",
        10,
        20,
        "rocket trucks and self-propelled guns drive off before somebody is on top of them",
    ),
    rule(
        Rule::IdleRecap,
        "idle-recap",
        10,
        20,
        "idle crews take the empty points behind the front",
    ),
    rule(
        Rule::FinishDecap,
        "finish-decap",
        10,
        20,
        "the last three seconds of a capture are stood through",
    ),
    rule(
        Rule::LastStand,
        "last-stand",
        10,
        20,
        "with the tickets running out nothing is saved for later",
    ),
    rule(
        Rule::Bulletins,
        "bulletins",
        5,
        20,
        "three intel bulletins that go with the army and its build order",
    ),
    rule(
        Rule::CounterCommander,
        "counter-commander",
        10,
        20,
        "the commander, the flak and the guns that answer the commanders of the enemy",
    ),
    rule(
        Rule::CoverBreach,
        "cover-breach",
        15,
        20,
        "guns and satchels take down the walls the enemy shoots from round a point",
    ),
    rule(
        Rule::WireTraps,
        "wire-traps",
        15,
        20,
        "wire on the enemy's side of the walls on a point, and across the doors of its house",
    ),
    rule(
        Rule::Ambush,
        "ambush",
        15,
        20,
        "hidden squads and snipers hold their fire until the enemy is where they want him",
    ),
    rule(
        Rule::SpotterFlares,
        "spotter-flares",
        15,
        20,
        "hidden squads watch for the mortars, flares light up tanks for the guns",
    ),
    rule(
        Rule::GunVolley,
        "gun-volley",
        15,
        20,
        "two anti-tank guns open fire on a tank together",
    ),
    rule(
        Rule::SmokeAssault,
        "smoke-assault",
        15,
        20,
        "emplacements under smoke are shot at and stormed with satchels",
    ),
    rule(
        Rule::SmokeCancel,
        "smoke-cancel",
        15,
        20,
        "one round of smoke on a gun, then high explosive at once",
    ),
    rule(
        Rule::SmokeCap,
        "smoke-cap",
        15,
        20,
        "a squad inside a cloud of smoke keeps the enemy from taking a point",
    ),
    rule(
        Rule::DoubleShell,
        "double-shell",
        15,
        20,
        "a barrage follows the shell the tube has just aimed by itself",
    ),
    rule(
        Rule::Pincer,
        "pincer",
        15,
        20,
        "squads go round an enemy who has everything in one place",
    ),
    rule(
        Rule::HeavyPick,
        "heavy-pick",
        15,
        20,
        "Elefants on open maps, Panthers on tight ones",
    ),
    rule(
        Rule::BlindOverwatch,
        "blind-overwatch",
        15,
        20,
        "whoever spots for Anti-Tank Overwatch is smoked and chased off",
    ),
    rule(
        Rule::RefillInTurn,
        "refill-in-turn",
        5,
        20,
        "short of manpower, one squad at home is filled up after the other",
    ),
    rule(
        Rule::GoShort,
        "go-short",
        5,
        20,
        "a squad nobody can pay a man for goes back out as it is",
    ),
    rule(
        Rule::GunScreen,
        "gun-screen",
        5,
        20,
        "the infantry joins a machine gun that stands out front alone",
    ),
    rule(
        Rule::FairEars,
        "fair-ears",
        1,
        17,
        "shells are dodged once the first has hit, not by the sound of the gun",
    ),
    rule(
        Rule::ProbeFlares,
        "probe-flares",
        8,
        20,
        "a flare over the dark point the men are about to go to",
    ),
    rule(
        Rule::AmbushSteal,
        "ambush-steal",
        16,
        20,
        "from crater to crater unseen, grenade, burst, and off with the gun",
    ),
    rule(
        Rule::ArmyMix,
        "army-mix",
        10,
        20,
        "the other vehicles of the army before a second tank of a kind",
    ),
    rule(
        Rule::GunAnswer,
        "gun-answer",
        5,
        20,
        "an anti-tank gun for every two enemy tanks",
    ),
    rule(
        Rule::BlobRockets,
        "blob-rockets",
        10,
        20,
        "rocket artillery against a nest of crewed weapons",
    ),
    rule(
        Rule::GrabWeapons,
        "grab-weapons",
        8,
        20,
        "weapons on the ground are picked up, guns without a crew manned",
    ),
    rule(
        Rule::SkeletonCrew,
        "skeleton-crew",
        8,
        20,
        "captured machine guns and mortars keep two or three men until they are veterans",
    ),
    rule(
        Rule::LateMerge,
        "late-merge",
        12,
        20,
        "Conscripts, seven to a squad, fill up the dear squads late in the match",
    ),
    rule(
        Rule::LeadThrow,
        "lead-throw",
        12,
        20,
        "grenades for the cover the enemy is running to",
    ),
    rule(
        Rule::ForwardRetreat,
        "forward-retreat",
        10,
        20,
        "the forward retreat point is off while the enemy is before its door",
    ),
    rule(
        Rule::WireCut,
        "wire-cut",
        10,
        20,
        "engineers cut the wire round the points that are fought for",
    ),
    rule(
        Rule::OverwatchFirst,
        "overwatch-first",
        10,
        20,
        "munitions for Anti-Tank Overwatch are kept from the other cards",
    ),
    rule(
        Rule::ChainBarrage,
        "chain-barrage",
        12,
        20,
        "the second barrage comes sooner after the first, and at lesser targets",
    ),
    rule(
        Rule::DecisionModel,
        "decision-model",
        10,
        20,
        "a small network leans the army toward sectors and units, in teams of one and two",
    ),
    rule(
        Rule::CloseOut,
        "close-out",
        // 50.4 +-0.6 of the rubric at level 18 and 51.1 +-0.5 at level 12 one against one,
        // 49.7 +-0.4 two against two: it costs nothing and gains little.
        10,
        20,
        "a nearly won match is finished with the last victory point, and idle squads guard one",
    ),
    rule(
        Rule::GroundFirst,
        "ground-first",
        5,
        20,
        "in the opening every squad takes ground of its own, the near and paying points first",
    ),
    rule(
        Rule::OnTheWay,
        "on-the-way",
        5,
        20,
        "a free point beside the way to a far one is taken in passing",
    ),
    rule(
        Rule::LeanTech,
        "lean-tech",
        10,
        20,
        "the Oberkommando West puts its middle tier off until its armour stands",
    ),
    rule(
        Rule::FreshBooks,
        "fresh-books",
        10,
        20,
        "build orders and early mortars as they win under the retail suppression",
    ),
    rule(
        Rule::PressHome,
        "press-home",
        // 50.7 +-0.9 of the rubric one against one, and the wins come 20 seconds sooner.
        10,
        20,
        "an army ahead on tickets and points goes for the last victory point sooner",
    ),
    rule(
        Rule::ArmourOut,
        "armour-out",
        // 51.0 +-1.1 of the rubric two against two and 50.1 +-1.3 four against four. One against
        // one, where one squad at a flag decides, it cost a point: there it stays off.
        10,
        20,
        "in a team, an army with its armour out fights for the victory points, not for more fuel",
    ),
    rule(
        Rule::EarlyArmour,
        "early-armour",
        10,
        20,
        "the British and the Soviets have a light vehicle before the next tier, as the others do",
    ),
];

/// A match is nearly won when the enemy has this few tickets left ...
const CLOSE_OUT_TICKETS: i32 = 150;
/// ... or this many fewer than the army.
const CLOSE_OUT_LEAD: i32 = 150;
/// [`Rule::PressHome`]: this many tickets ahead the last victory point is worth going for, and
/// worth this many times more.
const PRESS_LEAD: i32 = 50;
const PRESS_TAKE: f32 = 1.3;

/// A set of [`Rule`]s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RuleSet(pub u128);

impl RuleSet {
    /// What level `level` plays.
    pub fn for_level(level: u8) -> Self {
        RULES
            .iter()
            .filter(|r| (r.from..=r.to).contains(&level))
            .fold(Self::default(), |set, r| set.with(r.rule))
    }

    pub fn has(self, rule: Rule) -> bool {
        self.0 & (1 << rule as u128) != 0
    }

    #[must_use]
    pub fn with(self, rule: Rule) -> Self {
        Self(self.0 | 1 << rule as u128)
    }

    #[must_use]
    pub fn without(self, rule: Rule) -> Self {
        Self(self.0 & !(1 << rule as u128))
    }

    /// The rule called `key`.
    pub fn find(key: &str) -> Option<Rule> {
        RULES.iter().find(|r| r.key == key.trim()).map(|r| r.rule)
    }
}

// ---------------------------------------------------------------------------- the view

/// What the Milestone 86 rules read off the screen.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct M86Observation {
    /// Who plays: the loading screen shows every player's army and side.
    pub roster: Vec<RosterSeat>,
    /// The commanders and the bulletins the player brought (no commander: any of the army's).
    pub loadout: Vec<u32>,
    pub bulletins: [Option<u32>; 3],
    /// Buttons of the player's own squads that can be pressed now.
    pub hand: Vec<Card>,
    /// How the player's own squads stand.
    pub postures: Vec<Posture>,
    /// Buildables of the enemy in sight.
    pub works: Vec<SeenWork>,
    /// The commander's cards.
    pub slots: Vec<SlotState>,
    /// What only the Oberkommando West has.
    #[serde(default)]
    pub okw: crate::ai_okw::OkwView,
    /// Armor in sight, and what it can do.
    #[serde(default)]
    pub armor: crate::ai_armor::ArmorView,
    /// Overwatch circles, tanks that can dig in, lame enemy vehicles.
    #[serde(default)]
    pub late: crate::ai_late_game::LateView,
    /// The commanders on the other side, once the loadouts are locked.
    #[serde(default)]
    pub counter: crate::ai_counter::CounterView,
    /// Walls, tubes, doors and smoke, for the tricks.
    #[serde(default)]
    pub tricks: crate::ai_unorthodox::TrickView,
    /// Hideouts, borrowed guns, loose weapons, wire and the forward retreat point.
    #[serde(default)]
    pub craft: crate::ai_battle_craft::CraftView,
}

/// One of the five cards of the commander that is locked in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SlotState {
    pub slot: u8,
    /// Unlocked, recharged and paid for.
    pub ready: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RosterSeat {
    pub player: PlayerId,
    pub team: TeamId,
    pub army: Faction,
}

/// A button that is on a squad's card, paid for and recharged.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Card {
    pub squad: SquadId,
    pub stem: String,
    pub kind: AbilityArchetype,
    pub aim: AbilityTargetMode,
    /// How far it reaches, and from how near on (m).
    pub reach: f32,
    pub min: f32,
    pub munitions: f32,
    /// It is switched on (camouflage).
    #[serde(default)]
    pub on: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Posture {
    pub squad: SquadId,
    /// It shoots only when told to.
    pub holds_fire: bool,
    /// The enemy does not see it from afar.
    pub hidden: bool,
}

/// Something the enemy built.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SeenWork {
    pub id: u32,
    pub kind: FieldDefenseKind,
    pub x: f32,
    pub z: f32,
}

/// The kinds of buttons the rules know what to do with. Grenades, snares, mines and weapons
/// have rules of their own.
fn has_a_use(kind: AbilityArchetype) -> bool {
    use AbilityArchetype as A;
    matches!(
        kind,
        A::VehicleSelfRepair
            | A::SpeedBurst
            | A::FireMode
            | A::BarrageHe
            | A::BarrageSmoke
            | A::BarrageIncendiary
            | A::BarrageWhitePhosphorus
            | A::BarrageFlare
            | A::BarrageDelayedFuse
            | A::BarrageCreeping
            | A::OfficerAura
            | A::SpecialRoundsAntiTank
            | A::SpecialRoundsAntiInfantry
            | A::SpottingMarkTarget
            | A::Heal
            | A::Camouflage
            | A::VehicleSmoke
            | A::Airburst
            | A::Ram
            | A::Propaganda
    )
}

impl SimWorld {
    pub(crate) fn m86_observation(&self, player: PlayerId) -> M86Observation {
        let team = self.players.get(player as usize).map_or(0, |p| p.team);
        let own = || {
            self.squads
                .values()
                .filter(move |s| s.owner == player && s.models > 0 && s.boarded_in.is_none())
        };
        M86Observation {
            okw: self.okw_view(player),
            armor: self.armor_view(player),
            late: self.late_view(player),
            counter: self.counter_view(player),
            tricks: self.trick_view(player),
            craft: self.craft_view(player),
            roster: self
                .players
                .iter()
                .map(|p| RosterSeat {
                    player: p.id,
                    team: p.team,
                    army: p.faction,
                })
                .collect(),
            loadout: self
                .players
                .get(player as usize)
                .map(|p| p.retail_commanders.iter().flatten().copied().collect())
                .unwrap_or_default(),
            bulletins: self
                .players
                .get(player as usize)
                .map_or([None; 3], |p| p.retail_bulletins),
            hand: own()
                .filter(|s| !s.retreating)
                .flat_map(|s| self.m86_cards(s))
                .collect(),
            postures: own()
                .map(|s| Posture {
                    squad: s.id,
                    holds_fire: s.hold_fire,
                    hidden: s.stealthed,
                })
                .collect(),
            works: self
                .field_defenses
                .iter()
                .filter(|d| d.team != team && !d.destroyed && d.build_progress > 0.0)
                .filter(|d| {
                    !matches!(
                        d.kind,
                        FieldDefenseKind::LandMine
                            | FieldDefenseKind::TellerMine
                            | FieldDefenseKind::SMineField
                    )
                })
                .filter(|d| self.is_point_visible_to_team(team, d.x, d.z))
                .map(|d| SeenWork {
                    id: d.id,
                    kind: d.kind,
                    x: d.x,
                    z: d.z,
                })
                .collect(),
            slots: self
                .active_retail_commander(player)
                .map(|c| {
                    c.doctrine()
                        .iter()
                        .zip(0u8..)
                        .map(|(_, slot)| SlotState {
                            slot,
                            ready: self.retail_ability_block(player, slot).is_none(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    fn m86_cards(&self, s: &crate::Squad) -> Vec<Card> {
        let Some(kit) = self.squad_kit(s) else {
            return Vec::new();
        };
        let mut out: Vec<Card> = Vec::new();
        for a in kit.abilities.iter().filter(|a| has_a_use(a.archetype)) {
            if a.is_passive || s.vet_level < a.vet_required || self.ability_lock(s, a).is_some() {
                continue;
            }
            let on = self.ability_is_on(s, a);
            let a = self.effective_ability(s, a);
            out.push(Card {
                on,
                squad: s.id,
                kind: a.archetype,
                aim: a.target_mode,
                reach: a.range_max,
                min: a.range_min,
                munitions: a.cost_mun,
                stem: a.stem,
            });
        }
        out
    }
}

// ---------------------------------------------------------------------------- the state

/// What the Milestone 86 rules remember between two thinks.
#[derive(Debug, Clone, Default)]
pub struct AiM86 {
    pub rules: RuleSet,
    /// The level it was set to.
    pub level: u8,
    /// The commanders of the match were brought.
    packed: bool,
    /// How often each rule gave an order, for `poz2 ai-rubric`.
    pub acted: Vec<u32>,
    /// When a rule last did something with a squad.
    pub(crate) done: BTreeMap<(Rule, u32), u64>,
    /// The commander and the strategy a test or a bench asks for.
    pub commander: Option<u32>,
    pub strategy: Option<&'static str>,
    /// An early unit the bench asks for in place of those of the army.
    pub wishes: Vec<crate::ai_meta::Wish>,
    /// Enemy vehicles, where they were seen last.
    pub(crate) tracks: BTreeMap<SquadId, Track>,
    /// Enemies last seen running home, and when.
    pub(crate) fled: BTreeMap<SquadId, u64>,
    /// How far each point was taken when last looked at: `(owner, progress)`.
    pub(crate) progress: BTreeMap<PointId, (Option<TeamId>, f32)>,
    /// Points that somebody unseen is taking, and since when.
    pub(crate) circles: BTreeMap<PointId, u64>,
    /// Guns that hold their fire: since when, for how long at most, and at whom they will
    /// shoot.
    pub(crate) holds: BTreeMap<SquadId, Hold>,
    /// Squads shooting at a spot on the ground, and until when.
    pub(crate) ground_fire: BTreeMap<SquadId, u64>,
    /// Tanks on their way into another, since when, and at whom.
    pub(crate) rams: BTreeMap<SquadId, (u64, SquadId)>,
    /// Wrecks that lay there at the last look.
    wrecks: BTreeSet<u32>,
    /// Emplacements that were smoked, and when.
    pub(crate) smoked: BTreeMap<u32, u64>,
    /// Since when a squad had reason to run ([`Rule::Slips`]).
    pub(crate) alarmed: BTreeMap<SquadId, u64>,
    pub(crate) okw: crate::ai_okw::AiOkw,
    pub(crate) armor: crate::ai_armor::AiArmor,
    pub(crate) late: crate::ai_late_game::AiLate,
    pub(crate) tricks: crate::ai_unorthodox::AiTricks,
    pub(crate) yard: crate::ai_base_turnover::AiYard,
    pub(crate) screens: crate::ai_gun_screen::AiScreens,
    pub(crate) ears: crate::ai_fair_ears::AiEars,
    pub(crate) raids: crate::ai_infiltration::AiRaids,
    pub brain: crate::ai_decision_model::AiBrain,
}

/// An enemy vehicle as it was seen last.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Track {
    pub at: (f32, f32),
    pub heading: f32,
    pub speed: f32,
    pub hp: f32,
    pub seen: u64,
}

/// A gun that holds its fire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hold {
    pub since: u64,
    pub target: SquadId,
    /// When the wait was over. The hold is remembered until the gun is seen to shoot at will
    /// again, because a later rule can drop the order (BUG-632).
    pub over: Option<u64>,
    /// A second gun was waited for ([`Rule::GunVolley`]).
    pub volley: bool,
    /// The rule it holds by.
    pub by: Rule,
}

impl AiM86 {
    pub(crate) fn has(&self, rule: Rule) -> bool {
        self.rules.has(rule)
    }

    /// Whether `rule` left squad `id` alone for `secs`.
    pub(crate) fn ready(&self, rule: Rule, id: u32, tick: u64, secs: u64) -> bool {
        self.done
            .get(&(rule, id))
            .is_none_or(|t| tick.saturating_sub(*t) >= secs * SEC)
    }

    /// `rule` gave squad `id` an order.
    pub(crate) fn note(&mut self, rule: Rule, id: u32, tick: u64) {
        self.done.insert((rule, id), tick);
        self.count(rule);
    }

    pub(crate) fn count(&mut self, rule: Rule) {
        self.acted.resize(RULES.len(), 0);
        self.acted[rule as usize] += 1;
    }

    /// Look at the field at the start of a think.
    pub(crate) fn survey(&mut self, obs: &PlayerObservation) {
        let tick = obs.tick;
        let since = |t: u64| tick.saturating_sub(t);
        self.done.retain(|_, t| since(*t) < 180 * SEC);
        let alive = |id: &SquadId| obs.own_squads.iter().any(|s| s.id == *id);
        self.holds.retain(|id, _| alive(id));
        self.ground_fire.retain(|id, _| alive(id));
        self.alarmed.retain(|id, _| alive(id));
        self.rams.retain(|id, _| alive(id));
        for e in &obs.m68b.enemies {
            if e.retreating {
                self.fled.insert(e.squad_id, tick);
            } else {
                self.fled.remove(&e.squad_id);
            }
            if e.role.is_vehicle() {
                let seen = Track {
                    at: (e.x, e.z),
                    heading: e.heading,
                    speed: e.speed,
                    hp: e.hp_ratio,
                    seen: tick,
                };
                self.tracks.insert(e.squad_id, seen);
            }
        }
        self.fled.retain(|_, t| since(*t) < 30 * SEC);
        // One that was killed is gone from sight as well, but its wreck lies there.
        let fresh: Vec<_> = obs
            .wrecks
            .iter()
            .filter(|w| !self.wrecks.contains(&w.id))
            .collect();
        self.tracks.retain(|_, t| {
            let ran = 3.0 + t.speed * since(t.seen) as f32 / SEC as f32;
            let killed = || {
                fresh
                    .iter()
                    .any(|w| dist_sq(w.x, w.z, t.at.0, t.at.1) <= ran * ran)
            };
            since(t.seen) < 10 * SEC && (t.seen == tick || !killed())
        });
        self.wrecks = obs.wrecks.iter().map(|w| w.id).collect();
        self.watch_circles(obs);
        self.watch_dots(obs);
    }

    /// The first order of a match: which three commanders the army brings. An AI seat has
    /// the three every player starts with; a player's own choice is left alone, and so is
    /// that of an army somebody handed over.
    pub(crate) fn loadout(
        &mut self,
        obs: &PlayerObservation,
        army: Faction,
        build: Option<&str>,
    ) -> Option<SimCommand> {
        let view = &obs.m85.m86;
        let standard = army.default_retail_commanders();
        // What the host gave it, it keeps.
        let picks_men = view.loadout == standard
            && (self.has(Rule::MetaCommander) || self.has(Rule::Slips) || self.commander.is_some());
        let picks_bulletins = view.bulletins == [None; 3] && self.has(Rule::Bulletins);
        if std::mem::replace(&mut self.packed, true)
            || !(picks_men || picks_bulletins)
            || obs.m80.ai_takeover
            || obs.tick > crate::abilities::bulletin_effects::LOADOUT_WINDOW_TICKS
        {
            return None;
        }
        let mut picks: Vec<u32> = Vec::new();
        if picks_men {
            picks.extend(self.commander);
            if self.has(Rule::MetaCommander) {
                picks.extend(crate::ai_meta::commanders(obs, army));
            } else if self.has(Rule::Slips) {
                picks.extend(crate::ai_meta::beginners_commanders(obs, army));
            }
        }
        picks.extend(&view.loadout);
        let mut commanders = [None; 3];
        for id in picks {
            if let Some(slot) = commanders.iter().position(Option::is_none)
                && !commanders.contains(&Some(id))
            {
                commanders[slot] = Some(id);
            }
        }
        Some(SimCommand::SetRetailLoadout {
            commanders,
            bulletins: if picks_bulletins {
                crate::ai_bulletins::picks(army, build)
            } else {
                view.bulletins
            },
        })
    }

    /// Whether the choice of a commander waits for the loadouts of the enemy to be locked.
    pub(crate) fn waits_for_rivals(&self, obs: &PlayerObservation) -> bool {
        self.has(Rule::CounterCommander)
            && self.commander.is_none()
            && obs.active_retail_commander.is_none()
            && obs.tick <= crate::abilities::bulletin_effects::LOADOUT_WINDOW_TICKS
    }

    /// The commander for this match among the three the army brought.
    pub(crate) fn pick_commander(&self, obs: &PlayerObservation, army: Faction) -> Option<u32> {
        if let Some(asked) = self.commander {
            return Some(asked);
        }
        let ranked = if self.has(Rule::MetaCommander) {
            crate::ai_meta::commanders(obs, army)
        } else if self.has(Rule::Slips) {
            crate::ai_meta::beginners_commanders(obs, army)
        } else {
            return None;
        };
        let view = &obs.m85.m86;
        let brought: Vec<u32> = ranked
            .into_iter()
            .filter(|id| view.loadout.is_empty() || view.loadout.contains(id))
            .collect();
        if self.has(Rule::CounterCommander) {
            crate::ai_counter::choose(&brought, &view.counter.rivals)
        } else {
            brought.first().copied()
        }
    }

    /// Tanks that are ramming: until they hit, the target is gone or ten seconds are over.
    pub(crate) fn ramming(&mut self, obs: &PlayerObservation) -> Vec<SquadId> {
        const RAM_SECS: u64 = crate::abilities::squad_kit_actions::KIT_RAM_TIMEOUT_SECS as u64;
        self.rams.retain(|id, (since, target)| {
            let ago = obs.tick.saturating_sub(*since);
            let stands = obs.own_squads.iter().any(|s| s.id == *id && s.idle);
            ago < RAM_SECS * SEC && obs.m68b.enemy(*target).is_some() && !(stands && ago >= SEC)
        });
        self.rams.keys().copied().collect()
    }

    /// Enemies that ran home and hold no ground any more.
    pub(crate) fn gone_home(&self) -> Vec<SquadId> {
        if self.has(Rule::Window) {
            self.fled.keys().copied().collect()
        } else {
            Vec::new()
        }
    }

    /// What the score says: with two victory points in hand and the lead, time works for the
    /// army and the points are guarded; with the tickets running out nothing else counts. With
    /// [`Rule::CloseOut`] an army that has nearly won goes for the last point: the tickets run
    /// out faster. Guarding the points harder while behind on tickets (49.2 +-0.8 of the
    /// rubric), and pricing one of ours by what is lost with it (48.7 +-1.4), won nothing.
    pub(crate) fn clock(&self, obs: &PlayerObservation) -> Clock {
        if !self.has(Rule::VpClock) {
            return Clock::default();
        }
        let held = |team: bool| {
            obs.points
                .iter()
                .filter(|p| p.kind == PointKind::Victory)
                .filter(|p| p.owner_team.is_some_and(|t| (t == obs.team) == team))
                .count() as i32
        };
        let lead = held(true) - held(false);
        let losing = obs.own_vp < obs.enemy_vp && lead <= 0;
        let mut clock = if losing && obs.own_vp <= 150 {
            Clock {
                take: 1.8,
                guard: 2.0,
                ..Clock::default()
            }
        } else if lead > 0 && obs.own_vp >= obs.enemy_vp {
            Clock {
                guard: 2.5,
                ..Clock::default()
            }
        } else {
            Clock::default()
        };
        if self.has(Rule::CloseOut) && lead > 0 {
            clock.close =
                obs.enemy_vp <= CLOSE_OUT_TICKETS || obs.own_vp - obs.enemy_vp >= CLOSE_OUT_LEAD;
        }
        if self.has(Rule::PressHome) && lead > 0 && obs.own_vp - obs.enemy_vp >= PRESS_LEAD {
            clock.close = true;
            clock.take = PRESS_TAKE;
        }
        clock
    }

    /// Points whose flag moves although nobody is to be seen there.
    fn watch_circles(&mut self, obs: &PlayerObservation) {
        for p in &obs.points {
            let now = (p.owner_team, p.capture_progress);
            let was = self.progress.insert(p.id, now).unwrap_or(now);
            let ours = p.owner_team == Some(obs.team);
            let enemy_works = if was.0 != now.0 {
                false
            } else if ours {
                now.1 < was.1 - 0.0005
            } else {
                p.owner_team.is_none() && now.1 > was.1 + 0.0005
            };
            let own_there = |x: f32, z: f32| dist_sq(x, z, p.x, p.z) <= 14.0 * 14.0;
            let friends = obs.own_squads.iter().any(|s| own_there(s.x, s.z))
                || obs.m71.allies.iter().any(|a| own_there(a.x, a.z));
            if enemy_works && !friends {
                self.circles.entry(p.id).or_insert(obs.tick);
            } else if was != now || friends {
                self.circles.remove(&p.id);
            }
        }
    }
}

/// Whether a call-in brings one more crewed gun than the army has a use for: two of a kind
/// are enough, and an anti-tank gun waits for something to shoot at.
pub(crate) fn gun_too_many(obs: &PlayerObservation, squads: &[&str]) -> bool {
    let Some(stem) = squads.first().and_then(|s| s.rsplit('/').next()) else {
        return false;
    };
    let any = |words: &[&str]| words.iter().any(|w| stem.contains(w));
    let role = if any(&["hmg", "machine_gun", "mg42", "mg34", "maxim", "vickers"]) {
        SquadRole::MachineGun
    } else if any(&[
        "at_gun",
        "pak4",
        "raketen",
        "zis_3",
        "57mm",
        "6pdr",
        "6_pounder",
    ]) {
        SquadRole::AtGun
    } else if any(&["mortar"]) {
        SquadRole::Mortar
    } else {
        return false;
    };
    let have = obs.own_squads.iter().filter(|s| s.role == role).count()
        + obs.queued_roles.iter().filter(|r| **r == role).count();
    let armour = obs.enemies.iter().any(|e| e.role.is_vehicle());
    have >= 2 || (role == SquadRole::AtGun && have >= 1 && !armour)
}

// ---------------------------------------------------------------------------- slips

/// How a beginner of level 1 to 4 slips ([`Rule::Slips`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slip {
    /// A squad in trouble is noticed this late (s).
    pub late_secs: f32,
    /// How often in a hundred a squad stands about for a quarter of a minute.
    pub idle: u64,
    /// How often the base is forgotten for half a minute.
    pub base: u64,
    /// How often engineers build and lay mines on under fire.
    pub engineers: u64,
}

/// The slips of `level`, from the first to the fourth.
pub fn slips_of(level: u8) -> Slip {
    let (late_secs, idle, base, engineers) = match level {
        0 | 1 => (5.0, 25, 35, 100),
        2 => (3.5, 18, 25, 75),
        3 => (2.5, 12, 15, 50),
        _ => (1.5, 6, 8, 30),
    };
    Slip {
        late_secs,
        idle,
        base,
        engineers,
    }
}

/// A throw of the dice that comes out the same for the same `parts`.
pub(crate) fn dice(parts: [u64; 3]) -> u64 {
    let mut h = 0x9e37_79b9_7f4a_7c15u64;
    for p in parts {
        h = (h ^ p).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h ^= h >> 29;
    }
    h
}

/// Something that happens in `percent` of a hundred cases, the same way for the same `parts`.
fn chance(parts: [u64; 3], percent: u64) -> bool {
    dice(parts) % 100 < percent
}

impl AiM86 {
    /// Whether the engineers' trouble goes unnoticed in this half minute.
    pub(crate) fn overlooks(&self, obs: &PlayerObservation) -> bool {
        self.has(Rule::Slips)
            && chance(
                [1, u64::from(obs.player_id), obs.tick / (30 * SEC)],
                slips_of(self.level).engineers,
            )
    }

    /// Whether squad `id` ought to run and nobody has noticed yet.
    pub(crate) fn sees_too_late(
        &mut self,
        obs: &PlayerObservation,
        id: SquadId,
        runs: bool,
    ) -> bool {
        if !self.has(Rule::Slips) {
            return false;
        }
        if !runs {
            self.alarmed.remove(&id);
            return false;
        }
        let since = *self.alarmed.entry(id).or_insert(obs.tick);
        let late = slips_of(self.level).late_secs * SEC as f32;
        obs.tick.saturating_sub(since) < late as u64
    }

    /// Whether squad `id` is forgotten in this quarter of a minute.
    pub(crate) fn forgets_squad(&mut self, obs: &PlayerObservation, id: SquadId) -> bool {
        let forgot = self.has(Rule::Slips)
            && chance(
                [2, u64::from(id), obs.tick / (15 * SEC)],
                slips_of(self.level).idle,
            );
        if forgot {
            self.count(Rule::Slips);
        }
        forgot
    }

    /// Whether the base is forgotten in this half minute. Never in the opening: everybody
    /// presses the first buttons.
    pub(crate) fn forgets_base(&self, obs: &PlayerObservation) -> bool {
        self.has(Rule::Slips)
            && obs.tick >= 60 * SEC
            && chance(
                [3, u64::from(obs.player_id), obs.tick / (30 * SEC)],
                slips_of(self.level).base,
            )
    }

    /// Whether gun `sq` waits a moment for another one that is almost ready and reaches `at`
    /// too ([`Rule::TimeOnTarget`]).
    pub(crate) fn waits_for_partner(
        &self,
        obs: &PlayerObservation,
        sq: &crate::ObservedSquad,
        at: (f32, f32),
    ) -> bool {
        obs.own_squads.iter().any(|o| {
            o.id != sq.id
                && !o.retreating
                && matches!(o.role, SquadRole::Mortar | SquadRole::RocketArtillery)
                && dist_sq(o.x, o.z, at.0, at.1) <= 75.0 * 75.0
                && obs
                    .m68b
                    .kit(o.id)
                    .is_some_and(|k| k.barrage_cd > 0.0 && k.barrage_cd <= 4.0)
        })
    }
}

#[cfg(test)]
#[path = "ai_armor_tests.rs"]
mod ai_armor_tests;
#[cfg(test)]
#[path = "ai_firing_line_tests.rs"]
mod ai_firing_line_tests;
#[cfg(test)]
#[path = "ai_honing_tests.rs"]
mod ai_honing_tests;
#[cfg(test)]
#[path = "ai_okw_tests.rs"]
mod ai_okw_tests;
#[cfg(test)]
#[path = "ai_tactics_tests.rs"]
mod ai_tactics_tests;
#[cfg(test)]
#[path = "ai_unorthodox_tests.rs"]
mod ai_unorthodox_tests;
