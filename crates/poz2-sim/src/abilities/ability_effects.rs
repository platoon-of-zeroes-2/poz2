//! Milestone 72 (BUG-351): what a squad's active abilities do, from their retail files.
//!
//! The command card carried every retail ability with its price, range and recharge, but
//! most buttons then applied a profile guessed from a word in the ability's name: any
//! "special rounds" gave penetration x1.5 and damage x1.2, every officer the same 10 m
//! accuracy aura, every sprint x1.35. [`EFFECTS`] lists what each file's `action_list`
//! applies instead: who it reaches, for how long, after which delay, and each modifier's own
//! number. The live test `live_m72_ability_numbers_match_the_archive` reads every number
//! back from the installed game.
//!
//! A running part is an ordinary entry of [`crate::abilities::squad_kit_actions::SquadKitState::active_buffs`], keyed
//! by the ability's stem (`stem#1` for its second part), so saves, the HUD and the state
//! hash already know it. Its modifiers join the squad upgrades' in
//! [`crate::Squad::upgrade_mods`].

use poz2_map::portable_math::PortableMath;
use crate::abilities::squad_kit_actions::{ActiveKitBuff, KitBuffProfile};
use crate::abilities::upgrade_effects::UpgradeModifier;
use crate::squad_kits::{AbilityArchetype, RetailAbilitySpec};
use crate::stats::WeaponStats;
use crate::{
    DamageSource, SIM_DT, SIM_TICK_HZ, ShotEvent, SimWorld, Squad, SquadId, TickerKind, dist_sq,
};

/// Who a part of an ability works on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reach {
    /// The squad that used it.
    Own,
    /// The clicked squad (or the closest one to the clicked point).
    Target,
    /// Friendly infantry within this radius (m) of the squad, itself included.
    Infantry(f32),
    /// Friendly vehicles within this radius (m) of the squad, itself included.
    Vehicles(f32),
}

/// Which hardpoints `enable_weapon_modifier` switches off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disarm {
    No,
    Main,
    Secondaries,
    All,
}

/// One retail modifier: `(file stem, added instead of multiplied, value)`.
pub type Mod = (&'static str, bool, f32);

/// One group of modifiers an ability starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    pub reach: Reach,
    /// Seconds it runs; `0` runs until the toggle is switched off.
    pub secs: f32,
    /// Seconds before the modifiers start (a tank digging in).
    pub delay: f32,
    /// Veterancy the squad needs for this part.
    pub vet: u8,
    pub mods: &'static [Mod],
    /// `move_enable_modifier` off: a move order ends it.
    pub hold: bool,
    /// `facing_only_enable`: the squad only turns; a move order does not move it.
    pub pinned: bool,
    pub disarm: Disarm,
    /// `change_weapon`: the main gun while it runs, and the one mounted again afterwards
    /// (empty: the new gun stays).
    pub gun: Option<(&'static str, &'static str)>,
}

pub(crate) const NONE: Part = Part {
    reach: Reach::Own,
    secs: 0.0,
    delay: 0.0,
    vet: 0,
    mods: &[],
    hold: false,
    pinned: false,
    disarm: Disarm::No,
    gun: None,
};

pub(crate) const fn own(secs: f32, mods: &'static [Mod]) -> Part {
    Part { secs, mods, ..NONE }
}

const fn on(reach: Reach, secs: f32, mods: &'static [Mod]) -> Part {
    Part {
        reach,
        secs,
        mods,
        ..NONE
    }
}

/// A shell switch: the gun is down for `secs` while the crew changes rounds.
const fn shells(secs: f32, gun: &'static str) -> Part {
    Part {
        secs,
        disarm: Disarm::Main,
        gun: Some((gun, "")),
        ..NONE
    }
}

pub(crate) const ACC: &str = "accuracy_weapon_modifier";
pub(crate) const RECV_ACC: &str = "received_accuracy_modifier";
pub(crate) const RECV_DMG: &str = "received_damage_modifier";
pub(crate) const RECV_SUPP: &str = "received_suppression_squad_modifier";
pub(crate) const COOLDOWN: &str = "cooldown_weapon_modifier";
pub(crate) const RELOAD: &str = "reload_weapon_modifier";
pub(crate) const DAMAGE: &str = "damage_weapon_modifier";
pub(crate) const PEN: &str = "weapon_penetration_modifier";
pub(crate) const RANGE: &str = "range_weapon_modifier";
pub(crate) const SUPP: &str = "weapon_suppression_modifier";
/// [`SUPP`] on the mounts after the main gun.
pub const COAX_SUPP: &str = "weapon_suppression_modifier@secondary";
pub(crate) const BURST: &str = "weapon_burst_length_modifier";
const SCATTER: &str = "weapon_scatter_modifier";
pub(crate) const POSTURE: &str = "posture_speed_modifier";
pub(crate) const SPEED: &str = "speed_maximum_modifier";
const ROTATION: &str = "rotation_speed_modifier";
pub(crate) const SIGHT: &str = "sight_radius_modifier";
pub(crate) const ARMOR: &str = "armor_modifier";
pub(crate) const HEALTH: &str = "health_maximum_modifier";
const REGEN: &str = "health_regeneration_modifier";
pub(crate) const CAPTURE: &str = "capture_rate_squad_modifier";
pub(crate) const REVERT: &str = "capture_revert_rate_squad_modifier";
const DETECT: &str = "detect_global_camouflage_radius";
const TRAVERSE: &str = "horizontal_speed_weapon_modifier";

const BLITZ: &[Mod] = &[
    (RELOAD, false, 0.75),
    (ACC, false, 1.2),
    (RECV_ACC, false, 0.75),
    (SPEED, false, 1.2),
];
const BLITZ_PANZER_IV: &[Mod] = &[
    (RELOAD, false, 0.75),
    (ACC, false, 1.2),
    (RECV_ACC, false, 0.75),
    (SPEED, false, 1.4),
];
const COVERING_FIRE: &[Part] = &[
    own(
        11.1,
        &[
            (ACC, false, 0.1),
            (COOLDOWN, false, 0.1),
            (RELOAD, false, 0.25),
            (BURST, false, 1.2),
        ],
    ),
    on(
        Reach::Target,
        11.1,
        &[(ACC, false, 0.45), (POSTURE, true, -1.0)],
    ),
];
/// Two seconds of aim, then ten times the penetration on the next shots.
const WEAK_POINT: &[Part] = &[Part {
    delay: 2.0,
    ..own(10.0, &[(PEN, false, 10.0)])
}];
const WEAK_POINT_TANK: &[Part] = &[
    Part {
        delay: 2.0,
        ..own(10.0, &[(PEN, false, 10.0)])
    },
    Part {
        disarm: Disarm::Main,
        ..own(3.0, &[])
    },
];
const SPRINT: &[Part] = &[own(5.0, &[(POSTURE, true, 2.0)])];
const OORAH: &[Part] = &[own(10.0, &[(POSTURE, true, 1.0)])];
const HOT_ROUNDS: &[Part] = &[own(
    30.0,
    &[(DAMAGE, false, 2.0), (RELOAD, false, 0.5), (PEN, true, 9.0)],
)];
const SPEARHEAD: &[Part] = &[own(
    0.0,
    &[
        (ROTATION, false, 0.75),
        (SIGHT, false, 1.5),
        (COAX_SUPP, true, 0.02),
    ],
)];
/// What a propaganda shell leaves on a frightened squad ([`SimWorld::m72_propaganda`]).
pub const PROPAGANDA_FEAR: &str = "propaganda_fear";
const HANDBRAKE: &[Part] = &[Part { hold: true, ..NONE }];

/// Every ability whose effect is a set of retail modifiers or a gun swap.
pub const EFFECTS: &[(&[&str], &[Part])] = &[
    // ---------------------------------------------------------------- officers
    (
        &["assault_officer_draw_fire"],
        &[
            own(15.0, &[(RECV_ACC, false, 0.8), (ACC, false, 1.25)]),
            Part {
                hold: true,
                ..own(2.0, &[])
            },
        ],
    ),
    (
        &["assault_officer_inspiration"],
        &[
            on(Reach::Infantry(20.0), 20.0, &[(ACC, false, 1.15)]),
            Part {
                hold: true,
                ..own(2.0, &[])
            },
        ],
    ),
    (
        &["assault_officer_inspiration_vet3"],
        &[
            on(Reach::Infantry(20.0), 20.0, &[(ACC, false, 1.25)]),
            Part {
                hold: true,
                ..own(2.0, &[])
            },
        ],
    ),
    (
        &["commissar_not_one_step_back"],
        &[on(
            Reach::Target,
            20.0,
            &[
                (ACC, false, 1.2),
                (COOLDOWN, false, 0.5),
                (RECV_ACC, false, 1.2),
            ],
        )],
    ),
    (
        &["commissar_hold_the_line"],
        &[on(
            Reach::Target,
            20.0,
            &[
                (RECV_ACC, false, 0.7),
                (RECV_DMG, false, 0.9),
                (POSTURE, true, -1.0),
            ],
        )],
    ),
    (
        &["kv_2_inspire_mp"],
        &[on(
            Reach::Infantry(30.0),
            15.0,
            &[(COOLDOWN, false, 0.8), (POSTURE, true, 1.0)],
        )],
    ),
    (
        &["lieutenant_captain_on_me_aura_mp"],
        &[
            on(
                Reach::Target,
                8.0,
                &[(ACC, false, 1.2), (RECV_ACC, false, 0.8)],
            ),
            on(
                Reach::Target,
                4.0,
                &[(POSTURE, true, 1.0), (RECV_SUPP, false, 0.0)],
            ),
        ],
    ),
    (
        &[crate::abilities::ability_orders::HEROIC_CHARGE],
        &[on(
            Reach::Target,
            15.0,
            &[
                (ACC, false, 1.2),
                (RECV_ACC, false, 0.8),
                (POSTURE, true, 1.0),
            ],
        )],
    ),
    (
        &["lt_specialization_focus"],
        &[on(
            Reach::Infantry(15.0),
            15.0,
            &[(ACC, false, 1.25), (DAMAGE, false, 1.3)],
        )],
    ),
    (
        &["west_german_tiger_vehicle_aura"],
        &[on(
            Reach::Vehicles(35.0),
            30.0,
            &[(RECV_ACC, false, 0.8), (RELOAD, false, 0.8)],
        )],
    ),
    (
        &["west_german_tiger_vehicle_aura_vet2"],
        &[on(
            Reach::Vehicles(40.0),
            30.0,
            &[
                (RECV_ACC, false, 0.8),
                (RELOAD, false, 0.8),
                (ACC, false, 1.2),
            ],
        )],
    ),
    // ---------------------------------------------------------------- marks
    (
        &["command_panther_mark_target"],
        &[on(
            Reach::Target,
            20.0,
            &[(RECV_ACC, false, 1.15), (RECV_DMG, false, 1.25)],
        )],
    ),
    (
        &["command_tank_mark_vehicle"],
        &[on(
            Reach::Target,
            30.0,
            &[(ARMOR, false, 0.8), (RECV_ACC, false, 1.25)],
        )],
    ),
    (
        &["panzer_grenadier_mark_target"],
        &[
            on(Reach::Target, 15.0, &[(RECV_ACC, false, 1.3)]),
            own(15.0, &[(RECV_ACC, false, 1.15)]),
        ],
    ),
    (
        &["terror_officer_mark_target"],
        &[on(Reach::Target, 20.0, &[(RECV_ACC, false, 1.3)])],
    ),
    (
        &["wc51_mark_target"],
        &[on(
            Reach::Target,
            30.0,
            &[(ARMOR, false, 0.75), (RECV_ACC, false, 1.25)],
        )],
    ),
    (
        &["button_vehicle_mp"],
        &[Part {
            disarm: Disarm::Secondaries,
            ..on(
                Reach::Target,
                10.0,
                &[
                    (SPEED, false, 0.33),
                    (ROTATION, false, 0.33),
                    (SIGHT, false, 0.01),
                    (RELOAD, false, 1.25),
                ],
            )
        }],
    ),
    // The Soviet commander's Mark Vehicle: 3 s for the spotter, then a minute.
    (
        &["mark_vehicle"],
        &[Part {
            delay: 3.0,
            ..on(Reach::Target, 60.0, &[(RECV_DMG, false, 1.35)])
        }],
    ),
    // ---------------------------------------------------------------- rounds
    (
        &["heat_shells_ability_mp"],
        &[own(20.0, &[(DAMAGE, false, 1.3), (PEN, false, 1.3)])],
    ),
    (&["dshk_armor_piercing"], &[own(30.0, &[(PEN, false, 3.0)])]),
    (
        &["m1_atgun_piercing_ability"],
        &[own(30.0, &[(PEN, false, 1.5)])],
    ),
    (
        &["m2hb_50cal_ap_rounds_mp"],
        &[own(
            30.0,
            &[
                (DAMAGE, false, 1.25),
                (RELOAD, false, 0.5),
                (PEN, true, 10.0),
            ],
        )],
    ),
    (
        &["mg34_phosphorus_rounds_mp", "mg42_phosphorus_rounds_mp"],
        HOT_ROUNDS,
    ),
    (
        &["pak40_target_weak_point_mp", "pak43_target_weak_point_mp"],
        WEAK_POINT,
    ),
    (
        &["elefant_critical_shots_mp", "stug_puma_critical_shots_mp"],
        WEAK_POINT_TANK,
    ),
    (
        &["jagdtiger_piercing_shell_ability_mp"],
        &[Part {
            gun: Some((
                "jagdtiger_pak_44_128mm_piercing_gun_mp",
                "jagdtiger_pak_44_128mm_gun_mp",
            )),
            ..own(34.0, &[(RELOAD, false, 1.25)])
        }],
    ),
    (
        &["m10_apcpc_shells"],
        &[Part {
            gun: Some(("m10_m5_3inch_ap_gun_mp", "m10_m5_3inch_gun_mp")),
            ..own(24.0, &[])
        }],
    ),
    (
        &["m10_apcpc_shells_vet"],
        &[Part {
            gun: Some(("m36_m4_90mm_ap_gun_mp", "m36_m4_90mm_gun_mp")),
            ..own(24.0, &[])
        }],
    ),
    (
        &["m5_stuart_shell_shock"],
        &[Part {
            gun: Some(("m5_stuart_shell_shock_shot_mp", "m5a1_stuart_m6_37mm_mp")),
            ..own(6.0, &[])
        }],
    ),
    (
        &["sherman_ammo_switch_he_shell_mp"],
        &[shells(6.0, "sherman_m3_75mm_he_shell_mp")],
    ),
    (
        &["sherman_ammo_switch_ap_shell_mp"],
        &[shells(6.0, "sherman_m3_75mm_mp")],
    ),
    (
        &["sherman_76mm_ammo_switch_hvap_shell_mp"],
        &[shells(6.0, "sherman_76mm_hvap_gun")],
    ),
    (
        &["sherman_76mm_ammo_switch_ap_shell_mp"],
        &[shells(6.0, "sherman_76mm_gun")],
    ),
    (
        &["isu152_ammo_switch_he_shell_mp"],
        &[shells(11.0, "isu152_ml-20s_152mm_howitzer_gun_mp")],
    ),
    (
        &["isu152_ammo_switch_ap_shell_mp"],
        &[shells(11.0, "isu152_ml-20s_152mm_armor_piercing_mp")],
    ),
    (
        &["anti_tank_45mm_ammo_switch_cannister_shell_mp"],
        &[shells(6.0, "53k_45mm_m1937_at_gun_canister_mp")],
    ),
    (
        &["anti_tank_45mm_ammo_switch_ap_shell_mp"],
        &[shells(6.0, "53k_45mm_m1937_at_gun_mp")],
    ),
    // The crew winches the next 38 cm rocket in for 39 s.
    (
        &[crate::abilities::ability_orders::STURMTIGER_RELOAD],
        &[own(39.0, &[(SPEED, false, 0.4)])],
    ),
    // ---------------------------------------------------------------- sight
    // `extended_sight_enable`: see [`crate::abilities::ability_orders::DETECTORS`].
    (
        &[
            "conscript_tank_detection_mp",
            "partisan_tank_detection_mp",
            "stormtrooper_tank_detection_mp",
            "tommy_tank_detection_mp",
        ],
        &[own(30.0, &[])],
    ),
    // The Uhu's lamp also finds camouflage half as far again (25 m to 37.5 m).
    (
        &[crate::abilities::ability_orders::UHU_DETECTION_STEM],
        &[own(30.0, &[(DETECT, false, 1.5)])],
    ),
    (
        &["scout_car_halftrack_infantry_awareness_mp"],
        &[own(20.0, &[])],
    ),
    (
        &["kubelwagen_detection_mp"],
        &[own(0.0, &[(DETECT, true, 20.0), (SPEED, false, 0.5)])],
    ),
    (
        &["observation_mode"],
        &[Part {
            disarm: Disarm::All,
            ..own(0.0, &[(SIGHT, false, 1.5)])
        }],
    ),
    (
        &["vehicle_recon_toggle_mp"],
        &[
            Part {
                disarm: Disarm::All,
                ..own(0.0, &[(SIGHT, false, 1.5)])
            },
            Part {
                vet: 1,
                ..own(0.0, &[(CAPTURE, true, 1.0), (REVERT, true, 1.0)])
            },
        ],
    ),
    (
        &["radio_setup_251_correct_mp"],
        &[Part {
            disarm: Disarm::All,
            hold: true,
            ..NONE
        }],
    ),
    (
        &["scout_car_223_lockdown"],
        &[Part {
            hold: true,
            ..own(0.0, &[(RECV_DMG, false, 0.75)])
        }],
    ),
    (&["supply_truck_lockdown_soviet_mp"], HANDBRAKE),
    (
        &["su76_su85_zis3_53k_isu152_infantry_tracking_mp"],
        &[own(20.0, &[(SIGHT, false, 1.4)])],
    ),
    // ---------------------------------------------------------------- stances
    (
        &["brit_emplacement_braced_mp"],
        &[Part {
            disarm: Disarm::All,
            ..own(20.0, &[(ARMOR, true, 5.0), (HEALTH, false, 4.0)])
        }],
    ),
    (
        &["cover_specialization_hunker_down"],
        &[Part {
            pinned: true,
            ..own(0.0, &[(RECV_DMG, false, 0.5), (SIGHT, false, 1.5)])
        }],
    ),
    (
        &["emplacement_stand_fast_mp"],
        &[own(90.0, &[(REGEN, true, 0.5)])],
    ),
    (
        &["german_hulldown_tanks_mp"],
        &[
            Part { hold: true, ..NONE },
            Part {
                delay: 10.0,
                ..own(0.0, &[(RANGE, false, 1.25), (RECV_DMG, false, 0.75)])
            },
        ],
    ),
    (
        &["kv1_hulldown_mp"],
        &[
            Part { hold: true, ..NONE },
            Part {
                delay: 10.0,
                ..own(0.0, &[(RECV_DMG, false, 0.85), (RELOAD, false, 0.85)])
            },
        ],
    ),
    (
        &["halftrack_250_lockdown_mp"],
        &[
            Part { hold: true, ..NONE },
            Part {
                delay: 3.0,
                ..own(
                    0.0,
                    &[
                        (RANGE, true, 10.0),
                        (RECV_DMG, false, 0.5),
                        (SUPP, true, 7e-5),
                    ],
                )
            },
        ],
    ),
    (&["handbrake_mode_mp", "handbrake_mode_new_mp"], HANDBRAKE),
    (
        &["kv-2_seige_mode"],
        &[Part {
            hold: true,
            gun: Some(("kv2_m10_152mm_indirect", "kv2_m10_152mm")),
            ..own(0.0, &[(RELOAD, false, 0.75)])
        }],
    ),
    (
        &["sherman_spearhead_mp"],
        &[own(
            0.0,
            &[
                (ROTATION, false, 0.75),
                (SPEED, false, 0.75),
                (RANGE, true, 10.0),
                (PEN, false, 1.2),
            ],
        )],
    ),
    (&["spearhead_mp", "tiger_spearhead_mp"], SPEARHEAD),
    (
        &["tank_vet_point_capture_ability_mp"],
        &[Part {
            disarm: Disarm::All,
            ..own(0.0, &[(CAPTURE, true, 1.0), (REVERT, true, 1.0)])
        }],
    ),
    // ---------------------------------------------------------------- fire modes
    (
        &[
            "fire_superiority_airbourne_mp",
            "riflemen_cavalry_covering_fire_mp",
        ],
        COVERING_FIRE,
    ),
    (
        &["luchs_suppression_mp"],
        &[own(
            20.0,
            &[
                (DAMAGE, false, 0.5),
                (SUPP, true, 0.001),
                (COAX_SUPP, true, 0.0075),
            ],
        )],
    ),
    (
        &["m1_atgun_take_aim_ability"],
        &[own(20.0, &[(RANGE, true, 10.0), (SIGHT, false, 1.75)])],
    ),
    (
        &["maxim_sustained_fire_mp"],
        &[
            own(
                30.0,
                &[
                    (COOLDOWN, false, 0.5),
                    (BURST, false, 2.0),
                    (SUPP, false, 1.25),
                ],
            ),
            Part {
                vet: 1,
                ..own(30.0, &[(RELOAD, false, 0.5)])
            },
        ],
    ),
    (
        &["obers_suppressive_fire_mp"],
        &[own(12.0, &[(DAMAGE, false, 0.5), (SUPP, true, 0.0075)])],
    ),
    (
        &["paratrooper_suppressing_fire_ability_mp"],
        &[own(
            11.1,
            &[
                (COOLDOWN, false, 0.25),
                (BURST, false, 3.0),
                (SUPP, true, 0.01),
            ],
        )],
    ),
    (
        &["rear_echelon_volley_fire_ability_mp"],
        &[own(
            15.0,
            &[
                (POSTURE, true, -2.0),
                (RECV_ACC, false, 1.15),
                (ACC, false, 0.5),
                (SUPP, true, 0.01),
            ],
        )],
    ),
    (
        &["universal_carrier_vickers_suppression_mp"],
        &[own(
            30.0,
            &[
                (ACC, false, 0.8),
                (BURST, false, 1.25),
                (SCATTER, false, 2.0),
                (SUPP, true, 0.00015),
            ],
        )],
    ),
    (
        &["vickers_take_aim_mp"],
        &[own(
            30.0,
            &[
                (ACC, false, 1.15),
                (RANGE, true, 7.0),
                (RELOAD, false, 0.5),
                (PEN, true, 6.0),
            ],
        )],
    ),
    // ---------------------------------------------------------------- speed
    (
        &[
            "assault_grenadier_sprint_mp",
            "jeager_light_sprint_mp",
            "panzerfusillier_sprint_mp",
            "stormtrooper_sprint_mp",
            "tommy_sprint_mp",
        ],
        SPRINT,
    ),
    (&["conscript_oorah_mp", "rifleman_fire_up_mp"], OORAH),
    (
        &["sniper_hmg_sprint_mp"],
        &[own(10.0, &[(POSTURE, true, 1.0), (SPEED, true, 1.8)])],
    ),
    (
        &["brit_6_pounder_rapid_maneuver_mp"],
        &[own(20.0, &[(SPEED, false, 1.25), (ROTATION, false, 1.25)])],
    ),
    (&["combat_blitz_mp"], &[own(10.0, BLITZ_PANZER_IV)]),
    (
        &[
            "combat_blitz_king_tiger_mp",
            "combat_blitz_panther_mp",
            "combat_blitz_tiger_mp",
        ],
        &[own(10.0, BLITZ)],
    ),
    (
        &["panther_tiger_blitzkrieg_mp"],
        &[own(15.0, &[(RECV_ACC, false, 0.75), (SPEED, false, 1.15)])],
    ),
    (
        &["panzer_panther_tiger_ostwind_blitzkrieg_mp"],
        &[own(15.0, &[(RECV_ACC, false, 0.75), (SPEED, false, 1.35)])],
    ),
    (
        &["conscript_evasive_tactics_mp"],
        &[Part {
            pinned: true,
            ..own(
                0.0,
                &[
                    (ACC, false, 0.8),
                    (RECV_DMG, false, 0.9),
                    (RECV_SUPP, false, 0.0),
                ],
            )
        }],
    ),
    (
        &["cromwell_hunt_vehicle_boost_mp"],
        &[own(25.0, &[(PEN, false, 1.2), (ACC, false, 1.2)])],
    ),
    (
        &["flanking_speed"],
        &[own(
            10.0,
            &[
                (SPEED, false, 1.3),
                (RECV_ACC, false, 0.75),
                (TRAVERSE, false, 1.2),
            ],
        )],
    ),
    (
        &["m3_halftrack_speed_boost_mp", "wc51_speed_boost_mp"],
        &[Part {
            disarm: Disarm::All,
            ..own(20.0, &[(SPEED, false, 1.75)])
        }],
    ),
    (
        &["m5_m3a1_overdrive_mp"],
        &[own(
            20.0,
            &[(RECV_ACC, false, 0.75), (RECV_ACC, false, 0.5)],
        )],
    ),
    (
        &["tune_up_bonus_mp"],
        &[own(15.0, &[(RECV_ACC, false, 0.75), (SPEED, false, 1.15)])],
    ),
    (
        &[
            "paratrooper_assault_move_test_mp",
            "stormtrooper_assault_ambush_mp",
        ],
        &[own(
            10.0,
            &[
                (ACC, false, 1.5),
                (POSTURE, true, -2.0),
                (RECV_ACC, false, 1.5),
                (BURST, false, 2.5),
            ],
        )],
    ),
    // ---------------------------------------------------------------- propaganda shells
    (
        &[PROPAGANDA_FEAR],
        &[own(15.0, &[(POSTURE, true, -1.0), (RECV_ACC, false, 1.25)])],
    ),
    // ---------------------------------------------------------------- healing
    (
        &["infantry_medkits_mp", "infantry_medkits_partisans_mp"],
        &[Part {
            delay: 6.0,
            ..on(Reach::Target, 20.0, &[(REGEN, true, 0.5)])
        }],
    ),
];

/// An ability that fires one round of a special weapon (`use_accessory_weapon`), then
/// reloads the gun.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AccessoryShot {
    pub stem: &'static str,
    pub weapon: &'static str,
    /// Retail criticals the hit leaves on a vehicle, as the sim models them.
    pub engine: bool,
    pub blind: bool,
    /// Seconds its crew neither moves nor fires.
    pub stun_secs: f32,
    /// The shot kills the soldier it hits (`soldier_sniped`).
    pub snipe: bool,
    /// Rounds of a skill shot (`target_override_direction_times_max_range`, BUG-374): each
    /// flies the whole range of its gun towards the click, through everything on the way
    /// (`behaviour.piercing`). 0: one round at the target.
    pub line: u8,
}

const fn shot(stem: &'static str, weapon: &'static str) -> AccessoryShot {
    AccessoryShot {
        stem,
        weapon,
        engine: false,
        blind: false,
        stun_secs: 0.0,
        snipe: false,
        line: 0,
    }
}

pub const ACCESSORY_SHOTS: &[AccessoryShot] = &[
    AccessoryShot {
        engine: true,
        ..shot("aec_tread_shot_vet_0_mp", "aec_tread_shot_mp")
    },
    AccessoryShot {
        engine: true,
        ..shot("aec_tread_shot_vet_1mp", "aec_tread_shot_mp")
    },
    AccessoryShot {
        engine: true,
        ..shot("m5_stuart_damage_engine", "m5_stuart_damage_engine_shot_mp")
    },
    AccessoryShot {
        blind: true,
        ..shot("stug_e_critical_shots_mp", "stug_e_critical_shot_mp")
    },
    AccessoryShot {
        engine: true,
        ..shot(
            "sniper_boys_anti_tank_critical_shot_mp",
            "boys_at_rifle_sniper_critical_shot_mp",
        )
    },
    AccessoryShot {
        line: 1,
        ..shot(
            "pershing_hvap_piercing_shot_ability",
            "m26_pershing_90mm_hvap_piercing_shot_mp",
        )
    },
    AccessoryShot {
        line: 2,
        blind: true,
        stun_secs: 2.5,
        ..shot(
            "firefly_tulip_rocket_barrage_skill_shot_mp",
            "sherman_firefly_rocket_left_mp",
        )
    },
    shot(
        "isu152_concrete_piercing_round_mp",
        "isu152_ml-20s_152mm_howitzer_gun_piercing_shot_mp",
    ),
    AccessoryShot {
        engine: true,
        stun_secs: 3.0,
        ..shot("puma_aimed_shot_mp", "sdkfz_234_puma_aimed_shot_mp")
    },
    shot(
        "b4_203mm_direct_fire_mp",
        "b4_203_direct_fire_accessory_weapon_mp",
    ),
    AccessoryShot {
        stun_secs: 3.0,
        ..shot(
            "avre_spigot_mortar_attack_mp",
            "churchill_avre_spigot_mortar_mp",
        )
    },
    AccessoryShot {
        stun_secs: 3.0,
        ..shot(
            "avre_spigot_mortar_attack_vet_3_mp",
            "churchill_avre_spigot_mortar_vet_3_mp",
        )
    },
    AccessoryShot {
        stun_secs: 2.5,
        ..shot("is2_fragmentation_he_mp", "is2_d25t_122mm_fragmentation_mp")
    },
    shot("m8_canister_shot", "m8_greyhound_m6_37mm_canister_shot_mp"),
    AccessoryShot {
        snipe: true,
        ..shot(
            "pm_airborne_assassinate_shot",
            "m1a1_carbine_snipe_pathfinder_mp",
        )
    },
    AccessoryShot {
        snipe: true,
        ..shot("sniper_incendiary_round_mp", "g43_sniper_incendiary_mp")
    },
];

/// How far off a skill shot's line a hull or an infantry squad's middle is still struck.
const LINE_HULL_M: f32 = 2.5;
const LINE_RANKS_M: f32 = 1.5;

/// What ability `stem` does, when it is a set of modifiers.
pub fn ability_parts(stem: &str) -> Option<&'static [Part]> {
    EFFECTS
        .iter()
        .find(|(stems, _)| stems.contains(&stem))
        .map(|(_, parts)| *parts)
}

pub fn accessory_shot(stem: &str) -> Option<&'static AccessoryShot> {
    ACCESSORY_SHOTS.iter().find(|s| s.stem == stem)
}

/// The key part `i` of ability `stem` runs under.
pub(crate) fn part_key(stem: &str, i: usize) -> String {
    if i == 0 {
        stem.to_string()
    } else {
        format!("{stem}#{i}")
    }
}

/// The part running under `key`.
pub(crate) fn part_of_key(key: &str) -> Option<&'static Part> {
    let (stem, i) = match key.rsplit_once('#') {
        Some((stem, i)) => (stem, i.parse::<usize>().ok()?),
        None => (key, 0),
    };
    crate::commanders::commander_cards::army_part(stem, i).or_else(|| ability_parts(stem)?.get(i))
}

/// Whether a running part pins its squad to the spot (a move order only turns it).
pub(crate) fn is_pinned_key(key: &str) -> bool {
    part_of_key(key).is_some_and(|p| p.pinned)
}

/// A part's modifiers as [`crate::abilities::upgrade_effects`] folds them.
pub(crate) fn part_modifiers(p: &Part) -> impl Iterator<Item = UpgradeModifier> + '_ {
    p.mods
        .iter()
        .map(|(name, add, value)| UpgradeModifier::plain(name, *add, *value))
}

/// Carry every temporary change on the mounted gun over to the new one: commander buffs and
/// bulletins scale the gun in place and divide themselves out when they end.
fn carry_changes(new: &mut WeaponStats, mounted: &WeaponStats, stock: &WeaponStats) {
    let k = |a: f32, b: f32| if a > 0.0 && b > 0.0 { a / b } else { 1.0 };
    let acc = k(mounted.acc_near, stock.acc_near);
    (new.acc_near, new.acc_mid, new.acc_far) =
        (new.acc_near * acc, new.acc_mid * acc, new.acc_far * acc);
    let pen = k(mounted.pen_near, stock.pen_near);
    (new.pen_near, new.pen_mid, new.pen_far) =
        (new.pen_near * pen, new.pen_mid * pen, new.pen_far * pen);
    new.damage *= k(mounted.damage, stock.damage);
    new.cooldown_secs *= k(mounted.cooldown_secs, stock.cooldown_secs);
    new.reload_secs *= k(mounted.reload_secs, stock.reload_secs);
    new.range_far += mounted.range_far - stock.range_far;
}

impl SimWorld {
    /// Retail weapon `stem` on squad `sq`, with the squad's intel bulletins.
    fn m72_weapon_for(&self, sq: &Squad, stem: &str) -> Option<WeaponStats> {
        let mut w = self.stats.slot_weapon(stem)?;
        if w.weapon_stem.is_empty() {
            w.weapon_stem = stem.to_string();
        }
        sq.bulletin_mods.apply_weapon(&mut w);
        for mods in &sq.bulletin_weapon_types {
            mods.apply(stem, &mut w);
        }
        Some(w)
    }

    /// Mount gun `stem` as the squad's main weapon.
    pub(crate) fn m72_mount_gun(&mut self, squad_id: SquadId, stem: &str) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        if sq.weapon.weapon_stem == stem {
            return true;
        }
        let Some(mut new) = self.m72_weapon_for(sq, stem) else {
            return false;
        };
        if let Some(stock) = self.m72_weapon_for(sq, &sq.weapon.weapon_stem) {
            carry_changes(&mut new, &sq.weapon, &stock);
        }
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            new.is_cannon |= sq.weapon.is_cannon;
            sq.mag_remaining = new.mag_size.max(1);
            if sq.base_weapon.is_some() {
                sq.base_weapon = Some(new.clone());
            }
            sq.weapon = new;
        }
        true
    }

    /// Why ability `spec` would do nothing now: those shells are already loaded.
    pub(crate) fn m72_ability_is_moot(&self, sq: &Squad, stem: &str) -> bool {
        ability_parts(stem).is_some_and(|parts| {
            parts.iter().any(|p| {
                p.gun
                    .is_some_and(|(gun, after)| after.is_empty() && sq.weapon.weapon_stem == gun)
            })
        })
    }

    /// Start every part of ability `spec`. `false` when it is not in [`EFFECTS`].
    pub(crate) fn m72_run_ability(
        &mut self,
        squad_id: SquadId,
        spec: &RetailAbilitySpec,
        aim: (f32, f32),
        target_squad: Option<SquadId>,
    ) -> bool {
        let Some(parts) = ability_parts(&spec.stem) else {
            return false;
        };
        let Some((x, z, team, vet)) = self
            .squads
            .get(&squad_id)
            .map(|s| (s.x, s.z, s.team, s.vet_level))
        else {
            return true;
        };
        // A ground click means the closest squad of the side the part works on.
        let wants_friend = !parts.iter().any(|p| {
            p.reach == Reach::Target
                && (spec.target_mode.aims_at_enemy()
                    || p.mods
                        .iter()
                        .any(|(n, add, v)| *n == ACC && !*add && *v < 1.0))
        });
        let target = target_squad
            .filter(|t| {
                self.squads
                    .get(t)
                    .is_some_and(|s| s.models > 0 && (s.team == team) == wants_friend)
            })
            .or_else(|| {
                self.squads
                    .values()
                    .filter(|s| s.models > 0 && (s.team == team) == wants_friend)
                    .filter(|s| !wants_friend || s.id != squad_id)
                    .map(|s| (dist_sq(s.x, s.z, aim.0, aim.1), s.id))
                    .filter(|(d, _)| *d <= 100.0)
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, id)| id)
            });
        for (i, p) in parts.iter().enumerate() {
            if vet < p.vet {
                continue;
            }
            let reached: Vec<SquadId> = match p.reach {
                Reach::Own => vec![squad_id],
                // A medkit or an order with nobody at the click is the squad's own.
                Reach::Target => target
                    .or(wants_friend.then_some(squad_id))
                    .into_iter()
                    .collect(),
                Reach::Infantry(r) | Reach::Vehicles(r) => {
                    let vehicles = matches!(p.reach, Reach::Vehicles(_));
                    self.squads
                        .values()
                        .filter(|s| {
                            s.team == team && s.models > 0 && s.role.is_vehicle() == vehicles
                        })
                        .filter(|s| dist_sq(s.x, s.z, x, z) <= r * r)
                        .map(|s| s.id)
                        .collect()
                }
            };
            for id in reached {
                // A marked unit is seen for as long as the mark lasts.
                let marked = (!wants_friend
                    && p.reach == Reach::Target
                    && spec.archetype == AbilityArchetype::SpottingMarkTarget)
                    .then(|| self.squads.get(&id).map(|t| (t.x, t.z)))
                    .flatten();
                if let Some((tx, tz)) = marked {
                    self.m23.marked.insert(id, p.secs);
                    self.recon_reveals.push(crate::ReconReveal {
                        team,
                        x: tx,
                        z: tz,
                        radius: 12.0,
                        remaining_secs: p.secs,
                    });
                }
                self.m72_start_part(id, &part_key(&spec.stem, i), p);
            }
        }
        true
    }

    /// Start `parts` of ability `stem` on one squad.
    pub(crate) fn m72_start_parts(&mut self, squad_id: SquadId, stem: &str, parts: &[Part]) {
        for (i, p) in parts.iter().enumerate() {
            self.m72_start_part(squad_id, &part_key(stem, i), p);
        }
    }

    pub(crate) fn m72_start_part(&mut self, squad_id: SquadId, key: &str, p: &Part) {
        self.end_kit_buff(squad_id, key);
        if !self.squads.contains_key(&squad_id) {
            return;
        }
        if let Some((gun, _)) = p.gun {
            self.m72_mount_gun(squad_id, gun);
        }
        let profile = KitBuffProfile {
            immobile: p.hold || p.pinned,
            ..KitBuffProfile::NEUTRAL
        };
        if profile.immobile
            && let Some(sq) = self.squads.get_mut(&squad_id)
        {
            sq.waypoints.clear();
            sq.target_pos = None;
            sq.cur_speed = 0.0;
        }
        self.m23
            .squads
            .entry(squad_id)
            .or_default()
            .active_buffs
            .insert(
                key.to_string(),
                ActiveKitBuff {
                    remaining_secs: (p.secs > 0.0).then_some(p.secs + p.delay),
                    profile,
                    delay_secs: p.delay,
                },
            );
        if p.delay <= 0.0 {
            self.m72_part_body(squad_id, p, true);
        }
        self.m72_refresh_mods(squad_id);
    }

    /// Switch the modifiers a part keeps on the squad's own fields.
    fn m72_part_body(&mut self, squad_id: SquadId, p: &Part, on: bool) {
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            for m in part_modifiers(p) {
                crate::abilities::upgrade_effects::apply_body(&m, sq, on);
            }
        }
    }

    /// The buff under `key` ended: undo its part and, for part 0 of a toggle, its others.
    pub(crate) fn m72_part_ended(&mut self, squad_id: SquadId, key: &str, buff: &ActiveKitBuff) {
        let Some(p) = part_of_key(key) else {
            return;
        };
        if buff.delay_secs <= 0.0 {
            self.m72_part_body(squad_id, p, false);
        }
        if let Some((_, after)) = p.gun
            && !after.is_empty()
        {
            self.m72_mount_gun(squad_id, after);
        }
        self.m72_refresh_mods(squad_id);
        if key == crate::abilities::ability_orders::STURMTIGER_RELOAD
            && let Some(s) = self.m23.squads.get_mut(&squad_id)
        {
            s.installed_kit_upgrades
                .remove(crate::abilities::ability_orders::STURMTIGER_EMPTY);
        }
        if !key.contains('#') {
            let rest: Vec<String> = self
                .m23
                .squads
                .get(&squad_id)
                .map(|s| {
                    s.active_buffs
                        .iter()
                        .filter(|(k, b)| {
                            b.remaining_secs.is_none()
                                && k.rsplit_once('#').is_some_and(|(s, _)| s == key)
                        })
                        .map(|(k, _)| k.clone())
                        .collect()
                })
                .unwrap_or_default();
            for k in rest {
                self.end_kit_buff(squad_id, &k);
            }
        }
    }

    /// Per tick: parts whose delay ran out start, and running medkits heal.
    pub(crate) fn step_m72_abilities(&mut self) {
        let mut started: Vec<(SquadId, String)> = Vec::new();
        let mut healing: Vec<(SquadId, f32)> = Vec::new();
        for (id, state) in &mut self.m23.squads {
            for (key, buff) in &mut state.active_buffs {
                let Some(p) = part_of_key(key) else {
                    continue;
                };
                if buff.delay_secs > 0.0 {
                    buff.delay_secs = (buff.delay_secs - SIM_DT).max(0.0);
                    if buff.delay_secs <= 0.0 {
                        started.push((*id, key.clone()));
                    }
                } else if let Some((_, _, hp)) =
                    p.mods.iter().find(|(n, add, _)| *n == REGEN && *add)
                {
                    healing.push((*id, *hp));
                }
            }
        }
        for (id, key) in started {
            if let Some(p) = part_of_key(&key) {
                self.m72_part_body(id, p, true);
                self.m72_refresh_mods(id);
            }
        }
        // Medkits stop while the squad fights (`in_combat_since` 3).
        let calm = (3 * SIM_TICK_HZ) as u64;
        let tick = self.tick;
        for (id, hp) in healing {
            if let Some(sq) = self.squads.get_mut(&id).filter(|s| s.models > 0)
                && (sq.role.is_vehicle()
                    || sq
                        .last_combat_tick
                        .is_none_or(|t| tick.saturating_sub(t) >= calm))
            {
                let full = sq.hp_per_model;
                for h in &mut sq.model_hps {
                    *h = (*h + hp * crate::abilities::ability_orders::REGEN_PER_SEC * SIM_DT)
                        .min(full)
                        .max(*h);
                }
                sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(0.0);
            }
        }
    }

    /// Milestone 72 (BUG-374): the skill shots. Every round flies to the end of its range in
    /// the direction clicked and strikes each enemy on the line, hull or soldier.
    fn m72_line_shot(
        &mut self,
        squad_id: SquadId,
        s: &AccessoryShot,
        w: &WeaponStats,
        aim: (f32, f32),
    ) {
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        let (x, z, team) = (sq.x, sq.z, sq.team);
        let source = DamageSource::from_squad(sq);
        let yaw = (aim.0 - x).patan2(aim.1 - z);
        for _ in 0..s.line {
            let spread = (self.next_rand_f32() * 2.0 - 1.0) * w.scatter_angle_deg.to_radians();
            let (dx, dz) = ((yaw + spread).psin(), (yaw + spread).pcos());
            // The Pershing's HVAP goes through everything (`piercing` and
            // `ignore_shot_blocking`); the Firefly's rockets, `piercing` alone, go through the
            // map's houses and burst on a player's building, as their retail text says.
            let far = (x + dx * w.range_far, z + dz * w.range_far);
            let (through_all, through_houses) =
                w.handling.map_or((false, false), |h| (h.piercing && h.ignore_shot_blocking, h.piercing));
            let open = crate::behavioral_parity::AimedAt::Open;
            let wall = if through_all {
                None
            } else {
                self.wall_on_line((x, z), None, far, open, !through_houses)
            };
            let reach = wall.map_or(w.range_far, |p| dist_sq(p.0, p.1, x, z).sqrt());
            // Distance down the line of every enemy whose hull or ranks it crosses.
            let mut struck: Vec<(f32, SquadId)> = self
                .squads
                .values()
                .filter(|t| {
                    t.models > 0
                        && t.team != team
                        && t.boarded_in.is_none()
                        && t.garrisoned_in.is_none()
                })
                .filter_map(|t| {
                    let (rx, rz) = (t.x - x, t.z - z);
                    let (along, off) = (rx * dx + rz * dz, (rx * dz - rz * dx).abs());
                    let half = if t.role.is_vehicle() {
                        LINE_HULL_M
                    } else {
                        LINE_RANKS_M
                    };
                    (along > 0.0 && along <= reach && off <= half).then_some((along, t.id))
                })
                .collect();
            struck.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let end = wall.unwrap_or(far);
            let mut penetrated = false;
            let mut dead = Vec::new();
            for &(d, id) in &struck {
                let roll = self.next_rand_f32();
                let Some(t) = self.squads.get_mut(&id) else {
                    continue;
                };
                let at = (t.x, t.z);
                let vehicle = t.role.is_vehicle();
                let armor = if crate::is_rear_armor_hit(x, z, t.x, t.z, t.facing_yaw) {
                    t.armor_rear
                } else {
                    t.armor_front
                };
                if vehicle
                    && !crate::shot_penetrates(
                        roll,
                        crate::penetration_ratio(w.interp_penetration(d), armor),
                    )
                {
                    self.push_ticker(at.0, at.1, "DEFLECTED", TickerKind::Bounce);
                    continue;
                }
                penetrated = true;
                if vehicle {
                    t.optics_damaged |= s.blind;
                    t.crew_shocked_ticks = t
                        .crew_shocked_ticks
                        .max((s.stun_secs / SIM_DT).round() as u32);
                }
                let damage = w.damage * if vehicle { 1.0 } else { w.infantry_dmg_mult };
                if self.hurt_and_record(id, damage, &source) {
                    dead.push(id);
                }
                // Men beside the hull it goes through catch the blast.
                if vehicle {
                    self.m72_burst(squad_id, w, at, Some(id), &source);
                }
            }
            self.cleanup_dead_squads(dead);
            if struck.is_empty() {
                self.m72_burst(squad_id, w, end, None, &source);
            }
            self.last_shots.push(ShotEvent {
                shooter_id: Some(squad_id),
                hardpoint: self.hardpoint_of(squad_id, &w.weapon_stem),
                from: (x, z),
                to: end,
                team,
                is_cannon: true,
                hit: !struck.is_empty(),
                penetrated,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: crate::combat::weapon_stem::WeaponStem::new(&w.weapon_stem),
            });
        }
    }

    /// Fire ability `s`'s single special round at the target squad, or at the point.
    pub(crate) fn m72_accessory_shot(
        &mut self,
        squad_id: SquadId,
        s: &AccessoryShot,
        aim: (f32, f32),
        target_squad: Option<SquadId>,
    ) {
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        let Some(w) = self.m72_weapon_for(sq, s.weapon) else {
            return;
        };
        let (x, z, team) = (sq.x, sq.z, sq.team);
        let source = DamageSource::from_squad(sq);
        let reload = sq.weapon.reload_secs.max(sq.weapon.cooldown_secs);
        let foe = |t: &&Squad| t.models > 0 && t.team != team;
        // A click on the ground takes the closest enemy within 5 m of it.
        let target = target_squad
            .and_then(|t| self.squads.get(&t))
            .filter(foe)
            .or_else(|| {
                self.squads
                    .values()
                    .filter(foe)
                    .filter(|t| dist_sq(t.x, t.z, aim.0, aim.1) <= 25.0)
                    .min_by(|a, b| {
                        dist_sq(a.x, a.z, aim.0, aim.1)
                            .total_cmp(&dist_sq(b.x, b.z, aim.0, aim.1))
                            .then(a.id.cmp(&b.id))
                    })
            })
            .map(|t| {
                (
                    t.id,
                    t.x,
                    t.z,
                    t.role.is_vehicle(),
                    t.facing_yaw,
                    t.armor_front,
                    t.armor_rear,
                    t.hp_per_model,
                )
            });
        let to = target.filter(|_| s.line == 0).map_or(aim, |t| (t.1, t.2));
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            let yaw = (to.0 - x).patan2(to.1 - z);
            crate::vehicles::vehicle_facing::face_or_turn(sq, yaw);
            // A barrel in a casemate swings no farther than its mount lets it.
            let half = crate::vehicles::vehicle_facing::vehicle_casemate_half_arc_rad(sq)
                .unwrap_or(std::f32::consts::PI);
            let rel = crate::wrap_angle(yaw - sq.facing_yaw).clamp(-half, half);
            sq.turret_yaw = crate::wrap_angle(sq.facing_yaw + rel);
            // The round fired was the one in the breech: `force_reload_action`.
            sq.shot_cooldown = sq.shot_cooldown.max(reload);
            sq.firing_reveal_ticks = crate::FIRING_REVEAL_TICKS;
            sq.last_combat_tick = Some(self.tick);
        }
        if s.line > 0 {
            self.m72_line_shot(squad_id, s, &w, aim);
            return;
        }
        // A special shell bursts on the house in its way like any other.
        if !s.snipe
            && let Some(mut gun) = self.squads.get(&squad_id).cloned()
        {
            gun.weapon = w.clone();
            gun.weapon.is_cannon = true;
            let what = target
                .and_then(|t| self.squads.get(&t.0))
                .map_or(crate::behavioral_parity::AimedAt::Open, |t| {
                    crate::behavioral_parity::AimedAt::squad(t)
                });
            if let Some(wall) = self.house_wall_on_line(&gun, to, what) {
                self.burst_on_wall(&gun, wall);
                return;
            }
        }
        let mut penetrated = true;
        if let Some((id, tx, tz, vehicle, yaw, front, rear, hp)) = target {
            let d = dist_sq(x, z, tx, tz).sqrt();
            if vehicle {
                let armor = if crate::is_rear_armor_hit(x, z, tx, tz, yaw) {
                    rear
                } else {
                    front
                };
                // The Stuart's engine shot authors penetration 0 and an unconditional debuff.
                let ratio = if w.pen_near <= 0.0 {
                    1.0
                } else {
                    crate::penetration_ratio(w.interp_penetration(d), armor)
                };
                penetrated = crate::shot_penetrates(self.next_rand_f32(), ratio);
            }
            self.last_shots.push(ShotEvent {
                shooter_id: Some(squad_id),
                hardpoint: self.hardpoint_of(squad_id, &w.weapon_stem),
                from: (x, z),
                to,
                team,
                is_cannon: !s.snipe,
                hit: true,
                penetrated,
                is_sniper: s.snipe,
                sniper_kill: s.snipe && !vehicle,
                weapon_stem: crate::combat::weapon_stem::WeaponStem::new(&w.weapon_stem),
            });
            if penetrated {
                let damage = if s.snipe && !vehicle {
                    hp.max(w.damage)
                } else {
                    w.damage
                };
                if vehicle && let Some(t) = self.squads.get_mut(&id) {
                    if s.engine {
                        t.engine_damaged = true;
                        t.engine_damaged_ticks =
                            t.engine_damaged_ticks.max(crate::ENGINE_SNARE_TICKS);
                    }
                    t.optics_damaged |= s.blind;
                    t.crew_shocked_ticks = t
                        .crew_shocked_ticks
                        .max((s.stun_secs / SIM_DT).round() as u32);
                }
                let dead = self.hurt_and_record(id, damage, &source);
                if dead {
                    self.cleanup_dead_squads(vec![id]);
                }
            } else {
                self.push_ticker(tx, tz, "DEFLECTED", TickerKind::Bounce);
            }
        }
        // High explosive and canister spread around the point; the target took its hit.
        if w.aoe_radius > 2.0 {
            let spared = if penetrated {
                target.map(|t| t.0)
            } else {
                None
            };
            self.m72_burst(squad_id, &w, to, spared, &source);
        }
    }

    /// Splash of one shell of `w` on everyone near `at` except `spared` and the firer's side.
    fn m72_burst(
        &mut self,
        firer: SquadId,
        w: &WeaponStats,
        at: (f32, f32),
        spared: Option<SquadId>,
        source: &DamageSource,
    ) {
        let Some(team) = self.squads.get(&firer).map(|s| s.team) else {
            return;
        };
        let r = w.aoe_radius;
        let hit: Vec<(SquadId, f32)> = self
            .squads
            .values()
            .filter(|t| t.models > 0 && t.team != team && Some(t.id) != spared)
            .map(|t| {
                (
                    t.id,
                    dist_sq(t.x, t.z, at.0, at.1).sqrt(),
                    t.armor_front,
                    t.models,
                )
            })
            .filter(|(_, d, ..)| *d <= r)
            .map(|(id, d, armor, models)| {
                let k = if armor > 10.0 {
                    crate::penetration_ratio(w.pen_near, armor).min(1.0)
                } else {
                    1.0
                };
                // Each soldier inside the burst takes it, as the sim's other shells do.
                (
                    id,
                    w.damage * w.aoe.falloff(d, r) * k * models.clamp(1, 3) as f32,
                )
            })
            .collect();
        let mut dead = Vec::new();
        for (id, dmg) in hit {
            if self.hurt_and_record(id, dmg, source) {
                dead.push(id);
            }
        }
        self.cleanup_dead_squads(dead);
        self.damage_world_buildings_near(at.0, at.1, w.damage, Some(source));
        let boom = crate::ExplosionEvent {
            x: at.0,
            z: at.1,
            radius: r,
            remaining_secs: 0.5,
        };
        self.explosions.push(boom);
        self.last_explosions.push(boom);
    }
}
