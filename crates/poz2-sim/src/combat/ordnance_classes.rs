//! Sorts every blast, shell and shot by its retail yield so the client picks the matching effect.
//!
//! * **BUG-097 ordnance classes.** [`OrdnanceClass`] sorts every blast, shell and shot by its
//!   retail yield so the client picks the matching effect
//!   ([`SimWorld::last_explosion_classes`], [`SimWorld::grenade_ordnance_class`],
//!   [`SimWorld::last_shot_ordnance_classes`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{GrenadePayload, ShotEvent, SimWorld};

// =======================================================================================
// BUG-097: ordnance classes
// =======================================================================================

/// Retail yield class of a blast, shell or shot (the client's effect tier).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub enum OrdnanceClass {
    /// Rifles and machine guns: no blast.
    SmallArms,
    /// 81/82 mm mortars, hand and rifle grenades.
    #[default]
    MortarOrGrenade,
    /// Tank and anti-tank guns, AP and HE (ZiS-3, PaK 40, 57 mm, 6-pdr, 17-pdr, T-34,
    /// Sherman, Panzer IV, Panther, Tiger, SU-76, SU-85).
    CannonShell,
    /// Satchels, Gammon bombs and every mine.
    SatchelOrMine,
    /// Rocket artillery and aircraft rockets (Katyusha, Walking Stuka, Panzerwerfer,
    /// Nebelwerfer, Calliope, Land Mattress, IL-2 and P-47 rockets).
    RocketSalvo,
    /// 105 to 152 mm guns and howitzers, the 120 mm mortar, off-map heavy barrages.
    HeavyArtillery,
    /// Demolition charges, the 203 mm B-4, Stuka and He 111 bombs, railway guns, the heavy
    /// satchel.
    Colossal,
}

pub(crate) fn has_any(s: &str, keys: &[&str]) -> bool {
    keys.iter().any(|k| s.contains(k))
}

/// The class of a blast from its source name (ability, squad or weapon), payload and size.
pub fn classify_ordnance(
    source_name: &str,
    payload: Option<GrenadePayload>,
    damage: f32,
    radius: f32,
) -> OrdnanceClass {
    let n = source_name.to_ascii_lowercase();
    if has_any(
        &n,
        &[
            "demolition",
            "demoliion",
            "b-4",
            "b4_",
            "203",
            "railway",
            "240mm",
            "stuka dive",
            "dive bomb",
            "heinkel",
            "heavy bombing",
            "strategic_bombing",
            "heavy satchel",
            "gammon_bomb_heavy",
        ],
    ) {
        return OrdnanceClass::Colossal;
    }
    if has_any(
        &n,
        &[
            "satchel", "gammon", " mine", "mine ", "_mine", "mine_", "teller", "s-mine", "smine",
            "tm-35", "pmd",
        ],
    ) {
        return OrdnanceClass::SatchelOrMine;
    }
    if has_any(
        &n,
        &[
            "katyusha",
            "kaytusha",
            "bm-13",
            "walking stuka",
            "wurfrahmen",
            "walking_stuka",
            "panzerwerfer",
            "nebel",
            "calliope",
            "mattress",
            "rocket",
            "sturmtiger",
        ],
    ) {
        return OrdnanceClass::RocketSalvo;
    }
    if has_any(
        &n,
        &[
            "ml-20",
            "ml_20",
            "152",
            "105",
            "lefh",
            "le_fh",
            "howitzer",
            "priest",
            "sexton",
            "25-pounder",
            "25 pounder",
            "25_pounder",
            "25lb",
            "120",
            "hm-38",
            "barrage",
            "artillery",
            "m-30",
            "isu",
            "brummbar",
            "sturmpanzer",
            "bomb",
        ],
    ) {
        return OrdnanceClass::HeavyArtillery;
    }
    match payload {
        Some(GrenadePayload::SatchelCharge) => return OrdnanceClass::SatchelOrMine,
        Some(
            GrenadePayload::Blast
            | GrenadePayload::Molotov
            | GrenadePayload::RifleGrenade
            | GrenadePayload::BundleGrenade
            | GrenadePayload::IncendiaryGrenade,
        ) => {
            return OrdnanceClass::MortarOrGrenade;
        }
        _ => {}
    }
    if has_any(&n, &["mortar", "grenade", "82mm", "81mm", "pm-41", "grw"]) {
        return OrdnanceClass::MortarOrGrenade;
    }
    if has_any(
        &n,
        &[
            "zis",
            "pak",
            "57mm",
            "6-pounder",
            "6_pounder",
            "17-pounder",
            "17_pounder",
            "76mm",
            "75mm",
            "85mm",
            "88mm",
            "kwk",
            "t-34",
            "t34",
            "sherman",
            "panzer",
            "panther",
            "tiger",
            "su-76",
            "su-85",
            "cannon",
            "gun",
        ],
    ) {
        return OrdnanceClass::CannonShell;
    }
    // Unnamed: by yield.
    if damage >= 300.0 || radius >= 10.0 {
        OrdnanceClass::Colossal
    } else if damage >= 150.0 || radius >= 6.5 {
        OrdnanceClass::HeavyArtillery
    } else if radius > 0.0 || damage > 0.0 {
        OrdnanceClass::MortarOrGrenade
    } else {
        OrdnanceClass::SmallArms
    }
}

/// The class of a shot by its retail weapon stem; `None` for an empty stem.
pub fn classify_weapon_stem(stem: &str) -> Option<OrdnanceClass> {
    if stem.is_empty() {
        return None;
    }
    let s = stem.to_ascii_lowercase();
    if has_any(
        &s,
        &[
            "mg",
            "rifle",
            "smg",
            "carbine",
            "pistol",
            "kar98",
            "mosin",
            "ppsh",
            "mp40",
            "mp44",
            "stg",
            "garand",
            "thompson",
            "bren",
            "lee_enfield",
            "dp-28",
            "dshk",
            "maxim",
            "m1919",
            "m2hb",
            "50cal",
            "browning",
            "flame",
            "sniper",
            "ptrs",
            "boys",
            "coax",
            "_bar_",
            "m1_carbine",
        ],
    ) && !has_any(&s, &["grenade", "cannon"])
    {
        return Some(OrdnanceClass::SmallArms);
    }
    if has_any(
        &s,
        &[
            "panzerfaust",
            "panzerschreck",
            "bazooka",
            "piat",
            "faust",
            "schreck",
            "recoilless",
        ],
    ) {
        return Some(OrdnanceClass::CannonShell);
    }
    Some(classify_ordnance(&s, None, 0.0, 0.0))
}

/// One blast this tick, with its class (BUG-097).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClassifiedExplosion {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub damage: f32,
    pub class: OrdnanceClass,
    /// Ability, squad or weapon behind it.
    pub source_name: String,
}

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-097
    // -----------------------------------------------------------------------------------

    /// Every blast of this tick with its retail yield class.
    pub fn last_explosion_classes(&self) -> &[ClassifiedExplosion] {
        &self.m55.last_explosions
    }

    /// The class of grenade, shell or bomb `grenade_id` still in the air.
    pub fn grenade_ordnance_class(&self, grenade_id: u32) -> Option<OrdnanceClass> {
        if let Some(c) = self.m55.grenade_classes.get(&grenade_id) {
            return Some(*c);
        }
        let g = self.grenades.iter().find(|g| g.id == grenade_id)?;
        let (radius, damage) = g.payload.blast();
        Some(classify_ordnance(
            &g.source_name,
            Some(g.payload),
            damage,
            radius,
        ))
    }

    /// The class of each shot of [`SimWorld::last_shots`] this tick, in the same order.
    pub fn last_shot_ordnance_classes(&self) -> Vec<Option<OrdnanceClass>> {
        self.last_shots.iter().map(shot_ordnance_class).collect()
    }

    /// Note a blast for [`Self::last_explosion_classes`] (the grenade loop sets its class
    /// first; any other blast is classed by its source name and yield).
    pub(crate) fn m55_note_blast(
        &mut self,
        x: f32,
        z: f32,
        radius: f32,
        damage: f32,
        source_name: &str,
    ) {
        let class = self
            .m55
            .blast_class
            .unwrap_or_else(|| classify_ordnance(source_name, None, damage, radius));
        if self.m55.last_explosions.len() < 256 {
            self.m55.last_explosions.push(ClassifiedExplosion {
                x,
                z,
                radius,
                damage,
                class,
                source_name: source_name.to_string(),
            });
        }
    }
}

fn shot_ordnance_class(s: &ShotEvent) -> Option<OrdnanceClass> {
    classify_weapon_stem(s.weapon_stem.as_str()).or(Some(if s.is_cannon {
        OrdnanceClass::CannonShell
    } else {
        OrdnanceClass::SmallArms
    }))
}
