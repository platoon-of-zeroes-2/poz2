//! What a squad or a structure sees beyond a plain circle, by its own files.
//!
//! * **Extended sight** (`sight_ext/extended_sight`, `extended_sight_radius`,
//!   `extended_sight_target_info`). Who carries it is merely able to look: an ability, an
//!   upgrade, a rank or the structure's own file switches it on (`extended_sight_enable`). What
//!   it finds is a dot on its owner's minimap and lifts no fog: `tuning.rgd`
//!   `fog_of_war/extended_sight_reveals_ingame` is false, and the abilities' own texts say
//!   "on the mini-map" ([`SimWorld::minimap_contacts`]).
//! * **Sight cones** (`sight_package/cone_angle`, `cone_start_radius`). The Jagdpanzer IV looks
//!   ahead through 140 degrees; the SU-85's Focused Sight and the M1 57 mm's Take Aim narrow
//!   their circle to a cone (`sight_cone_angle_modifier`). All round, such a unit sees only
//!   `cone_start_radius` ([`SimWorld::sight_cone`]).
//! * **After death** (`reveal_area_on_death_time`) its team keeps the view that long.
//! * **Structures** (`ebps/races/**/buildings/**`): how far each sees, its ruin
//!   (`health_ext/wreck_entity`) included, and the box with which it stops shots
//!   (`line_of_sight_ext/is_shot_blocking`, `entity_blueprint_ext/simbox`).
//!
//! Squads carry theirs on their kit ([`crate::squad_kits::RetailSquadKit::sight`]); the
//! structures are [`crate::ArmyStatsDb::structure_cards`]. Without the game they come from
//! `retail_structure_cards.json`, which the same loader writes:
//! `cargo test -p poz2-sim --lib regenerate_structure_cards -- --ignored`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use poz2_map::portable_math::PortableMath;
use poz2_rgd::{KeyDictionary, RgdFile, RgdValue};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::combat::aim_and_sight_buffs::FOCUSED_SIGHT_STEM;
use crate::construction::construction_markers::{building_marker_ebp, decode_build_markers, defense_marker_ebp};
use crate::protocol::{BuildingKind, FieldDefense};
use crate::visibility::squad_camouflage::{children, kind, number};
use crate::visibility::static_vision;
use crate::retail_mechanics::BaseDefenseKind;
use crate::{PlacedBuilding, PlayerId, SimWorld, Squad, dist_sq, wrap_angle};

/// A full circle of sight (degrees).
const ALL_ROUND_DEG: f32 = 360.0;
/// `reveal_area_on_death_time` of almost every soldier, vehicle and bunker (s), for who has no
/// file.
const AFTER_DEATH_SECS: f32 = 6.0;
/// `airborne_beacon_mp`.
const BEACON_EBP: &str = "airborne_beacon_mp";

/// Whom an extended sight finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Finds {
    Infantry,
    Vehicles,
    All,
}

/// `sight_ext/extended_sight*` of a unit that can look so.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ExtendedSight {
    pub radius_m: f32,
    pub finds: Finds,
}

impl ExtendedSight {
    fn read(entity: &Value) -> Option<Self> {
        let ext = entity.get("sight_ext")?;
        let radius_m = number(ext, "extended_sight_radius");
        if radius_m <= 0.0 || !ext.get("extended_sight")?.as_bool()? {
            return None;
        }
        let finds = match ext.get("extended_sight_target_info").and_then(unit_type).as_deref() {
            Some("infantry") => Finds::Infantry,
            Some("vehicle") => Finds::Vehicles,
            _ => Finds::All,
        };
        Some(Self { radius_m, finds })
    }

    fn finds(&self, t: &Squad) -> bool {
        match self.finds {
            Finds::Infantry => !t.role.is_vehicle(),
            Finds::Vehicles => t.role.is_vehicle(),
            Finds::All => true,
        }
    }
}

/// The `unit_type` a target filter asks for.
fn unit_type(v: &Value) -> Option<String> {
    if let Some(t) = v.get("unit_type").and_then(Value::as_str) {
        return Some(t.to_ascii_lowercase());
    }
    children(v).into_iter().find_map(unit_type)
}

/// How a squad sees, by the files of its soldiers, its gun or its hull.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SquadSight {
    /// `sight_package/cone_angle` (degrees).
    #[serde(skip_serializing_if = "all_round")]
    pub cone_deg: f32,
    /// `cone_start_radius`: what it sees all round while its sight is a cone (m).
    #[serde(skip_serializing_if = "none")]
    pub cone_start_m: f32,
    /// What its men can look for when something switches their extended sight on.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extended: Vec<ExtendedSight>,
    /// The veterancy rank that switches it on for good (the Puma's last).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extended_from_vet: Option<u8>,
    /// The ability of Armored Vehicle Detection names one of its men ([`card_eyes`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub by_card: bool,
    /// `reveal_area_on_death_time` (s).
    #[serde(skip_serializing_if = "usual_after_death")]
    pub after_death_secs: f32,
}

fn all_round(v: &f32) -> bool {
    *v == ALL_ROUND_DEG
}

fn none(v: &f32) -> bool {
    *v == 0.0
}

fn usual_after_death(v: &f32) -> bool {
    *v == AFTER_DEATH_SECS
}

impl Default for SquadSight {
    fn default() -> Self {
        Self {
            cone_deg: ALL_ROUND_DEG,
            cone_start_m: 0.0,
            extended: Vec::new(),
            extended_from_vet: None,
            by_card: false,
            after_death_secs: AFTER_DEATH_SECS,
        }
    }
}

impl SquadSight {
    pub(crate) fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    /// `lead` is the gun, the hull or the first soldier; `entities` is everybody.
    pub(crate) fn read<'a>(
        squad: &Value,
        lead: Option<&Value>,
        entities: impl Iterator<Item = &'a Value>,
    ) -> Self {
        let mut sight = Self::default();
        for e in entities.filter_map(ExtendedSight::read) {
            if !sight.extended.contains(&e) {
                sight.extended.push(e);
            }
        }
        sight.extended_from_vet =
            squad.get("squad_veterancy_ext").and_then(|v| rank_with(v, "extended_sight_enable"));
        if let Some(ext) = lead.and_then(|e| e.get("sight_ext")) {
            if let Some(package) = ext.get("sight_package") {
                sight.cone_deg = number(package, "cone_angle");
                sight.cone_start_m = number(package, "cone_start_radius");
            }
            sight.after_death_secs = number(ext, "reveal_area_on_death_time");
        }
        sight
    }
}

/// The ability of the Soviet card Armored Vehicle Detection.
pub(crate) const CARD_DETECTION: &str = "tank_detection_ability";

/// The entities whose extended sight the ability `bag` switches on by name
/// (`extended_sight_enable` `target_type_name`).
pub(crate) fn card_eyes(bag: &Value) -> Vec<String> {
    let own = (kind(bag) == "extended_sight_enable" && number(bag, "value") > 0.0)
        .then(|| bag.get("target_type_name")?.as_str()?.rsplit(['\\', '/']).next().map(str::to_ascii_lowercase))
        .flatten();
    own.into_iter().chain(children(bag).into_iter().flat_map(card_eyes)).collect()
}

/// The veterancy rank that applies modifier `name`, in any army's list of ranks.
fn rank_with(v: &Value, name: &str) -> Option<u8> {
    match v.get("veterancy_rank_info") {
        Some(list) => {
            // One rank comes alone, several as a list under the one key.
            let ranks = children(list).into_iter().flat_map(|r| r.as_array().map_or(vec![r], |l| l.iter().collect()));
            ranks.enumerate().find(|(_, rank)| has_kind(rank, name)).map(|(i, _)| i as u8 + 1)
        }
        None => children(v).into_iter().find_map(|c| rank_with(c, name)),
    }
}

fn has_kind(v: &Value, name: &str) -> bool {
    kind(v) == name || children(v).into_iter().any(|c| has_kind(c, name))
}

/// What an ability or upgrade `bag` does to its own squad's sight: whether it switches the
/// extended sight on, and the factor of `sight_cone_angle_modifier`. What it does to others it
/// picks with a filter (the headquarters of an Interrogation) is not its squad's.
pub(crate) fn sight_orders(bag: &Value) -> (bool, f32) {
    fn walk(v: &Value, out: &mut (bool, f32)) {
        match kind(v).as_str() {
            "filter_action" => return,
            "extended_sight_enable" => out.0 |= number(v, "value") > 0.0,
            "sight_cone_angle_modifier" => out.1 *= number(v, "value"),
            _ => {}
        }
        children(v).into_iter().for_each(|c| walk(c, out));
    }
    let mut out = (false, 1.0);
    for list in ["action_list", "actions"] {
        bag.get(list).into_iter().for_each(|v| walk(v, &mut out));
    }
    out
}

/// What one structure sees and stops.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructureCard {
    /// `sight_package/outer_radius` (m).
    pub sight_m: f32,
    /// `reveal_area_on_death_time` (s).
    pub after_death_secs: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extended: Option<ExtendedSight>,
    /// Its own file keeps its extended sight on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub always_looks: bool,
    /// The box that stops shots: half extents across and along, and where its middle is, with
    /// x mirrored to the sim's side (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shot_box: Option<[f32; 4]>,
    /// `health_ext/wreck_entity`: what it leaves standing when it falls.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub wreck: String,
}

/// [`crate::ArmyStatsDb::structure_cards`].
pub type StructureCards = BTreeMap<String, StructureCard>;

fn read_structure(file: &RgdFile, e: &Value) -> Option<StructureCard> {
    let sight = e.get("sight_ext")?;
    let extended = ExtendedSight::read(e);
    let looks = |ext: &str| e.get(ext).is_some_and(|v| has_kind(v, "extended_sight_enable"));
    let stops = file.root.get_path(&["line_of_sight_ext", "is_shot_blocking"]).and_then(RgdValue::as_bool);
    Some(StructureCard {
        sight_m: sight.get("sight_package").map_or(0.0, |p| number(p, "outer_radius")),
        after_death_secs: number(sight, "reveal_area_on_death_time"),
        extended,
        always_looks: extended.is_some()
            && ["action_apply_ext", "modifier_apply_ext", "construction_ext"].into_iter().any(looks),
        shot_box: (stops == Some(true)).then(|| decode_build_markers(&file.root)).flatten().and_then(|m| {
            (m.half_x > 0.0 && m.half_z > 0.0).then_some([m.half_x, m.half_z, m.offset_x, m.offset_z])
        }),
        wreck: e.pointer("/health_ext/wreck_entity").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase(),
    })
}

/// The structures of the installed game.
pub(crate) fn live_structures(vfs: &Vfs) -> StructureCards {
    let dict = KeyDictionary::from_coh2_dir(&vfs.root_dir);
    (vfs.iter())
        .map(|e| e.vfs_path.as_str())
        // data-driven-ok: folders of the archive, not unit names
        .filter(|p| p.starts_with("attrib/ebps/races/") && p.contains("/buildings/") && p.ends_with(".rgd"))
        // data-driven-ok: the campaign's folders and the ghosts of the build menu
        .filter(|p| !["/campaign/", "/pm/", "/tow/", "__construction__"].iter().any(|out| p.contains(out)))
        .filter_map(|path| {
            let stem = path.rsplit('/').next()?.strip_suffix(".rgd")?;
            let file = RgdFile::parse(&vfs.read(path).ok()?).ok()?;
            Some((stem.to_string(), read_structure(&file, &file.to_json(&dict))?))
        })
        .collect()
}

/// The table embedded for worlds with no installed game.
pub(crate) fn offline_structures() -> StructureCards {
    static CARDS: OnceLock<StructureCards> = OnceLock::new();
    CARDS
        .get_or_init(|| serde_json::from_str(include_str!("../retail_structure_cards.json")).unwrap_or_default())
        .clone()
}

/// A cone of sight: where it points (sim yaw), half its angle (rad), how far it reaches, and
/// what the unit sees all round (m).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SightCone {
    pub yaw: f32,
    pub half: f32,
    pub range: f32,
    pub inner: f32,
}

impl SimWorld {
    /// Whether ability `stem` runs on `sq`: switched on, or its time not up.
    fn runs(&self, sq: &Squad, stem: &str) -> bool {
        self.m23
            .squads
            .get(&sq.id)
            .is_some_and(|s| s.active_toggles.contains(stem) || s.active_buffs.contains_key(stem))
    }

    /// The cone `sq` sees through, when its sight is no circle.
    pub fn sight_cone(&self, sq: &Squad) -> Option<SightCone> {
        let kit = self.squad_kit(sq)?;
        let focused = self.m26.focused_sight.contains(&sq.id);
        let narrowed: f32 = kit
            .abilities
            .iter()
            .filter(|a| a.cone_mult != 1.0)
            .filter(|a| self.runs(sq, &a.stem) || focused && a.stem == FOCUSED_SIGHT_STEM)
            .map(|a| a.cone_mult)
            .product();
        let deg = kit.sight.cone_deg * narrowed;
        let range = sq.effective_vision_radius();
        (deg < ALL_ROUND_DEG).then(|| SightCone {
            yaw: sq.facing_yaw,
            half: (deg * 0.5).to_radians(),
            range,
            inner: kit.sight.cone_start_m.min(range),
        })
    }

    /// Whether squad `s` sees the ground at `(x, z)` by distance and sight cone (line-of-sight
    /// blockers are the caller's).
    pub fn squad_sight_reaches(&self, s: &Squad, x: f32, z: f32) -> bool {
        let d2 = dist_sq(s.x, s.z, x, z);
        // No cone reaches farther than the circle it is cut from.
        let circle = self.sight_circle(s);
        d2 <= circle * circle
            && self.sight_cone(s).is_none_or(|cone| {
                d2 <= cone.inner * cone.inner
                    || d2 <= cone.range * cone.range
                        && wrap_angle((x - s.x).patan2(z - s.z) - cone.yaw).abs() <= cone.half
            })
    }

    /// Seconds its team keeps the view of `sq` when it is wiped out.
    pub(crate) fn sight_after_death(&self, sq: &Squad) -> f32 {
        self.squad_kit(sq).map_or(AFTER_DEATH_SECS, |k| k.sight.after_death_secs)
    }

    /// What `sq` looks for now with its extended sight.
    fn looks_for<'a>(&'a self, sq: &Squad) -> &'a [ExtendedSight] {
        let Some(kit) = self.squad_kit(sq) else { return &[] };
        if kit.sight.extended.is_empty() {
            return &[];
        }
        let upgrades = self.m23.squads.get(&sq.id).map(|s| &s.installed_kit_upgrades);
        let on = self.detects(sq)
            || kit.sight.extended_from_vet.is_some_and(|rank| sq.vet_level >= rank)
            || kit.abilities.iter().any(|a| a.extends_sight && self.runs(sq, &a.stem))
            || kit.upgrades.iter().any(|u| u.extends_sight && upgrades.is_some_and(|has| has.contains(&u.stem)));
        if on { &kit.sight.extended } else { &[] }
    }

    /// Everything `player` has that looks for enemies now: where it is and what it finds.
    pub(crate) fn extended_eyes(&self, player: PlayerId) -> Vec<(f32, f32, ExtendedSight)> {
        let mut eyes = Vec::new();
        // Armored Vehicle Detection: the infantry its file names looks for vehicles.
        let awake = self.m72.cards.runs(player, "tank_detection");
        for s in self.squads.values().filter(|s| s.owner == player && s.models > 0) {
            eyes.extend(self.looks_for(s).iter().map(|e| (s.x, s.z, *e)));
            if awake && let Some(sight) = self.squad_kit(s).map(|k| &k.sight).filter(|sight| sight.by_card) {
                let able = &sight.extended;
                let sees = able.iter().filter(|e| e.finds != Finds::Infantry);
                eyes.extend(sees.map(|e| (s.x, s.z, ExtendedSight { finds: Finds::Vehicles, ..*e })));
            }
        }
        let card = |ebp: &str| self.stats.structure_cards.get(ebp);
        for b in self.radio_beacons.iter().filter(|b| b.owner == player && b.is_built()) {
            eyes.extend(card(BEACON_EBP).and_then(|c| c.extended).map(|e| (b.x, b.z, e)));
        }
        for d in &self.field_defenses {
            if d.owner == player && !d.destroyed && d.build_progress >= 0.999 {
                eyes.extend(self.defense_card(d).filter(|c| c.always_looks).and_then(|c| c.extended).map(|e| (d.x, d.z, e)));
            }
        }
        // Spy Network and an Interrogation give the headquarters its extended sight.
        if (self.m72.cards.runs(player, "spy_network") || self.m72.interrogations.contains_key(&player))
            && let Some(p) = self.players.get(player as usize)
        {
            let hq = building_marker_ebp(p.faction, BuildingKind::Hq).and_then(card);
            eyes.extend(hq.and_then(|c| c.extended).map(|e| (p.hq_x, p.hq_z, e)));
        }
        eyes
    }

    /// Whether `eyes` ([`Self::extended_eyes`]) find `t`.
    pub(crate) fn found_by(eyes: &[(f32, f32, ExtendedSight)], t: &Squad) -> bool {
        eyes.iter().any(|(x, z, e)| e.finds(t) && dist_sq(*x, *z, t.x, t.z) <= e.radius_m * e.radius_m)
    }

    /// The card of base building `b` as it stood.
    pub(crate) fn standing_building_card(&self, b: &PlacedBuilding) -> Option<&StructureCard> {
        let faction = self.players.get(b.owner as usize)?.faction;
        // The guns of a base have files of their own where no bunker stands.
        let gun = (b.kind == BuildingKind::BaseBunker).then(|| BaseDefenseKind::for_faction(faction).retail_ebps()).flatten();
        self.stats.structure_cards.get(gun.or_else(|| building_marker_ebp(faction, b.kind))?)
    }

    /// The card of base building `b`, or of its ruin.
    pub(crate) fn building_card(&self, b: &PlacedBuilding) -> Option<&StructureCard> {
        let card = self.standing_building_card(b)?;
        if b.hp > 0.0 {
            return Some(card);
        }
        self.stats.structure_cards.get(&card.wreck)
    }

    /// Sight radius (m) of base building `b`, or of its ruin: a Soviet or Ostheer headquarters
    /// in ruins sees nothing, the ruins of the others as far as before.
    pub fn building_sight_m(&self, b: &PlacedBuilding) -> f32 {
        let unread = if b.hp > 0.0 { static_vision::BUILDING_VISION_M } else { 0.0 };
        self.building_card(b).map_or(unread, |c| c.sight_m)
    }

    /// Sight radius (m) round the headquarters of `player`.
    pub fn hq_sight_m(&self, player: PlayerId) -> f32 {
        let hq = self.buildings.iter().find(|b| b.owner == player && b.kind == BuildingKind::Hq);
        hq.map_or(static_vision::HQ_VISION_M, |b| self.building_sight_m(b))
    }

    /// The card of field defense `d`: of the file it was built from, or of its army's usual one.
    pub(crate) fn defense_card(&self, d: &FieldDefense) -> Option<&StructureCard> {
        let ebp = self.retail_placed.get(&d.id).map_or(defense_marker_ebp(d.faction, d.kind), |p| &p.ebp);
        self.stats.structure_cards.get(ebp)
    }
}
