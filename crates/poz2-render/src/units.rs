use std::collections::HashMap;
use std::sync::Arc;

use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use poz2_art::{BlueprintArtIndex, MeshPartKind, RgmBone, RgmModel, RgmSubmesh, RgtTexture};
use poz2_sim::{AttendantKind, BuildingKind, Faction, FieldDefenseKind, SquadRole, TeamId};
use poz2_vfs::Vfs;

use crate::texture_pack::{Finish, Sheet};
use crate::texture_upload::{TextureStore, make_each};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnitArtKind {
    SovietInfantry,
    SovietEngineer,
    SovietPenal,
    SovietSniper,
    /// Guards Rifle Infantry. Retail body is `elite_rifleman_cape`, not the conscript.
    SovietGuards,
    /// Penal Battalion whose squad name includes a PTRS. Same penal body, PTRS in hand.
    SovietPtrsPenal,
    /// Squad whose name carries a DP-28. Conscript body, DP-28 in the rifle hand.
    SovietDp28Squad,
    SovietScoutCar,
    SovietHalftrack,
    SovietSu76,
    SovietSu85,
    SovietKatyusha,
    SovietTank,
    /// T-70M light tank. Retail mesh is `t70m_light_tank`, not the T-34/76.
    SovietT70,
    SovietTank85,
    SovietHeavyTank,
    SovietHmgGun,
    SovietAtGun,
    SovietMortar,
    SovietMortar82,
    SovietHq,
    SovietBuilding1,
    SovietBuilding2,
    SovietMotorPool,
    SovietTankDepot,
    SovietBunker,
    GermanInfantry,
    GermanPioneer,
    GermanPanzergrenadier,
    GermanSniper,
    GermanScoutCar,
    GermanHalftrack,
    GermanStug,
    GermanPanther,
    GermanPanzerwerfer,
    GermanMortar,
    GermanTank,
    GermanHeavyTank,
    GermanHmgGun,
    GermanAtGun,
    GermanHq,
    GermanBuilding1,
    GermanBuilding2,
    GermanMotorPool,
    GermanTankDepot,
    GermanBunker,
    UsfInfantry,
    UsfRearEchelon,
    UsfTank,
    UsfHeavyTank,
    UsfHmgGun,
    UsfAtGun,
    /// USF HQ (`rifle_command_mp`): `aef_base_building_1`, the sandbag ring with the command tent.
    UsfBuilding1,
    UsfBuilding2,
    UsfBuilding3,
    UsfTankDepot,
    OkwInfantry,
    OkwSturmpioneer,
    OkwTank,
    OkwHeavyTank,
    OkwHmgGun,
    OkwAtGun,
    OkwHq,
    OkwBuilding1,
    OkwBuilding2,
    OkwTankDepot,
    BritishInfantry,
    BritishEngineer,
    BritishTank,
    BritishHeavyTank,
    BritishHmgGun,
    BritishAtGun,
    BritishHq,
    /// Platoon Command Post (`base_01`).
    BritishBuilding1,
    /// Company Command Post (`base_02`).
    BritishBuilding2,
    /// Same Company Command Post mesh as `BritishBuilding2`.
    /// The forward assembly (`base_fwd_hq`) is a commander building, not this tech post.
    BritishTankDepot,
    /// QF 40mm Bofors. The retail pit shell is `pit_small`; this is the gun the emplacement fires.
    BritishBofors,
    /// QF 17-pounder. The retail pit shell is `pit_large`; this is the anti-tank gun.
    BritishSeventeenPounder,
    /// Slit trench dug by Infantry Sections and Royal Engineers (`mp_trench_02`).
    BritishSlitTrench,
    SovietRifle,
    /// PTRS-41 anti-tank rifle, bound to the soldier `rifle_bone`.
    SovietPtrs,
    /// DP-28 light machine gun, bound to the soldier `rifle_bone`.
    SovietDp28,
    /// SVT-40. Penal Battalion's default rifle (not the conscript Mosin).
    SovietSvt,
    /// PPSh-41. Shock Troops.
    SovietPpsh,
    /// Scoped Mosin-Nagant. The scope stays on the mesh.
    SovietMosinSniper,
    /// ROKS-3. Combat Engineer flamethrower package.
    SovietFlamethrower,
    GermanRifle,
    /// MP40. Pioneer squads. The retail grip bone is `submachinegun_bone`.
    GermanMp40,
    /// LMG 42. Grenadier weapon package.
    GermanMg42,
    /// StG 44 (`smg_mp44`). Panzergrenadiers.
    GermanStg44,
    /// RPzB 54. Panzergrenadier anti-tank package.
    GermanPanzerschreck,
    /// Retail Ostheer sniper rifle. The archive has no scoped Kar98k `.rgm`;
    /// `sniper_soldier_mp` binds `g43_sniper_sniper_mp`.
    GermanSniperRifle,
    GermanFlamethrower,
    UsfRifle,
    /// M1 Carbine. Rear Echelon and Pathfinders.
    UsfCarbine,
    /// M1918A2 BAR. Riflemen package.
    UsfBar,
    /// M9 Bazooka. Riflemen and Rear Echelon package.
    UsfBazooka,
    /// M1 Thompson. Paratroopers and Rangers.
    UsfThompson,
    /// M1919A6. Paratrooper light machine gun.
    UsfM1919,
    /// M2 flamethrower. Rear Echelon package.
    UsfFlamethrower,
    OkwRifle,
    /// StG 44 (`smg_mp44_default`). Volksgrenadier package and Sturmpioneers.
    OkwStg44,
    /// MG 34. Obersoldaten light machine gun.
    OkwMg34,
    /// FG 42. Fallschirmjäger.
    OkwFg42,
    OkwPanzerschreck,
    OkwFlamethrower,
    BritishRifle,
    /// Same Lee-Enfield file as `BritishRifle`, with the scope submeshes kept.
    BritishSniperRifle,
    /// Sten Mk II. Royal Engineers and Commandos.
    BritishSten,
    /// Bren. Infantry Section package.
    BritishBren,
    /// PIAT. Infantry Section package.
    BritishPiat,
    /// Vickers K gas-operated LMG (`lmg_vickers`), a slot weapon some British squads pick up.
    BritishVickersK,
    /// CoH2 ships no Lifebuoy `.rgm`. Royal Engineer flamethrower uses the German pack.
    BritishFlamethrower,
    /// Shared retail mine detector, carried in the rifle hand.
    MineDetector,
    /// Shock Troops body (`shock_troop`).
    SovietShock,
    SovietEngineerFlame,
    SovietEngineerSweep,
    /// Guards cape with the DP-28 package instead of the starting PTRS.
    SovietGuardsDp28,
    GermanGrenadierLmg,
    GermanPioneerFlame,
    GermanPioneerSweep,
    GermanPanzerSchreck,
    UsfRifleBar,
    UsfRifleBazooka,
    UsfRearBazooka,
    UsfRearFlame,
    UsfRearSweep,
    UsfParatrooper,
    UsfParatrooperLmg,
    UsfRanger,
    UsfPathfinder,
    OkwVolksStg,
    OkwSturmSchreck,
    OkwSturmFlame,
    OkwSturmSweep,
    /// Obersoldaten wear the honour-guard mesh.
    OkwOber,
    OkwOberMg34,
    OkwFallschirm,
    BritishSectionBren,
    BritishSectionPiat,
    BritishEngineerFlame,
    BritishEngineerSweep,
    BritishCommando,
    BritishSniper,
    CapturePointBase,
    SandbagWall,
    /// Soviet `sand_bag_soviet_mp`: one long earth-filled bag (`sandbag_dirtwall_long_01`).
    SovietSandbagWall,
    BarbedWire,
    LandMine,
    TankTrap,
    FightingPosition,
    MortarPit,
    Pak43Emplacement,
    /// USF base-defense .50 cal emplacement (`aef_mg_nest_aef_base` -> `aef_mg_nest`).
    UsfMgNest,
    /// British starting-position MG pit (`british_bunker_starting_position_mp` -> `pit_mg`).
    BritishMgPit,
    /// Milestone 85: the machine guns of the nests and bunkers, each with the man who fires it
    /// ([`crate::gunners`]).
    UsfNestGunner,
    UsfPositionGunner,
    BritishPitGunner,
    GermanBunkerGunner,
    /// Flakpanzer IV Ostwind (`ostwind_squad_mp`).
    GermanOstwind,
    /// Sturmpanzer IV Brummbär (`brummbar_squad_mp`).
    GermanBrummbar,
    /// MG42 crew body (`german/soldiers/hmg`).
    GermanHmgCrew,
    /// GrW 34 crew body (`german/soldiers/mortar`).
    GermanMortarCrew,
    /// Pak 40 crew body (`german/soldiers/at_gun`).
    GermanAtCrew,
    /// Kübelwagen (`kubelwagen_squad_mp`).
    OkwKubelwagen,
    /// Panzer II Luchs.
    OkwLuchs,
    /// SdKfz 234 Puma.
    OkwPuma,
    /// SdKfz 251 Stuka zu Fuß (Wurfrahmen 40).
    OkwWalkingStuka,
    /// Jagdpanzer IV/70 (V).
    OkwJagdpanzer,
    /// SdKfz 251/17 Flak half-track.
    OkwFlakHalftrack,
    /// SdKfz 251/20 "Uhu" infrared searchlight half-track.
    OkwIrHalftrack,
    /// 7.5cm le.IG 18 infantry support gun.
    OkwLeIg18,
    /// Dodge WC54 ambulance (`dodge_wc51_ambulance_squad_mp`).
    UsfWc54Ambulance,
    /// M20 utility car.
    UsfM20,
    /// M5A1 Stuart light tank.
    UsfStuart,
    /// M15A1 AA half-track.
    UsfM15a1,
    /// M8A1 howitzer motor carriage.
    UsfM8a1,
    /// M36 Jackson tank destroyer.
    UsfM36,
    /// M1 75mm pack howitzer.
    UsfPackHowitzer,
    /// M1 81mm mortar tube.
    UsfMortar81,
    /// Lieutenant officer body.
    UsfLieutenant,
    /// Soviet Commissar officer body (BUG-176): `commissar_mp` and `commissar_officer_mp`
    /// both animate `armies\soviet\soldiers\cossack_officer\cossack_officer`.
    SovietCommissar,
    /// Captain officer body.
    UsfCaptain,
    /// Major officer body.
    UsfMajor,
    /// M2HB crew body (`aef/soldiers/mg_crew`).
    UsfMgCrew,
    /// 81mm mortar crew body (`aef/soldiers/mortar_crew`).
    UsfMortarCrew,
    /// Soviet HQ Field Infirmary medic (`soviet/soldiers/medic`). Unarmed.
    SovietMedic,
    /// Ostheer Medical Bunker medic (`german/soldiers/medic`). Unarmed. OKW has no medic
    /// body of its own in the archive (`west_german/soldiers` ships none), so it shares this one.
    GermanMedic,
    /// USF medic (`aef/soldiers/medic`). Unarmed.
    UsfMedic,
    /// British medic (`british/soldiers/medic`). Unarmed.
    BritishMedic,
    /// Douglas C-47 Skytrain (`aef/vehicles/c47_douglas`): the US Airborne paradrop plane.
    UsfC47Plane,
    /// US cargo parachute canopy (`aef/props/parachute`).
    UsfParachute,
    /// M85: what supplies are dropped in (`supply_drop_munitions`, `_fuel`, `_medical`), and the
    /// closed crate everything else comes in (`univ_paradrop_crate`): `air_drops::CRATES`.
    SupplyMunitions,
    SupplyFuel,
    SupplyMedical,
    ParadropCrate,
    /// OKW base 2 cm flak emplacement (`flak_emplacement_base` ->
    /// `west_german/structures/flak_gun_emplacement`).
    OkwBaseFlak,
    /// Pathfinder camouflaged radio beacon (`airborne_beacon_mp` ->
    /// `aef/props/usf_pathfinder_beacon`).
    UsfRadioBeacon,
    /// US vehicle crew body (`vehicle_crew_squad_mp` -> `aef/soldiers/vehicle_crew`).
    UsfVehicleCrew,
    /// One curved 7.8 m segment of the USF base's circular sandbag fortification
    /// (`aef/structures/aef_sandbagwall`, the `aef_sandbagwall` ebps animator).
    UsfBaseSandbagWall,
    /// OKW HQ sandbag parapet, long run (`west_german/structures/sandbag_fence`).
    OkwHqSandbagFence,
    /// OKW HQ sandbag corner (`west_german_command_post_sandbag_01`).
    OkwHqSandbag01,
    /// OKW HQ sandbag straight (`west_german_command_post_sandbag_02`).
    OkwHqSandbag02,
    /// Jaeger Command Squad (`jaeger_officer_squad_mp`: five `jaeger_officer_mp`). Its own
    /// retail body, never the Panzergrenadier: animator `german/soldiers/sniper/jeagar`
    /// (the `sniper` mesh) under the `jeagar_summer` skin pack, carrying the G43.
    GermanJaegerCommand,
    /// Fuel cache (`observation_post_fuel_mp`, `fuel_post_german_mp`,
    /// `observation_post_fuel_aef_mp`, `observation_post_fuel_british_mp`): every
    /// faction animates the shared `common/structures/fuel_dump`.
    FuelCache,
    /// Munitions cache (`observation_post_munition*_mp`, `munition_post_german_mp`):
    /// the shared `common/structures/munitions_dump`.
    MunitionsCache,
    /// Teller mine field (`teller_mine_mp`, `german_mine_mp`): `german/weapons/tellermine_batch`.
    TellerMine,
    /// S-mine field (`mine_field_mp`, `mine_field_westgerman_mp`): `german/weapons/s_mine_batch`.
    SMineField,
    /// Minefield warning sign post (`mine_field_border_mp`): `german/structures/mine_field_sign`.
    MineFieldSign,
    /// USF weapon rack (`aef_weapon_rack_*_mp`, every rack variant): `aef/structures/aef_weapon_rack`.
    UsfWeaponRack,
    /// British Bren rack (`brit_weapon_rack_bren_lmg_mp`): `british/structures/base_pickup_01`.
    BritishWeaponRackBren,
    /// British PIAT rack (`brit_weapon_rack_piat_launcher_mp`): `british/structures/base_pickup_02`.
    BritishWeaponRackPiat,
    /// British base 25-pounder howitzer (`brit_25_pounder_howitzer_mp`): `british/weapons/25_pounder`.
    British25Pounder,
    /// Ju 87 Stuka that flies the Wehrmacht / OKW smoke bombing run
    /// (`stuka_smoke_bomb`, `stuka_smoke_bomb_okw`): `german/vehicles/stuka_aircraft`.
    GermanStukaPlane,
    // Milestone 55 (BUG-096): every strike plane on its own retail airframe.
    /// Il-2M Sturmovik (`il-2_sturmovik_*` strikes): `soviet/vehicles/il2m_sturmovik_aircraft`.
    SovietIl2Plane,
    /// P-47 Thunderbolt (`p47_*` strikes): `aef/vehicles/p47_thunderbolt`.
    UsfP47Plane,
    /// Hawker Typhoon (`*_hawker_typhoon_*` strikes): `british/vehicles/hawker_typhoon`.
    BritishTyphoonPlane,
    /// Ju 52 (`tactical_bomber_heinkel_mp` animates `ju_52_cargo_aircraft`; the archive
    /// ships no He 111 or Li-2 model): `german/vehicles/ju_52_cargo_aircraft`.
    GermanJu52Plane,
    /// Spinning-propeller disc the retail planes hang on their nose
    /// (`fx/fx_mesh/fx_props/p47_propeller_00`).
    AircraftPropeller,
    /// Stuka underwing rocket (`german/projectiles/stuka_rocket`).
    StukaRocketProjectile,
    /// P-47 and Typhoon rocket (`aef/projectiles/aef_p47_rocket`; retail
    /// `hawker_typhoon_rocket_*_mp` ebps animate it too).
    P47RocketProjectile,
    /// Stuka / Ju 52 dropped bomb (`german/projectiles/aircraft_bomb`).
    AircraftBombProjectile,
    /// Il-2 PTAB anti-tank bomblet container (`soviet/projectiles/il2_anti_tank_bomb`).
    Il2AntiTankBombProjectile,
    // Milestone 25: every call-in and T4 hull on its own retail `ebps` animator.
    /// KV-1 (`kv-1_commander_mp`) and KV-8 (`kv-8_mp`): both retail ebps animate
    /// `soviet/vehicles/kv1_heavy_tank`. Never the T-34/76.
    SovietKv1,
    /// KV-2 (`kv-2_mp`): `soviet/vehicles/kv2_heavy_tank`.
    SovietKv2,
    /// ISU-152 (`isu-152_mp` -> `isu_152_spg_mp`): `soviet/vehicles/isu152`.
    SovietIsu152,
    /// 203mm B-4 howitzer (`m1931_203mm_b-4_howitzer_artillery*_mp`): `soviet/weapons/artillery_203mm_b4`.
    SovietB4,
    /// 152mm ML-20 gun-howitzer (`m1937_152mm_ml_20_artillery_mp`): `soviet/weapons/artillery_152mm_ml20`.
    SovietMl20,
    /// DShK 38 (`dshk_38_hmg_squad_mp` -> `dhsk_38_machine_gun_mp`): `soviet/weapons/hmg_dshk38`.
    SovietDshk,
    /// M-42 45mm AT gun (`m1937_53-k_45mm_at_gun_squad_mp`): `soviet/weapons/antitank_45mm_m1942`.
    SovietM42,
    /// Elefant (`elefant_tank_destroyer_squad_mp`): `german/vehicles/elefant`.
    GermanElefant,
    /// SdKfz 250 (`mechanized_250_halftrack_mp`, `mortar_250_halftrack_squad_mp`): `german/vehicles/sdkfz_250`.
    GermanSdkfz250,
    /// Opel Blitz (`opel_blitz_squad_mp`): `german/vehicles/opel_blitz`.
    GermanOpelBlitz,
    /// leFH 18 (`howitzer_105mm_le_fh18_artillery_mp`, OKW's too): `german/weapons/artillery_105mm_lefh18`.
    GermanLefh18,
    /// Pak 43 (`pak43_88mm_at_gun_squad_mp`): `german/weapons/antitank_88mm_pak43`.
    GermanPak43,
    /// Goliath (`goliath_mp`): `german/vehicles/goliath`.
    OkwGoliath,
    /// Flammpanzer 38 Hetzer (`hetzer_squad_mp`): `west_german/vehicles/hetzer`.
    OkwHetzer,
    /// Sturmtiger (`sturmtiger_squad_mp`): `west_german/vehicles/sturmtiger`.
    OkwSturmtiger,
    /// Jagdtiger (`jagdtiger_td_squad_mp`): `west_german/vehicles/jagdtiger`.
    OkwJagdtiger,
    /// sWS supply half-track (`sws_halftrack_squad_mp`): `west_german/vehicles/sws_halftrack`.
    OkwSwsHalftrack,
    /// M4 Sherman Calliope (`t34_calliope_squad_mp`): `aef/vehicles/m4a1_sherman_calliope`.
    UsfCalliope,
    /// M7B1 Priest (`m7b1_priest_squad_mp`): `aef/vehicles/m7b1_priest`.
    UsfPriest,
    /// M10 Wolverine (`m10_tank_destroyer_squad_mp`) and the British M10 Achilles
    /// (`m10_tank_destroyer_squad_british_mp`): both `aef/vehicles/m10_tank_destroyer`.
    UsfM10,
    /// M21 mortar half-track (`m21_mortar_halftrack_squad_mp`): `aef/vehicles/m21_mortar_halftrack`.
    UsfM21,
    /// M8 Greyhound (`m8_greyhound_squad_mp`): `aef/vehicles/m8_greyhound`.
    UsfGreyhound,
    /// M4A3E8 Easy Eight (`m4a3e8_sherman_easy_8_squad_mp`): `aef/vehicles/m4a3e8_sherman_easy_8`.
    UsfEasy8,
    /// M4A3 76mm Sherman (`m4a3_76mm_sherman_squad_commander_mp`) and the Soviet M4C
    /// (`soviet_76mm_sherman_mp` -> `sherman_soviet`): both `aef/vehicles/m4a3_sherman_76mm`.
    UsfSherman76,
    /// M3 half-track (`m3_halftrack_*_mp`, the British resupply one too): `aef/vehicles/m3_halftrack`.
    UsfM3Halftrack,
    /// Dodge WC51 truck (`dodge_wc51_squad_mp`, `dodge_wc51_50cal_squad_mp`): `aef/vehicles/dodge_wc51`.
    UsfWc51,
    /// A34 Comet (`comet_tank_squad_mp`): `british/vehicles/comet`.
    BritishComet,
    /// Centaur AA (`centaur_aa_mk2_squad_mp`): `british/vehicles/centaur_aa`.
    BritishCentaur,
    /// Sherman Firefly (`sherman_firefly_squad_mp`): `british/vehicles/sherman_firefly`.
    BritishFirefly,
    /// Sexton SPG (`sexton_spg_squad_mp`): `british/vehicles/sexton`.
    BritishSexton,
    /// Valentine command tank (`valentine_observation_mp`): `british/vehicles/valentine_command`.
    BritishValentine,
    /// AEC armoured car (`aec_armoured_car_squad_mp`): `british/vehicles/aec_armoured_car`.
    BritishAec,
    /// Universal Carrier (`universal_carrier_squad_mp`): `british/vehicles/bren_carrier`.
    BritishCarrier,
    /// Land Mattress (`brit_land_mattress_launcher_squad_mp`): `british/weapons/3in_projector`.
    BritishLandMattress,
    /// AS.58 Horsa glider (`glider_commandos_only_mp`): `british/vehicles/horsa_glider`.
    BritishHorsaGlider,
    /// 3-inch mortar emplacement (`brit_3_inch_mortar_team_mp`, whose only entity is the
    /// `brit_3_inch_mortar_emplacement`): `british/structures/pit_mortar`.
    BritishMortarPit,
    /// Retail rally-point flag (`set_rally_point_flag_02`): a 3.1 m pole with a cloth in
    /// its YZ plane, shown at a selected production building's rally point (BUG-072).
    RallyFlag,
    /// Retail satchel charge (`soviet/projectiles/satchel_charge`), the thrown and landed
    /// body of every satchel and demolition throw (BUG-082).
    SatchelCharge,
    /// M58 R9 (BUG-080): the retail No. 82 Gammon bomb (`british/projectiles/gammon_bomb`),
    /// the body of the British heavy Gammon bomb, which the sim throws as a satchel-class
    /// charge.
    GammonBomb,
    /// Retail infantry sandbag fence (`british/structures/infantry_sandbag_fence`), the
    /// 4.92 m piece Wehrmacht and British engineers build (BUG-079).
    FenceSandbagWall,
    /// Retail planted demolition charge (`soviet/props/demolitions`), drawn for every
    /// planted demo charge (BUG-082 audit).
    DemoCharge,
    /// BUG-122: the US Forces Czech hedgehog (`aef_tank_trap__construction__mp`, retail
    /// `environment/objects/defenses/metal/hedgehog_03`).
    UsfHedgehogTankTrap,
    /// OKW's Reinforced Steel Barricade (`reinforced_barbed_wire_fence_mp`): wire on small
    /// steel hedgehogs, `west_german/structures/reinforced_wire`.
    OkwReinforcedWire,
    /// BUG-141: a dropped slot weapon lying on the ground, drawn with the retail pickup
    /// prop of its `attrib/ebps/gameplay/props` item (`data/art/gameplay/props/<n>`).
    PickupMg42,
    PickupPanzerschreck,
    PickupBar,
    PickupBazooka,
    PickupPtrs,
    PickupDp28,
    PickupBren,
    PickupPiat,
    PickupFlamethrower,
    // Milestone 62 (Wave 1B): every infantry and crew body on the `.rgm` its live `ebps`
    // animator draws ([`m62_retail_rgm`]), and the handheld its `combat_ext` hardpoint fires.
    /// Guards Airborne (`guard_troops_airbourne_mp`): `soviet/soldiers/riflemen_airborne`, SVT-40.
    SovietAirborneGuards,
    /// Assault Guards (`guard_troops_assault_mp`, `conscript_newrifle.abp` -> `conscript`), SVT-40.
    SovietAssaultGuards,
    /// Commissar Command Squad guards (`commissar_guard_troops_mp`): Guards cape, SVT-40.
    SovietCommissarGuard,
    /// Partisans with the Kar 98k (`partisan_troops_lmg`, `partisan_troops_squad_mp`):
    /// `partisan_male_random.abp` picks `civilian/soldiers/partisan_male_01` or `_02`.
    SovietPartisan,
    /// Second partisan outfit (`partisan_male_02`) of [`UnitArtKind::SovietPartisan`].
    SovietPartisanB,
    /// Partisan riflemen (`partisan_troops_rifle`): SVT-40.
    SovietPartisanSvt,
    SovietPartisanSvtB,
    /// Partisan SMG troops (`partisan_troops_smg`): PPSh-41.
    SovietPartisanSmg,
    SovietPartisanSmgB,
    /// Maxim and DShK crews (`maxim_weapon_crew_mp`, `dshk_weapon_crew_mp`): `soviet/soldiers/maxim_mg`.
    SovietMgCrew,
    /// 82mm and 120mm mortar crews: `soviet/soldiers/mortar`.
    SovietMortarCrew,
    /// ZiS-3, M-42, B-4 and ML-20 crews: `soviet/soldiers/at_gun`.
    SovietAtCrew,
    /// Nagant M1895 revolver (`nagant_m1895_revolver_mp`): `soviet/weapons/pistol_nagant`.
    SovietNagant,
    /// Assault Grenadiers (`assault_grenadiers_mp`, `assault_grenadier_new.abp` -> `honour_guard`), MP40.
    GermanAssaultGrenadier,
    /// Osttruppen (`ostruppen_soldier_mp`): `german/soldiers/ostruppen`, Kar 98k.
    GermanOstruppen,
    /// Stormtroopers (`stormtroopers_mp`): Panzergrenadier body, MP40.
    GermanStormtrooper,
    /// Urban Assault Panzergrenadiers (`urban_assault_panzer_grenadiers_mp`): MP40.
    GermanUrbanPanzergrenadier,
    /// Artillery Field Officer (`assault_officer_mp`): `german/soldiers/officer`, Luger.
    GermanFieldOfficer,
    /// Luftwaffe Field Officer's bodyguards (`fallschirmjager_bodyguard_mp`): Fallschirmjäger, MP40.
    GermanLuftwaffeGuard,
    /// Luger P08 (`luger_p08_9mm_pistol_mp`): `german/weapons/pistol_luger`.
    GermanLuger,
    /// Luftwaffe Field Officer and Sturm Offizier (`assault_officer_luftwaffe_mp`,
    /// `terror_officer_mp`): `west_german/soldiers/brigadefuhrer`, Luger.
    OkwBrigadefuhrer,
    /// Sturm Offizier (`terror_officer_mp`): the Brigadeführer with his StG 44.
    OkwSturmOffizier,
    /// Jaeger Light Infantry (`jaeger_light_infantry_recon`, `jeagar.abp` -> `german/soldiers/sniper`), Kar 98k.
    OkwJaegerLight,
    /// Panzerfüsiliers (`panzerfusilier_mp`): `west_german/soldiers/panzerfusilier`, Kar 98k.
    OkwPanzerfusilier,
    /// MG34 crew (`mg34_hmg_crew`): `german/soldiers/hmg`, Kar 98k.
    OkwHmgCrew,
    /// Assault Engineers (`assault_engineer_mp`): `aef/soldiers/assault_engineer`, M3 grease gun.
    UsfAssaultEngineer,
    /// Cavalry Riflemen (`rifleman_cavalry_soldier_mp`): Rifleman body, M3 grease gun.
    UsfCavalryRifleman,
    /// The Captain's Rear Echelon escort (`rear_echelon_troop_capt_mp`), M1 Garand.
    UsfRearEchelonGarand,
    /// M3 grease gun (`engineer_m3_grease_gun_mp`): `aef/weapons/m3_grease_gun`.
    UsfGreaseGun,
    /// Colt M1911 (`m1911_45cal_pistol_mp`), the Major's sidearm: `aef/weapons/pistol_m1911_45`.
    UsfM1911,
    /// Raid Section (`tommy_raid_mp`, `raid.abp` -> `british/soldiers/sniper`), Lee-Enfield.
    BritishRaidSection,
    /// M73: Assault Infantry Section (`tommy_assault_mp`): the Tommy body in its
    /// `assault_summer` skin, Sten.
    BritishAssaultSection,
    /// Assault Officer (`air_support_officer_mp`), Sten; his guards are [`Self::BritishOfficerGuard`].
    BritishOfficer,
    /// Assault Officer's guard (`tommy_officer_guard_mp`, `raid.abp`): the raid section's body, Sten.
    BritishOfficerGuard,
    /// Boys anti-tank rifle (`boys_at_rifle_sniper_mp`), the .55 cal sniper's weapon.
    BritishBoysRifle,
    /// M66 (BUG-228): British Forward Assembly (`brit_forward_hq_mp`,
    /// `brit_forward_hq_commander_mp`): `british/structures/base_fwd_hq`.
    BritishForwardAssembly,
    /// M66 (BUG-246b): the Bofors emplacement's sandbag pit and camo net
    /// (`brit_emplacement_small`): `british/structures/pit_small`.
    BritishPitSmall,
    /// M66 (BUG-248c): the 17-pounder emplacement's sandbag pit and camo net
    /// (`brit_17_pounder_pit_mp`): `british/structures/pit_large`.
    BritishPitLarge,
    /// M66 (BUG-248a): the British (and USF Riflemen) mine batch (`brit_mine_mp`,
    /// `aef_mine_riflemen_mp`): `aef/weapons/m6_antitank_mine_batch`.
    M6MineBatch,
    /// M70 (BUG-299): the Rear Echelon's M7 mine (`m7_mines_mp`):
    /// `aef/weapons/m7_light_antitank_mine`.
    M7LightMine,
    // Models retail's blueprints name and the client drew something else for (#176,
    // [`crate::art_table`]).
    /// PMD-6 box mine (`anti_personnel_mines`, `light_anti_vehicle_mines`).
    SovietPmdMine,
    /// Schu-Mine 42 (`schu_mine_42_mp`).
    SchuMine,
    /// One Teller mine instead of a batch (`riegel_43_mine_mp`).
    LoneTellerMine,
    /// Riegel mine 43 a half-track lays (`halftrack_riegel_43_mine_mp`).
    RiegelMine,
    /// Soviet tank trap of welded beams (`tanktrap`).
    SovietTankTrap,
    /// Concrete bunkers of the Ostheer's commanders (`concrete_bunker_commander_mp`,
    /// `concrete_repair_bunker_commander_mp`).
    GermanConcreteBunker,
    /// DShK nest (`dshk_38_commander_machine_gun_nest_mp`).
    SovietMgNest,
    /// The DShK of that nest and its gunner ([`crate::gunners`]).
    SovietNestGunner,
    /// Supply tent the Soviet forward headquarters is (`soviet_forward_hq_urban_defense_mp`).
    SupplyTent,
    /// Repair station (`repair_station_mp`).
    RepairStation,
    /// Radio post the Airborne Guards rally at (`soviet_rally_point_airbourne_mp`).
    RallyRadioPost,
    /// Panzerbüchse 39 of the Panzergrenadiers (`panzerbusche_39_mp`).
    GermanPzb39,
    /// Obersoldaten's StG 44 with its infrared sight (`waffen_mp44_infrared`).
    OkwStg44Infrared,
    /// The Pathfinders' scoped Garand (`pathfinder_m1garand_scope_mp`).
    UsfScopedGarand,
}

/// Milestone 57 kinds, loaded beside the rest ([`m57_retail_rgm`]).
pub(crate) const M57_RETAIL_KINDS: [UnitArtKind; 11] = [
    UnitArtKind::UsfHedgehogTankTrap,
    UnitArtKind::OkwReinforcedWire,
    UnitArtKind::PickupMg42,
    UnitArtKind::PickupPanzerschreck,
    UnitArtKind::PickupBar,
    UnitArtKind::PickupBazooka,
    UnitArtKind::PickupPtrs,
    UnitArtKind::PickupDp28,
    UnitArtKind::PickupBren,
    UnitArtKind::PickupPiat,
    UnitArtKind::PickupFlamethrower,
];

/// Retail `.rgm` of each Milestone 57 kind. The pickups are the animators of the live
/// `attrib/ebps/gameplay/props` items: `axis_mg42_mp`, `axis_panzerschreck_item_mp`,
/// `aef_rifle_m1918a2_browning`, `aef_bazooka_item_mp`, `soviet_guard_ptrs_mp`,
/// `dp28_lmg_item`, `brit_bren_lmg_item`, `brit_piat_item_mp`
/// and `axis_flamethrower_item_mp`.
pub(crate) fn m57_retail_rgm(kind: UnitArtKind) -> Option<&'static str> {
    use UnitArtKind as K;
    Some(match kind {
        K::UsfHedgehogTankTrap => poz2_sim::construction::field_defense_art::HEDGEHOG_TANK_TRAP_RGM,
        K::OkwReinforcedWire => "data/art/armies/west_german/structures/reinforced_wire/reinforced_wire.rgm",
        K::PickupMg42 => "data/art/gameplay/props/axis_mg42/axis_mg42.rgm",
        K::PickupPanzerschreck => "data/art/gameplay/props/axis_panzerschrek/axis_panzerschrek.rgm",
        K::PickupBar => "data/art/gameplay/props/rifle_m1918a2_browning/rifle_m1918a2_browning.rgm",
        K::PickupBazooka => "data/art/gameplay/props/bazooka_m9/bazooka_m9.rgm",
        K::PickupPtrs => "data/art/gameplay/props/rifle_ptrs41/rifle_ptrs41.rgm",
        K::PickupDp28 => "data/art/gameplay/props/lmg_dp28/lmg_dp28.rgm",
        K::PickupBren => "data/art/gameplay/props/lmg_bren/lmg_bren.rgm",
        K::PickupPiat => "data/art/gameplay/props/british_piat/british_piat.rgm",
        K::PickupFlamethrower => "data/art/gameplay/props/flamethrower/flamethrower.rgm",
        _ => return None,
    })
}

/// Milestone 62 kinds, loaded beside the rest ([`m62_retail_rgm`]).
pub(crate) const M62_RETAIL_KINDS: [UnitArtKind; 35] = [
    UnitArtKind::SovietAirborneGuards,
    UnitArtKind::SovietAssaultGuards,
    UnitArtKind::SovietCommissarGuard,
    UnitArtKind::SovietPartisan,
    UnitArtKind::SovietPartisanB,
    UnitArtKind::SovietPartisanSvt,
    UnitArtKind::SovietPartisanSvtB,
    UnitArtKind::SovietPartisanSmg,
    UnitArtKind::SovietPartisanSmgB,
    UnitArtKind::SovietMgCrew,
    UnitArtKind::SovietMortarCrew,
    UnitArtKind::SovietAtCrew,
    UnitArtKind::SovietNagant,
    UnitArtKind::GermanAssaultGrenadier,
    UnitArtKind::GermanOstruppen,
    UnitArtKind::GermanStormtrooper,
    UnitArtKind::GermanUrbanPanzergrenadier,
    UnitArtKind::GermanFieldOfficer,
    UnitArtKind::GermanLuftwaffeGuard,
    UnitArtKind::GermanLuger,
    UnitArtKind::OkwBrigadefuhrer,
    UnitArtKind::OkwSturmOffizier,
    UnitArtKind::OkwJaegerLight,
    UnitArtKind::OkwPanzerfusilier,
    UnitArtKind::OkwHmgCrew,
    UnitArtKind::UsfAssaultEngineer,
    UnitArtKind::UsfCavalryRifleman,
    UnitArtKind::UsfRearEchelonGarand,
    UnitArtKind::UsfGreaseGun,
    UnitArtKind::UsfM1911,
    UnitArtKind::BritishRaidSection,
    UnitArtKind::BritishAssaultSection,
    UnitArtKind::BritishOfficer,
    UnitArtKind::BritishOfficerGuard,
    UnitArtKind::BritishBoysRifle,
];

/// Retail `.rgm` of each Milestone 62 kind: the live `ebps` `entity_blueprint_ext/animator`
/// of its soldier (an `.abp` animator resolved to the `-- Main Mesh` it names), or the
/// handheld its `combat_ext` hardpoint fires (`AttribArchive.sga`, patch 4.0.24336.0).
pub(crate) fn m62_retail_rgm(kind: UnitArtKind) -> Option<&'static str> {
    use UnitArtKind as K;
    Some(match kind {
        K::SovietAirborneGuards => {
            "data/art/armies/soviet/soldiers/riflemen_airborne/riflemen_airborne.rgm"
        }
        K::SovietAssaultGuards => "data/art/armies/soviet/soldiers/conscript/conscript.rgm",
        K::SovietCommissarGuard => {
            "data/art/armies/soviet/soldiers/elite_rifleman_cape/elite_rifleman_cape.rgm"
        }
        K::SovietPartisan | K::SovietPartisanSvt | K::SovietPartisanSmg => {
            "data/art/armies/civilian/soldiers/partisan_male_01/partisan_male_01.rgm"
        }
        K::SovietPartisanB | K::SovietPartisanSvtB | K::SovietPartisanSmgB => {
            "data/art/armies/civilian/soldiers/partisan_male_02/partisan_male_02.rgm"
        }
        K::SovietMgCrew => "data/art/armies/soviet/soldiers/maxim_mg/maxim_mg.rgm",
        K::SovietMortarCrew => "data/art/armies/soviet/soldiers/mortar/mortar.rgm",
        K::SovietAtCrew => "data/art/armies/soviet/soldiers/at_gun/at_gun.rgm",
        K::SovietNagant => "data/art/armies/soviet/weapons/pistol_nagant/pistol_nagant.rgm",
        K::GermanAssaultGrenadier => {
            "data/art/armies/west_german/soldiers/honour_guard/honour_guard.rgm"
        }
        K::GermanOstruppen => "data/art/armies/german/soldiers/ostruppen/ostruppen.rgm",
        K::GermanStormtrooper | K::GermanUrbanPanzergrenadier => {
            "data/art/armies/german/soldiers/panzer_grenadier/panzer_grenadier.rgm"
        }
        K::GermanFieldOfficer => "data/art/armies/german/soldiers/officer/officer.rgm",
        K::GermanLuftwaffeGuard => {
            "data/art/armies/west_german/soldiers/fallschirmjaeger/fallschirmjaeger.rgm"
        }
        K::GermanLuger => "data/art/armies/german/weapons/pistol_luger/pistol_luger.rgm",
        K::OkwBrigadefuhrer | K::OkwSturmOffizier => {
            "data/art/armies/west_german/soldiers/brigadefuhrer/brigadefuhrer.rgm"
        }
        K::OkwJaegerLight => "data/art/armies/german/soldiers/sniper/sniper.rgm",
        K::OkwPanzerfusilier => {
            "data/art/armies/west_german/soldiers/panzerfusilier/panzerfusilier.rgm"
        }
        K::OkwHmgCrew => "data/art/armies/german/soldiers/hmg/hmg.rgm",
        K::UsfAssaultEngineer => {
            "data/art/armies/aef/soldiers/assault_engineer/assault_engineer.rgm"
        }
        K::UsfCavalryRifleman => "data/art/armies/aef/soldiers/rifleman/rifleman.rgm",
        K::UsfRearEchelonGarand => {
            "data/art/armies/aef/soldiers/rear_echelon_troop/rear_echelon_troop.rgm"
        }
        K::UsfGreaseGun => "data/art/armies/aef/weapons/m3_grease_gun/m3_grease_gun.rgm",
        K::UsfM1911 => "data/art/armies/aef/weapons/pistol_m1911_45/pistol_m1911_45.rgm",
        K::BritishRaidSection | K::BritishOfficerGuard => "data/art/armies/british/soldiers/sniper/sniper.rgm",
        K::BritishAssaultSection => "data/art/armies/british/soldiers/tommy/tommy.rgm",
        K::BritishOfficer => "data/art/armies/british/soldiers/officer/officer.rgm",
        K::BritishBoysRifle => {
            "data/art/armies/british/weapons/boys_at_rifle/boys_at_rifle.rgm"
        }
        _ => return None,
    })
}

/// Milestone 62: the retail body of a foot or crew squad, keyed by its `sbps` and read
/// from the live loadout (`squad_loadout_ext/unit_list` -> `ebps` animator). It does not
/// depend on the role the sim gave the squad: doctrine call-ins take their role from the
/// archive path ([`poz2_sim::doctrine::role_for_sbps`]), which made Conscripts the Penal
/// Battalion, Riflemen and Rear Echelons Paratroopers, Volksgrenadiers, Panzerfüsiliers and
/// Jaeger Light Infantry Obersoldaten, Grenadiers and Osttruppen Panzergrenadiers, and every
/// Infantry Section a Commando. A squad of several bodies names its leader here (the BUG-176
/// Commissar convention); its escort is drawn by [`retail_slot_body`]. `None` for squads
/// not in the table.
pub(crate) fn retail_foot_body(sbps: &str) -> Option<UnitArtKind> {
    use UnitArtKind as K;
    let stem = sbps
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(sbps)
        .trim_end_matches(".rgd")
        .to_ascii_lowercase();
    Some(match stem.as_str() {
        // Soviet
        "combat_engineer_squad_mp" => K::SovietEngineer,
        "commissar_squad_mp" | "commissar_commander_squad_mp" => K::SovietCommissar,
        "conscript_squad_mp" => K::SovietInfantry,
        "guards_airbourne_mp" => K::SovietAirborneGuards,
        "guards_troops_assault_mp" => K::SovietAssaultGuards,
        "guards_troops_mp" => K::SovietGuards,
        "partisans_lmg_mp" | "partisans_squad_mp" => K::SovietPartisan,
        "partisans_rifle_mp" => K::SovietPartisanSvt,
        "partisans_smg_mp" => K::SovietPartisanSmg,
        "penal_battalion_mp" => K::SovietPenal,
        "shock_troops_mp" => K::SovietShock,
        "sniper_team_mp" => K::SovietSniper,
        "m1910_maxim_heavy_machine_gun_squad_mp" | "dshk_38_hmg_squad_mp" => K::SovietMgCrew,
        "pm-82_41_mortar_squad_mp" | "hm-120_38_mortar_squad_mp" => K::SovietMortarCrew,
        "m1942_zis-3_76mm_at_gun_squad_mp"
        | "m1937_53-k_45mm_at_gun_squad_mp"
        | "m1931_203mm_b-4_howitzer_artillery_commander_mp"
        | "m1937_152mm_ml_20_artillery_mp" => K::SovietAtCrew,
        // Ostheer
        "assault_grenadier_squad_mp" => K::GermanAssaultGrenadier,
        "assault_officer_squad_mp" => K::GermanFieldOfficer,
        "assault_officer_squad_luftwaffe_variant_mp" => K::OkwBrigadefuhrer,
        "grenadier_squad_mp" => K::GermanInfantry,
        "jaeger_officer_squad_mp" => K::GermanJaegerCommand,
        "ostruppen_squad_mp" => K::GermanOstruppen,
        "panzer_grenadier_squad_mp" => K::GermanPanzergrenadier,
        "pioneer_squad_mp" => K::GermanPioneer,
        "sniper_squad_mp" => K::GermanSniper,
        "stormtrooper_squad_mp" => K::GermanStormtrooper,
        "urban_assault_panzer_grenadier_squad_mp" => K::GermanUrbanPanzergrenadier,
        "mg42_heavy_machine_gun_squad_mp" => K::GermanHmgCrew,
        "mortar_team_81mm_mp" => K::GermanMortarCrew,
        "pak40_75mm_at_gun_squad_mp"
        | "pak43_88mm_at_gun_squad_mp"
        | "howitzer_105mm_le_fh18_artillery_mp" => K::GermanAtCrew,
        // US Forces
        "assault_engineer_squad_mp" => K::UsfAssaultEngineer,
        "lieutenant_squad_mp" => K::UsfLieutenant,
        "captain_squad_mp" => K::UsfCaptain,
        "major_squad_mp" => K::UsfMajor,
        "paratrooper_squad_mp" | "paratrooper_combat_group_squad_mp" => K::UsfParatrooper,
        // M73: I&R Pathfinders (`pathfinder_ir_mp`) wear the same body and carbine.
        "pathfinder_squad_mp" | "pathfinder_squad_recon_mp" => K::UsfPathfinder,
        "ranger_squad_commander_mp" => K::UsfRanger,
        "rear_echelon_squad_mp" => K::UsfRearEchelon,
        "riflemen_cavalry_squad_mp" => K::UsfCavalryRifleman,
        "riflemen_squad_mp" => K::UsfInfantry,
        "m2hb_50cal_hmg_squad_mp" => K::UsfMgCrew,
        "m1_81mm_mortar_squad_mp" => K::UsfMortarCrew,
        "m1_57mm_at_gun_squad_mp" | "m1_75mm_pack_howitzer_squad_mp" => K::UsfInfantry,
        // OKW
        "assault_pioneer_squad_mp" => K::OkwSturmpioneer,
        "fallschirmjager_squad_mp" => K::OkwFallschirm,
        "jaeger_light_infantry_recon_squad_mp" => K::OkwJaegerLight,
        "obersoldaten_squad_mp" => K::OkwOber,
        "panzerfusilier_squad_mp" => K::OkwPanzerfusilier,
        "terror_officer_squad_mp" => K::OkwSturmOffizier,
        "volksgrenadier_squad_mp" => K::OkwInfantry,
        "mg34_heavy_machine_gun_squad_mp" => K::OkwHmgCrew,
        "le_ig_18_inf_support_gun_squad_mp"
        | "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp"
        | "okw_howitzer_105mm_le_fh18_artillery_mp" => K::OkwInfantry,
        // British
        "commando_squad_mp" | "infiltration_commando_squad_mp" => K::BritishCommando,
        "sapper_squad_mp" | "sapper_squad_recovery_mp" => K::BritishEngineer,
        "sniper_british_squad_mp" => K::BritishSniper,
        "tommy_squad_mp" | "tommy_squad_tank_hunter_mp" => K::BritishInfantry,
        "tommy_squad_raid_mp" => K::BritishRaidSection,
        "tommy_squad_assault_mp" => K::BritishAssaultSection,
        "air_support_officer_squad_mp" => K::BritishOfficer,
        "brit_medic_squad_mp" => K::BritishMedic,
        "brit_6_pounder_at_gun_squad_mp"
        | "british_machine_gun_squad_mp"
        | "m1_81mm_mortar_british_squad_mp"
        | "brit_land_mattress_launcher_squad_mp"
        | "brit_3_inch_mortar_team_mp" => K::BritishInfantry,
        _ => return None,
    })
}

/// Milestone 62: the soldier in `slot` of a squad whose loadout mixes bodies. Slot 0 is
/// the leader (BUG-176 convention); the rest are his escort. From the live loadouts:
/// `commissar_squad_mp` 1 `commissar_mp` + 2 Conscripts; `commissar_commander_squad_mp`
/// 1 `commissar_officer_mp` + 3 `commissar_guard_troops_mp` (Guards cape, SVT) + 1 medic;
/// `lieutenant_squad_mp` 1 `lieutenant_mp` + 4 Riflemen; `captain_squad_mp` 1 `captain_mp` +
/// 2 Riflemen + 2 Rear Echelons with Garands; `major_squad_mp` 1 `major_mp` + 2 Rear
/// Echelon radiomen; `assault_officer_squad_mp` 1 `assault_officer_mp` + 4 at-gun-crew
/// bodyguards; `assault_officer_squad_luftwaffe_variant_mp` 1 Brigadeführer + 4
/// Fallschirmjäger bodyguards; `terror_officer_squad_mp` 1 Brigadeführer + 3 honour guards;
/// `air_support_officer_squad_mp` 1 `air_support_officer_mp` + 3 `tommy_officer_guard_mp`
/// with the raid section's body and Stens.
/// Partisans draw `partisan_male_01` and `_02` in turn (`partisan_male_random.abp`).
/// `None` keeps the squad's own body.
pub(crate) fn retail_slot_body(retail_squad: &str, native: UnitArtKind, slot: usize) -> Option<UnitArtKind> {
    use UnitArtKind as K;
    if let Some(alt) = native.partisan_second_outfit()
        && slot % 2 == 1
    {
        return Some(alt);
    }
    let stem = retail_squad.rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase();
    let stem = stem.trim_end_matches(".rgd");
    Some(match (stem, slot) {
        ("lieutenant_squad_mp", 0) => K::UsfLieutenant,
        ("lieutenant_squad_mp", _) => K::UsfInfantry,
        ("captain_squad_mp", 0) => K::UsfCaptain,
        ("captain_squad_mp", 1 | 2) => K::UsfInfantry,
        ("captain_squad_mp", _) => K::UsfRearEchelonGarand,
        ("major_squad_mp", 0) => K::UsfMajor,
        ("major_squad_mp", _) => K::UsfRearEchelon,
        ("assault_officer_squad_mp", 0) => K::GermanFieldOfficer,
        ("assault_officer_squad_mp", _) => K::GermanAtCrew,
        ("assault_officer_squad_luftwaffe_variant_mp", 0) => K::OkwBrigadefuhrer,
        ("assault_officer_squad_luftwaffe_variant_mp", _) => K::GermanLuftwaffeGuard,
        ("terror_officer_squad_mp", 0) => K::OkwSturmOffizier,
        ("terror_officer_squad_mp", _) => K::OkwOber,
        ("air_support_officer_squad_mp", 0) => K::BritishOfficer,
        ("air_support_officer_squad_mp", _) => K::BritishOfficerGuard,
        _ => return None,
    })
}

/// A weapon-package body of the same retail mesh as `base`, picked from the package tag
/// the sim appends to the display name (`apply_special_weapon_upgrade`: " (DP-28)",
/// " (LMG42)", " (BAR)", ...). Bodies with no package variant are returned unchanged.
fn package_variant(base: UnitArtKind, name_lc: &str) -> UnitArtKind {
    use UnitArtKind as K;
    let has = |keys: &[&str]| keys.iter().any(|k| name_lc.contains(k));
    let flame = has(&["flame", "roks", "lifebuoy"]);
    let sweep = has(&["sweep", "detector"]);
    match base {
        K::SovietInfantry if has(&["dp-28", "dp28"]) => K::SovietDp28Squad,
        K::SovietPenal if has(&["ptrs"]) => K::SovietPtrsPenal,
        K::SovietGuards if has(&["dp-28", "dp28"]) => K::SovietGuardsDp28,
        K::SovietEngineer if flame => K::SovietEngineerFlame,
        K::SovietEngineer if sweep => K::SovietEngineerSweep,
        K::GermanInfantry if has(&["lmg42", "lmg 42", "mg42"]) => K::GermanGrenadierLmg,
        K::GermanPanzergrenadier if has(&["schreck"]) => K::GermanPanzerSchreck,
        K::GermanPioneer if flame => K::GermanPioneerFlame,
        K::GermanPioneer if sweep => K::GermanPioneerSweep,
        K::UsfInfantry if has(&["(bar)", " bar"]) => K::UsfRifleBar,
        K::UsfInfantry if has(&["bazooka"]) => K::UsfRifleBazooka,
        K::UsfRearEchelon if has(&["bazooka"]) => K::UsfRearBazooka,
        K::UsfRearEchelon if flame => K::UsfRearFlame,
        K::UsfRearEchelon if sweep => K::UsfRearSweep,
        K::UsfParatrooper if has(&["1919"]) => K::UsfParatrooperLmg,
        K::OkwInfantry if has(&["stg44", "stg 44", "mp44"]) => K::OkwVolksStg,
        K::OkwSturmpioneer if has(&["schreck"]) => K::OkwSturmSchreck,
        K::OkwSturmpioneer if flame => K::OkwSturmFlame,
        K::OkwSturmpioneer if sweep => K::OkwSturmSweep,
        K::OkwOber if has(&["mg34", "mg 34"]) => K::OkwOberMg34,
        K::BritishInfantry if has(&["bren"]) => K::BritishSectionBren,
        K::BritishInfantry if has(&["piat"]) => K::BritishSectionPiat,
        K::BritishEngineer if flame => K::BritishEngineerFlame,
        K::BritishEngineer if sweep => K::BritishEngineerSweep,
        other => other,
    }
}

/// BUG-141: the retail pickup prop a dropped `upgrade` lies on the ground as; `None` for
/// slot items with no weapon (sweeper, camouflage, extra men), which keep the crate.
pub(crate) fn pickup_art_for_upgrade(upgrade: poz2_sim::SquadUpgrade) -> Option<UnitArtKind> {
    use poz2_sim::SquadUpgrade as U;
    use UnitArtKind as K;
    Some(match upgrade {
        U::Mg42Lmg => K::PickupMg42,
        U::Panzerschreck => K::PickupPanzerschreck,
        U::Bar => K::PickupBar,
        U::Bazooka => K::PickupBazooka,
        U::Ptrs => K::PickupPtrs,
        U::Dp28 => K::PickupDp28,
        U::Bren => K::PickupBren,
        U::Piat => K::PickupPiat,
        U::Flamethrower => K::PickupFlamethrower,
        // The StG 44s never leave their squad (`slot_item_bag.drop_rate` 0).
        U::Stg44 | U::SevenMan | U::QuadFifty | U::MineSweeper | U::AmbushCamo => return None,
    })
}

/// Retail `.rgm` of each Milestone 28 kind, from the live `ebps` animator of its `sbps`.
fn m28_retail_rgm(kind: UnitArtKind) -> Option<&'static str> {
    Some(match kind {
        UnitArtKind::BritishHorsaGlider => {
            "data/art/armies/british/vehicles/horsa_glider/horsa_glider.rgm"
        }
        UnitArtKind::BritishMortarPit => {
            "data/art/armies/british/structures/pit_mortar/pit_mortar.rgm"
        }
        UnitArtKind::RallyFlag => RALLY_FLAG_RGM,
        UnitArtKind::SatchelCharge => SATCHEL_CHARGE_RGM,
        UnitArtKind::GammonBomb => GAMMON_BOMB_RGM,
        UnitArtKind::FenceSandbagWall => FENCE_SANDBAG_RGM,
        UnitArtKind::DemoCharge => DEMO_CHARGE_RGM,
        _ => return None,
    })
}

/// Retail rally-point flag (BUG-072).
pub(crate) const RALLY_FLAG_RGM: &str =
    "data/art/fx/fx_mesh/fx_ui/common/set_rally_point_flag_02/set_rally_point_flag_02.rgm";
/// Retail satchel charge body (BUG-082).
pub(crate) const SATCHEL_CHARGE_RGM: &str =
    "data/art/armies/soviet/projectiles/satchel_charge/satchel_charge.rgm";
/// Retail British Gammon bomb body (M58 R9; `ArtHighXP2.sga`).
pub(crate) const GAMMON_BOMB_RGM: &str =
    "data/art/armies/british/projectiles/gammon_bomb/gammon_bomb.rgm";
/// Retail planted demolition charge (BUG-082 audit).
pub(crate) const DEMO_CHARGE_RGM: &str =
    "data/art/armies/soviet/props/demolitions/demolitions.rgm";
/// Retail Wehrmacht / British infantry sandbag fence (BUG-079).
pub(crate) const FENCE_SANDBAG_RGM: &str =
    "data/art/armies/british/structures/infantry_sandbag_fence/infantry_sandbag_fence.rgm";

/// Every Milestone 28 kind, in load order (the BUG-072 / 079 / 082 retail props too).
pub(crate) const M28_RETAIL_KINDS: [UnitArtKind; 7] = [
    UnitArtKind::BritishHorsaGlider,
    UnitArtKind::BritishMortarPit,
    UnitArtKind::RallyFlag,
    UnitArtKind::SatchelCharge,
    UnitArtKind::GammonBomb,
    UnitArtKind::FenceSandbagWall,
    UnitArtKind::DemoCharge,
];

/// Retail `.rgm` for each Milestone 25 kind, read from the `ebps` animator of the
/// unit's live `sbps` loadout (`AttribArchive.sga`, patch 4.0.24336.0).
fn m25_retail_rgm(kind: UnitArtKind) -> Option<&'static str> {
    use UnitArtKind as K;
    Some(match kind {
        K::SovietKv1 => "data/art/armies/soviet/vehicles/kv1_heavy_tank/kv1_heavy_tank.rgm",
        K::SovietKv2 => "data/art/armies/soviet/vehicles/kv2_heavy_tank/kv2_heavy_tank.rgm",
        K::SovietIsu152 => "data/art/armies/soviet/vehicles/isu152/isu152.rgm",
        K::SovietB4 => {
            "data/art/armies/soviet/weapons/artillery_203mm_b4/artillery_203mm_b4.rgm"
        }
        K::SovietMl20 => {
            "data/art/armies/soviet/weapons/artillery_152mm_ml20/artillery_152mm_ml20.rgm"
        }
        K::SovietDshk => "data/art/armies/soviet/weapons/hmg_dshk38/hmg_dshk38.rgm",
        K::SovietM42 => {
            "data/art/armies/soviet/weapons/antitank_45mm_m1942/antitank_45mm_m1942.rgm"
        }
        K::GermanElefant => "data/art/armies/german/vehicles/elefant/elefant.rgm",
        K::GermanSdkfz250 => "data/art/armies/german/vehicles/sdkfz_250/sdkfz_250.rgm",
        K::GermanOpelBlitz => "data/art/armies/german/vehicles/opel_blitz/opel_blitz.rgm",
        K::GermanLefh18 => {
            "data/art/armies/german/weapons/artillery_105mm_lefh18/artillery_105mm_lefh18.rgm"
        }
        K::GermanPak43 => {
            "data/art/armies/german/weapons/antitank_88mm_pak43/antitank_88mm_pak43.rgm"
        }
        K::OkwGoliath => "data/art/armies/german/vehicles/goliath/goliath.rgm",
        K::OkwHetzer => "data/art/armies/west_german/vehicles/hetzer/hetzer.rgm",
        K::OkwSturmtiger => "data/art/armies/west_german/vehicles/sturmtiger/sturmtiger.rgm",
        K::OkwJagdtiger => "data/art/armies/west_german/vehicles/jagdtiger/jagdtiger.rgm",
        K::OkwSwsHalftrack => {
            "data/art/armies/west_german/vehicles/sws_halftrack/sws_halftrack.rgm"
        }
        K::UsfCalliope => {
            "data/art/armies/aef/vehicles/m4a1_sherman_calliope/m4a1_sherman_calliope.rgm"
        }
        K::UsfPriest => "data/art/armies/aef/vehicles/m7b1_priest/m7b1_priest.rgm",
        K::UsfM10 => "data/art/armies/aef/vehicles/m10_tank_destroyer/m10_tank_destroyer.rgm",
        K::UsfM21 => {
            "data/art/armies/aef/vehicles/m21_mortar_halftrack/m21_mortar_halftrack.rgm"
        }
        K::UsfGreyhound => "data/art/armies/aef/vehicles/m8_greyhound/m8_greyhound.rgm",
        K::UsfEasy8 => {
            "data/art/armies/aef/vehicles/m4a3e8_sherman_easy_8/m4a3e8_sherman_easy_8.rgm"
        }
        K::UsfSherman76 => {
            "data/art/armies/aef/vehicles/m4a3_sherman_76mm/m4a3_sherman_76mm.rgm"
        }
        K::UsfM3Halftrack => "data/art/armies/aef/vehicles/m3_halftrack/m3_halftrack.rgm",
        K::UsfWc51 => "data/art/armies/aef/vehicles/dodge_wc51/dodge_wc51.rgm",
        K::BritishComet => "data/art/armies/british/vehicles/comet/comet.rgm",
        K::BritishCentaur => "data/art/armies/british/vehicles/centaur_aa/centaur_aa.rgm",
        K::BritishFirefly => {
            "data/art/armies/british/vehicles/sherman_firefly/sherman_firefly.rgm"
        }
        K::BritishSexton => "data/art/armies/british/vehicles/sexton/sexton.rgm",
        K::BritishValentine => {
            "data/art/armies/british/vehicles/valentine_command/valentine_command.rgm"
        }
        K::BritishAec => {
            "data/art/armies/british/vehicles/aec_armoured_car/aec_armoured_car.rgm"
        }
        K::BritishCarrier => "data/art/armies/british/vehicles/bren_carrier/bren_carrier.rgm",
        K::BritishLandMattress => {
            "data/art/armies/british/weapons/3in_projector/3in_projector.rgm"
        }
        _ => return None,
    })
}

/// Every Milestone 25 kind, in load order.
pub(crate) const M25_RETAIL_KINDS: [UnitArtKind; 34] = [
    UnitArtKind::SovietKv1,
    UnitArtKind::SovietKv2,
    UnitArtKind::SovietIsu152,
    UnitArtKind::SovietB4,
    UnitArtKind::SovietMl20,
    UnitArtKind::SovietDshk,
    UnitArtKind::SovietM42,
    UnitArtKind::GermanElefant,
    UnitArtKind::GermanSdkfz250,
    UnitArtKind::GermanOpelBlitz,
    UnitArtKind::GermanLefh18,
    UnitArtKind::GermanPak43,
    UnitArtKind::OkwGoliath,
    UnitArtKind::OkwHetzer,
    UnitArtKind::OkwSturmtiger,
    UnitArtKind::OkwJagdtiger,
    UnitArtKind::OkwSwsHalftrack,
    UnitArtKind::UsfCalliope,
    UnitArtKind::UsfPriest,
    UnitArtKind::UsfM10,
    UnitArtKind::UsfM21,
    UnitArtKind::UsfGreyhound,
    UnitArtKind::UsfEasy8,
    UnitArtKind::UsfSherman76,
    UnitArtKind::UsfM3Halftrack,
    UnitArtKind::UsfWc51,
    UnitArtKind::BritishComet,
    UnitArtKind::BritishCentaur,
    UnitArtKind::BritishFirefly,
    UnitArtKind::BritishSexton,
    UnitArtKind::BritishValentine,
    UnitArtKind::BritishAec,
    UnitArtKind::BritishCarrier,
    UnitArtKind::BritishLandMattress,
];

/// The Milestone 25 kinds that are crew-served guns, not hulls. Their squads walk in
/// crew bodies; [`UnitArtKind::crew_weapon_for_retail_squad`] hands out these guns.
#[cfg(test)]
pub(crate) const M25_CREW_WEAPON_KINDS: [UnitArtKind; 7] = [
    UnitArtKind::SovietB4,
    UnitArtKind::SovietMl20,
    UnitArtKind::SovietDshk,
    UnitArtKind::SovietM42,
    UnitArtKind::GermanLefh18,
    UnitArtKind::GermanPak43,
    UnitArtKind::BritishLandMattress,
];

/// Hull for a vehicle squad named by its sbps stem (`kv-1_commander_mp`) or display
/// name (`KV-1 Heavy Tank`), lowercased. Each answer is the `ebps` animator the retail
/// loadout uses, so a call-in or T4 unlock never falls back to its role's stock hull
/// (the KV-1 is not a T-34/76, an M10 is not a Pershing, a Sexton is not a Katyusha).
/// `None` leaves the squad to the role defaults.
/// Whether `kind` is a tall tripod machine gun (MG42 and MG34 on the Lafette, Vickers):
/// retail `mg42_heavy_tripod.rgm` carries its grips about 1.0 m off the ground, so its
/// gunner kneels at the gun instead of lying behind it like a Maxim, DShK or M2HB crew.
pub(crate) fn is_tripod_hmg_kind(kind: UnitArtKind) -> bool {
    matches!(
        kind,
        UnitArtKind::GermanHmgGun | UnitArtKind::OkwHmgGun | UnitArtKind::BritishHmgGun
    )
}

/// The crew-served gun model a team weapon squad shows: a recrewed gun keeps the army that
/// built it (`origin_faction`).
/// Milestone 43b: what a vehicle's running gear presses into soft ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RunningGear {
    /// Tracks (tanks, half-tracks' rear bogies, carriers) rather than tyres.
    pub tracked: bool,
    /// Half the hull width (m); tread or tyre lines run at `±half_width * 0.72`.
    pub half_width: f32,
    /// Half the hull length (m); marks are stamped behind the rear running gear.
    pub half_len: f32,
}

/// Name fragments of wheeled retail vehicles (jeeps, cars, trucks, armoured cars).
const WHEELED_VEHICLE_NEEDLES: [&str; 22] = [
    "jeep", "kubel", "wc51", "wc54", "dodge", "ambulance", "greyhound", "m8_armored", "m20", "puma",
    "234", "sdkfz_222", "sdkfz_223", "ba-64", "ba_64", "gaz", "truck", "opel", "dingo", "humber",
    "aec", "scout_car",
];
/// Heavy hulls with a wider stance.
const HEAVY_HULL_NEEDLES: [&str; 13] = [
    "tiger", "king", "is-2", "is_2", "isu", "elefant", "jagdpanther", "panther", "kv-", "kv_",
    "churchill", "sturmtiger", "brummbar",
];
/// Light tracked scouts (carriers and light tanks among the scout vehicles).
const TRACKED_SCOUT_NEEDLES: [&str; 7] = ["carrier", "t-70", "t_70", "luchs", "stuart", "tetrarch", "m3_light"];

/// Running gear of a vehicle squad from its role and retail names; `None` for anything
/// that is not a vehicle.
pub(crate) fn vehicle_running_gear(role: SquadRole, retail_squad: &str, display_name: &str) -> Option<RunningGear> {
    if !role.is_vehicle() {
        return None;
    }
    let hay = format!("{retail_squad} {display_name}").to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| hay.contains(n));
    let half_track = hay.contains("halftrack") || hay.contains("half_track") || hay.contains("half-track");
    let wheeled = !half_track && (has(&WHEELED_VEHICLE_NEEDLES) || hay.contains("katyusha") || hay.contains("bm-13"));
    Some(if wheeled {
        RunningGear { tracked: false, half_width: 1.05, half_len: 2.3 }
    } else if half_track || role == SquadRole::Halftrack {
        RunningGear { tracked: true, half_width: 1.1, half_len: 2.8 }
    } else if role == SquadRole::ScoutVehicle && !has(&TRACKED_SCOUT_NEEDLES) {
        RunningGear { tracked: false, half_width: 1.0, half_len: 2.2 }
    } else if has(&HEAVY_HULL_NEEDLES) {
        RunningGear { tracked: true, half_width: 1.8, half_len: 3.6 }
    } else if role == SquadRole::ScoutVehicle {
        RunningGear { tracked: true, half_width: 1.15, half_len: 2.3 }
    } else {
        RunningGear { tracked: true, half_width: 1.55, half_len: 3.1 }
    })
}

/// M75 (BUG-427): the sbps whose crew mans a team weapon `sq` that army `owner_code` took
/// from another (`origin_faction`), or `None` for its builder's own crew, a vehicle or a
/// squad without a crewed gun. M75b: the sim's own record of the capturing crew
/// (`Squad::crew_stem()`, set from `captured_crew_stem` when the gun was recrewed, BUG-408)
/// comes first, so the gun shows exactly the soldiers who took it; the army's own
/// machine-gun, mortar or anti-tank crew stands in only when the sim recorded none.
pub(crate) fn captured_crew_sbps<'a>(owner_code: &str, sq: &'a poz2_sim::Squad) -> Option<&'a str> {
    if sq.role.is_vehicle() || squad_crew_weapon_kind(sq).is_none() {
        return None;
    }
    if sq.captured_crew_stem.as_deref().is_some_and(|s| !s.is_empty()) {
        return Some(sq.crew_stem());
    }
    let owner = poz2_sim::Faction::from_code(owner_code)?;
    if owner == sq.origin_faction {
        return None;
    }
    let mortar = sq.role == SquadRole::Mortar || sq.weapon.is_mortar;
    let at = sq.role == SquadRole::AtGun;
    Some(match owner {
        poz2_sim::Faction::Soviet if mortar => "pm-82_41_mortar_squad_mp",
        poz2_sim::Faction::Soviet if at => "m1942_zis-3_76mm_at_gun_squad_mp",
        poz2_sim::Faction::Soviet => "m1910_maxim_heavy_machine_gun_squad_mp",
        poz2_sim::Faction::Wehrmacht if mortar => "mortar_team_81mm_mp",
        poz2_sim::Faction::Wehrmacht if at => "pak40_75mm_at_gun_squad_mp",
        poz2_sim::Faction::Wehrmacht => "mg42_heavy_machine_gun_squad_mp",
        poz2_sim::Faction::Okw => "mg34_heavy_machine_gun_squad_mp",
        poz2_sim::Faction::UsForces if mortar => "m1_81mm_mortar_squad_mp",
        poz2_sim::Faction::UsForces => "m1_57mm_at_gun_squad_mp",
        poz2_sim::Faction::British => "british_machine_gun_squad_mp",
    })
}

pub(crate) fn squad_crew_weapon_kind(sq: &poz2_sim::Squad) -> Option<UnitArtKind> {
    UnitArtKind::crew_weapon_for_retail_squad(
        sq.origin_faction.code(),
        sq.role,
        &sq.retail_squad,
        sq.weapon.is_mortar,
    )
}

/// Whether `sq` crews a heavy machine gun of any army (a Raketenwerfer or a mortar whose
/// role the sim derives as `MachineGun` is not one).
pub(crate) fn is_hmg(sq: &poz2_sim::Squad) -> bool {
    sq.role == SquadRole::MachineGun && squad_crew_weapon_kind(sq).is_some_and(|k| hmg_barrel(k).is_some())
}

/// BUG-296: `(reach ahead of the gun's origin, height)` in metres of a heavy machine gun's
/// barrel tip, read off each retail model's muzzle marker; `None` for any other weapon.
pub(crate) fn hmg_barrel(kind: UnitArtKind) -> Option<(f32, f32)> {
    Some(match kind {
        UnitArtKind::GermanHmgGun => (1.74, 1.05),
        UnitArtKind::OkwHmgGun => (1.95, 1.05),
        UnitArtKind::BritishHmgGun => (1.77, 1.05),
        UnitArtKind::SovietHmgGun => (1.55, 0.40),
        UnitArtKind::SovietDshk => (2.05, 0.40),
        UnitArtKind::UsfHmgGun => (1.97, 0.40),
        _ => return None,
    })
}

/// PT-30 / PT-35: `(reach ahead of the gun's origin, height)` in metres of the muzzle of a
/// mortar or infantry gun, read off each retail model at rest; `None` for any other weapon.
pub(crate) fn tube_muzzle(kind: UnitArtKind) -> Option<(f32, f32)> {
    Some(match kind {
        UnitArtKind::OkwLeIg18 => (1.04, 0.73),
        UnitArtKind::UsfPackHowitzer => (1.52, 0.71),
        UnitArtKind::GermanMortar => (0.30, 1.07),
        UnitArtKind::SovietMortar82 => (0.38, 1.12),
        UnitArtKind::SovietMortar => (-0.17, 1.96),
        UnitArtKind::UsfMortar81 => (0.44, 1.08),
        _ => return None,
    })
}

/// Whether `sq` crews a tall tripod machine gun ([`is_tripod_hmg_kind`]).
pub(crate) fn is_tripod_hmg(sq: &poz2_sim::Squad) -> bool {
    sq.role == SquadRole::MachineGun && squad_crew_weapon_kind(sq).is_some_and(is_tripod_hmg_kind)
}

/// Translucency of a camouflaged unit the local player can see (Milestone 35: "need
/// partial transparency when in camo").
pub(crate) const STEALTH_ALPHA: f32 = crate::radio_beacons::RETAIL_CAMO_ALPHA;

/// The see-through variant of a unit material shown while its squad is camouflaged: alpha
/// blended at [`STEALTH_ALPHA`] with a cool, desaturated tint, and no shadow of its own
/// worth noticing. Built once per source material and cached by the caller.
pub(crate) fn stealth_material_variant(base: &StandardMaterial) -> StandardMaterial {
    let mut m = base.clone();
    let c = base.base_color.to_srgba();
    let grey = 0.299 * c.red + 0.587 * c.green + 0.114 * c.blue;
    let mix = |v: f32, cool: f32| (v * 0.55 + grey * 0.45) * cool;
    m.base_color = Color::srgba(
        mix(c.red, 0.86),
        mix(c.green, 0.95),
        mix(c.blue, 1.10),
        (c.alpha * STEALTH_ALPHA).clamp(0.05, 1.0),
    );
    m.alpha_mode = AlphaMode::Blend;
    m
}

pub(crate) fn retail_vehicle_kind(name: &str) -> Option<UnitArtKind> {
    use UnitArtKind as K;
    let has = |needles: &[&str]| needles.iter().any(|n| name.contains(n));
    // Most specific first: `jagdtiger` and `king tiger` before `tiger`, `isu` before
    // `is-2`, the named Shermans before the plain one.
    let kind = if has(&["kv-1", "kv1", "kv_1", "kv-8", "kv8", "kv_8"]) {
        K::SovietKv1
    } else if has(&["m3a1", "m3 scout car"]) {
        // The doctrine M3A1 call-in fights as a `LightTank`; it is still the scout car.
        K::SovietScoutCar
    } else if has(&["horsa", "glider"]) {
        K::BritishHorsaGlider
    } else if has(&["kv-2", "kv2", "kv_2"]) {
        K::SovietKv2
    } else if has(&["isu-152", "isu152", "isu_152"]) {
        K::SovietIsu152
    } else if has(&["is-2", "is2m", "is_2", "is-2_"]) || name.starts_with("is2") {
        K::SovietHeavyTank
    } else if has(&["t-34/85", "t_34_85", "t34_85", "t-34-85"]) {
        K::SovietTank85
    } else if has(&["t-70", "t70", "t_70"]) {
        K::SovietT70
    } else if has(&["zis_6", "zis-6", "katyusha"]) {
        K::SovietKatyusha
    } else if has(&["soviet_76mm_sherman", "m4c"]) {
        K::UsfSherman76
    } else if has(&["sturmtiger"]) {
        K::OkwSturmtiger
    } else if has(&["jagdtiger"]) {
        K::OkwJagdtiger
    } else if has(&["king_tiger", "king tiger", "königstiger", "konigstiger", "tiger ii"]) {
        K::OkwHeavyTank
    } else if has(&["tiger"]) {
        // Ostheer Tiger, Tiger Ace and OKW's `west_german_tiger_squad_mp` all animate
        // `german/vehicles/tiger`.
        K::GermanHeavyTank
    } else if has(&["elefant", "ferdinand"]) {
        K::GermanElefant
    } else if has(&["panther"]) {
        // Ostheer, OKW and Command Panthers: `west_german/vehicles/panther_ausf_g`.
        K::GermanPanther
    } else if has(&["brumm", "sturmpanzer"]) {
        K::GermanBrummbar
    } else if has(&["ostwind", "flakpanzer"]) {
        K::GermanOstwind
    } else if has(&["jagdpanzer"]) {
        K::OkwJagdpanzer
    } else if has(&["hetzer", "flammpanzer 38"]) {
        K::OkwHetzer
    } else if has(&["goliath"]) {
        K::OkwGoliath
    } else if has(&["luchs"]) {
        K::OkwLuchs
    } else if has(&["puma", "sdkfz_234", "sdkfz 234"]) {
        K::OkwPuma
    } else if has(&["kubel", "kübel"]) {
        K::OkwKubelwagen
    } else if has(&["sws_", "sws "]) {
        K::OkwSwsHalftrack
    } else if has(&["sdkfz221", "sdkfz_221", "sdkfz 221", "sdkfz_222", "sdkfz 222"]) {
        // OKW's call-in 221 scout car animates the Wehrmacht 222 armoured car.
        K::GermanScoutCar
    } else if has(&["opel"]) {
        K::GermanOpelBlitz
    } else if has(&["250"]) && !has(&["251"]) && has(&["sdkfz", "half", "mechanized"]) {
        K::GermanSdkfz250
    } else if has(&["stug"]) {
        K::GermanStug
    } else if has(&["calliope"]) {
        K::UsfCalliope
    } else if has(&["priest", "m7b1"]) {
        K::UsfPriest
    } else if has(&["m10_", "m10 ", "wolverine", "achill"]) {
        K::UsfM10
    } else if has(&["m21_mortar", "m21 mortar"]) {
        K::UsfM21
    } else if has(&["greyhound", "m8_greyhound"]) {
        K::UsfGreyhound
    } else if has(&["firefly"]) {
        K::BritishFirefly
    } else if has(&["easy_8", "easy 8", "easy eight", "m4a3e8"]) {
        K::UsfEasy8
    } else if has(&["bulldozer"]) {
        // Retail's 105mm dozer animates the plain M4A3 hull, not the 76mm one.
        K::UsfTank
    } else if has(&["76mm_sherman", "sherman_76", "76mm sherman", "m4a3 76"]) {
        K::UsfSherman76
    } else if has(&["pershing", "m26"]) {
        K::UsfHeavyTank
    } else if has(&["m36", "jackson"]) {
        K::UsfM36
    } else if has(&["m8a1", "howitzer motor"]) {
        K::UsfM8a1
    } else if has(&["m15a1", "m15 "]) {
        K::UsfM15a1
    } else if has(&["ambulance", "wc54"]) {
        K::UsfWc54Ambulance
    } else if has(&["wc51", "dodge"]) {
        K::UsfWc51
    } else if has(&["m3_halftrack", "m3 half", "resupply half"]) {
        K::UsfM3Halftrack
    } else if has(&["stuart", "m5a1"]) {
        K::UsfStuart
    } else if has(&["m20_", "m20 "]) {
        K::UsfM20
    } else if has(&["churchill", "crocodile", "avre"]) {
        // Churchill Mk VII, Crocodile and AVRE all animate `british/vehicles/churchill`.
        K::BritishHeavyTank
    } else if has(&["comet"]) {
        K::BritishComet
    } else if has(&["centaur"]) {
        K::BritishCentaur
    } else if has(&["sexton"]) {
        K::BritishSexton
    } else if has(&["valentine"]) {
        K::BritishValentine
    } else if has(&["aec_", "aec "]) {
        K::BritishAec
    } else if has(&["universal_carrier", "universal carrier", "bren_carrier", "bren carrier"]) {
        K::BritishCarrier
    } else if has(&["cromwell"]) {
        K::BritishTank
    } else if has(&["sherman", "bulldozer"]) {
        // Plain M4A3 and the 105mm Bulldozer: `aef/vehicles/sherman_m4a3`.
        K::UsfTank
    } else {
        return None;
    };
    Some(kind)
}

/// Whether the retail `sbps` (lowercased) is a crew-served weapon squad: the audited
/// [`RETAIL_SQUAD_ASSETS`](crate::gui::squad_asset_audit::RETAIL_SQUAD_ASSETS) class, else
/// a gun name that is no vehicle.
fn retail_team_weapon(sbps: &str) -> bool {
    use crate::gui::squad_asset_audit::{RetailMeshClass, retail_mesh_class};
    match retail_mesh_class(sbps) {
        Some(class) => class == RetailMeshClass::TeamWeapon,
        None => retail_vehicle_kind(sbps).is_none() && retail_crew_weapon_kind(sbps).is_some(),
    }
}

/// Crew-served gun for a squad named by its sbps stem or display name (lowercased).
fn retail_crew_weapon_kind(name: &str) -> Option<UnitArtKind> {
    use UnitArtKind as K;
    let has = |needles: &[&str]| needles.iter().any(|n| name.contains(n));
    // Milestone 28: every playable team weapon names its own gun from its sbps, so a
    // role the sim derived from the archive path (the 45mm as a `LightTank`, the
    // Raketenwerfer as a `MachineGun`) never picks another army's or role's mesh.
    Some(if has(&["pack_howitzer", "pack howitzer"]) {
        K::UsfPackHowitzer
    } else if has(&["raketenwerfer", "puppchen"]) {
        K::OkwAtGun
    } else if has(&["hm-120", "hm_120", "120mm"]) {
        K::SovietMortar
    } else if has(&["pm-82", "pm_82", "82mm"]) {
        K::SovietMortar82
    } else if has(&["3_inch_mortar", "3-inch mortar", "3 inch mortar"]) {
        K::BritishMortarPit
    } else if has(&["mortar_team_81mm", "granatwerfer"]) {
        K::GermanMortar
    } else if has(&["m1_81mm", "81mm"]) {
        // USF and British M1 81mm tubes: `aef/weapons/m1_81mm_mortar`.
        K::UsfMortar81
    } else if has(&["pak40", "pak_40", "pak 40"]) {
        K::GermanAtGun
    } else if has(&["zis-3", "zis_3"]) {
        K::SovietAtGun
    } else if has(&["57mm"]) {
        K::UsfAtGun
    } else if has(&["6_pounder", "6-pounder"]) {
        K::BritishAtGun
    } else if has(&["maxim"]) {
        K::SovietHmgGun
    } else if has(&["mg42"]) {
        K::GermanHmgGun
    } else if has(&["mg34"]) {
        K::OkwHmgGun
    } else if has(&["m2hb", "50cal_hmg"]) {
        K::UsfHmgGun
    } else if has(&["british_machine_gun", "vickers"]) {
        K::BritishHmgGun
    } else if has(&["le_ig_18", "le.ig"]) {
        K::OkwLeIg18
    } else if has(&["b-4", "203mm"]) {
        K::SovietB4
    } else if has(&["ml_20", "ml-20", "152mm"]) {
        K::SovietMl20
    } else if has(&["dshk"]) {
        K::SovietDshk
    } else if has(&["53-k", "45mm", "m-42"]) {
        K::SovietM42
    } else if has(&["le_fh18", "lefh", "fh18", "fh 18"]) {
        K::GermanLefh18
    } else if has(&["pak43", "pak_43", "pak 43"]) {
        K::GermanPak43
    } else if has(&["land_mattress", "land mattress"]) {
        K::BritishLandMattress
    } else {
        return None;
    })
}

/// Retail `.rgm` for the Milestone 22 unit, caches, mines, racks and base howitzer.
///
/// USF has no pillbox or MG bunker in the archive (`aef/structures` ships no bunker
/// used by an MP blueprint); its base defense is `aef_mg_nest_aef_base`, already
/// [`UnitArtKind::UsfMgNest`]. The USF tents (`aef_base_building_2/3/4`) and British
/// Platoon/Company posts (`base_01`, `base_02`) are already their own kinds.
fn m22_retail_rgm(kind: UnitArtKind) -> Option<&'static str> {
    use UnitArtKind as K;
    Some(match kind {
        K::GermanJaegerCommand => "data/art/armies/german/soldiers/sniper/sniper.rgm",
        K::FuelCache => "data/art/armies/common/structures/fuel_dump/fuel_dump.rgm",
        K::MunitionsCache => "data/art/armies/common/structures/munitions_dump/munitions_dump.rgm",
        K::TellerMine => "data/art/armies/german/weapons/tellermine_batch/tellermine_batch.rgm",
        K::SMineField => "data/art/armies/german/weapons/s_mine_batch/s_mine_batch.rgm",
        K::MineFieldSign => "data/art/armies/german/structures/mine_field_sign/mine_field_sign.rgm",
        K::UsfWeaponRack => "data/art/armies/aef/structures/aef_weapon_rack/aef_weapon_rack.rgm",
        K::BritishWeaponRackBren => {
            "data/art/armies/british/structures/base_pickup_01/base_pickup_01.rgm"
        }
        K::BritishWeaponRackPiat => {
            "data/art/armies/british/structures/base_pickup_02/base_pickup_02.rgm"
        }
        K::British25Pounder => "data/art/armies/british/weapons/25_pounder/25_pounder.rgm",
        K::GermanStukaPlane => "data/art/armies/german/vehicles/stuka_aircraft/stuka_aircraft.rgm",
        _ => return None,
    })
}

/// Every Milestone 22 kind, in load order.
pub(crate) const M22_RETAIL_KINDS: [UnitArtKind; 10] = [
    UnitArtKind::GermanJaegerCommand,
    UnitArtKind::FuelCache,
    UnitArtKind::MunitionsCache,
    UnitArtKind::TellerMine,
    UnitArtKind::SMineField,
    UnitArtKind::MineFieldSign,
    UnitArtKind::UsfWeaponRack,
    UnitArtKind::BritishWeaponRackBren,
    UnitArtKind::BritishWeaponRackPiat,
    UnitArtKind::British25Pounder,
];

/// Milestone 22 aircraft, loaded beside [`M22_RETAIL_KINDS`] (kept apart: they are
/// vehicles in flight, not ground structures).
pub(crate) const M22_AIRCRAFT_KINDS: [UnitArtKind; 1] = [UnitArtKind::GermanStukaPlane];

/// Retail `.rgm` for the Milestone 55 strike planes, their propeller disc and ordnance.
fn m55_retail_rgm(kind: UnitArtKind) -> Option<&'static str> {
    use UnitArtKind as K;
    Some(match kind {
        K::SovietIl2Plane => {
            "data/art/armies/soviet/vehicles/il2m_sturmovik_aircraft/il2m_sturmovik_aircraft.rgm"
        }
        K::UsfP47Plane => "data/art/armies/aef/vehicles/p47_thunderbolt/p47_thunderbolt.rgm",
        K::BritishTyphoonPlane => {
            "data/art/armies/british/vehicles/hawker_typhoon/hawker_typhoon.rgm"
        }
        K::GermanJu52Plane => {
            "data/art/armies/german/vehicles/ju_52_cargo_aircraft/ju_52_cargo_aircraft.rgm"
        }
        K::AircraftPropeller => "data/art/fx/fx_mesh/fx_props/p47_propeller_00/p47_propeller_00.rgm",
        K::StukaRocketProjectile => "data/art/armies/german/projectiles/stuka_rocket/stuka_rocket.rgm",
        K::P47RocketProjectile => "data/art/armies/aef/projectiles/aef_p47_rocket/aef_p47_rocket.rgm",
        K::AircraftBombProjectile => {
            "data/art/armies/german/projectiles/aircraft_bomb/aircraft_bomb.rgm"
        }
        K::Il2AntiTankBombProjectile => {
            "data/art/armies/soviet/projectiles/il2_anti_tank_bomb/il2_anti_tank_bomb.rgm"
        }
        _ => return None,
    })
}

/// Milestone 55 strike planes, loaded beside [`M22_AIRCRAFT_KINDS`].
pub(crate) const M55_AIRCRAFT_KINDS: [UnitArtKind; 4] = [
    UnitArtKind::SovietIl2Plane,
    UnitArtKind::UsfP47Plane,
    UnitArtKind::BritishTyphoonPlane,
    UnitArtKind::GermanJu52Plane,
];

/// Milestone 55 propeller disc and air-dropped / air-fired ordnance.
pub(crate) const M55_PROJECTILE_KINDS: [UnitArtKind; 5] = [
    UnitArtKind::AircraftPropeller,
    UnitArtKind::StukaRocketProjectile,
    UnitArtKind::P47RocketProjectile,
    UnitArtKind::AircraftBombProjectile,
    UnitArtKind::Il2AntiTankBombProjectile,
];

/// BUG-096: the retail look of one strike plane. `art` is the [`UnitArtKind`] whose
/// meshes [`UnitRenderLibrary`] holds once [`PreloadedUnitArt`] has loaded; the paths are
/// the live-archive files behind it (patch 4.0.24336.0).
///
/// Why the Il-2 looked low-res before: no Il-2 kind existed at all. Every plane the client
/// drew was the Stuka (`aircraft_art` maps the only mission, the smoke run, to it), the
/// directional strikes of BUG-096 had no model, and without an install the plane is the
/// dark box cross of `main.rs`. The retail Il-2M is a 416 KB mesh with a 1.6 MB diffuse
/// and a 2.6 MB normal map: draw it through [`RetailAircraftArt::for_kind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetailAircraftArt {
    /// Sim airframe, `None` for the C-47 paradrop plane (not a strike).
    pub kind: Option<poz2_sim::commanders::directional_air_strikes::AircraftKind>,
    pub art: UnitArtKind,
    pub rgm: &'static str,
    pub diffuse: &'static str,
    /// The Ju 52 ships a diffuse only.
    pub normal: Option<&'static str>,
    /// Ordnance it fires or drops, a kind of [`M55_PROJECTILE_KINDS`].
    pub ordnance: Option<UnitArtKind>,
    /// The spinning-propeller disc texture (`fx/textures`), drawn over the nose.
    pub propeller_texture: &'static str,
    /// Whether retail shows the airframe at all. The He 111 strike
    /// (`tactical_bomber_heinkel_mp`) flies out of sight: its ebps scales the Ju 52
    /// animator by `vertical_scale` 0.0005 onto a 5 cm mesh, so only its shadow, drone
    /// and bombs are seen. Draw no model when this is `false`.
    pub visible: bool,
}

/// Retail propeller-blur texture shared by the single-engine fighters.
pub const RETAIL_PROPELLER_RGT: &str = "data/art/fx/textures/p47_propeller.rgt";
/// Retail propeller-blur texture of the German planes.
pub const RETAIL_HENSCHEL_PROPELLER_RGT: &str = "data/art/fx/textures/henschel_propeller.rgt";

impl RetailAircraftArt {
    /// Every retail airframe the client draws, strike planes first.
    #[cfg(test)] // M58: only the airframe audit lists every plane.
    pub const ALL: [RetailAircraftArt; 6] = [
        Self::IL2,
        Self::STUKA,
        Self::P47,
        Self::TYPHOON,
        Self::JU52,
        Self::C47,
    ];

    pub const IL2: Self = Self {
        kind: Some(poz2_sim::commanders::directional_air_strikes::AircraftKind::Il2),
        art: UnitArtKind::SovietIl2Plane,
        rgm: "data/art/armies/soviet/vehicles/il2m_sturmovik_aircraft/il2m_sturmovik_aircraft.rgm",
        diffuse: "data/art/armies/soviet/vehicles/il2m_sturmovik_aircraft/il2m_sturmovik_aircraft_dif.rgt",
        normal: Some("data/art/armies/soviet/vehicles/il2m_sturmovik_aircraft/il2m_sturmovik_aircraft_nrm.rgt"),
        ordnance: Some(UnitArtKind::Il2AntiTankBombProjectile),
        propeller_texture: RETAIL_PROPELLER_RGT,
        visible: true,
    };
    pub const STUKA: Self = Self {
        kind: Some(poz2_sim::commanders::directional_air_strikes::AircraftKind::Stuka),
        art: UnitArtKind::GermanStukaPlane,
        rgm: "data/art/armies/german/vehicles/stuka_aircraft/stuka_aircraft.rgm",
        diffuse: "data/art/armies/german/vehicles/stuka_aircraft/stuka_aircraft_dif.rgt",
        normal: Some("data/art/armies/german/vehicles/stuka_aircraft/stuka_aircraft_nrm.rgt"),
        ordnance: Some(UnitArtKind::StukaRocketProjectile),
        propeller_texture: RETAIL_HENSCHEL_PROPELLER_RGT,
        visible: true,
    };
    pub const P47: Self = Self {
        kind: Some(poz2_sim::commanders::directional_air_strikes::AircraftKind::P47),
        art: UnitArtKind::UsfP47Plane,
        rgm: "data/art/armies/aef/vehicles/p47_thunderbolt/p47_thunderbolt.rgm",
        diffuse: "data/art/armies/aef/vehicles/p47_thunderbolt/p47_thunderbolt_dif.rgt",
        normal: Some("data/art/armies/aef/vehicles/p47_thunderbolt/p47_thunderbolt_nrm.rgt"),
        ordnance: Some(UnitArtKind::P47RocketProjectile),
        propeller_texture: RETAIL_PROPELLER_RGT,
        visible: true,
    };
    pub const TYPHOON: Self = Self {
        kind: Some(poz2_sim::commanders::directional_air_strikes::AircraftKind::Typhoon),
        art: UnitArtKind::BritishTyphoonPlane,
        rgm: "data/art/armies/british/vehicles/hawker_typhoon/hawker_typhoon.rgm",
        diffuse: "data/art/armies/british/vehicles/hawker_typhoon/hawker_typhoon_dif.rgt",
        normal: Some("data/art/armies/british/vehicles/hawker_typhoon/hawker_typhoon_nrm.rgt"),
        ordnance: Some(UnitArtKind::P47RocketProjectile),
        propeller_texture: RETAIL_PROPELLER_RGT,
        visible: true,
    };
    /// The He 111 strike: retail `tactical_bomber_heinkel_mp` animates the Ju 52, out of
    /// sight ([`RetailAircraftArt::visible`]).
    pub const JU52: Self = Self {
        kind: Some(poz2_sim::commanders::directional_air_strikes::AircraftKind::Heinkel),
        art: UnitArtKind::GermanJu52Plane,
        rgm: "data/art/armies/german/vehicles/ju_52_cargo_aircraft/ju_52_cargo_aircraft.rgm",
        diffuse: "data/art/armies/german/vehicles/ju_52_cargo_aircraft/ju_52_cargo_aircraft_dif.rgt",
        normal: None,
        ordnance: Some(UnitArtKind::AircraftBombProjectile),
        propeller_texture: RETAIL_HENSCHEL_PROPELLER_RGT,
        visible: false,
    };
    #[cfg(test)] // M58: only the airframe audit lists every plane.
    pub const C47: Self = Self {
        kind: None,
        art: UnitArtKind::UsfC47Plane,
        rgm: "data/art/armies/aef/vehicles/c47_douglas/c47_douglas.rgm",
        diffuse: "data/art/armies/aef/vehicles/c47_douglas/c47_douglas_dif.rgt",
        normal: Some("data/art/armies/aef/vehicles/c47_douglas/c47_douglas_nrm.rgt"),
        ordnance: None,
        propeller_texture: RETAIL_PROPELLER_RGT,
        visible: true,
    };

    /// The airframe that flies a directional strike (`ActiveDirectionalStrike::aircraft_kind`).
    pub fn for_kind(kind: poz2_sim::commanders::directional_air_strikes::AircraftKind) -> Self {
        use poz2_sim::commanders::directional_air_strikes::AircraftKind as A;
        match kind {
            A::Il2 => Self::IL2,
            A::Stuka => Self::STUKA,
            A::P47 => Self::P47,
            A::Typhoon => Self::TYPHOON,
            A::Heinkel => Self::JU52,
        }
    }

    /// The airframe behind a retail ability, ebps or display name (`il-2_sturmovik_*`,
    /// `stuka_smoke_bomb`, "P-47 Rocket Strafe", `tactical_bomber_heinkel_mp`, ...).
    #[cfg(test)] // M58: only the airframe audit lists every plane.
    pub fn for_name(name: &str) -> Option<Self> {
        let n = name.to_ascii_lowercase();
        let has = |keys: &[&str]| keys.iter().any(|k| n.contains(k));
        Some(if has(&["il-2", "il2", "sturmovik"]) {
            Self::IL2
        } else if has(&["p-47", "p47", "thunderbolt"]) {
            Self::P47
        } else if has(&["typhoon"]) {
            Self::TYPHOON
        } else if has(&["heinkel", "he 111", "he-111", "tactical_bomber", "ju_52", "ju 52", "ju-52"]) {
            Self::JU52
        } else if has(&["c-47", "c47", "skytrain", "paradrop", "para_drop"]) {
            Self::C47
        } else if has(&["stuka", "ju 87", "ju-87", "ju87"]) {
            Self::STUKA
        } else {
            return None;
        })
    }

    /// The airframe drawn for a [`UnitArtKind`] plane.
    #[cfg(test)] // M58: only the airframe audit lists every plane.
    pub fn for_art(art: UnitArtKind) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.art == art)
    }
}

/// Retail `jaeger_officer_mp` `ui_ext/skin_summer`; `skin_pack_override` swaps the
/// sniper body's diffuse for `sniper/skins/jeagar_summer/sniper_dif`.
const JAEGER_SKIN_PACK: &str = "jeagar_summer";

/// The skin pack a soldier kind's `ebps` names in `ui_ext/skin_summer`: without it the
/// soldier wears the plain body's uniform (M73: the Assault Section looked like a stock
/// Infantry Section, the Raid Section like the sniper, the Cavalry like Riflemen).
pub(crate) fn retail_skin_pack(kind: UnitArtKind) -> Option<&'static str> {
    Some(match kind {
        UnitArtKind::GermanJaegerCommand => JAEGER_SKIN_PACK,
        UnitArtKind::BritishAssaultSection => "assault_summer",
        UnitArtKind::BritishRaidSection | UnitArtKind::BritishOfficerGuard => "raid_summer",
        UnitArtKind::UsfCavalryRifleman => "cavalry_summer",
        _ => return None,
    })
}

/// Jaeger Command Squad by sbps (`jaeger_officer_squad_mp`) or display name.
/// OKW's Jaeger Light Infantry and Grenadiers with the Jaeger G43 package are not it.
fn is_jaeger_command(name_lc: &str) -> bool {
    name_lc.contains("jaeger_officer")
        || name_lc.contains("jaeger_command")
        || (["jaeger", "jäger", "jager"]
            .iter()
            .any(|j| name_lc.contains(j))
            && ["command", "officer"].iter().any(|c| name_lc.contains(c)))
}

/// Apply a retail `ebps` skin pack (`skin_pack_override`): each diffuse
/// `<dir>/<file>` becomes `<dir>/skins/<pack>/<file>` where the archive has that file.
/// The base normal map is kept (skin packs ship only `_dif`). Returns materials swapped.
fn apply_skin_pack(vfs: &Vfs, model: &mut RgmModel, pack: &str) -> usize {
    let mut swapped = 0;
    for mat in model.materials.values_mut() {
        let Some(dif) = mat.diffuse_tex.clone() else {
            continue;
        };
        let Some(cut) = dif.rfind(['\\', '/']) else {
            continue;
        };
        let skinned = format!("{}\\skins\\{pack}\\{}", &dif[..cut], &dif[cut + 1..]);
        if BlueprintArtIndex::resolve_rgt_path(vfs, &skinned).is_none() {
            continue;
        }
        if mat.normal_tex.is_none() {
            mat.normal_tex = mat.sibling_tex("nrm");
        }
        mat.diffuse_tex = Some(skinned);
        swapped += 1;
    }
    swapped
}

/// Retail `.rgm` for the Milestone 20 base fortification pieces.
fn m20_retail_rgm(kind: UnitArtKind) -> Option<&'static str> {
    use UnitArtKind as K;
    Some(match kind {
        K::UsfBaseSandbagWall => {
            "data/art/armies/aef/structures/aef_sandbagwall/aef_sandbagwall.rgm"
        }
        K::OkwHqSandbagFence => {
            "data/art/armies/west_german/structures/sandbag_fence/sandbag_fence.rgm"
        }
        K::OkwHqSandbag01 => {
            "data/art/armies/west_german/structures/west_german_command_post_sandbag_01/west_german_command_post_sandbag_01.rgm"
        }
        K::OkwHqSandbag02 => {
            "data/art/armies/west_german/structures/west_german_command_post_sandbag_02/west_german_command_post_sandbag_02.rgm"
        }
        _ => return None,
    })
}

/// Every Milestone 20 base fortification kind, in load order.
pub(crate) const M20_RETAIL_KINDS: [UnitArtKind; 4] = [
    UnitArtKind::UsfBaseSandbagWall,
    UnitArtKind::OkwHqSandbagFence,
    UnitArtKind::OkwHqSandbag01,
    UnitArtKind::OkwHqSandbag02,
];

/// Retail `.rgm` for the Milestone 18 paradrop, base-defense, beacon and crew art.
/// (Retail rubble heaps such as `brick_rubble_pile` keep their geometry in `PANM` panels
/// this loader does not read, so ruins are built from primitives in `main.rs`.)
fn m18_retail_rgm(kind: UnitArtKind) -> Option<&'static str> {
    use UnitArtKind as K;
    Some(match kind {
        K::UsfC47Plane => "data/art/armies/aef/vehicles/c47_douglas/c47_douglas.rgm",
        K::UsfParachute => "data/art/armies/aef/props/parachute/parachute.rgm",
        K::OkwBaseFlak => {
            "data/art/armies/west_german/structures/flak_gun_emplacement/flak_gun_emplacement.rgm"
        }
        K::UsfRadioBeacon => {
            "data/art/armies/aef/props/usf_pathfinder_beacon/usf_pathfinder_beacon.rgm"
        }
        K::UsfVehicleCrew => "data/art/armies/aef/soldiers/vehicle_crew/vehicle_crew.rgm",
        _ => return None,
    })
}

/// Every Milestone 18 kind, in load order.
pub(crate) const M18_RETAIL_KINDS: [UnitArtKind; 5] = [
    UnitArtKind::UsfC47Plane,
    UnitArtKind::UsfParachute,
    UnitArtKind::OkwBaseFlak,
    UnitArtKind::UsfRadioBeacon,
    UnitArtKind::UsfVehicleCrew,
];

/// Retail `.rgm` for the building-spawned attendant medics.
fn attendant_retail_rgm(kind: UnitArtKind) -> Option<&'static str> {
    Some(match kind {
        UnitArtKind::SovietMedic => "data/art/armies/soviet/soldiers/medic/medic.rgm",
        UnitArtKind::GermanMedic => "data/art/armies/german/soldiers/medic/medic.rgm",
        UnitArtKind::UsfMedic => "data/art/armies/aef/soldiers/medic/medic.rgm",
        UnitArtKind::BritishMedic => "data/art/armies/british/soldiers/medic/medic.rgm",
        _ => return None,
    })
}

/// Every attendant medic kind, in load order.
pub(crate) const ATTENDANT_MEDIC_KINDS: [UnitArtKind; 4] = [
    UnitArtKind::SovietMedic,
    UnitArtKind::GermanMedic,
    UnitArtKind::UsfMedic,
    UnitArtKind::BritishMedic,
];

/// Retail `.rgm` for the Milestone 15 roster units (Wehrmacht, OKW and USF tech trees).
/// `None` for every other kind.
fn roster_retail_rgm(kind: UnitArtKind) -> Option<&'static str> {
    use UnitArtKind as K;
    Some(match kind {
        K::GermanOstwind => {
            "data/art/armies/german/vehicles/ostwind_flak_panzer/ostwind_flak_panzer.rgm"
        }
        K::GermanBrummbar => "data/art/armies/german/vehicles/brummbar/brummbar.rgm",
        K::GermanHmgCrew => "data/art/armies/german/soldiers/hmg/hmg.rgm",
        K::GermanMortarCrew => "data/art/armies/german/soldiers/mortar/mortar.rgm",
        K::GermanAtCrew => "data/art/armies/german/soldiers/at_gun/at_gun.rgm",
        K::OkwKubelwagen => "data/art/armies/west_german/vehicles/kubelwagen/kubelwagen.rgm",
        K::OkwLuchs => {
            "data/art/armies/west_german/vehicles/panzer_ii_luchs_sdkfz_123/panzer_ii_luchs_sdkfz_123.rgm"
        }
        K::OkwPuma => "data/art/armies/west_german/vehicles/puma_sdkfz_234/puma_sdkfz_234.rgm",
        K::OkwWalkingStuka => {
            "data/art/armies/west_german/vehicles/halftrack_sdkfz_251/halftrack_sdkfz_251.rgm"
        }
        K::OkwJagdpanzer => {
            "data/art/armies/west_german/vehicles/jagdpanzer_iv_sdkfz_162/jagdpanzer_iv_sdkfz_162.rgm"
        }
        K::OkwFlakHalftrack => {
            "data/art/armies/west_german/vehicles/halftrack_sdkfz_251_flak/halftrack_sdkfz_251_flak.rgm"
        }
        K::OkwIrHalftrack => {
            "data/art/armies/west_german/vehicles/halftrack_sdkfz_251_infrared/halftrack_sdkfz_251_infrared.rgm"
        }
        K::OkwLeIg18 => {
            "data/art/armies/west_german/weapons/le_ig_18_inf_support_gun/le_ig_18_inf_support_gun.rgm"
        }
        K::UsfWc54Ambulance => {
            "data/art/armies/aef/vehicles/dodge_wc54_ambulance/dodge_wc54_ambulance.rgm"
        }
        K::UsfM20 => "data/art/armies/aef/vehicles/m20_utility_car/m20_utility_car.rgm",
        K::UsfStuart => "data/art/armies/aef/vehicles/m5a1_stuart/m5a1_stuart.rgm",
        K::UsfM15a1 => "data/art/armies/aef/vehicles/m15a1_aa_halftrack/m15a1_aa_halftrack.rgm",
        K::UsfM8a1 => "data/art/armies/aef/vehicles/m8a1_hmc/m8a1_hmc.rgm",
        K::UsfM36 => "data/art/armies/aef/vehicles/m36_tank_destroyer/m36_tank_destroyer.rgm",
        K::UsfPackHowitzer => {
            "data/art/armies/aef/weapons/m1_75mm_pack_howitzer/m1_75mm_pack_howitzer.rgm"
        }
        K::UsfMortar81 => "data/art/armies/aef/weapons/m1_81mm_mortar/m1_81mm_mortar.rgm",
        K::UsfLieutenant => "data/art/armies/aef/soldiers/lieutenant/lieutenant.rgm",
        K::SovietCommissar => "data/art/armies/soviet/soldiers/cossack_officer/cossack_officer.rgm",
        K::UsfCaptain => "data/art/armies/aef/soldiers/captain/captain.rgm",
        K::UsfMajor => "data/art/armies/aef/soldiers/major/major.rgm",
        K::UsfMgCrew => "data/art/armies/aef/soldiers/mg_crew/mg_crew.rgm",
        K::UsfMortarCrew => "data/art/armies/aef/soldiers/mortar_crew/mortar_crew.rgm",
        _ => return None,
    })
}

/// Every Milestone 15 roster kind, in load order.
pub(crate) const ROSTER_RETAIL_KINDS: [UnitArtKind; 27] = [
    UnitArtKind::GermanOstwind,
    UnitArtKind::GermanBrummbar,
    UnitArtKind::GermanHmgCrew,
    UnitArtKind::GermanMortarCrew,
    UnitArtKind::GermanAtCrew,
    UnitArtKind::OkwKubelwagen,
    UnitArtKind::OkwLuchs,
    UnitArtKind::OkwPuma,
    UnitArtKind::OkwWalkingStuka,
    UnitArtKind::OkwJagdpanzer,
    UnitArtKind::OkwFlakHalftrack,
    UnitArtKind::OkwIrHalftrack,
    UnitArtKind::OkwLeIg18,
    UnitArtKind::UsfWc54Ambulance,
    UnitArtKind::UsfM20,
    UnitArtKind::UsfStuart,
    UnitArtKind::UsfM15a1,
    UnitArtKind::UsfM8a1,
    UnitArtKind::UsfM36,
    UnitArtKind::UsfPackHowitzer,
    UnitArtKind::UsfMortar81,
    UnitArtKind::UsfLieutenant,
    UnitArtKind::UsfCaptain,
    UnitArtKind::UsfMajor,
    UnitArtKind::UsfMgCrew,
    UnitArtKind::UsfMortarCrew,
    UnitArtKind::SovietCommissar,
];

/// Vehicle, officer and crew bodies named by a retail roster squad (display name or sbps,
/// lowercased). Runs before the role defaults so a Luchs is not a Panzer IV and a
/// Lieutenant is not a Paratrooper.
fn roster_squad_kind(faction: ArtFaction, role: SquadRole, name: &str) -> Option<UnitArtKind> {
    use UnitArtKind as K;
    let has = |needles: &[&str]| needles.iter().any(|n| name.contains(n));
    match faction {
        ArtFaction::German if foot_role(role) && is_jaeger_command(name) => {
            Some(K::GermanJaegerCommand)
        }
        ArtFaction::German => match role {
            SquadRole::LightTank if has(&["ostwind", "flakpanzer"]) => Some(K::GermanOstwind),
            SquadRole::AssaultGun if has(&["brumm", "sturmpanzer"]) => Some(K::GermanBrummbar),
            SquadRole::MachineGun => Some(K::GermanHmgCrew),
            SquadRole::Mortar => Some(K::GermanMortarCrew),
            SquadRole::AtGun => Some(K::GermanAtCrew),
            _ => None,
        },
        ArtFaction::Okw => match role {
            SquadRole::ScoutVehicle if has(&["puma", "234"]) => Some(K::OkwPuma),
            SquadRole::ScoutVehicle if has(&["kubel", "kübel"]) => Some(K::OkwKubelwagen),
            SquadRole::LightTank if has(&["luchs"]) => Some(K::OkwLuchs),
            SquadRole::RocketArtillery if has(&["stuka", "wurfrahmen"]) => Some(K::OkwWalkingStuka),
            SquadRole::AssaultGun if has(&["jagdpanzer"]) => Some(K::OkwJagdpanzer),
            SquadRole::Halftrack if has(&["flak"]) => Some(K::OkwFlakHalftrack),
            SquadRole::Halftrack if has(&["infrared", "ir_searchlight"]) => Some(K::OkwIrHalftrack),
            _ => None,
        },
        // Dismounted US crews and the Dodge ambulance's medics walk in their own retail bodies.
        ArtFaction::Aef if has(&["vehicle_crew"]) => Some(K::UsfVehicleCrew),
        ArtFaction::Aef if has(&["usf_medic", "medic_squad"]) => Some(K::UsfMedic),
        ArtFaction::Aef => match role {
            SquadRole::Halftrack if has(&["ambulance", "wc54", "wc51"]) => {
                Some(K::UsfWc54Ambulance)
            }
            SquadRole::Halftrack if has(&["m15", " aa "]) => Some(K::UsfM15a1),
            SquadRole::ScoutVehicle if has(&["m20", "utility"]) => Some(K::UsfM20),
            SquadRole::LightTank if has(&["stuart", "m5a1"]) => Some(K::UsfStuart),
            SquadRole::TankDestroyer if has(&["m36", "jackson"]) => Some(K::UsfM36),
            SquadRole::AssaultGun if has(&["m8a1", "howitzer motor"]) => Some(K::UsfM8a1),
            SquadRole::EliteInfantry if has(&["lieutenant"]) => Some(K::UsfLieutenant),
            SquadRole::EliteInfantry if has(&["captain"]) => Some(K::UsfCaptain),
            SquadRole::EliteInfantry if has(&["major"]) => Some(K::UsfMajor),
            SquadRole::MachineGun => Some(K::UsfMgCrew),
            SquadRole::Mortar if !has(&["howitzer"]) => Some(K::UsfMortarCrew),
            _ => None,
        },
        // BUG-176: both Commissar squads (`commissar_squad_mp`, display "Commissar Squad",
        // and the commander's `commissar_commander_squad_mp`) are EliteInfantry, which
        // otherwise falls to the Penal body.
        ArtFaction::Soviet if foot_role(role) && has(&["commissar"]) => Some(K::SovietCommissar),
        ArtFaction::Soviet | ArtFaction::British => None,
    }
}

/// Faction archive code (`soviet`, `german`, `aef`, `west_german`, `british`).
/// Kept as a string at this layer so mesh selection does not depend on `Faction`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArtFaction {
    Soviet,
    German,
    Aef,
    Okw,
    British,
}

impl ArtFaction {
    fn from_code(faction_code: &str) -> Self {
        match faction_code.trim().to_ascii_lowercase().as_str() {
            "soviet" => Self::Soviet,
            "aef" => Self::Aef,
            "west_german" => Self::Okw,
            "british" => Self::British,
            _ => Self::German,
        }
    }

    fn is_heavy_tank_name(self, display_name: &str) -> bool {
        match self {
            // Same predicate as `for_squad_named`, so the legacy team path stays identical.
            Self::Soviet => display_name.contains("IS-2"),
            Self::German => has_ascii_ignore_case(display_name, "tiger"),
            Self::Aef => has_ascii_ignore_case(display_name, "pershing"),
            Self::Okw => {
                has_ascii_ignore_case(display_name, "tiger")
                    || has_ascii_ignore_case(display_name, "konig")
                    || display_name.to_lowercase().contains("könig")
            }
            Self::British => has_ascii_ignore_case(display_name, "churchill"),
        }
    }

    fn infantry(self) -> UnitArtKind {
        match self {
            Self::Soviet => UnitArtKind::SovietInfantry,
            Self::German => UnitArtKind::GermanInfantry,
            Self::Aef => UnitArtKind::UsfInfantry,
            Self::Okw => UnitArtKind::OkwInfantry,
            Self::British => UnitArtKind::BritishInfantry,
        }
    }

    fn engineer(self) -> UnitArtKind {
        match self {
            Self::Soviet => UnitArtKind::SovietEngineer,
            Self::German => UnitArtKind::GermanPioneer,
            Self::Aef => UnitArtKind::UsfRearEchelon,
            Self::Okw => UnitArtKind::OkwSturmpioneer,
            Self::British => UnitArtKind::BritishEngineer,
        }
    }

    fn tank(self) -> UnitArtKind {
        match self {
            Self::Soviet => UnitArtKind::SovietTank,
            Self::German => UnitArtKind::GermanTank,
            Self::Aef => UnitArtKind::UsfTank,
            Self::Okw => UnitArtKind::OkwTank,
            Self::British => UnitArtKind::BritishTank,
        }
    }

    fn tank_named(self, display_name: &str) -> UnitArtKind {
        if self == Self::Soviet && has_ascii_ignore_case(display_name, "t-34/85") {
            UnitArtKind::SovietTank85
        } else {
            self.tank()
        }
    }

    fn heavy_tank(self) -> UnitArtKind {
        match self {
            Self::Soviet => UnitArtKind::SovietHeavyTank,
            Self::German => UnitArtKind::GermanHeavyTank,
            Self::Aef => UnitArtKind::UsfHeavyTank,
            Self::Okw => UnitArtKind::OkwHeavyTank,
            Self::British => UnitArtKind::BritishHeavyTank,
        }
    }

    fn hmg(self) -> UnitArtKind {
        match self {
            Self::Soviet => UnitArtKind::SovietHmgGun,
            Self::German => UnitArtKind::GermanHmgGun,
            Self::Aef => UnitArtKind::UsfHmgGun,
            Self::Okw => UnitArtKind::OkwHmgGun,
            Self::British => UnitArtKind::BritishHmgGun,
        }
    }

    fn at_gun(self) -> UnitArtKind {
        match self {
            Self::Soviet => UnitArtKind::SovietAtGun,
            Self::German => UnitArtKind::GermanAtGun,
            Self::Aef => UnitArtKind::UsfAtGun,
            Self::Okw => UnitArtKind::OkwAtGun,
            Self::British => UnitArtKind::BritishAtGun,
        }
    }

    fn building(self, kind: BuildingKind) -> UnitArtKind {
        match (self, kind) {
            (Self::Soviet, BuildingKind::Hq) => UnitArtKind::SovietHq,
            (Self::Soviet, BuildingKind::BaseBunker) => UnitArtKind::SovietBunker,
            (Self::Soviet, BuildingKind::Barracks) => UnitArtKind::SovietBuilding1,
            (Self::Soviet, BuildingKind::SupportDepot) => UnitArtKind::SovietBuilding2,
            (Self::Soviet, BuildingKind::MotorPool) => UnitArtKind::SovietMotorPool,
            (Self::Soviet, BuildingKind::TankDepot) => UnitArtKind::SovietTankDepot,

            (Self::German, BuildingKind::Hq) => UnitArtKind::GermanHq,
            (Self::German, BuildingKind::BaseBunker) => UnitArtKind::GermanBunker,
            (Self::German, BuildingKind::Barracks) => UnitArtKind::GermanBuilding1,
            (Self::German, BuildingKind::SupportDepot) => UnitArtKind::GermanBuilding2,
            (Self::German, BuildingKind::MotorPool) => UnitArtKind::GermanMotorPool,
            (Self::German, BuildingKind::TankDepot) => UnitArtKind::GermanTankDepot,

            // Retail `rifle_command_mp` (unit type `hq`) animates `aef_base_building_1`.
            // The base defenses beside it are `aef_mg_nest_aef_base` (`aef_mg_nest`), not tents.
            (Self::Aef, BuildingKind::Hq) => UnitArtKind::UsfBuilding1,
            (Self::Aef, BuildingKind::BaseBunker) => UnitArtKind::UsfMgNest,
            (Self::Aef, BuildingKind::Barracks) => UnitArtKind::UsfBuilding3,
            // Retail: Lieutenant's Platoon Command Post (`armored_rifle_command_mp`) is
            // `aef_base_building_3`, Captain's Company Command Post (`company_weapons_pool_mp`)
            // is `_2`, and Major's Battalion Command Post (`armor_command_mp`) is `_4`.
            // USF has no fourth tier, so `TankDepot` shares the Battalion post.
            (Self::Aef, BuildingKind::SupportDepot) => UnitArtKind::UsfBuilding2,
            (Self::Aef, BuildingKind::MotorPool | BuildingKind::TankDepot) => {
                UnitArtKind::UsfTankDepot
            }

            // Retail `west_german_hq_mp` animates `west_german_command_post` (the sWS truck HQ).
            // Axis starting bunkers (`axis_bunker_starting_position_mp`) are `base_defense`.
            (Self::Okw, BuildingKind::Hq) => UnitArtKind::OkwHq,
            (Self::Okw, BuildingKind::BaseBunker) => UnitArtKind::GermanBunker,
            (Self::Okw, BuildingKind::Barracks) => UnitArtKind::OkwBuilding1,
            (Self::Okw, BuildingKind::SupportDepot) => UnitArtKind::OkwTankDepot,
            (Self::Okw, BuildingKind::MotorPool) => UnitArtKind::OkwBuilding2,
            (Self::Okw, BuildingKind::TankDepot) => UnitArtKind::OkwBuilding2,

            // HQ is `base_hq`. Platoon research raises Barracks and Support Depot beside
            // the HQ; both use the Platoon Command Post. Company research raises Motor
            // Pool and Tank Depot; both use the Company Command Post, not the forward assembly.
            (Self::British, BuildingKind::Hq) => UnitArtKind::BritishHq,
            // Retail `british_bunker_starting_position_mp` animates `pit_mg`.
            (Self::British, BuildingKind::BaseBunker) => UnitArtKind::BritishMgPit,
            (Self::British, BuildingKind::Barracks | BuildingKind::SupportDepot) => {
                UnitArtKind::BritishBuilding1
            }
            (Self::British, BuildingKind::MotorPool | BuildingKind::TankDepot) => {
                UnitArtKind::BritishBuilding2
            }
        }
    }
}

fn has_ascii_ignore_case(haystack: &str, needle: &str) -> bool {
    haystack.to_ascii_lowercase().contains(needle)
}

/// M75 (BUG-429): strips of `mp_trench_02` a finished, healthy slit trench shows: the dug
/// trench (`Trench_02_Base`), its timber-revetted lip (`Trench_02_fullhealth`) and the
/// sandbags on it. Its `.rgo` gates the rest (the build scaffold, two damage states, the
/// shot-up sandbags) on health ranges the healthy-structure rule cannot read, so all seven
/// used to draw on top of one another.
pub(crate) fn slit_trench_strip_shown(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "trench_02_base" | "trench_02_fullhealth" | "sandbags_fullhealth"
    )
}

/// The material key of [`add_trench_interior`]'s sunken floor.
pub(crate) const TRENCH_INTERIOR_MATERIAL: &str = "m75_trench_interior";
/// Height (m) the trench's dark interior is drawn at over the ground it is cut into.
pub(crate) const TRENCH_INTERIOR_LIFT_M: f32 = 0.025;
/// Model-space depth (m) below which a trench triangle is part of the dug interior.
const TRENCH_INTERIOR_BELOW_M: f32 = -0.2;

/// M75 (BUG-429): the slit trench is dug 1.5 m into the ground, which the flat terrain
/// covers. Its below-ground triangles (floor and walls), laid flat just over the ground in
/// near-black earth, show the trench's own outline as a dark recess inside its lip.
pub(crate) fn add_trench_interior(model: &mut RgmModel) {
    let mut sub = poz2_art::RgmSubmesh {
        name: "m75_trench_interior".into(),
        group_name: "m75".into(),
        material_name: TRENCH_INTERIOR_MATERIAL.into(),
        part_kind: poz2_art::MeshPartKind::Body,
        pivot: [0.0; 3],
        positions: Vec::new(),
        normals: Vec::new(),
        uvs: Vec::new(),
        uvs1: Vec::new(),
        own_share: Vec::new(),
        indices: Vec::new(),
        joint_indices: Vec::new(),
        joint_weights: Vec::new(),
        bone_palette: Vec::new(),
    };
    for src in &model.submeshes {
        for t in src.indices.as_chunks::<3>().0 {
            let corners = [t[0], t[1], t[2]].map(|i| src.positions[i as usize]);
            if corners.iter().any(|p| p[1] + src.pivot[1] > TRENCH_INTERIOR_BELOW_M) {
                continue;
            }
            // Flattened, every triangle faces up (wound for +Y).
            let flat = corners.map(|p| [p[0] + src.pivot[0], TRENCH_INTERIOR_LIFT_M, p[2] + src.pivot[2]]);
            let (a, b, c) = (Vec3::from(flat[0]), Vec3::from(flat[1]), Vec3::from(flat[2]));
            let up = (b - a).cross(c - a).y;
            if up.abs() < 1e-6 {
                continue;
            }
            let base = sub.positions.len() as u32;
            let order = if up > 0.0 { [0, 1, 2] } else { [0, 2, 1] };
            for k in order {
                sub.positions.push(flat[k]);
                sub.normals.push([0.0, 1.0, 0.0]);
                sub.uvs.push([0.0, 0.0]);
            }
            sub.indices.extend([base, base + 1, base + 2]);
        }
    }
    if sub.indices.is_empty() {
        return;
    }
    model.materials.insert(
        TRENCH_INTERIOR_MATERIAL.into(),
        poz2_art::RgmMaterial { name: TRENCH_INTERIOR_MATERIAL.into(), ..Default::default() },
    );
    model.submeshes.push(sub);
}

/// Shadowed, damp earth: near black, fully rough, so the recess reads as depth.
pub(crate) fn trench_interior_material() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::srgb(0.045, 0.036, 0.028),
        perceptual_roughness: 1.0,
        reflectance: 0.04,
        ..default()
    }
}

/// Retail `.rgm` for the British pieces this milestone audits.
/// `None` for every other kind (those paths stay in the load table).
fn british_retail_rgm(kind: UnitArtKind) -> Option<&'static str> {
    Some(match kind {
        UnitArtKind::BritishHq => "data/art/armies/british/structures/base_hq/base_hq.rgm",
        // Platoon Command Post (`british_building_1_mp`).
        UnitArtKind::BritishBuilding1 => "data/art/armies/british/structures/base_01/base_01.rgm",
        // Company Command Post (`british_building_2_mp`). Not the forward assembly.
        UnitArtKind::BritishBuilding2 | UnitArtKind::BritishTankDepot => {
            "data/art/armies/british/structures/base_02/base_02.rgm"
        }
        UnitArtKind::BritishBofors => "data/art/armies/british/weapons/bofors/bofors.rgm",
        UnitArtKind::BritishSeventeenPounder => {
            "data/art/armies/british/weapons/17_pounder/17_pounder.rgm"
        }
        // Ambient slit-trench entity. The building ebp points at the Soviet mortar pit;
        // that mesh is the pit JD said is not the Tommy trench.
        UnitArtKind::BritishSlitTrench => {
            "data/art/environment/objects/defenses/trenches/mp_trench_02/mp_trench_02.rgm"
        }
        UnitArtKind::BritishCommando => "data/art/armies/british/soldiers/commando/commando.rgm",
        UnitArtKind::BritishSten => "data/art/armies/british/weapons/smg_mk2_sten/smg_mk2_sten.rgm",
        _ => return None,
    })
}

fn foot_role(role: SquadRole) -> bool {
    matches!(
        role,
        SquadRole::Pioneer | SquadRole::LineInfantry | SquadRole::EliteInfantry | SquadRole::Sniper
    )
}

/// Squads whose display name (including an installed package suffix) picks a
/// body other than the role default. Weapon choice then follows `rifle_for_infantry`.
fn squad_weapon_variant(faction: ArtFaction, role: SquadRole, name: &str) -> Option<UnitArtKind> {
    let flame = name.contains("flame") || name.contains("roks") || name.contains("lifebuoy");
    let sweep = name.contains("sweep") || name.contains("detector");
    let ptrs = name.contains("ptrs");
    let dp28 = name.contains("dp-28") || name.contains("dp28");
    let lmg42 = name.contains("lmg42") || name.contains("lmg 42") || name.contains("mg42");
    let schreck = name.contains("schreck");
    let bazooka = name.contains("bazooka");
    let bar = name.contains("(bar)") || name.contains(" bar");
    let stg = name.contains("stg44") || name.contains("stg 44") || name.contains("mp44");
    let bren = name.contains("bren");
    let piat = name.contains("piat");
    let m1919 = name.contains("1919");
    let mg34 = name.contains("mg34") || name.contains("mg 34");

    match faction {
        ArtFaction::Soviet => {
            if name.contains("shock")
                && matches!(role, SquadRole::LineInfantry | SquadRole::EliteInfantry)
            {
                return Some(UnitArtKind::SovietShock);
            }
            if name.contains("guard")
                && matches!(role, SquadRole::LineInfantry | SquadRole::EliteInfantry)
            {
                return Some(if dp28 {
                    UnitArtKind::SovietGuardsDp28
                } else {
                    UnitArtKind::SovietGuards
                });
            }
            if ptrs && matches!(role, SquadRole::LineInfantry | SquadRole::EliteInfantry) {
                return Some(UnitArtKind::SovietPtrsPenal);
            }
            if dp28 && matches!(role, SquadRole::LineInfantry | SquadRole::EliteInfantry) {
                return Some(UnitArtKind::SovietDp28Squad);
            }
            if role == SquadRole::Pioneer {
                if flame {
                    return Some(UnitArtKind::SovietEngineerFlame);
                }
                if sweep {
                    return Some(UnitArtKind::SovietEngineerSweep);
                }
            }
            None
        }
        ArtFaction::German => {
            if role == SquadRole::LineInfantry && lmg42 {
                return Some(UnitArtKind::GermanGrenadierLmg);
            }
            if role == SquadRole::EliteInfantry && schreck {
                return Some(UnitArtKind::GermanPanzerSchreck);
            }
            if role == SquadRole::Pioneer {
                if flame {
                    return Some(UnitArtKind::GermanPioneerFlame);
                }
                if sweep {
                    return Some(UnitArtKind::GermanPioneerSweep);
                }
            }
            None
        }
        ArtFaction::Aef => {
            if foot_role(role) && name.contains("ranger") {
                return Some(UnitArtKind::UsfRanger);
            }
            if foot_role(role) && (name.contains("paratroop") || name.contains("airborne")) {
                return Some(if m1919 {
                    UnitArtKind::UsfParatrooperLmg
                } else {
                    UnitArtKind::UsfParatrooper
                });
            }
            if foot_role(role) && name.contains("pathfinder") {
                return Some(UnitArtKind::UsfPathfinder);
            }
            if role == SquadRole::LineInfantry && bar {
                return Some(UnitArtKind::UsfRifleBar);
            }
            if role == SquadRole::LineInfantry && bazooka {
                return Some(UnitArtKind::UsfRifleBazooka);
            }
            if role == SquadRole::Pioneer {
                if bazooka {
                    return Some(UnitArtKind::UsfRearBazooka);
                }
                if flame {
                    return Some(UnitArtKind::UsfRearFlame);
                }
                if sweep {
                    return Some(UnitArtKind::UsfRearSweep);
                }
            }
            None
        }
        ArtFaction::Okw => {
            if foot_role(role) && name.contains("fallschirm") {
                return Some(UnitArtKind::OkwFallschirm);
            }
            if foot_role(role) && name.contains("ober") {
                return Some(if mg34 {
                    UnitArtKind::OkwOberMg34
                } else {
                    UnitArtKind::OkwOber
                });
            }
            if role == SquadRole::LineInfantry && stg {
                return Some(UnitArtKind::OkwVolksStg);
            }
            if role == SquadRole::Pioneer {
                if schreck {
                    return Some(UnitArtKind::OkwSturmSchreck);
                }
                if flame {
                    return Some(UnitArtKind::OkwSturmFlame);
                }
                if sweep {
                    return Some(UnitArtKind::OkwSturmSweep);
                }
            }
            None
        }
        ArtFaction::British => {
            if foot_role(role) && name.contains("commando") {
                return Some(UnitArtKind::BritishCommando);
            }
            if role == SquadRole::LineInfantry && bren {
                return Some(UnitArtKind::BritishSectionBren);
            }
            if role == SquadRole::LineInfantry && piat {
                return Some(UnitArtKind::BritishSectionPiat);
            }
            if role == SquadRole::Pioneer {
                if flame {
                    return Some(UnitArtKind::BritishEngineerFlame);
                }
                if sweep {
                    return Some(UnitArtKind::BritishEngineerSweep);
                }
            }
            None
        }
    }
}

impl UnitArtKind {
    #[allow(dead_code)]
    pub fn for_squad_named(team: TeamId, role: SquadRole, display_name: &str) -> Self {
        // Legacy team slots keep the Panzer IV mesh. Tiger art is selected with
        // `for_faction_squad("german", ...)`.
        if team != 0 && role == SquadRole::LightTank {
            return Self::GermanTank;
        }
        let code = if team == 0 { "soviet" } else { "german" };
        Self::for_faction_squad(code, role, display_name)
    }

    #[allow(dead_code)]
    pub fn crew_weapon_for_squad(team: TeamId, role: SquadRole, is_mortar: bool) -> Option<Self> {
        if is_mortar {
            return Some(Self::SovietMortar);
        }
        let code = if team == 0 { "soviet" } else { "german" };
        Self::for_faction_crew_weapon(code, role, false)
    }

    #[allow(dead_code)]
    pub fn for_building(team: TeamId, kind: BuildingKind) -> Self {
        let code = if team == 0 { "soviet" } else { "german" };
        Self::for_faction_building(code, kind)
    }

    pub fn for_faction_squad(faction_code: &str, role: SquadRole, display_name: &str) -> Self {
        let faction = ArtFaction::from_code(faction_code);
        let name = display_name.to_lowercase();
        // A named vehicle drives its own retail hull before any role default.
        if role.is_vehicle()
            && let Some(kind) = retail_vehicle_kind(&name) {
                return kind;
            }
        // The T-70M is a light tank in the sim, but it is not a T-34. Match the
        // name before `tank_named`, which only splits the T-34/85.
        if faction == ArtFaction::Soviet
            && role == SquadRole::LightTank
            && (name.contains("t-70") || name.contains("t70"))
        {
            return Self::SovietT70;
        }
        if let Some(kind) = roster_squad_kind(faction, role, &name) {
            return kind;
        }
        if let Some(kind) = squad_weapon_variant(faction, role, &name) {
            return kind;
        }
        match role {
            SquadRole::LightTank if faction.is_heavy_tank_name(display_name) => {
                faction.heavy_tank()
            }
            SquadRole::LightTank => faction.tank_named(display_name),
            SquadRole::Pioneer => faction.engineer(),
            SquadRole::EliteInfantry => match faction {
                ArtFaction::Soviet => Self::SovietPenal,
                ArtFaction::German => Self::GermanPanzergrenadier,
                ArtFaction::Okw => Self::OkwOber,
                // Roster elites: US Paratroopers, British Commandos.
                ArtFaction::Aef => Self::UsfParatrooper,
                ArtFaction::British => Self::BritishCommando,
            },
            SquadRole::Sniper => match faction {
                ArtFaction::Soviet => Self::SovietSniper,
                ArtFaction::German | ArtFaction::Okw => Self::GermanSniper,
                ArtFaction::Aef => Self::UsfPathfinder,
                ArtFaction::British => Self::BritishSniper,
            },
            SquadRole::ScoutVehicle => match faction {
                ArtFaction::Soviet | ArtFaction::Aef | ArtFaction::British => Self::SovietScoutCar,
                ArtFaction::German | ArtFaction::Okw => Self::GermanScoutCar,
            },
            SquadRole::Halftrack => match faction {
                ArtFaction::Soviet | ArtFaction::Aef | ArtFaction::British => Self::SovietHalftrack,
                ArtFaction::German | ArtFaction::Okw => Self::GermanHalftrack,
            },
            SquadRole::AssaultGun => match faction {
                ArtFaction::Soviet => Self::SovietSu76,
                ArtFaction::German | ArtFaction::Okw => Self::GermanStug,
                _ => faction.tank(),
            },
            SquadRole::TankDestroyer => match faction {
                ArtFaction::Soviet => Self::SovietSu85,
                ArtFaction::German | ArtFaction::Okw => Self::GermanPanther,
                _ => faction.heavy_tank(),
            },
            SquadRole::RocketArtillery => match faction {
                ArtFaction::Soviet | ArtFaction::Aef | ArtFaction::British => Self::SovietKatyusha,
                ArtFaction::German | ArtFaction::Okw => Self::GermanPanzerwerfer,
            },
            _ => faction.infantry(),
        }
    }

    /// Body for a squad trained from the retail roster: the sbps stem
    /// (`m5a1_stuart_squad_mp`) is tried first, then the display name.
    #[allow(dead_code)]
    pub fn for_retail_squad(
        faction_code: &str,
        role: SquadRole,
        retail_squad: &str,
        display_name: &str,
    ) -> Self {
        let faction = ArtFaction::from_code(faction_code);
        let sbps = retail_squad.to_lowercase();
        if !sbps.is_empty() {
            // Milestone 62: a foot or crew squad wears the body its live loadout animates,
            // whatever role the sim gave it; the package tag in its name only swaps in the
            // same-mesh weapon-package body.
            if !role.is_vehicle()
                && let Some(base) = retail_foot_body(&sbps)
            {
                return package_variant(base, &display_name.to_lowercase());
            }
            // Milestone 28: a crewed gun the sim fields with a vehicle role (doctrine
            // call-ins take theirs from the archive path, so the 45mm and the PaK 40 can
            // arrive as a `LightTank`) draws its own gun, never a tank hull.
            if role.is_vehicle() && retail_team_weapon(&sbps)
                && let Some(gun) = retail_crew_weapon_kind(&sbps) {
                    return gun;
                }
            let natural = role
                .is_vehicle()
                .then(|| retail_vehicle_kind(&sbps))
                .flatten()
                .or_else(|| roster_squad_kind(faction, role, &sbps))
                .unwrap_or_else(|| Self::for_faction_squad(faction_code, role, display_name));
            // Milestone 28: a vehicle of the 163-squad audit draws the hull its ebps
            // animator names, whatever role the sim gave it (a doctrine T-34 arriving as
            // a `TankDestroyer` must not become an SU-85).
            if role.is_vehicle()
                && let Some(mesh) = m28_retail_vehicle_mesh(&sbps)
                    && retail_rgm_of(natural) != Some(mesh)
                        && let Some(kind) = retail_kind_for_rgm(mesh) {
                            return kind;
                        }
            return natural;
        }
        Self::for_faction_squad(faction_code, role, display_name)
    }

    /// Body for a live sim squad: its retail sbps stem (`kv-1_commander_mp`) first,
    /// then its display name, then its role.
    #[allow(dead_code)]
    pub fn for_squad_unit(faction_code: &str, sq: &poz2_sim::Squad) -> Self {
        // M75 (BUG-427): a captured team weapon is crewed by its new army's own soldiers;
        // the gun itself keeps the army that built it (`squad_crew_weapon_kind`). M75b: the
        // crew's army is the sim's `crew_faction` when it recorded one.
        if let Some(crew) = captured_crew_sbps(faction_code, sq) {
            let code = sq.crew_faction.map_or(faction_code, |f| f.code());
            return Self::for_retail_squad(code, sq.role, crew, "");
        }
        Self::for_retail_squad(faction_code, sq.role, &sq.retail_squad, &sq.display_name)
    }

    /// Crew-served weapon for a retail roster squad. The pack howitzer shares the
    /// `Mortar` role with the 81mm tube, the B-4 and ML-20 share it too, and a Land
    /// Mattress fights as `MachineGun`, so the sbps names the gun before the role does.
    #[allow(dead_code)]
    pub fn crew_weapon_for_retail_squad(
        faction_code: &str,
        role: SquadRole,
        retail_squad: &str,
        is_mortar: bool,
    ) -> Option<Self> {
        if !role.is_vehicle()
            && let Some(gun) = retail_crew_weapon_kind(&retail_squad.to_lowercase()) {
                return Some(gun);
            }
        Self::for_faction_crew_weapon(faction_code, role, is_mortar)
    }

    pub fn for_faction_crew_weapon(
        faction_code: &str,
        role: SquadRole,
        is_mortar: bool,
    ) -> Option<Self> {
        let faction = ArtFaction::from_code(faction_code);
        if role == SquadRole::Mortar {
            // OKW's only `Mortar`-role squad is the le.IG 18; the USF tube is the M1 81mm.
            return Some(match faction {
                ArtFaction::German => Self::GermanMortar,
                ArtFaction::Okw => Self::OkwLeIg18,
                ArtFaction::Aef => Self::UsfMortar81,
                _ => Self::SovietMortar82,
            });
        }
        if is_mortar {
            return Some(match faction {
                ArtFaction::German | ArtFaction::Okw => Self::GermanMortar,
                ArtFaction::Aef => Self::UsfMortar81,
                _ => Self::SovietMortar,
            });
        }
        match role {
            SquadRole::MachineGun => Some(faction.hmg()),
            SquadRole::AtGun => Some(faction.at_gun()),
            _ => None,
        }
    }

    pub fn for_faction_building(faction_code: &str, kind: BuildingKind) -> Self {
        ArtFaction::from_code(faction_code).building(kind)
    }

    /// Field-defense mesh. Bofors, the 17-pounder and the slit trench are the British
    /// pieces; other kinds keep the mesh `main.rs` already used for that defense.
    pub fn for_field_defense(faction_code: &str, kind: FieldDefenseKind) -> Self {
        let faction = ArtFaction::from_code(faction_code);
        match kind {
            FieldDefenseKind::Bofors => Self::BritishBofors,
            FieldDefenseKind::SeventeenPounder => Self::BritishSeventeenPounder,
            FieldDefenseKind::SlitTrench => Self::BritishSlitTrench,
            FieldDefenseKind::Sandbags => {
                if faction == ArtFaction::Soviet {
                    Self::SovietSandbagWall
                } else {
                    Self::SandbagWall
                }
            }
            FieldDefenseKind::BarbedWire => Self::BarbedWire,
            FieldDefenseKind::LandMine => Self::LandMine,
            FieldDefenseKind::TankTrap => Self::TankTrap,
            FieldDefenseKind::Bunker => match faction {
                ArtFaction::German | ArtFaction::Okw => Self::GermanBunker,
                ArtFaction::Soviet => Self::SovietBunker,
                ArtFaction::Aef | ArtFaction::British => Self::FightingPosition,
            },
            FieldDefenseKind::MortarPit => Self::MortarPit,
            FieldDefenseKind::Pak43 => Self::Pak43Emplacement,
            // Milestone 22 retail pieces: the shared `fuel_dump` / `munitions_dump`, the
            // `tellermine_batch` and the buried `s_mine_batch` (signs are drawn around it).
            FieldDefenseKind::FuelCache => Self::FuelCache,
            FieldDefenseKind::MunitionsCache => Self::MunitionsCache,
            FieldDefenseKind::TellerMine => Self::TellerMine,
            FieldDefenseKind::SMineField => Self::SMineField,
        }
    }

    pub fn is_infantry(self) -> bool {
        matches!(
            self,
            Self::SovietInfantry
                | Self::SovietEngineer
                | Self::SovietEngineerFlame
                | Self::SovietEngineerSweep
                | Self::SovietPenal
                | Self::SovietPtrsPenal
                | Self::SovietDp28Squad
                | Self::SovietGuards
                | Self::SovietGuardsDp28
                | Self::SovietShock
                | Self::SovietSniper
                | Self::GermanInfantry
                | Self::GermanGrenadierLmg
                | Self::GermanPioneer
                | Self::GermanPioneerFlame
                | Self::GermanPioneerSweep
                | Self::GermanPanzergrenadier
                | Self::GermanPanzerSchreck
                | Self::GermanSniper
                | Self::UsfInfantry
                | Self::UsfRifleBar
                | Self::UsfRifleBazooka
                | Self::UsfRearEchelon
                | Self::UsfRearBazooka
                | Self::UsfRearFlame
                | Self::UsfRearSweep
                | Self::UsfParatrooper
                | Self::UsfParatrooperLmg
                | Self::UsfRanger
                | Self::UsfPathfinder
                | Self::OkwInfantry
                | Self::OkwVolksStg
                | Self::OkwSturmpioneer
                | Self::OkwSturmSchreck
                | Self::OkwSturmFlame
                | Self::OkwSturmSweep
                | Self::OkwOber
                | Self::OkwOberMg34
                | Self::OkwFallschirm
                | Self::BritishInfantry
                | Self::BritishSectionBren
                | Self::BritishSectionPiat
                | Self::BritishEngineer
                | Self::BritishEngineerFlame
                | Self::BritishEngineerSweep
                | Self::BritishCommando
                | Self::BritishSniper
                | Self::GermanHmgCrew
                | Self::GermanMortarCrew
                | Self::GermanAtCrew
                | Self::UsfLieutenant
                | Self::UsfCaptain
                | Self::UsfMajor
                | Self::UsfMgCrew
                | Self::UsfMortarCrew
                | Self::SovietCommissar
                | Self::SovietMedic
                | Self::GermanMedic
                | Self::UsfMedic
                | Self::BritishMedic
                | Self::UsfVehicleCrew
                | Self::GermanJaegerCommand
                | Self::SovietAirborneGuards
                | Self::SovietAssaultGuards
                | Self::SovietCommissarGuard
                | Self::SovietPartisan
                | Self::SovietPartisanB
                | Self::SovietPartisanSvt
                | Self::SovietPartisanSvtB
                | Self::SovietPartisanSmg
                | Self::SovietPartisanSmgB
                | Self::SovietMgCrew
                | Self::SovietMortarCrew
                | Self::SovietAtCrew
                | Self::GermanAssaultGrenadier
                | Self::GermanOstruppen
                | Self::GermanStormtrooper
                | Self::GermanUrbanPanzergrenadier
                | Self::GermanFieldOfficer
                | Self::GermanLuftwaffeGuard
                | Self::OkwBrigadefuhrer
                | Self::OkwSturmOffizier
                | Self::OkwJaegerLight
                | Self::OkwPanzerfusilier
                | Self::OkwHmgCrew
                | Self::UsfAssaultEngineer
                | Self::UsfCavalryRifleman
                | Self::UsfRearEchelonGarand
                | Self::BritishRaidSection
                | Self::BritishAssaultSection
                | Self::BritishOfficer
                | Self::BritishOfficerGuard
        )
    }

    /// Body of a building-spawned attendant (`poz2_sim::BuildingAttendant`).
    ///
    /// A [`AttendantKind::Medic`] wears its faction's unarmed retail medic body
    /// (OKW shares the Ostheer medic); a [`AttendantKind::RepairPioneer`] is the faction's
    /// engineer body, which for OKW is the retail Sturmpioneer.
    pub fn for_attendant(faction: Faction, kind: AttendantKind) -> Self {
        match kind {
            AttendantKind::Medic => match faction {
                Faction::Soviet => Self::SovietMedic,
                Faction::Wehrmacht | Faction::Okw => Self::GermanMedic,
                Faction::UsForces => Self::UsfMedic,
                Faction::British => Self::BritishMedic,
            },
            AttendantKind::RepairPioneer => match faction {
                Faction::Soviet => Self::SovietEngineer,
                Faction::Wehrmacht => Self::GermanPioneer,
                Faction::UsForces => Self::UsfRearEchelon,
                Faction::Okw => Self::OkwSturmpioneer,
                Faction::British => Self::BritishEngineer,
            },
        }
    }

    /// The `partisan_male_02` outfit of a `partisan_male_01` partisan (`partisan_male_random.abp`).
    pub(crate) fn partisan_second_outfit(self) -> Option<Self> {
        Some(match self {
            Self::SovietPartisan => Self::SovietPartisanB,
            Self::SovietPartisanSvt => Self::SovietPartisanSvtB,
            Self::SovietPartisanSmg => Self::SovietPartisanSmgB,
            _ => return None,
        })
    }

    /// Unarmed attendant medic bodies.
    pub fn is_medic(self) -> bool {
        matches!(
            self,
            Self::SovietMedic | Self::GermanMedic | Self::UsfMedic | Self::BritishMedic
        )
    }

    pub fn is_rifle(self) -> bool {
        matches!(
            self,
            Self::SovietRifle
                | Self::SovietPtrs
                | Self::SovietDp28
                | Self::SovietSvt
                | Self::SovietPpsh
                | Self::SovietMosinSniper
                | Self::SovietFlamethrower
                | Self::GermanRifle
                | Self::GermanMp40
                | Self::GermanMg42
                | Self::GermanStg44
                | Self::GermanPanzerschreck
                | Self::GermanSniperRifle
                | Self::GermanFlamethrower
                | Self::UsfRifle
                | Self::UsfCarbine
                | Self::UsfBar
                | Self::UsfBazooka
                | Self::UsfThompson
                | Self::UsfM1919
                | Self::UsfFlamethrower
                | Self::OkwRifle
                | Self::OkwStg44
                | Self::OkwMg34
                | Self::OkwFg42
                | Self::OkwPanzerschreck
                | Self::OkwFlamethrower
                | Self::BritishRifle
                | Self::BritishSniperRifle
                | Self::BritishSten
                | Self::BritishBren
                | Self::BritishPiat
                | Self::BritishVickersK
                | Self::BritishFlamethrower
                | Self::MineDetector
                | Self::SovietNagant
                | Self::GermanLuger
                | Self::UsfGreaseGun
                | Self::UsfM1911
                | Self::BritishBoysRifle
                | Self::GermanPzb39
                | Self::OkwStg44Infrared
                | Self::UsfScopedGarand
        )
    }

    /// Sniper rifles keep optic submeshes. Line rifles drop them, and every
    /// handheld still drops rifle-grenade cups (`launcher`).
    fn keeps_optic(self) -> bool {
        matches!(
            self,
            Self::SovietMosinSniper
                | Self::GermanSniperRifle
                | Self::BritishSniperRifle
                | Self::BritishBoysRifle
                | Self::OkwStg44Infrared
                | Self::UsfScopedGarand
        )
    }

    /// Base buildings and field defenses are planted on the terrain height.
    /// Their meshes are anchored so `y = 0` is the ground plane.
    pub(crate) fn anchors_to_ground(self) -> bool {
        matches!(
            self,
            Self::SovietHq
                | Self::SovietBuilding1
                | Self::SovietBuilding2
                | Self::SovietMotorPool
                | Self::SovietTankDepot
                | Self::SovietBunker
                | Self::GermanHq
                | Self::GermanBuilding1
                | Self::GermanBuilding2
                | Self::GermanMotorPool
                | Self::GermanTankDepot
                | Self::GermanBunker
                | Self::UsfBuilding1
                | Self::UsfBuilding2
                | Self::UsfBuilding3
                | Self::UsfTankDepot
                | Self::OkwHq
                | Self::OkwBuilding1
                | Self::OkwBuilding2
                | Self::OkwTankDepot
                | Self::BritishHq
                | Self::BritishBuilding1
                | Self::BritishBuilding2
                | Self::BritishTankDepot
                | Self::BritishBofors
                | Self::BritishSeventeenPounder
                | Self::BritishSlitTrench
                | Self::SandbagWall
                | Self::SovietSandbagWall
                | Self::FenceSandbagWall
                | Self::RallyFlag
                | Self::DemoCharge
                | Self::BarbedWire
                | Self::OkwReinforcedWire
                | Self::LandMine
                | Self::TankTrap
                | Self::UsfHedgehogTankTrap
                | Self::FightingPosition
                | Self::MortarPit
                | Self::Pak43Emplacement
                | Self::UsfMgNest
                | Self::BritishMgPit
                | Self::BritishMortarPit
                | Self::OkwBaseFlak
                | Self::UsfRadioBeacon
                | Self::UsfBaseSandbagWall
                | Self::OkwHqSandbagFence
                | Self::OkwHqSandbag01
                | Self::OkwHqSandbag02
                | Self::FuelCache
                | Self::MunitionsCache
                | Self::TellerMine
                | Self::SMineField
                | Self::MineFieldSign
                | Self::UsfWeaponRack
                | Self::BritishWeaponRackBren
                | Self::BritishWeaponRackPiat
                | Self::British25Pounder
                | Self::BritishForwardAssembly
                | Self::BritishPitSmall
                | Self::BritishPitLarge
                | Self::M6MineBatch
                | Self::M7LightMine
                | Self::SovietPmdMine
                | Self::SchuMine
                | Self::LoneTellerMine
                | Self::RiegelMine
                | Self::SovietTankTrap
                | Self::GermanConcreteBunker
                | Self::SovietMgNest
                | Self::SupplyTent
                | Self::RepairStation
                | Self::RallyRadioPost
        )
    }

    /// BUG-111: grounded kinds drawn at their authored ground line, never lifted. The
    /// retail infantry sandbag fences (`infantry_sandbag_fence`, OKW `sandbag_fence`) carry
    /// a 1.05 m skirt below their origin that the engine buries in the terrain; the
    /// sunk-floor lift read that skirt as a building floor and raised the bags 0.99 m, so
    /// their tops stood at 1.95 m, level with a soldier's helmet.
    pub fn keeps_authored_ground_line(self) -> bool {
        matches!(self, Self::FenceSandbagWall | Self::OkwHqSandbagFence)
    }

    pub fn rifle_for_infantry(self) -> Option<Self> {
        Some(match self {
            Self::SovietGuards | Self::SovietPtrsPenal => Self::SovietPtrs,
            Self::SovietDp28Squad | Self::SovietGuardsDp28 => Self::SovietDp28,
            // M62: the retail Commissar carries `nagant_m1895_revolver_mp`, and the archive
            // ships it (`soviet/weapons/pistol_nagant`); the PPSh stood in by mistake.
            Self::SovietCommissar => Self::SovietNagant,
            Self::SovietShock | Self::SovietPartisanSmg | Self::SovietPartisanSmgB => Self::SovietPpsh,
            Self::SovietAirborneGuards
            | Self::SovietAssaultGuards
            | Self::SovietCommissarGuard
            | Self::SovietPartisanSvt
            | Self::SovietPartisanSvtB => Self::SovietSvt,
            // `partisan_weapons.abp` hands the partisans the Ostheer `rifle_kar98`.
            Self::SovietPartisan | Self::SovietPartisanB => Self::GermanRifle,
            Self::SovietMgCrew | Self::SovietMortarCrew | Self::SovietAtCrew => Self::SovietRifle,
            Self::SovietPenal => Self::SovietSvt,
            Self::SovietSniper => Self::SovietMosinSniper,
            Self::SovietEngineerFlame => Self::SovietFlamethrower,
            Self::SovietEngineerSweep => Self::MineDetector,
            Self::SovietInfantry | Self::SovietEngineer => Self::SovietRifle,
            Self::GermanPioneer => Self::GermanMp40,
            Self::GermanPioneerFlame => Self::GermanFlamethrower,
            Self::GermanPioneerSweep => Self::MineDetector,
            Self::GermanGrenadierLmg => Self::GermanMg42,
            Self::GermanPanzergrenadier => Self::GermanStg44,
            Self::GermanPanzerSchreck => Self::GermanPanzerschreck,
            // `jeagar.abp` hands the officers `rifle_g43_sniper`; three of the five carry
            // `jaeger_g43_rifle_item_mp`, the G43 that sets the squad apart.
            Self::GermanSniper | Self::GermanJaegerCommand => Self::GermanSniperRifle,
            // `hmg.abp`, the body of the MG 34's crew too, holds the Ostheer's Kar 98k.
            Self::GermanInfantry | Self::GermanOstruppen | Self::OkwJaegerLight | Self::OkwHmgCrew => Self::GermanRifle,
            // M62: every Ostheer crew fires `weapon_crew_&_pioneer_mp40_smg_mp`, and the
            // Field Officers' bodyguards and the Assault Grenadiers `assault_grenadier_mp40`.
            Self::GermanHmgCrew
            | Self::GermanMortarCrew
            | Self::GermanAtCrew
            | Self::GermanAssaultGrenadier
            | Self::GermanStormtrooper
            | Self::GermanUrbanPanzergrenadier
            | Self::GermanLuftwaffeGuard => Self::GermanMp40,
            Self::GermanFieldOfficer | Self::OkwBrigadefuhrer => Self::GermanLuger,
            Self::OkwSturmOffizier => Self::OkwStg44,
            Self::OkwPanzerfusilier => Self::OkwRifle,
            // M62: `lieutenant_mp` and `captain_mp` both fire `captain_m1_thompson_mp`; the
            // Major carries `m1911_45cal_pistol_mp`.
            Self::UsfLieutenant | Self::UsfCaptain => Self::UsfThompson,
            Self::UsfMajor => Self::UsfM1911,
            // M62: both USF crews fire `m1_garand_rifle_mortar_crew_mp`.
            Self::UsfMgCrew | Self::UsfMortarCrew => Self::UsfRifle,
            Self::UsfAssaultEngineer | Self::UsfCavalryRifleman => Self::UsfGreaseGun,
            Self::UsfRearEchelonGarand => Self::UsfRifle,
            Self::UsfRearEchelon | Self::UsfPathfinder | Self::UsfVehicleCrew => Self::UsfCarbine,
            Self::UsfRifleBar => Self::UsfBar,
            Self::UsfRifleBazooka | Self::UsfRearBazooka => Self::UsfBazooka,
            Self::UsfRearFlame => Self::UsfFlamethrower,
            Self::UsfRearSweep => Self::MineDetector,
            // M62: Paratroopers fire `m1a1_carbine_paratrooper_mp` and Rangers
            // `m1_garand_ranger_mp`; their Thompsons are a package (held slot weapons).
            Self::UsfParatrooper => Self::UsfCarbine,
            Self::UsfRanger => Self::UsfRifle,
            Self::UsfParatrooperLmg => Self::UsfM1919,
            Self::UsfInfantry => Self::UsfRifle,
            Self::OkwSturmpioneer | Self::OkwVolksStg => Self::OkwStg44,
            Self::OkwSturmSchreck => Self::OkwPanzerschreck,
            Self::OkwSturmFlame => Self::OkwFlamethrower,
            Self::OkwSturmSweep => Self::MineDetector,
            Self::OkwOberMg34 => Self::OkwMg34,
            // `fallschirmjager_mp` fires `grenadier_kar_98k_rifle_mp`; the FG 42s are slot
            // weapons (`fallschirmjager_gewehr_42_mp`).
            Self::OkwFallschirm => Self::OkwRifle,
            Self::OkwOber | Self::OkwInfantry => Self::OkwRifle,
            Self::BritishEngineer
            | Self::BritishCommando
            | Self::BritishAssaultSection
            | Self::BritishOfficer
            | Self::BritishOfficerGuard => Self::BritishSten,
            Self::BritishEngineerFlame => Self::BritishFlamethrower,
            Self::BritishEngineerSweep => Self::MineDetector,
            Self::BritishSectionBren => Self::BritishBren,
            Self::BritishSectionPiat => Self::BritishPiat,
            // M62: the .55 cal sniper fires `boys_at_rifle_sniper_mp`.
            Self::BritishSniper => Self::BritishBoysRifle,
            Self::BritishRaidSection => Self::BritishRifle,
            Self::BritishInfantry => Self::BritishRifle,
            _ => return None,
        })
    }

    /// Vehicles, aircraft and crew-served guns: painted steel, and no weapon a soldier holds.
    fn is_armour(self) -> bool {
        self.surface_metallic() > 0.05 && !self.is_rifle() && !self.is_infantry()
    }

    /// Vehicles and crew-served guns use the armor finish. Infantry, mortars,
    /// buildings, and previously shipped heavy-tank / AT meshes keep 0.05.
    fn surface_metallic(self) -> f32 {
        match self {
            Self::SovietTank
            | Self::SovietT70
            | Self::SovietTank85
            | Self::SovietHeavyTank
            | Self::SovietScoutCar
            | Self::SovietHalftrack
            | Self::SovietSu76
            | Self::SovietSu85
            | Self::SovietKatyusha
            | Self::SovietAtGun
            | Self::GermanTank
            | Self::GermanHeavyTank
            | Self::GermanScoutCar
            | Self::GermanHalftrack
            | Self::GermanStug
            | Self::GermanPanther
            | Self::GermanPanzerwerfer
            | Self::GermanAtGun
            | Self::UsfTank
            | Self::UsfHeavyTank
            | Self::OkwTank
            | Self::OkwHeavyTank
            | Self::BritishTank
            | Self::BritishHeavyTank
            | Self::SovietHmgGun
            | Self::GermanHmgGun
            | Self::UsfHmgGun
            | Self::UsfAtGun
            | Self::OkwHmgGun
            | Self::OkwAtGun
            | Self::BritishHmgGun
            | Self::BritishAtGun
            | Self::SovietRifle
            | Self::SovietPtrs
            | Self::SovietDp28
            | Self::SovietSvt
            | Self::SovietPpsh
            | Self::SovietMosinSniper
            | Self::SovietFlamethrower
            | Self::GermanRifle
            | Self::GermanMp40
            | Self::GermanMg42
            | Self::GermanStg44
            | Self::GermanPanzerschreck
            | Self::GermanSniperRifle
            | Self::GermanFlamethrower
            | Self::UsfRifle
            | Self::UsfCarbine
            | Self::UsfBar
            | Self::UsfBazooka
            | Self::UsfThompson
            | Self::UsfM1919
            | Self::UsfFlamethrower
            | Self::OkwRifle
            | Self::OkwStg44
            | Self::OkwMg34
            | Self::OkwFg42
            | Self::OkwPanzerschreck
            | Self::OkwFlamethrower
            | Self::BritishRifle
            | Self::BritishSniperRifle
            | Self::BritishSten
            | Self::BritishBren
            | Self::BritishPiat
            | Self::BritishVickersK
            | Self::BritishFlamethrower
            | Self::MineDetector
            | Self::GermanOstwind
            | Self::GermanBrummbar
            | Self::OkwKubelwagen
            | Self::OkwLuchs
            | Self::OkwPuma
            | Self::OkwWalkingStuka
            | Self::OkwJagdpanzer
            | Self::OkwFlakHalftrack
            | Self::OkwIrHalftrack
            | Self::OkwLeIg18
            | Self::UsfWc54Ambulance
            | Self::UsfM20
            | Self::UsfStuart
            | Self::UsfM15a1
            | Self::UsfM8a1
            | Self::UsfM36
            | Self::UsfPackHowitzer
            | Self::UsfC47Plane
            | Self::GermanStukaPlane
            | Self::SovietIl2Plane
            | Self::UsfP47Plane
            | Self::BritishTyphoonPlane
            | Self::GermanJu52Plane
            | Self::StukaRocketProjectile
            | Self::P47RocketProjectile
            | Self::AircraftBombProjectile
            | Self::Il2AntiTankBombProjectile
            | Self::SovietKv1
            | Self::SovietKv2
            | Self::SovietIsu152
            | Self::SovietB4
            | Self::SovietMl20
            | Self::SovietDshk
            | Self::SovietM42
            | Self::GermanElefant
            | Self::GermanSdkfz250
            | Self::GermanOpelBlitz
            | Self::GermanLefh18
            | Self::GermanPak43
            | Self::OkwGoliath
            | Self::OkwHetzer
            | Self::OkwSturmtiger
            | Self::OkwJagdtiger
            | Self::OkwSwsHalftrack
            | Self::UsfCalliope
            | Self::UsfPriest
            | Self::UsfM10
            | Self::UsfM21
            | Self::UsfGreyhound
            | Self::UsfEasy8
            | Self::UsfSherman76
            | Self::UsfM3Halftrack
            | Self::UsfWc51
            | Self::BritishComet
            | Self::BritishCentaur
            | Self::BritishFirefly
            | Self::BritishSexton
            | Self::BritishValentine
            | Self::BritishAec
            | Self::BritishCarrier
            | Self::BritishLandMattress
            | Self::BritishHorsaGlider => 0.32,
            Self::BritishMortarPit
            | Self::AircraftPropeller
            | Self::SovietInfantry
            | Self::SovietEngineer
            | Self::SovietEngineerFlame
            | Self::SovietEngineerSweep
            | Self::SovietPenal
            | Self::SovietPtrsPenal
            | Self::SovietDp28Squad
            | Self::SovietGuards
            | Self::SovietGuardsDp28
            | Self::SovietShock
            | Self::SovietSniper
            | Self::SovietMortar
            | Self::SovietMortar82
            | Self::SovietHq
            | Self::SovietBuilding1
            | Self::SovietBuilding2
            | Self::SovietMotorPool
            | Self::SovietTankDepot
            | Self::SovietBunker
            | Self::GermanInfantry
            | Self::GermanGrenadierLmg
            | Self::GermanPioneer
            | Self::GermanPioneerFlame
            | Self::GermanPioneerSweep
            | Self::GermanPanzergrenadier
            | Self::GermanPanzerSchreck
            | Self::GermanSniper
            | Self::GermanMortar
            | Self::GermanHq
            | Self::GermanBuilding1
            | Self::GermanBuilding2
            | Self::GermanMotorPool
            | Self::GermanTankDepot
            | Self::GermanBunker
            | Self::UsfInfantry
            | Self::UsfRifleBar
            | Self::UsfRifleBazooka
            | Self::UsfRearEchelon
            | Self::UsfRearBazooka
            | Self::UsfRearFlame
            | Self::UsfRearSweep
            | Self::UsfParatrooper
            | Self::UsfParatrooperLmg
            | Self::UsfRanger
            | Self::UsfPathfinder
            | Self::UsfBuilding1
            | Self::UsfBuilding2
            | Self::UsfBuilding3
            | Self::UsfTankDepot
            | Self::OkwInfantry
            | Self::OkwVolksStg
            | Self::OkwSturmpioneer
            | Self::OkwSturmSchreck
            | Self::OkwSturmFlame
            | Self::OkwSturmSweep
            | Self::OkwOber
            | Self::OkwOberMg34
            | Self::OkwFallschirm
            | Self::OkwHq
            | Self::OkwBuilding1
            | Self::OkwBuilding2
            | Self::OkwTankDepot
            | Self::BritishInfantry
            | Self::BritishSectionBren
            | Self::BritishSectionPiat
            | Self::BritishEngineer
            | Self::BritishEngineerFlame
            | Self::BritishEngineerSweep
            | Self::BritishCommando
            | Self::BritishSniper
            | Self::BritishHq
            | Self::BritishBuilding1
            | Self::BritishBuilding2
            | Self::BritishTankDepot
            | Self::BritishSlitTrench
            | Self::CapturePointBase
            | Self::SandbagWall
            | Self::SovietSandbagWall
            | Self::FightingPosition
            | Self::MortarPit
            | Self::UsfMgNest
            | Self::BritishMgPit
            | Self::UsfNestGunner
            | Self::UsfPositionGunner
            | Self::BritishPitGunner
            | Self::GermanBunkerGunner
            | Self::GermanHmgCrew
            | Self::GermanMortarCrew
            | Self::GermanAtCrew
            | Self::UsfLieutenant
            | Self::UsfCaptain
            | Self::UsfMajor
            | Self::UsfMgCrew
            | Self::UsfMortarCrew
            | Self::UsfMortar81
            | Self::SovietCommissar
            | Self::SovietMedic
            | Self::GermanMedic
            | Self::UsfMedic
            | Self::BritishMedic
            | Self::UsfParachute
            | Self::SupplyMunitions
            | Self::SupplyFuel
            | Self::SupplyMedical
            | Self::ParadropCrate
            | Self::UsfRadioBeacon
            | Self::UsfVehicleCrew
            | Self::UsfBaseSandbagWall
            | Self::OkwHqSandbagFence
            | Self::OkwHqSandbag01
            | Self::OkwHqSandbag02
            | Self::GermanJaegerCommand
            | Self::FuelCache
            | Self::MunitionsCache
            | Self::UsfWeaponRack
            | Self::BritishWeaponRackBren
            | Self::BritishWeaponRackPiat
            | Self::RallyFlag
            | Self::SatchelCharge
            | Self::GammonBomb
            | Self::FenceSandbagWall
            | Self::DemoCharge
            | Self::SovietAirborneGuards
            | Self::SovietAssaultGuards
            | Self::SovietCommissarGuard
            | Self::SovietPartisan
            | Self::SovietPartisanB
            | Self::SovietPartisanSvt
            | Self::SovietPartisanSvtB
            | Self::SovietPartisanSmg
            | Self::SovietPartisanSmgB
            | Self::SovietMgCrew
            | Self::SovietMortarCrew
            | Self::SovietAtCrew
            | Self::GermanAssaultGrenadier
            | Self::GermanOstruppen
            | Self::GermanStormtrooper
            | Self::GermanUrbanPanzergrenadier
            | Self::GermanFieldOfficer
            | Self::GermanLuftwaffeGuard
            | Self::OkwBrigadefuhrer
            | Self::OkwSturmOffizier
            | Self::OkwJaegerLight
            | Self::OkwPanzerfusilier
            | Self::OkwHmgCrew
            | Self::UsfAssaultEngineer
            | Self::UsfCavalryRifleman
            | Self::UsfRearEchelonGarand
            | Self::BritishRaidSection
            | Self::BritishAssaultSection
            | Self::BritishOfficer
            | Self::BritishOfficerGuard
            | Self::SovietNagant
            | Self::GermanLuger
            | Self::UsfGreaseGun
            | Self::UsfM1911
            | Self::BritishBoysRifle
            | Self::GermanPzb39
            | Self::OkwStg44Infrared
            | Self::UsfScopedGarand
            | Self::GermanConcreteBunker
            | Self::SovietMgNest
            | Self::SovietNestGunner
            | Self::SupplyTent
            | Self::RallyRadioPost
            | Self::BritishForwardAssembly
            | Self::BritishPitSmall
            | Self::BritishPitLarge => 0.05,
            Self::BarbedWire
            | Self::OkwReinforcedWire
            | Self::M6MineBatch
            | Self::M7LightMine
            | Self::SovietPmdMine
            | Self::SchuMine
            | Self::LoneTellerMine
            | Self::RiegelMine
            | Self::SovietTankTrap
            | Self::RepairStation
            | Self::LandMine
            | Self::TankTrap
            | Self::Pak43Emplacement
            | Self::BritishBofors
            | Self::BritishSeventeenPounder
            | Self::OkwBaseFlak
            | Self::TellerMine
            | Self::SMineField
            | Self::MineFieldSign
            | Self::British25Pounder
            | Self::UsfHedgehogTankTrap
            | Self::PickupMg42
            | Self::PickupPanzerschreck
            | Self::PickupBar
            | Self::PickupBazooka
            | Self::PickupPtrs
            | Self::PickupDp28
            | Self::PickupBren
            | Self::PickupPiat
            | Self::PickupFlamethrower => 0.35,
        }
    }
}

#[derive(Resource)]
pub struct PreloadedUnitArt {
    pub models: HashMap<UnitArtKind, RgmModel>,
    /// Stock (un-upgraded) look of kinds with [`has_stock_variant`]: the M5 half-track
    /// without its Quad .50 mount. Shares the full model's textures.
    pub stock_models: HashMap<UnitArtKind, RgmModel>,
    pub textures: HashMap<String, RgtTexture>,
    /// What there is to know of a texture whose texels are read later ([`Self::load_models`]);
    /// it is not in `textures`.
    pub(crate) sheets: HashMap<String, SheetFacts>,
    /// Retail `.rgo` mesh sets of each ground vehicle hull: which strips each vet,
    /// upgrade or pintle state shows (Milestone 37).
    pub mesh_sets: HashMap<UnitArtKind, Vec<poz2_art::RgoMeshSet>>,
    /// Of each structure, what its other looks draw than the whole, stock one in `models`.
    pub(crate) looks: HashMap<UnitArtKind, crate::structure_looks::Looks>,
    /// How each machine gun of a nest is worked.
    pub(crate) drills: HashMap<UnitArtKind, crate::gunners::Drill>,
    /// The folded copy of each gun that is carried on the shoulder.
    pub(crate) folded: HashMap<UnitArtKind, Vec<RgmSubmesh>>,
    /// How the joints of a tripod are turned when it is folded, when there is one among the
    /// models.
    pub(crate) folded_tripods: crate::tripod_packing::Folded,
    /// The material that is the coat of paint of each vehicle and gun ([`painted_hull`]).
    hulls: HashMap<UnitArtKind, String>,
}

/// What the materials of a unit have to know of a texture before anybody sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SheetFacts {
    /// Whether its alpha cuts holes.
    cutout: bool,
    /// [`paint_luminance`], of the sheets that are a coat of paint.
    paint: Option<f32>,
}

/// Whether the alpha of a unit's diffuse map cuts holes. Retail `_dif` maps are BC1; punch-through
/// alpha marks real cutouts (straps, grilles, netting). Other formats keep alpha for shader
/// masks, not coverage.
fn sheet_is_cutout(rgt: &RgtTexture) -> bool {
    rgt.format == poz2_art::RgtPixelFormat::Bc1 && crate::props::texture_has_cutout_alpha(rgt)
}

impl PreloadedUnitArt {
    #[cfg(test)]
    pub fn load(vfs: &Vfs) -> Self {
        Self::load_targets(vfs, Self::retail_targets())
    }

    /// Every unit kind, with the facts of its textures only: `unit_sheets` reads a texture when
    /// something that wears it is on the field.
    pub(crate) fn load_models(vfs: &Vfs) -> Self {
        let (mut art, wanted) = Self::read_models(vfs, Self::retail_targets());
        let hulls: std::collections::HashSet<String> = art
            .hulls
            .iter()
            .filter_map(|(kind, name)| art.models.get(kind)?.materials.get(name)?.diffuse_tex.as_deref())
            .filter_map(|tex| BlueprintArtIndex::resolve_rgt_path(vfs, tex))
            .collect();
        make_each(
            wanted,
            |path| {
                let rgt = RgtTexture::parse(&vfs.read(&path).ok()?).ok().filter(crate::props::texture_is_gpu_safe)?;
                let paint = hulls.contains(&path).then(|| paint_luminance(&rgt.decode_rgba8()));
                Some((path, SheetFacts { cutout: sheet_is_cutout(&rgt), paint }))
            },
            |(path, facts)| {
                art.sheets.insert(path, facts);
            },
        );
        art
    }

    /// Every unit kind's retail `.rgm`, in load order.
    pub(crate) fn retail_targets() -> Vec<(UnitArtKind, &'static str)> {
        let targets = [
            (
                UnitArtKind::SovietInfantry,
                "data/art/armies/soviet/soldiers/conscript/conscript.rgm",
            ),
            (
                UnitArtKind::SovietTank,
                "data/art/armies/soviet/vehicles/t34_76/t34_76.rgm",
            ),
            (
                UnitArtKind::SovietT70,
                "data/art/armies/soviet/vehicles/t70m_light_tank/t70m_light_tank.rgm",
            ),
            (
                UnitArtKind::SovietTank85,
                "data/art/armies/soviet/vehicles/t34_85/t34_85.rgm",
            ),
            (
                UnitArtKind::SovietPenal,
                "data/art/armies/soviet/soldiers/penal_battalion/penal_battalion.rgm",
            ),
            (
                UnitArtKind::SovietPtrsPenal,
                "data/art/armies/soviet/soldiers/penal_battalion/penal_battalion.rgm",
            ),
            (
                UnitArtKind::SovietGuards,
                "data/art/armies/soviet/soldiers/elite_rifleman_cape/elite_rifleman_cape.rgm",
            ),
            (
                UnitArtKind::SovietDp28Squad,
                "data/art/armies/soviet/soldiers/conscript/conscript.rgm",
            ),
            (
                UnitArtKind::SovietSniper,
                "data/art/armies/soviet/soldiers/sniper/sniper.rgm",
            ),
            (
                UnitArtKind::SovietScoutCar,
                "data/art/armies/soviet/vehicles/m3a1_scout_car/m3a1_scout_car.rgm",
            ),
            (
                UnitArtKind::SovietHalftrack,
                "data/art/armies/soviet/vehicles/halftrack/halftrack.rgm",
            ),
            (
                UnitArtKind::SovietSu76,
                "data/art/armies/soviet/vehicles/su-76m/su-76m.rgm",
            ),
            (
                UnitArtKind::SovietSu85,
                "data/art/armies/soviet/vehicles/su85/su85.rgm",
            ),
            (
                UnitArtKind::SovietKatyusha,
                "data/art/armies/soviet/vehicles/us6_truck/us6_truck.rgm",
            ),
            (
                UnitArtKind::SovietMortar82,
                "data/art/armies/soviet/weapons/mortar_82mm_pm41/mortar_82mm_pm41.rgm",
            ),
            (
                UnitArtKind::SovietHeavyTank,
                "data/art/armies/soviet/vehicles/is2m_heavy_tank/is2m_heavy_tank.rgm",
            ),
            (
                UnitArtKind::SovietHmgGun,
                "data/art/armies/soviet/weapons/hmg_maxim/hmg_maxim.rgm",
            ),
            (
                UnitArtKind::SovietAtGun,
                "data/art/armies/soviet/weapons/artillery_76mm_zis3/artillery_76mm_zis3.rgm",
            ),
            (
                UnitArtKind::SovietMortar,
                "data/art/armies/soviet/weapons/mortar_120mm_m1938/mortar_120mm_m1938.rgm",
            ),
            (
                UnitArtKind::SovietHq,
                "data/art/armies/soviet/structures/command_post/command_post.rgm",
            ),
            (
                UnitArtKind::SovietBuilding1,
                "data/art/armies/soviet/structures/base_building_1/base_building_1.rgm",
            ),
            (
                UnitArtKind::SovietBuilding2,
                "data/art/armies/soviet/structures/base_building_2/base_building_2.rgm",
            ),
            (
                UnitArtKind::SovietMotorPool,
                "data/art/armies/soviet/structures/base_building_3/base_building_3.rgm",
            ),
            (
                UnitArtKind::SovietTankDepot,
                "data/art/armies/soviet/structures/base_building_4/base_building_4.rgm",
            ),
            (
                UnitArtKind::SovietBunker,
                "data/art/environment/objects/defenses/wood/wooden_bunker/wooden_bunker.rgm",
            ),
            (
                UnitArtKind::GermanInfantry,
                "data/art/armies/german/soldiers/grenadier/grenadier.rgm",
            ),
            (
                UnitArtKind::GermanTank,
                "data/art/armies/west_german/vehicles/panzer_iv_sdkfz_ausf_i/panzer_iv_sdkfz_ausf_i.rgm",
            ),
            (
                UnitArtKind::GermanHmgGun,
                "data/art/armies/german/weapons/mg42_heavy_tripod/mg42_heavy_tripod.rgm",
            ),
            (
                UnitArtKind::GermanAtGun,
                "data/art/armies/german/weapons/antitank_75mm_pak40/antitank_75mm_pak40.rgm",
            ),
            (
                UnitArtKind::GermanPanzergrenadier,
                "data/art/armies/german/soldiers/panzer_grenadier/panzer_grenadier.rgm",
            ),
            (
                UnitArtKind::GermanSniper,
                "data/art/armies/german/soldiers/sniper/sniper.rgm",
            ),
            (
                UnitArtKind::GermanScoutCar,
                "data/art/armies/german/vehicles/sdkfz_222/sdkfz_222.rgm",
            ),
            (
                UnitArtKind::GermanHalftrack,
                "data/art/armies/german/vehicles/halftrack/halftrack.rgm",
            ),
            (
                UnitArtKind::GermanStug,
                "data/art/armies/german/vehicles/stug_iii/stug_iii.rgm",
            ),
            (
                UnitArtKind::GermanPanther,
                "data/art/armies/west_german/vehicles/panther_ausf_g/panther_ausf_g.rgm",
            ),
            (
                UnitArtKind::GermanPanzerwerfer,
                "data/art/armies/german/vehicles/panzerwerfer/panzerwerfer.rgm",
            ),
            (
                UnitArtKind::GermanMortar,
                "data/art/armies/german/weapons/granatwerfer_34/granatwerfer_34.rgm",
            ),
            (
                UnitArtKind::GermanHq,
                "data/art/armies/german/structures/command_post/command_post.rgm",
            ),
            (
                UnitArtKind::GermanBuilding1,
                "data/art/armies/german/structures/base_building_1/base_building_1.rgm",
            ),
            (
                UnitArtKind::GermanBuilding2,
                "data/art/armies/german/structures/base_building_2/base_building_2.rgm",
            ),
            (
                UnitArtKind::GermanMotorPool,
                "data/art/armies/german/structures/base_building_3/base_building_3.rgm",
            ),
            (
                UnitArtKind::GermanTankDepot,
                "data/art/armies/german/structures/base_building_4/base_building_4.rgm",
            ),
            (
                UnitArtKind::GermanBunker,
                "data/art/armies/german/structures/base_defense/base_defense.rgm",
            ),
            (
                UnitArtKind::GermanHeavyTank,
                "data/art/armies/german/vehicles/tiger/tiger.rgm",
            ),
            (
                UnitArtKind::UsfInfantry,
                "data/art/armies/aef/soldiers/rifleman/rifleman.rgm",
            ),
            (
                UnitArtKind::UsfTank,
                "data/art/armies/aef/vehicles/sherman_m4a3/sherman_m4a3.rgm",
            ),
            (
                UnitArtKind::UsfHeavyTank,
                "data/art/armies/aef/vehicles/m26_pershing/m26_pershing.rgm",
            ),
            (
                UnitArtKind::UsfHmgGun,
                "data/art/armies/aef/weapons/m2hb_50cal_machine_gun/m2hb_50cal_machine_gun.rgm",
            ),
            (
                UnitArtKind::UsfAtGun,
                "data/art/armies/aef/weapons/m1_57mm_antitank_gun/m1_57mm_antitank_gun.rgm",
            ),
            (
                UnitArtKind::UsfBuilding1,
                "data/art/armies/aef/structures/aef_base_building_1/aef_base_building_1.rgm",
            ),
            (
                UnitArtKind::UsfBuilding2,
                "data/art/armies/aef/structures/aef_base_building_2/aef_base_building_2.rgm",
            ),
            (
                UnitArtKind::UsfBuilding3,
                "data/art/armies/aef/structures/aef_base_building_3/aef_base_building_3.rgm",
            ),
            (
                UnitArtKind::UsfTankDepot,
                "data/art/armies/aef/structures/aef_base_building_4/aef_base_building_4.rgm",
            ),
            (
                UnitArtKind::OkwInfantry,
                "data/art/armies/west_german/soldiers/volksgrenadier/volksgrenadier.rgm",
            ),
            (
                UnitArtKind::OkwTank,
                "data/art/armies/west_german/vehicles/panzer_iv_sdkfz_ausf_i/panzer_iv_sdkfz_ausf_i.rgm",
            ),
            (
                UnitArtKind::OkwHeavyTank,
                "data/art/armies/west_german/vehicles/king_tiger_sdkfz_182/king_tiger_sdkfz_182.rgm",
            ),
            (
                UnitArtKind::OkwHmgGun,
                "data/art/armies/west_german/weapons/mg34_heavy_tripod/mg34_heavy_tripod.rgm",
            ),
            (
                UnitArtKind::OkwAtGun,
                "data/art/armies/west_german/weapons/raketenwerfer/raketenwerfer.rgm",
            ),
            (
                UnitArtKind::OkwHq,
                "data/art/armies/west_german/structures/west_german_command_post/west_german_command_post.rgm",
            ),
            (
                UnitArtKind::OkwBuilding1,
                "data/art/armies/west_german/structures/base_building_01/base_building_01.rgm",
            ),
            (
                UnitArtKind::OkwBuilding2,
                "data/art/armies/west_german/structures/base_building_02/base_building_02.rgm",
            ),
            (
                UnitArtKind::OkwTankDepot,
                "data/art/armies/west_german/structures/base_building_03/base_building_03.rgm",
            ),
            (
                UnitArtKind::BritishInfantry,
                "data/art/armies/british/soldiers/tommy/tommy.rgm",
            ),
            (
                UnitArtKind::BritishTank,
                "data/art/armies/british/vehicles/cromwell/cromwell.rgm",
            ),
            (
                UnitArtKind::BritishHeavyTank,
                "data/art/armies/british/vehicles/churchill/churchill.rgm",
            ),
            (
                UnitArtKind::BritishHmgGun,
                "data/art/armies/british/weapons/vickers_hmg/vickers_hmg.rgm",
            ),
            // QF 6-pounder ships as the shared M1 57mm mesh.
            (
                UnitArtKind::BritishAtGun,
                "data/art/armies/aef/weapons/m1_57mm_antitank_gun/m1_57mm_antitank_gun.rgm",
            ),
            (
                UnitArtKind::BritishHq,
                british_retail_rgm(UnitArtKind::BritishHq).unwrap(),
            ),
            (
                UnitArtKind::BritishBuilding1,
                british_retail_rgm(UnitArtKind::BritishBuilding1).unwrap(),
            ),
            (
                UnitArtKind::BritishBuilding2,
                british_retail_rgm(UnitArtKind::BritishBuilding2).unwrap(),
            ),
            (
                UnitArtKind::BritishTankDepot,
                british_retail_rgm(UnitArtKind::BritishTankDepot).unwrap(),
            ),
            (
                UnitArtKind::SovietEngineer,
                "data/art/armies/soviet/soldiers/engineer/engineer.rgm",
            ),
            (
                UnitArtKind::GermanPioneer,
                "data/art/armies/german/soldiers/pioneer/pioneer.rgm",
            ),
            (
                UnitArtKind::UsfRearEchelon,
                "data/art/armies/aef/soldiers/rear_echelon_troop/rear_echelon_troop.rgm",
            ),
            (
                UnitArtKind::OkwSturmpioneer,
                "data/art/armies/west_german/soldiers/assault_pioneer/assault_pioneer.rgm",
            ),
            (
                UnitArtKind::BritishEngineer,
                "data/art/armies/british/soldiers/engineer/engineer.rgm",
            ),
            (
                UnitArtKind::SovietRifle,
                "data/art/armies/soviet/weapons/rifle_mosin_nagant/rifle_mosin_nagant.rgm",
            ),
            (
                UnitArtKind::SovietPtrs,
                "data/art/armies/soviet/weapons/rifle_ptrs41/rifle_ptrs41.rgm",
            ),
            (
                UnitArtKind::SovietDp28,
                "data/art/armies/soviet/weapons/lmg_dp28/lmg_dp28.rgm",
            ),
            (
                UnitArtKind::GermanRifle,
                "data/art/armies/german/weapons/rifle_kar98/rifle_kar98.rgm",
            ),
            (
                UnitArtKind::UsfRifle,
                "data/art/armies/aef/weapons/rifle_m1_garand/rifle_m1_garand.rgm",
            ),
            (
                UnitArtKind::OkwRifle,
                "data/art/armies/west_german/weapons/west_german_rifle_kar98/west_german_rifle_kar98.rgm",
            ),
            (
                UnitArtKind::BritishRifle,
                "data/art/armies/british/weapons/rifle_lee_enfield/rifle_lee_enfield.rgm",
            ),
            (
                UnitArtKind::SovietSvt,
                "data/art/armies/soviet/weapons/rifle_svt40/rifle_svt40.rgm",
            ),
            (
                UnitArtKind::SovietPpsh,
                "data/art/armies/soviet/weapons/smg_ppsh41/smg_ppsh41.rgm",
            ),
            (
                UnitArtKind::SovietMosinSniper,
                "data/art/armies/soviet/weapons/rifle_mosin_nagant_sniper/rifle_mosin_nagant_sniper.rgm",
            ),
            (
                UnitArtKind::SovietFlamethrower,
                "data/art/armies/soviet/weapons/flamethrower_roks3/flamethrower_roks3.rgm",
            ),
            (
                UnitArtKind::GermanMp40,
                "data/art/armies/german/weapons/smg_mp40/smg_mp40.rgm",
            ),
            (
                UnitArtKind::GermanMg42,
                "data/art/armies/german/weapons/mg42_light/mg42_light.rgm",
            ),
            (
                UnitArtKind::GermanStg44,
                "data/art/armies/west_german/weapons/smg_mp44_default/smg_mp44_default.rgm",
            ),
            (
                UnitArtKind::GermanPanzerschreck,
                "data/art/armies/german/weapons/panzerschreck/panzerschreck.rgm",
            ),
            (
                UnitArtKind::GermanSniperRifle,
                "data/art/armies/german/weapons/rifle_g43_sniper/rifle_g43_sniper.rgm",
            ),
            (
                UnitArtKind::GermanFlamethrower,
                "data/art/armies/german/weapons/flamethrower/flamethrower.rgm",
            ),
            (
                UnitArtKind::UsfCarbine,
                "data/art/armies/aef/weapons/rifle_m1_carbine/rifle_m1_carbine.rgm",
            ),
            (
                UnitArtKind::UsfBar,
                "data/art/armies/aef/weapons/rifle_m1918a2_browning/rifle_m1918a2_browning.rgm",
            ),
            (
                UnitArtKind::UsfBazooka,
                "data/art/armies/aef/weapons/bazooka_m9/bazooka_m9.rgm",
            ),
            (
                UnitArtKind::UsfThompson,
                "data/art/armies/aef/weapons/smg_m1_thompson/smg_m1_thompson.rgm",
            ),
            (
                UnitArtKind::UsfM1919,
                "data/art/armies/aef/weapons/lmg_m1919a6/lmg_m1919a6.rgm",
            ),
            (
                UnitArtKind::UsfFlamethrower,
                "data/art/armies/aef/weapons/flamethrower_m2/flamethrower_m2.rgm",
            ),
            (
                UnitArtKind::OkwStg44,
                "data/art/armies/west_german/weapons/smg_mp44_default/smg_mp44_default.rgm",
            ),
            (
                UnitArtKind::OkwMg34,
                "data/art/armies/west_german/weapons/lmg_mg34/lmg_mg34.rgm",
            ),
            (
                UnitArtKind::OkwFg42,
                "data/art/armies/west_german/weapons/rifle_fg42/rifle_fg42.rgm",
            ),
            (
                UnitArtKind::OkwPanzerschreck,
                "data/art/armies/german/weapons/panzerschreck/panzerschreck.rgm",
            ),
            (
                UnitArtKind::OkwFlamethrower,
                "data/art/armies/german/weapons/flamethrower/flamethrower.rgm",
            ),
            (
                UnitArtKind::BritishSniperRifle,
                "data/art/armies/british/weapons/rifle_lee_enfield/rifle_lee_enfield.rgm",
            ),
            (
                UnitArtKind::BritishSten,
                british_retail_rgm(UnitArtKind::BritishSten).unwrap(),
            ),
            (
                UnitArtKind::BritishBren,
                "data/art/armies/british/weapons/bren_gun/bren_gun.rgm",
            ),
            (
                UnitArtKind::BritishPiat,
                "data/art/armies/british/weapons/piat/piat.rgm",
            ),
            (
                UnitArtKind::BritishVickersK,
                "data/art/armies/british/weapons/lmg_vickers/lmg_vickers.rgm",
            ),
            (
                UnitArtKind::BritishFlamethrower,
                "data/art/armies/german/weapons/flamethrower/flamethrower.rgm",
            ),
            (
                UnitArtKind::MineDetector,
                "data/art/armies/common/props/mine_detector/mine_detector.rgm",
            ),
            (
                UnitArtKind::SovietShock,
                "data/art/armies/soviet/soldiers/shock_troop/shock_troop.rgm",
            ),
            (
                UnitArtKind::SovietEngineerFlame,
                "data/art/armies/soviet/soldiers/engineer/engineer.rgm",
            ),
            (
                UnitArtKind::SovietEngineerSweep,
                "data/art/armies/soviet/soldiers/engineer/engineer.rgm",
            ),
            (
                UnitArtKind::SovietGuardsDp28,
                "data/art/armies/soviet/soldiers/elite_rifleman_cape/elite_rifleman_cape.rgm",
            ),
            (
                UnitArtKind::GermanGrenadierLmg,
                "data/art/armies/german/soldiers/grenadier/grenadier.rgm",
            ),
            (
                UnitArtKind::GermanPioneerFlame,
                "data/art/armies/german/soldiers/pioneer/pioneer.rgm",
            ),
            (
                UnitArtKind::GermanPioneerSweep,
                "data/art/armies/german/soldiers/pioneer/pioneer.rgm",
            ),
            (
                UnitArtKind::GermanPanzerSchreck,
                "data/art/armies/german/soldiers/panzer_grenadier/panzer_grenadier.rgm",
            ),
            (
                UnitArtKind::UsfRifleBar,
                "data/art/armies/aef/soldiers/rifleman/rifleman.rgm",
            ),
            (
                UnitArtKind::UsfRifleBazooka,
                "data/art/armies/aef/soldiers/rifleman/rifleman.rgm",
            ),
            (
                UnitArtKind::UsfRearBazooka,
                "data/art/armies/aef/soldiers/rear_echelon_troop/rear_echelon_troop.rgm",
            ),
            (
                UnitArtKind::UsfRearFlame,
                "data/art/armies/aef/soldiers/rear_echelon_troop/rear_echelon_troop.rgm",
            ),
            (
                UnitArtKind::UsfRearSweep,
                "data/art/armies/aef/soldiers/rear_echelon_troop/rear_echelon_troop.rgm",
            ),
            (
                UnitArtKind::UsfParatrooper,
                "data/art/armies/aef/soldiers/paratrooper/paratrooper.rgm",
            ),
            (
                UnitArtKind::UsfParatrooperLmg,
                "data/art/armies/aef/soldiers/paratrooper/paratrooper.rgm",
            ),
            (
                UnitArtKind::UsfRanger,
                "data/art/armies/aef/soldiers/ranger/ranger.rgm",
            ),
            (
                UnitArtKind::UsfPathfinder,
                "data/art/armies/aef/soldiers/pathfinder/pathfinder.rgm",
            ),
            (
                UnitArtKind::OkwVolksStg,
                "data/art/armies/west_german/soldiers/volksgrenadier/volksgrenadier.rgm",
            ),
            (
                UnitArtKind::OkwSturmSchreck,
                "data/art/armies/west_german/soldiers/assault_pioneer/assault_pioneer.rgm",
            ),
            (
                UnitArtKind::OkwSturmFlame,
                "data/art/armies/west_german/soldiers/assault_pioneer/assault_pioneer.rgm",
            ),
            (
                UnitArtKind::OkwSturmSweep,
                "data/art/armies/west_german/soldiers/assault_pioneer/assault_pioneer.rgm",
            ),
            (
                UnitArtKind::OkwOber,
                "data/art/armies/west_german/soldiers/honour_guard/honour_guard.rgm",
            ),
            (
                UnitArtKind::OkwOberMg34,
                "data/art/armies/west_german/soldiers/honour_guard/honour_guard.rgm",
            ),
            (
                UnitArtKind::OkwFallschirm,
                "data/art/armies/west_german/soldiers/fallschirmjaeger/fallschirmjaeger.rgm",
            ),
            (
                UnitArtKind::BritishSectionBren,
                "data/art/armies/british/soldiers/tommy/tommy.rgm",
            ),
            (
                UnitArtKind::BritishSectionPiat,
                "data/art/armies/british/soldiers/tommy/tommy.rgm",
            ),
            (
                UnitArtKind::BritishEngineerFlame,
                "data/art/armies/british/soldiers/engineer/engineer.rgm",
            ),
            (
                UnitArtKind::BritishEngineerSweep,
                "data/art/armies/british/soldiers/engineer/engineer.rgm",
            ),
            (
                UnitArtKind::BritishCommando,
                british_retail_rgm(UnitArtKind::BritishCommando).unwrap(),
            ),
            (
                UnitArtKind::BritishBofors,
                british_retail_rgm(UnitArtKind::BritishBofors).unwrap(),
            ),
            (
                UnitArtKind::BritishSeventeenPounder,
                british_retail_rgm(UnitArtKind::BritishSeventeenPounder).unwrap(),
            ),
            (
                UnitArtKind::BritishSlitTrench,
                british_retail_rgm(UnitArtKind::BritishSlitTrench).unwrap(),
            ),
            (
                UnitArtKind::BritishSniper,
                "data/art/armies/british/soldiers/sniper/sniper.rgm",
            ),
            (
                UnitArtKind::CapturePointBase,
                "data/art/gameplay/bonus_points/victorypoint/victorypoint.rgm",
            ),
            (
                UnitArtKind::SandbagWall,
                "data/art/environment/objects/defenses/sandbags/sandbag_wall_01/sandbag_wall_01.rgm",
            ),
            (
                UnitArtKind::SovietSandbagWall,
                "data/art/environment/objects/defenses/sandbags/sandbag_dirtwall_long_01/sandbag_dirtwall_long_01.rgm",
            ),
            (
                UnitArtKind::BarbedWire,
                "data/art/armies/soviet/structures/al_barbed_wire/al_barbed_wire.rgm",
            ),
            (
                UnitArtKind::LandMine,
                "data/art/armies/soviet/structures/mine_tm35_planted/mine_tm35_planted.rgm",
            ),
            (UnitArtKind::M7LightMine, M7_LIGHT_MINE_RGM),
            (
                UnitArtKind::TankTrap,
                "data/art/armies/soviet/structures/al_tank_trap/al_tank_trap.rgm",
            ),
            (
                UnitArtKind::FightingPosition,
                "data/art/armies/aef/structures/aef_fighting_position/aef_fighting_position.rgm",
            ),
            (
                UnitArtKind::UsfMgNest,
                "data/art/armies/aef/structures/aef_mg_nest/aef_mg_nest.rgm",
            ),
            (
                UnitArtKind::BritishMgPit,
                "data/art/armies/british/structures/pit_mg/pit_mg.rgm",
            ),
            (
                UnitArtKind::MortarPit,
                "data/art/armies/soviet/structures/mortar_emplacement/mortar_emplacement.rgm",
            ),
            (
                UnitArtKind::Pak43Emplacement,
                "data/art/armies/german/structures/antitank_88mm_pak43_sandbags/antitank_88mm_pak43_sandbags.rgm",
            ),
        ];

        let roster_targets = ROSTER_RETAIL_KINDS
            .iter()
            .filter_map(|&kind| roster_retail_rgm(kind).map(|path| (kind, path)));
        let medic_targets = ATTENDANT_MEDIC_KINDS
            .iter()
            .filter_map(|&kind| attendant_retail_rgm(kind).map(|path| (kind, path)));
        let m18_targets = M18_RETAIL_KINDS
            .iter()
            .filter_map(|&kind| m18_retail_rgm(kind).map(|path| (kind, path)));
        let m20_targets = M20_RETAIL_KINDS
            .iter()
            .filter_map(|&kind| m20_retail_rgm(kind).map(|path| (kind, path)));
        let m22_targets = M22_RETAIL_KINDS
            .iter()
            .chain(M22_AIRCRAFT_KINDS.iter())
            .filter_map(|&kind| m22_retail_rgm(kind).map(|path| (kind, path)));
        let m55_targets = M55_AIRCRAFT_KINDS
            .iter()
            .chain(M55_PROJECTILE_KINDS.iter())
            .filter_map(|&kind| m55_retail_rgm(kind).map(|path| (kind, path)));
        let m25_targets = M25_RETAIL_KINDS
            .iter()
            .filter_map(|&kind| m25_retail_rgm(kind).map(|path| (kind, path)));
        let m28_targets = M28_RETAIL_KINDS
            .iter()
            .filter_map(|&kind| m28_retail_rgm(kind).map(|path| (kind, path)));
        let m57_targets = M57_RETAIL_KINDS
            .iter()
            .filter_map(|&kind| m57_retail_rgm(kind).map(|path| (kind, path)));
        let m62_targets = M62_RETAIL_KINDS
            .iter()
            .filter_map(|&kind| m62_retail_rgm(kind).map(|path| (kind, path)));
        let m66_targets = M66_RETAIL_KINDS
            .iter()
            .filter_map(|&kind| m66_retail_rgm(kind).map(|path| (kind, path)));
        let targets = targets
            .into_iter()
            .chain(roster_targets)
            .chain(medic_targets)
            .chain(m18_targets)
            .chain(m20_targets)
            .chain(m22_targets)
            .chain(m55_targets)
            .chain(m25_targets)
            .chain(m28_targets)
            .chain(m57_targets)
            .chain(m62_targets)
            .chain(m66_targets)
            .chain(BLUEPRINT_MODELS)
            .chain(crate::gunners::targets())
            .chain(crate::air_drops::CRATES);
        targets.collect()
    }

    /// Parse each `(kind, .rgm)` target, apply its retail fix-ups and cache every
    /// texture its materials name. Missing or unparsable files are skipped.
    pub(crate) fn load_targets<'a>(
        vfs: &Vfs,
        targets: impl IntoIterator<Item = (UnitArtKind, &'a str)>,
    ) -> Self {
        let (mut art, wanted) = Self::read_models(vfs, targets);
        let read = |path: String| Some((RgtTexture::parse(&vfs.read(&path).ok()?).ok()?, path));
        make_each(wanted, read, |(tex, path)| {
            art.textures.insert(path, tex);
        });
        art
    }

    /// All but the textures, and the paths of those.
    fn read_models<'a>(
        vfs: &Vfs,
        targets: impl IntoIterator<Item = (UnitArtKind, &'a str)>,
    ) -> (Self, Vec<String>) {
        let mut models = HashMap::new();
        let mut stock_models = HashMap::new();
        let mut folded = HashMap::new();
        let mut wanted = std::collections::BTreeSet::new();
        let mut mesh_sets = HashMap::new();
        let mut looks = HashMap::new();
        let mut drills = HashMap::new();
        let mut hulls = HashMap::new();
        // Retail soldier bodies carry no head: `completemotiontree.abp` hangs one of the
        // 13 shared `basehead.rgm` faces (plus common hands) on every infantry skeleton.
        let basehead = vfs.read(BASEHEAD_RGM).ok();

        for (kind, path) in targets {
            let Ok(bytes) = vfs.read(path) else {
                continue;
            };
            // Ground vehicles split their vet / upgrade / pintle strips and spinning
            // wheels into parts of their own (retail `.rgo` mesh sets), and wear the
            // pintle MG model their `.abp` hangs on the gunner bone.
            let vehicle = is_ground_vehicle_rgm(path) && !kind.is_infantry() && !kind.is_rifle();
            // BUG-117: a towed gun (ZiS-3, PaK 40) lifts its road wheels into parts of
            // their own so they roll while the crew pushes it.
            let towed = !vehicle && is_towed_gun_rgm(path) && !kind.is_infantry() && !kind.is_rifle();
            let sets = if vehicle { read_mesh_sets(vfs, path) } else { Vec::new() };
            let bakes_abp_pintle = vehicle
                && !matches!(kind, UnitArtKind::SovietScoutCar | UnitArtKind::OkwKubelwagen);
            let parsed = if let Some((model, its)) = crate::structure_looks::read(vfs, kind, path, &bytes) {
                looks.insert(kind, its);
                Ok(model)
            } else if crate::gunners::is_crew(kind) {
                let Some((model, drill)) = crate::gunners::read(vfs, kind, &bytes, basehead.as_deref()) else {
                    continue;
                };
                drills.insert(kind, drill);
                Ok(model)
            } else if crate::air_drops::CRATES.iter().any(|c| c.0 == kind) {
                let Some(model) = crate::props::parse_intact(vfs, path, &bytes) else {
                    continue;
                };
                Ok(model)
            } else if vehicle || towed {
                parse_vehicle_rgm(&bytes, |_| false, &sets)
            } else if M66_RETAIL_KINDS.contains(&kind) {
                parse_healthy_structure_rgm(&bytes, &read_mesh_sets(vfs, path))
            } else if kind == UnitArtKind::BritishSlitTrench {
                // M75 (BUG-429): the finished trench with its timber lip and sandbags, plus
                // its dark sunken interior; not every build and damage state at once.
                RgmModel::parse_with_strip_filter(&bytes, slit_trench_strip_shown).map(|mut m| {
                    add_trench_interior(&mut m);
                    m
                })
            } else {
                parse_deployed_rgm(path, &bytes)
            };
            let Ok(mut model) = parsed else {
                continue;
            };
            // M68 BUG-260: the barrel, cradle and shield ride their own traverse part.
            if towed {
                crate::at_gun::split_towed_gun_traverse(&mut model);
            }
            repair_texture_refs(vfs, &mut model);
            if let Some(subs) = crate::team_weapon_rig::read_folded(kind, &bytes) {
                folded.insert(kind, subs);
            }
            if bakes_abp_pintle {
                attach_abp_pintle_guns(vfs, path, &mut model);
            }
            if has_stock_variant(kind) {
                let stock = if vehicle {
                    parse_vehicle_rgm(&bytes, is_quad_fifty_strip, &sets)
                } else {
                    parse_stock_halftrack_rgm(path, &bytes)
                };
                if let Ok(mut stock) = stock {
                    if bakes_abp_pintle {
                        attach_abp_pintle_guns(vfs, path, &mut stock);
                    }
                    if !stock.submeshes.is_empty() {
                        stock_models.insert(kind, stock);
                    }
                }
            }
            if !sets.is_empty() {
                mesh_sets.insert(kind, sets);
            }
            if kind == UnitArtKind::SovietScoutCar {
                // The M3A1 hull has no gun geometry. Retail hangs the .50 and the
                // rear .30 off pintle bones via the `.abp`. Bake them onto the hull
                // so the spawn path, which only draws this model, keeps the guns.
                attach_m3a1_pintle_guns(vfs, &mut model);
            }
            if let Some(pack) = retail_skin_pack(kind) {
                apply_skin_pack(vfs, &mut model, pack);
            }
            if kind == UnitArtKind::OkwKubelwagen {
                // The Kübelwagen's driver, pintle gunner and MG34 are separate retail
                // models composed by `kubelwagen.abp` and `crew_ext`. Bake them on.
                attach_kubelwagen_crew_and_mg34(vfs, &mut model, basehead.as_deref());
            }
            if model.submeshes.is_empty() {
                continue;
            }
            if kind.is_infantry() && !kind.is_rifle()
                && let Some(lib) = basehead.as_deref() {
                    attach_basehead(kind, &mut model, lib);
                }
            let refs = model.materials.values().flat_map(material_texture_refs);
            wanted.extend(refs.filter_map(|tex_ref| BlueprintArtIndex::resolve_rgt_path(vfs, &tex_ref)));
            if let Some(hull) = painted_hull(vfs, kind, path, &model) {
                hulls.insert(kind, hull);
            }
            models.insert(kind, model);
        }

        let folded_tripods = (models.keys().any(|k| is_tripod_hmg_kind(*k)))
            .then(|| crate::tripod_packing::read(vfs))
            .flatten()
            .unwrap_or_default();

        let art = Self {
            models,
            stock_models,
            textures: HashMap::new(),
            sheets: HashMap::new(),
            mesh_sets,
            looks,
            drills,
            folded,
            folded_tripods,
            hulls,
        };
        (art, wanted.into_iter().collect())
    }
}

/// The material of `model` that is its coat of paint: of the sheets retail has in winter paint as
/// well, the one that covers the most. An aircraft has only its one. Gun metal, mines and wire
/// have no coat.
pub(crate) fn painted_hull(vfs: &Vfs, kind: UnitArtKind, path: &str, model: &RgmModel) -> Option<String> {
    if !kind.is_armour() {
        return None;
    }
    let covers = |name: &str| -> usize {
        model.submeshes.iter().filter(|s| s.material_name.eq_ignore_ascii_case(name)).map(|s| s.indices.len()).sum()
    };
    let paint = |m: &poz2_art::RgmMaterial| {
        let sheet = BlueprintArtIndex::resolve_rgt_path(vfs, m.diffuse_tex.as_deref()?)?;
        crate::map_skins::skinned_path(vfs, &sheet, &[WINTER_SKIN.to_string()])
    };
    let most = |any: bool| {
        let sheets = model.materials.iter().filter(|(_, m)| if any { m.diffuse_tex.is_some() } else { paint(m).is_some() });
        sheets.map(|(name, _)| (covers(name), name)).filter(|(n, _)| *n > 0).max().map(|(_, name)| name.clone())
    };
    most(false).or_else(|| is_ground_vehicle_rgm(path).then(|| most(true)).flatten())
}

/// Shared soldier head library (13 faces, 3 hand sets, 32 cinematic eye poses).
pub(crate) const BASEHEAD_RGM: &str = "data/art/armies/common/base/basehead/basehead.rgm";

/// `basehead.rgo` `_basehead_mesh` race tags for heads `1..=13`.
const BASEHEAD_RACE: [&str; 13] = [
    "common", "soviet", "soviet", "soviet", "soviet", "soviet", "common", "soviet", "common",
    "german", "common", "german", "german",
];

/// Deterministic race-appropriate basehead variant (`1..=13`) for a unit kind:
/// Soviet kinds draw from soviet+common faces, Wehrmacht/OKW from german+common, and
/// AEF/British from the common faces.
pub(crate) fn basehead_variant(kind: UnitArtKind) -> usize {
    let name = format!("{kind:?}");
    let race = if name.starts_with("Soviet") {
        "soviet"
    } else if name.starts_with("German") || name.starts_with("Okw") {
        "german"
    } else {
        "common"
    };
    let pool: Vec<usize> = (1..=13)
        .filter(|&n| matches!(BASEHEAD_RACE[n - 1], "common") || BASEHEAD_RACE[n - 1] == race)
        .collect();
    let hash = name.bytes().fold(0x811c_9dc5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    pool[hash as usize % pool.len()]
}

/// `true` when a material is bare skin (basehead faces or a body's own head/face material).
pub(crate) fn is_skin_material(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("base_head")
        || n.contains("face")
        || (n.contains("head") && !n.contains("headgear"))
}

/// Attach a retail basehead face (and common hands when the body has none) to an infantry
/// model. Palette bones the soldier skeleton lacks (conscripts have no finger joints) are
/// rebound rigidly to their nearest ancestor that it does have.
pub(crate) fn attach_basehead(kind: UnitArtKind, model: &mut RgmModel, basehead: &[u8]) {
    if !model
        .bones
        .iter()
        .any(|b| b.name.eq_ignore_ascii_case("metarig_head"))
    {
        return;
    }
    let has_head = model
        .submeshes
        .iter()
        .any(|s| is_skin_material(&s.material_name));
    let has_hands = model
        .submeshes
        .iter()
        .any(|s| has_ascii_ignore_case(&s.material_name, "hand"));
    if has_head && has_hands {
        return;
    }
    let head_strip = format!("geo_base_head_{:02}", basehead_variant(kind));
    let Ok(lib) = RgmModel::parse_with_strip_filter(basehead, |strip| {
        let l = strip.to_ascii_lowercase();
        // `GEO_AT_hands` / `GEO_Vehicle_hands` are alternate poses of the same hands, and
        // the `eye_hider` LOD selector keeps the eyes for cinematic close-ups only.
        (!has_head && l == head_strip) || (!has_hands && l == "geo_base_hands")
    }) else {
        return;
    };
    let lib_world = bone_world_mats(&lib.bones);
    for mut sub in lib.submeshes {
        rebind_missing_palette_bones(&mut sub, &lib.bones, &lib_world, &model.bones);
        let key = sub.material_name.to_ascii_lowercase();
        if let Some(mat) = lib.materials.get(&key) {
            model.materials.entry(key).or_insert_with(|| mat.clone());
        }
        model.submeshes.push(sub);
    }
}

/// Retail team weapons (`mg42_heavy_tripod`, `mg34_heavy_tripod`, ...) pack a second,
/// folded copy of every part as `Carried_<part>` strips, skinned to `carried_*` bones and
/// shown only while the crew carries the gun. Drawn in the rest pose it lies on the
/// ground inside the deployed gun, which made the MG42 look broken. Keep a `Carried_`
/// strip only when the model has no deployed strip of the same name.
pub(crate) fn is_carried_duplicate_strip(name: &str, all: &[String]) -> bool {
    let Some(rest) = name
        .get(..8)
        .filter(|p| p.eq_ignore_ascii_case("carried_"))
        .map(|_| &name[8..])
    else {
        return false;
    };
    all.iter().any(|other| other.eq_ignore_ascii_case(rest))
}

/// Milestone 28: whether strip `name` of a team-weapon or vehicle `.rgm` is geometry the
/// retail `.abp` only shows in another state, never on a live, deployed unit. `all` is
/// every strip name of the model. Found across the 163 playable squads' meshes:
///
/// - carried poses: `Carried_<part>` twins (MG42, MG34) and `GEO_81mm_Carried01..07`
///   (M1 81mm, also on the M21) or `GEO_vickers_carried` (Vickers);
/// - the mortar its crew dropped: `*_abandonDrop` (GrW 34), `*_abandon_dropped` (PM-41);
/// - destruction debris: `CRS_*` (Sherman, Easy 8, Stuart, M8A1, Churchill, Jagdtiger),
///   `WRK_*` (57mm / 6-pounder), `DST_*_orphan` (M2HB) and the Tiger's `orphans_wheel_*`
///   / `orphan_Hatch_*`;
/// - the folded twin of a part (`rifle_ptrs41_folded` beside `rifle_ptrs41`);
/// - `LOD_healthy_*` reductions beside the full `healthy_*` parts (ML-20).
///
/// Lone parts with no deployed counterpart stay.
/// Retail `.rgm` the Milestone 28 table records for a vehicle squad's hull.
fn m28_retail_vehicle_mesh(sbps: &str) -> Option<&'static str> {
    use crate::gui::squad_asset_audit::{RetailMeshClass, retail_squad_assets};
    retail_squad_assets(sbps)
        .filter(|row| row.mesh_class == RetailMeshClass::Vehicle && !row.mesh.is_empty())
        .map(|row| row.mesh)
}

fn retail_rgm_table() -> &'static (HashMap<UnitArtKind, &'static str>, HashMap<&'static str, UnitArtKind>) {
    static TABLE: std::sync::OnceLock<(HashMap<UnitArtKind, &'static str>, HashMap<&'static str, UnitArtKind>)> =
        std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let (mut by_kind, mut by_path) = (HashMap::new(), HashMap::new());
        for (kind, path) in PreloadedUnitArt::retail_targets() {
            by_kind.entry(kind).or_insert(path);
            by_path.entry(path).or_insert(kind);
        }
        (by_kind, by_path)
    })
}

/// Retail `.rgm` a unit kind loads.
pub(crate) fn retail_rgm_of(kind: UnitArtKind) -> Option<&'static str> {
    retail_rgm_table().0.get(&kind).copied()
}

/// First unit kind (in load order) whose model is this retail `.rgm`.
pub(crate) fn retail_kind_for_rgm(path: &str) -> Option<UnitArtKind> {
    retail_rgm_table().1.get(path).copied()
}

pub(crate) fn is_hidden_state_strip(name: &str, all: &[String]) -> bool {
    if is_carried_duplicate_strip(name, all) {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    if lower.contains("carried") {
        return all
            .iter()
            .any(|other| !other.to_ascii_lowercase().contains("carried"));
    }
    // A mortar's copy that its crew left lying (GrW 34, PM-41): one lay in every set-up mortar.
    if crate::team_weapon_rig::is_dropped_strip(&lower) {
        return all.iter().any(|other| !crate::team_weapon_rig::is_dropped_strip(other));
    }
    if ["crs_", "wrk_", "dst_"].iter().any(|p| lower.starts_with(p)) || lower.contains("orphan") {
        return true;
    }
    // The le.IG 18's and Raketenwerfer's loading round waits 0.2 to 0.9 m under the
    // ground until the reload animation lifts it into the breech.
    if lower == "geo_bullet" {
        return all.len() > 1;
    }
    if let Some(open) = lower.strip_suffix("_folded") {
        return all.iter().any(|other| other.eq_ignore_ascii_case(open));
    }
    if let Some(rest) = lower.strip_prefix("lod_") {
        let family = rest.split('_').next().unwrap_or(rest);
        return !family.is_empty()
            && all.iter().any(|other| {
                let o = other.to_ascii_lowercase();
                !o.starts_with("lod_")
                    && (o == rest || o.starts_with(&format!("{family}_")))
            });
    }
    false
}

/// Whether a submesh material is a wreck skin (`sherman_wreck`, `m5a1_stuart_wreak`,
/// `MAT_Tiger_Wrecked`): only destroyed hulls wear one.
pub(crate) fn is_wreck_material(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("wreck") || lower.contains("wreak")
}

/// Parse a unit `.rgm`. Team-weapon and vehicle models leave out every strip the retail
/// `.abp` hides on a live unit ([`is_hidden_state_strip`]) and every wreck-skinned
/// submesh ([`is_wreck_material`]).
pub(crate) fn parse_deployed_rgm(path: &str, bytes: &[u8]) -> poz2_art::Result<RgmModel> {
    parse_deployed_rgm_without(path, bytes, |_| false)
}

/// [`parse_deployed_rgm`], also leaving out every strip `drop` names.
fn parse_deployed_rgm_without(
    path: &str,
    bytes: &[u8],
    drop: impl Fn(&str) -> bool,
) -> poz2_art::Result<RgmModel> {
    if !path.contains("/weapons/") && !path.contains("/vehicles/") {
        return RgmModel::parse(bytes);
    }
    let names = std::cell::RefCell::new(Vec::<String>::new());
    let _ = RgmModel::parse_with_strip_filter(bytes, |n| {
        names.borrow_mut().push(n.to_string());
        false
    });
    let names = names.into_inner();
    let mut model = if names.iter().any(|n| is_hidden_state_strip(n, &names) || drop(n)) {
        RgmModel::parse_with_strip_filter(bytes, |n| !is_hidden_state_strip(n, &names) && !drop(n))?
    } else {
        RgmModel::parse(bytes)?
    };
    model.submeshes.retain(|s| !is_wreck_material(&s.material_name));
    Ok(model)
}

/// Strips of the M17 Quad .50 mount on the shared M5 half-track model
/// (`soviet/vehicles/halftrack/halftrack.rgm`, used by `m5_halftrack_mp`,
/// `m5_halftrack_usf_mp` and `m5_halftrack_british_mp`): `Quad50_Base`, `Quad50_Turret`,
/// `Quad50_guns`, `Quad50_Shield`, `Quad50_Site`, `Quad50_Ammobox_UL`, their goblins and
/// `Halftrack_Quad_50_Interior_Goblins`. Retail shows them only once the entity upgrade
/// `m5_halftrack_72k_aa_gun_package_mp` sets the `upgrade_quad50cal` animator state.
pub(crate) fn is_quad_fifty_strip(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("quad50") || lower.contains("quad_50")
}

/// Hulls whose stock (un-upgraded) look drops an upgrade-only mount: the M5 half-track
/// without its Quad .50.
pub(crate) fn has_stock_variant(kind: UnitArtKind) -> bool {
    kind == UnitArtKind::SovietHalftrack
}

/// The stock M5 half-track: the deployed model without any [`is_quad_fifty_strip`].
pub(crate) fn parse_stock_halftrack_rgm(path: &str, bytes: &[u8]) -> poz2_art::Result<RgmModel> {
    parse_deployed_rgm_without(path, bytes, is_quad_fifty_strip)
}

/// Rename palette entries missing from `skel` to their nearest ancestor present in it and
/// give them that ancestor's inverse bind (from `lib_bones` rest pose), so the vertices
/// follow the ancestor rigidly instead of collapsing onto the squad member origin.
fn rebind_missing_palette_bones(
    sub: &mut RgmSubmesh,
    lib_bones: &[RgmBone],
    lib_world: &[Mat4],
    skel: &[RgmBone],
) {
    let in_skel = |name: &str| skel.iter().any(|b| b.name.eq_ignore_ascii_case(name));
    for pb in &mut sub.bone_palette {
        if pb.name.eq_ignore_ascii_case("identity") || in_skel(&pb.name) {
            continue;
        }
        let Some(mut i) = lib_bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case(&pb.name))
        else {
            continue;
        };
        while lib_bones[i].parent >= 0 {
            i = lib_bones[i].parent as usize;
            if i >= lib_bones.len() {
                break;
            }
            if in_skel(&lib_bones[i].name) {
                pb.name = lib_bones[i].name.clone();
                pb.inv_bind_cols = lib_world[i].inverse().to_cols_array_2d();
                break;
            }
        }
    }
}

/// Every texture a unit material samples: diffuse, normal (or its `_nrm` sibling), and the
/// explicit specular/gloss maps environment-style materials carry.
/// M62: a texture ref the artist left as an absolute source path
/// (`d:\projects\coh2\assets\data\art\armies\soviet\weapons\pistol_nagant\pistol_nagant_dif.tga`),
/// cut back to its archive-relative name (`art\armies\...\pistol_nagant_dif`). `None` when
/// the ref holds no `art` folder.
pub(crate) fn archive_texture_ref(tex_ref: &str) -> Option<String> {
    let l = tex_ref.replace('/', "\\").to_ascii_lowercase();
    let start = if l.starts_with("art\\") { 0 } else { l.find("\\art\\")? + 1 };
    let rel = &l[start..];
    let stem = match rel.rsplit_once('.') {
        Some((stem, ext)) if !ext.contains('\\') => stem,
        _ => rel,
    };
    Some(stem.to_string())
}

/// M62: point every texture ref of `model` that does not resolve in the archive at the
/// archive-relative file it names ([`archive_texture_ref`]); without this the Nagant
/// revolver drew untextured and the P-47 propeller fx prop lost its texture. Returns how
/// many refs were repaired.
pub(crate) fn repair_texture_refs(vfs: &Vfs, model: &mut RgmModel) -> usize {
    let mut repaired = 0;
    for mat in model.materials.values_mut() {
        for slot in [
            &mut mat.diffuse_tex,
            &mut mat.alpha_tex,
            &mut mat.normal_tex,
            &mut mat.specular_tex,
            &mut mat.gloss_tex,
            &mut mat.occlusion_tex,
            &mut mat.dirt_tex,
            &mut mat.team_tex,
        ] {
            let Some(r) = slot.as_deref() else { continue };
            if BlueprintArtIndex::resolve_rgt_path(vfs, r).is_some() {
                continue;
            }
            // Some fx props name a `model\` folder the archive flattens away
            // (`p47_propeller_00\model\p47_propeller` ships as `p47_propeller_00\p47_propeller`).
            let fixed = archive_texture_ref(r).and_then(|f| {
                [f.clone(), f.replace("\\model\\", "\\")]
                    .into_iter()
                    .find(|c| BlueprintArtIndex::resolve_rgt_path(vfs, c).is_some())
            });
            if let Some(fixed) = fixed {
                *slot = Some(fixed);
                repaired += 1;
            }
        }
    }
    repaired
}

fn material_texture_refs(mat: &poz2_art::RgmMaterial) -> Vec<String> {
    let normal = mat.normal_tex.clone().or_else(|| mat.sibling_tex("nrm"));
    [
        mat.diffuse_tex.clone(),
        normal,
        mat.specular_tex.clone(),
        mat.gloss_tex.clone(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Parsed `.rgm` `FOLDSKEL` hierarchy ready for spawning per-soldier GPU skinning joints.
#[derive(Debug, Clone)]
pub struct UnitSkeleton {
    pub bones: Vec<RgmBone>,
    /// Lowercase bone name for O(1) lookup against `.rga` `DATACHRC` channels.
    pub bone_keys: Vec<String>,
    /// Index of the `"rifle_bone"` joint attached to `"metarig_ribcage"` (for handheld rifles).
    pub rifle_bone_index: Option<usize>,
}

/// GPU skinning binding metadata for one submesh part of an infantry `.rgm`.
#[derive(Debug, Clone)]
pub struct SubmeshSkinData {
    pub inverse_bindposes: Handle<SkinnedMeshInverseBindposes>,
    /// Maps each palette index (`0..palette.len()`) to `Some(skel_bone_idx)` or `None` for `"identity"`.
    pub palette_to_skel: Vec<Option<usize>>,
}

/// What a bone of a handheld's palette rides on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeldJoint {
    /// The soldier's own node (`"identity"`).
    Soldier,
    /// The weapon in his hands: his animated `rifle_bone`.
    Hands,
    /// This joint of his body: the fuel tank of a flamethrower is strapped to his back.
    Body(String),
}

/// One handheld submesh with the soldier's joint each of its palette bones is bound to.
#[derive(Debug, Clone)]
pub struct RiflePartData {
    pub mesh: Handle<Mesh>,
    pub material: Handle<StandardMaterial>,
    pub inverse_bindposes: Handle<SkinnedMeshInverseBindposes>,
    pub palette: Vec<HeldJoint>,
}

#[derive(Resource, Default)]
pub struct UnitRenderLibrary {
    pub parts: HashMap<UnitArtKind, Vec<(Handle<Mesh>, Handle<StandardMaterial>)>>,
    /// Anatomical part kind & pivot per submesh (`Body`, `Turret`, `Barrel`) for independent tank turrets!
    pub part_roles: HashMap<UnitArtKind, Vec<(MeshPartKind, [f32; 3])>>,
    /// Skeletal rest-pose hierarchy for animated infantry models (all 5 factions).
    pub skeletons: HashMap<UnitArtKind, UnitSkeleton>,
    /// Per-submesh GPU inverse bindposes and palette-to-skeleton mappings for infantry.
    pub skin_palettes: HashMap<UnitArtKind, Vec<Option<SubmeshSkinData>>>,
    /// Handheld small arms bound to the soldier `rifle_bone` (rifles, SMGs, LMGs, launchers).
    pub rifle_parts: HashMap<UnitArtKind, Vec<RiflePartData>>,
    /// Model-space AABB `(min, max)` of each static model, for fitting field defenses to their segment.
    pub bounds: HashMap<UnitArtKind, (Vec3, Vec3)>,
    /// Stock look of kinds with [`has_stock_variant`] (the M5 half-track without its
    /// Quad .50, every part on the hull), drawn until the squad buys the upgrade.
    pub stock_parts: HashMap<UnitArtKind, Vec<(Handle<Mesh>, Handle<StandardMaterial>)>>,
    /// Milestone 37 extras of each vehicle part, index-aligned with `parts` (vet /
    /// upgrade toggles, tread scroll, spinning wheels). Absent when no part has any.
    pub part_meta: HashMap<UnitArtKind, Vec<VehiclePartMeta>>,
    /// The same for `stock_parts`.
    pub stock_part_meta: HashMap<UnitArtKind, Vec<VehiclePartMeta>>,
    /// Muzzles of the pintle MG models baked on each hull.
    pub pintle_muzzles: HashMap<UnitArtKind, Vec<PintleMuzzle>>,
    /// Tip of each vehicle's main gun.
    pub cannon_muzzles: HashMap<UnitArtKind, CannonMuzzle>,
    /// #79: where the barrel of each handheld ends, in the space of the soldier's `rifle_bone`.
    pub held_muzzles: HashMap<UnitArtKind, Vec3>,
    /// The four barrel tips of a hull that can carry the Quad .50 (issue #86), in firing order.
    pub quad_muzzles: HashMap<UnitArtKind, Vec<CannonMuzzle>>,
    /// Where each vehicle's armour is, for what a round strikes off it.
    pub(crate) plates: HashMap<UnitArtKind, crate::hull_plates::HullPlates>,
    /// The turret of each vehicle that has one, for its flight off a wreck.
    pub turrets: HashMap<UnitArtKind, TurretShape>,
    /// Retail's burnt skin of a vehicle, by the healthy material it goes over
    /// (`tank_wrecks.rs`).
    pub(crate) wreck_skins: HashMap<AssetId<StandardMaterial>, Handle<Image>>,
    /// The part of a structure's mesh that goes over into the ground (`seated.rs`), by the
    /// mesh in `parts` or `looks` it was cut from.
    pub skirts: HashMap<AssetId<Mesh>, Handle<Mesh>>,
    /// Every look of each structure; `parts` has the whole, stock one.
    pub(crate) looks: HashMap<UnitArtKind, crate::structure_looks::LookParts>,
    /// What of each grounded model meets the ground (`footing.rs`).
    pub(crate) soles: HashMap<UnitArtKind, crate::footing::Sole>,
    /// How each machine gun of a nest is worked (`gunners.rs`).
    pub(crate) drills: HashMap<UnitArtKind, crate::gunners::Drill>,
    /// The folded copy of each gun that is carried on the shoulder ([`crate::team_weapon_rig`]).
    pub(crate) folded: HashMap<UnitArtKind, Vec<crate::team_weapon_rig::FoldedPart>>,
    /// Each tripod machine gun in the pieces it is taken down in.
    pub(crate) packed: HashMap<UnitArtKind, crate::tripod_packing::PackedGun>,
    /// Each material of a ground vehicle with the name it has in the model and what it was made
    /// from, for its winter coat.
    coat_src: HashMap<UnitArtKind, Vec<CoatSource>>,
    /// The material that is the coat of paint of each ([`painted_hull`]).
    hulls: HashMap<UnitArtKind, String>,
    /// The kinds looked over for a winter coat, with each plain material and the coat over it.
    coats: HashMap<UnitArtKind, Vec<(Handle<StandardMaterial>, Handle<StandardMaterial>)>>,
    /// The kinds whose coats are being made ([`sew_coat`]).
    coming: std::collections::HashSet<UnitArtKind>,
    /// Whether the vehicles wear their coats now.
    winter: bool,
    /// How often coats were let go of. Who keeps copies of materials drops them with that.
    pub(crate) hung_up: u32,
}

/// Whether the map that is loaded has its vehicles in winter paint.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct WinterPaint(pub bool);

impl WinterPaint {
    /// Where the scene wears retail's winter art, or the ground is snow or ice. Its
    /// `snow_depth` says nothing: green summer maps carry one too.
    pub(crate) fn for_map(vfs: &Vfs, map: &poz2_map::ScenarioMap) -> Self {
        Self(map.is_winter_climate() || crate::map_skins::of_map(vfs, map).iter().any(|skin| skin == WINTER_SKIN))
    }
}

/// A vehicle's material, its name in the model, and what it was made from.
pub(crate) type CoatSource = (Handle<StandardMaterial>, String, poz2_art::RgmMaterial);

/// #49: the folder beside a vehicle's textures with its winter paint. Retail's `ui_ext/skin_winter`
/// is empty on most vehicles, which means this one.
const WINTER_SKIN: &str = "winter";

/// A winter coat, made away from the frame that will show it.
pub(crate) struct NewCoat {
    /// The images of each material that has a coat, by its place among the [`CoatSource`]s. A
    /// handle is the image's place in `images`.
    sets: Vec<(usize, UnitMaterialImages)>,
    images: Vec<Image>,
}

/// Images kept until there is somewhere to put them, done as they are wanted there.
struct Bolt(Vec<Image>, Finish);

impl TextureStore for Bolt {
    fn put(&mut self, image: Image) -> Handle<Image> {
        self.0.push(image);
        crate::handle_from_u128(self.0.len() as u128 - 1)
    }

    fn finish(&self) -> Finish {
        self.1
    }
}

/// Reads and decodes the winter textures the archives have beside those of `src`: some ten
/// megabytes, too much for one frame of a match.
pub(crate) fn sew_coat(vfs: &Vfs, kind: UnitArtKind, src: &[CoatSource], finish: Finish) -> NewCoat {
    let materials = src.iter().enumerate().map(|(i, (_, _, m))| (i.to_string(), m.clone())).collect();
    let mut model = RgmModel { materials, submeshes: vec![], bones: vec![], markers: vec![] };
    crate::map_skins::wear(vfs, &mut model, &[WINTER_SKIN.to_string()]);
    let folder = format!("/skins/{WINTER_SKIN}/");
    model.materials.retain(|_, m| m.diffuse_tex.as_deref().is_some_and(|d| d.contains(&folder)));
    let mut art = PreloadedUnitArt::load_targets(vfs, []);
    for path in model.materials.values().flat_map(material_texture_refs) {
        if let Some(path) = BlueprintArtIndex::resolve_rgt_path(vfs, &path)
            && let Some(tex) = vfs.read(&path).ok().and_then(|b| RgtTexture::parse(&b).ok())
        {
            art.textures.insert(path, tex);
        }
    }
    art.models.insert(kind, model);
    let mut bolt = Bolt(Vec::new(), finish);
    let gpu = UnitGpuTextures::upload(&mut art, &mut bolt);
    let sets = art.models[&kind].materials.iter().map(|(i, m)| (i.parse().expect("its place in `src`"), gpu.material_set(m)));
    NewCoat { sets: sets.filter(|(_, set)| set.diffuse.is_some()).collect(), images: bolt.0 }
}

/// The winter coats of the vehicles: their own retail winter textures, on winter maps. A coat is
/// new materials over the plain ones, so that what is cached by material (burnt, camouflaged,
/// cloaked) cannot mix the two up, and it leaves the graphics card with the match.
impl UnitRenderLibrary {
    /// Whether `kind` is a ground vehicle nobody has looked for a winter coat for yet.
    pub(crate) fn wants_coat(&self, kind: UnitArtKind) -> bool {
        self.coat_src.contains_key(&kind) && !self.coats.contains_key(&kind) && !self.coming.contains(&kind)
    }

    /// Whether the coat of `kind` is still being made. Nothing of the kind is drawn until then.
    pub(crate) fn awaits_coat(&self, kind: UnitArtKind) -> bool {
        self.coming.contains(&kind)
    }

    pub(crate) fn in_winter_paint(&self) -> bool {
        self.winter
    }

    /// Notes that the coat of `kind` is being made, and says of what.
    pub(crate) fn order_coat(&mut self, kind: UnitArtKind) -> Vec<CoatSource> {
        self.coming.insert(kind);
        self.coat_src.get(&kind).cloned().unwrap_or_default()
    }

    /// Puts `kind` in its new coat.
    pub(crate) fn put_on(
        &mut self,
        kind: UnitArtKind,
        coat: NewCoat,
        materials: &mut Assets<StandardMaterial>,
        images: &mut dyn TextureStore,
    ) {
        let made: Vec<Handle<Image>> = coat.images.into_iter().map(|image| images.put(image)).collect();
        let real = |h: Option<Handle<Image>>| {
            let place = made.iter().enumerate().map(|(i, _)| crate::handle_from_u128::<Image>(i as u128));
            h.and_then(|h| Some(made[place.into_iter().position(|p| p == h)?].clone()))
        };
        let src = self.coat_src.get(&kind).cloned().unwrap_or_default();
        let mut pairs = Vec::new();
        let hull = self.hulls.get(&kind);
        let paint = coat.sets.iter().find(|(i, _)| Some(&src[*i].1) == hull).and_then(|(_, set)| set.paint);
        for (i, set) in coat.sets {
            let (plain, mkey, _) = &src[i];
            let set =
                UnitMaterialImages { diffuse: real(set.diffuse), normal: real(set.normal), orm: real(set.orm), paint, ..set };
            let coat = materials.add(winter_coat_material(kind, mkey, set));
            if let Some(burnt) = self.wreck_skins.get(&plain.id()).cloned() {
                self.wreck_skins.insert(coat.id(), burnt);
            }
            pairs.push((plain.clone(), coat));
        }
        self.coming.remove(&kind);
        // Empty when the archives have none, so they are not searched again.
        self.coats.insert(kind, pairs);
        self.repaint(kind);
    }

    /// A new map: every vehicle is back in its plain paint until its coat for this one is made.
    pub(crate) fn change_season(&mut self, winter: bool) {
        self.hang_up_the_coats();
        self.winter = winter;
    }

    pub(crate) fn has_coats(&self) -> bool {
        !self.coats.is_empty()
    }

    /// Takes every coat off and lets go of it: the next match has other vehicles, or none.
    pub(crate) fn hang_up_the_coats(&mut self) {
        self.winter = false;
        self.coming.clear();
        for kind in self.coats.keys().copied().collect::<Vec<_>>() {
            self.repaint(kind);
        }
        self.hung_up += u32::from(self.has_coats());
        for (_, coat) in self.coats.drain().flat_map(|(_, pairs)| pairs) {
            self.wreck_skins.remove(&coat.id());
        }
    }

    fn repaint(&mut self, kind: UnitArtKind) {
        let Some(pairs) = self.coats.get(&kind) else { return };
        for (_, mat) in self.parts.get_mut(&kind).into_iter().chain(self.stock_parts.get_mut(&kind)).flatten() {
            if let Some((plain, coat)) = pairs.iter().find(|(plain, coat)| mat == plain || mat == coat) {
                *mat = if self.winter { coat.clone() } else { plain.clone() };
            }
        }
    }
}

impl UnitRenderLibrary {
    pub fn upload(
        preloaded: &mut PreloadedUnitArt,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut dyn TextureStore,
        inv_bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
    ) -> Self {
        let gpu = UnitGpuTextures::upload(preloaded, images);
        Self::with_textures(preloaded, &gpu, meshes, materials, inv_bindposes)
    }

    /// The same with textures that are read when they are first worn: what they are made from,
    /// and which of them each kind wears.
    pub(crate) fn upload_bare(
        preloaded: &mut PreloadedUnitArt,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
        inv_bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
    ) -> (Self, Vec<LateSheet>, HashMap<UnitArtKind, Vec<usize>>) {
        let (gpu, late, worn_by) = UnitGpuTextures::reserve(preloaded, images);
        (Self::with_textures(preloaded, &gpu, meshes, materials, inv_bindposes), late, worn_by)
    }

    fn with_textures(
        preloaded: &mut PreloadedUnitArt,
        gpu: &UnitGpuTextures,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        inv_bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
    ) -> Self {

        let mut parts = HashMap::new();
        let mut part_roles = HashMap::new();
        let mut skeletons = HashMap::new();
        let mut skin_palettes = HashMap::new();
        let mut rifle_parts: HashMap<UnitArtKind, Vec<RiflePartData>> = HashMap::new();
        let mut bounds: HashMap<UnitArtKind, (Vec3, Vec3)> = HashMap::new();
        let mut stock_parts = HashMap::new();
        let mut part_meta = HashMap::new();
        let mut stock_part_meta = HashMap::new();
        let mut pintle_muzzles = HashMap::new();
        let mut cannon_muzzles = HashMap::new();
        let mut held_muzzles = HashMap::new();
        let mut quad_muzzles = HashMap::new();
        let mut plates = HashMap::new();
        let mut turrets = HashMap::new();
        let mut wreck_skins = HashMap::new();
        let mut coat_src: HashMap<UnitArtKind, Vec<_>> = HashMap::new();
        let mut skirts = HashMap::new();
        let mut looks = HashMap::new();
        let mut soles = HashMap::new();
        let mut folded = HashMap::new();
        let mut packed = HashMap::new();
        let no_sets: Vec<poz2_art::RgoMeshSet> = Vec::new();
        let stock: Vec<(UnitArtKind, RgmModel, bool)> = preloaded
            .stock_models
            .drain()
            .map(|(k, m)| (k, m, true))
            .collect();
        let full = preloaded.models.drain().map(|(k, m)| (k, m, false));
        for (kind, mut model, stock_variant) in full.collect::<Vec<_>>().into_iter().chain(stock) {
            if !stock_variant && let Some(bb) = model_bounds(&model) {
                bounds.insert(kind, bb);
            }
            let mut mat_handles: HashMap<String, Handle<StandardMaterial>> = HashMap::new();
            let mut normal_mapped: std::collections::HashSet<String> = Default::default();
            let mut summer_fallback: Option<Handle<StandardMaterial>> = None;
            // One light for the whole of a vehicle: its tracks and guns stay as dark beside its
            // paint as retail has them.
            let hull = preloaded.hulls.get(&kind).and_then(|name| model.materials.get(name));
            let paint = hull.and_then(|m| gpu.material_set(m).paint);
            for (mkey, m) in &model.materials {
                let set = UnitMaterialImages { paint, ..gpu.material_set(m) };
                let is_winter_mat = mkey.to_ascii_lowercase().contains("winter")
                    || m.diffuse_tex
                        .as_deref()
                        .is_some_and(|t| t.to_ascii_lowercase().contains("winter"));
                let has_tex = set.diffuse.is_some();
                if set.normal.is_some() {
                    normal_mapped.insert(mkey.clone());
                }
                let std_mat = unit_standard_material(kind, mkey, set);
                let mh = materials.add(std_mat);
                if kind.is_armour() && let Some(skin) = gpu.wreck_skin(&model, m) {
                    wreck_skins.insert(mh.id(), skin);
                }
                if has_tex && !is_winter_mat && summer_fallback.is_none() {
                    summer_fallback = Some(mh.clone());
                }
                if retail_rgm_of(kind).is_some_and(is_ground_vehicle_rgm) {
                    coat_src.entry(kind).or_default().push((mh.clone(), mkey.clone(), m.clone()));
                }
                mat_handles.insert(mkey.clone(), mh);
            }
            let fallback = summer_fallback.unwrap_or_else(|| {
                materials.add(StandardMaterial {
                    base_color: Color::srgb(0.42, 0.44, 0.39),
                    ..default()
                })
            });

            // Build skeleton lookup for animated infantry models (plus a child `rifle_bone`
            // attached to `metarig_ribcage` so real CoH2 rifles follow rifle.rga hands!).
            let mut skel_name_map: HashMap<String, usize> = HashMap::new();
            let enable_skinning =
                (kind.is_infantry() || crate::gunners::is_crew(kind) || kind == UnitArtKind::UsfParachute)
                    && !model.bones.is_empty();
            if enable_skinning {
                let mut bone_keys: Vec<String> = model
                    .bones
                    .iter()
                    .enumerate()
                    .map(|(idx, b)| {
                        let k = b.name.to_ascii_lowercase();
                        skel_name_map.entry(k.clone()).or_insert(idx);
                        k
                    })
                    .collect();
                let rifle_bone_index = if let Some(&existing_rb) = skel_name_map.get("rifle_bone") {
                    Some(existing_rb)
                } else {
                    skel_name_map
                        .get("metarig_ribcage")
                        .copied()
                        .map(|rib_idx| {
                            let rb_idx = model.bones.len();
                            model.bones.push(RgmBone {
                                name: "rifle_bone".to_string(),
                                parent: rib_idx as i32,
                                local_pos: [-0.316, 0.307, -0.289],
                                local_rot: [0.0, 0.0, 1.0, 0.0],
                            });
                            bone_keys.push("rifle_bone".to_string());
                            skel_name_map.insert("rifle_bone".to_string(), rb_idx);
                            rb_idx
                        })
                };
                skeletons.insert(
                    kind,
                    UnitSkeleton {
                        bones: model.bones.clone(),
                        bone_keys,
                        rifle_bone_index,
                    },
                );
            }

            // For handheld faction rifles, compute each bone's local offset relative to `rifle_bone`
            // so every submesh can bind cleanly to the soldier's single animated `rifle_bone` joint!
            let is_rifle = kind.is_rifle();
            let held_rig = is_rifle.then(|| HeldRig::of(&model.bones));
            if let Some(tip) = held_rig.as_ref().and_then(|rig| held_muzzle_of(rig, &model.submeshes)) {
                held_muzzles.insert(kind, tip);
            }
            let anchor_ground = kind.anchors_to_ground();
            let ground_shift = upload_ground_shift(kind, &model.submeshes);
            // The whole, stock look of a structure first, then what only its others draw.
            let stock_subs = model.submeshes.len();
            let mut drawn_in: Vec<u32> = Vec::new();
            let mut look_parts = crate::structure_looks::LookParts::default();
            if !stock_variant && let Some(its) = preloaded.looks.remove(&kind) {
                look_parts.looks = its.looks;
                look_parts.plan = its.plan.map(|plan| {
                    plan.upload(ground_shift, meshes, inv_bindposes, &mut skirts, |name| {
                        let key = name.to_ascii_lowercase();
                        (mat_handles.get(&key).unwrap_or(&fallback).clone(), normal_mapped.contains(&key))
                    })
                });
                look_parts.flak = its.flak.map(|flak| {
                    flak.upload(ground_shift, meshes, |name| {
                        let key = name.to_ascii_lowercase();
                        (mat_handles.get(&key).unwrap_or(&fallback).clone(), normal_mapped.contains(&key))
                    })
                });
                look_parts.pintle =
                    its.pintle.map(|m| Transform::from_matrix(Mat4::from_translation(Vec3::Y * ground_shift) * m));
                drawn_in = its.stock;
                for (sub, looks) in its.others {
                    model.submeshes.push(sub);
                    drawn_in.push(looks);
                }
            }
            let seated = anchor_ground && model.submeshes.iter().any(|s| !s.own_share.is_empty());
            if anchor_ground && !stock_variant {
                let cut = if seated { f32::MAX } else { BUILDING_GROUND_SKIRT };
                soles.extend(crate::footing::Sole::of(&model.submeshes[..stock_subs], ground_shift, cut).map(|s| (kind, s)));
            }

            // Hull props whose strip names say "barrel" (T-34 external fuel drums) parse as
            // gun barrels and would swing with the turret. Keep them on the hull.
            split_stray_barrel_parts(&mut model.submeshes);

            let sets = preloaded.mesh_sets.get(&kind).unwrap_or(&no_sets);
            let baked_pintles = baked_pintle_kinds(&model.submeshes);
            if !stock_variant {
                let muzzles = pintle_muzzles_of(&model.submeshes);
                if !muzzles.is_empty() {
                    pintle_muzzles.insert(kind, muzzles);
                }
                if let Some(tip) = cannon_muzzle_of(&model.submeshes) {
                    cannon_muzzles.insert(kind, tip);
                }
                let quad = quad_muzzles_of(&model);
                if !quad.is_empty() {
                    quad_muzzles.insert(kind, quad);
                }
                if retail_rgm_of(kind).is_some_and(is_ground_vehicle_rgm) {
                    plates.extend(crate::hull_plates::HullPlates::of(&model.submeshes).map(|p| (kind, p)));
                }
                if let Some(turret) = turret_shape_of(&model.submeshes) {
                    turrets.insert(kind, turret);
                }
            }
            let vehicle_meta = !kind.is_infantry() && !is_rifle;
            let mut metas = Vec::new();

            let mut sub_handles = Vec::new();
            let mut roles = Vec::new();
            let mut skins = Vec::new();
            let mut uploaded_rifles = Vec::new();
            let tripod = &preloaded.folded_tripods;
            let gun = crate::tripod_packing::upload_pieces(kind, &model, tripod, meshes, |name| {
                let key = name.to_ascii_lowercase();
                (mat_handles.get(&key).unwrap_or(&fallback).clone(), normal_mapped.contains(&key))
            });
            packed.extend(gun.map(|gun| (kind, gun)));
            for (i, mut sub) in model.submeshes.into_iter().enumerate() {
                let gl = sub.group_name.to_ascii_lowercase();
                let nl = sub.name.to_ascii_lowercase();
                // Line rifles drop optional optics and rifle-grenade cups. Sniper
                // kinds keep the scope. Launchers stay off every handheld.
                if is_rifle && is_grenade_cup(&sub) {
                    continue;
                }
                if is_rifle && !kind.keeps_optic() && (nl.contains("scope") || gl.contains("scope"))
                {
                    continue;
                }
                // M85: a structure that retail seats in the ground keeps its rims, however
                // deep they go, and the part of it that shows the ground is drawn as ground.
                let mut skirt = None;
                if seated {
                    crate::seated::bury(&mut sub, ground_shift);
                    skirt = crate::seated::take_skirt(&mut sub);
                } else if anchor_ground {
                    anchor_building_positions(&mut sub.positions, ground_shift);
                }
                let meta = if vehicle_meta {
                    vehicle_part_meta(&sub, sets, &baked_pintles)
                } else {
                    VehiclePartMeta::default()
                };
                let part_kind = sub.part_kind;
                let pivot = sub.pivot;
                let mut mesh = Mesh::new(
                    PrimitiveTopology::TriangleList,
                    RenderAssetUsages::RENDER_WORLD,
                );
                let vert_count = sub.positions.len();
                mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, sub.positions);
                mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, sub.normals);
                mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, sub.uvs);

                let mat_key = sub.material_name.to_ascii_lowercase();
                let mat_h = mat_handles
                    .get(&mat_key)
                    .cloned()
                    .unwrap_or_else(|| fallback.clone());
                let wants_tangents = normal_mapped.contains(&mat_key);

                if let Some(rig) = &held_rig
                    && !sub.bone_palette.is_empty()
                    && sub.joint_indices.len() == vert_count
                    && sub.joint_weights.len() == vert_count
                {
                    mesh.insert_attribute(
                        Mesh::ATTRIBUTE_JOINT_INDEX,
                        VertexAttributeValues::Uint16x4(sub.joint_indices),
                    );
                    mesh.insert_attribute(
                        Mesh::ATTRIBUTE_JOINT_WEIGHT,
                        VertexAttributeValues::Float32x4(sub.joint_weights),
                    );
                    let mut mats = Vec::with_capacity(sub.bone_palette.len());
                    let mut palette = Vec::with_capacity(sub.bone_palette.len());
                    for pb in &sub.bone_palette {
                        let (joint, rel) = rig.bind(&pb.name);
                        mats.push(rel * Mat4::from_cols_array_2d(&pb.inv_bind_cols));
                        palette.push(joint);
                    }
                    mesh.insert_indices(Indices::U32(sub.indices));
                    if wants_tangents {
                        add_tangents(&mut mesh);
                    }
                    let mesh_h = meshes.add(crate::on_first_use::mesh(mesh));
                    let ib_h = inv_bindposes.add(SkinnedMeshInverseBindposes::from(mats));
                    uploaded_rifles.push(RiflePartData {
                        mesh: mesh_h,
                        material: mat_h,
                        inverse_bindposes: ib_h,
                        palette,
                    });
                    continue;
                }

                let skin_opt = if enable_skinning
                    && !sub.bone_palette.is_empty()
                    && sub.joint_indices.len() == vert_count
                    && sub.joint_weights.len() == vert_count
                {
                    mesh.insert_attribute(
                        Mesh::ATTRIBUTE_JOINT_INDEX,
                        VertexAttributeValues::Uint16x4(sub.joint_indices),
                    );
                    mesh.insert_attribute(
                        Mesh::ATTRIBUTE_JOINT_WEIGHT,
                        VertexAttributeValues::Float32x4(sub.joint_weights),
                    );
                    let mats: Vec<Mat4> = sub
                        .bone_palette
                        .iter()
                        .map(|pb| Mat4::from_cols_array_2d(&pb.inv_bind_cols))
                        .collect();
                    let palette_to_skel: Vec<Option<usize>> = sub
                        .bone_palette
                        .iter()
                        .map(|pb| skel_name_map.get(&pb.name.to_ascii_lowercase()).copied())
                        .collect();
                    let inverse_bindposes =
                        inv_bindposes.add(SkinnedMeshInverseBindposes::from(mats));
                    Some(SubmeshSkinData {
                        inverse_bindposes,
                        palette_to_skel,
                    })
                } else {
                    None
                };

                mesh.insert_indices(Indices::U32(sub.indices));
                if wants_tangents {
                    add_tangents(&mut mesh);
                }

                let mesh_h = meshes.add(crate::on_first_use::mesh(mesh));
                if let Some(skirt) = skirt {
                    let mut mesh = crate::seated::skirt_mesh(skirt);
                    if wants_tangents {
                        add_tangents(&mut mesh);
                    }
                    skirts.insert(mesh_h.id(), meshes.add(crate::on_first_use::mesh(mesh)));
                }
                if let Some(looks) = drawn_in.get(i) {
                    look_parts.parts.push(((mesh_h.clone(), mat_h.clone()), *looks));
                    if i >= stock_subs {
                        continue;
                    }
                }
                sub_handles.push((mesh_h, mat_h));
                metas.push(meta);
                roles.push((part_kind, pivot));
                skins.push(skin_opt);
            }
            let has_meta = metas
                .iter()
                .any(|m| {
                    m.toggle.is_some() || m.tread.is_some() || m.wheel.is_some() || m.traverse_pivot.is_some()
                });
            if stock_variant {
                if !sub_handles.is_empty() {
                    stock_parts.insert(kind, sub_handles);
                    if has_meta {
                        stock_part_meta.insert(kind, metas);
                    }
                }
                continue;
            }
            if !uploaded_rifles.is_empty() {
                rifle_parts.insert(kind, uploaded_rifles);
            }
            if let Some(subs) = preloaded.folded.remove(&kind) {
                let gun = crate::team_weapon_rig::upload_folded(subs, meshes, |name| {
                    let key = name.to_ascii_lowercase();
                    (mat_handles.get(&key).unwrap_or(&fallback).clone(), normal_mapped.contains(&key))
                });
                folded.insert(kind, gun);
            }
            if !look_parts.parts.is_empty() {
                looks.insert(kind, look_parts);
            }
            if !sub_handles.is_empty() {
                parts.insert(kind, sub_handles);
                if has_meta {
                    part_meta.insert(kind, metas);
                }
                part_roles.insert(kind, roles);
                if enable_skinning {
                    skin_palettes.insert(kind, skins);
                }
            }
        }

        Self {
            parts,
            part_roles,
            skeletons,
            skin_palettes,
            rifle_parts,
            bounds,
            stock_parts,
            part_meta,
            stock_part_meta,
            pintle_muzzles,
            cannon_muzzles,
            held_muzzles,
            quad_muzzles,
            plates,
            turrets,
            wreck_skins,
            skirts,
            looks,
            soles,
            drills: std::mem::take(&mut preloaded.drills),
            folded,
            packed,
            coat_src,
            hulls: std::mem::take(&mut preloaded.hulls),
            coats: HashMap::new(),
            coming: Default::default(),
            winter: false,
            hung_up: 0,
        }
    }
}

/// Max side of the packed occlusion/roughness/metallic map. Spec and gloss vary slowly,
/// so 512² keeps their detail at RTS zoom for a sixteenth of a 2048² map's memory.
const UNIT_ORM_MAX_DIM: u32 = 512;
/// Max uploaded side of a vehicle, gun or building diffuse/normal map. Retail ships 2048²;
/// at RTS zoom the GPU samples mip 1 or lower anyway, so the top level only costs VRAM.
const UNIT_TEX_MAX_DIM_LARGE: u32 = 1024;
/// Max uploaded side of a soldier body, head or hand-held weapon texture.
const UNIT_TEX_MAX_DIM_INFANTRY: u32 = 512;

/// Upload cap for the textures of one unit model.
fn unit_texture_cap(kind: UnitArtKind) -> u32 {
    if kind.is_infantry() || kind.is_rifle() || crate::gunners::is_crew(kind) {
        UNIT_TEX_MAX_DIM_INFANTRY
    } else {
        UNIT_TEX_MAX_DIM_LARGE
    }
}
/// Alpha-test threshold for BC1 punch-through cutouts on unit diffuse maps.
const UNIT_CUTOUT_ALPHA: f32 = 0.5;
/// Darkest cavity occlusion baked from the normal map (indirect light only).
const UNIT_MIN_CAVITY_AO: f32 = 0.35;
/// The same for vehicles, guns and buildings: hatch seams, tool clamps and the gaps between
/// road wheels are deep, and shallow ones are half of what makes a hull look like a plaster
/// cast of itself.
const ARMOUR_MIN_CAVITY_AO: f32 = 0.28;
/// Colour an armoured vehicle's or a gun's painted diffuse is multiplied by. The 2013 `_dif`
/// sheets were painted for a renderer that kept part of the light for the highlight; taken
/// whole, as other units' are, they come out chalky.
pub(crate) const ARMOUR_TINT: Color = Color::srgb(0.85, 0.84, 0.815);
/// Share of the converted roughness armour keeps. Hulls ship a specular of 8 in 255, which
/// `poz2_art::pbr` reads as almost flat paint; worn steel under it still catches the sky along
/// its edges and the top of its plates.
const ARMOUR_ROUGHNESS: f32 = 0.86;

/// Normalised lookup key for an `.rgm` texture reference (`art/.../name.rgt`, lowercase).
fn unit_tex_key(tref: &str) -> String {
    let norm = tref
        .trim()
        .trim_start_matches("GENERIC:")
        .trim_start_matches("generic:")
        .trim_start_matches("Data:")
        .trim_start_matches("data:")
        .replace('\\', "/")
        .to_ascii_lowercase();
    if norm.ends_with(".rgt") {
        norm
    } else {
        format!("{norm}.rgt")
    }
}

/// The GPU images one unit material binds.
#[derive(Default, Clone)]
pub(crate) struct UnitMaterialImages {
    pub diffuse: Option<Handle<Image>>,
    pub cutout: bool,
    pub normal: Option<Handle<Image>>,
    /// Linear ORM (`R` cavity AO, `G` roughness, `B` metallic) for both
    /// `occlusion_texture` and `metallic_roughness_texture`.
    pub orm: Option<Handle<Image>>,
    /// How bright the paint is ([`paint_luminance`]) of the vehicle or gun this is a part of.
    pub paint: Option<f32>,
}

/// Decoded, mip-mapped unit textures keyed by canonical `.rgt` VFS path.
struct UnitGpuTextures {
    alias: HashMap<String, String>,
    /// With its cutout flag and how bright its paint is.
    color: HashMap<String, (Handle<Image>, bool, Option<f32>)>,
    normal: HashMap<String, Handle<Image>>,
    orm: HashMap<(String, Option<String>, Option<String>), Handle<Image>>,
}

#[derive(Debug, Clone)]
enum UnitTexJob {
    /// Diffuse path and its upload cap.
    Color(String, u32),
    NormalOrm {
        normal: String,
        variants: Vec<(Option<String>, Option<String>)>,
        cap: u32,
    },
}

/// The making of one texture of the units, or of a normal map and what is read out of it, and the
/// images the materials wait for.
#[derive(Debug, Clone)]
pub(crate) struct LateSheet {
    job: UnitTexJob,
    pub(crate) colour: Option<AssetId<Image>>,
    pub(crate) normal: Option<AssetId<Image>>,
    /// One for each way the normal map is worn.
    pub(crate) orms: Vec<AssetId<Image>>,
}

impl LateSheet {
    pub(crate) fn images(&self) -> impl Iterator<Item = AssetId<Image>> {
        self.colour.into_iter().chain(self.normal).chain(self.orms.iter().copied())
    }

    /// Reads the files and makes the pictures. Nothing if one of them is gone.
    pub(crate) fn make(&self, vfs: &Vfs, finish: Finish) -> Vec<(AssetId<Image>, Image)> {
        let read = |path: &String| Some((path.clone(), Arc::new(RgtTexture::parse(&vfs.read(path).ok()?).ok()?)));
        let files = self.job.files().filter_map(read).collect();
        let labelled = |mut image: Image, kind: &'static str| {
            image.texture_descriptor.label = Some(kind);
            image
        };
        match run_unit_tex_job(&self.job, &files, finish) {
            Some(UnitTexOut::Color(_, image, ..)) => {
                self.colour.into_iter().zip([labelled(image, "unit colours")]).collect()
            }
            Some(UnitTexOut::NormalOrm { image, orms, .. }) => {
                let orms = orms.into_iter().map(|(_, orm)| labelled(orm, "unit occlusion, roughness, metal"));
                self.normal.into_iter().zip([labelled(image, "unit normals")]).chain(self.orms.iter().copied().zip(orms)).collect()
            }
            None => Vec::new(),
        }
    }
}

impl UnitTexJob {
    /// The file it is there for.
    fn path(&self) -> &String {
        match self {
            Self::Color(path, _) | Self::NormalOrm { normal: path, .. } => path,
        }
    }

    /// The texture files it reads.
    fn files(&self) -> impl Iterator<Item = &String> {
        let (first, others) = match self {
            Self::Color(path, _) => (path, &[][..]),
            Self::NormalOrm { normal, variants, .. } => (normal, variants.as_slice()),
        };
        std::iter::once(first).chain(others.iter().flat_map(|(spec, gloss)| spec.iter().chain(gloss)))
    }
}

enum UnitTexOut {
    /// Path, image, cutout flag, brightness of the paint, bytes of dropped top mips.
    Color(String, Image, bool, Option<f32>, usize),
    NormalOrm {
        normal: String,
        image: Image,
        orms: Vec<((Option<String>, Option<String>), Image)>,
        /// Bytes of dropped top mips.
        freed: usize,
    },
}

impl UnitGpuTextures {
    fn resolve(&self, tref: &str) -> Option<String> {
        let key = unit_tex_key(tref);
        let fname = key.rsplit('/').next().unwrap_or(key.as_str()).to_string();
        self.alias
            .get(&key)
            .or_else(|| self.alias.get(&format!("data/{key}")))
            .or_else(|| self.alias.get(&fname))
            .cloned()
    }

    /// `(diffuse, normal, explicit specular, explicit gloss)` canonical paths of a material.
    fn material_paths(
        &self,
        m: &poz2_art::RgmMaterial,
    ) -> (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ) {
        let diffuse = m.diffuse_tex.as_deref().and_then(|t| self.resolve(t));
        let normal = m
            .normal_tex
            .as_deref()
            .and_then(|t| self.resolve(t))
            .or_else(|| m.sibling_tex("nrm").and_then(|t| self.resolve(&t)));
        let spec = m.specular_tex.as_deref().and_then(|t| self.resolve(t));
        let gloss = m.gloss_tex.as_deref().and_then(|t| self.resolve(t));
        (diffuse, normal, spec, gloss)
    }

    /// Retail's burnt skin for the material `m` of `model`.
    fn wreck_skin(&self, model: &RgmModel, m: &poz2_art::RgmMaterial) -> Option<Handle<Image>> {
        let healthy = self.material_paths(m).0?;
        let skins: Vec<String> = model.materials.values().filter_map(|w| self.material_paths(w).0).collect();
        let skin = crate::tank_wrecks::skin_of(&healthy, skins.iter().map(String::as_str))?;
        self.color.get(skin).map(|(image, ..)| image.clone())
    }

    fn material_set(&self, m: &poz2_art::RgmMaterial) -> UnitMaterialImages {
        let (diffuse, normal, spec, gloss) = self.material_paths(m);
        let (diffuse, cutout, paint) = diffuse
            .and_then(|d| self.color.get(&d).cloned())
            .map_or((None, false, None), |(h, c, paint)| (Some(h), c, paint));
        let orm = normal.as_ref().and_then(|n| {
            self.orm
                .get(&(n.clone(), spec.clone(), gloss.clone()))
                .cloned()
        });
        UnitMaterialImages {
            diffuse,
            cutout,
            normal: normal.and_then(|n| self.normal.get(&n).cloned()),
            orm,
            paint,
        }
    }

    /// Nothing yet but the names the files at `paths` go by.
    fn named<'a>(paths: impl Iterator<Item = &'a String>) -> Self {
        let mut alias = HashMap::new();
        let mut paths: Vec<&String> = paths.collect();
        paths.sort();
        for p in paths {
            alias.insert(p.clone(), p.clone());
            if let Some(rest) = p.strip_prefix("data/") {
                alias.entry(rest.to_string()).or_insert_with(|| p.clone());
            }
            if let Some(fname) = p.rsplit('/').next() {
                alias.entry(fname.to_string()).or_insert_with(|| p.clone());
            }
        }
        Self { alias, color: HashMap::new(), normal: HashMap::new(), orm: HashMap::new() }
    }

    /// What there is to make for `models`, and which of it each of them wears.
    fn jobs(&self, models: &HashMap<UnitArtKind, RgmModel>) -> (Vec<UnitTexJob>, HashMap<UnitArtKind, Vec<usize>>) {
        let mut jobs: Vec<UnitTexJob> = Vec::new();
        // The job of each file; one may be read as a colour and as a normal.
        let mut at: HashMap<(bool, String), usize> = HashMap::new();
        let mut worn_by: HashMap<UnitArtKind, Vec<usize>> = HashMap::new();
        let mut kinds: Vec<&UnitArtKind> = models.keys().collect();
        kinds.sort_by_key(|k| format!("{k:?}"));
        for kind in kinds {
            let its_cap = unit_texture_cap(*kind);
            let worn = worn_by.entry(*kind).or_default();
            for m in models[kind].materials.values() {
                let (diffuse, normal, spec, gloss) = self.material_paths(m);
                let both = [(false, diffuse), (true, normal)].into_iter().filter_map(|(is, p)| Some((is, p?)));
                for (is_normal, path) in both {
                    let job = *at.entry((is_normal, path.clone())).or_insert_with(|| {
                        jobs.push(if is_normal {
                            UnitTexJob::NormalOrm { normal: path, variants: Vec::new(), cap: its_cap }
                        } else {
                            UnitTexJob::Color(path, its_cap)
                        });
                        jobs.len() - 1
                    });
                    if !worn.contains(&job) {
                        worn.push(job);
                    }
                    // A texture shared by a soldier and a vehicle keeps the larger cap.
                    match &mut jobs[job] {
                        UnitTexJob::Color(_, cap) => *cap = its_cap.max(*cap),
                        UnitTexJob::NormalOrm { cap, variants, .. } => {
                            *cap = its_cap.max(*cap);
                            if !variants.contains(&(spec.clone(), gloss.clone())) {
                                variants.push((spec.clone(), gloss.clone()));
                            }
                        }
                    }
                }
            }
        }
        (jobs, worn_by)
    }

    /// A handle for every texture `preloaded` knows the facts of, with nothing behind it yet.
    fn reserve(
        preloaded: &PreloadedUnitArt,
        images: &mut Assets<Image>,
    ) -> (Self, Vec<LateSheet>, HashMap<UnitArtKind, Vec<usize>>) {
        let facts: HashMap<String, SheetFacts> =
            preloaded.sheets.iter().map(|(p, f)| (p.to_ascii_lowercase(), *f)).collect();
        let mut lib = Self::named(facts.keys());
        let (jobs, worn_by) = lib.jobs(&preloaded.models);
        let mut sheets = Vec::with_capacity(jobs.len());
        for job in jobs {
            let mut late = LateSheet { job, colour: None, normal: None, orms: Vec::new() };
            match &late.job {
                UnitTexJob::Color(path, _) => {
                    let SheetFacts { cutout, paint } = facts[path];
                    let image = images.reserve_handle();
                    late.colour = Some(image.id());
                    lib.color.insert(path.clone(), (image, cutout, paint));
                }
                UnitTexJob::NormalOrm { normal, variants, .. } => {
                    let image = images.reserve_handle();
                    late.normal = Some(image.id());
                    lib.normal.insert(normal.clone(), image);
                    for (spec, gloss) in variants {
                        let image = images.reserve_handle();
                        late.orms.push(image.id());
                        lib.orm.insert((normal.clone(), spec.clone(), gloss.clone()), image);
                    }
                }
            }
            sheets.push(late);
        }
        (lib, sheets, worn_by)
    }

    /// Decode every referenced texture once (in parallel), build mip chains, and add them
    /// to `images`: sRGB diffuse (BC1 punch-through as cutout), linear unpacked normals, and
    /// a linear ORM per `(normal, spec, gloss)` combination.
    fn upload(preloaded: &mut PreloadedUnitArt, images: &mut dyn TextureStore) -> Self {
        let rgts: HashMap<String, Arc<RgtTexture>> = preloaded
            .textures
            .drain()
            .map(|(p, t)| (p.to_ascii_lowercase(), Arc::new(t)))
            .collect();
        let mut lib = Self::named(rgts.keys());
        let (mut jobs, _) = lib.jobs(&preloaded.models);
        // Biggest first so the worker pool finishes together.
        jobs.sort_by_key(|j| std::cmp::Reverse(rgts.get(j.path()).map_or(0, |t| t.width as u64 * t.height as u64)));

        // Each job holds the files it reads, and a file goes with the last job that reads it.
        let jobs: Vec<_> = jobs
            .into_iter()
            .map(|job| {
                let files = job.files().filter_map(|p| Some((p.clone(), rgts.get(p)?.clone()))).collect();
                (job, files)
            })
            .collect();
        drop(rgts);
        // (diffuse, normal, orm) bytes uploaded.
        let mut gpu_bytes = [0usize; 3];
        let mut freed_bytes = 0usize;
        let finish = images.finish();
        make_each(jobs, |(job, files)| run_unit_tex_job(&job, &files, finish), |out| {
            match out {
                UnitTexOut::Color(path, img, cutout, paint, freed) => {
                    gpu_bytes[0] += crate::engine_helpers::pixels(&img).len();
                    freed_bytes += freed;
                    lib.color.insert(path, (images.put(img), cutout, paint));
                }
                UnitTexOut::NormalOrm {
                    normal,
                    image,
                    orms,
                    freed,
                } => {
                    freed_bytes += freed;
                    for ((spec, gloss), orm) in orms {
                        gpu_bytes[2] += crate::engine_helpers::pixels(&orm).len();
                        lib.orm
                            .insert((normal.clone(), spec, gloss), images.put(orm));
                    }
                    gpu_bytes[1] += crate::engine_helpers::pixels(&image).len();
                    lib.normal.insert(normal, images.put(image));
                }
            }
        });
        let mib = |b: usize| b as f64 / (1024.0 * 1024.0);
        println!(
            "Unit textures: {:.0} MiB on the GPU ({} diffuse {:.0} MiB, {} normal {:.0} MiB, {} ORM {:.0} MiB); {:.0} MiB of oversized top mips dropped.",
            mib(gpu_bytes.iter().sum()),
            lib.color.len(),
            mib(gpu_bytes[0]),
            lib.normal.len(),
            mib(gpu_bytes[1]),
            lib.orm.len(),
            mib(gpu_bytes[2]),
            mib(freed_bytes),
        );
        lib
    }
}

fn unit_sampler() -> ImageSampler {
    ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 16,
        ..default()
    })
}

fn unit_image(
    w: u32,
    h: u32,
    data: Vec<u8>,
    format: TextureFormat,
    mode: crate::props::MipMode,
) -> Image {
    let mut img = Image::new(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    // Mips stop tank and soldier textures from shimmering at RTS zoom.
    crate::props::attach_mip_chain(&mut img, mode);
    img.sampler = unit_sampler();
    img
}

fn run_unit_tex_job(
    job: &UnitTexJob,
    rgts: &HashMap<String, Arc<RgtTexture>>,
    finish: Finish,
) -> Option<UnitTexOut> {
    use crate::props::MipMode;
    use poz2_art::pbr;
    match job {
        UnitTexJob::Color(path, cap) => {
            let rgt = rgts.get(path)?;
            if !crate::props::texture_is_gpu_safe(rgt) {
                return None;
            }
            let cutout = sheet_is_cutout(rgt);
            let mut rgba = rgt.decode_rgba8();
            let paint = paint_luminance(&rgba);
            let mode = if cutout {
                crate::props::bleed_cutout_rgb(&mut rgba, rgt.width as usize, rgt.height as usize);
                MipMode::Cutout(UNIT_CUTOUT_ALPHA)
            } else {
                for px in rgba.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
                MipMode::Color
            };
            let mut img = unit_image(
                rgt.width,
                rgt.height,
                rgba,
                TextureFormat::Rgba8UnormSrgb,
                mode,
            );
            let freed = crate::props::drop_top_mips(&mut img, *cap);
            let img = finish.finish(img, if cutout { Sheet::Alpha(None) } else { Sheet::Opaque(Some(rgt)) });
            Some(UnitTexOut::Color(path.clone(), img, cutout, Some(paint), freed))
        }
        UnitTexJob::NormalOrm {
            normal,
            variants,
            cap,
        } => {
            let rgt = rgts.get(normal)?;
            if !crate::props::texture_is_gpu_safe(rgt) {
                return None;
            }
            let un = pbr::unpack_normal_map(rgt);
            let (w, h) = (un.width, un.height);
            let scalar = |p: &Option<String>| -> Option<Vec<u8>> {
                let t = rgts.get(p.as_ref()?)?;
                if !crate::props::texture_is_gpu_safe(t) {
                    return None;
                }
                Some(pbr::resample_nearest(
                    &pbr::scalar_channel(t),
                    t.width,
                    t.height,
                    w,
                    h,
                ))
            };
            let mut orms = Vec::with_capacity(variants.len());
            for (spec_p, gloss_p) in variants {
                // Packed DXT5nm spec/gloss wins; BC1-normal materials (environment panels)
                // carry explicit `_spc` / `_gls` maps.
                let (spec, gloss) = (scalar(spec_p), scalar(gloss_p));
                let orm = pbr::orm_from_normal_map(
                    &un,
                    spec.as_deref(),
                    gloss.as_deref(),
                    UNIT_ORM_MAX_DIM.min(*cap),
                    if *cap >= UNIT_TEX_MAX_DIM_LARGE { ARMOUR_MIN_CAVITY_AO } else { UNIT_MIN_CAVITY_AO },
                );
                let img = unit_image(
                    orm.width,
                    orm.height,
                    orm.rgba,
                    TextureFormat::Rgba8Unorm,
                    MipMode::Linear,
                );
                orms.push(((spec_p.clone(), gloss_p.clone()), finish.of_shine().finish(img, Sheet::Data)));
            }
            let mut image = crate::props::normal_image_rg8(w, h, un.normal_rgba);
            let freed = crate::props::drop_top_mips(&mut image, *cap);
            Some(UnitTexOut::NormalOrm {
                normal: normal.clone(),
                image: finish.finish(image, Sheet::Pair),
                orms,
                freed,
            })
        }
    }
}

/// Linear luminance the painted sheet `rgba` has at its middle texel by brightness: the plain
/// coat, whatever chips, whitewash and empty corners there are.
pub(crate) fn paint_luminance(rgba: &[u8]) -> f32 {
    let linear: [f32; 256] = std::array::from_fn(|c| bevy::color::Srgba::gamma_function(c as f32 / 255.0));
    let of = |p: &[u8; 4]| 0.2126 * linear[p[0] as usize] + 0.7152 * linear[p[1] as usize] + 0.0722 * linear[p[2] as usize];
    let mut lums: Vec<f32> = rgba.as_chunks::<4>().0.iter().step_by(7).map(of).collect();
    let middle = lums.len() / 2;
    if lums.is_empty() { 0.0 } else { *lums.select_nth_unstable_by(middle, f32::total_cmp).1 }
}

/// Paint at least this bright ([`paint_luminance`]) is drawn as [`ARMOUR_TINT`] leaves it. That
/// is Soviet and German paint, which the tint was matched to.
// data-driven-ok: calibrated against our own tone curve, no retail field
pub(crate) const ARMOUR_PAINT_BRIGHT: f32 = 0.04;
/// How far darker paint is brought up towards it (0 not at all, 1 all the way)...
const ARMOUR_PAINT_LIFT: f32 = 0.6;
/// ...and the most any is.
const ARMOUR_PAINT_LIFT_MAX: f32 = 2.6;

/// How much brighter than their sheets the parts of a vehicle with this `paint` are drawn (#111).
///
/// British and American hulls are painted four to eight times darker than the rest, and retail's
/// tone curve is straight down there. Ours has the toe of film ([`crate::sky_ibl::TONE_CURVE`]):
/// it takes most of the light off whatever is that dark, and with one tint for every army those
/// hulls came out black. It is a factor on the whole colour, so the hue is the sheet's own.
pub(crate) fn armour_paint_lift(paint: f32) -> f32 {
    (ARMOUR_PAINT_BRIGHT / paint.max(1.0e-4)).powf(ARMOUR_PAINT_LIFT).clamp(1.0, ARMOUR_PAINT_LIFT_MAX)
}

/// What a hull gives back of its own colour on a snow map, in units of the picture before its tone
/// curve: snow throws the light that falls on it back up at everything that stands on it, and
/// the sides of a hull see little else. The ambient cubemaps are of the sky alone.
// data-driven-ok: calibrated against our own tone curve, no retail field
const SNOW_LIGHT_ON_HULLS: f32 = 0.4;

/// [`unit_standard_material`] in winter paint, and in the light of the snow around it.
pub(crate) fn winter_coat_material(kind: UnitArtKind, mat_key: &str, set: UnitMaterialImages) -> StandardMaterial {
    let coat = unit_standard_material(kind, mat_key, set);
    let paint = coat.base_color.to_linear();
    let lit = |c: f32| c * SNOW_LIGHT_ON_HULLS;
    StandardMaterial {
        emissive: LinearRgba::rgb(lit(paint.red), lit(paint.green), lit(paint.blue)),
        emissive_texture: coat.base_color_texture.clone(),
        ..coat
    }
}

/// PBR material for one unit `.rgm` material: diffuse, DirectX-convention normal map,
/// ORM-driven roughness/metallic/cavity AO, BC1 cutouts as alpha mask, and matte skin.
pub(crate) fn unit_standard_material(
    kind: UnitArtKind,
    mat_key: &str,
    set: UnitMaterialImages,
) -> StandardMaterial {
    if mat_key == TRENCH_INTERIOR_MATERIAL {
        return trench_interior_material();
    }
    let skin = is_skin_material(mat_key);
    let has_tex = set.diffuse.is_some();
    let has_orm = set.orm.is_some();
    let armour = kind.is_armour();
    StandardMaterial {
        base_color: if !has_tex {
            Color::srgb(0.42, 0.44, 0.39)
        } else if skin {
            Color::WHITE
        } else if armour {
            let (tint, lift) = (ARMOUR_TINT.to_linear(), set.paint.map_or(1.0, armour_paint_lift));
            Color::linear_rgb(tint.red * lift, tint.green * lift, tint.blue * lift)
        } else {
            Color::srgb(0.90, 0.89, 0.86)
        },
        base_color_texture: set.diffuse,
        normal_map_texture: set.normal,
        // CoH2 normals are DirectX (+Y down); Bevy expects OpenGL.
        flip_normal_map_y: true,
        // Skin keeps a fixed matte lobe (painted army gloss would make faces look wet);
        // everything else takes per-texel roughness/metal from the ORM.
        metallic_roughness_texture: if skin { None } else { set.orm.clone() },
        occlusion_texture: set.orm,
        perceptual_roughness: if skin {
            0.66
        } else if has_orm {
            if armour { ARMOUR_ROUGHNESS } else { 1.0 }
        } else {
            0.78
        },
        metallic: if skin {
            0.0
        } else if has_orm {
            1.0
        } else {
            kind.surface_metallic()
        },
        alpha_mode: if set.cutout {
            AlphaMode::Mask(UNIT_CUTOUT_ALPHA)
        } else {
            AlphaMode::Opaque
        },
        // M85: a canopy is a sheet, and seen from inside as it blows over.
        double_sided: kind == UnitArtKind::UsfParachute,
        cull_mode: (kind != UnitArtKind::UsfParachute).then_some(bevy::render::render_resource::Face::Back),
        ..default()
    }
}

/// MikkTSpace tangents so normal maps shade. A mesh with no surface to work them out from (what
/// is left of a part that is all skirt) gets any, so that every mesh of a material is laid out
/// alike.
pub(crate) fn add_tangents(mesh: &mut Mesh) {
    if mesh.attribute(Mesh::ATTRIBUTE_UV_0).is_some() && mesh.generate_tangents().is_err() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, vec![[1.0, 0.0, 0.0, 1.0]; mesh.count_vertices()]);
    }
}

const M3A1_PINTLE_50: &str =
    "data/art/armies/common/vehicles/crew/pintle_m2hb50cal/pintle_m2hb50cal.rgm";
/// The rear `.abp` child `pintle_m1919a4_rear.rgm` parses with no triangles.
/// The front pintle file has the Browning mesh; it is mounted on the rear bone.
const M3A1_PINTLE_30: &str =
    "data/art/armies/common/vehicles/crew/pintle_m1919a4/pintle_m1919a4.rgm";

/// Weld the M3A1's retail pintle guns onto the hull in model space.
///
/// `split_stray_barrel_parts` and the turret parent only see `Barrel` / `Turret`
/// parts. A pintle whose strip name contains "pintle" parses as a turret and
/// would be recentered onto the scout car's (absent) turret ring, which is why
/// the guns never showed. They are baked as `Body` at the mount bone.
fn attach_m3a1_pintle_guns(vfs: &Vfs, car: &mut RgmModel) {
    let car_world = bone_world_mats(&car.bones);
    let Some(front) = bone_mat(&car.bones, &car_world, "pintle_base_gunner") else {
        return;
    };
    bake_pintle_gun(vfs, car, M3A1_PINTLE_50, "pintle_base_gunner", front);
    if let Some(rear) = bone_mat(&car.bones, &car_world, "pintle_rear_base_gunner") {
        bake_pintle_gun(vfs, car, M3A1_PINTLE_30, "pintle_base_gunner", rear);
    }
}

fn bake_pintle_gun(vfs: &Vfs, car: &mut RgmModel, path: &str, gun_bone: &str, car_mount: Mat4) {
    let Ok(bytes) = vfs.read(path) else {
        return;
    };
    let Ok(gun) = RgmModel::parse(&bytes) else {
        return;
    };
    if gun.submeshes.is_empty() {
        return;
    }
    let gun_world = bone_world_mats(&gun.bones);
    let gun_mount = bone_mat(&gun.bones, &gun_world, gun_bone).unwrap_or(Mat4::IDENTITY);
    let gun_mount_inv = gun_mount.inverse();
    if !gun_mount_inv.is_finite() {
        return;
    }
    let xform = car_mount * gun_mount_inv;
    for (key, mat) in gun.materials {
        car.materials.entry(key).or_insert(mat);
    }
    for mut sub in gun.submeshes {
        if sub.indices.len() < 3 || sub.positions.is_empty() {
            continue;
        }
        let pivot = Vec3::from_array(sub.pivot);
        for p in &mut sub.positions {
            let model = Vec3::from_array(*p) + pivot;
            *p = xform.transform_point3(model).to_array();
        }
        for n in &mut sub.normals {
            let v = xform
                .transform_vector3(Vec3::from_array(*n))
                .normalize_or_zero();
            *n = v.to_array();
        }
        sub.part_kind = MeshPartKind::Body;
        sub.pivot = [0.0, 0.0, 0.0];
        sub.joint_indices.clear();
        sub.joint_weights.clear();
        sub.bone_palette.clear();
        car.submeshes.push(sub);
    }
}

/// Retail `kubelwagen.abp` composes three models: `common/vehicles/driver/driver` (a bare
/// seated-driver rig, no mesh), `kubelwagen` (the car), and `crew/pintle_mg34` (the MG34
/// plus a bare pintle-gunner rig). The crew body itself comes from `kubelwagen_type_82_mp`
/// `crew_ext`: `armies\german\soldiers\vehicle_crew\vehicle_crew` for both the Driver and
/// the Attach_Pintle gunner. Drawing only `kubelwagen.rgm` left the car empty.
pub(crate) const KUBEL_DRIVER_RIG_RGM: &str = "data/art/armies/common/vehicles/driver/driver.rgm";
pub(crate) const KUBEL_DRIVER_RIG_RGA: &str = "data/art/armies/common/vehicles/driver/driver.rga";
pub(crate) const KUBEL_PINTLE_MG34_RGM: &str =
    "data/art/armies/common/vehicles/crew/pintle_mg34/pintle_mg34.rgm";
pub(crate) const KUBEL_PINTLE_MG34_RGA: &str =
    "data/art/armies/common/vehicles/crew/pintle_mg34/pintle_mg34.rga";
pub(crate) const WEHR_VEHICLE_CREW_RGM: &str =
    "data/art/armies/german/soldiers/vehicle_crew/vehicle_crew.rgm";

/// Seated driver pose: the first calm idle, else the ready pose.
const KUBEL_DRIVER_CLIPS: &[&str] = &["idles/calm/hub_a/01", "rdy_pose/ready"];
/// Pintle gunner pose: the centred aim pose, which also aims the MG34 cradle.
const KUBEL_GUNNER_CLIPS: &[&str] = &["aim/aim_matrix/center", "aim/cooldowns/one_01_center"];

/// How many submeshes [`attach_kubelwagen_crew_and_mg34`] baked onto the car.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KubelCrewBake {
    pub driver_parts: usize,
    pub gunner_parts: usize,
    pub mg34_parts: usize,
}

/// First clip of `wanted` present in an `.rga`, by normalized name.
fn first_rga_clip(vfs: &Vfs, path: &str, wanted: &[&str]) -> Option<poz2_art::rga::RgaClip> {
    let bytes = vfs.read(path).ok()?;
    let clips = poz2_art::rga::RgaArchive::parse_filtered(&bytes, wanted).ok()?;
    wanted.iter().find_map(|name| {
        clips
            .get(&poz2_art::rga::normalize_clip_name(name))
            .cloned()
    })
}

/// Whether `clip` animates `bone`.
fn clip_keys(clip: Option<&poz2_art::rga::RgaClip>, bone: &str) -> bool {
    clip.is_some_and(|c| c.channels.contains_key(bone))
}

/// World (rig-space) matrices of `bones` posed by `clip` at its first frame. Bones without
/// a channel keep their rest local transform, as `anim.rs` does on the GPU.
fn posed_rig_world_mats(bones: &[RgmBone], clip: Option<&poz2_art::rga::RgaClip>) -> Vec<Mat4> {
    let mut out: Vec<Mat4> = Vec::with_capacity(bones.len());
    for b in bones {
        let mut rot = Quat::from_xyzw(
            b.local_rot[0],
            b.local_rot[1],
            b.local_rot[2],
            b.local_rot[3],
        );
        let mut pos = Vec3::from_array(b.local_pos);
        if let Some(chan) = clip.and_then(|c| c.channels.get(&b.name.to_ascii_lowercase())) {
            let (q, t) = chan.sample(0.0);
            rot = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
            if let Some(t) = t {
                pos = Vec3::from_array(t);
            }
        }
        let local = Mat4::from_rotation_translation(rot.normalize(), pos);
        let w = if b.parent >= 0 && (b.parent as usize) < out.len() {
            out[b.parent as usize] * local
        } else {
            local
        };
        out.push(w);
    }
    out
}

/// CPU-skin every submesh of `mesh` with a posed retail rig, then weld it onto `car` at
/// `car_mount` as static `Body` geometry. Palette bone `n` reads rig bone `{prefix}{n}`
/// (crew bodies use `metarig_*`, the driver rig `driver_metarig_*`), else `n` itself.
/// With `anchor`, the rig is shifted so that bone lands on `car_mount`'s origin.
/// Returns how many submeshes were added.
#[allow(clippy::too_many_arguments)]
fn bake_posed_rig_mesh(
    car: &mut RgmModel,
    mesh: &RgmModel,
    rig_bones: &[RgmBone],
    rig_world: &[Mat4],
    rig_root: &str,
    prefix: &str,
    car_mount: Mat4,
    anchor: Option<&str>,
) -> usize {
    let Some(root) = bone_mat(rig_bones, rig_world, rig_root) else {
        return 0;
    };
    let root_inv = root.inverse();
    if !root_inv.is_finite() {
        return 0;
    }
    let mut to_car = car_mount * root_inv;
    if let Some(anchor_world) = anchor.and_then(|name| bone_mat(rig_bones, rig_world, name)) {
        let landed = to_car.transform_point3(anchor_world.w_axis.truncate());
        let want = car_mount.w_axis.truncate();
        to_car = Mat4::from_translation(want - landed) * to_car;
    }
    let rig_mat = |name: &str| -> Option<Mat4> {
        if name.eq_ignore_ascii_case("identity") {
            return Some(Mat4::IDENTITY);
        }
        bone_mat(rig_bones, rig_world, &format!("{prefix}{name}"))
            .or_else(|| bone_mat(rig_bones, rig_world, name))
    };
    let mut added = 0;
    for sub in &mesh.submeshes {
        if sub.indices.len() < 3 || sub.positions.is_empty() {
            continue;
        }
        // One skin matrix per palette entry: posed bone * inverse bind.
        let skin: Vec<Mat4> = sub
            .bone_palette
            .iter()
            .map(|pb| {
                let inv_bind = Mat4::from_cols_array_2d(&pb.inv_bind_cols);
                rig_mat(&pb.name)
                    .map(|w| w * inv_bind)
                    .unwrap_or(Mat4::IDENTITY)
            })
            .collect();
        let pivot = Vec3::from_array(sub.pivot);
        let skinned = !skin.is_empty() && sub.joint_indices.len() == sub.positions.len();
        let mut out = sub.clone();
        for (vi, p) in out.positions.iter_mut().enumerate() {
            let v = Vec3::from_array(*p) + pivot;
            let m = if skinned {
                blended_skin_matrix(&skin, sub.joint_indices[vi], sub.joint_weights.get(vi))
            } else {
                Mat4::IDENTITY
            };
            *p = (to_car * m).transform_point3(v).to_array();
        }
        for (vi, n) in out.normals.iter_mut().enumerate() {
            let m = if skinned && vi < sub.joint_indices.len() {
                blended_skin_matrix(&skin, sub.joint_indices[vi], sub.joint_weights.get(vi))
            } else {
                Mat4::IDENTITY
            };
            *n = (to_car * m)
                .transform_vector3(Vec3::from_array(*n))
                .normalize_or_zero()
                .to_array();
        }
        out.part_kind = MeshPartKind::Body;
        out.pivot = [0.0, 0.0, 0.0];
        out.joint_indices.clear();
        out.joint_weights.clear();
        out.bone_palette.clear();
        car.submeshes.push(out);
        added += 1;
    }
    for (key, mat) in &mesh.materials {
        car.materials
            .entry(key.clone())
            .or_insert_with(|| mat.clone());
    }
    added
}

/// Weighted sum of up to four palette skin matrices. No weights means the first joint.
pub(crate) fn blended_skin_matrix(skin: &[Mat4], joints: [u16; 4], weights: Option<&[f32; 4]>) -> Mat4 {
    let pick = |j: u16| skin.get(j as usize).copied().unwrap_or(Mat4::IDENTITY);
    let Some(w) = weights else {
        return pick(joints[0]);
    };
    let total: f32 = w.iter().sum();
    if total <= 1.0e-5 {
        return pick(joints[0]);
    }
    let mut acc = Mat4::ZERO;
    for k in 0..4 {
        if w[k] > 0.0 {
            acc += pick(joints[k]) * (w[k] / total);
        }
    }
    acc
}

/// Give the Kübelwagen its retail seated driver, standing pintle gunner and MG34.
///
/// The driver and gunner wear the retail `german/soldiers/vehicle_crew` body (plus a
/// german basehead face), CPU-posed by the retail `driver.rga` seated idle and the
/// `pintle_mg34.rga` centred aim pose, and welded at the car's `base_driver` and
/// `pintle_base_gunner` bones. The MG34 is posed by the same aim clip so the gunner's
/// hands sit on its grips.
pub(crate) fn attach_kubelwagen_crew_and_mg34(
    vfs: &Vfs,
    car: &mut RgmModel,
    basehead: Option<&[u8]>,
) -> KubelCrewBake {
    let mut bake = KubelCrewBake::default();
    let car_world = bone_world_mats(&car.bones);
    let crew = vfs
        .read(WEHR_VEHICLE_CREW_RGM)
        .ok()
        .and_then(|b| RgmModel::parse(&b).ok())
        .map(|mut m| {
            if let Some(lib) = basehead {
                attach_basehead(UnitArtKind::OkwKubelwagen, &mut m, lib);
            }
            m
        });

    // Seated driver.
    if let (Some(crew), Some(mount)) = (
        crew.as_ref(),
        bone_mat(&car.bones, &car_world, "base_driver"),
    ) && let Some(rig) = vfs
        .read(KUBEL_DRIVER_RIG_RGM)
        .ok()
        .and_then(|b| RgmModel::parse(&b).ok())
    {
        let clip = first_rga_clip(vfs, KUBEL_DRIVER_RIG_RGA, KUBEL_DRIVER_CLIPS);
        let world = posed_rig_world_mats(&rig.bones, clip.as_ref());
        bake.driver_parts = bake_posed_rig_mesh(
            car,
            crew,
            &rig.bones,
            &world,
            "base_driver",
            "driver_",
            mount,
            // `driver.rga` never keys the pelvis, so its rest pose stands at the rig
            // origin. Retail seats the hips on the car's `base_driver` marker.
            (!clip_keys(clip.as_ref(), "driver_metarig_pelvis")).then_some("driver_metarig_pelvis"),
        );
    }

    // Pintle MG34 and its standing gunner.
    if let Some(mount) = bone_mat(&car.bones, &car_world, "pintle_base_gunner")
        && let Some(rig) = vfs
            .read(KUBEL_PINTLE_MG34_RGM)
            .ok()
            .and_then(|b| RgmModel::parse(&b).ok())
    {
        let clip = first_rga_clip(vfs, KUBEL_PINTLE_MG34_RGA, KUBEL_GUNNER_CLIPS);
        let world = posed_rig_world_mats(&rig.bones, clip.as_ref());
        bake.mg34_parts = bake_posed_rig_mesh(
            car,
            &rig,
            &rig.bones,
            &world,
            "pintle_base_gunner",
            "",
            mount,
            None,
        );
        if let Some(crew) = crew.as_ref() {
            bake.gunner_parts = bake_posed_rig_mesh(
                car,
                crew,
                &rig.bones,
                &world,
                "pintle_base_gunner",
                "pintle_gunner_",
                mount,
                None,
            );
        }
    }
    bake
}

fn bone_world_mats(bones: &[RgmBone]) -> Vec<Mat4> {
    let mut world_mats = Vec::with_capacity(bones.len());
    for b in bones {
        let local = Mat4::from_rotation_translation(
            Quat::from_xyzw(
                b.local_rot[0],
                b.local_rot[1],
                b.local_rot[2],
                b.local_rot[3],
            )
            .normalize(),
            Vec3::from_array(b.local_pos),
        );
        let w = if b.parent >= 0 && (b.parent as usize) < world_mats.len() {
            world_mats[b.parent as usize] * local
        } else {
            local
        };
        world_mats.push(w);
    }
    world_mats
}

fn bone_mat(bones: &[RgmBone], worlds: &[Mat4], name: &str) -> Option<Mat4> {
    bones
        .iter()
        .position(|b| b.name.eq_ignore_ascii_case(name))
        .map(|i| worlds[i])
}

/// Grip joint the weapon mesh was authored around. Rifles use `rifle_bone`.
/// SMGs, launchers, LMGs, flamethrowers, and the mine detector use their own.
const WEAPON_GRIP_BONES: &[&str] = &[
    "rifle_bone",
    "submachinegun_bone",
    "bazooka_bone",
    "lmg_gun_bone",
    "ax_acs_gun_bone",
    "mine_detector_bone",
    // Milestone 62: the Nagant, Luger and M1911 sidearms.
    "pistol_bone",
];

/// Grip joints whose own up points down where a rifle's points up. A machine gun hung on the
/// soldier's `rifle_bone` as it is lay on its back, the bipod in the air.
const UPSIDE_DOWN_GRIPS: &[&str] = &["lmg_gun_bone", "ax_acs_gun_bone"];

/// Where a grip of [`UPSIDE_DOWN_GRIPS`] is in the frame of a rifle's: half a turn about the
/// barrel, which both point along `+X`.
pub(crate) const GRIP_ROLL: Quat = Quat::from_xyzw(1.0, 0.0, 0.0, 0.0);

/// The joint a pack is strapped to.
const PACK_JOINT: &str = "metarig_ribcage";

/// How the bones of a handheld's model are bound to the soldier who carries it.
pub(crate) struct HeldRig {
    /// Every bone at rest, in the model's space.
    rest: HashMap<String, Mat4>,
    /// From the model's space into that of the soldier's `rifle_bone`.
    to_hands: Mat4,
    /// From the model's space into that of the soldier's [`PACK_JOINT`].
    to_pack: Option<Mat4>,
}

impl HeldRig {
    pub(crate) fn of(bones: &[RgmBone]) -> Self {
        let mut worlds: Vec<Mat4> = Vec::with_capacity(bones.len());
        for b in bones {
            let local =
                Mat4::from_rotation_translation(Quat::from_array(b.local_rot).normalize(), Vec3::from_array(b.local_pos));
            let up = usize::try_from(b.parent).ok().and_then(|p| worlds.get(p)).copied();
            worlds.push(up.map_or(local, |up| up * local));
        }
        let grip = WEAPON_GRIP_BONES
            .iter()
            .find_map(|&grip| Some((grip, bones.iter().position(|b| b.name.eq_ignore_ascii_case(grip))?)));
        let to_hands = grip
            .map(|(name, i)| {
                let roll = if UPSIDE_DOWN_GRIPS.contains(&name) { GRIP_ROLL } else { Quat::IDENTITY };
                Mat4::from_quat(roll) * worlds[i].inverse()
            })
            .filter(|m| m.is_finite())
            .unwrap_or(Mat4::IDENTITY);
        let to_pack = bone_mat(bones, &worlds, PACK_JOINT).map(|m| m.inverse()).filter(|m| m.is_finite());
        let rest = bones.iter().map(|b| b.name.to_ascii_lowercase()).zip(worlds).collect();
        Self { rest, to_hands, to_pack }
    }

    /// What `bone` of the weapon rides on, and where it is at rest in that joint's space.
    pub(crate) fn bind(&self, bone: &str) -> (HeldJoint, Mat4) {
        let key = bone.to_ascii_lowercase();
        if key == "identity" {
            return (HeldJoint::Soldier, Mat4::IDENTITY);
        }
        // Skinned to the body's own bones: what he wears.
        if key.starts_with("metarig_") {
            return (HeldJoint::Body(key), Mat4::IDENTITY);
        }
        let rest = self.rest.get(&key).copied();
        // The hose of a flamethrower leaves the tank with its first two joints and ends in the
        // wand with the others.
        if matches!(key.as_str(), "ax_acs_anchor_bone" | "ax_acs_bone01" | "ax_acs_bone02")
            && let (Some(rest), Some(to_pack)) = (rest, self.to_pack)
        {
            return (HeldJoint::Body(PACK_JOINT.into()), to_pack * rest);
        }
        (HeldJoint::Hands, rest.map_or(Mat4::IDENTITY, |rest| self.to_hands * rest))
    }
}

/// Foundation may sink this far into the terrain so a slope does not leave a gap.
const BUILDING_GROUND_SKIRT: f32 = 0.15;
/// A dense floor deeper than this is the building shell, not a thin skirt.
const SUNK_BODY_FLOOR: f32 = 0.35;
/// A sunk body's top stays below this; a model standing taller is ground-at-origin and
/// its buried skirt is left buried (BUG-135).
const SUNK_BODY_TOP: f32 = 0.3;

/// Y translation that puts a building's structural floor on `y = 0`.
///
/// Vertex histograms separate a thin or gapped foundation skirt (leave the
/// shell, clip the skirt) from a shell whose origin sits in the roof or the
/// centroid (lift the whole mesh). Samples are model-space vertex Y.
/// Metres the upload lifts `kind`'s mesh so it stands on the terrain: the sunk-floor
/// lift for grounded kinds ([`UnitArtKind::anchors_to_ground`]), none for the rest and for
/// kinds drawn at their authored ground line ([`UnitArtKind::keeps_authored_ground_line`]).
pub(crate) fn upload_ground_shift(kind: UnitArtKind, submeshes: &[RgmSubmesh]) -> f32 {
    if kind.anchors_to_ground() && !kind.keeps_authored_ground_line() {
        building_ground_shift(&indexed_height_samples(submeshes))
    } else {
        0.0
    }
}

fn building_ground_shift(samples: &[f32]) -> f32 {
    let mut ys: Vec<f32> = samples.iter().copied().filter(|y| y.is_finite()).collect();
    if ys.is_empty() {
        return 0.0;
    }
    ys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let floor = structural_floor_y(&ys);
    let min_y = ys[0];
    let max_y = ys[ys.len() - 1];
    // BUG-135: retail `.rgm` models are authored ground-at-origin; whatever hangs below
    // y = 0 is a skirt, pit or sandbag footing the engine buries. Only a body that lies
    // wholly below its origin (top under `SUNK_BODY_TOP`) is a sunk shell to lift.
    let sunk = floor < -SUNK_BODY_FLOOR && max_y < SUNK_BODY_TOP;
    let raised = floor > BUILDING_GROUND_SKIRT && min_y > BUILDING_GROUND_SKIRT;
    if sunk || raised {
        -floor
    } else {
        0.0
    }
}

/// Lowest Y of the dense vertical mass. Empty bins break the walk, so a
/// subterranean spike that is disconnected from the shell is not the floor.
fn structural_floor_y(sorted: &[f32]) -> f32 {
    let n = sorted.len();
    if n == 0 {
        return 0.0;
    }
    if n < 8 {
        return sorted[0];
    }
    const BIN: f32 = 0.25;
    let min_y = sorted[0];
    let max_y = sorted[n - 1];
    let b0 = (min_y / BIN).floor() as i32;
    let b1 = (max_y / BIN).floor() as i32;
    let span = (b1 - b0 + 1).max(1) as usize;
    if span > 10_000 {
        return sorted[0];
    }
    let mut counts = vec![0u32; span];
    for y in sorted {
        let b = ((*y / BIN).floor() as i32 - b0) as usize;
        if b < counts.len() {
            counts[b] += 1;
        }
    }
    let mut mode = 0usize;
    for (i, count) in counts.iter().enumerate() {
        if *count > counts[mode] {
            mode = i;
        }
    }
    let thresh = (counts[mode] as f32 * 0.18).max(6.0);
    let mut low = mode;
    while low > 0 {
        let below = low - 1;
        if counts[below] as f32 >= thresh {
            low = below;
        } else {
            break;
        }
    }
    let floor_edge = (b0 + low as i32) as f32 * BIN;
    sorted
        .iter()
        .copied()
        .find(|y| *y >= floor_edge - 1e-4)
        .unwrap_or(sorted[0])
}

fn indexed_height_samples(submeshes: &[RgmSubmesh]) -> Vec<f32> {
    let mut ys = Vec::new();
    for sub in submeshes {
        let mut seen = vec![false; sub.positions.len()];
        for &idx in &sub.indices {
            let Some(slot) = seen.get_mut(idx as usize) else {
                continue;
            };
            if *slot {
                continue;
            }
            *slot = true;
            ys.push(sub.positions[idx as usize][1]);
        }
    }
    ys
}

fn anchor_building_positions(positions: &mut [[f32; 3]], shift: f32) {
    for p in positions {
        p[1] += shift;
        if p[1] < -BUILDING_GROUND_SKIRT {
            p[1] = -BUILDING_GROUND_SKIRT;
        }
    }
}

/// A barrel-part piece belongs to the gun when it sits forward of the turret pivot
/// on the gun line. Fuel drums ride the rear deck or hull sides.
const GUN_LINE_HALF_WIDTH_M: f32 = 0.6;
const GUN_FORWARD_MIN_M: f32 = 0.0;

/// Move connected pieces of `Barrel` submeshes that are not on the gun line back to the
/// static hull (`Body`, pivot removed). The gun keeps rotating with the turret; external
/// fuel drums and other "barrel"-named hull props stay put when the turret turns.
///
/// A model is only touched when its barrel part has real gun pieces forward of the pivot,
/// so a model authored facing the other way is left as parsed.
fn split_stray_barrel_parts(subs: &mut Vec<RgmSubmesh>) {
    let mut extra = Vec::new();
    for sub in subs.iter_mut() {
        if sub.part_kind != MeshPartKind::Barrel || sub.indices.len() < 3 {
            continue;
        }
        let comps = triangle_components(&sub.indices, sub.positions.len());
        let mut gun = Vec::new();
        let mut stray = Vec::new();
        for comp in comps {
            let mut c = Vec3::ZERO;
            let mut n = 0.0f32;
            for &t in &comp {
                for k in 0..3 {
                    if let Some(p) = sub.positions.get(sub.indices[t * 3 + k] as usize) {
                        c += Vec3::from_array(*p);
                        n += 1.0;
                    }
                }
            }
            if n == 0.0 {
                continue;
            }
            c /= n;
            if c.z > GUN_FORWARD_MIN_M && c.x.abs() < GUN_LINE_HALF_WIDTH_M {
                gun.extend(comp);
            } else {
                stray.extend(comp);
            }
        }
        if gun.is_empty() || stray.is_empty() {
            continue;
        }
        gun.sort_unstable();
        stray.sort_unstable();
        let tri_indices = |tris: &[usize]| -> Vec<u32> {
            tris.iter()
                .flat_map(|&t| sub.indices[t * 3..t * 3 + 3].iter().copied())
                .collect()
        };
        let stray_idx = tri_indices(&stray);
        let gun_idx = tri_indices(&gun);
        let pivot = Vec3::from_array(sub.pivot);
        let mut hull = sub.clone();
        hull.part_kind = MeshPartKind::Body;
        hull.pivot = [0.0, 0.0, 0.0];
        for p in &mut hull.positions {
            *p = (Vec3::from_array(*p) + pivot).to_array();
        }
        hull.indices = stray_idx;
        sub.indices = gun_idx;
        extra.push(hull);
    }
    subs.extend(extra);
}

/// Triangles grouped by shared vertex index. Each group lists triangle numbers.
fn triangle_components(indices: &[u32], vertex_count: usize) -> Vec<Vec<usize>> {
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    let mut parent: Vec<usize> = (0..vertex_count).collect();
    let tris = indices.len() / 3;
    for t in 0..tris {
        let a = indices[t * 3] as usize;
        if a >= vertex_count {
            continue;
        }
        for k in 1..3 {
            let b = indices[t * 3 + k] as usize;
            if b >= vertex_count {
                continue;
            }
            let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
            if ra != rb {
                parent[rb] = ra;
            }
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for t in 0..tris {
        let a = indices[t * 3] as usize;
        if a >= vertex_count {
            continue;
        }
        let r = find(&mut parent, a);
        groups.entry(r).or_default().push(t);
    }
    let mut out: Vec<Vec<usize>> = groups.into_values().collect();
    out.sort_by_key(|g| g[0]);
    out
}

/// Model-space AABB over every indexed vertex, or `None` for an empty model.
fn model_bounds(model: &RgmModel) -> Option<(Vec3, Vec3)> {
    let mut mn = Vec3::splat(f32::MAX);
    let mut mx = Vec3::splat(f32::MIN);
    let mut any = false;
    for sub in &model.submeshes {
        for &i in &sub.indices {
            if let Some(p) = sub.positions.get(i as usize) {
                let v = Vec3::from_array(*p);
                if v.is_finite() {
                    mn = mn.min(v);
                    mx = mx.max(v);
                    any = true;
                }
            }
        }
    }
    any.then_some((mn, mx))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor(ys: &[f32]) -> Vec<f32> {
        let shift = building_ground_shift(ys);
        let mut positions: Vec<[f32; 3]> = ys.iter().map(|y| [0.0, *y, 0.0]).collect();
        anchor_building_positions(&mut positions, shift);
        positions.into_iter().map(|p| p[1]).collect()
    }

    #[test]
    fn building_ground_anchor_handles_flush_skirt_and_shifted_origins() {
        // Ground-flush: the shell already stands on y = 0.
        let flush = anchor(&[vec![0.0; 24], vec![1.2; 10], vec![3.0; 8], vec![5.5; 6]].concat());
        assert!(flush.iter().all(|y| *y >= -BUILDING_GROUND_SKIRT - 1e-4));
        assert!(
            (flush[0] - 0.0).abs() < 1e-4,
            "flush floor moved to {}",
            flush[0]
        );
        assert!((flush[flush.len() - 1] - 5.5).abs() < 1e-4);

        // Deep skirt: body on the ground, a disconnected foundation far below.
        let mut skirt_src = vec![0.0; 36];
        skirt_src.extend(std::iter::repeat_n(2.0, 18));
        skirt_src.extend([4.5, 6.0, -4.0, -3.6, -2.8, -4.0]);
        let skirt = anchor(&skirt_src);
        assert!(
            (skirt[0] - 0.0).abs() < 1e-4,
            "skirt body lifted to {}",
            skirt[0]
        );
        assert!((skirt[36] - 2.0).abs() < 1e-4, "skirt wall moved");
        assert!(
            skirt[skirt.len() - 4..]
                .iter()
                .all(|y| (*y + BUILDING_GROUND_SKIRT).abs() < 1e-3),
            "skirt was not clipped to -0.15: {:?}",
            &skirt[skirt.len() - 4..]
        );

        // Shifted origin: walls and roof are entirely below the ground plane.
        let mut shifted_src = Vec::new();
        for step in 0..16 {
            shifted_src.extend(std::iter::repeat_n(-5.0 + step as f32 * 0.25, 12));
        }
        let shifted = anchor(&shifted_src);
        let min = shifted.iter().copied().fold(f32::MAX, f32::min);
        let max = shifted.iter().copied().fold(f32::MIN, f32::max);
        assert!(
            (min - 0.0).abs() < 1e-3,
            "shifted floor should land on y = 0, min={min}"
        );
        assert!(max > 3.0, "shifted height collapsed, max={max}");
        assert!(shifted.iter().all(|y| *y >= -BUILDING_GROUND_SKIRT - 1e-3));

        // Whole shell floating above the plane comes back down onto it.
        let mut floating_src = vec![2.0; 24];
        floating_src.extend(std::iter::repeat_n(4.5, 12));
        let floating = anchor(&floating_src);
        let float_min = floating.iter().copied().fold(f32::MAX, f32::min);
        assert!(
            (float_min - 0.0).abs() < 1e-3,
            "floating shell stayed up, min={float_min}"
        );
    }

    #[test]
    fn t34_85_bunker_medic_strip_sandbag_and_t3_art_resolve() {
        assert_eq!(
            UnitArtKind::for_faction_squad("soviet", SquadRole::LightTank, "T-34/85 Medium Tank"),
            UnitArtKind::SovietTank85
        );
        assert_eq!(
            UnitArtKind::for_faction_squad("soviet", SquadRole::LightTank, "T-34/76 Medium Tank"),
            UnitArtKind::SovietTank
        );
        assert_eq!(
            UnitArtKind::for_faction_building("soviet", BuildingKind::MotorPool),
            UnitArtKind::SovietMotorPool
        );
        assert_eq!(
            UnitArtKind::for_faction_building("german", BuildingKind::MotorPool),
            UnitArtKind::GermanMotorPool
        );

        let dir =
            std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        if !dir.join("RelicCoH2.module").is_file() {
            return;
        }
        let vfs = Vfs::mount(dir, "english").unwrap();
        let art = PreloadedUnitArt::load(&vfs);
        assert!(art.models.contains_key(&UnitArtKind::SovietTank85));
        assert!(art.models.contains_key(&UnitArtKind::SovietMotorPool));
        assert!(art.models.contains_key(&UnitArtKind::GermanMotorPool));
        assert!(art.models.contains_key(&UnitArtKind::SandbagWall));
        let bunker = art
            .models
            .get(&UnitArtKind::GermanBunker)
            .expect("German bunker mesh");
        assert!(
            bunker
                .submeshes
                .iter()
                .all(|s| !has_ascii_ignore_case(&s.material_name, "medic")),
            "German MG bunker must strip the gBunker_medic Red Cross submesh"
        );
    }
    #[test]
    fn t1_to_t4_roster_roles_resolve_to_their_own_art_and_load() {
        use UnitArtKind as K;
        let cases = [
            ("soviet", SquadRole::EliteInfantry, K::SovietPenal),
            ("soviet", SquadRole::Sniper, K::SovietSniper),
            ("soviet", SquadRole::ScoutVehicle, K::SovietScoutCar),
            ("soviet", SquadRole::Halftrack, K::SovietHalftrack),
            ("soviet", SquadRole::AssaultGun, K::SovietSu76),
            ("soviet", SquadRole::TankDestroyer, K::SovietSu85),
            ("soviet", SquadRole::RocketArtillery, K::SovietKatyusha),
            ("german", SquadRole::EliteInfantry, K::GermanPanzergrenadier),
            ("german", SquadRole::Sniper, K::GermanSniper),
            ("german", SquadRole::ScoutVehicle, K::GermanScoutCar),
            ("german", SquadRole::Halftrack, K::GermanHalftrack),
            ("german", SquadRole::AssaultGun, K::GermanStug),
            ("german", SquadRole::TankDestroyer, K::GermanPanther),
            ("german", SquadRole::RocketArtillery, K::GermanPanzerwerfer),
        ];
        for (fac, role, want) in cases {
            assert_eq!(
                UnitArtKind::for_faction_squad(fac, role, ""),
                want,
                "{fac} {role:?}"
            );
        }
        assert_eq!(
            UnitArtKind::for_faction_crew_weapon("german", SquadRole::Mortar, false),
            Some(K::GermanMortar)
        );
        assert_eq!(
            UnitArtKind::for_faction_crew_weapon("soviet", SquadRole::Mortar, false),
            Some(K::SovietMortar82)
        );

        let dir =
            std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        if !dir.join("RelicCoH2.module").is_file() {
            return;
        }
        let vfs = Vfs::mount(dir, "english").unwrap();
        let art = PreloadedUnitArt::load(&vfs);
        for (_, _, kind) in cases {
            assert!(art.models.contains_key(&kind), "{kind:?} mesh should load");
        }
        for kind in [
            K::GermanMortar,
            K::SovietMortar82,
            K::GermanAtGun,
            K::GermanHmgGun,
        ] {
            assert!(art.models.contains_key(&kind), "{kind:?} mesh should load");
        }
    }

    #[test]
    fn t70_guards_ptrs_and_m3a1_guns_resolve() {
        use UnitArtKind as K;
        assert_eq!(
            K::for_faction_squad("soviet", SquadRole::LightTank, "T-70M"),
            K::SovietT70
        );
        assert_eq!(
            K::for_faction_squad("soviet", SquadRole::LightTank, "T-34/76 Medium Tank"),
            K::SovietTank
        );
        assert_eq!(
            K::for_faction_squad("soviet", SquadRole::LineInfantry, "Guards Rifle Infantry"),
            K::SovietGuards
        );
        assert_eq!(K::SovietGuards.rifle_for_infantry(), Some(K::SovietPtrs));
        assert_eq!(
            K::for_faction_squad("soviet", SquadRole::EliteInfantry, "Penal Battalion"),
            K::SovietPenal
        );
        assert_eq!(
            K::for_faction_squad(
                "soviet",
                SquadRole::EliteInfantry,
                "Penal Battalion PTRS-41"
            ),
            K::SovietPtrsPenal
        );
        assert_eq!(K::SovietPtrsPenal.rifle_for_infantry(), Some(K::SovietPtrs));
        assert_eq!(
            K::for_faction_squad("soviet", SquadRole::LineInfantry, "Conscript DP-28"),
            K::SovietDp28Squad
        );
        assert_eq!(K::SovietDp28Squad.rifle_for_infantry(), Some(K::SovietDp28));
        assert_eq!(
            K::for_faction_squad("aef", SquadRole::ScoutVehicle, "M3A1 Scout Car"),
            K::SovietScoutCar
        );

        let dir =
            std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        if !dir.join("RelicCoH2.module").is_file() {
            return;
        }
        let vfs = Vfs::mount(dir, "english").unwrap();
        let art = PreloadedUnitArt::load(&vfs);
        for kind in [
            K::SovietT70,
            K::SovietGuards,
            K::SovietPtrs,
            K::SovietDp28,
            K::SovietPtrsPenal,
        ] {
            let model = art
                .models
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} mesh should load"));
            assert!(!model.submeshes.is_empty(), "{kind:?} has no triangles");
        }
        let guards = art.models.get(&K::SovietGuards).unwrap();
        assert!(
            guards
                .materials
                .keys()
                .any(|k| k.contains("cape") || k.contains("rifleman")),
            "guards must use the elite rifleman cape, not the conscript body"
        );
        let scout = art.models.get(&K::SovietScoutCar).unwrap();
        let gun_tris: usize = scout
            .submeshes
            .iter()
            .filter(|s| {
                let mat = s.material_name.to_ascii_lowercase();
                mat.contains("50") || mat.contains("30") || mat.contains("pintle")
            })
            .map(|s| s.indices.len() / 3)
            .sum();
        assert!(
            gun_tris > 100,
            "M3A1 pintle .50 and .30 should be baked onto the hull, got {gun_tris} gun tris"
        );
        assert!(
            scout.submeshes.iter().any(|s| {
                s.part_kind == MeshPartKind::Body
                    && s.material_name.to_ascii_lowercase().contains("50")
            }),
            "the .50 cal must stay a hull part so it is not spun off as a turret"
        );
    }

    #[test]
    fn retail_handhelds_for_all_five_factions() {
        use SquadRole as R;
        use UnitArtKind as K;

        // (faction, role, display name, body, handheld). Names match the sim
        // roster and the upgrade suffixes `apply_special_weapon_upgrade` appends.
        let cases = [
            (
                "soviet",
                R::LineInfantry,
                "Conscript Squad",
                K::SovietInfantry,
                K::SovietRifle,
            ),
            (
                "soviet",
                R::LineInfantry,
                "Conscript Squad (DP-28)",
                K::SovietDp28Squad,
                K::SovietDp28,
            ),
            ("soviet", R::EliteInfantry, "", K::SovietPenal, K::SovietSvt),
            (
                "soviet",
                R::EliteInfantry,
                "Penal Battalion",
                K::SovietPenal,
                K::SovietSvt,
            ),
            (
                "soviet",
                R::EliteInfantry,
                "Penal Battalion (PTRS-41)",
                K::SovietPtrsPenal,
                K::SovietPtrs,
            ),
            (
                "soviet",
                R::Pioneer,
                "Combat Engineer Squad",
                K::SovietEngineer,
                K::SovietRifle,
            ),
            (
                "soviet",
                R::Pioneer,
                "Combat Engineer Squad flamethrower",
                K::SovietEngineerFlame,
                K::SovietFlamethrower,
            ),
            (
                "soviet",
                R::Pioneer,
                "Combat Engineer Squad minesweeper",
                K::SovietEngineerSweep,
                K::MineDetector,
            ),
            (
                "soviet",
                R::LineInfantry,
                "Guards Rifle Infantry",
                K::SovietGuards,
                K::SovietPtrs,
            ),
            (
                "soviet",
                R::LineInfantry,
                "Guards Rifle Infantry (DP-28)",
                K::SovietGuardsDp28,
                K::SovietDp28,
            ),
            (
                "soviet",
                R::LineInfantry,
                "Shock Troops",
                K::SovietShock,
                K::SovietPpsh,
            ),
            (
                "soviet",
                R::Sniper,
                "Sniper",
                K::SovietSniper,
                K::SovietMosinSniper,
            ),
            (
                "german",
                R::LineInfantry,
                "",
                K::GermanInfantry,
                K::GermanRifle,
            ),
            (
                "german",
                R::LineInfantry,
                "Grenadier Squad",
                K::GermanInfantry,
                K::GermanRifle,
            ),
            (
                "german",
                R::LineInfantry,
                "Grenadier Squad (LMG42)",
                K::GermanGrenadierLmg,
                K::GermanMg42,
            ),
            ("german", R::Pioneer, "", K::GermanPioneer, K::GermanMp40),
            (
                "german",
                R::Pioneer,
                "Pioneer Squad",
                K::GermanPioneer,
                K::GermanMp40,
            ),
            (
                "german",
                R::EliteInfantry,
                "",
                K::GermanPanzergrenadier,
                K::GermanStg44,
            ),
            (
                "german",
                R::EliteInfantry,
                "Panzergrenadiers",
                K::GermanPanzergrenadier,
                K::GermanStg44,
            ),
            (
                "german",
                R::EliteInfantry,
                "Panzergrenadiers (Panzerschreck)",
                K::GermanPanzerSchreck,
                K::GermanPanzerschreck,
            ),
            (
                "german",
                R::Pioneer,
                "Pioneer Squad flamethrower",
                K::GermanPioneerFlame,
                K::GermanFlamethrower,
            ),
            (
                "german",
                R::Sniper,
                "Sniper",
                K::GermanSniper,
                K::GermanSniperRifle,
            ),
            (
                "aef",
                R::LineInfantry,
                "Riflemen",
                K::UsfInfantry,
                K::UsfRifle,
            ),
            (
                "aef",
                R::LineInfantry,
                "Riflemen (BAR)",
                K::UsfRifleBar,
                K::UsfBar,
            ),
            (
                "aef",
                R::LineInfantry,
                "Riflemen (Bazooka)",
                K::UsfRifleBazooka,
                K::UsfBazooka,
            ),
            (
                "aef",
                R::Pioneer,
                "Rear Echelon Troops",
                K::UsfRearEchelon,
                K::UsfCarbine,
            ),
            (
                "aef",
                R::EliteInfantry,
                "",
                K::UsfParatrooper,
                K::UsfCarbine,
            ),
            (
                "aef",
                R::EliteInfantry,
                "Paratroopers",
                K::UsfParatrooper,
                K::UsfCarbine,
            ),
            (
                "aef",
                R::LineInfantry,
                "Airborne",
                K::UsfParatrooper,
                K::UsfCarbine,
            ),
            (
                "aef",
                R::EliteInfantry,
                "Paratroopers 1919",
                K::UsfParatrooperLmg,
                K::UsfM1919,
            ),
            (
                "aef",
                R::LineInfantry,
                "Rangers",
                K::UsfRanger,
                K::UsfRifle,
            ),
            (
                "aef",
                R::Sniper,
                "Pathfinders",
                K::UsfPathfinder,
                K::UsfCarbine,
            ),
            (
                "west_german",
                R::LineInfantry,
                "Volksgrenadiers",
                K::OkwInfantry,
                K::OkwRifle,
            ),
            (
                "west_german",
                R::LineInfantry,
                "Volksgrenadiers (StG44)",
                K::OkwVolksStg,
                K::OkwStg44,
            ),
            (
                "west_german",
                R::Pioneer,
                "Sturmpioneer Squad",
                K::OkwSturmpioneer,
                K::OkwStg44,
            ),
            (
                "west_german",
                R::Pioneer,
                "Sturmpioneer Squad (Panzerschreck)",
                K::OkwSturmSchreck,
                K::OkwPanzerschreck,
            ),
            ("west_german", R::EliteInfantry, "", K::OkwOber, K::OkwRifle),
            (
                "west_german",
                R::EliteInfantry,
                "Obersoldaten",
                K::OkwOber,
                K::OkwRifle,
            ),
            (
                "west_german",
                R::EliteInfantry,
                "Obersoldaten MG34",
                K::OkwOberMg34,
                K::OkwMg34,
            ),
            (
                "west_german",
                R::LineInfantry,
                "Fallschirmjäger",
                K::OkwFallschirm,
                K::OkwRifle,
            ),
            (
                "west_german",
                R::Sniper,
                "Jaeger Light Infantry",
                K::GermanSniper,
                K::GermanSniperRifle,
            ),
            (
                "british",
                R::LineInfantry,
                "Infantry Section",
                K::BritishInfantry,
                K::BritishRifle,
            ),
            (
                "british",
                R::LineInfantry,
                "Infantry Section (Bren)",
                K::BritishSectionBren,
                K::BritishBren,
            ),
            (
                "british",
                R::LineInfantry,
                "Infantry Section (PIAT)",
                K::BritishSectionPiat,
                K::BritishPiat,
            ),
            (
                "british",
                R::Pioneer,
                "Royal Engineers",
                K::BritishEngineer,
                K::BritishSten,
            ),
            (
                "british",
                R::EliteInfantry,
                "",
                K::BritishCommando,
                K::BritishSten,
            ),
            (
                "british",
                R::EliteInfantry,
                "Commandos",
                K::BritishCommando,
                K::BritishSten,
            ),
            (
                "british",
                R::Sniper,
                "Sniper",
                K::BritishSniper,
                K::BritishBoysRifle,
            ),
        ];
        for (fac, role, name, body, gun) in cases {
            let got = K::for_faction_squad(fac, role, name);
            assert_eq!(got, body, "{fac} {role:?} '{name}'");
            assert_eq!(
                got.rifle_for_infantry(),
                Some(gun),
                "{fac} '{name}' handheld"
            );
        }
        assert!(K::SovietMosinSniper.keeps_optic());
        assert!(K::GermanSniperRifle.keeps_optic());
        assert!(K::BritishSniperRifle.keeps_optic());
        assert!(!K::BritishRifle.keeps_optic());
        assert!(!K::SovietSvt.keeps_optic());
        assert!(!K::GermanRifle.keeps_optic());

        let dir =
            std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        if !dir.join("RelicCoH2.module").is_file() {
            return;
        }
        let vfs = Vfs::mount(dir, "english").expect("mount CoH2 VFS");
        let art = PreloadedUnitArt::load(&vfs);

        let weapons = [
            (
                K::SovietSvt,
                "data/art/armies/soviet/weapons/rifle_svt40/rifle_svt40.rgm",
                "svt",
            ),
            (
                K::SovietPpsh,
                "data/art/armies/soviet/weapons/smg_ppsh41/smg_ppsh41.rgm",
                "ppsh",
            ),
            (
                K::SovietPtrs,
                "data/art/armies/soviet/weapons/rifle_ptrs41/rifle_ptrs41.rgm",
                "ptrs",
            ),
            (
                K::SovietMosinSniper,
                "data/art/armies/soviet/weapons/rifle_mosin_nagant_sniper/rifle_mosin_nagant_sniper.rgm",
                "mosin",
            ),
            (
                K::SovietRifle,
                "data/art/armies/soviet/weapons/rifle_mosin_nagant/rifle_mosin_nagant.rgm",
                "mosin",
            ),
            (
                K::SovietFlamethrower,
                "data/art/armies/soviet/weapons/flamethrower_roks3/flamethrower_roks3.rgm",
                "roks",
            ),
            (
                K::GermanMp40,
                "data/art/armies/german/weapons/smg_mp40/smg_mp40.rgm",
                "mp40",
            ),
            (
                K::GermanRifle,
                "data/art/armies/german/weapons/rifle_kar98/rifle_kar98.rgm",
                "kar98",
            ),
            (
                K::GermanMg42,
                "data/art/armies/german/weapons/mg42_light/mg42_light.rgm",
                "mg42",
            ),
            (
                K::GermanStg44,
                "data/art/armies/german/weapons/smg_mp44/smg_mp44.rgm",
                "mp44",
            ),
            (
                K::GermanPanzerschreck,
                "data/art/armies/german/weapons/panzerschreck/panzerschreck.rgm",
                "panzerschreck",
            ),
            (
                K::GermanSniperRifle,
                "data/art/armies/german/weapons/rifle_g43_sniper/rifle_g43_sniper.rgm",
                "g43",
            ),
            (
                K::GermanFlamethrower,
                "data/art/armies/german/weapons/flamethrower/flamethrower.rgm",
                "flamethrower",
            ),
            (
                K::UsfRifle,
                "data/art/armies/aef/weapons/rifle_m1_garand/rifle_m1_garand.rgm",
                "garand",
            ),
            (
                K::UsfCarbine,
                "data/art/armies/aef/weapons/rifle_m1_carbine/rifle_m1_carbine.rgm",
                "carbine",
            ),
            (
                K::UsfBar,
                "data/art/armies/aef/weapons/rifle_m1918a2_browning/rifle_m1918a2_browning.rgm",
                "m1918",
            ),
            (
                K::UsfBazooka,
                "data/art/armies/aef/weapons/bazooka_m9/bazooka_m9.rgm",
                "bazooka",
            ),
            (
                K::UsfThompson,
                "data/art/armies/aef/weapons/smg_m1_thompson/smg_m1_thompson.rgm",
                "thompson",
            ),
            (
                K::UsfM1919,
                "data/art/armies/aef/weapons/lmg_m1919a6/lmg_m1919a6.rgm",
                "1919",
            ),
            (
                K::OkwRifle,
                "data/art/armies/west_german/weapons/west_german_rifle_kar98/west_german_rifle_kar98.rgm",
                "kar98",
            ),
            (
                K::OkwStg44,
                "data/art/armies/west_german/weapons/smg_mp44_default/smg_mp44_default.rgm",
                "mp44",
            ),
            (
                K::OkwMg34,
                "data/art/armies/west_german/weapons/lmg_mg34/lmg_mg34.rgm",
                "mg34",
            ),
            (
                K::OkwFg42,
                "data/art/armies/west_german/weapons/rifle_fg42/rifle_fg42.rgm",
                "fg42",
            ),
            (
                K::OkwPanzerschreck,
                "data/art/armies/west_german/weapons/west_german_panzerschreck/west_german_panzerschreck.rgm",
                "panzerschreck",
            ),
            (
                K::BritishRifle,
                "data/art/armies/british/weapons/rifle_lee_enfield/rifle_lee_enfield.rgm",
                "enfield",
            ),
            (
                K::BritishSniperRifle,
                "data/art/armies/british/weapons/rifle_lee_enfield/rifle_lee_enfield.rgm",
                "enfield",
            ),
            (
                K::BritishSten,
                "data/art/armies/british/weapons/smg_mk2_sten/smg_mk2_sten.rgm",
                "sten",
            ),
            (
                K::BritishBren,
                "data/art/armies/british/weapons/bren_gun/bren_gun.rgm",
                "bren",
            ),
            (
                K::BritishPiat,
                "data/art/armies/british/weapons/piat/piat.rgm",
                "piat",
            ),
            (
                K::MineDetector,
                "data/art/armies/common/props/mine_detector/mine_detector.rgm",
                "mine_detector",
            ),
        ];
        for (kind, path, token) in weapons {
            let bytes = vfs.read(path).unwrap_or_else(|err| panic!("{path}: {err}"));
            assert!(bytes.len() > 500, "{path} is {} bytes", bytes.len());
            let parsed =
                RgmModel::parse(&bytes).unwrap_or_else(|err| panic!("parse {path}: {err}"));
            assert!(
                !parsed.submeshes.is_empty(),
                "{path} parsed with no submeshes"
            );
            let loaded = art
                .models
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} did not load from {path}"));
            let tris: usize = loaded.submeshes.iter().map(|s| s.indices.len() / 3).sum();
            assert!(tris > 20, "{kind:?} has {tris} triangles");
            let mut blob = String::new();
            for (key, mat) in &loaded.materials {
                blob.push_str(key);
                blob.push(' ');
                if let Some(tex) = &mat.diffuse_tex {
                    blob.push_str(tex);
                    blob.push(' ');
                }
            }
            for sub in &loaded.submeshes {
                blob.push_str(&sub.name);
                blob.push(' ');
                blob.push_str(&sub.material_name);
                blob.push(' ');
            }
            let blob = blob.to_ascii_lowercase();
            assert!(blob.contains(token), "{kind:?} mesh text lacks '{token}'");
        }

        // The retail Enfield bakes the optic into the rifle mesh. The only
        // separate "scope" object the parser keeps is the scope-hull bone.
        // `keeps_optic` still retains a scope-named submesh on the sniper.
        let enfield = art.models.get(&K::BritishRifle).expect("enfield");
        assert!(
            enfield
                .bones
                .iter()
                .any(|b| b.name.to_ascii_lowercase().contains("scope")),
            "Lee-Enfield must keep the retail scope bone"
        );
        let sniper_rifle = art
            .models
            .get(&K::BritishSniperRifle)
            .expect("enfield sniper");
        assert!(
            sniper_rifle
                .bones
                .iter()
                .any(|b| b.name.to_ascii_lowercase().contains("scope")),
            "British sniper rifle must keep the scope bone"
        );
        for kind in [
            K::SovietPenal,
            K::SovietShock,
            K::GermanPioneer,
            K::UsfInfantry,
            K::UsfRearEchelon,
            K::UsfParatrooper,
            K::UsfRanger,
            K::UsfPathfinder,
            K::OkwSturmpioneer,
            K::OkwOber,
            K::OkwFallschirm,
            K::BritishEngineer,
            K::BritishCommando,
            K::BritishSniper,
        ] {
            let model = art
                .models
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} body missing"));
            assert!(
                !model.submeshes.is_empty(),
                "{kind:?} body has no triangles"
            );
        }
    }

    #[test]
    fn british_base_emplacements_and_commandos_load_retail_meshes() {
        use BuildingKind as B;
        use UnitArtKind as K;

        assert_eq!(K::for_faction_building("british", B::Hq), K::BritishHq);
        assert_eq!(
            K::for_faction_building("british", B::BaseBunker),
            K::BritishMgPit
        );
        // Platoon Command Post. Both cards raised by that research share the mesh.
        assert_eq!(
            K::for_faction_building("british", B::Barracks),
            K::BritishBuilding1
        );
        assert_eq!(
            K::for_faction_building("british", B::SupportDepot),
            K::BritishBuilding1
        );
        // Company Command Post. Not the forward assembly and not a Soviet building.
        assert_eq!(
            K::for_faction_building("british", B::MotorPool),
            K::BritishBuilding2
        );
        assert_eq!(
            K::for_faction_building("british", B::TankDepot),
            K::BritishBuilding2
        );

        assert_eq!(
            K::for_field_defense("british", FieldDefenseKind::Bofors),
            K::BritishBofors
        );
        assert_eq!(
            K::for_field_defense("british", FieldDefenseKind::SeventeenPounder),
            K::BritishSeventeenPounder
        );
        assert_eq!(
            K::for_field_defense("british", FieldDefenseKind::SlitTrench),
            K::BritishSlitTrench
        );
        assert_eq!(
            K::for_faction_squad("british", SquadRole::EliteInfantry, "Commando Squad"),
            K::BritishCommando
        );
        assert_eq!(
            K::BritishCommando.rifle_for_infantry(),
            Some(K::BritishSten)
        );

        let cases = [
            (K::BritishHq, "base_hq"),
            (K::BritishBuilding1, "base_01"),
            (K::BritishBuilding2, "base_02"),
            (K::BritishBofors, "bofors"),
            (K::BritishSeventeenPounder, "17_pounder"),
            (K::BritishSlitTrench, "trench"),
            (K::BritishCommando, "commando"),
            (K::BritishSten, "sten"),
        ];
        for (kind, token) in cases {
            let path =
                british_retail_rgm(kind).unwrap_or_else(|| panic!("{kind:?} has no retail path"));
            assert!(
                path.contains(token),
                "{kind:?} path {path} should name the retail {token} mesh"
            );
            assert!(
                !path.contains("soviet")
                    && !path.contains("base_fwd_hq")
                    && !path.contains("pit_mg"),
                "{kind:?} must not fall back to a Soviet mesh, the forward assembly, or the MG pit ({path})"
            );
        }

        let dir =
            std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        if !dir.join("RelicCoH2.module").is_file() {
            return;
        }
        let vfs = Vfs::mount(dir, "english").expect("mount CoH2 VFS");
        let art = PreloadedUnitArt::load(&vfs);
        for (kind, token) in cases {
            let path = british_retail_rgm(kind).unwrap();
            let bytes = vfs.read(path).unwrap_or_else(|err| panic!("{path}: {err}"));
            assert!(bytes.len() > 500, "{path} is {} bytes", bytes.len());
            let parsed =
                RgmModel::parse(&bytes).unwrap_or_else(|err| panic!("parse {path}: {err}"));
            assert!(
                !parsed.submeshes.is_empty(),
                "{path} parsed with no submeshes"
            );
            let loaded = art
                .models
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} did not load from {path}"));
            let tris: usize = loaded.submeshes.iter().map(|s| s.indices.len() / 3).sum();
            assert!(tris > 20, "{kind:?} has {tris} triangles");
            let mut blob = String::new();
            for (key, mat) in &loaded.materials {
                blob.push_str(key);
                blob.push(' ');
                if let Some(tex) = &mat.diffuse_tex {
                    blob.push_str(tex);
                    blob.push(' ');
                }
            }
            for sub in &loaded.submeshes {
                blob.push_str(&sub.name);
                blob.push(' ');
                blob.push_str(&sub.material_name);
                blob.push(' ');
            }
            let blob = blob.to_ascii_lowercase();
            assert!(
                blob.contains(token),
                "{kind:?} loaded mesh text lacks '{token}'"
            );
        }
    }
}

#[cfg(test)]
mod barrel_split_tests {
    use super::*;

    fn quad(at: [f32; 3], base: u32) -> (Vec<[f32; 3]>, Vec<u32>) {
        let [x, y, z] = at;
        (
            vec![
                [x, y, z],
                [x + 0.2, y, z],
                [x, y + 0.2, z],
                [x + 0.2, y + 0.2, z],
            ],
            vec![base, base + 1, base + 2, base + 1, base + 3, base + 2],
        )
    }

    #[test]
    fn fuel_drums_named_barrel_stay_on_the_hull() {
        let mut positions = Vec::new();
        let mut indices = Vec::new();
        // Gun tube forward of the pivot, fuel drum on the rear left of the deck.
        for at in [[0.0, 2.6, 3.0], [-1.6, 2.0, -2.9]] {
            let (p, i) = quad(at, positions.len() as u32);
            positions.extend(p);
            indices.extend(i);
        }
        let n = positions.len();
        let sub = RgmSubmesh {
            name: "t".into(),
            group_name: String::new(),
            material_name: "m".into(),
            part_kind: MeshPartKind::Barrel,
            pivot: [0.0, 0.0, 1.0],
            positions,
            normals: vec![[0.0, 1.0, 0.0]; n],
            uvs: vec![[0.0, 0.0]; n],
            uvs1: Vec::new(),
            own_share: Vec::new(),
            indices,
            joint_indices: Vec::new(),
            joint_weights: Vec::new(),
            bone_palette: Vec::new(),
        };
        let mut subs = vec![sub];
        split_stray_barrel_parts(&mut subs);
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].part_kind, MeshPartKind::Barrel);
        assert_eq!(subs[0].indices.len(), 6, "only the gun tube keeps turning");
        assert_eq!(subs[1].part_kind, MeshPartKind::Body);
        assert_eq!(subs[1].indices.len(), 6);
        // The drum is moved back into hull space by the pivot.
        let drum_vertex = subs[1].positions[subs[1].indices[0] as usize];
        assert!((drum_vertex[2] - (-2.9 + 1.0)).abs() < 1.0e-5);
    }

    #[test]
    fn a_plain_gun_barrel_is_left_alone() {
        let (positions, indices) = quad([0.0, 2.6, 3.0], 0);
        let n = positions.len();
        let mut subs = vec![RgmSubmesh {
            name: "t".into(),
            group_name: String::new(),
            material_name: "m".into(),
            part_kind: MeshPartKind::Barrel,
            pivot: [0.0, 0.0, 1.0],
            positions,
            normals: vec![[0.0, 1.0, 0.0]; n],
            uvs: vec![[0.0, 0.0]; n],
            uvs1: Vec::new(),
            own_share: Vec::new(),
            indices,
            joint_indices: Vec::new(),
            joint_weights: Vec::new(),
            bone_palette: Vec::new(),
        }];
        split_stray_barrel_parts(&mut subs);
        assert_eq!(subs.len(), 1);
    }
}

#[cfg(test)]
mod pbr_tests {
    use super::*;
    use std::collections::HashSet;

    fn retail_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    #[test]
    fn basehead_variants_follow_retail_race_tags() {
        for kind in [
            UnitArtKind::SovietInfantry,
            UnitArtKind::SovietPenal,
            UnitArtKind::SovietSniper,
        ] {
            let v = basehead_variant(kind);
            assert!(
                matches!(BASEHEAD_RACE[v - 1], "soviet" | "common"),
                "{kind:?} -> {v}"
            );
        }
        for kind in [
            UnitArtKind::GermanInfantry,
            UnitArtKind::OkwInfantry,
            UnitArtKind::OkwOber,
        ] {
            let v = basehead_variant(kind);
            assert!(
                matches!(BASEHEAD_RACE[v - 1], "german" | "common"),
                "{kind:?} -> {v}"
            );
        }
        for kind in [
            UnitArtKind::UsfInfantry,
            UnitArtKind::BritishInfantry,
            UnitArtKind::BritishCommando,
        ] {
            assert_eq!(
                BASEHEAD_RACE[basehead_variant(kind) - 1],
                "common",
                "{kind:?}"
            );
        }
        assert!(is_skin_material("base_head_04"));
        assert!(!is_skin_material("grenadier_hat"));
        assert!(!is_skin_material("soviet_engineer_hand"));
    }

    /// Every infantry kind of all five factions wears a retail face whose skinning resolves
    /// against its own skeleton and whose 512×256 diffuse loads at full mip-0 size.
    #[test]
    fn every_infantry_kind_wears_a_retail_basehead_face_and_hands() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let art = PreloadedUnitArt::load(&vfs);
        let mut factions = HashSet::new();
        let mut checked = 0;
        for (kind, model) in &art.models {
            if !kind.is_infantry() || kind.is_rifle() {
                continue;
            }
            let head = model
                .submeshes
                .iter()
                .find(|s| is_skin_material(&s.material_name))
                .unwrap_or_else(|| panic!("{kind:?} has no head/face submesh"));
            assert!(head.indices.len() / 3 >= 800, "{kind:?} head tris");
            assert!(
                head.bone_palette
                    .iter()
                    .any(|b| b.name.eq_ignore_ascii_case("metarig_head")),
                "{kind:?} head not bound to metarig_head"
            );
            for pb in &head.bone_palette {
                assert!(
                    pb.name.eq_ignore_ascii_case("identity")
                        || model
                            .bones
                            .iter()
                            .any(|b| b.name.eq_ignore_ascii_case(&pb.name)),
                    "{kind:?} head palette bone {} missing from skeleton",
                    pb.name
                );
            }
            let mat = &model.materials[&head.material_name.to_ascii_lowercase()];
            for (slot, tref) in [
                ("diffuse", mat.diffuse_tex.as_deref()),
                ("normal", mat.normal_tex.as_deref()),
            ] {
                let tref = tref.unwrap_or_else(|| panic!("{kind:?} head has no {slot}"));
                let path = BlueprintArtIndex::resolve_rgt_path(&vfs, tref)
                    .unwrap_or_else(|| panic!("{kind:?} head {slot} {tref} unresolved"));
                let tex = art
                    .textures
                    .get(&path)
                    .unwrap_or_else(|| panic!("{path} not cached"));
                let declared = RgtTexture::declared_size(&vfs.read(&path).unwrap()).unwrap();
                assert_eq!((tex.width, tex.height), declared, "{path} mip 0");
                assert!(tex.width >= 512, "{path} {}x{}", tex.width, tex.height);
            }
            let hands = model
                .submeshes
                .iter()
                .filter(|s| has_ascii_ignore_case(&s.material_name, "hand"))
                .collect::<Vec<_>>();
            assert!(!hands.is_empty(), "{kind:?} has no hands");
            for h in hands {
                for pb in &h.bone_palette {
                    assert!(
                        pb.name.eq_ignore_ascii_case("identity")
                            || model
                                .bones
                                .iter()
                                .any(|b| b.name.eq_ignore_ascii_case(&pb.name)),
                        "{kind:?} hand palette bone {} missing from skeleton",
                        pb.name
                    );
                }
            }
            let name = format!("{kind:?}");
            for f in ["Soviet", "German", "Usf", "Okw", "British"] {
                if name.starts_with(f) {
                    factions.insert(f);
                }
            }
            checked += 1;
        }
        assert_eq!(factions.len(), 5, "factions with faces: {factions:?}");
        assert!(checked >= 40, "only {checked} infantry kinds checked");

        // LOD0 only: the conscript body is its 2,694 LOD0 triangles, not 5,398 stacked LODs.
        let conscript = &art.models[&UnitArtKind::SovietInfantry];
        let body: usize = conscript
            .submeshes
            .iter()
            .filter(|s| s.material_name.eq_ignore_ascii_case("conscript"))
            .map(|s| s.indices.len() / 3)
            .sum();
        assert_eq!(body, 2694);
    }

    /// Vehicles and buildings bind diffuse + normal + ORM (roughness/metal/AO) with tangents;
    /// soldier faces bind their own normal map with a matte, non-metal skin lobe.
    #[test]
    fn vehicles_buildings_and_faces_upload_full_pbr_maps() {
        use UnitArtKind as K;
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut art = PreloadedUnitArt::load(&vfs);
        let keep = [K::SovietTank, K::BritishHq, K::SovietHq, K::SovietInfantry];
        art.models.retain(|k, _| keep.contains(k));
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        let lib =
            UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);

        for kind in [K::SovietTank, K::BritishHq, K::SovietHq] {
            let parts = lib
                .parts
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} not uploaded"));
            let mut mapped_tris = 0usize;
            let mut total_tris = 0usize;
            for (mesh_h, mat_h) in parts {
                let mesh = meshes.get(mesh_h).unwrap();
                assert_eq!(mesh.asset_usage, RenderAssetUsages::MAIN_WORLD, "off the card until it is drawn");
                let tris = mesh.indices().map_or(0, |i| i.len() / 3);
                total_tris += tris;
                let mat = materials.get(mat_h).unwrap();
                let Some(nrm) = mat.normal_map_texture.as_ref() else {
                    continue;
                };
                mapped_tris += tris;
                let orm = mat.metallic_roughness_texture.as_ref().unwrap_or_else(|| {
                    panic!("{kind:?} normal-mapped part lacks metallic-roughness")
                });
                assert_eq!(
                    mat.occlusion_texture.as_ref(),
                    Some(orm),
                    "{kind:?} ORM shared"
                );
                assert!(mat.flip_normal_map_y);
                let rough = if kind.is_armour() { ARMOUR_ROUGHNESS } else { 1.0 };
                assert_eq!((mat.perceptual_roughness, mat.metallic), (rough, 1.0));
                assert!(
                    mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_some(),
                    "{kind:?} normal-mapped mesh lacks tangents"
                );
                let nimg = images.get(nrm).unwrap();
                assert_eq!(nimg.texture_descriptor.format, TextureFormat::Rg8Unorm);
                assert!(nimg.texture_descriptor.mip_level_count > 1);
                let oimg = images.get(orm).unwrap();
                assert_eq!(oimg.texture_descriptor.format, TextureFormat::Rgba8Unorm);
                assert!(oimg.texture_descriptor.size.width <= UNIT_ORM_MAX_DIM);
                assert!(
                    mat.base_color_texture.is_some(),
                    "{kind:?} normal-mapped part lacks diffuse"
                );
            }
            assert!(
                mapped_tris * 10 >= total_tris * 9,
                "{kind:?}: only {mapped_tris}/{total_tris} triangles normal-mapped"
            );
        }

        // T-34 hull: retail 2048² maps upload capped at 1024² (the filtered mip 1), and the
        // painted hull reads as a dielectric.
        let hull_mat = lib.parts[&K::SovietTank]
            .iter()
            .max_by_key(|(mesh, _)| meshes.get(mesh).unwrap().indices().map_or(0, |i| i.len()))
            .map(|(_, m)| materials.get(m).unwrap())
            .unwrap();
        let nimg = images
            .get(hull_mat.normal_map_texture.as_ref().unwrap())
            .unwrap();
        assert_eq!(nimg.texture_descriptor.size.width, UNIT_TEX_MAX_DIM_LARGE);
        assert!(nimg.texture_descriptor.mip_level_count > 1);
        let dimg = images
            .get(hull_mat.base_color_texture.as_ref().unwrap())
            .unwrap();
        assert_eq!(dimg.texture_descriptor.size.width, UNIT_TEX_MAX_DIM_LARGE);
        // Every unit image honours its cap, and soldiers stay at 512².
        assert!(lib.parts.contains_key(&K::SovietInfantry));
        for kind in [K::SovietInfantry, K::GermanInfantry, K::UsfInfantry] {
            let Some(parts) = lib.parts.get(&kind) else {
                continue;
            };
            for (_, m) in parts {
                let m = materials.get(m).unwrap();
                for h in [&m.base_color_texture, &m.normal_map_texture]
                    .into_iter()
                    .flatten()
                {
                    let img = images.get(h).unwrap();
                    assert!(
                        img.texture_descriptor.size.width <= UNIT_TEX_MAX_DIM_INFANTRY,
                        "{kind:?} texture {}px",
                        img.texture_descriptor.size.width
                    );
                }
            }
        }
        for (_, img) in images.iter() {
            assert!(img.texture_descriptor.size.width <= UNIT_TEX_MAX_DIM_LARGE);
            assert!(crate::texture_upload::is_for_the_card_alone(img), "no copy stays in memory");
        }
        let orm = images
            .get(hull_mat.metallic_roughness_texture.as_ref().unwrap())
            .unwrap();
        let n0 = (orm.texture_descriptor.size.width * orm.texture_descriptor.size.height) as usize;
        let mean = |c: usize| {
            crate::engine_helpers::pixels(orm)[..n0 * 4]
                .as_chunks::<4>().0.iter()
                .map(|p| f64::from(p[c]))
                .sum::<f64>()
                / n0 as f64
        };
        assert!(mean(2) < 64.0, "T-34 hull metallic mean {}", mean(2));
        assert!(
            (80.0..240.0).contains(&mean(1)),
            "T-34 roughness mean {}",
            mean(1)
        );
        assert!(
            (150.0..255.0).contains(&mean(0)),
            "T-34 cavity AO mean {}",
            mean(0)
        );

        // Conscript face: own diffuse + normal, matte skin, skinned and tangent-space ready.
        let parts = &lib.parts[&K::SovietInfantry];
        let face = parts
            .iter()
            .find(|(_, m)| {
                let m = materials.get(m).unwrap();
                m.base_color == Color::WHITE && m.metallic == 0.0
            })
            .expect("conscript face material");
        let fm = materials.get(&face.1).unwrap();
        assert!(fm.base_color_texture.is_some() && fm.normal_map_texture.is_some());
        assert!(fm.metallic_roughness_texture.is_none() && fm.occlusion_texture.is_some());
        assert!((0.55..0.8).contains(&fm.perceptual_roughness));
        let fmesh = meshes.get(&face.0).unwrap();
        assert!(fmesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_some());
        assert!(fmesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some());
        let skins = &lib.skin_palettes[&K::SovietInfantry];
        let idx = parts.iter().position(|p| p.0 == face.0).unwrap();
        let skin = skins[idx].as_ref().expect("face skinned");
        assert!(
            skin.palette_to_skel.iter().skip(1).all(Option::is_some),
            "face palette resolves"
        );
        assert!(parts.len() >= 3, "body + face + hands");
    }
}

#[cfg(test)]
mod m15_roster_art_tests {
    use super::*;
    use poz2_sim::{Faction, RETAIL_ROSTER};

    fn code(f: Faction) -> &'static str {
        match f {
            Faction::Soviet => "soviet",
            Faction::Wehrmacht => "german",
            Faction::UsForces => "aef",
            Faction::Okw => "west_german",
            Faction::British => "british",
        }
    }

    fn retail_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    #[test]
    fn retail_roster_units_resolve_to_their_own_meshes() {
        use UnitArtKind as K;
        let want = [
            ("ostwind_squad_mp", K::GermanOstwind),
            ("brummbar_squad_mp", K::GermanBrummbar),
            ("mg42_heavy_machine_gun_squad_mp", K::GermanHmgCrew),
            ("mortar_team_81mm_mp", K::GermanMortarCrew),
            ("pak40_75mm_at_gun_squad_mp", K::GermanAtCrew),
            ("panzer_iv_squad_mp", K::GermanTank),
            ("stug_iii_squad_mp", K::GermanStug),
            ("kubelwagen_squad_mp", K::OkwKubelwagen),
            ("panzer_ii_luchs_squad_mp", K::OkwLuchs),
            ("armored_car_sdkfz_234_squad_mp", K::OkwPuma),
            (
                "sdkfz_251_wurfrahmen_40_halftrack_squad_mp",
                K::OkwWalkingStuka,
            ),
            ("jagdpanzer_tank_destroyer_squad_mp", K::OkwJagdpanzer),
            ("sdkfz_251_17_flak_halftrack_squad_mp", K::OkwFlakHalftrack),
            ("sdkfz_251_20_ir_searchlight_halftrack_squad_mp", K::OkwIrHalftrack),
            ("obersoldaten_squad_mp", K::OkwOber),
            ("assault_pioneer_squad_mp", K::OkwSturmpioneer),
            ("volksgrenadier_squad_mp", K::OkwInfantry),
            ("dodge_wc51_ambulance_squad_mp", K::UsfWc54Ambulance),
            ("m20_utility_car_squad_mp", K::UsfM20),
            ("m5a1_stuart_squad_mp", K::UsfStuart),
            ("m15a1_aa_halftrack_squad_mp", K::UsfM15a1),
            ("m8a1_hmc_squad_mp", K::UsfM8a1),
            ("m36_tank_destroyer_squad_mp", K::UsfM36),
            ("m4a3_sherman_squad_mp", K::UsfTank),
            ("lieutenant_squad_mp", K::UsfLieutenant),
            ("captain_squad_mp", K::UsfCaptain),
            ("major_squad_mp", K::UsfMajor),
            ("m2hb_50cal_hmg_squad_mp", K::UsfMgCrew),
            ("m1_81mm_mortar_squad_mp", K::UsfMortarCrew),
            ("riflemen_squad_mp", K::UsfInfantry),
            ("rear_echelon_squad_mp", K::UsfRearEchelon),
        ];
        for (sbps, kind) in want {
            let unit = poz2_sim::roster_unit(sbps).unwrap_or_else(|| panic!("{sbps} in roster"));
            let fac = code(unit.faction);
            // main.rs resolves by display name; both paths must agree.
            assert_eq!(
                UnitArtKind::for_faction_squad(fac, unit.role, unit.name),
                kind,
                "{sbps} by name {:?}",
                unit.name
            );
            assert_eq!(
                UnitArtKind::for_retail_squad(fac, unit.role, sbps, unit.name),
                kind,
                "{sbps} by sbps"
            );
        }
        assert_eq!(
            UnitArtKind::for_faction_crew_weapon("aef", SquadRole::Mortar, false),
            Some(K::UsfMortar81)
        );
        assert_eq!(
            UnitArtKind::for_faction_crew_weapon("west_german", SquadRole::Mortar, false),
            Some(K::OkwLeIg18)
        );
        assert_eq!(
            UnitArtKind::crew_weapon_for_retail_squad(
                "aef",
                SquadRole::Mortar,
                "m1_75mm_pack_howitzer_squad_mp",
                false
            ),
            Some(K::UsfPackHowitzer)
        );
        // Every retail roster squad resolves without panicking and every vehicle role
        // gets a vehicle-class mesh, never an infantry body.
        for unit in RETAIL_ROSTER {
            let kind =
                UnitArtKind::for_retail_squad(code(unit.faction), unit.role, unit.sbps, unit.name);
            let vehicle_role = matches!(
                unit.role,
                SquadRole::LightTank
                    | SquadRole::ScoutVehicle
                    | SquadRole::Halftrack
                    | SquadRole::AssaultGun
                    | SquadRole::TankDestroyer
                    | SquadRole::RocketArtillery
            );
            if vehicle_role {
                assert!(!kind.is_infantry(), "{} drew infantry {kind:?}", unit.sbps);
            }
        }
    }

    #[test]
    fn usf_and_okw_tech_buildings_use_their_retail_structures() {
        use BuildingKind as B;
        use UnitArtKind as K;
        assert_eq!(K::for_faction_building("aef", B::Hq), K::UsfBuilding1);
        assert_eq!(K::for_faction_building("aef", B::Barracks), K::UsfBuilding3);
        assert_eq!(
            K::for_faction_building("aef", B::SupportDepot),
            K::UsfBuilding2
        );
        assert_eq!(
            K::for_faction_building("aef", B::MotorPool),
            K::UsfTankDepot
        );
        assert_eq!(
            K::for_faction_building("west_german", B::Barracks),
            K::OkwBuilding1
        );
        assert_eq!(
            K::for_faction_building("west_german", B::SupportDepot),
            K::OkwTankDepot
        );
        assert_eq!(
            K::for_faction_building("west_german", B::MotorPool),
            K::OkwBuilding2
        );
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let art = PreloadedUnitArt::load(&vfs);
        for kind in [
            K::UsfBuilding1,
            K::UsfBuilding2,
            K::UsfBuilding3,
            K::UsfTankDepot,
            K::OkwHq,
            K::OkwBuilding1,
            K::OkwBuilding2,
            K::OkwTankDepot,
        ] {
            let m = art
                .models
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} loads"));
            assert!(!m.submeshes.is_empty(), "{kind:?} submeshes");
        }
    }

    /// Base defenses beside each HQ use the retail starting-position blueprints:
    /// USF `aef_mg_nest_aef_base` -> `aef_mg_nest`, Axis
    /// `axis_bunker_starting_position_mp` -> `base_defense`, British
    /// `british_bunker_starting_position_mp` -> `pit_mg`. None of them reuse an HQ mesh.
    #[test]
    fn base_defenses_use_retail_starting_position_emplacements() {
        use UnitArtKind as K;
        use poz2_sim::BuildingKind as B;
        assert_eq!(K::for_faction_building("aef", B::Hq), K::UsfBuilding1);
        assert_eq!(K::for_faction_building("aef", B::BaseBunker), K::UsfMgNest);
        assert_eq!(K::for_faction_building("west_german", B::Hq), K::OkwHq);
        assert_eq!(
            K::for_faction_building("west_german", B::BaseBunker),
            K::GermanBunker
        );
        assert_eq!(
            K::for_faction_building("german", B::BaseBunker),
            K::GermanBunker
        );
        assert_eq!(
            K::for_faction_building("british", B::BaseBunker),
            K::BritishMgPit
        );
        for code in ["soviet", "german", "aef", "west_german", "british"] {
            assert_ne!(
                K::for_faction_building(code, B::BaseBunker),
                K::for_faction_building(code, B::Hq),
                "{code}: base bunker must not reuse the HQ mesh"
            );
        }
        assert!(K::UsfMgNest.anchors_to_ground() && K::BritishMgPit.anchors_to_ground());

        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        // The blueprints name these animators in the live AttribArchive.
        for (rgd, animator) in [
            (
                "attrib/ebps/races/aef/buildings/base_building/rifle_command_mp.rgd",
                "aef_base_building_1",
            ),
            (
                "attrib/ebps/races/aef/buildings/defensive_structures/aef_mg_nest_aef_base.rgd",
                "aef_mg_nest",
            ),
            (
                "attrib/ebps/races/aef/buildings/defensive_structures/fighting_position/fighting_position_mp.rgd",
                "aef_fighting_position",
            ),
            (
                "attrib/ebps/races/german/buildings/defensive_structure/bunker/bunker_mp.rgd",
                "base_defense",
            ),
            (
                "attrib/ebps/races/german/buildings/defensive_structure/bunker/axis_bunker_starting_position_mp.rgd",
                "base_defense",
            ),
            (
                "attrib/ebps/races/west_german/buildings/base_building/hq/west_german_hq_mp.rgd",
                "west_german_command_post",
            ),
            (
                "attrib/ebps/races/british/buildings/defensive_structures/british_bunker_starting_position_mp.rgd",
                "pit_mg",
            ),
        ] {
            let bytes = vfs.read(rgd).unwrap_or_else(|e| panic!("{rgd}: {e}"));
            let file = poz2_rgd::RgdFile::parse(&bytes).unwrap_or_else(|e| panic!("{rgd}: {e}"));
            let anim = file
                .root
                .get_path(&["entity_blueprint_ext", "animator"])
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| panic!("{rgd} has no animator"))
                .replace('\\', "/")
                .to_ascii_lowercase();
            assert!(
                anim.ends_with(&format!("/{animator}/{animator}")),
                "{rgd} animates {anim}, expected {animator}"
            );
        }
        let art = PreloadedUnitArt::load(&vfs);
        for kind in [
            K::UsfMgNest,
            K::BritishMgPit,
            K::GermanBunker,
            K::FightingPosition,
        ] {
            let m = art
                .models
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} loads"));
            assert!(!m.submeshes.is_empty(), "{kind:?} submeshes");
        }
    }

    /// Every new roster mesh loads from the live archive: LOD0 submeshes, resolved
    #[test]
    fn attendants_map_to_their_faction_medic_or_engineer() {
        use UnitArtKind as K;
        for (f, want) in [
            (Faction::Soviet, K::SovietMedic),
            (Faction::Wehrmacht, K::GermanMedic),
            (Faction::Okw, K::GermanMedic),
            (Faction::UsForces, K::UsfMedic),
            (Faction::British, K::BritishMedic),
        ] {
            let got = K::for_attendant(f, AttendantKind::Medic);
            assert_eq!(got, want, "{f:?} medic");
            assert!(got.is_infantry() && got.is_medic(), "{got:?}");
            assert_eq!(got.rifle_for_infantry(), None, "{got:?} must be unarmed");
        }
        assert_eq!(
            K::for_attendant(Faction::Okw, AttendantKind::RepairPioneer),
            K::OkwSturmpioneer
        );
        assert!(!K::OkwSturmpioneer.is_medic());
    }

    /// The four retail medic bodies load LOD0-only from the live archive with a basehead
    /// face and hands bound to their own skeleton, no rifle, and normal-mapped PBR.
    #[test]
    fn attendant_medics_load_retail_bodies_with_faces_hands_and_pbr() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut art = PreloadedUnitArt::load(&vfs);
        for kind in ATTENDANT_MEDIC_KINDS {
            let path = attendant_retail_rgm(kind).unwrap();
            assert!(vfs.read(path).is_ok(), "{path} missing from the VFS");
            let model = art
                .models
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} {path} did not load"));
            assert!(!model.bones.is_empty(), "{kind:?} has no skeleton");
            assert!(
                !model
                    .submeshes
                    .iter()
                    .any(|s| has_ascii_ignore_case(&s.material_name, "_lod")),
                "{kind:?} carries LOD submeshes"
            );
            let bound = |s: &RgmSubmesh| {
                s.bone_palette.iter().all(|pb| {
                    pb.name.eq_ignore_ascii_case("identity")
                        || model
                            .bones
                            .iter()
                            .any(|b| b.name.eq_ignore_ascii_case(&pb.name))
                })
            };
            let face = model
                .submeshes
                .iter()
                .find(|s| is_skin_material(&s.material_name))
                .unwrap_or_else(|| panic!("{kind:?} has no face"));
            assert!(bound(face), "{kind:?} face bones missing from skeleton");
            let hands: Vec<_> = model
                .submeshes
                .iter()
                .filter(|s| has_ascii_ignore_case(&s.material_name, "hand"))
                .collect();
            assert!(!hands.is_empty(), "{kind:?} has no hands");
            assert!(hands.iter().all(|h| bound(h)), "{kind:?} hand bones");
            assert_eq!(kind.rifle_for_infantry(), None, "{kind:?} rifle");
        }

        art.models.retain(|k, _| ATTENDANT_MEDIC_KINDS.contains(k));
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        let lib =
            UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
        for kind in ATTENDANT_MEDIC_KINDS {
            let parts = lib
                .parts
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} not uploaded"));
            assert!(lib.skeletons.contains_key(&kind), "{kind:?} skeleton");
            let skins = &lib.skin_palettes[&kind];
            assert_eq!(skins.len(), parts.len(), "{kind:?} skin palettes");
            assert!(skins.iter().any(Option::is_some), "{kind:?} unskinned");
            let (mut mapped, mut total) = (0usize, 0usize);
            for (mesh_h, mat_h) in parts {
                let tris = meshes
                    .get(mesh_h)
                    .unwrap()
                    .indices()
                    .map_or(0, |i| i.len() / 3);
                total += tris;
                let mat = materials.get(mat_h).unwrap();
                if mat.normal_map_texture.is_some() && mat.base_color_texture.is_some() {
                    mapped += tris;
                }
            }
            assert!(total > 1000, "{kind:?} uploaded only {total} triangles");
            assert!(
                mapped * 10 >= total * 8,
                "{kind:?}: only {mapped}/{total} triangles carry diffuse + normal maps"
            );
        }
    }

    /// BUG-176: both Commissar squads draw the retail Commissar (`cossack_officer.rgm`, the
    /// model `commissar_mp` and `commissar_officer_mp` animate), not the Penal body.
    #[test]
    fn commissar_squads_draw_the_retail_commissar_not_a_penal() {
        use UnitArtKind as K;
        // Both arrive as doctrine call-ins (`doctrine_table.rs`), with the role the sim gives
        // their sbps path and their call-in display name.
        for (path, name) in [
            ("attrib/sbps/races/soviet/soldiers/soviet_officer_squad/commissar_squad_mp.rgd", "Commissar Squad"),
            (
                "attrib/sbps/races/soviet/soldiers/soviet_officer_squad/commissar_commander_squad_mp.rgd",
                "Commissar Command Squad",
            ),
        ] {
            let sbps = path.rsplit('/').next().unwrap().trim_end_matches(".rgd");
            let role = poz2_sim::doctrine::role_for_sbps(path);
            for role in [role, SquadRole::LineInfantry, SquadRole::EliteInfantry] {
                let kind = UnitArtKind::for_retail_squad("soviet", role, sbps, name);
                assert_eq!(kind, K::SovietCommissar, "{sbps} as {role:?}");
                assert_eq!(UnitArtKind::for_faction_squad("soviet", role, name), K::SovietCommissar);
            }
            assert_ne!(retail_rgm_of(K::SovietCommissar), retail_rgm_of(K::SovietPenal), "{sbps}");
        }
        assert_eq!(
            roster_retail_rgm(K::SovietCommissar),
            Some("data/art/armies/soviet/soldiers/cossack_officer/cossack_officer.rgm")
        );
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        // The ebps animator the retail Commissar uses, read live from the archive.
        let ebps = vfs
            .read("attrib/ebps/races/soviet/soldiers/commissar/commissar_mp.rgd")
            .expect("commissar_mp ebps");
        assert!(!ebps.is_empty());
        let art = PreloadedUnitArt::load(&vfs);
        let model = art
            .models
            .get(&K::SovietCommissar)
            .expect("cossack_officer.rgm loads from the live archive");
        assert!(!model.submeshes.is_empty());
        assert!(model.submeshes.iter().any(|s| is_skin_material(&s.material_name)), "face");
        let penal = art.models.get(&K::SovietPenal);
        if let Some(penal) = penal {
            let names = |m: &RgmModel| {
                m.submeshes.iter().map(|s| s.material_name.clone()).collect::<Vec<_>>()
            };
            assert_ne!(names(model), names(penal), "Commissar must not reuse the Penal mesh");
        }
    }

    /// diffuse + normal textures, retail faces and hands on the infantry, and full
    /// normal-mapped PBR once uploaded.
    #[test]
    fn every_roster_mesh_loads_with_faces_and_pbr() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut art = PreloadedUnitArt::load(&vfs);
        for kind in ROSTER_RETAIL_KINDS {
            let path = roster_retail_rgm(kind).unwrap();
            let model = art
                .models
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} {path} did not load"));
            assert!(!model.submeshes.is_empty(), "{kind:?} submeshes");
            // LOD0 only: no stacked lower-detail copies of the same material.
            assert!(
                !model
                    .submeshes
                    .iter()
                    .any(|s| has_ascii_ignore_case(&s.material_name, "_lod")),
                "{kind:?} carries LOD submeshes"
            );
            let resolved = model
                .materials
                .values()
                .filter_map(|m| m.diffuse_tex.as_deref())
                .filter_map(|t| BlueprintArtIndex::resolve_rgt_path(&vfs, t))
                .filter(|p| art.textures.contains_key(p))
                .count();
            assert!(resolved > 0, "{kind:?} has no cached diffuse");
            if kind.is_infantry() {
                assert!(
                    model
                        .submeshes
                        .iter()
                        .any(|s| is_skin_material(&s.material_name)),
                    "{kind:?} has no face"
                );
                assert!(
                    model
                        .submeshes
                        .iter()
                        .any(|s| has_ascii_ignore_case(&s.material_name, "hand")),
                    "{kind:?} has no hands"
                );
                assert!(kind.rifle_for_infantry().is_some(), "{kind:?} rifle");
            }
        }

        let keep: Vec<UnitArtKind> = ROSTER_RETAIL_KINDS
            .into_iter()
            .filter(|k| !k.is_infantry())
            .collect();
        art.models.retain(|k, _| keep.contains(k));
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        let lib =
            UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
        for kind in keep {
            let parts = lib
                .parts
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} not uploaded"));
            let (mut mapped, mut total) = (0usize, 0usize);
            for (mesh_h, mat_h) in parts {
                let tris = meshes
                    .get(mesh_h)
                    .unwrap()
                    .indices()
                    .map_or(0, |i| i.len() / 3);
                total += tris;
                let mat = materials.get(mat_h).unwrap();
                if mat.normal_map_texture.is_some() && mat.base_color_texture.is_some() {
                    mapped += tris;
                }
            }
            assert!(total > 0, "{kind:?} uploaded no triangles");
            assert!(
                mapped * 10 >= total * 8,
                "{kind:?}: only {mapped}/{total} triangles carry diffuse + normal maps"
            );
        }
    }
}

#[cfg(test)]
mod m18_art_tests {
    use super::*;

    fn retail_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    #[test]
    fn dismounted_us_crews_and_medics_wear_their_own_retail_bodies() {
        use UnitArtKind as K;
        assert_eq!(
            K::for_retail_squad("aef", SquadRole::LineInfantry, "vehicle_crew_squad_mp", ""),
            K::UsfVehicleCrew
        );
        assert_eq!(
            K::for_retail_squad(
                "aef",
                SquadRole::LineInfantry,
                "vehicle_crew_bazooka_squad_mp",
                ""
            ),
            K::UsfVehicleCrew
        );
        assert_eq!(
            K::for_retail_squad("aef", SquadRole::Pioneer, "usf_medic_squad_mp", ""),
            K::UsfMedic
        );
        assert!(K::UsfVehicleCrew.is_infantry());
        assert_eq!(K::UsfVehicleCrew.rifle_for_infantry(), Some(K::UsfCarbine));
        assert!(K::OkwBaseFlak.anchors_to_ground() && K::UsfRadioBeacon.anchors_to_ground());
        assert!(!K::UsfC47Plane.anchors_to_ground() && !K::UsfParachute.anchors_to_ground());
        for kind in M18_RETAIL_KINDS {
            assert!(m18_retail_rgm(kind).is_some(), "{kind:?} has a retail path");
        }
    }

    /// The paradrop plane, chute, OKW base flak, Pathfinder beacon and US vehicle crew load
    /// from the live archive (LOD0) and upload with their PBR maps.
    #[test]
    fn okw_base_flak_radio_beacon_c47_and_crew_load_from_the_live_archive() {
        use UnitArtKind as K;
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        // The blueprints name these animators in the live AttribArchive.
        for (rgd, animator) in [
            (
                "attrib/ebps/races/west_german/buildings/defensive_structures/flak_emplacement_base.rgd",
                "flak_gun_emplacement",
            ),
            (
                "attrib/ebps/races/aef/buildings/defensive_structures/airborne_beacon_mp.rgd",
                "usf_pathfinder_beacon",
            ),
            (
                "attrib/ebps/races/aef/soldiers/vehicle_crew_troop/vehicle_crew_troop_mp.rgd",
                "vehicle_crew",
            ),
        ] {
            let bytes = vfs.read(rgd).unwrap_or_else(|e| panic!("{rgd}: {e}"));
            let file = poz2_rgd::RgdFile::parse(&bytes).unwrap_or_else(|e| panic!("{rgd}: {e}"));
            let anim = file
                .root
                .get_path(&["entity_blueprint_ext", "animator"])
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| panic!("{rgd} has no animator"))
                .replace('\\', "/")
                .to_ascii_lowercase();
            assert!(
                anim.ends_with(&format!("/{animator}/{animator}")),
                "{rgd} animates {anim}, expected {animator}"
            );
        }

        let mut art = PreloadedUnitArt::load(&vfs);
        art.models.retain(|k, _| M18_RETAIL_KINDS.contains(k));
        for kind in M18_RETAIL_KINDS {
            let m = art
                .models
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} loads from {:?}", m18_retail_rgm(kind)));
            assert!(!m.submeshes.is_empty(), "{kind:?} submeshes");
            let names: Vec<String> = m.submeshes.iter().map(|s| s.name.clone()).collect();
            assert!(
                !names
                    .iter()
                    .any(|n| n.to_ascii_lowercase().contains("lod1")),
                "{kind:?} keeps LOD0 only: {names:?}"
            );
        }
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        let lib =
            UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
        for kind in M18_RETAIL_KINDS {
            let (mn, mx) = lib.bounds[&kind];
            eprintln!("{kind:?}: bounds {mn:?} .. {mx:?}");
            let parts = lib
                .parts
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} not uploaded"));
            let (mut mapped, mut total) = (0usize, 0usize);
            for (mesh_h, mat_h) in parts {
                let tris = meshes
                    .get(mesh_h)
                    .unwrap()
                    .indices()
                    .map_or(0, |i| i.len() / 3);
                total += tris;
                let mat = materials.get(mat_h).unwrap();
                if mat.base_color_texture.is_some() && mat.normal_map_texture.is_some() {
                    mapped += tris;
                }
            }
            assert!(total > 0, "{kind:?} has triangles");
            assert!(
                mapped * 10 >= total * 7,
                "{kind:?}: only {mapped}/{total} triangles carry diffuse + normal maps"
            );
        }
        // The emplacement and beacon are planted on the ground plane.
        for kind in [K::OkwBaseFlak, K::UsfRadioBeacon] {
            let (mn, mx) = lib.bounds[&kind];
            assert!(mx.y - mn.y > 0.3, "{kind:?} has height");
        }
        // The C-47 is full size (95 ft span across X) with its nose along +Z.
        let (mn, mx) = lib.bounds[&K::UsfC47Plane];
        assert!(mx.x - mn.x > 25.0, "C-47 span {:?}", mx - mn);
        assert!(
            mx.z - mn.z > 15.0 && mx.z < -mn.z,
            "C-47 nose +Z, tail -Z: {mn:?}..{mx:?}"
        );
        // The OKW emplacement carries its 2 cm gun, whose muzzle stands out over the sandbags
        // (they end at 2.87 m). M85: it stood 37 cm too far back, off its mount.
        let (_, flak) = lib.bounds[&K::OkwBaseFlak];
        assert!((flak.z - 3.19).abs() < 0.02, "the flak's muzzle is {} m out", flak.z);
        // The beacon's camouflage net is alpha-cut foliage.
        let cutout = lib.parts[&K::UsfRadioBeacon]
            .iter()
            .any(|(_, m)| matches!(materials.get(m).unwrap().alpha_mode, AlphaMode::Mask(_)));
        assert!(cutout, "radio beacon camo net uses an alpha cutout");
        // The vehicle crew is a skinned soldier with a skeleton for the run cycle.
        assert!(lib.skeletons.contains_key(&K::UsfVehicleCrew));
        assert!(lib.skin_palettes.contains_key(&K::UsfVehicleCrew));
    }
}

#[cfg(test)]
mod m20_kubel_crew_tests {
    use super::*;

    fn retail_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    fn bounds_of(subs: &[RgmSubmesh]) -> (Vec3, Vec3) {
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for s in subs {
            for p in &s.positions {
                let v = Vec3::from_array(*p);
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        (lo, hi)
    }

    #[test]
    fn blended_skin_matrix_normalizes_weights_and_falls_back_to_first_joint() {
        let skin = [
            Mat4::from_translation(Vec3::X),
            Mat4::from_translation(Vec3::Y * 3.0),
        ];
        let half = blended_skin_matrix(&skin, [0, 1, 0, 0], Some(&[1.0, 1.0, 0.0, 0.0]));
        let p = half.transform_point3(Vec3::ZERO);
        assert!((p - Vec3::new(0.5, 1.5, 0.0)).length() < 1e-5, "{p:?}");
        let none = blended_skin_matrix(&skin, [1, 0, 0, 0], Some(&[0.0; 4]));
        assert_eq!(none.transform_point3(Vec3::ZERO), Vec3::Y * 3.0);
        assert_eq!(
            blended_skin_matrix(&skin, [7, 0, 0, 0], None),
            Mat4::IDENTITY,
            "an out-of-range joint stays put"
        );
    }

    #[test]
    fn posed_rig_world_mats_compose_rest_pose_without_a_clip() {
        let bones = vec![
            RgmBone {
                name: "root".into(),
                parent: -1,
                local_pos: [1.0, 0.0, 0.0],
                local_rot: [0.0, 0.0, 0.0, 1.0],
            },
            RgmBone {
                name: "child".into(),
                parent: 0,
                local_pos: [0.0, 2.0, 0.0],
                local_rot: [0.0, 0.0, 0.0, 1.0],
            },
        ];
        let w = posed_rig_world_mats(&bones, None);
        assert_eq!(w[1].w_axis.truncate(), Vec3::new(1.0, 2.0, 0.0));
    }

    /// JD: "MG and crew are invisible on kubel". The live archive's Kübelwagen now carries
    /// its retail seated driver (left seat, hands at the wheel), a standing pintle gunner
    /// and the pintle MG34 on the centre mount.
    #[test]
    fn kubelwagen_loads_with_visible_driver_gunner_and_mg34_from_the_live_archive() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let path = roster_retail_rgm(UnitArtKind::OkwKubelwagen).expect("kubel path");
        let mut car = RgmModel::parse(&vfs.read(path).expect("kubelwagen.rgm")).expect("parse");
        let (car_lo, car_hi) = bounds_of(&car.submeshes);
        let hull = car.submeshes.len();
        let basehead = vfs.read(BASEHEAD_RGM).ok();
        let bake = attach_kubelwagen_crew_and_mg34(&vfs, &mut car, basehead.as_deref());
        assert!(bake.driver_parts >= 2, "driver body + hands/face: {bake:?}");
        assert!(bake.gunner_parts >= 2, "gunner body + hands/face: {bake:?}");
        assert_eq!(bake.mg34_parts, 1, "{bake:?}");
        let added = &car.submeshes[hull..];
        assert_eq!(
            added.len(),
            bake.driver_parts + bake.gunner_parts + bake.mg34_parts
        );
        for s in added {
            assert!(
                s.joint_indices.is_empty() && s.bone_palette.is_empty(),
                "{} stays static",
                s.name
            );
            assert_eq!(s.part_kind, MeshPartKind::Body);
            assert!(
                car.materials
                    .contains_key(&s.material_name.to_ascii_lowercase())
                    || car.materials.contains_key(&s.material_name),
                "{} has its material",
                s.material_name
            );
            assert!(s.positions.iter().all(|p| p.iter().all(|c| c.is_finite())));
        }
        let driver = &added[..bake.driver_parts];
        let mg = &added[bake.driver_parts..bake.driver_parts + 1];
        let gunner = &added[bake.driver_parts + 1..];
        let (d_lo, d_hi) = bounds_of(driver);
        let (m_lo, m_hi) = bounds_of(mg);
        let (g_lo, g_hi) = bounds_of(gunner);
        // Driver: left-hand seat, inside the hull, seated (head below the windscreen top).
        // Engine model space is right-handed with the front on +Z, so the driver's left
        // is +X (retail's left-handed relic space had it on -X).
        let d_mid = (d_lo + d_hi) * 0.5;
        assert!(d_mid.x > 0.1, "driver sits on the left: {d_lo:?}..{d_hi:?}");
        assert!(
            d_hi.y < car_hi.y,
            "seated driver below the windscreen top: {d_hi:?} vs {car_hi:?}"
        );
        assert!(
            d_lo.y > car_lo.y - 0.05 && d_hi.y - d_lo.y > 1.0,
            "{d_lo:?}..{d_hi:?}"
        );
        // MG34 on the centre pintle, about 1.9 m up, barrel along the car.
        assert!(
            (m_lo.y..m_hi.y).contains(&1.93),
            "MG at pintle height: {m_lo:?}..{m_hi:?}"
        );
        assert!(
            m_hi.z - m_lo.z > 1.0 && (m_hi.x - m_lo.x) < 0.5,
            "{m_lo:?}..{m_hi:?}"
        );
        // Gunner: stands behind the MG, head above it.
        assert!(g_hi.y > m_hi.y, "gunner's head clears the MG: {g_hi:?}");
        assert!(g_hi.z < m_hi.z && g_lo.z < m_lo.z, "gunner behind the gun");
        assert!(g_lo.y > car_lo.y, "{g_lo:?}");
    }
}

#[cfg(test)]
mod m22_art_tests {
    use super::*;

    fn retail_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    /// `entity_blueprint_ext/animator`, normalised to `armies/.../<stem>/<stem>`.
    fn animator(vfs: &Vfs, rgd: &str) -> String {
        let bytes = vfs.read(rgd).unwrap_or_else(|e| panic!("{rgd}: {e}"));
        let file = poz2_rgd::RgdFile::parse(&bytes).unwrap_or_else(|e| panic!("{rgd}: {e}"));
        file.root
            .get_path(&["entity_blueprint_ext", "animator"])
            .and_then(|v| v.as_str())
            .unwrap_or_else(|| panic!("{rgd} has no animator"))
            .replace('\\', "/")
            .to_ascii_lowercase()
    }

    fn triangles(model: &RgmModel) -> usize {
        model.submeshes.iter().map(|s| s.indices.len() / 3).sum()
    }

    #[test]
    fn jaeger_command_squad_routes_to_its_own_body_never_the_panzergrenadier() {
        use UnitArtKind as K;
        for role in [
            SquadRole::EliteInfantry,
            SquadRole::LineInfantry,
            SquadRole::Pioneer,
        ] {
            assert_eq!(
                K::for_faction_squad("german", role, "Jaeger Command Squad"),
                K::GermanJaegerCommand,
                "{role:?}"
            );
            assert_eq!(
                K::for_retail_squad("german", role, "jaeger_officer_squad_mp", "Squad"),
                K::GermanJaegerCommand,
                "{role:?} by sbps"
            );
        }
        assert_eq!(
            K::for_faction_squad("german", SquadRole::EliteInfantry, "Jäger Command Squad"),
            K::GermanJaegerCommand
        );
        // The neighbours keep their own bodies.
        assert_eq!(
            K::for_faction_squad("german", SquadRole::EliteInfantry, "Panzergrenadier Squad"),
            K::GermanPanzergrenadier
        );
        assert_eq!(
            K::for_faction_squad(
                "german",
                SquadRole::LineInfantry,
                "Grenadier Squad (Jaeger G43)"
            ),
            K::GermanInfantry
        );
        assert_ne!(
            K::for_retail_squad(
                "west_german",
                SquadRole::LineInfantry,
                "jaeger_light_infantry_recon_squad_mp",
                "Jaeger Light Infantry"
            ),
            K::GermanJaegerCommand
        );
        let jaeger = K::GermanJaegerCommand;
        assert!(jaeger.is_infantry() && !jaeger.is_rifle() && !jaeger.anchors_to_ground());
        assert_eq!(jaeger.rifle_for_infantry(), Some(K::GermanSniperRifle));
        assert_ne!(
            jaeger.rifle_for_infantry(),
            K::GermanPanzergrenadier.rifle_for_infantry(),
            "no Panzergrenadier StG 44"
        );
        assert_ne!(
            m22_retail_rgm(jaeger),
            Some("data/art/armies/german/soldiers/panzer_grenadier/panzer_grenadier.rgm")
        );
        assert!(matches!(
            BASEHEAD_RACE[basehead_variant(jaeger) - 1],
            "german" | "common"
        ));
    }

    #[test]
    fn m22_structures_and_mines_have_retail_paths_and_sit_on_the_ground() {
        for kind in M22_RETAIL_KINDS {
            let path = m22_retail_rgm(kind).unwrap_or_else(|| panic!("{kind:?} path"));
            assert!(path.starts_with("data/art/armies/") && path.ends_with(".rgm"));
            if kind != UnitArtKind::GermanJaegerCommand {
                assert!(
                    kind.anchors_to_ground(),
                    "{kind:?} is planted on the terrain"
                );
                assert!(!kind.is_infantry() && !kind.is_rifle());
            }
        }
        // `for_field_defense` keeps today's meshes until Wave 2 adds its kinds.
        assert_eq!(
            UnitArtKind::for_field_defense("german", FieldDefenseKind::LandMine),
            UnitArtKind::LandMine
        );
    }

    /// The Jaeger Command Squad body is the retail `jeagar` animator's `sniper` mesh under
    /// the `jeagar_summer` skin, with a basehead face, a G43 and full PBR maps, and it is
    /// a different mesh from the Panzergrenadier's.
    #[test]
    fn jaeger_command_squad_loads_its_distinct_retail_body_from_the_live_archive() {
        use UnitArtKind as K;
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let ebps = "attrib/ebps/races/german/soldiers/officer/jaeger_officer_mp.rgd";
        assert_eq!(animator(&vfs, ebps), "armies/german/soldiers/sniper/jeagar");
        let file = poz2_rgd::RgdFile::parse(&vfs.read(ebps).unwrap()).unwrap();
        assert_eq!(
            file.root
                .get_path(&["ui_ext", "skin_summer"])
                .and_then(|v| v.as_str()),
            Some(JAEGER_SKIN_PACK)
        );
        let abp = String::from_utf8_lossy(
            &vfs.read("data/art/armies/german/soldiers/sniper/jeagar.abp")
                .unwrap(),
        )
        .to_ascii_lowercase();
        assert!(abp.contains("\"sniper\"") && abp.contains("rifle_g43_sniper"));

        let mut art = PreloadedUnitArt::load(&vfs);
        let keep = [
            K::GermanJaegerCommand,
            K::GermanPanzergrenadier,
            K::GermanSniperRifle,
        ];
        art.models.retain(|k, _| keep.contains(k));
        let jaeger = &art.models[&K::GermanJaegerCommand];
        let pgren = &art.models[&K::GermanPanzergrenadier];
        assert_ne!(triangles(jaeger), triangles(pgren), "distinct retail mesh");
        let jaeger_mats: Vec<&str> = jaeger.materials.keys().map(String::as_str).collect();
        assert!(jaeger_mats.contains(&"sniper"), "{jaeger_mats:?}");
        assert!(!jaeger_mats.contains(&"panzer_grenadier"));
        let body = &jaeger.materials["sniper"];
        let dif = body.diffuse_tex.as_deref().unwrap().replace('\\', "/");
        assert!(
            dif.ends_with("sniper/skins/jeagar_summer/sniper_dif"),
            "{dif}"
        );
        assert!(
            art.textures
                .keys()
                .any(|k| k.contains("skins/jeagar_summer/sniper_dif"))
        );
        // Basehead face and hands on the retail headless body.
        assert!(
            jaeger
                .submeshes
                .iter()
                .any(|s| is_skin_material(&s.material_name)),
            "basehead face attached"
        );

        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        let lib =
            UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
        assert!(
            lib.skeletons.contains_key(&K::GermanJaegerCommand),
            "animated skeleton"
        );
        assert!(
            lib.skin_palettes.contains_key(&K::GermanJaegerCommand),
            "GPU skinning"
        );
        let (mut mapped, mut total) = (0usize, 0usize);
        for (mesh_h, mat_h) in &lib.parts[&K::GermanJaegerCommand] {
            let tris = meshes
                .get(mesh_h)
                .unwrap()
                .indices()
                .map_or(0, |i| i.len() / 3);
            total += tris;
            let m = materials.get(mat_h).unwrap();
            if m.base_color_texture.is_some() && m.normal_map_texture.is_some() {
                mapped += tris;
            }
        }
        assert!(mapped * 10 >= total * 7, "jaeger PBR {mapped}/{total}");
        assert!(
            lib.rifle_parts.contains_key(&K::GermanSniperRifle),
            "G43 handheld"
        );
    }

    /// The British command posts are clicked where their retail models are
    /// (`crate::BRITISH_*_POST_FOOTPRINT`). Skipped without the retail archive.
    #[test]
    fn m82_british_base_footprints_match_the_retail_models() {
        use UnitArtKind as K;
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let cases = [
            (K::BritishHq, crate::BRITISH_HQ_FOOTPRINT),
            (K::BritishBuilding1, crate::BRITISH_PLATOON_POST_FOOTPRINT),
            (K::BritishBuilding2, crate::BRITISH_COMPANY_POST_FOOTPRINT),
        ];
        let mut art = PreloadedUnitArt::load(&vfs);
        art.models.retain(|k, _| cases.iter().any(|c| c.0 == *k));
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        let lib = UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
        for (kind, (lo, hi)) in cases {
            let (mn, mx) = lib.bounds.get(&kind).copied().unwrap_or_else(|| panic!("{kind:?} has bounds"));
            let (mn, mx) = (Vec2::new(mn.x, mn.z), Vec2::new(mx.x, mx.z));
            assert!(mn.distance(lo) < 0.06 && mx.distance(hi) < 0.06, "{kind:?}: {mn} .. {mx}, laid out as {lo} .. {hi}");
        }
    }

    #[test]
    fn okw_truck_footprints_match_the_retail_models() {
        use UnitArtKind as K;
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let cases = [
            (K::OkwHq, crate::OKW_HQ_FOOTPRINT, 4.6),
            (K::OkwBuilding1, crate::OKW_BATTLEGROUP_FOOTPRINT, 3.4),
            (K::OkwBuilding2, crate::OKW_SCHWERER_FOOTPRINT, 3.4),
            (K::OkwTankDepot, crate::OKW_MECHANIZED_FOOTPRINT, 6.2),
        ];
        let targets = cases.iter().filter_map(|c| retail_rgm_of(c.0).map(|p| (c.0, p)));
        let mut art = PreloadedUnitArt::load_targets(&vfs, targets);
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        let lib = UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
        for (kind, (lo, hi), height) in cases {
            let (mn, mx) = lib.bounds.get(&kind).copied().unwrap_or_else(|| panic!("{kind:?} has bounds"));
            let (a, b) = (Vec2::new(mn.x, mn.z), Vec2::new(mx.x, mx.z));
            assert!(a.distance(lo) < 0.12 && b.distance(hi) < 0.12, "{kind:?}: {a} .. {b}, laid out as {lo} .. {hi}");
            assert!((mx.y - height).abs() < 0.3, "{kind:?} is {} m high", mx.y);
        }
    }

    /// Fuel and munitions caches, Teller and S-mine fields, the minefield sign, the USF
    /// and British weapon racks and the British 25-pounder: each retail blueprint names
    /// the animator loaded here, and each mesh uploads with geometry and PBR maps.
    #[test]
    fn m22_caches_mines_racks_and_25_pounder_load_from_the_live_archive() {
        use UnitArtKind as K;
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let r = "attrib/ebps/races/";
        for (rgd, kind) in [
            (
                "soviet/buildings/observation_post/observation_post_fuel_mp.rgd",
                K::FuelCache,
            ),
            (
                "german/buildings/observation_post/fuel_post_german_mp.rgd",
                K::FuelCache,
            ),
            (
                "aef/buildings/observation_post/observation_post_fuel_aef_mp.rgd",
                K::FuelCache,
            ),
            (
                "british/buildings/observation_post/observation_post_fuel_british_mp.rgd",
                K::FuelCache,
            ),
            (
                "soviet/buildings/observation_post/observation_post_munition_mp.rgd",
                K::MunitionsCache,
            ),
            (
                "german/buildings/observation_post/munition_post_german_mp.rgd",
                K::MunitionsCache,
            ),
            (
                "aef/buildings/observation_post/observation_post_munition_aef_mp.rgd",
                K::MunitionsCache,
            ),
            (
                "british/buildings/observation_post/observation_post_munition_british_mp.rgd",
                K::MunitionsCache,
            ),
            (
                "german/buildings/defensive_structure/teller_mine_mp.rgd",
                K::TellerMine,
            ),
            (
                "german/buildings/defensive_structure/mine_field_mp.rgd",
                K::SMineField,
            ),
            (
                "west_german/buildings/defensive_structures/mine_field_westgerman_mp.rgd",
                K::SMineField,
            ),
            (
                "german/buildings/defensive_structure/mine_field_border_mp.rgd",
                K::MineFieldSign,
            ),
            (
                "aef/buildings/defensive_structures/aef_weapon_rack_default_mp.rgd",
                K::UsfWeaponRack,
            ),
            (
                "aef/buildings/weapon_racks/aef_weapon_rack_bazooka_mp.rgd",
                K::UsfWeaponRack,
            ),
            (
                "british/buildings/defensive_structures/brit_weapon_rack_bren_lmg_mp.rgd",
                K::BritishWeaponRackBren,
            ),
            (
                "british/buildings/defensive_structures/brit_weapon_rack_piat_launcher_mp.rgd",
                K::BritishWeaponRackPiat,
            ),
            (
                "british/buildings/emplacements/brit_25_pounder_howitzer_mp.rgd",
                K::British25Pounder,
            ),
        ] {
            let anim = animator(&vfs, &format!("{r}{rgd}"));
            let path = m22_retail_rgm(kind).unwrap();
            assert_eq!(
                format!("data/art/{anim}.rgm"),
                path,
                "{rgd} animates {anim}"
            );
        }

        let structures: Vec<UnitArtKind> = M22_RETAIL_KINDS
            .into_iter()
            .filter(|k| *k != K::GermanJaegerCommand)
            .collect();
        let mut art = PreloadedUnitArt::load(&vfs);
        art.models.retain(|k, _| structures.contains(k));
        for &kind in &structures {
            let m = art
                .models
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} loads from {:?}", m22_retail_rgm(kind)));
            // The sign is a post and a board.
            let least = if kind == K::MineFieldSign { 20 } else { 200 };
            assert!(
                triangles(m) > least,
                "{kind:?} has {} triangles",
                triangles(m)
            );
            // M85: the one "snowskin" among them is no winter shell but what stands on and
            // round the US rack: its guns, roof, sandbags and crates.
            assert!(
                kind == K::UsfWeaponRack
                    || !m.submeshes.iter().any(|s| has_ascii_ignore_case(&s.material_name, "snowskin")),
                "{kind:?} drops the winter snow shell"
            );
        }
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        let lib =
            UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
        for &kind in &structures {
            let (mn, mx) = lib.bounds[&kind];
            eprintln!(
                "{kind:?}: {:?} bounds {mn:?} .. {mx:?}",
                m22_retail_rgm(kind)
            );
            assert!(
                mx.x - mn.x > 0.5 && mx.z - mn.z > 0.08,
                "{kind:?} footprint"
            );
            let parts = &lib.parts[&kind];
            let (mut mapped, mut total) = (0usize, 0usize);
            for (mesh_h, mat_h) in parts {
                let mesh = meshes.get(mesh_h).unwrap();
                assert!(
                    mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_none(),
                    "{kind:?}: static structures carry no skinning attributes"
                );
                let tris = mesh.indices().map_or(0, |i| i.len() / 3);
                total += tris;
                let mat = materials.get(mat_h).unwrap();
                if mat.base_color_texture.is_some() && mat.normal_map_texture.is_some() {
                    mapped += tris;
                }
            }
            assert!(total > 0, "{kind:?} uploads triangles");
            assert!(
                mapped * 10 >= total * 7,
                "{kind:?}: only {mapped}/{total} triangles carry diffuse + normal maps"
            );
        }
        // The sign post stands up; the mine fields lie flat.
        let (mn, mx) = lib.bounds[&K::MineFieldSign];
        assert!(mx.y - mn.y > 1.2, "minefield sign height {:?}", mx - mn);
        for kind in [K::TellerMine, K::SMineField] {
            let (mn, mx) = lib.bounds[&kind];
            assert!(
                mx.y - mn.y < 0.6 && mx.x - mn.x > 2.0,
                "{kind:?} field {:?}",
                mx - mn
            );
        }
        // The 25-pounder's gun traverses on its own part.
        let roles: Vec<MeshPartKind> = lib.part_roles[&K::British25Pounder]
            .iter()
            .map(|r| r.0)
            .collect();
        assert!(roles.len() >= 2, "25-pounder parts {roles:?}");
    }

    /// Caches, Teller mines and S-mine fields draw their own retail pieces for every
    /// faction code; nothing falls back to the TM-35 disc or a crate.
    #[test]
    fn m22_field_defenses_map_to_their_retail_pieces() {
        use UnitArtKind as K;
        for code in ["soviet", "german", "aef", "west_german", "british"] {
            assert_eq!(K::for_field_defense(code, FieldDefenseKind::FuelCache), K::FuelCache);
            assert_eq!(
                K::for_field_defense(code, FieldDefenseKind::MunitionsCache),
                K::MunitionsCache
            );
            assert_eq!(K::for_field_defense(code, FieldDefenseKind::TellerMine), K::TellerMine);
            assert_eq!(K::for_field_defense(code, FieldDefenseKind::SMineField), K::SMineField);
            assert_ne!(K::for_field_defense(code, FieldDefenseKind::SMineField), K::LandMine);
        }
        for kind in M22_RETAIL_KINDS.iter().chain(M22_AIRCRAFT_KINDS.iter()) {
            assert!(m22_retail_rgm(*kind).is_some(), "{kind:?} has a retail path");
        }
        assert!(!M22_RETAIL_KINDS.contains(&K::GermanStukaPlane));
        assert!(!K::GermanStukaPlane.is_infantry());
    }

    /// The smoke-run Stuka loads unskinned from the live archive: wingspan along X, the
    /// fuselage along Z, and no joint attributes on its static parts.
    #[test]
    fn m22_stuka_loads_from_the_live_archive() {
        use UnitArtKind as K;
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut art = PreloadedUnitArt::load(&vfs);
        art.models.retain(|k, _| *k == K::GermanStukaPlane);
        assert!(art.models.contains_key(&K::GermanStukaPlane), "stuka loads");
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        let lib =
            UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
        let (mn, mx) = lib.bounds[&K::GermanStukaPlane];
        let ext = mx - mn;
        assert!(ext.x > 12.0 && ext.x < 20.0, "wingspan {ext:?}");
        assert!(ext.z > 9.0 && ext.z < 16.0, "fuselage {ext:?}");
        for (mesh_h, _) in &lib.parts[&K::GermanStukaPlane] {
            let mesh = meshes.get(mesh_h).unwrap();
            assert!(mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_none());
        }
    }
}

#[cfg(test)]
mod m25_art_tests {
    use super::*;
    use poz2_rgd::RgdFile;
    use poz2_sim::doctrine::{role_for_sbps, sbps_stem};

    fn retail_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    /// `(faction, sbps stem, display name, kind)` for every call-in and T4 unlock JD
    /// named, plus the stock hulls they used to fall back to.
    const NAMED: &[(&str, &str, &str, UnitArtKind)] = {
        use UnitArtKind as K;
        &[
            ("soviet", "kv-1_commander_mp", "KV-1 Heavy Tank", K::SovietKv1),
            ("soviet", "kv-8_mp", "KV-8 Flamethrower Tank", K::SovietKv1),
            ("soviet", "kv-2_mp", "KV-2 Heavy Assault Tank", K::SovietKv2),
            ("soviet", "is-2_mp", "IS-2 Heavy Tank", K::SovietHeavyTank),
            ("soviet", "isu-152_mp", "ISU-152 Heavy Assault Gun", K::SovietIsu152),
            ("soviet", "t_34_85_squad_mp", "T-34/85 Medium Tank", K::SovietTank85),
            ("soviet", "t_34_76_squad_mp", "T-34/76 Medium Tank", K::SovietTank),
            ("soviet", "soviet_76mm_sherman_mp", "M4C Sherman", K::UsfSherman76),
            ("soviet", "zis_6_supply_truck_mp", "ZIS-6 Supply Truck", K::SovietKatyusha),
            ("german", "elefant_tank_destroyer_squad_mp", "Elefant Tank Destroyer", K::GermanElefant),
            ("german", "brummbar_squad_mp", "Sturmpanzer IV \"Brummbar\"", K::GermanBrummbar),
            ("german", "tiger_squad_mp", "Tiger Tank", K::GermanHeavyTank),
            ("german", "tiger_ace_squad_mp", "Tiger Ace", K::GermanHeavyTank),
            ("german", "stug_iii_e_commander_squad_mp", "StuG III Ausf. E Assault Gun", K::GermanStug),
            ("german", "mechanized_250_halftrack_mp", "SdKfz 250 Half-track", K::GermanSdkfz250),
            ("german", "mortar_250_halftrack_squad_mp", "SdKfz 250/7 Mortar Half-track", K::GermanSdkfz250),
            ("german", "puma_east_german_mp", "Sdkfz 234 'Puma' Armored Car", K::OkwPuma),
            ("west_german", "opel_blitz_squad_mp", "Opel Blitz Truck", K::GermanOpelBlitz),
            ("west_german", "panther_commander_squad_mp", "Panther Command Tank", K::GermanPanther),
            ("west_german", "west_german_tiger_squad_mp", "Tiger Tank", K::GermanHeavyTank),
            ("west_german", "king_tiger_squad_mp", "King Tiger", K::OkwHeavyTank),
            ("west_german", "jagdtiger_td_squad_mp", "Jagdtiger", K::OkwJagdtiger),
            ("west_german", "sturmtiger_squad_mp", "Sturmtiger", K::OkwSturmtiger),
            ("west_german", "hetzer_squad_mp", "Flammpanzer 38 'Hetzer'", K::OkwHetzer),
            ("west_german", "ostwind_squad_westgerman_mp", "Flakpanzer IV Ostwind", K::GermanOstwind),
            ("west_german", "sws_halftrack_squad_mp", "sWS Supply Half-Track", K::OkwSwsHalftrack),
            ("west_german", "goliath_mp", "Goliath", K::OkwGoliath),
            ("aef", "m26_pershing_mp", "M26 Pershing Heavy Tank", K::UsfHeavyTank),
            ("aef", "t34_calliope_squad_mp", "M4 Sherman Calliope", K::UsfCalliope),
            ("aef", "m7b1_priest_squad_mp", "M7B1 'Priest' Howitzer Motor Carriage", K::UsfPriest),
            ("aef", "m10_tank_destroyer_squad_mp", "M10 'Wolverine' Tank Destroyer", K::UsfM10),
            ("aef", "m21_mortar_halftrack_squad_mp", "M21 Mortar Half-track", K::UsfM21),
            ("aef", "m8_greyhound_squad_mp", "M8 Greyhound", K::UsfGreyhound),
            ("aef", "m4a3e8_sherman_easy_8_squad_mp", "M4A3E8 Sherman 'Easy Eight'", K::UsfEasy8),
            ("aef", "m4a3_76mm_sherman_squad_commander_mp", "M4A3 76mm Sherman", K::UsfSherman76),
            ("aef", "m4a3_76mm_sherman_bulldozer_squad_mp", "105mm Bulldozer Sherman", K::UsfTank),
            ("west_german", "scout_car_sdkfz221_mp", "SdKfz 221 Scout Car", K::GermanScoutCar),
            ("aef", "m3_halftrack_assault_mp", "M3 Half-track", K::UsfM3Halftrack),
            ("aef", "dodge_wc51_squad_mp", "Dodge WC51", K::UsfWc51),
            ("aef", "dodge_wc51_ambulance_squad_mp", "WC54 Ambulance", K::UsfWc54Ambulance),
            ("british", "churchill_default_squad_mp", "Churchill Mk VII", K::BritishHeavyTank),
            ("british", "churchill_crocodile_mp", "Vanguard Operation \u{201c}Crocodile\u{201d}", K::BritishHeavyTank),
            ("british", "churchill_avre_squad_mp", "Demolition Specialists \u{201c}AVRE\u{201d}", K::BritishHeavyTank),
            ("british", "sexton_spg_squad_mp", "Artillery Support Group \u{201c}Sexton\u{201d}", K::BritishSexton),
            ("british", "valentine_observation_mp", "Command Detachment \u{201c}Valentine\u{201d}", K::BritishValentine),
            ("british", "comet_tank_squad_mp", "Comet Heavy Cruiser", K::BritishComet),
            ("british", "centaur_aa_mk2_squad_mp", "Centaur AA", K::BritishCentaur),
            ("british", "sherman_firefly_squad_mp", "Sherman Firefly", K::BritishFirefly),
            ("british", "cromwell_mk4_75mm_squad_mp", "Cromwell Mk IV", K::BritishTank),
            ("british", "aec_armoured_car_squad_mp", "AEC Armoured Car", K::BritishAec),
            ("british", "universal_carrier_squad_mp", "Universal Carrier", K::BritishCarrier),
            ("british", "m10_tank_destroyer_squad_british_mp", "M10 'Achillies' Tank Destroyer", K::UsfM10),
            ("british", "m3_halftrack_squad__resupply_mp", "Resupply Half-track", K::UsfM3Halftrack),
        ]
    };

    /// The role the sim gives the squad, from its retail path.
    fn sim_role(faction: &str, stem: &str) -> SquadRole {
        role_for_sbps(&format!("attrib/sbps/races/{faction}/vehicles/x/{stem}.rgd"))
    }

    #[test]
    fn kv1_and_every_named_call_in_route_to_their_own_retail_hull() {
        let mut world = poz2_sim::SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        let id = world
            .spawn_squad(0, SquadRole::LineInfantry)
            .expect("squad");
        for &(faction, stem, display, want) in NAMED {
            let role = sim_role(faction, stem);
            assert!(role.is_vehicle(), "{stem}: {role:?}");
            // The sbps stem decides first, with no display name to lean on...
            assert_eq!(
                UnitArtKind::for_retail_squad(faction, role, stem, ""),
                want,
                "{stem} by sbps"
            );
            // ...the display name alone (what the spawn path passes today) agrees...
            assert_eq!(
                UnitArtKind::for_faction_squad(faction, role, display),
                want,
                "{display} by name"
            );
            // ...and the live-squad entry point reads `retail_squad` first.
            let sq = world.squads.get_mut(&id).unwrap();
            sq.role = role;
            sq.retail_squad = stem.to_string();
            sq.display_name = "Squad".to_string();
            assert_eq!(UnitArtKind::for_squad_unit(faction, sq), want, "{stem} squad");
            sq.retail_squad.clear();
            sq.display_name = display.to_string();
            assert_eq!(UnitArtKind::for_squad_unit(faction, sq), want, "{display} squad");
        }
        // JD's report: the KV-1 is not a T-34/76, on any path or role the sim might give it.
        for role in [SquadRole::LightTank, SquadRole::TankDestroyer, SquadRole::AssaultGun] {
            let kv1 = UnitArtKind::for_retail_squad("soviet", role, "kv-1_commander_mp", "");
            assert_eq!(kv1, UnitArtKind::SovietKv1);
            assert_ne!(kv1, UnitArtKind::SovietTank);
            assert_ne!(
                UnitArtKind::for_faction_squad("soviet", role, "KV-1 Heavy Tank"),
                UnitArtKind::SovietTank
            );
        }
        // The Soviet M3A1 scout car is not mistaken for the German 221/222.
        assert_eq!(
            UnitArtKind::for_retail_squad(
                "soviet",
                SquadRole::ScoutVehicle,
                "m3a1_scout_car_squad_mp",
                "M3A1 Scout Car"
            ),
            UnitArtKind::SovietScoutCar
        );
        // Unnamed squads keep their role's stock hull.
        assert_eq!(
            UnitArtKind::for_faction_squad("soviet", SquadRole::LightTank, ""),
            UnitArtKind::SovietTank
        );
        // A soldier squad is never handed a hull, whatever its name says.
        assert_eq!(
            UnitArtKind::for_faction_squad("british", SquadRole::LineInfantry, "Tank Hunter Section"),
            UnitArtKind::BritishInfantry
        );
    }

    #[test]
    fn m25_crew_guns_come_from_the_squad_blueprint() {
        use UnitArtKind as K;
        let cases = [
            ("soviet", "m1931_203mm_b-4_howitzer_artillery_commander_mp", K::SovietB4),
            ("soviet", "m1937_152mm_ml_20_artillery_mp", K::SovietMl20),
            ("soviet", "dshk_38_hmg_squad_mp", K::SovietDshk),
            ("soviet", "m1937_53-k_45mm_at_gun_squad_mp", K::SovietM42),
            ("german", "howitzer_105mm_le_fh18_artillery_mp", K::GermanLefh18),
            ("west_german", "okw_howitzer_105mm_le_fh18_artillery_mp", K::GermanLefh18),
            ("german", "pak43_88mm_at_gun_squad_mp", K::GermanPak43),
            ("british", "brit_land_mattress_launcher_squad_mp", K::BritishLandMattress),
            ("aef", "m1_75mm_pack_howitzer_squad_mp", K::UsfPackHowitzer),
            ("west_german", "le_ig_18_inf_support_gun_squad_mp", K::OkwLeIg18),
        ];
        for (faction, stem, want) in cases {
            for role in [SquadRole::Mortar, SquadRole::MachineGun, SquadRole::AtGun] {
                assert_eq!(
                    UnitArtKind::crew_weapon_for_retail_squad(faction, role, stem, false),
                    Some(want),
                    "{stem} as {role:?}"
                );
            }
            assert!(M25_CREW_WEAPON_KINDS.contains(&want) || !M25_RETAIL_KINDS.contains(&want));
        }
        // A vehicle never gets a crew gun bolted on, even with a gun calibre in its name.
        assert_eq!(
            UnitArtKind::crew_weapon_for_retail_squad(
                "soviet",
                SquadRole::TankDestroyer,
                "isu-152_mp",
                false
            ),
            None
        );
        // Plain crews keep their stock guns.
        assert_eq!(
            UnitArtKind::crew_weapon_for_retail_squad("soviet", SquadRole::MachineGun, "", false),
            Some(K::SovietHmgGun)
        );
    }

    /// Every `type` named in an sbps `squad_loadout_ext/unit_list`.
    fn loadout_ebps(vfs: &Vfs, sbps_path: &str) -> Vec<String> {
        fn walk(t: &poz2_rgd::RgdTable, inside: bool, out: &mut Vec<String>) {
            if inside
                && let Some(s) = t.get("type").and_then(|v| v.as_str()) {
                    out.push(s.to_ascii_lowercase());
                }
            let list_hash = poz2_rgd::rgd_key_hash("unit_list");
            for e in &t.entries {
                if let Some(sub) = e.value.as_table() {
                    walk(sub, inside || e.key_hash == list_hash, out);
                }
            }
        }
        let mut out = Vec::new();
        if let Ok(rgd) = vfs.read(sbps_path).map_err(|_| ()).and_then(|b| RgdFile::parse(&b).map_err(|_| ())) {
            walk(&rgd.root, false, &mut out);
        }
        out.dedup();
        out
    }

    /// The live audit: every vehicle squad the sim can field (core rosters, Soviet T4
    /// unlocks and every commander call-in) draws the `.rgm` its retail `ebps` animates.
    #[test]
    fn every_vehicle_squad_draws_its_retail_ebps_animator() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let index = BlueprintArtIndex::build(&vfs);
        let paths: HashMap<UnitArtKind, &str> =
            PreloadedUnitArt::retail_targets().into_iter().collect();
        let mut squads: Vec<(String, String, SquadRole)> = Vec::new();
        let race = |p: &str| p.split('/').nth(3).unwrap_or("").to_string();
        for row in poz2_sim::RETAIL_DOCTRINE_ABILITIES {
            for &p in row.squads {
                squads.push((p.to_string(), race(p), role_for_sbps(p)));
            }
        }
        for u in poz2_sim::RETAIL_ROSTER.iter().chain(poz2_sim::COMMANDER_T4_ROSTER) {
            squads.push((u.sbps_path.to_string(), u.faction.code().to_string(), u.role));
        }
        squads.sort_by(|a, b| a.0.cmp(&b.0));
        squads.dedup_by(|a, b| a.0 == b.0);
        let mut audited = 0;
        let mut wrong = Vec::new();
        for (path, faction, role) in squads {
            if !role.is_vehicle() {
                continue;
            }
            let stem = sbps_stem(&path).to_string();
            let hull = loadout_ebps(&vfs, &path)
                .into_iter()
                .filter_map(|e| index.resolve_rgm_path(&vfs, &e))
                .find(|p| p.contains("/vehicles/"));
            let Some(want) = hull else {
                continue; // aircraft-only loadouts have no hull
            };
            // The Horsa glider is a one-off landing prop with no drivable art kind;
            // it carries commandos, who are what the client draws.
            if want.contains("horsa_glider") {
                continue;
            }
            let kind = UnitArtKind::for_retail_squad(&faction, role, &stem, "");
            let got = paths.get(&kind).copied().unwrap_or("<none>");
            audited += 1;
            if got != want {
                wrong.push(format!("{stem} ({role:?}) -> {kind:?} {got}, retail {want}"));
            }
        }
        assert!(audited >= 60, "audited only {audited} vehicle squads");
        assert!(wrong.is_empty(), "{} wrong hulls:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn kv1_and_m25_meshes_load_from_the_live_archive_with_full_pbr_and_turrets() {
        use UnitArtKind as K;
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        // The KV-1's ebps animator is the mesh this kind loads, not the T-34/76.
        let index = BlueprintArtIndex::build(&vfs);
        let kv1 = index.resolve_rgm_path(&vfs, "kv-1_commander_mp").expect("kv-1 ebps");
        assert_eq!(Some(kv1.as_str()), m25_retail_rgm(K::SovietKv1));
        assert!(!kv1.contains("t34"));
        assert_eq!(
            index.resolve_rgm_path(&vfs, "kv-8_mp").as_deref(),
            m25_retail_rgm(K::SovietKv1),
            "retail KV-8 animates the KV-1 hull"
        );

        let mut art = PreloadedUnitArt::load_targets(
            &vfs,
            M25_RETAIL_KINDS
                .iter()
                .map(|&k| (k, m25_retail_rgm(k).expect("m25 path"))),
        );
        for kind in M25_RETAIL_KINDS {
            let model = art
                .models
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} {} did not load", m25_retail_rgm(kind).unwrap()));
            assert!(!model.submeshes.is_empty(), "{kind:?} submeshes");
            assert!(
                !model.submeshes.iter().any(|s| has_ascii_ignore_case(&s.material_name, "_lod")),
                "{kind:?} carries LOD submeshes"
            );
        }
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        let lib =
            UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
        for kind in M25_RETAIL_KINDS {
            let parts = lib
                .parts
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?} not uploaded"));
            let (mut pbr, mut total) = (0usize, 0usize);
            for (mesh_h, mat_h) in parts {
                let mesh = meshes.get(mesh_h).unwrap();
                assert!(
                    mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_none(),
                    "{kind:?}: a static hull must not carry joint indices"
                );
                let tris = mesh.indices().map_or(0, |i| i.len() / 3);
                total += tris;
                let mat = materials.get(mat_h).unwrap();
                let (Some(_dif), Some(_nrm)) =
                    (mat.base_color_texture.as_ref(), mat.normal_map_texture.as_ref())
                else {
                    continue;
                };
                let orm = mat
                    .metallic_roughness_texture
                    .as_ref()
                    .unwrap_or_else(|| panic!("{kind:?} normal-mapped part lacks ORM"));
                assert_eq!(mat.occlusion_texture.as_ref(), Some(orm), "{kind:?} ORM shared");
                assert!(mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_some(), "{kind:?} tangents");
                pbr += tris;
            }
            assert!(total > 0, "{kind:?} uploaded no triangles");
            assert!(
                pbr * 10 >= total * 8,
                "{kind:?}: only {pbr}/{total} triangles carry diffuse + normal + ORM"
            );
        }
        // Turreted hulls split into hull, turret and barrel so the turret traverses alone.
        let roles = |kind: UnitArtKind| -> Vec<MeshPartKind> {
            lib.part_roles[&kind].iter().map(|r| r.0).collect()
        };
        for kind in [
            K::SovietKv1,
            K::SovietKv2,
            K::UsfEasy8,
            K::UsfSherman76,
            K::UsfCalliope,
            K::UsfM10,
            K::UsfGreyhound,
            K::BritishComet,
            K::BritishCentaur,
            K::BritishFirefly,
            K::BritishValentine,
            K::BritishAec,
        ] {
            let r = roles(kind);
            assert!(r.contains(&MeshPartKind::Body), "{kind:?} hull: {r:?}");
            assert!(r.contains(&MeshPartKind::Turret), "{kind:?} turret: {r:?}");
            assert!(r.contains(&MeshPartKind::Barrel), "{kind:?} barrel: {r:?}");
        }
        // Casemate guns keep their gun (barrel, or the Sturmtiger's mortar mantlet) apart
        // from the hull.
        for kind in [K::SovietIsu152, K::GermanElefant, K::OkwJagdtiger, K::OkwSturmtiger] {
            let r = roles(kind);
            assert!(r.contains(&MeshPartKind::Body), "{kind:?} hull: {r:?}");
            assert!(
                r.iter().any(|p| matches!(p, MeshPartKind::Barrel | MeshPartKind::Turret)),
                "{kind:?} gun part: {r:?}"
            );
        }
        // The KV-1 hull is its own mesh: different geometry from the T-34/76.
        let t34 = PreloadedUnitArt::load_targets(
            &vfs,
            [(K::SovietTank, "data/art/armies/soviet/vehicles/t34_76/t34_76.rgm")],
        );
        let tri_count = |m: &RgmModel| m.submeshes.iter().map(|s| s.indices.len()).sum::<usize>();
        let kv1_model = PreloadedUnitArt::load_targets(&vfs, [(K::SovietKv1, kv1.as_str())]);
        assert_ne!(
            tri_count(&kv1_model.models[&K::SovietKv1]),
            tri_count(&t34.models[&K::SovietTank]),
            "KV-1 and T-34/76 are different meshes"
        );
    }
}


#[cfg(test)]
mod m26_mg42_tests {
    use super::*;

    #[test]
    fn carried_strips_drop_only_when_a_deployed_twin_exists() {
        let all: Vec<String> = ["AX_MG42", "Carried_AX_MG42", "Carried_Spare_Barrel"]
            .map(String::from)
            .to_vec();
        assert!(is_carried_duplicate_strip("Carried_AX_MG42", &all));
        assert!(is_carried_duplicate_strip("carried_ax_mg42", &all));
        assert!(!is_carried_duplicate_strip("AX_MG42", &all));
        // A carried-only part has no deployed twin and stays.
        assert!(!is_carried_duplicate_strip("Carried_Spare_Barrel", &all));
        assert!(!is_carried_duplicate_strip("Carr", &all));
    }

    /// Live archives: the deployed MG42 (and MG34) tripod no longer draws the folded
    /// carried copy on the ground, keeps its whole deployed gun and tripod, and the
    /// barrel points down local +Z at shoulder height.
    #[test]
    fn mg42_tripod_mesh_draws_only_the_deployed_gun() {
        let Some(vfs) = poz2_vfs::discover_coh2_install(None)
            .ok()
            .and_then(|dir| Vfs::mount(&dir, "english").ok())
        else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for path in [
            "data/art/armies/german/weapons/mg42_heavy_tripod/mg42_heavy_tripod.rgm",
            "data/art/armies/west_german/weapons/mg34_heavy_tripod/mg34_heavy_tripod.rgm",
        ] {
            let bytes = vfs.read(path).expect(path);
            let every = RgmModel::parse(&bytes).expect(path);
            let model = parse_deployed_rgm(path, &bytes).expect(path);
            let tris = |m: &RgmModel| m.submeshes.iter().map(|s| s.indices.len() / 3).sum::<usize>();
            assert!(tris(&model) < tris(&every), "{path}: carried strips survived");
            assert!(tris(&model) * 10 > tris(&every) * 4, "{path}: too much dropped");
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for sub in &model.submeshes {
                for &i in &sub.indices {
                    let i = i as usize;
                    // No drawn vertex follows a `carried_*` bone.
                    if let (Some(j), Some(w)) = (sub.joint_indices.get(i), sub.joint_weights.get(i)) {
                        let k = (0..4).max_by(|a, b| w[*a].total_cmp(&w[*b])).unwrap_or(0);
                        let bone = sub
                            .bone_palette
                            .get(j[k] as usize)
                            .map_or("", |b| b.name.as_str());
                        assert!(
                            !bone.to_ascii_lowercase().starts_with("carried_"),
                            "{path}: vertex {i} rides {bone}"
                        );
                    }
                    let v = Vec3::from(sub.positions[i]);
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
            // Tripod feet on the ground, gun at ~1.1 m, barrel forward on +Z.
            assert!(lo.y.abs() < 0.1, "{path}: feet at {}", lo.y);
            assert!((1.0..1.4).contains(&hi.y), "{path}: top at {}", hi.y);
            assert!(hi.z > 1.5, "{path}: muzzle at z {}", hi.z);
            assert!(hi.x - lo.x < 1.2, "{path}: {lo:?}..{hi:?}");
        }
    }
}


/// M31 Lane B2: the stock M5 half-track hides its Quad .50 until the upgrade.
#[cfg(test)]
mod m31_stock_halftrack_tests {
    use super::*;

    #[test]
    fn quad_fifty_strips_are_named_by_the_retail_model() {
        for n in [
            "Quad50_Base",
            "Quad50_Turret",
            "Quad50_guns",
            "Quad50_Shield",
            "Quad50_Shield_Goblins",
            "Quad50_Site",
            "Quad50_Ammobox_UL",
            "Halftrack_Quad_50_Interior_Goblins",
        ] {
            assert!(is_quad_fifty_strip(n), "{n}");
        }
        for n in ["Halftrack", "Halftrack_Interior", "Halftrack_Rear_door", "Halftrack_Wheel_L01"] {
            assert!(!is_quad_fifty_strip(n), "{n}");
        }
        assert!(has_stock_variant(UnitArtKind::SovietHalftrack));
        assert!(!has_stock_variant(UnitArtKind::UsfM3Halftrack));
    }

    /// Verified against the live `ArtSoviet.sga`: the stock hull drops every `Quad50_*`
    /// strip (and with it the turret part), the upgraded hull keeps them.
    #[test]
    fn stock_m5_drops_the_quad_fifty_and_the_upgraded_m5_keeps_it() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            return;
        };
        let Ok(vfs) = Vfs::mount(&dir, "english") else {
            return;
        };
        let path = "data/art/armies/soviet/vehicles/halftrack/halftrack.rgm";
        let Ok(bytes) = vfs.read(path) else {
            return;
        };
        let strips = std::cell::RefCell::new(Vec::<String>::new());
        let _ = RgmModel::parse_with_strip_filter(&bytes, |n| {
            strips.borrow_mut().push(n.to_string());
            false
        });
        let strips = strips.into_inner();
        let quad: Vec<&String> = strips.iter().filter(|n| is_quad_fifty_strip(n)).collect();
        assert!(quad.len() >= 10, "retail Quad50 strips: {quad:?}");
        assert!(strips.iter().any(|n| n == "Quad50_guns") && strips.iter().any(|n| n == "Quad50_Turret"));

        let full = parse_deployed_rgm(path, &bytes).expect("full M5");
        let stock = parse_stock_halftrack_rgm(path, &bytes).expect("stock M5");
        let verts = |m: &RgmModel| m.submeshes.iter().map(|s| s.positions.len()).sum::<usize>();
        assert!(verts(&stock) > 1000, "the hull stays");
        assert!(verts(&stock) < verts(&full), "stock {} vs full {}", verts(&stock), verts(&full));
        assert!(
            full.submeshes.iter().any(|s| s.part_kind == MeshPartKind::Turret),
            "the upgraded hull carries the traversing Quad .50 turret"
        );
        assert!(
            stock.submeshes.iter().all(|s| s.part_kind == MeshPartKind::Body),
            "no turret on the stock hull"
        );

        let art = PreloadedUnitArt::load_targets(&vfs, [(UnitArtKind::SovietHalftrack, path)]);
        assert!(art.models.contains_key(&UnitArtKind::SovietHalftrack));
        assert!(art.stock_models.contains_key(&UnitArtKind::SovietHalftrack));
    }
}

// =======================================================================================
// Milestone 37: vet and upgrade visuals (skirts, pintles, kits), treads and wheels,
// and the slot weapons in each soldier's hands.
// =======================================================================================

/// What an optional vehicle part is: the retail mesh set it belongs to, named by what
/// switches it on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VisualToggleTag {
    /// Armour skirts / Schuerzen / shields (`upgrade_armor`, `upgrade_armour`, `upgrade_shields`).
    Skirts,
    /// Sherman bulldozer blade (`tank_variation` = `dozer`).
    DozerBlade,
    CamoNet,
    /// A mount, bracket or shield shown with the pintle MG (`turret_mg42_state`, `pintle_*`).
    PintleMount,
    /// M5 half-track M45 Quad .50 mount (`upgrade_quad50cal`).
    Quad50,
    /// Flame kits: the 251 Flammpanzerwagen, the Wasp, the Crocodile.
    FlamerKit,
    MortarKit,
    /// Rocket rails: Firefly Tulips, Stuka zu Fuss frames.
    RocketRack,
    /// Gun or turret variants an upgrade swaps (Sd.Kfz. 222 20 mm turret).
    WeaponVariant,
    Other,
}

fn rgo_state(c: &poz2_art::RgoCondition) -> poz2_sim::AnimatorState {
    poz2_sim::AnimatorState {
        machine: c.machine.clone(),
        state: c.state.clone().unwrap_or_default(),
    }
}

/// Pintle MG machines: `turret_mg42_state`, `pintle_mg42_state`, `pintle_dshk38_state`,
/// `pintle_mg42_visibility`, ...
pub(crate) fn is_pintle_machine(machine: &str) -> bool {
    machine.contains("pintle") || machine == "turret_mg42_state"
}

/// Conditions the renderer can decide from vet, upgrades and the pintle. Mesh sets
/// conditioned only on other machines (damage, criticals, firing, terrain) are not
/// upgrade toggles.
fn is_upgrade_condition(c: &poz2_art::RgoCondition) -> bool {
    let m = c.machine.as_str();
    let st = rgo_state(c);
    st.is_skirts()
        || c.state.as_deref() == Some("dozer")
        || m.contains("dozer")
        || st.is_camo_net()
        || is_pintle_machine(m)
        || m.contains("upgrade")
        || is_flamer_variant_condition(c)
        || (c.state.is_some() && crate::vehicle_meshes::is_variant_machine(m))
}

/// BUG-115: a weapon-variant flamer set (`bren_carrier.rgo` `healthy_wasp`:
/// `geo_flame_tanks` while `variety_name == flamer`). Without this the Wasp's tanks were
/// merged into the hull and drawn on every Universal Carrier.
fn is_flamer_variant_condition(c: &poz2_art::RgoCondition) -> bool {
    is_variety_machine(&c.machine) && c.state.as_deref() == Some("flamer")
}

/// The weapon-variant animator machine. The `.rgo` reads `variety_name`; the sim's
/// upgrade action writes `variant` (`universal_carrier_wasp_package_upgrade_mp`); both
/// are the same switch.
fn is_variety_machine(machine: &str) -> bool {
    machine.eq_ignore_ascii_case("variety_name") || machine.eq_ignore_ascii_case("variant")
}

/// The squad's visual states as the renderer draws them. BUG-115: a Universal Carrier
/// shows its Vickers K pintle (`pintle_vickers_k_lmg`, `geo_pintel`) only with
/// `universal_carrier_vickers_k_package_upgrade_mp` fitted, and the Wasp's flame tanks
/// (`variety_name == flamer`) only with `universal_carrier_wasp_package_upgrade_mp`
/// fitted: the stock Carrier is the Bren carrier.
pub fn render_visual_states(sq: &poz2_sim::Squad) -> poz2_sim::SquadVisualStates {
    let mut vs = sq.visual_states();
    // BUG-299: which vehicle a shared hull is drawn as, and the pintle guns the sim's
    // weapon-stem table does not name.
    crate::vehicle_meshes::add_spawn_variant_states(&sq.retail_squad, &mut vs.animator_states);
    if vs.pintle_weapon.is_none() && has_top_gunner_fifty(sq) {
        vs.pintle_weapon = Some(poz2_sim::PintleVisualKind::Cal50);
    }
    // Issue #86: the Quad .50 takes the place of the M5's front .50.
    let quad = sq.is_m5_halftrack() && sq.has_quad_fifty;
    if quad || crate::vehicle_meshes::front_mg_removed(&vs.animator_states) {
        vs.pintle_weapon = None;
    }
    if poz2_sim::vehicles::universal_carrier::is_universal_carrier(sq) {
        let fitted = |stem: &str| sq.installed_upgrades.iter().any(|u| u == stem);
        vs.pintle_weapon = fitted(poz2_sim::vehicles::universal_carrier::UC_VICKERS_STEM).then_some(poz2_sim::PintleVisualKind::VickersK);
        let wasp = fitted(poz2_sim::vehicles::universal_carrier::UC_WASP_STEM);
        vs.animator_states.retain(|a| !is_variety_machine(&a.machine));
        vs.animator_states.push(poz2_sim::AnimatorState {
            machine: "variety_name".to_string(),
            state: if wasp { "flamer" } else { "default" }.to_string(),
        });
    }
    // BUG-247: the stock Firefly carries no Tulip rails; the upgrade shows them.
    let tulip = tulip_installed(sq);
    if tulip || sq.retail_squad.to_ascii_lowercase().contains("firefly") {
        apply_tulip_state(&mut vs, tulip);
    }
    vs
}

/// BUG-299: a Sherman's roof .50 whose weapon stem names no calibre (`sherman_top_gunner`,
/// fitted to the Soviet M4C by `sherman_soviet_top_gunner`).
fn has_top_gunner_fifty(sq: &poz2_sim::Squad) -> bool {
    sq.secondary_weapons.iter().any(|w| {
        w.mount == poz2_sim::SecondaryMount::Pintle
            && w.weapon_stem.contains("sherman_top_gunner")
            && sq.secondary_fitted(w)
    })
}

/// Whether a retail mesh set is shown or hidden by vet ranks, upgrades or the pintle.
pub(crate) fn is_toggle_set(set: &poz2_art::RgoMeshSet) -> bool {
    set.conditions.iter().any(is_upgrade_condition)
}

/// What a toggle mesh set is, from its conditions.
pub(crate) fn toggle_tag(conditions: &[poz2_art::RgoCondition]) -> VisualToggleTag {
    let has = |f: &dyn Fn(&poz2_art::RgoCondition) -> bool| conditions.iter().any(f);
    let state_is = |c: &poz2_art::RgoCondition, s: &str| c.state.as_deref() == Some(s);
    if has(&|c| rgo_state(c).is_skirts()) {
        VisualToggleTag::Skirts
    } else if has(&|c| state_is(c, "dozer") || c.machine.contains("dozer")) {
        VisualToggleTag::DozerBlade
    } else if has(&|c| rgo_state(c).is_camo_net()) {
        VisualToggleTag::CamoNet
    } else if has(&|c| c.machine.contains("quad50")) {
        VisualToggleTag::Quad50
    } else if has(&|c| c.machine.contains("flam") || state_is(c, "flamer") || state_is(c, "crocodile")) {
        VisualToggleTag::FlamerKit
    } else if has(&|c| c.machine.contains("mortar")) {
        VisualToggleTag::MortarKit
    } else if has(&|c| c.machine.contains("tulip") || c.machine.contains("stuka") || c.machine.contains("rocket")) {
        VisualToggleTag::RocketRack
    } else if has(&|c| is_pintle_machine(&c.machine)) {
        VisualToggleTag::PintleMount
    } else if has(&|c| c.machine.contains("20mm") || crate::vehicle_meshes::is_variant_machine(&c.machine)) {
        VisualToggleTag::WeaponVariant
    } else {
        VisualToggleTag::Other
    }
}

/// How an optional vehicle part decides whether it shows.
#[derive(Debug, Clone, PartialEq)]
pub enum VisualToggle {
    /// Retail `.rgo` mesh sets: the part shows while any one set's conditions hold.
    Sets {
        tag: VisualToggleTag,
        sets: Vec<Vec<poz2_art::RgoCondition>>,
        /// The `.rgo` default state of the machines these sets read, for machines nothing
        /// on the squad decides.
        defaults: Vec<poz2_sim::AnimatorState>,
    },
    /// A baked retail pintle gun of `kind`. `fallback` lists every pintle model baked on
    /// the hull when this one also stands in for a pintle kind the hull has no model of.
    PintleGun {
        kind: poz2_sim::PintleVisualKind,
        fallback: Option<Vec<poz2_sim::PintleVisualKind>>,
    },
}

impl VisualToggle {
    /// Whether the part shows on a squad in `ctx`.
    pub fn visible(&self, ctx: &ToggleCtx<'_>) -> bool {
        match self {
            Self::Sets { sets, defaults, .. } => sets.iter().any(|conds| ctx.set_visible_or(conds, defaults)),
            Self::PintleGun { kind, fallback } => match ctx.vs.pintle_weapon {
                Some(p) if p == *kind => true,
                Some(p) => fallback.as_ref().is_some_and(|baked| !baked.contains(&p)),
                None => false,
            },
        }
    }
}

/// A squad's live visual state, as the toggle conditions read it.
pub struct ToggleCtx<'a> {
    pub vs: &'a poz2_sim::SquadVisualStates,
    /// The squad's retail triggers: a state one of them sets but that is not active now
    /// is off.
    pub profile: Option<&'a poz2_sim::RetailVisualProfile>,
    pub has_quad_fifty: bool,
}

impl<'a> ToggleCtx<'a> {
    pub fn for_squad(sq: &'a poz2_sim::Squad, vs: &'a poz2_sim::SquadVisualStates) -> Self {
        Self {
            vs,
            profile: Some(&sq.retail_visuals),
            has_quad_fifty: sq.has_quad_fifty,
        }
    }

    fn profile_sets(&self, machine: &str, state: &str) -> bool {
        let Some(p) = self.profile else {
            return false;
        };
        let hit = |s: &poz2_sim::AnimatorState| {
            s.machine.eq_ignore_ascii_case(machine) && s.state.eq_ignore_ascii_case(state)
        };
        p.spawn_states.iter().any(hit)
            || p.vet_states.iter().any(|(_, s)| hit(s))
            || p.upgrade_states.iter().any(|(_, s)| hit(s))
    }

    /// Truth of `machine == state` for this squad: `None` when nothing the renderer knows
    /// decides it (the part then draws as it did before Milestone 37).
    pub fn cond_truth(&self, machine: &str, state: &str) -> Option<bool> {
        if machine == "damage_state" {
            return Some(state == "healthy");
        }
        if machine == "upgrade_quad50cal" {
            return Some(self.has_quad_fifty == !matches!(state, "false" | "off" | "0"));
        }
        let mut machine_active = false;
        let variety = is_variety_machine(machine);
        for a in &self.vs.animator_states {
            if a.machine.eq_ignore_ascii_case(machine) || (variety && is_variety_machine(&a.machine)) {
                if a.state.eq_ignore_ascii_case(state) {
                    return Some(true);
                }
                machine_active = true;
            }
        }
        if machine_active {
            return Some(false);
        }
        let st = poz2_sim::AnimatorState {
            machine: machine.to_string(),
            state: state.to_string(),
        };
        if st.is_skirts() {
            return Some(self.vs.has_skirts);
        }
        if state == "dozer" || machine.contains("dozer") {
            return Some(self.vs.has_dozer_blade);
        }
        if st.is_camo_net() {
            return Some(self.vs.has_camo_net);
        }
        if is_pintle_machine(machine) {
            let manned = self.vs.pintle_weapon.is_some();
            match state {
                "invisible" | "off" | "false" | "hidden" => return Some(!manned),
                "visible" | "on" | "true" | "ready" => return Some(manned),
                _ => {}
            }
        }
        if self.profile_sets(machine, state) {
            return Some(false);
        }
        None
    }

    /// Whether one retail mesh set's conditions hold. Conditions on the same machine
    /// are alternatives (`variant=default | variant=avre`); different machines must all
    /// agree. Unknown conditions pass.
    #[cfg(test)]
    pub fn set_visible(&self, conds: &[poz2_art::RgoCondition]) -> bool {
        self.set_visible_or(conds, &[])
    }

    /// Whether one retail mesh set's conditions hold, as [`VisualToggle::visible`] asks:
    /// conditions on one machine are alternatives, different machines must all agree, and a
    /// machine nothing on the squad decides is in its state in `defaults`.
    pub fn set_visible_or(
        &self,
        conds: &[poz2_art::RgoCondition],
        defaults: &[poz2_sim::AnimatorState],
    ) -> bool {
        let mut machines: Vec<&str> = conds.iter().map(|c| c.machine.as_str()).collect();
        machines.sort_unstable();
        machines.dedup();
        machines.into_iter().all(|m| {
            let truth = |c: &poz2_art::RgoCondition| {
                let state = c.state.as_deref().unwrap_or("");
                self.cond_truth(m, state).or_else(|| {
                    let d = defaults.iter().find(|d| d.machine.eq_ignore_ascii_case(m))?;
                    Some(d.state.eq_ignore_ascii_case(state))
                })
            };
            let mine: Vec<&poz2_art::RgoCondition> =
                conds.iter().filter(|c| c.machine == m && c.state.is_some()).collect();
            let positives: Vec<&&poz2_art::RgoCondition> = mine.iter().filter(|c| !c.negate).collect();
            let pos_ok = positives.is_empty() || positives.iter().any(|c| truth(c) != Some(false));
            let neg_ok = mine.iter().filter(|c| c.negate).all(|c| truth(c) != Some(true));
            pos_ok && neg_ok
        })
    }
}

/// Spinning road wheels of a wheeled hull, and the steered front wheels of a half-track.
/// Steering wheels, spares, wheel wells, axles and goblins never spin; a tracked hull's
/// road wheels sit under the skirts and tread, which scrolls instead.
pub(crate) fn is_spin_wheel_strip(name: &str, tracked: bool) -> bool {
    let l = name.to_ascii_lowercase();
    if ["steer", "spare", "well", "axel", "axle", "critic", "goblin", "suspension", "wrk_", "wreck"]
        .iter()
        .any(|k| l.contains(k))
    {
        return false;
    }
    if l.contains("frontwheel") || l.contains("wheel_front") {
        return true;
    }
    !tracked && l.contains("wheel")
}

/// Split key of every strip of a vehicle `.rgm` the renderer lifts into its own part:
/// strips only upgrade / vet / pintle mesh sets show (`rgo:<set>+<set>`), and spinning
/// wheels (`wheel:<strip>`).
pub(crate) fn vehicle_strip_split_keys(names: &[String], sets: &[poz2_art::RgoMeshSet]) -> HashMap<String, String> {
    let tracked = names.iter().any(|n| n.to_ascii_lowercase().contains("tread"));
    let mut out = HashMap::new();
    for name in names {
        let l = name.to_ascii_lowercase();
        let containing: Vec<&poz2_art::RgoMeshSet> = sets.iter().filter(|s| s.strips.contains(&l)).collect();
        if !containing.is_empty() && containing.iter().all(|s| is_toggle_set(s)) {
            let mut set_names: Vec<&str> = containing.iter().map(|s| s.name.as_str()).collect();
            set_names.sort_unstable();
            set_names.dedup();
            out.insert(l, format!("rgo:{}", set_names.join("+")));
        } else if is_spin_wheel_strip(&l, tracked) {
            out.insert(l.clone(), format!("wheel:{l}"));
        }
    }
    out
}

/// BUG-117: a towed anti-tank gun or field gun (`*/weapons/antitank_*`, `artillery_*`,
/// `*_antitank_gun`): its wheel strips (`GEO_wheel_left`, `geo_pak40_wheel_L`) spin.
pub(crate) fn is_towed_gun_rgm(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.contains("/weapons/") && (p.contains("antitank") || p.contains("artillery_"))
}

/// Ground vehicle hulls get Milestone 37 parts (toggles, spinning wheels, pintle guns).
pub(crate) fn is_ground_vehicle_rgm(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.contains("/vehicles/") && !p.contains("/crew/")
}

/// The retail `.rgo` mesh sets next to a `.rgm`.
pub(crate) fn read_mesh_sets(vfs: &Vfs, rgm_path: &str) -> Vec<poz2_art::RgoMeshSet> {
    let Some(stem) = rgm_path.strip_suffix(".rgm") else {
        return Vec::new();
    };
    let Ok(bytes) = vfs.read(&format!("{stem}.rgo")) else {
        return Vec::new();
    };
    let mut sets = poz2_art::parse_rgo_mesh_sets(&bytes).unwrap_or_default();
    if !sets.is_empty() {
        sets.extend(crate::vehicle_meshes::default_states_set(&bytes));
    }
    sets
}

// =======================================================================================
// Milestone 66 (Lane C): the British Forward Assembly, the Bofors and 17-pounder pits with
// their camo nets, the British mine batch and the Firefly's Tulip rails.
// =======================================================================================

/// BUG-228: the live `entity_blueprint_ext/animator` of `brit_forward_hq_mp` and
/// `brit_forward_hq_commander_mp` (`armies\british\structures\base_fwd_hq\base_fwd_hq`).
pub(crate) const BRITISH_FORWARD_ASSEMBLY_RGM: &str =
    "data/art/armies/british/structures/base_fwd_hq/base_fwd_hq.rgm";
/// BUG-246b: the Bofors emplacement's pit (`brit_emplacement_small` animates `pit_small`,
/// whose `.abp` hangs `..\..\weapons\bofors\bofors` in it): sandbag ring, camo net
/// (`dmg00_net_01`, `dmg00_net_02`), ammo crates and wire.
pub(crate) const BRITISH_PIT_SMALL_RGM: &str =
    "data/art/armies/british/structures/pit_small/pit_small.rgm";
/// BUG-248c: the 17-pounder emplacement's pit (`brit_17_pounder_pit_mp` animates
/// `pit_large`; the gun is its own `brit_17_pounder_gun_mp` entity): sandbag ring and camo
/// net (`dmg00_net`).
pub(crate) const BRITISH_PIT_LARGE_RGM: &str =
    "data/art/armies/british/structures/pit_large/pit_large.rgm";
/// BUG-248a: the mine batch `brit_mine_mp`, `brit_mine_commander_mp`, `tommy_aef_mine_mp`
/// and the USF `aef_mine_riflemen_mp` animate (not the Soviet `mine_tm35_planted`).
pub(crate) const M6_MINE_BATCH_RGM: &str =
    "data/art/armies/aef/weapons/m6_antitank_mine_batch/m6_antitank_mine_batch.rgm";

/// BUG-299: the mine the USF Rear Echelon lays (`m7_mines_mp`), a small flat square charge
/// of its own, not the Soviet TM-35. Its `.rgo` hides the mesh until `mine_visibility=on`,
/// so it loads unfiltered.
pub(crate) const M7_LIGHT_MINE_RGM: &str =
    "data/art/armies/aef/weapons/m7_light_antitank_mine/m7_light_antitank_mine.rgm";

/// Every Milestone 66 kind, in load order. Each is drawn in its healthy (green) damage
/// state ([`parse_healthy_structure_rgm`]).
pub(crate) const M66_RETAIL_KINDS: [UnitArtKind; 4] = [
    UnitArtKind::BritishForwardAssembly,
    UnitArtKind::BritishPitSmall,
    UnitArtKind::BritishPitLarge,
    UnitArtKind::M6MineBatch,
];

/// Retail `.rgm` of each Milestone 66 kind.
pub(crate) fn m66_retail_rgm(kind: UnitArtKind) -> Option<&'static str> {
    Some(match kind {
        UnitArtKind::BritishForwardAssembly => BRITISH_FORWARD_ASSEMBLY_RGM,
        UnitArtKind::BritishPitSmall => BRITISH_PIT_SMALL_RGM,
        UnitArtKind::BritishPitLarge => BRITISH_PIT_LARGE_RGM,
        UnitArtKind::M6MineBatch => M6_MINE_BATCH_RGM,
        _ => return None,
    })
}

/// What retail's blueprints name that no other kind is (#176).
pub(crate) const BLUEPRINT_MODELS: [(UnitArtKind, &str); 13] = [
    (UnitArtKind::SovietPmdMine, "data/art/armies/soviet/structures/mine_pmd6_planted/mine_pmd6_planted.rgm"),
    (UnitArtKind::SchuMine, "data/art/armies/german/weapons/schumine_batch/schumine_batch.rgm"),
    (UnitArtKind::LoneTellerMine, "data/art/armies/german/weapons/tellermine/tellermine.rgm"),
    (UnitArtKind::RiegelMine, "data/art/armies/german/weapons/riegelmine_43/riegelmine_43.rgm"),
    (UnitArtKind::SovietTankTrap, "data/art/environment/objects/defenses/metal/soviet_tank_trap_01/soviet_tank_trap_01.rgm"),
    (UnitArtKind::GermanConcreteBunker, "data/art/armies/german/structures/bunker/bunker.rgm"),
    (UnitArtKind::SovietMgNest, "data/art/armies/soviet/structures/machinegunemplacement/machinegunemplacement.rgm"),
    (UnitArtKind::SupplyTent, "data/art/armies/aef/structures/aef_supplytent/aef_supplytent.rgm"),
    (UnitArtKind::RepairStation, "data/art/gameplay/resource_points/repair_station/repair_station.rgm"),
    (UnitArtKind::RallyRadioPost, "data/art/gameplay/resource_points/radio_post_sp/radio_post_sp.rgm"),
    (UnitArtKind::GermanPzb39, "data/art/armies/german/weapons/rifle_pzb39_at/rifle_pzb39_at.rgm"),
    (UnitArtKind::OkwStg44Infrared, "data/art/armies/west_german/weapons/smg_mp44_infrared/smg_mp44_infrared.rgm"),
    (UnitArtKind::UsfScopedGarand, "data/art/armies/aef/weapons/rifle_m1_garand_scope/rifle_m1_garand_scope.rgm"),
];

/// The emplacement pit drawn around a field defense's gun: the Bofors stands in
/// `pit_small`, the 17-pounder in `pit_large` (both with their camo nets).
pub fn emplacement_pit_art(kind: poz2_sim::FieldDefenseKind) -> Option<UnitArtKind> {
    match kind {
        poz2_sim::FieldDefenseKind::Bofors => Some(UnitArtKind::BritishPitSmall),
        poz2_sim::FieldDefenseKind::SeventeenPounder => Some(UnitArtKind::BritishPitLarge),
        _ => None,
    }
}

/// Truth of one `.rgo` condition on an undamaged structure: `damage_state` is `green`,
/// the physics debug view is off, and any upgrade machine (`upgrade_state` of the Forward
/// Assembly's flag) is in its stock `off` state.
fn healthy_condition_truth(c: &poz2_art::RgoCondition) -> bool {
    let state = c.state.as_deref().unwrap_or("").to_ascii_lowercase();
    if c.machine.eq_ignore_ascii_case("damage_state") {
        return matches!(state.as_str(), "green" | "healthy");
    }
    if c.machine.starts_with('_') {
        return false;
    }
    matches!(state.as_str(), "off" | "false" | "default" | "0" | "")
}

/// Whether one `.rgo` mesh set shows on a healthy structure. Conditions on one machine are
/// alternatives, different machines must all agree (as [`ToggleCtx::set_visible`]).
fn healthy_set_visible(conds: &[poz2_art::RgoCondition]) -> bool {
    let mut machines: Vec<&str> = conds.iter().map(|c| c.machine.as_str()).collect();
    machines.sort_unstable();
    machines.dedup();
    machines.into_iter().all(|m| {
        let mine: Vec<&poz2_art::RgoCondition> = conds.iter().filter(|c| c.machine == m).collect();
        let positives: Vec<&&poz2_art::RgoCondition> = mine.iter().filter(|c| !c.negate).collect();
        let pos_ok = positives.is_empty() || positives.iter().any(|c| healthy_condition_truth(c));
        let neg_ok = mine.iter().filter(|c| c.negate).all(|c| !healthy_condition_truth(c));
        pos_ok && neg_ok
    })
}

/// Whether strip `name` of a retail structure shows in its healthy state: a strip no mesh
/// set names always shows; one the sets name shows while any of its sets does. Damaged
/// crates, debris and the Forward Assembly's upgrade flag stay hidden.
pub(crate) fn healthy_structure_strip_visible(name: &str, sets: &[poz2_art::RgoMeshSet]) -> bool {
    let mut named = false;
    for set in sets {
        if set.strips.iter().any(|s| s.eq_ignore_ascii_case(name)) {
            named = true;
            if healthy_set_visible(&set.conditions) {
                return true;
            }
        }
    }
    !named
}

/// Parse a retail structure in its healthy look ([`healthy_structure_strip_visible`]).
pub(crate) fn parse_healthy_structure_rgm(
    bytes: &[u8],
    sets: &[poz2_art::RgoMeshSet],
) -> poz2_art::Result<RgmModel> {
    if sets.is_empty() {
        return RgmModel::parse(bytes);
    }
    RgmModel::parse_with_strip_filter(bytes, |n| healthy_structure_strip_visible(n, sets))
}

/// BUG-247: the retail upgrade that fits the Firefly's Tulip rockets
/// (`attrib/upgrade/british/items/firefly_tulip_rocket`, 30 munitions). Its action sets
/// the animator state [`TULIP_UPGRADE_MACHINE`] `on`. [`tulip_installed`] reads the sim's
/// own flag; the stem stays here for the model tests that fit it.
#[cfg(test)]
pub const FIREFLY_TULIP_UPGRADE: &str = poz2_sim::abilities::firefly_tulips::FIREFLY_TULIP_UPGRADE;
/// The animator machine `sherman_firefly.rgo` reads for its `tulip_rack`,
/// `tulip_rocket_left` and `tulip_rocket_right` mesh sets.
pub const TULIP_UPGRADE_MACHINE: &str = "tulip_upgrade";

/// Whether `sq` has the Tulip rockets fitted: the sim's `Squad::has_tulip_rockets` (the
/// 30-munition, 10 s `firefly_tulip_rocket` upgrade finished, BUG-247).
/// [`render_visual_states`] then sets `tulip_upgrade = on` and the `.rgo` toggles show
/// `geo_tulip_rack`, `geo_tulip_left` and `geo_tulip_right`.
pub fn tulip_installed(sq: &poz2_sim::Squad) -> bool {
    sq.has_tulip_rockets()
}

/// BUG-247: decide the Firefly's `tulip_upgrade` machine for the `.rgo` toggles. The
/// stock squad's retail profile never names it (the upgrade comes from a commander
/// unlock), so the toggle read it as unknown and drew the Tulips on every Firefly. A state
/// the sim already set is kept.
pub fn apply_tulip_state(vs: &mut poz2_sim::SquadVisualStates, tulip_installed: bool) {
    if vs
        .animator_states
        .iter()
        .any(|a| a.machine.eq_ignore_ascii_case(TULIP_UPGRADE_MACHINE))
    {
        return;
    }
    vs.animator_states.push(poz2_sim::AnimatorState {
        machine: TULIP_UPGRADE_MACHINE.to_string(),
        state: if tulip_installed { "on" } else { "off" }.to_string(),
    });
}

/// Parse a vehicle hull, leaving out what [`parse_deployed_rgm`] does plus every strip
/// `drop` names, with toggle and wheel strips split into their own parts.
pub(crate) fn parse_vehicle_rgm(
    bytes: &[u8],
    drop: impl Fn(&str) -> bool,
    sets: &[poz2_art::RgoMeshSet],
) -> poz2_art::Result<RgmModel> {
    let names = std::cell::RefCell::new(Vec::<String>::new());
    let _ = RgmModel::parse_with_strip_filter(bytes, |n| {
        names.borrow_mut().push(n.to_string());
        false
    });
    let names = names.into_inner();
    let keys = vehicle_strip_split_keys(&names, sets);
    let mut model = RgmModel::parse_with_strip_split(
        bytes,
        |n| !is_hidden_state_strip(n, &names) && !drop(n),
        |n| keys.get(&n.to_ascii_lowercase()).cloned(),
    )?;
    model.submeshes.retain(|s| !is_wreck_material(&s.material_name));
    crate::vehicle_meshes::name_unmerged_toggle_parts(&mut model, &keys);
    seat_turret_pieces(&mut model);
    Ok(model)
}

/// Retail pintle MG models a vehicle `.abp` may hang on its gunner bone, and the kind
/// each one is.
pub(crate) const PINTLE_GUN_MODELS: &[(&str, poz2_sim::PintleVisualKind)] = &[
    ("gunner_turret", poz2_sim::PintleVisualKind::Mg42),
    ("gunner_pintle", poz2_sim::PintleVisualKind::Mg42),
    ("gunner_pintle_rear", poz2_sim::PintleVisualKind::Mg42),
    ("pintle_mg34", poz2_sim::PintleVisualKind::Mg34),
    ("pintle_aef_m2hb50cal", poz2_sim::PintleVisualKind::Cal50),
    ("pintle_m2hb50cal", poz2_sim::PintleVisualKind::Cal50),
    ("pintle_dshk38", poz2_sim::PintleVisualKind::Dshk),
    ("pintle_m1919a4", poz2_sim::PintleVisualKind::Browning30),
    ("pintle_vickers_k_lmg", poz2_sim::PintleVisualKind::VickersK),
];

pub(crate) fn pintle_model_kind(model: &str) -> Option<poz2_sim::PintleVisualKind> {
    PINTLE_GUN_MODELS
        .iter()
        .find(|(m, _)| m.eq_ignore_ascii_case(model))
        .map(|(_, k)| *k)
}

pub(crate) fn pintle_model_rgm(model: &str) -> String {
    // The Sd.Kfz. 251's `gunner_pintle_rear.rgm` is a rig without a readable mesh; its gun
    // is the front `gunner_pintle`'s, hung on the rear bone (`pintle_mount_bone`).
    let model = model.strip_suffix("_rear").unwrap_or(model);
    format!("data/art/armies/common/vehicles/crew/{model}/{model}.rgm")
}

/// The vehicle bone a pintle model hangs on, where it is not the gun rig's own root.
fn pintle_mount_bone(model: &str) -> Option<&'static str> {
    (model == "gunner_pintle_rear").then_some("pintle_rear_base_gunner")
}

/// Model names (last path piece, lowercase) the retail `.abp` next to `rgm_path` names
/// in its `model = "..."` lines.
pub(crate) fn abp_model_names(vfs: &Vfs, rgm_path: &str) -> Vec<String> {
    let Some(stem) = rgm_path.strip_suffix(".rgm") else {
        return Vec::new();
    };
    let Ok(bytes) = vfs.read(&format!("{stem}.abp")) else {
        return Vec::new();
    };
    abp_model_names_in(&String::from_utf8_lossy(&bytes))
}

pub(crate) fn abp_model_names_in(text: &str) -> Vec<String> {
    // `model = { "hull", "..\\..\\common\\vehicles\\crew\\gunner_turret\\gunner_turret", }`,
    // one quoted path per line; older files put a single path on the `model =` line.
    let mut out = Vec::new();
    let mut in_block = false;
    for line in text.lines() {
        let t = line.trim();
        let quoted = if in_block {
            if t.starts_with('}') {
                in_block = false;
                continue;
            }
            t
        } else {
            let Some(rest) = t.strip_prefix("model").map(str::trim_start) else {
                continue;
            };
            let Some(rest) = rest.strip_prefix('=') else {
                continue;
            };
            let rest = rest.trim();
            if rest.is_empty() || rest.starts_with('{') {
                in_block = !rest.contains('}');
            }
            rest
        };
        for (i, piece) in quoted.split('"').enumerate() {
            if i % 2 == 0 {
                continue;
            }
            let name = piece.replace('\\', "/");
            let name = name.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_ascii_lowercase();
            if !name.is_empty() {
                out.push(name);
            }
        }
    }
    out
}

/// Puts what an upgrade hangs on the turret onto the turret: the plates round the Panzer IV's,
/// the Firefly's rockets. Their strips are named for the upgrade and hold pieces of the hull
/// too, so the parser takes the lot for hull, and the turret turned inside its own skirts. The
/// bone each piece is bound to tells them apart.
fn seat_turret_pieces(model: &mut RgmModel) {
    let Some(pivot) = model.submeshes.iter().find(|s| s.part_kind == MeshPartKind::Turret).map(|s| s.pivot) else {
        return;
    };
    let on_turret: std::collections::HashSet<String> = (0..model.bones.len())
        .filter(|&i| bone_rides_turret(&model.bones, i))
        .map(|i| model.bones[i].name.to_ascii_lowercase())
        .collect();
    let mut seated = Vec::new();
    for sub in &mut model.submeshes {
        if sub.part_kind != MeshPartKind::Body || !sub.name.starts_with("rgo:") {
            continue;
        }
        let rides = |v: u32| {
            let (Some(joints), Some(weights)) = (sub.joint_indices.get(v as usize), sub.joint_weights.get(v as usize))
            else {
                return false;
            };
            let most = (0..4).max_by(|&a, &b| weights[a].total_cmp(&weights[b])).unwrap_or(0);
            let bone = sub.bone_palette.get(joints[most] as usize);
            bone.is_some_and(|b| on_turret.contains(&b.name.to_ascii_lowercase()))
        };
        let (turret, hull): (Vec<&[u32]>, Vec<&[u32]>) = sub.indices.as_chunks::<3>().0.iter().map(|t| t.as_slice()).partition(|t| t.iter().all(|&v| rides(v)));
        if turret.is_empty() {
            continue;
        }
        let mut piece = crate::at_gun::compact_submesh(sub, &turret.concat(), sub.name.clone());
        piece.part_kind = MeshPartKind::Turret;
        piece.pivot = pivot;
        for p in &mut piece.positions {
            *p = (Vec3::from_array(*p) - Vec3::from_array(pivot)).to_array();
        }
        let hull = hull.concat();
        sub.indices = hull;
        seated.push(piece);
    }
    model.submeshes.retain(|s| !s.indices.is_empty());
    model.submeshes.extend(seated);
}

/// Whether bone `i` or one of its ancestors is a turret bone.
fn bone_rides_turret(bones: &[RgmBone], mut i: usize) -> bool {
    for _ in 0..bones.len() {
        if bones[i].name.to_ascii_lowercase().contains("turret") {
            return true;
        }
        let p = bones[i].parent;
        if p < 0 || p as usize >= bones.len() {
            return false;
        }
        i = p as usize;
    }
    false
}

/// Weld the retail pintle MG models a vehicle's `.abp` names onto its gunner bone, as
/// `pintle:<model>` parts (on the turret when the bone rides it). Returns how many
/// models were baked.
pub(crate) fn attach_abp_pintle_guns(vfs: &Vfs, rgm_path: &str, vehicle: &mut RgmModel) -> usize {
    let mut baked = 0;
    let mut seen = std::collections::HashSet::new();
    for model in abp_model_names(vfs, rgm_path) {
        if pintle_model_kind(&model).is_none() || !seen.insert(model.clone()) {
            continue;
        }
        let Ok(bytes) = vfs.read(&pintle_model_rgm(&model)) else {
            continue;
        };
        let Ok(gun) = RgmModel::parse(&bytes) else {
            continue;
        };
        if bake_pintle_part(vehicle, gun, &format!("pintle:{model}"), pintle_mount_bone(&model)) {
            baked += 1;
        }
    }
    baked
}

/// Bake `gun` onto `vehicle` at the gun rig's root bone (`base_gunner_bone`,
/// `pintle_base_gunner`) found by name in the vehicle skeleton.
/// `mount` names another bone to hang it on.
pub(crate) fn bake_pintle_part(
    vehicle: &mut RgmModel,
    gun: RgmModel,
    part_name: &str,
    mount: Option<&str>,
) -> bool {
    if gun.submeshes.is_empty() {
        return false;
    }
    let Some(root) = gun.bones.iter().position(|b| b.parent < 0) else {
        return false;
    };
    let root_name = gun.bones[root].name.clone();
    let own = [root_name.as_str(), "pintle_base_gunner", "base_gunner_bone"];
    let mounts = mount.as_ref().map_or(&own[..], std::slice::from_ref);
    let Some(vi) =
        mounts.iter().find_map(|n| vehicle.bones.iter().position(|b| b.name.eq_ignore_ascii_case(n)))
    else {
        return false;
    };
    let veh_world = bone_world_mats(&vehicle.bones);
    let gun_world = bone_world_mats(&gun.bones);
    let gun_mount_inv = gun_world[root].inverse();
    if !gun_mount_inv.is_finite() {
        return false;
    }
    let xform = veh_world[vi] * gun_mount_inv;
    let turret_pivot = vehicle
        .submeshes
        .iter()
        .find(|s| s.part_kind == MeshPartKind::Turret)
        .map(|s| Vec3::from_array(s.pivot));
    let on_turret = turret_pivot.filter(|_| bone_rides_turret(&vehicle.bones, vi));
    for (key, mat) in gun.materials {
        vehicle.materials.entry(key).or_insert(mat);
    }
    let shift = on_turret.unwrap_or(Vec3::ZERO);
    let mut any = false;
    for mut sub in gun.submeshes {
        if sub.indices.len() < 3 || sub.positions.is_empty() {
            continue;
        }
        let pivot = Vec3::from_array(sub.pivot);
        for p in &mut sub.positions {
            *p = (xform.transform_point3(Vec3::from_array(*p) + pivot) - shift).to_array();
        }
        for n in &mut sub.normals {
            *n = xform.transform_vector3(Vec3::from_array(*n)).normalize_or_zero().to_array();
        }
        sub.name = part_name.to_string();
        sub.part_kind = if on_turret.is_some() {
            MeshPartKind::Turret
        } else {
            MeshPartKind::Body
        };
        sub.pivot = shift.to_array();
        sub.joint_indices.clear();
        sub.joint_weights.clear();
        sub.bone_palette.clear();
        vehicle.submeshes.push(sub);
        any = true;
    }
    any
}

/// Tread belt UV scroll of one track part.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreadScroll {
    /// Lateral centre of the track (model +X is the hull's left side).
    pub side_x: f32,
    /// UV axis the belt runs along (0 = U, 1 = V).
    pub uv_axis: u8,
    /// UV units per metre along the top run going forward (signed).
    pub uv_per_m: f32,
}

/// A spinning wheel part: hub centre and rolling radius in model space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WheelSpin {
    pub center: [f32; 3],
    pub radius: f32,
}

/// Milestone 37 extras of one vehicle part.
#[derive(Debug, Clone, Default)]
pub struct VehiclePartMeta {
    pub toggle: Option<std::sync::Arc<VisualToggle>>,
    pub tread: Option<TreadScroll>,
    pub wheel: Option<WheelSpin>,
    /// M68 BUG-260: a towed gun's traversing barrel / cradle / shield part
    /// ([`crate::at_gun::split_towed_gun_traverse`]) and its traverse axis in model
    /// space; the carriage stays put while this part swings inside the firing cone.
    pub traverse_pivot: Option<[f32; 3]>,
}

/// Where a vehicle's pintle MG fires from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PintleMuzzle {
    pub kind: poz2_sim::PintleVisualKind,
    /// Muzzle in hull model space (turret at rest).
    pub model_pos: Vec3,
    /// Turret ring pivot when the gun rides the turret.
    pub turret_pivot: Option<Vec3>,
}

/// Where a vehicle's main gun fires from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CannonMuzzle {
    /// Tip of the barrel in hull model space (turret at rest).
    pub model_pos: Vec3,
    /// Turret ring pivot when the gun is in a turret.
    pub turret_pivot: Option<Vec3>,
}

impl CannonMuzzle {
    /// The tip in hull space with the turret turned `turret_rel` radians from the hull.
    pub(crate) fn local(&self, turret_rel: f32) -> Vec3 {
        // A gun with no turret part of its own still traverses (a casemate's mantlet).
        let pivot = self.turret_pivot.unwrap_or(Vec3::ZERO);
        pivot + Quat::from_rotation_y(turret_rel) * (self.model_pos - pivot)
    }
}

/// A vehicle's turret without its gun.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurretShape {
    /// The ring's centre in hull model space.
    pub pivot: Vec3,
    /// Its extent round the pivot.
    pub min: Vec3,
    pub max: Vec3,
}

/// The turret of a hull; `None` for a hull whose gun sits in the hull itself.
pub(crate) fn turret_shape_of(subs: &[RgmSubmesh]) -> Option<TurretShape> {
    let turret = || subs.iter().filter(|s| s.part_kind == MeshPartKind::Turret && !s.name.contains(':'));
    let pivot = Vec3::from_array(turret().next()?.pivot);
    let (min, max) = turret()
        .flat_map(|s| {
            let off = Vec3::from_array(s.pivot) - pivot;
            used_vertices(s).into_iter().map(move |i| Vec3::from_array(s.positions[i]) + off)
        })
        .fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| (lo.min(p), hi.max(p)));
    (min.x <= max.x).then_some(TurretShape { pivot, min, max })
}

/// The front of the barrel parts of a hull.
pub(crate) fn cannon_muzzle_of(subs: &[RgmSubmesh]) -> Option<CannonMuzzle> {
    let pts: Vec<Vec3> = subs
        .iter()
        .filter(|s| s.part_kind == MeshPartKind::Barrel && !s.name.contains(':'))
        .flat_map(|s| {
            let pivot = Vec3::from_array(s.pivot);
            used_vertices(s).into_iter().map(move |i| Vec3::from_array(s.positions[i]) + pivot)
        })
        .collect();
    let max_z = pts.iter().map(|p| p.z).reduce(f32::max)?;
    let front: Vec<Vec3> = pts.into_iter().filter(|p| p.z >= max_z - 0.05).collect();
    Some(CannonMuzzle {
        model_pos: front.iter().copied().sum::<Vec3>() / front.len() as f32,
        turret_pivot: subs.iter().find(|s| s.part_kind == MeshPartKind::Turret).map(|s| Vec3::from_array(s.pivot)),
    })
}

/// Whether a part of a rifle's model is the rifle-grenade cup, which no soldier is drawn with.
fn is_grenade_cup(sub: &RgmSubmesh) -> bool {
    // data-driven-ok: a part of a model has no other mark than its name
    [&sub.name, &sub.group_name].iter().any(|n| n.to_ascii_lowercase().contains("launcher"))
}

/// How deep (m) the slice at the front of a handheld is that counts as the end of its barrel.
const HELD_MUZZLE_SLICE_M: f32 = 0.02;

/// #79: the front of a handheld's barrel in the space of the soldier's `rifle_bone`, along whose
/// +X it runs ([`HeldRig`]): the middle of its foremost vertices.
pub(crate) fn held_muzzle_of(rig: &HeldRig, subs: &[RgmSubmesh]) -> Option<Vec3> {
    let mut pts: Vec<Vec3> = Vec::new();
    for s in subs.iter().filter(|s| !is_grenade_cup(s)) {
        if s.joint_indices.len() != s.positions.len() || s.joint_weights.len() != s.positions.len() {
            continue;
        }
        for i in used_vertices(s) {
            let on = (0..4).max_by(|&a, &b| s.joint_weights[i][a].total_cmp(&s.joint_weights[i][b]));
            let Some(bone) = on.and_then(|k| s.bone_palette.get(s.joint_indices[i][k] as usize)) else { continue };
            if let (HeldJoint::Hands, rel) = rig.bind(&bone.name) {
                let bind = rel * Mat4::from_cols_array_2d(&bone.inv_bind_cols);
                pts.push(bind.transform_point3(Vec3::from_array(s.positions[i])));
            }
        }
    }
    let front = pts.iter().map(|p| p.x).reduce(f32::max)?;
    pts.retain(|p| p.x >= front - HELD_MUZZLE_SLICE_M);
    Some(pts.iter().copied().sum::<Vec3>() / pts.len() as f32)
}

/// The barrel tips of the Quad .50 the M5's model carries, by the markers retail's own muzzle
/// flashes hang on: left and right in turn, upper and lower. Empty for any other model.
pub(crate) fn quad_muzzles_of(model: &RgmModel) -> Vec<CannonMuzzle> {
    const BARRELS: [&str; 4] = [
        "markers_htrck_q50cal_l01",
        "markers_htrck_q50cal_r02",
        "markers_htrck_q50cal_l02",
        "markers_htrck_q50cal_r01",
    ];
    let worlds = bone_world_mats(&model.bones);
    let turret_pivot =
        model.submeshes.iter().find(|s| s.part_kind == MeshPartKind::Turret).map(|s| Vec3::from_array(s.pivot));
    BARRELS
        .iter()
        .filter_map(|name| {
            let m = model.markers.iter().find(|m| m.name.eq_ignore_ascii_case(name))?;
            let bone = bone_mat(&model.bones, &worlds, &m.parent).unwrap_or(Mat4::IDENTITY);
            Some(CannonMuzzle { model_pos: bone.transform_point3(Vec3::from_array(m.pos)), turret_pivot })
        })
        .collect()
}

/// Whether a part material is a healthy tread belt.
pub(crate) fn is_tread_material(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.contains("tread") && !["critic", "wreck", "wreak", "orphan", "damage"].iter().any(|k| l.contains(k))
}

fn used_vertices(sub: &RgmSubmesh) -> Vec<usize> {
    let mut v: Vec<usize> = sub
        .indices
        .iter()
        .map(|&i| i as usize)
        .filter(|&i| i < sub.positions.len())
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// The belt scroll of a tread part: which UV axis runs along the top run and how many
/// UV units it advances per metre. Read per triangle on the flat top run, so it holds
/// whether the belt is one long UV strip or repeats a link tile.
pub(crate) fn tread_scroll_of(sub: &RgmSubmesh) -> Option<TreadScroll> {
    if sub.uvs.len() != sub.positions.len() {
        return None;
    }
    let used = used_vertices(sub);
    if used.len() < 8 {
        return None;
    }
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    let mut side = 0.0f32;
    for &i in &used {
        let p = sub.positions[i];
        lo = lo.min(p[1]);
        hi = hi.max(p[1]);
        side += p[0];
    }
    let side_x = side / used.len() as f32 + sub.pivot[0];
    let cut = lo + (hi - lo) * 0.7;
    let mut grads: [Vec<f32>; 2] = [Vec::new(), Vec::new()];
    for tri in sub.indices.as_chunks::<3>().0 {
        let ix = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        if ix.iter().any(|&i| i >= sub.positions.len()) {
            continue;
        }
        let p = ix.map(|i| Vec3::from_array(sub.positions[i]));
        if p.iter().any(|q| q.y < cut) {
            continue;
        }
        let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
        let n = e1.cross(e2);
        if n.length_squared() < 1e-10 || n.normalize().y.abs() < 0.7 {
            continue;
        }
        let det = e1.x * e2.z - e2.x * e1.z;
        if det.abs() < 1e-6 {
            continue;
        }
        for (axis, grad) in grads.iter_mut().enumerate() {
            let d1 = sub.uvs[ix[1]][axis] - sub.uvs[ix[0]][axis];
            let d2 = sub.uvs[ix[2]][axis] - sub.uvs[ix[0]][axis];
            // Gradient (g_x, g_z) with e.x * g_x + e.z * g_z = d for both edges.
            let gz = (e1.x * d2 - e2.x * d1) / det;
            grad.push(gz);
        }
    }
    let median = |v: &mut Vec<f32>| -> Option<f32> {
        if v.len() < 4 {
            return None;
        }
        v.sort_by(f32::total_cmp);
        Some(v[v.len() / 2])
    };
    let mut best: Option<(u8, f32)> = None;
    for axis in 0..2u8 {
        let g = &mut grads[axis as usize];
        let Some(m) = median(g) else {
            continue;
        };
        let agree = g.iter().filter(|x| x.signum() == m.signum() && x.abs() > 0.25 * m.abs()).count();
        if m.abs() < 0.05 || (agree as f32) < 0.6 * g.len() as f32 {
            continue;
        }
        if best.is_none_or(|(_, b)| m.abs() > b.abs()) {
            best = Some((axis, m));
        }
    }
    let (uv_axis, uv_per_m) = best?;
    Some(TreadScroll {
        side_x,
        uv_axis,
        uv_per_m,
    })
}

/// Hub centre and radius of a wheel part, if it is a plausible ground wheel.
pub(crate) fn wheel_spin_of(sub: &RgmSubmesh) -> Option<WheelSpin> {
    let used = used_vertices(sub);
    if used.len() < 8 {
        return None;
    }
    let pivot = Vec3::from_array(sub.pivot);
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for &i in &used {
        let p = Vec3::from_array(sub.positions[i]) + pivot;
        lo = lo.min(p);
        hi = hi.max(p);
    }
    let size = hi - lo;
    let radius = 0.25 * (size.y + size.z);
    // Both wheels of an axle may share one strip, so only the side view must be round.
    if !(0.12..=0.9).contains(&radius) || (size.y - size.z).abs() > 0.35 * size.y.max(size.z) || lo.y > 0.45 {
        return None;
    }
    Some(WheelSpin {
        center: ((lo + hi) * 0.5).to_array(),
        radius,
    })
}

/// Milestone 37 extras of one parsed vehicle part.
pub(crate) fn vehicle_part_meta(
    sub: &RgmSubmesh,
    sets: &[poz2_art::RgoMeshSet],
    baked_pintles: &[poz2_sim::PintleVisualKind],
) -> VehiclePartMeta {
    let mut meta = VehiclePartMeta::default();
    if let Some(keys) = sub.name.strip_prefix("rgo:") {
        let chosen: Vec<Vec<poz2_art::RgoCondition>> = keys
            .split('+')
            .filter_map(|k| sets.iter().find(|s| s.name == k))
            .map(|s| s.conditions.clone())
            .collect();
        if !chosen.is_empty() {
            let tag = toggle_tag(&chosen.concat());
            let defaults = crate::vehicle_meshes::defaults_for(sets, &chosen);
            meta.toggle = Some(std::sync::Arc::new(VisualToggle::Sets { tag, sets: chosen, defaults }));
        }
    } else if let Some(model) = sub.name.strip_prefix("pintle:") {
        if let Some(kind) = pintle_model_kind(model) {
            let first = baked_pintles.first() == Some(&kind);
            meta.toggle = Some(std::sync::Arc::new(VisualToggle::PintleGun {
                kind,
                fallback: first.then(|| baked_pintles.to_vec()),
            }));
        }
    } else if sub.name.starts_with("wheel:") && sub.part_kind == MeshPartKind::Body {
        meta.wheel = wheel_spin_of(sub);
    }
    if sub.part_kind == MeshPartKind::Body && is_tread_material(&sub.material_name) {
        meta.tread = tread_scroll_of(sub);
    }
    if sub.name.starts_with(crate::at_gun::AT_GUN_TRAVERSE_PART_PREFIX) {
        meta.traverse_pivot = Some(sub.pivot);
    }
    meta
}

/// Pintle kinds baked on a model, in part order (the first one is the fallback).
pub(crate) fn baked_pintle_kinds(subs: &[RgmSubmesh]) -> Vec<poz2_sim::PintleVisualKind> {
    let mut out = Vec::new();
    for s in subs {
        if let Some(k) = s.name.strip_prefix("pintle:").and_then(pintle_model_kind)
            && !out.contains(&k) {
                out.push(k);
            }
    }
    out
}

/// Muzzle of each baked pintle gun: the front of its mesh.
pub(crate) fn pintle_muzzles_of(subs: &[RgmSubmesh]) -> Vec<PintleMuzzle> {
    let mut out: Vec<PintleMuzzle> = Vec::new();
    for s in subs {
        let Some(kind) = s.name.strip_prefix("pintle:").and_then(pintle_model_kind) else {
            continue;
        };
        let pivot = Vec3::from_array(s.pivot);
        let pts: Vec<Vec3> = used_vertices(s)
            .into_iter()
            .map(|i| Vec3::from_array(s.positions[i]) + pivot)
            .collect();
        let Some(max_z) = pts.iter().map(|p| p.z).reduce(f32::max) else {
            continue;
        };
        let front: Vec<Vec3> = pts.iter().copied().filter(|p| p.z >= max_z - 0.05).collect();
        let muzzle = front.iter().copied().sum::<Vec3>() / front.len().max(1) as f32;
        let turret_pivot = (s.part_kind == MeshPartKind::Turret).then_some(pivot);
        match out.iter_mut().find(|m| m.kind == kind) {
            Some(m) if m.model_pos.z >= muzzle.z => {}
            Some(m) => {
                m.model_pos = muzzle;
                m.turret_pivot = turret_pivot;
            }
            None => out.push(PintleMuzzle {
                kind,
                model_pos: muzzle,
                turret_pivot,
            }),
        }
    }
    out
}

/// Model-space position of a pintle muzzle with the turret turned `turret_rel` radians
/// from the hull.
pub(crate) fn pintle_muzzle_local(m: &PintleMuzzle, turret_rel: f32) -> Vec3 {
    match m.turret_pivot {
        Some(pivot) => pivot + Quat::from_rotation_y(turret_rel) * (m.model_pos - pivot),
        None => m.model_pos,
    }
}

/// UV offset after a tread on the side at `side_x` moved for `dt` seconds with the hull
/// at forward speed `v` (m/s, negative reversing) and yaw rate `omega` (rad/s): the belt
/// runs at `v - omega * side_x` relative to the ground. Wrapped into `0..1`.
pub(crate) fn tread_uv_advance(offset: f32, scroll: &TreadScroll, v: f32, omega: f32, dt: f32) -> f32 {
    let belt = v - omega * scroll.side_x;
    (offset - scroll.uv_per_m * belt * dt).rem_euclid(1.0)
}

/// Wheel roll angle (about the hull's +X axis) after `dt` seconds at forward speed `v`
/// and yaw rate `omega`.
pub(crate) fn wheel_roll_advance(angle: f32, wheel: &WheelSpin, v: f32, omega: f32, dt: f32) -> f32 {
    let ground = v - omega * wheel.center[0];
    (angle + ground / wheel.radius.max(0.05) * dt).rem_euclid(std::f32::consts::TAU)
}

impl UnitArtKind {
    /// The weapon a soldier of this body holds when the squad hands him no slot weapon:
    /// the line weapon behind a weapon-package body (`GermanGrenadierLmg` -> Kar 98k).
    pub fn base_rifle_for_infantry(self) -> Option<Self> {
        Some(match self {
            Self::SovietGuards | Self::SovietGuardsDp28 | Self::SovietDp28Squad => Self::SovietRifle,
            Self::SovietPtrsPenal => Self::SovietSvt,
            Self::SovietEngineerFlame | Self::SovietEngineerSweep => Self::SovietRifle,
            Self::GermanPioneerFlame | Self::GermanPioneerSweep => Self::GermanMp40,
            Self::GermanGrenadierLmg => Self::GermanRifle,
            Self::GermanPanzerSchreck => Self::GermanStg44,
            Self::UsfRifleBar | Self::UsfRifleBazooka => Self::UsfRifle,
            Self::UsfRearBazooka | Self::UsfRearFlame | Self::UsfRearSweep => Self::UsfCarbine,
            Self::UsfParatrooperLmg => Self::UsfCarbine,
            Self::OkwSturmSchreck | Self::OkwSturmFlame | Self::OkwSturmSweep => Self::OkwStg44,
            Self::OkwOberMg34 | Self::OkwVolksStg => Self::OkwRifle,
            Self::BritishSectionBren | Self::BritishSectionPiat => Self::BritishRifle,
            Self::BritishEngineerFlame | Self::BritishEngineerSweep => Self::BritishSten,
            other => return other.rifle_for_infantry(),
        })
    }
}

/// Handheld model of a retail slot weapon stem (`guard_troop_ptrs_41_mp`,
/// `grenadier_mg42lmg_mp`, `m9_bazooka_mp`, `minesweeper`) for a soldier of
/// `faction_code`.
///
/// The model is the one the game's files show for it ([`crate::art_table`]); its name decides
/// where they say nothing, and between two armies' kinds of one model.
pub(crate) fn handheld_kind_for_stem(faction_code: &str, stem: &str) -> Option<UnitArtKind> {
    crate::art_table::active().held(stem, handheld_kind_by_name(faction_code, stem))
}

/// What the name of slot weapon `stem` suggests.
fn handheld_kind_by_name(faction_code: &str, stem: &str) -> Option<UnitArtKind> {
    let s = stem.to_ascii_lowercase();
    let f = ArtFaction::from_code(faction_code);
    let has = |k: &str| s.contains(k);
    let word_bar = s
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w == "bar" || w == "m1918");
    Some(if has("sweep") || has("detector") {
        UnitArtKind::MineDetector
    } else if has("flame") || has("roks") {
        match f {
            ArtFaction::Soviet => UnitArtKind::SovietFlamethrower,
            ArtFaction::German => UnitArtKind::GermanFlamethrower,
            ArtFaction::Aef => UnitArtKind::UsfFlamethrower,
            ArtFaction::Okw => UnitArtKind::OkwFlamethrower,
            ArtFaction::British => UnitArtKind::BritishFlamethrower,
        }
    } else if has("ptrs") {
        UnitArtKind::SovietPtrs
    } else if has("dp-28") || has("dp28") || has("dp_28") {
        UnitArtKind::SovietDp28
    } else if has("ppsh") {
        UnitArtKind::SovietPpsh
    } else if has("svt") {
        UnitArtKind::SovietSvt
    } else if has("schreck") {
        if f == ArtFaction::Okw {
            UnitArtKind::OkwPanzerschreck
        } else {
            UnitArtKind::GermanPanzerschreck
        }
    } else if has("mg42") || has("lmg42") || has("lmg_42") {
        UnitArtKind::GermanMg42
    } else if has("mg34") || has("lmg34") {
        UnitArtKind::OkwMg34
    } else if has("mp44") || has("stg44") || has("stg_44") || has("stg-44") {
        if f == ArtFaction::Okw {
            UnitArtKind::OkwStg44
        } else {
            UnitArtKind::GermanStg44
        }
    } else if has("g43") {
        UnitArtKind::GermanSniperRifle
    } else if has("fg42") || has("gewehr_42") {
        UnitArtKind::OkwFg42
    } else if has("mp40") {
        UnitArtKind::GermanMp40
    } else if has("bazooka") {
        UnitArtKind::UsfBazooka
    } else if has("m1919") || has("30cal_lmg") {
        UnitArtKind::UsfM1919
    } else if word_bar || has("browning_automatic") {
        UnitArtKind::UsfBar
    } else if has("thompson") {
        UnitArtKind::UsfThompson
    } else if has("carbine") {
        UnitArtKind::UsfCarbine
    } else if has("vickers") {
        UnitArtKind::BritishVickersK
    } else if has("bren") {
        UnitArtKind::BritishBren
    } else if has("piat") {
        UnitArtKind::BritishPiat
    } else if has("boys_at") {
        UnitArtKind::BritishBoysRifle
    } else if has("sten") {
        UnitArtKind::BritishSten
    } else {
        return None;
    })
}

/// The weapon soldier `slot` of a squad drawn as `body` holds: the slot weapon the sim
/// hands him (`SquadVisualStates::held_slot_weapons`, carriers first), else the body's
/// line weapon.
pub(crate) fn held_weapon_for_slot(
    faction_code: &str,
    body: UnitArtKind,
    held_slot_weapons: &[String],
    slot: usize,
) -> Option<UnitArtKind> {
    held_slot_weapons
        .get(slot)
        .and_then(|stem| handheld_kind_for_stem(faction_code, stem))
        .or_else(|| body.base_rifle_for_infantry())
}

/// M80: whether soldier `slot` of `sq` is a machine gun's gunner: the man who carries the
/// packed gun on the move and sits behind it once it is down. His hands are on the gun.
pub(crate) fn mans_the_machine_gun(sq: &poz2_sim::Squad, slot: usize) -> bool {
    sq.role == SquadRole::MachineGun && slot == 0
}

/// M80: the weapon in the hands of soldier `slot` of squad `sq`, drawn as `body`.
///
/// A machine gun's gunner holds no rifle: the gun model rides his slot while the crew
/// walks (`crew_gun_local_offset` in `main.rs`), and he was drawn with the crew's line
/// rifle in his hands as well, the rifle sticking through the gun he carried. Everyone
/// else holds his slot weapon ([`held_weapon_for_slot`]), or the body's own weapon when
/// the sim reports none (`held_slot_weapons` empty).
pub(crate) fn held_weapon_for_member(
    faction_code: &str,
    body: UnitArtKind,
    sq: &poz2_sim::Squad,
    held_slot_weapons: &[String],
    slot: usize,
) -> Option<UnitArtKind> {
    if mans_the_machine_gun(sq, slot) {
        return None;
    }
    if held_slot_weapons.is_empty() {
        return body.rifle_for_infantry();
    }
    held_weapon_for_slot(faction_code, body, held_slot_weapons, slot)
}

// ---------------------------------------------------------------------------------------
// Milestone 55 (BUG-099): real skinned retail soldiers at garrison windows.
// ---------------------------------------------------------------------------------------

/// Rest-pose height (m) of a retail soldier's chest (`metarig_spine3`) over his feet.
pub const GARRISON_SOLDIER_CHEST_M: f32 = 1.3;
/// Forward lean (rad, about 12°) of a window soldier over the sill.
pub const GARRISON_SOLDIER_LEAN_RAD: f32 = 0.21;

/// What a garrison window draws for one soldier: his retail skinned body and the weapon
/// in his hands (the slot weapon the sim hands him, else the body's line weapon).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GarrisonWindowRig {
    pub body: UnitArtKind,
    pub weapon: Option<UnitArtKind>,
}

/// The window rig for soldier `slot` of `sq` ([`UnitArtKind::for_squad_unit`] and
/// [`held_weapon_for_slot`]). `held_slot_weapons` is the squad's
/// `SquadVisualStates::held_slot_weapons` (empty: the body's own weapon).
pub fn garrison_window_rig(
    faction_code: &str,
    sq: &poz2_sim::Squad,
    held_slot_weapons: &[String],
    slot: usize,
) -> GarrisonWindowRig {
    let body = UnitArtKind::for_squad_unit(faction_code, sq);
    let weapon = held_weapon_for_member(faction_code, body, sq, held_slot_weapons, slot);
    GarrisonWindowRig { body, weapon }
}

/// Local transform of a skinned window soldier under a window figure root (the root
/// `main.rs` places with `garrison_figure_pose`: at chest height, just inside the window opening (BUG-171),
/// facing out along `+Z`). The body leans [`GARRISON_SOLDIER_LEAN_RAD`] (plus `lean` x 0.1
/// rad while firing) about his chest, so the chest sits on the root and his hips and
/// legs drop back behind the wall and the sill.
pub fn garrison_window_body_transform(lean: f32) -> Transform {
    let tilt = Quat::from_rotation_x(GARRISON_SOLDIER_LEAN_RAD + 0.1 * lean.clamp(0.0, 1.0));
    let chest = Vec3::Y * GARRISON_SOLDIER_CHEST_M;
    Transform::from_translation(-(tilt * chest)).with_rotation(tilt)
}

/// Spawn the retail skinned soldier of `rig` as a child of the window figure `root`:
/// skeleton, skinned body and the handheld on his rifle bone, animated by
/// `animate_soldier_skeletons` in the garrison stance (`anim::garrison_window_clip`).
/// Returns the soldier's member node, or `None` when the library has no skinned body
/// for `rig.body` (no install): keep the primitive figure then.
pub fn spawn_garrison_window_soldier(
    commands: &mut Commands,
    root: Entity,
    squad_id: poz2_sim::SquadId,
    slot: usize,
    rig: GarrisonWindowRig,
    lean: f32,
    unit_lib: &UnitRenderLibrary,
) -> Option<Entity> {
    if !unit_lib.skeletons.contains_key(&rig.body) {
        return None;
    }
    let member = commands
        .spawn((garrison_window_body_transform(lean), Visibility::Inherited))
        .id();
    if !crate::anim::spawn_skinned_soldier_parts(commands, member, squad_id, slot, rig.body, unit_lib) {
        commands.entity(member).despawn();
        return None;
    }
    commands.entity(root).add_child(member);
    Some(member)
}

// ---------------------------------------------------------------------------------------
// Milestone 55 (BUG-097): retail explosion, rocket and tracer FX textures.
// ---------------------------------------------------------------------------------------

/// One layer of a blast, rocket or tracer the client draws with a retail `fx/textures`
/// sprite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExplosionFxLayer {
    /// Rolling fireball core.
    Fireball,
    /// Short white-hot flash at detonation.
    Flash,
    /// Dirt and soil thrown up by a ground burst.
    DirtBlast,
    /// M87: the crumbs and grit in that cloud, sharp-edged.
    SoilSpray,
    /// Powder thrown up by a burst on snow.
    SnowBlast,
    /// Dark smoke cloud left by the blast.
    SmokeCloud,
    /// Glowing sparks and embers.
    Sparks,
    /// Ground shockwave ring.
    Shockwave,
    /// Rocket exhaust flame.
    RocketFlame,
    /// Rocket smoke trail.
    RocketTrail,
    /// Small-arms and MG tracer streak.
    Tracer,
    /// Shell trail of a tank or AT round.
    ShellTrail,
    /// Gun muzzle flash.
    MuzzleFlash,
    /// BUG-139: thick, oily black smoke rolling up from a burning tank hull.
    OilySmoke,
}

impl ExplosionFxLayer {
    pub const ALL: [ExplosionFxLayer; 14] = [
        Self::Fireball,
        Self::Flash,
        Self::DirtBlast,
        Self::SoilSpray,
        Self::SnowBlast,
        Self::SmokeCloud,
        Self::Sparks,
        Self::Shockwave,
        Self::RocketFlame,
        Self::RocketTrail,
        Self::Tracer,
        Self::ShellTrail,
        Self::MuzzleFlash,
        Self::OilySmoke,
    ];

    /// Retail `ArtHigh.sga` sprites, best first (patch 4.0.24336.0).
    pub fn retail_candidates(self) -> &'static [&'static str] {
        match self {
            Self::Fireball => &[
                "data/art/fx/textures/fire/fireball_hires.rgt",
                "data/art/fx/textures/explosions/explosion_set_00/fire.rgt",
                "data/art/fx/textures/explosions/fierysplash_02.rgt",
                "data/art/fx/textures/fire/fireball_anim.rgt",
            ],
            Self::Flash => &[
                "data/art/fx/textures/flashes/sharp_flash.rgt",
                "data/art/fx/textures/bright_flash.rgt",
                "data/art/fx/textures/flash_n_glow.rgt",
            ],
            // M58: `soil_blast_hr` covers 1.9% of its texels (scattered specks), so a
            // ground burst drew almost no dirt; the 1x2 dust-burst sheet is the
            // retail ground-burst cloud.
            Self::DirtBlast => &[
                "data/art/fx/textures/explosions/dust_burst_02.rgt",
                "data/art/fx/textures/soil_n_mud/soil_blast_hr.rgt",
                "data/art/fx/textures/soil_blast.rgt",
                "data/art/fx/textures/debris/dirt_beam.rgt",
            ],
            Self::SoilSpray => &[
                "data/art/fx/textures/soil_blast.rgt",
                "data/art/fx/textures/soil_n_mud/soil_blast_hr.rgt",
            ],
            Self::SnowBlast => &[
                "data/art/fx/textures/snow/snow_blast_thick.rgt",
                "data/art/fx/textures/soil_n_mud/soil_blast_hr.rgt",
            ],
            Self::SmokeCloud => &[
                "data/art/fx/textures/explosions/smoke_cloud_explosion_group_00.rgt",
                "data/art/fx/textures/smoke_clouds/smoke_blast_hires.rgt",
                "data/art/fx/textures/smoke_clouds/smoke_anim_dark.rgt",
            ],
            // M58: `sparks_hires_00` lights 0.2% of its texels (a few pixel-sized
            // specks that vanish once mip-mapped down to a blast's size); the 1x2
            // spark-spray sheet reads at RTS range.
            Self::Sparks => &[
                "data/art/fx/textures/sparks/metal_sharp_sparks_00.rgt",
                "data/art/fx/textures/fire/balls_of_glowiness_00.rgt",
                "data/art/fx/textures/sparks/sparks_hires_00.rgt",
            ],
            Self::Shockwave => &[
                "data/art/fx/textures/flashes/shockring_00.rgt",
                "data/art/fx/textures/explosions/shockwave_hr_00.rgt",
                "data/art/fx/textures/sand_n_dust/shockwave_00.rgt",
            ],
            Self::RocketFlame => &[
                "data/art/fx/textures/rocket_fire.rgt",
                "data/art/fx/textures/rocket_glow2.rgt",
            ],
            // `fire_trails/rocket_trail_00` is a ribbon that repeats along its length, solid at
            // both ends: on a puff of its own it is a block with cut edges. These are clouds.
            Self::RocketTrail => &[
                "data/art/fx/textures/smoke_clouds/smoke_thick_00.rgt",
                "data/art/fx/textures/smoke_clouds/smoke_blast_hires.rgt",
            ],
            Self::Tracer => &[
                "data/art/fx/textures/tracers/rifle_tracer_00.rgt",
                "data/art/fx/textures/tracers/hmg_tracer_00.rgt",
                "data/art/fx/textures/muzzle_tracer.rgt",
            ],
            Self::ShellTrail => &["data/art/fx/textures/shell_trails_00.rgt"],
            Self::MuzzleFlash => &["data/art/fx/textures/muzzle_flashes/75mm_muzzle.rgt"],
            Self::OilySmoke => &[
                "data/art/fx/textures/smoke_clouds/smoke_thick_00.rgt",
                "data/art/fx/textures/smoke_clouds/smoke_blast_hires.rgt",
            ],
        }
    }

    /// Glowing layers draw additively; smoke, dirt and snow blend over the scene.
    pub fn additive(self) -> bool {
        !matches!(
            self,
            Self::DirtBlast | Self::SoilSpray | Self::SnowBlast | Self::SmokeCloud | Self::RocketTrail | Self::OilySmoke
        )
    }

    /// Soft procedural stand-in (64²) used when no install is mounted or every retail
    /// candidate is missing: a radial blob for puffs and flashes, a ring for the
    /// shockwave and a soft streak for tracers and trails, tinted for the layer.
    pub fn procedural_image(self) -> Image {
        const N: usize = 64;
        let tint: [f32; 3] = match self {
            Self::Fireball | Self::RocketFlame | Self::MuzzleFlash => [1.0, 0.62, 0.22],
            Self::Flash => [1.0, 0.95, 0.85],
            Self::Sparks | Self::Tracer => [1.0, 0.8, 0.45],
            Self::DirtBlast | Self::SoilSpray => [0.36, 0.29, 0.21],
            Self::SnowBlast => [0.92, 0.94, 0.97],
            Self::SmokeCloud => [0.2, 0.19, 0.18],
            Self::OilySmoke => [0.08, 0.075, 0.07],
            Self::Shockwave => [0.8, 0.76, 0.68],
            Self::RocketTrail | Self::ShellTrail => [0.7, 0.7, 0.7],
        };
        let mut data = vec![0u8; N * N * 4];
        for y in 0..N {
            for x in 0..N {
                let u = (x as f32 + 0.5) / N as f32 * 2.0 - 1.0;
                let v = (y as f32 + 0.5) / N as f32 * 2.0 - 1.0;
                let r = (u * u + v * v).sqrt();
                let a = match self {
                    Self::Shockwave => (1.0 - ((r - 0.75) / 0.18).powi(2)).max(0.0),
                    Self::Tracer | Self::ShellTrail => {
                        (1.0 - u.abs()).max(0.0).powi(2) * (1.0 - v.abs().powi(4)).max(0.0)
                    }
                    _ => {
                        let t = (1.0 - r).clamp(0.0, 1.0);
                        t * t * (3.0 - 2.0 * t)
                    }
                };
                let i = (y * N + x) * 4;
                for c in 0..3 {
                    data[i + c] = (tint[c] * 255.0).round() as u8;
                }
                data[i + 3] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
        unit_image(N as u32, N as u32, data, TextureFormat::Rgba8UnormSrgb, crate::props::MipMode::Color)
    }
}

/// One decoded FX sprite: the retail file it came from (`None`: procedural), its image
/// and how the image is cut into frames (M58: most retail FX textures are sheets).
pub struct DecodedFxTexture {
    pub source: Option<&'static str>,
    pub image: Image,
    pub layout: FxSheetLayout,
    /// Width over height of one cell.
    pub cell_aspect: f32,
}

/// Let the alpha of every cell run out before its edge, unevenly as a cloud's does, so no
/// puff shows the square it is drawn on.
fn feather_cells(rgba: &mut [u8], width: u32, height: u32, layout: FxSheetLayout) {
    let (w, h) = (width as usize, height as usize);
    let (cell_w, cell_h) = ((w / layout.cols.max(1) as usize).max(1), (h / layout.rows.max(1) as usize).max(1));
    for (i, texel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        let u = ((x % cell_w) as f32 + 0.5) / cell_w as f32 * 2.0 - 1.0;
        let v = ((y % cell_h) as f32 + 0.5) / cell_h as f32 * 2.0 - 1.0;
        let turn = v.atan2(u) + (x / cell_w + 3 * (y / cell_h)) as f32;
        let reach = 0.86 + 0.06 * (turn * 3.0).sin() + 0.05 * (turn * 5.0 + 1.3).sin();
        let t = ((reach - (u * u + v * v).sqrt()) / 0.62).clamp(0.0, 1.0);
        texel[3] = (f32::from(texel[3]) * t * t * (3.0 - 2.0 * t)).round() as u8;
    }
}

/// Decode the first retail candidate of `layer` that `vfs` holds, sRGB with its alpha,
/// mip-mapped and capped at 512² per cell on the GPU, with its sheet layout read off the
/// pixels ([`detect_fx_sheet_layout`]); else the procedural stand-in (one cell).
pub fn decode_explosion_fx_texture(vfs: Option<&Vfs>, layer: ExplosionFxLayer) -> DecodedFxTexture {
    let retail = vfs.and_then(|vfs| {
        layer.retail_candidates().iter().find_map(|&path| {
            let rgt = RgtTexture::parse(&vfs.read(path).ok()?).ok()?;
            if rgt.width == 0 || rgt.height == 0 || !crate::props::texture_is_gpu_safe(&rgt) {
                return None;
            }
            let mut rgba = rgt.decode_rgba8();
            let layout = detect_fx_sheet_layout(&rgba, rgt.width, rgt.height);
            if layer == ExplosionFxLayer::RocketTrail {
                feather_cells(&mut rgba, rgt.width, rgt.height, layout);
            }
            let cell_aspect = layout.cell_aspect(rgt.width, rgt.height);
            let mut img = unit_image(
                rgt.width,
                rgt.height,
                rgba,
                TextureFormat::Rgba8UnormSrgb,
                crate::props::MipMode::Color,
            );
            // Keep each cell up to 512 texels on its long side.
            let cap = 512 * layout.cols.max(layout.rows);
            crate::props::drop_top_mips(&mut img, cap);
            Some(DecodedFxTexture { source: Some(path), image: img, layout, cell_aspect })
        })
    });
    retail.unwrap_or_else(|| DecodedFxTexture {
        source: None,
        image: layer.procedural_image(),
        layout: FxSheetLayout::SINGLE,
        cell_aspect: 1.0,
    })
}

// ---------------------------------------------------------------------------------------
// Milestone 58 (R1): retail FX sprite sheets and flipbooks.
// ---------------------------------------------------------------------------------------

/// Sheets with at least this many cells are flipbooks played over a sprite's life
/// (`fireball_hires` 4x8, `smoke_blast_hires` 4x8, `snow_blast_anim` 4x4); smaller sheets
/// hold variants and each sprite draws one cell (`snow_blast_thick` 1x4, `75mm_muzzle`
/// 1x2, `smoke_thick_00` 2x2, `rifle_tracer_00` 1x8).
pub const FX_FLIPBOOK_MIN_FRAMES: u32 = 16;

/// How a retail FX texture is cut into cells and in which order a flipbook plays them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FxSheetLayout {
    pub cols: u32,
    pub rows: u32,
    /// Frames run from the bottom row up (left to right in a row), as Relic's
    /// flipbooks do: the retail fireball and smoke sheets grow and fade that way.
    pub bottom_up: bool,
    /// Frames run backwards through that order.
    pub reversed: bool,
}

impl FxSheetLayout {
    /// One image, no cells.
    pub const SINGLE: Self = Self { cols: 1, rows: 1, bottom_up: false, reversed: false };

    pub const fn grid(cols: u32, rows: u32) -> Self {
        Self { cols, rows, bottom_up: false, reversed: false }
    }

    pub fn frames(self) -> u32 {
        self.cols.max(1) * self.rows.max(1)
    }

    /// Whether the cells are an animation played over the sprite's life.
    pub fn is_flipbook(self) -> bool {
        self.frames() >= FX_FLIPBOOK_MIN_FRAMES
    }

    /// `(column, row)` (row 0 at the top of the image) of play-order frame `frame`.
    pub fn cell(self, frame: u32) -> (u32, u32) {
        let n = self.frames();
        let f = frame.min(n - 1);
        let k = if self.reversed { n - 1 - f } else { f };
        let cols = self.cols.max(1);
        let (col, row) = (k % cols, k / cols);
        (col, if self.bottom_up { self.rows.max(1) - 1 - row } else { row })
    }

    /// UV rectangle `(min, max)` of frame `frame`.
    pub fn cell_uv(self, frame: u32) -> (Vec2, Vec2) {
        let (col, row) = self.cell(frame);
        let size = Vec2::new(1.0 / self.cols.max(1) as f32, 1.0 / self.rows.max(1) as f32);
        let min = Vec2::new(col as f32, row as f32) * size;
        (min, min + size)
    }

    /// The flipbook frame at life fraction `u` (0 for variant sheets).
    pub fn flipbook_frame(self, u: f32) -> u32 {
        if !self.is_flipbook() {
            return 0;
        }
        let n = self.frames();
        ((u.clamp(0.0, 1.0) * n as f32) as u32).min(n - 1)
    }

    /// The variant cell a sprite with random `seed` (0..1) draws (0 for flipbooks,
    /// which start at their first frame).
    pub fn variant_frame(self, seed: f32) -> u32 {
        if self.is_flipbook() {
            return 0;
        }
        let n = self.frames();
        ((seed.fract().abs() * n as f32) as u32).min(n - 1)
    }

    /// Width over height of one cell of a `w` x `h` texture.
    pub fn cell_aspect(self, w: u32, h: u32) -> f32 {
        let cw = w as f32 / self.cols.max(1) as f32;
        let ch = h as f32 / self.rows.max(1) as f32;
        if ch > 0.0 { cw / ch } else { 1.0 }
    }
}

/// Per-texel coverage (0..1) of an FX sprite: its alpha, or for a texture whose alpha
/// is (nearly) all opaque, its brightness, the part an additive sprite actually draws.
pub fn fx_sprite_coverage(rgba: &[u8], w: u32, h: u32) -> Vec<f32> {
    let n = (w as usize) * (h as usize);
    if rgba.len() < n * 4 || n == 0 {
        return Vec::new();
    }
    let mean_a = rgba.as_chunks::<4>().0.iter().take(n).map(|p| f32::from(p[3])).sum::<f32>() / (255.0 * n as f32);
    rgba.as_chunks::<4>().0.iter()
        .take(n)
        .map(|p| {
            let a = f32::from(p[3]) / 255.0;
            if mean_a > 0.9 { f32::from(p[0].max(p[1]).max(p[2])) / 255.0 * a } else { a }
        })
        .collect()
}

/// Mean coverage of each cell of a `cols` x `rows` grid, row-major from the top.
fn fx_cell_means(cov: &[f32], w: usize, h: usize, cols: usize, rows: usize) -> Vec<f32> {
    let (cw, ch) = (w / cols, h / rows);
    let mut out = Vec::with_capacity(cols * rows);
    for j in 0..rows {
        for i in 0..cols {
            let mut s = 0.0;
            for y in j * ch..(j + 1) * ch {
                s += cov[y * w + i * cw..y * w + (i + 1) * cw].iter().sum::<f32>();
            }
            out.push(s / (cw * ch).max(1) as f32);
        }
    }
    out
}

/// Grids [`detect_fx_sheet_grid`] tries.
const FX_SHEET_GRIDS: [(u32, u32); 13] =
    [(2, 1), (1, 2), (2, 2), (1, 4), (4, 1), (2, 4), (4, 2), (4, 4), (1, 8), (8, 1), (4, 8), (8, 4), (8, 8)];

/// The `(cols, rows)` cell grid of an FX texture from its coverage: the grid with the
/// most cells whose inner cell borders are (nearly) empty while at least three in four
/// cells hold a sprite. A lone sprite crosses any inner line and stays `(1, 1)`;
/// textures lighting under 0.8% of their area are too sparse to tell and stay `(1, 1)`.
pub fn detect_fx_sheet_grid(cov: &[f32], w: u32, h: u32) -> (u32, u32) {
    let (w, h) = (w as usize, h as usize);
    if cov.len() < w * h || w < 16 || h < 16 {
        return (1, 1);
    }
    let mean = cov.iter().sum::<f32>() / (w * h) as f32;
    let mut best = (1u32, 1u32);
    if mean < 0.008 {
        return best;
    }
    for (c, r) in FX_SHEET_GRIDS {
        let (cu, ru) = (c as usize, r as usize);
        if w % cu != 0 || h % ru != 0 || w / cu < 8 || h / ru < 8 || c * r <= best.0 * best.1 {
            continue;
        }
        let (cw, ch) = (w / cu, h / ru);
        let (mut s, mut n) = (0.0f32, 0usize);
        for k in 1..cu {
            for x in [k * cw - 1, k * cw] {
                s += (0..h).map(|y| cov[y * w + x]).sum::<f32>();
                n += h;
            }
        }
        for k in 1..ru {
            for y in [k * ch - 1, k * ch] {
                s += cov[y * w..(y + 1) * w].iter().sum::<f32>();
                n += w;
            }
        }
        let gutter = s / n.max(1) as f32;
        let full = fx_cell_means(cov, w, h, cu, ru).iter().filter(|&&m| m > 0.1 * mean).count();
        if gutter < 0.12 * mean && full * 4 >= cu * ru * 3 {
            best = (c, r);
        }
    }
    best
}

/// The full layout of an FX texture: its grid and, for a flipbook, the play order
/// whose per-frame coverage runs smoothest (top-down or Relic's bottom-up rows), turned
/// so the sprite ends on its faded frame.
pub fn detect_fx_sheet_layout(rgba: &[u8], w: u32, h: u32) -> FxSheetLayout {
    let cov = fx_sprite_coverage(rgba, w, h);
    let (cols, rows) = detect_fx_sheet_grid(&cov, w, h);
    let mut layout = FxSheetLayout::grid(cols, rows);
    if !layout.is_flipbook() {
        return layout;
    }
    let means = fx_cell_means(&cov, w as usize, h as usize, cols as usize, rows as usize);
    let seq = |bottom_up: bool| -> Vec<f32> {
        let probe = FxSheetLayout { cols, rows, bottom_up, reversed: false };
        (0..probe.frames())
            .map(|f| {
                let (c, r) = probe.cell(f);
                means[(r * cols + c) as usize]
            })
            .collect()
    };
    let rough = |v: &[f32]| v.windows(2).map(|p| (p[1] - p[0]).abs()).sum::<f32>();
    let (down, up) = (seq(false), seq(true));
    layout.bottom_up = rough(&up) < rough(&down);
    let order = if layout.bottom_up { up } else { down };
    layout.reversed = order.first().copied().unwrap_or(0.0) < order.last().copied().unwrap_or(0.0);
    layout
}

/// Coverage-weighted mean of frame `frame` of `layout` (tests and audits).
#[cfg(test)]
pub fn fx_frame_mean_coverage(rgba: &[u8], w: u32, h: u32, layout: FxSheetLayout, frame: u32) -> f32 {
    let cov = fx_sprite_coverage(rgba, w, h);
    let means = fx_cell_means(&cov, w as usize, h as usize, layout.cols as usize, layout.rows as usize);
    let (c, r) = layout.cell(frame);
    means.get((r * layout.cols + c) as usize).copied().unwrap_or(0.0)
}

/// Cut frame `frame` of `layout` out of a `w` x `h` RGBA sheet: `(rgba, w, h)`. A
/// single image comes back whole.
pub fn crop_fx_sheet_cell(rgba: &[u8], w: u32, h: u32, layout: FxSheetLayout, frame: u32) -> (Vec<u8>, u32, u32) {
    if layout.frames() <= 1 || rgba.len() < (w as usize) * (h as usize) * 4 {
        return (rgba.to_vec(), w, h);
    }
    let (cw, ch) = (w / layout.cols.max(1), h / layout.rows.max(1));
    let (col, row) = layout.cell(frame);
    let mut out = Vec::with_capacity((cw * ch * 4) as usize);
    for y in row * ch..(row + 1) * ch {
        let start = ((y * w + col * cw) * 4) as usize;
        out.extend_from_slice(&rgba[start..start + (cw * 4) as usize]);
    }
    (out, cw, ch)
}

/// Which cell [`decode_fx_single_sprite`] cuts out of a sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxSpriteFrame {
    /// The first variant, or a flipbook's frame a quarter into its play (near its
    /// fullest: the retail fireball peaks around frames 5-8 of 32).
    Fullest,
    /// Play-order frame `n`.
    #[cfg_attr(not(test), allow(dead_code))] // The audit tests cut every frame.
    Frame(u32),
}

/// Decode a retail FX `.rgt` as one clean sprite: a sheet is cut down to one cell, so a
/// material that maps the whole texture never draws a grid of cells. `(rgba, w, h,
/// layout of the source)`.
pub fn decode_fx_single_sprite(vfs: &Vfs, path: &str, pick: FxSpriteFrame) -> Option<(Vec<u8>, u32, u32, FxSheetLayout)> {
    let rgt = RgtTexture::parse(&vfs.read(path).ok()?).ok()?;
    if rgt.width == 0 || rgt.height == 0 {
        return None;
    }
    let rgba = rgt.decode_rgba8();
    let layout = detect_fx_sheet_layout(&rgba, rgt.width, rgt.height);
    let frame = match pick {
        FxSpriteFrame::Fullest if layout.is_flipbook() => layout.frames() / 4,
        FxSpriteFrame::Fullest => 0,
        FxSpriteFrame::Frame(n) => n,
    };
    let (cell, cw, ch) = crop_fx_sheet_cell(&rgba, rgt.width, rgt.height, layout, frame);
    Some((cell, cw, ch, layout))
}

/// Every [`ExplosionFxLayer`] as a GPU image: the retail sprite where the install has
/// it, a soft procedural one otherwise, so blasts always draw.
#[derive(Resource, Default, Clone)]
pub struct RetailExplosionFxTextures {
    pub images: HashMap<ExplosionFxLayer, Handle<Image>>,
    /// The retail file behind each layer (missing: procedural).
    pub sources: HashMap<ExplosionFxLayer, &'static str>,
    /// M58: how each layer's texture is cut into frames (missing: one image).
    pub layouts: HashMap<ExplosionFxLayer, FxSheetLayout>,
    /// M58: width over height of one cell of each layer's texture (missing: square).
    pub cell_aspects: HashMap<ExplosionFxLayer, f32>,
}

impl RetailExplosionFxTextures {
    /// Decode and upload every layer (`vfs` `None`: all procedural).
    pub fn load(vfs: Option<&Vfs>, images: &mut Assets<Image>) -> Self {
        let mut out = Self::default();
        for layer in ExplosionFxLayer::ALL {
            let tex = decode_explosion_fx_texture(vfs, layer);
            if let Some(src) = tex.source {
                out.sources.insert(layer, src);
            }
            out.layouts.insert(layer, tex.layout);
            out.cell_aspects.insert(layer, tex.cell_aspect);
            out.images.insert(layer, images.add(tex.image));
        }
        out
    }

    pub fn get(&self, layer: ExplosionFxLayer) -> Option<Handle<Image>> {
        self.images.get(&layer).cloned()
    }

    /// The sheet layout of `layer`'s texture.
    pub fn layout(&self, layer: ExplosionFxLayer) -> FxSheetLayout {
        self.layouts.get(&layer).copied().unwrap_or(FxSheetLayout::SINGLE)
    }

    /// Width over height of one cell of `layer`'s texture.
    pub fn cell_aspect(&self, layer: ExplosionFxLayer) -> f32 {
        self.cell_aspects.get(&layer).copied().unwrap_or(1.0)
    }

    /// Whether `layer` draws the retail sprite.
    pub fn is_retail(&self, layer: ExplosionFxLayer) -> bool {
        self.sources.contains_key(&layer)
    }
}

#[cfg(test)]
mod m37_visual_tests {
    use super::*;
    use poz2_sim::{AnimatorState, PintleVisualKind, SquadVisualStates};

    const PZ4: &str = "data/art/armies/west_german/vehicles/panzer_iv_sdkfz_ausf_i/panzer_iv_sdkfz_ausf_i.rgm";
    const STUG: &str = "data/art/armies/german/vehicles/stug_iii/stug_iii.rgm";
    const PANTHER: &str = "data/art/armies/west_german/vehicles/panther_ausf_g/panther_ausf_g.rgm";
    const SHERMAN: &str = "data/art/armies/aef/vehicles/sherman_m4a3/sherman_m4a3.rgm";
    const IS2: &str = "data/art/armies/soviet/vehicles/is2m_heavy_tank/is2m_heavy_tank.rgm";
    const M20: &str = "data/art/armies/aef/vehicles/m20_utility_car/m20_utility_car.rgm";

    fn live_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    fn cond(machine: &str, state: &str, negate: bool) -> poz2_art::RgoCondition {
        poz2_art::RgoCondition {
            machine: machine.into(),
            state: Some(state.into()),
            negate,
        }
    }

    fn ctx(vs: &SquadVisualStates) -> ToggleCtx<'_> {
        ToggleCtx {
            vs,
            profile: None,
            has_quad_fifty: false,
        }
    }

    /// Visual state of a hull at vet 0 / 1 (no skirts) and at vet 2, where the retail
    /// Panzer IV, StuG and Panther fit their Schuerzen (`upgrade_armor` / `upgrade_armour` on).
    fn vet_states(rank: u8, machine: &str) -> SquadVisualStates {
        let mut vs = SquadVisualStates::default();
        if rank >= 2 {
            vs.has_skirts = true;
            vs.animator_states.push(AnimatorState {
                machine: machine.into(),
                state: "on".into(),
            });
        }
        vs
    }

    struct LoadedHull {
        model: RgmModel,
        sets: Vec<poz2_art::RgoMeshSet>,
        metas: Vec<VehiclePartMeta>,
    }

    fn load_hull(vfs: &Vfs, kind: UnitArtKind, path: &str) -> Option<LoadedHull> {
        let mut art = PreloadedUnitArt::load_targets(vfs, [(kind, path)]);
        let model = art.models.remove(&kind)?;
        let sets = art.mesh_sets.remove(&kind).unwrap_or_default();
        let baked = baked_pintle_kinds(&model.submeshes);
        let metas = model
            .submeshes
            .iter()
            .map(|s| vehicle_part_meta(s, &sets, &baked))
            .collect();
        Some(LoadedHull { model, sets, metas })
    }

    fn skirt_parts(h: &LoadedHull, set: &str) -> Vec<usize> {
        h.model
            .submeshes
            .iter()
            .enumerate()
            .filter(|(_, s)| s.name.strip_prefix("rgo:").is_some_and(|k| k.split('+').any(|n| n == set)))
            .map(|(i, _)| i)
            .collect()
    }

    #[test]
    fn toggle_conditions_follow_the_retail_rgo_rules() {
        // Panzer IV `healthy_armor`: upgrade_armor=on AND damage_state=healthy.
        let skirts = VisualToggle::Sets {
            tag: VisualToggleTag::Skirts,
            sets: vec![vec![cond("upgrade_armor", "on", false), cond("damage_state", "healthy", false)]],
            defaults: Vec::new(),
        };
        for rank in 0..=1 {
            assert!(!skirts.visible(&ctx(&vet_states(rank, "upgrade_armor"))), "vet {rank}");
        }
        assert!(skirts.visible(&ctx(&vet_states(2, "upgrade_armor"))));
        // Skirts follow `has_skirts` even without the exact animator state.
        let vs = SquadVisualStates {
            has_skirts: true,
            ..Default::default()
        };
        assert!(skirts.visible(&ctx(&vs)));

        // Cupola bracket: NOT turret_mg42_state=invisible -> shows with the pintle MG.
        let bracket = VisualToggle::Sets {
            tag: VisualToggleTag::PintleMount,
            sets: vec![vec![cond("turret_mg42_state", "invisible", true)]],
            defaults: Vec::new(),
        };
        let mut vs = SquadVisualStates::default();
        assert!(!bracket.visible(&ctx(&vs)));
        vs.pintle_weapon = Some(PintleVisualKind::Mg42);
        assert!(bracket.visible(&ctx(&vs)));

        // Sherman dozer: tank_variation=dozer.
        let dozer = VisualToggle::Sets {
            tag: VisualToggleTag::DozerBlade,
            sets: vec![vec![cond("tank_variation", "dozer", false)]],
            defaults: Vec::new(),
        };
        let mut vs = SquadVisualStates::default();
        assert!(!dozer.visible(&ctx(&vs)));
        vs.has_dozer_blade = true;
        assert!(dozer.visible(&ctx(&vs)));

        // Same machine: alternatives. Unknown machines pass (drawn as before).
        let either = [cond("variety_name", "flamer", false), cond("variety_name", "default", false)];
        let mut vs = SquadVisualStates::default();
        assert!(ctx(&vs).set_visible(&either), "unknown -> status quo");
        vs.animator_states.push(AnimatorState {
            machine: "variety_name".into(),
            state: "flamer".into(),
        });
        assert!(ctx(&vs).set_visible(&either));
        vs.animator_states[0].state = "wasp".into();
        assert!(!ctx(&vs).set_visible(&either));

        // Quad .50 follows the squad upgrade flag.
        let quad = [cond("upgrade_quad50cal", "true", false)];
        let vs = SquadVisualStates::default();
        let mut c = ctx(&vs);
        assert!(!c.set_visible(&quad));
        c.has_quad_fifty = true;
        assert!(c.set_visible(&quad));
    }

    #[test]
    fn pintle_gun_toggle_shows_its_kind_and_stands_in_for_unbaked_kinds() {
        let mg42 = VisualToggle::PintleGun {
            kind: PintleVisualKind::Mg42,
            fallback: Some(vec![PintleVisualKind::Mg42]),
        };
        let cal50 = VisualToggle::PintleGun {
            kind: PintleVisualKind::Cal50,
            fallback: None,
        };
        let mut vs = SquadVisualStates::default();
        assert!(!mg42.visible(&ctx(&vs)) && !cal50.visible(&ctx(&vs)));
        vs.pintle_weapon = Some(PintleVisualKind::Mg42);
        assert!(mg42.visible(&ctx(&vs)) && !cal50.visible(&ctx(&vs)));
        vs.pintle_weapon = Some(PintleVisualKind::Mg34);
        assert!(mg42.visible(&ctx(&vs)), "first baked model stands in for an MG34");
        vs.pintle_weapon = Some(PintleVisualKind::Cal50);
        assert!(cal50.visible(&ctx(&vs)));
    }

    #[test]
    fn tread_uv_advances_forward_and_back_and_with_the_turn() {
        let left = TreadScroll {
            side_x: 1.3,
            uv_axis: 1,
            uv_per_m: 0.4,
        };
        let right = TreadScroll { side_x: -1.3, ..left };
        let fwd = tread_uv_advance(0.5, &left, 2.0, 0.0, 0.1);
        let back = tread_uv_advance(0.5, &left, -2.0, 0.0, 0.1);
        assert!((fwd - (0.5 - 0.08)).abs() < 1e-5, "{fwd}");
        assert!((back - (0.5 + 0.08)).abs() < 1e-5, "{back}");
        // Wraps into 0..1 both ways.
        let w = tread_uv_advance(0.01, &left, 2.0, 0.0, 0.1);
        assert!((0.0..1.0).contains(&w) && (w - 0.93).abs() < 1e-5, "{w}");
        // Turning left in place (+yaw): the left belt runs back, the right one forward.
        let l = tread_uv_advance(0.5, &left, 0.0, 1.0, 0.1);
        let r = tread_uv_advance(0.5, &right, 0.0, 1.0, 0.1);
        assert!(l > 0.5 && r < 0.5, "pivot turn: {l} {r}");
        // Wheels roll forward (+X rotation lifts the front) and back.
        let wheel = WheelSpin {
            center: [0.9, 0.45, 1.2],
            radius: 0.45,
        };
        let a = wheel_roll_advance(0.0, &wheel, 0.9, 0.0, 0.5);
        assert!((a - 1.0).abs() < 1e-5, "{a}");
        let b = wheel_roll_advance(0.0, &wheel, -0.9, 0.0, 0.5);
        assert!((b - (std::f32::consts::TAU - 1.0)).abs() < 1e-4, "{b}");
    }

    #[test]
    fn slot_weapon_stems_pick_the_retail_handheld() {
        use UnitArtKind as K;
        let cases = [
            ("soviet", "guard_troop_ptrs_41_mp", K::SovietPtrs),
            ("soviet", "guard_dp-28_lmg_mp", K::SovietDp28),
            ("soviet", "dp28_lmg_conscript_mp", K::SovietDp28),
            ("soviet", "engineer_flamethrower_roks3_mp", K::SovietFlamethrower),
            ("german", "grenadier_mg42lmg_mp", K::GermanMg42),
            ("german", "panzerschreck_mp", K::GermanPanzerschreck),
            ("west_german", "panzerschreck_volks_mp", K::OkwPanzerschreck),
            ("german", "stg44_assault_rifle_panzergrenadier_mp", K::GermanStg44),
            ("german", "g43_rifle_jaeger_mp", K::GermanSniperRifle),
            ("west_german", "lmg34_obersoldaten_mp", K::OkwMg34),
            ("aef", "bar_rifleman_mp", K::UsfBar),
            ("aef", "m1918_bar_mp", K::UsfBar),
            ("aef", "m9_bazooka_mp", K::UsfBazooka),
            ("aef", "m1919a6_30cal_lmg_mp", K::UsfM1919),
            ("aef", "thompson_paratrooper_mp", K::UsfThompson),
            ("british", "bren_lmg_section_mp", K::BritishBren),
            ("british", "piat_spigot_mortar_mp", K::BritishPiat),
            ("british", "vickers_k_lmg_commando_mp", K::BritishVickersK),
            ("british", "flamethrower_lifebuoy_mp", K::BritishFlamethrower),
            ("german", "minesweeper", K::MineDetector),
            ("aef", "mine_detector_mp", K::MineDetector),
        ];
        for (fac, stem, want) in cases {
            assert_eq!(handheld_kind_for_stem(fac, stem), Some(want), "{fac} {stem}");
        }
        // "barrage" and "bar" inside other words are not a BAR.
        assert_eq!(handheld_kind_for_stem("aef", "barrage_rifle"), None);
        assert_eq!(handheld_kind_for_stem("aef", "sniper_rifle_mp"), None);

        // Carriers first; the rest of the squad keeps its line rifle.
        let held = vec!["guard_troop_ptrs_41_mp".to_string(), "guard_troop_ptrs_41_mp".to_string()];
        assert_eq!(held_weapon_for_slot("soviet", K::SovietGuards, &held, 0), Some(K::SovietPtrs));
        assert_eq!(held_weapon_for_slot("soviet", K::SovietGuards, &held, 1), Some(K::SovietPtrs));
        assert_eq!(held_weapon_for_slot("soviet", K::SovietGuards, &held, 2), Some(K::SovietRifle));
        let lmg = vec!["grenadier_mg42lmg_mp".to_string()];
        assert_eq!(held_weapon_for_slot("german", K::GermanGrenadierLmg, &lmg, 0), Some(K::GermanMg42));
        assert_eq!(held_weapon_for_slot("german", K::GermanGrenadierLmg, &lmg, 3), Some(K::GermanRifle));
        // Plain bodies keep their own weapon.
        assert_eq!(held_weapon_for_slot("aef", K::UsfInfantry, &[], 0), Some(K::UsfRifle));
    }

    /// M80: a machine gun's gunner carries the packed gun (and mans it once it is down), so
    /// he holds no rifle; the rest of his crew and every other squad keep their weapons.
    #[test]
    fn m80_machine_gun_gunner_holds_no_rifle() {
        use crate::input::m44_lane_b_input_tests::{squad_at, world};
        let mut w = world();
        let mg = squad_at(&mut w, 0, SquadRole::MachineGun, 0.0, 0.0);
        let rifles = squad_at(&mut w, 0, SquadRole::LineInfantry, 8.0, 0.0);
        let mortar = squad_at(&mut w, 0, SquadRole::Mortar, 16.0, 0.0);

        // Packed up and walking: the gun rides the gunner's slot.
        {
            let sq = w.squads.get_mut(&mg).unwrap();
            sq.setup_progress = 0.0;
            sq.cur_speed = 2.4;
        }
        let sq = &w.squads[&mg];
        let body = UnitArtKind::for_squad_unit("aef", sq);
        let crew_rifle = body.rifle_for_infantry();
        assert!(crew_rifle.is_some(), "the crew's body has a line weapon to hold");
        assert!(mans_the_machine_gun(sq, 0) && !mans_the_machine_gun(sq, 1));
        assert_eq!(held_weapon_for_member("aef", body, sq, &[], 0), None, "the gunner's hands carry the gun");
        for slot in 1..sq.models.max(2) as usize {
            assert_eq!(held_weapon_for_member("aef", body, sq, &[], slot), crew_rifle, "crewman {slot}");
        }
        // A slot weapon the sim reports for him does not put one back in his hands.
        let reported = vec!["m1_garand_rifle_mp".to_string(); 4];
        assert_eq!(held_weapon_for_member("aef", body, sq, &reported, 0), None);
        // Retreating, or set up behind the gun: still no rifle.
        for (speed, setup, retreating) in [(3.0, 0.0, true), (0.0, 1.0, false)] {
            let sq = w.squads.get_mut(&mg).unwrap();
            (sq.cur_speed, sq.setup_progress, sq.retreating) = (speed, setup, retreating);
            assert_eq!(held_weapon_for_member("aef", body, sq, &[], 0), None);
        }
        // At a garrison window too.
        assert_eq!(garrison_window_rig("aef", &w.squads[&mg], &[], 0).weapon, None);
        assert_eq!(garrison_window_rig("aef", &w.squads[&mg], &[], 1).weapon, crew_rifle);

        // Riflemen and a mortar crew are unchanged.
        for id in [rifles, mortar] {
            let sq = &w.squads[&id];
            let body = UnitArtKind::for_squad_unit("aef", sq);
            assert!(!mans_the_machine_gun(sq, 0));
            assert_eq!(held_weapon_for_member("aef", body, sq, &[], 0), body.rifle_for_infantry());
            assert_eq!(
                held_weapon_for_member("aef", body, sq, &reported, 0),
                held_weapon_for_slot("aef", body, &reported, 0)
            );
        }
    }

    #[test]
    fn spin_wheels_and_split_keys() {
        assert!(is_spin_wheel_strip("geo_wheel_fl", false));
        assert!(!is_spin_wheel_strip("geo_wheel_fl", true), "tracked road wheels sit under the tread");
        assert!(is_spin_wheel_strip("halftrack_frontwheel_l", true));
        for n in ["geo_steering_wheel", "geo_spare_wheel", "geo_wheel_well", "wrk_wheel_l"] {
            assert!(!is_spin_wheel_strip(n, false), "{n}");
        }
        let sets = vec![
            poz2_art::RgoMeshSet {
                name: "healthy_armor".into(),
                strips: vec!["geo_armoured_up".into(), "geo_hull".into()],
                conditions: vec![cond("upgrade_armor", "on", false), cond("damage_state", "healthy", false)],
            },
            poz2_art::RgoMeshSet {
                name: "healthy".into(),
                strips: vec!["geo_hull".into()],
                conditions: vec![cond("damage_state", "healthy", false)],
            },
        ];
        let names: Vec<String> = ["GEO_Armoured_Up", "geo_hull", "geo_tread_l"].map(String::from).into();
        let keys = vehicle_strip_split_keys(&names, &sets);
        assert_eq!(keys.get("geo_armoured_up").map(String::as_str), Some("rgo:healthy_armor"));
        assert!(!keys.contains_key("geo_hull"), "also in an always-on set");
        assert!(!keys.contains_key("geo_tread_l"));
    }

    #[test]
    fn abp_model_lines_name_the_attached_models() {
        // Retail `panzer_iv_sdkfz_ausf_i.abp` layout (CRLF, doubled backslashes).
        let block = "model =\r\n{\r\n\t\"panzer_iv_sdkfz_ausf_i\",\r\n\t\r\n\t\"..\\\\..\\\\common\\\\vehicles\\\\crew\\\\gunner_turret\\\\gunner_turret\",\r\n}\r\nsimvis_attributes =\r\n{\r\n\tvehicle_physics = 1,\r\n}\r\n";
        assert_eq!(abp_model_names_in(block), vec!["panzer_iv_sdkfz_ausf_i".to_string(), "gunner_turret".to_string()]);
        let text = r#"
            attach_0 = { model = "art/armies/common/vehicles/crew/gunner_turret", bone = "x" },
            model = "data:art\armies\common\vehicles\crew\pintle_aef_m2hb50cal\",
            motion = "not_a_model",
        "#;
        assert_eq!(abp_model_names_in(text), vec!["pintle_aef_m2hb50cal".to_string()]);
        assert_eq!(pintle_model_kind("GUNNER_TURRET"), Some(PintleVisualKind::Mg42));
        assert_eq!(pintle_model_kind("pintle_lmg_seated"), None);
    }

    /// Live `.rgo` of the Panzer IV: the skirts set and the cupola bracket.
    #[test]
    fn live_panzer_iv_rgo_names_its_skirts_and_bracket() {
        let Some(vfs) = live_vfs() else {
            return;
        };
        let sets = read_mesh_sets(&vfs, PZ4);
        if sets.is_empty() {
            return;
        }
        let armor = sets.iter().find(|s| s.name == "healthy_armor").expect("healthy_armor");
        for strip in ["geo_armoured_up", "geo_armoured_down_left", "geo_armoured_down_right"] {
            assert!(armor.strips.iter().any(|s| s == strip), "{strip}: {:?}", armor.strips);
        }
        assert!(armor.conditions.iter().any(|c| c.machine == "upgrade_armor" && c.state.as_deref() == Some("on") && !c.negate));
        let bracket = sets.iter().find(|s| s.name == "healthy_mg_bracket").expect("bracket");
        assert!(bracket.conditions.iter().any(|c| c.machine == "turret_mg42_state" && c.negate));
    }

    /// Skirts are their own parts on the Panzer IV (and the Ausf. J that shares its mesh),
    /// StuG III and Panther: hidden at vet 0 and 1, shown at vet 2.
    #[test]
    fn live_skirts_split_and_toggle_with_vet() {
        let Some(vfs) = live_vfs() else {
            return;
        };
        if vfs.read(PZ4).is_err() {
            return;
        }
        for (kind, path, set, machine) in [
            (UnitArtKind::GermanTank, PZ4, "healthy_armor", "upgrade_armor"),
            (UnitArtKind::GermanStug, STUG, "healthy_armour", "upgrade_armour"),
            (UnitArtKind::GermanPanther, PANTHER, "healthy_armour", "upgrade_armor"),
        ] {
            let hull = load_hull(&vfs, kind, path).unwrap_or_else(|| panic!("{path} loads"));
            assert!(!hull.sets.is_empty(), "{path}: rgo mesh sets");
            let parts = skirt_parts(&hull, set);
            assert!(!parts.is_empty(), "{path}: {set} parts: {:?}", hull.model.submeshes.iter().map(|s| &s.name).collect::<Vec<_>>());
            let skirt_tris: usize = parts.iter().map(|&i| hull.model.submeshes[i].indices.len() / 3).sum();
            assert!(skirt_tris > 50, "{path}: real skirt geometry ({skirt_tris} tris)");
            for &i in &parts {
                let toggle = hull.metas[i].toggle.as_ref().expect("skirt toggle");
                assert!(matches!(**toggle, VisualToggle::Sets { tag: VisualToggleTag::Skirts, .. }), "{path}");
                for rank in 0..=1 {
                    assert!(!toggle.visible(&ctx(&vet_states(rank, machine))), "{path} vet {rank}");
                }
                assert!(toggle.visible(&ctx(&vet_states(2, machine))), "{path} vet 2");
            }
            // The hull itself never hides.
            let always: usize = hull
                .metas
                .iter()
                .zip(&hull.model.submeshes)
                .filter(|(m, _)| m.toggle.is_none())
                .map(|(_, s)| s.indices.len() / 3)
                .sum();
            assert!(always > 1000, "{path}: hull stays ({always} tris)");
            // Every tread belt scrolls, one per side.
            let treads: Vec<&TreadScroll> = hull.metas.iter().filter_map(|m| m.tread.as_ref()).collect();
            assert!(
                treads.iter().any(|t| t.side_x > 0.5) && treads.iter().any(|t| t.side_x < -0.5),
                "{path}: treads {treads:?}"
            );
        }
    }

    /// The retail pintle MG of each hull, baked on its gunner bone: the Panzer IV's MG42
    /// rides the turret, the StuG's sits on the casemate, the Sherman's .50 and the
    /// IS-2's DShK ride their turrets. Hidden until the sim reports a pintle.
    #[test]
    fn live_pintle_guns_bake_onto_their_mount_bones() {
        let Some(vfs) = live_vfs() else {
            return;
        };
        if vfs.read(PZ4).is_err() {
            return;
        }
        for (kind, path, model, pk) in [
            (UnitArtKind::GermanTank, PZ4, "gunner_turret", PintleVisualKind::Mg42),
            (UnitArtKind::GermanStug, STUG, "gunner_pintle", PintleVisualKind::Mg42),
            (UnitArtKind::UsfTank, SHERMAN, "pintle_aef_m2hb50cal", PintleVisualKind::Cal50),
            (UnitArtKind::SovietHeavyTank, IS2, "pintle_dshk38", PintleVisualKind::Dshk),
        ] {
            assert!(abp_model_names(&vfs, path).iter().any(|m| m == model), "{path} abp names {model}");
            let hull = load_hull(&vfs, kind, path).unwrap_or_else(|| panic!("{path} loads"));
            let name = format!("pintle:{model}");
            let idx: Vec<usize> = hull
                .model
                .submeshes
                .iter()
                .enumerate()
                .filter(|(_, s)| s.name == name)
                .map(|(i, _)| i)
                .collect();
            assert!(!idx.is_empty(), "{path}: {name} baked");
            let muzzles = pintle_muzzles_of(&hull.model.submeshes);
            let m = muzzles.iter().find(|m| m.kind == pk).expect("muzzle");
            // Retail hulls are tall (the IS-2's cupola mount stands at 3.85 m, its own
            // geometry under the bone reaches 3.78 m): the gun sits on the hull top.
            let hull_top = hull
                .model
                .submeshes
                .iter()
                .filter(|s| !s.name.starts_with("pintle:"))
                .flat_map(|s| s.positions.iter().map(move |p| p[1] + s.pivot[1]))
                .fold(f32::MIN, f32::max);
            assert!(
                m.model_pos.y > 1.4 && m.model_pos.y < hull_top + 0.8,
                "{path}: muzzle height {} (hull top {hull_top})",
                m.model_pos
            );
            assert!(m.model_pos.x.abs() < 2.0 && m.model_pos.z.abs() < 4.0, "{path}: on the hull {}", m.model_pos);
            for i in idx {
                let sub = &hull.model.submeshes[i];
                assert!(sub.bone_palette.is_empty() && sub.joint_indices.is_empty(), "rigid");
                let toggle = hull.metas[i].toggle.as_ref().expect("pintle toggle");
                let mut vs = SquadVisualStates::default();
                assert!(!toggle.visible(&ctx(&vs)), "{path}: hidden without a pintle");
                vs.pintle_weapon = Some(pk);
                assert!(toggle.visible(&ctx(&vs)), "{path}: shown with its pintle");
            }
        }
        // So do the plates round its turret, and those along the hull stay on the hull.
        let pz = load_hull(&vfs, UnitArtKind::GermanTank, PZ4).unwrap();
        let plates = |kind: MeshPartKind| -> Vec<Vec3> {
            pz.model
                .submeshes
                .iter()
                .filter(|s| s.name == "rgo:healthy_armor" && s.part_kind == kind)
                .flat_map(|s| s.indices.iter().map(move |&i| Vec3::from_array(s.positions[i as usize]) + Vec3::from_array(s.pivot)))
                .collect()
        };
        let (round, along) = (plates(MeshPartKind::Turret), plates(MeshPartKind::Body));
        let low = |ps: &[Vec3]| ps.iter().map(|p| p.y).fold(f32::MAX, f32::min);
        let high = |ps: &[Vec3]| ps.iter().map(|p| p.y).fold(f32::MIN, f32::max);
        assert!(low(&round) > 1.7 && high(&round) > 2.4, "round the turret: {} to {}", low(&round), high(&round));
        assert!(low(&along) < 0.8 && high(&along) < 2.1, "along the tracks: {} to {}", low(&along), high(&along));
        // The Panzer IV's MG42 traverses with the turret.
        let pz = load_hull(&vfs, UnitArtKind::GermanTank, PZ4).unwrap();
        assert!(pz
            .model
            .submeshes
            .iter()
            .filter(|s| s.name == "pintle:gunner_turret")
            .all(|s| s.part_kind == MeshPartKind::Turret));
    }

    /// Wheeled hulls roll their road wheels about each hub.
    #[test]
    fn live_wheeled_hull_has_rolling_wheels() {
        let Some(vfs) = live_vfs() else {
            return;
        };
        let Some(hull) = load_hull(&vfs, UnitArtKind::UsfM20, M20) else {
            return;
        };
        let wheels: Vec<&WheelSpin> = hull.metas.iter().filter_map(|m| m.wheel.as_ref()).collect();
        assert!(wheels.len() >= 2, "M20 wheels: {:?}", hull.model.submeshes.iter().map(|s| &s.name).collect::<Vec<_>>());
        for w in wheels {
            assert!(w.radius > 0.2 && w.radius < 0.8 && w.center[1] < 1.0, "{w:?}");
        }
    }

    /// Every slot weapon a squad can pick up loads from the live archives and binds to the
    /// soldier's `rifle_bone`.
    #[test]
    fn live_handheld_slot_weapons_load_and_bind() {
        use UnitArtKind as K;
        let Some(vfs) = live_vfs() else {
            return;
        };
        let kinds = [
            K::SovietDp28,
            K::SovietPtrs,
            K::GermanMg42,
            K::GermanPanzerschreck,
            K::UsfBar,
            K::UsfBazooka,
            K::BritishBren,
            K::BritishPiat,
            K::BritishVickersK,
            K::GermanFlamethrower,
            K::UsfFlamethrower,
            K::MineDetector,
        ];
        let all = PreloadedUnitArt::retail_targets();
        let targets: Vec<(UnitArtKind, &str)> = all.iter().filter(|(k, _)| kinds.contains(k)).copied().collect();
        for k in kinds {
            assert!(targets.iter().any(|(t, _)| *t == k), "{k:?} has a retail target");
        }
        if vfs.read(targets[0].1).is_err() {
            return;
        }
        let mut art = PreloadedUnitArt::load_targets(&vfs, targets.iter().copied());
        for k in kinds {
            assert!(art.models.get(&k).is_some_and(|m| !m.submeshes.is_empty()), "{k:?} loads");
        }
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        let lib = UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
        for k in kinds {
            assert!(lib.rifle_parts.get(&k).is_some_and(|p| !p.is_empty()), "{k:?} binds to rifle_bone");
        }
    }
}

#[cfg(test)]
mod m42b_m43b_units_tests {
    use super::*;

    #[test]
    fn built_howitzer_emplacements_draw_their_retail_guns() {
        for (ebp, sbps) in poz2_sim::HOWITZER_EMPLACEMENTS {
            assert_eq!(poz2_sim::howitzer_emplacement_squad(ebp), Some(sbps));
            let (faction, want) = if sbps.contains("b-4") {
                ("soviet", UnitArtKind::SovietB4)
            } else if sbps.contains("ml_20") {
                ("soviet", UnitArtKind::SovietMl20)
            } else if sbps.starts_with("okw_") {
                ("west_german", UnitArtKind::GermanLefh18)
            } else {
                ("german", UnitArtKind::GermanLefh18)
            };
            assert_eq!(
                UnitArtKind::crew_weapon_for_retail_squad(faction, SquadRole::Mortar, sbps, false),
                Some(want),
                "{sbps}"
            );
        }
    }

    #[test]
    fn running_gear_tells_tracks_from_tyres() {
        let g = |role, stem: &str| vehicle_running_gear(role, stem, "").unwrap();
        assert!(g(SquadRole::LightTank, "t_34_76_squad_mp").tracked);
        assert!(g(SquadRole::Halftrack, "sdkfz_251_halftrack_squad_mp").tracked);
        assert!(!g(SquadRole::ScoutVehicle, "m20_utility_car_squad_mp").tracked);
        assert!(!g(SquadRole::ScoutVehicle, "kubelwagen_squad_mp").tracked);
        assert!(!g(SquadRole::Halftrack, "dodge_wc51_ambulance_squad_mp").tracked, "WC54 on tyres");
        assert!(g(SquadRole::ScoutVehicle, "t_70_light_tank_squad_mp").tracked);
        assert!(!g(SquadRole::RocketArtillery, "katyusha_bm-13n_squad_mp").tracked);
        let tiger = g(SquadRole::LightTank, "tiger_squad_mp");
        let t34 = g(SquadRole::LightTank, "t_34_76_squad_mp");
        assert!(tiger.half_width > t34.half_width && tiger.half_len > t34.half_len);
        assert!(vehicle_running_gear(SquadRole::LineInfantry, "riflemen_squad_mp", "").is_none());
    }
}

// ---------------------------------------------------------------------------
// Milestone 47: retail destroyed-building rubble kit
// ---------------------------------------------------------------------------

/// What a retail rubble model stands in for in a ruin layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum RetailRubbleRole {
    /// A wide brick / timber heap: the bulk of a collapsed house.
    Pile,
    /// A 4 m broken wall section with a jagged top.
    Wall,
    /// A small cluster of plaster chunks, bricks and broken furniture.
    Debris,
    /// A heap of fallen roof timbers.
    Beams,
}

/// Retail CoH2 ruin props used for destroyed buildings (`ArtEnvironment.sga`), with their
/// role. Every one parses to real textured geometry once [`mask_retail_rubble_names`]
/// hides the words `poz2_art`'s unit parser skips.
pub(crate) const RETAIL_RUBBLE_MODELS: &[(RetailRubbleRole, &str)] = &[
    (
        RetailRubbleRole::Pile,
        "data/art/environment/objects/industrial/brick/brick_rubble_pile/brick_rubble_pile.rgm",
    ),
    (
        RetailRubbleRole::Pile,
        "data/art/environment/objects/rubble_debris/building_rubble_l/building_rubble_l.rgm",
    ),
    (
        RetailRubbleRole::Pile,
        "data/art/environment/objects/industrial/wood/wooden_rubble_pile/wooden_rubble_pile.rgm",
    ),
    (
        RetailRubbleRole::Wall,
        "data/art/environment/buildings/eastern_urban/accessories/rubble_walls_01/rubble_walls_01/rubble_walls_01.rgm",
    ),
    (
        RetailRubbleRole::Wall,
        "data/art/environment/buildings/eastern_urban/accessories/rubble_walls_02/rubble_walls_02/rubble_walls_02.rgm",
    ),
    (
        RetailRubbleRole::Wall,
        "data/art/environment/buildings/eastern_urban/accessories/rubble_walls_03/rubble_walls_03/rubble_walls_03.rgm",
    ),
    (
        RetailRubbleRole::Debris,
        "data/art/environment/objects/rubble_debris/building_rubble_01/building_rubble_01.rgm",
    ),
    (
        RetailRubbleRole::Debris,
        "data/art/environment/objects/rubble_debris/building_rubble_02/building_rubble_02.rgm",
    ),
    (
        RetailRubbleRole::Debris,
        "data/art/environment/objects/rubble_debris/building_rubble_03/building_rubble_03.rgm",
    ),
    (
        RetailRubbleRole::Beams,
        "data/art/environment/objects/rubble_debris/beams_m_01/beams_m_01.rgm",
    ),
    (
        RetailRubbleRole::Beams,
        "data/art/environment/objects/rubble_debris/beams_l_01/beams_l_01.rgm",
    ),
];

/// Retail PBR surfaces (diffuse, normal) for the procedural rubble chunks: red brick
/// masonry, white plaster slabs and the fallen-timber sheet.
pub(crate) const RETAIL_RUBBLE_BRICK: (&str, &str) = (
    "data/art/environment/objects/ruins/building_damaged_3x2/building_brick_red_dif.rgt",
    "data/art/environment/objects/ruins/building_damaged_3x2/building_brick_red_nrm.rgt",
);
pub(crate) const RETAIL_RUBBLE_PLASTER: (&str, &str) = (
    "data/art/environment/objects/ruins/building_damaged_3x2/building_plaster_white_dif.rgt",
    "data/art/environment/objects/ruins/building_damaged_3x2/building_plaster_white_nrm.rgt",
);
pub(crate) const RETAIL_RUBBLE_TIMBER: (&str, &str) = (
    "data/art/environment/objects/rubble_debris/shared_textures/tex_rubble_beams_dif.rgt",
    "data/art/environment/objects/rubble_debris/shared_textures/tex_rubble_beams_nrm.rgt",
);

/// Same-length stand-ins for the words `poz2_art::RgmModel` skips in mesh names
/// (it drops `rubble` / `debris` / `damage` strips as wreck states of unit models).
const RUBBLE_NAME_MASKS: [(&[u8; 6], &[u8; 6]); 3] =
    [(b"rubble", b"rubbl_"), (b"debris", b"debri_"), (b"damage", b"damag_")];

/// The `.rgm` bytes with every `rubble`, `debris` and `damage` (any case) swapped for a
/// same-length stand-in, so the unit parser keeps a ruin prop's meshes. Lengths and offsets
/// are unchanged; texture references come back through [`unmask_retail_rubble_ref`].
pub(crate) fn mask_retail_rubble_names(bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    let mut i = 0usize;
    while i + 6 <= out.len() {
        let hit = RUBBLE_NAME_MASKS
            .iter()
            .find(|(word, _)| out[i..i + 6].eq_ignore_ascii_case(&word[..]));
        if let Some((_, mask)) = hit {
            out[i..i + 6].copy_from_slice(&mask[..]);
            i += 6;
        } else {
            i += 1;
        }
    }
    out
}

/// Undo [`mask_retail_rubble_names`] on a texture or material reference.
pub(crate) fn unmask_retail_rubble_ref(s: &str) -> String {
    let mut out = s.to_string();
    for (word, mask) in RUBBLE_NAME_MASKS {
        let (w, m) = (
            std::str::from_utf8(word).unwrap_or_default(),
            std::str::from_utf8(mask).unwrap_or_default(),
        );
        out = out.replace(m, w);
    }
    out
}

/// VFS `.rgt` candidates of a retail texture reference (`art\...\x_dif` or `data:art/...`):
/// the reference itself, then with a `_dif` suffix.
pub(crate) fn retail_rubble_texture_paths(tex_ref: &str) -> Vec<String> {
    let norm = unmask_retail_rubble_ref(tex_ref)
        .replace('\\', "/")
        .to_ascii_lowercase();
    let norm = norm.trim_start_matches("data:").trim_start_matches("data/");
    let stem = norm.trim_end_matches(".rgt");
    vec![format!("data/{stem}.rgt"), format!("data/{stem}_dif.rgt")]
}

/// Retail ruin materials whose `.rgm` names no diffuse (`building_rubble_*` read their
/// textures from the `building_damaged_3x2` set): `(diffuse, normal)` by material name.
pub(crate) fn retail_rubble_material_fallback(mat_name: &str) -> Option<(&'static str, &'static str)> {
    match mat_name.to_ascii_lowercase().as_str() {
        "accesories" | "accessories" => Some((
            "data/art/environment/objects/ruins/building_damaged_3x2/building_accesbroken_01_dif.rgt",
            "data/art/environment/objects/ruins/building_damaged_3x2/building_accesbroken_01_nrm.rgt",
        )),
        "building_out" => Some(RETAIL_RUBBLE_PLASTER),
        "building_floor" => Some((
            "data/art/environment/objects/ruins/building_damaged_3x2/building_floor_dif.rgt",
            "data/art/environment/objects/ruins/building_damaged_3x2/building_floor_nrm.rgt",
        )),
        _ => None,
    }
}

/// One drawable part of a retail ruin prop: CPU mesh plus its texture paths.
pub(crate) struct RetailRubblePart {
    pub mesh: Mesh,
    pub diffuse: Option<String>,
    pub normal: Option<String>,
}

/// A retail ruin prop normalized into the unit box `[-0.5, 0.5]³` (centred on its
/// bounds), so a ruin layout scales it straight onto a piece's size in metres.
pub(crate) struct RetailRubbleModel {
    pub role: RetailRubbleRole,
    pub path: String,
    pub parts: Vec<RetailRubblePart>,
    /// The prop's own size in metres before normalization.
    pub extent: Vec3,
}

/// Parse one retail ruin prop from its `.rgm` bytes and normalize it into the unit box.
/// `resolve` says whether a texture path exists. `None` when nothing drawable is left.
pub(crate) fn parse_retail_rubble_model(
    bytes: &[u8],
    role: RetailRubbleRole,
    path: &str,
    resolve: &dyn Fn(&str) -> bool,
) -> Option<RetailRubbleModel> {
    let model = RgmModel::parse(&mask_retail_rubble_names(bytes)).ok()?;
    let subs: Vec<&RgmSubmesh> = model
        .submeshes
        .iter()
        .filter(|s| !s.positions.is_empty() && s.indices.len() >= 3)
        .collect();
    if subs.is_empty() {
        return None;
    }
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for s in &subs {
        let pivot = Vec3::from_array(s.pivot);
        for p in &s.positions {
            let v = Vec3::from_array(*p) + pivot;
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    let extent = (hi - lo).max(Vec3::splat(0.05));
    let centre = (hi + lo) * 0.5;
    let pick = |r: &Option<String>| -> Option<String> {
        let r = r.as_deref()?;
        retail_rubble_texture_paths(r).into_iter().find(|p| resolve(p))
    };
    let mut parts = Vec::with_capacity(subs.len());
    for s in subs {
        let mat = model.materials.get(&s.material_name.to_ascii_lowercase());
        let mat_name = unmask_retail_rubble_ref(&s.material_name);
        let fallback = retail_rubble_material_fallback(&mat_name);
        let diffuse = mat
            .and_then(|m| pick(&m.diffuse_tex))
            .or_else(|| fallback.map(|f| f.0.to_string()).filter(|p| resolve(p)));
        let normal = mat
            .and_then(|m| pick(&m.normal_tex))
            .or_else(|| fallback.map(|f| f.1.to_string()).filter(|p| resolve(p)));
        let pivot = Vec3::from_array(s.pivot);
        let positions: Vec<[f32; 3]> = s
            .positions
            .iter()
            .map(|p| ((Vec3::from_array(*p) + pivot - centre) / extent).to_array())
            .collect();
        // Positions shrink by `1 / extent` per axis, so normals grow by `extent`.
        let normals: Vec<[f32; 3]> = if s.normals.len() == s.positions.len() {
            s.normals
                .iter()
                .map(|n| (Vec3::from_array(*n) * extent).normalize_or(Vec3::Y).to_array())
                .collect()
        } else {
            vec![[0.0, 1.0, 0.0]; s.positions.len()]
        };
        let uvs: Vec<[f32; 2]> = if s.uvs.len() == s.positions.len() {
            s.uvs.clone()
        } else {
            vec![[0.0, 0.0]; s.positions.len()]
        };
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        mesh.insert_indices(Indices::U32(s.indices.clone()));
        if normal.is_some() {
            add_tangents(&mut mesh);
        }
        parts.push(RetailRubblePart {
            mesh,
            diffuse,
            normal,
        });
    }
    Some(RetailRubbleModel {
        role,
        path: path.to_string(),
        parts,
        extent,
    })
}

/// Every retail ruin prop in [`RETAIL_RUBBLE_MODELS`] the install has.
pub(crate) fn load_retail_rubble_models(vfs: &Vfs) -> Vec<RetailRubbleModel> {
    let resolve = |p: &str| vfs.read(p).is_ok();
    RETAIL_RUBBLE_MODELS
        .iter()
        .filter_map(|&(role, path)| {
            let bytes = vfs.read(path).ok()?;
            parse_retail_rubble_model(&bytes, role, path, &resolve)
        })
        .collect()
}

/// Decode a retail ruin texture: sRGB diffuse, or a tangent-space normal map (CoH2's BC3
/// `_nrm` stores DXT5nm, `X` in alpha), mip-mapped, capped at 1024² on the GPU.
pub(crate) fn load_retail_rubble_image(vfs: &Vfs, path: &str, normal: bool) -> Option<Image> {
    let raw = vfs.read(path).ok()?;
    let rgt = RgtTexture::parse(&raw).ok()?;
    if rgt.width == 0 || rgt.height == 0 {
        return None;
    }
    let mut rgba = rgt.decode_rgba8();
    let mut img = if normal {
        if rgt.format != poz2_art::RgtPixelFormat::Bc1 {
            for px in rgba.as_chunks_mut::<4>().0 {
                let x = f32::from(px[3]) / 255.0 * 2.0 - 1.0;
                let y = f32::from(px[1]) / 255.0 * 2.0 - 1.0;
                let z = (1.0 - x * x - y * y).max(0.0).sqrt();
                px[0] = px[3];
                px[2] = ((z * 0.5 + 0.5) * 255.0).round() as u8;
                px[3] = 255;
            }
        }
        crate::props::normal_image_rg8(rgt.width, rgt.height, rgba)
    } else {
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        unit_image(
            rgt.width,
            rgt.height,
            rgba,
            TextureFormat::Rgba8UnormSrgb,
            crate::props::MipMode::Color,
        )
    };
    crate::props::drop_top_mips(&mut img, 1024);
    Some(img)
}

#[cfg(test)]
mod m47_rubble_tests {
    use super::*;

    fn retail_vfs() -> Option<Vfs> {
        let dir =
            std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        if !dir.join("RelicCoH2.module").is_file() {
            return None;
        }
        Vfs::mount(dir, "english").ok()
    }

    #[test]
    fn masking_keeps_length_and_round_trips_texture_refs() {
        let raw = b"xxbuilding_RUBBLE_01 tex_rubble_beams debris damaged!".to_vec();
        let masked = mask_retail_rubble_names(&raw);
        assert_eq!(masked.len(), raw.len());
        let s = String::from_utf8(masked).unwrap();
        assert!(!s.to_ascii_lowercase().contains("rubble"));
        assert!(!s.contains("debris") && !s.contains("damage"));
        assert_eq!(
            unmask_retail_rubble_ref("art\\environment\\objects\\rubbl__debri_\\shared_textures\\tex_rubbl__beams_dif"),
            "art\\environment\\objects\\rubble_debris\\shared_textures\\tex_rubble_beams_dif"
        );
        assert_eq!(
            retail_rubble_texture_paths("art\\Environment\\objects\\rubbl__debri_\\x_dif"),
            vec![
                "data/art/environment/objects/rubble_debris/x_dif.rgt".to_string(),
                "data/art/environment/objects/rubble_debris/x_dif_dif.rgt".to_string()
            ]
        );
        assert!(retail_rubble_material_fallback("Building_out").is_some());
        assert!(retail_rubble_material_fallback("tex_chair").is_none());
    }

    #[test]
    fn retail_ruin_props_load_as_textured_unit_box_meshes() {
        let Some(vfs) = retail_vfs() else {
            return;
        };
        // The general `.rgm` parser once dropped every strip of these props; since M58 it
        // keeps a model that is nothing but remains. Either way the masked loader below
        // reads them as textured unit boxes.
        let raw = vfs.read(RETAIL_RUBBLE_MODELS[0].1).unwrap();
        assert!(RgmModel::parse(&raw).is_ok());
        let models = load_retail_rubble_models(&vfs);
        for role in [
            RetailRubbleRole::Pile,
            RetailRubbleRole::Wall,
            RetailRubbleRole::Debris,
            RetailRubbleRole::Beams,
        ] {
            assert!(models.iter().any(|m| m.role == role), "no retail {role:?}");
        }
        assert_eq!(models.len(), RETAIL_RUBBLE_MODELS.len(), "every listed prop loads");
        for m in &models {
            assert!(!m.parts.is_empty(), "{}", m.path);
            assert!(
                m.parts.iter().any(|p| p.diffuse.is_some()),
                "{} has a retail diffuse",
                m.path
            );
            for p in &m.parts {
                let Some(bevy::mesh::VertexAttributeValues::Float32x3(pos)) =
                    p.mesh.attribute(Mesh::ATTRIBUTE_POSITION)
                else {
                    panic!("positions");
                };
                assert!(pos.iter().all(|v| v.iter().all(|c| c.abs() <= 0.5 + 1e-3)));
            }
        }
        // Broken walls are 4 m wide, a few metres tall and thin.
        let wall = models.iter().find(|m| m.role == RetailRubbleRole::Wall).unwrap();
        assert!((wall.extent.x - 4.0).abs() < 0.2 && wall.extent.y > 3.0 && wall.extent.z < 0.6);
        let img = load_retail_rubble_image(&vfs, RETAIL_RUBBLE_BRICK.0, false).expect("brick dif");
        assert!(img.texture_descriptor.size.width >= 256);
        let nrm = load_retail_rubble_image(&vfs, RETAIL_RUBBLE_BRICK.1, true).expect("brick nrm");
        assert_eq!(nrm.texture_descriptor.format, TextureFormat::Rg8Unorm);
    }
}

/// Milestone 52 Lane C: the retail props loaded for the rally flag (BUG-072), the
/// satchel charge (BUG-082) and the Wehrmacht / British sandbag fence (BUG-079).
#[cfg(test)]
mod m52_retail_prop_tests {
    use super::*;

    fn live_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    #[test]
    fn m52_props_are_in_the_retail_load_list() {
        let targets = PreloadedUnitArt::retail_targets();
        for (kind, path) in [
            (UnitArtKind::RallyFlag, RALLY_FLAG_RGM),
            (UnitArtKind::SatchelCharge, SATCHEL_CHARGE_RGM),
            (UnitArtKind::FenceSandbagWall, FENCE_SANDBAG_RGM),
            (UnitArtKind::DemoCharge, DEMO_CHARGE_RGM),
        ] {
            assert!(
                targets.iter().any(|&(k, p)| k == kind && p == path),
                "{kind:?} not loaded from {path}"
            );
        }
        assert!(UnitArtKind::FenceSandbagWall.anchors_to_ground());
        assert!(UnitArtKind::RallyFlag.anchors_to_ground());
    }

    /// The live archives hold all three models at their retail sizes: a ~3 m flag, a
    /// 0.31 m satchel and a fence about as long as its 4.92 m simbox and 1.445 m deep.
    #[test]
    fn m52_props_load_from_the_live_archives_at_retail_size() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut art = PreloadedUnitArt::load_targets(
            &vfs,
            [
                (UnitArtKind::RallyFlag, RALLY_FLAG_RGM),
                (UnitArtKind::SatchelCharge, SATCHEL_CHARGE_RGM),
                (UnitArtKind::FenceSandbagWall, FENCE_SANDBAG_RGM),
                (UnitArtKind::DemoCharge, DEMO_CHARGE_RGM),
            ],
        );
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        let lib =
            UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
        let size = |k: UnitArtKind| {
            assert!(lib.parts.get(&k).is_some_and(|p| !p.is_empty()), "{k:?} has no parts");
            let (mn, mx) = lib.bounds[&k];
            (mn, mx - mn)
        };
        let (flag_min, flag) = size(UnitArtKind::RallyFlag);
        assert!((2.5..3.6).contains(&flag.y), "rally flag {flag}");
        assert!(flag_min.y.abs() < 0.2, "rally flag stands on the ground: {flag_min}");
        let (_, satchel) = size(UnitArtKind::SatchelCharge);
        assert!(satchel.max_element() < 0.5 && satchel.max_element() > 0.2, "satchel {satchel}");
        let (_, fence) = size(UnitArtKind::FenceSandbagWall);
        let (long, deep) = (fence.x.max(fence.z), fence.x.min(fence.z));
        assert!((4.8..6.0).contains(&long), "fence {long} m long");
        assert!((1.2..1.7).contains(&deep), "fence {deep} m deep");
        let (demo_min, demo) = size(UnitArtKind::DemoCharge);
        assert!(demo.max_element() < 1.5 && demo.max_element() > 0.15, "demo charge {demo}");
        assert!(demo_min.y.abs() < 0.1, "demo charge sits on the ground: {demo_min}");
    }
}

#[cfg(test)]
mod m55_units_tests {
    use super::*;
    use poz2_sim::commanders::directional_air_strikes::AircraftKind;

    fn live_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    fn norm(p: &str) -> String {
        p.replace('\\', "/").to_ascii_lowercase()
    }

    #[test]
    fn m55_every_strike_plane_has_its_own_retail_airframe() {
        use UnitArtKind as K;
        assert_eq!(RetailAircraftArt::for_kind(AircraftKind::Il2).art, K::SovietIl2Plane);
        assert_eq!(RetailAircraftArt::for_kind(AircraftKind::Stuka).art, K::GermanStukaPlane);
        assert_eq!(RetailAircraftArt::for_kind(AircraftKind::P47).art, K::UsfP47Plane);
        assert_eq!(RetailAircraftArt::for_kind(AircraftKind::Typhoon).art, K::BritishTyphoonPlane);
        assert_eq!(RetailAircraftArt::for_kind(AircraftKind::Heinkel).art, K::GermanJu52Plane);
        for a in RetailAircraftArt::ALL {
            if let Some(k) = a.kind {
                assert_eq!(RetailAircraftArt::for_kind(k), a);
            }
            assert_eq!(RetailAircraftArt::for_art(a.art), Some(a));
            assert!(!a.art.anchors_to_ground() && !a.art.is_infantry(), "{:?} flies", a.art);
            assert!(a.rgm.ends_with(".rgm") && a.diffuse.ends_with("_dif.rgt"));
            let dir = &a.rgm[..a.rgm.rfind('/').unwrap()];
            assert!(a.diffuse.starts_with(dir), "{:?} diffuse beside its mesh", a.art);
            if let Some(o) = a.ordnance {
                assert!(M55_PROJECTILE_KINDS.contains(&o));
            }
        }
        // No two airframes share a model: the Il-2 is no longer drawn as a Stuka.
        let mut arts: Vec<_> = RetailAircraftArt::ALL.iter().map(|a| a.art).collect();
        arts.dedup();
        assert_eq!(arts.len(), RetailAircraftArt::ALL.len());
        for (name, want) in [
            ("il-2_sturmovik_attack_mp", K::SovietIl2Plane),
            ("IL-2 Sturmovik Strafing Run", K::SovietIl2Plane),
            ("stuka_smoke_bomb", K::GermanStukaPlane),
            ("Ju 87 Anti-Tank Strafe", K::GermanStukaPlane),
            ("p47_rocket_strike", K::UsfP47Plane),
            ("P-47 Rocket Strafe", K::UsfP47Plane),
            ("rocket_hawker_typhoon_mp", K::BritishTyphoonPlane),
            ("tactical_bomber_heinkel_mp", K::GermanJu52Plane),
            ("Paradrop", K::UsfC47Plane),
        ] {
            assert_eq!(RetailAircraftArt::for_name(name).map(|a| a.art), Some(want), "{name}");
        }
        assert_eq!(RetailAircraftArt::for_name("artillery_barrage"), None);
        assert!(!RetailAircraftArt::JU52.visible, "retail flies the He 111 out of sight");
        assert!(RetailAircraftArt::ALL.iter().filter(|a| a.visible).count() == 5);
    }

    #[test]
    fn m55_planes_and_ordnance_are_in_the_retail_load_list() {
        let targets = PreloadedUnitArt::retail_targets();
        for a in RetailAircraftArt::ALL {
            assert!(targets.contains(&(a.art, a.rgm)), "{:?} {}", a.art, a.rgm);
        }
        for kind in M55_PROJECTILE_KINDS {
            let path = m55_retail_rgm(kind).expect("projectile rgm");
            assert!(targets.contains(&(kind, path)), "{kind:?}");
        }
    }

    /// BUG-096/097: every airframe, its textures, the propeller disc and the ordnance load
    /// from the live archives at full retail resolution.
    #[test]
    fn m55_retail_airframes_and_ordnance_load_from_the_live_archive() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let targets: Vec<(UnitArtKind, &str)> = RetailAircraftArt::ALL
            .iter()
            .map(|a| (a.art, a.rgm))
            .chain(M55_PROJECTILE_KINDS.iter().map(|&k| (k, m55_retail_rgm(k).unwrap())))
            .collect();
        let mut art = PreloadedUnitArt::load_targets(&vfs, targets.iter().copied());
        for (kind, path) in &targets {
            assert!(art.models.contains_key(kind), "{kind:?} ({path}) failed to load");
        }
        for a in RetailAircraftArt::ALL {
            let dif = vfs.read(a.diffuse).unwrap_or_else(|_| panic!("{} missing", a.diffuse));
            let dif = RgtTexture::parse(&dif).expect("diffuse parses");
            if a.art != UnitArtKind::GermanJu52Plane {
                // The Ju 52 is a far-off silhouette (a 1.4 KB diffuse); every strike
                // fighter ships a full-size skin.
                assert!(dif.width >= 512 && dif.height >= 512, "{:?} diffuse {}x{}", a.art, dif.width, dif.height);
            }
            if let Some(nrm) = a.normal {
                assert!(vfs.read(nrm).is_ok(), "{nrm} missing");
            }
            assert!(vfs.read(a.propeller_texture).is_ok(), "{} missing", a.propeller_texture);
            let file = norm(a.diffuse.rsplit('/').next().unwrap());
            assert!(
                art.textures.keys().any(|k| norm(k).ends_with(&file)),
                "{:?}: its material does not name {file}",
                a.art
            );
        }
        let il2 = RgtTexture::parse(&vfs.read(RetailAircraftArt::IL2.diffuse).unwrap()).unwrap();
        assert!(il2.width >= 1024, "the Il-2 skin is {}x{}", il2.width, il2.height);
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        let lib = UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
        for a in RetailAircraftArt::ALL {
            let (mn, mx) = lib.bounds[&a.art];
            let ext = mx - mn;
            if !a.visible {
                // Retail's out-of-sight bomber: a 5 cm mesh at 0.0005 vertical scale.
                assert!(ext.max_element() < 0.5, "{:?} is {ext:?}", a.art);
                continue;
            }
            let span = ext.x.max(ext.z);
            assert!(span > 10.0 && span < 35.0, "{:?} span {ext:?}", a.art);
            assert!(ext.y > 1.0 && ext.y < 9.0, "{:?} height {ext:?}", a.art);
            let tris: usize = lib.parts[&a.art]
                .iter()
                .filter_map(|(m, _)| meshes.get(m))
                .map(|m| m.indices().map_or(0, |i| i.len() / 3))
                .sum();
            assert!(tris > 300, "{:?} has only {tris} triangles", a.art);
        }
        for kind in M55_PROJECTILE_KINDS {
            let (mn, mx) = lib.bounds[&kind];
            let ext = (mx - mn).max_element();
            assert!(ext > 0.1 && ext < 4.0, "{kind:?} is {ext} m");
        }
    }

    #[test]
    fn m55_fx_textures_fall_back_to_soft_procedural_sprites() {
        let mut images = Assets::<Image>::default();
        let fx = RetailExplosionFxTextures::load(None, &mut images);
        for layer in ExplosionFxLayer::ALL {
            assert!(!fx.is_retail(layer));
            let img = images.get(&fx.get(layer).expect("image")).expect("uploaded");
            assert_eq!(img.texture_descriptor.size.width, 64);
            let data = crate::engine_helpers::pixels(img);
            // Opaque in the middle (or on the ring), clear in the corner.
            let alpha_max = data.as_chunks::<4>().0.iter().map(|p| p[3]).max().unwrap();
            assert!(alpha_max > 200, "{layer:?} alpha {alpha_max}");
            assert_eq!(data[3], 0, "{layer:?} corner");
            assert!(!layer.retail_candidates().is_empty());
        }
        assert!(ExplosionFxLayer::Fireball.additive() && !ExplosionFxLayer::SmokeCloud.additive());
    }

    /// BUG-097: every candidate sprite is in the live archive, and every layer draws its
    /// first-choice retail texture.
    #[test]
    fn m55_retail_fx_textures_load_from_the_live_archive() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for layer in ExplosionFxLayer::ALL {
            for &path in layer.retail_candidates() {
                let raw = vfs.read(path).unwrap_or_else(|_| panic!("{path} missing"));
                let rgt = RgtTexture::parse(&raw).unwrap_or_else(|e| panic!("{path}: {e:?}"));
                assert!(rgt.width >= 16 && rgt.height >= 16, "{path} {}x{}", rgt.width, rgt.height);
            }
        }
        let mut images = Assets::<Image>::default();
        let fx = RetailExplosionFxTextures::load(Some(&vfs), &mut images);
        for layer in ExplosionFxLayer::ALL {
            assert_eq!(fx.sources.get(&layer).copied(), Some(layer.retail_candidates()[0]), "{layer:?}");
            let img = images.get(&fx.get(layer).unwrap()).unwrap();
            // M58: a sprite sheet keeps up to 512 px per cell (the 4x8 fireball: 1024 wide).
            let grid = fx.layout(layer);
            let cap = 512 * grid.cols.max(grid.rows);
            let w = img.texture_descriptor.size.width;
            assert!(w <= cap && w >= 16, "{layer:?}: {w} px for a {}x{} sheet", grid.cols, grid.rows);
        }
    }

    #[test]
    fn m55_window_soldier_leans_over_the_sill_with_his_legs_behind_the_wall() {
        let rest = garrison_window_body_transform(0.0);
        // The chest sits on the figure root...
        let chest = rest.transform_point(Vec3::Y * GARRISON_SOLDIER_CHEST_M);
        assert!(chest.length() < 1e-4, "chest at {chest}");
        // ...the hips just behind the chest (the root stands 0.2 m inside the wall, BUG-171)...
        let hips = rest.transform_point(Vec3::Y * 1.0);
        assert!(hips.z > -0.15 && hips.z < 0.0, "hips at {hips}");
        // ...the feet back behind it, below the sill, and the head forward of the chest.
        let feet = rest.transform_point(Vec3::ZERO);
        assert!(feet.z < -0.15 && feet.y < -1.2, "feet at {feet}");
        let head = rest.transform_point(Vec3::Y * 1.7);
        assert!(head.z > 0.05 && head.y > 0.3, "head at {head}");
        let firing = garrison_window_body_transform(1.0).transform_point(Vec3::Y * 1.7);
        assert!(firing.z > head.z, "he leans further out to fire");
    }

    #[test]
    fn m55_window_rig_uses_the_squad_body_and_its_slot_weapon() {
        let mut world = poz2_sim::SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        let id = world.spawn_squad(0, SquadRole::LineInfantry).expect("squad");
        let sq = world.squads.get_mut(&id).unwrap();
        sq.retail_squad = "grenadier_squad_mp".to_string();
        sq.display_name = "Grenadier Squad".to_string();
        let rig = garrison_window_rig("german", sq, &[], 0);
        assert_eq!(rig.body, UnitArtKind::GermanInfantry);
        assert_eq!(rig.weapon, Some(UnitArtKind::GermanRifle));
        let held = vec!["lmg42_grenadier_mp".to_string()];
        let lmg = garrison_window_rig("german", sq, &held, 0);
        assert_eq!(lmg.weapon, held_weapon_for_slot("german", rig.body, &held, 0));
        let rifleman = garrison_window_rig("german", sq, &held, 3);
        assert_eq!(rifleman.weapon, UnitArtKind::GermanInfantry.base_rifle_for_infantry());
        // No skinned body in an empty library: the caller keeps its primitive figure.
        let lib = UnitRenderLibrary::default();
        let mut app = App::new();
        let root = app.world_mut().spawn_empty().id();
        let mut commands = app.world_mut().commands();
        assert!(spawn_garrison_window_soldier(&mut commands, root, id, 0, rig, 0.0, &lib).is_none());
    }

    /// The window soldier's chest constant matches the retail skeleton.
    #[test]
    fn m55_window_soldier_chest_height_matches_the_retail_skeleton() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for path in [
            "data/art/armies/soviet/soldiers/conscript/conscript.rgm",
            "data/art/armies/german/soldiers/grenadier/grenadier.rgm",
        ] {
            let model = RgmModel::parse(&vfs.read(path).expect("rgm")).expect("parse");
            let bones = &model.bones;
            let mut wp = vec![Vec3::ZERO; bones.len()];
            let mut wr = vec![Quat::IDENTITY; bones.len()];
            for (i, b) in bones.iter().enumerate() {
                let r = Quat::from_array(b.local_rot).normalize();
                let t = Vec3::from_array(b.local_pos);
                if b.parent >= 0 {
                    let p = b.parent as usize;
                    wr[i] = wr[p] * r;
                    wp[i] = wp[p] + wr[p] * t;
                } else {
                    (wr[i], wp[i]) = (r, t);
                }
            }
            let chest = bones
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case("metarig_spine3"))
                .or_else(|| bones.iter().position(|b| b.name.eq_ignore_ascii_case("metarig_spine2")))
                .expect("chest bone");
            let y = wp[chest].y;
            assert!((y - GARRISON_SOLDIER_CHEST_M).abs() < 0.25, "{path}: chest at {y:.2} m");
        }
    }
}




#[cfg(test)]
mod m56_lane_c_units_tests {
    //! Milestone 56 Lane C: the render side of JD's M56 playtest, checked against the live
    //! retail archives (patch 4.0.24336.0). Live tests return early without the install.
    use super::*;

    fn live_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    fn upload(art: &mut PreloadedUnitArt) -> UnitRenderLibrary {
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        UnitRenderLibrary::upload(art, &mut meshes, &mut materials, &mut images, &mut ibp)
    }

    const OKW_FENCE_RGM: &str = "data/art/armies/west_german/structures/sandbag_fence/sandbag_fence.rgm";
    const TOMMY_RGM: &str = "data/art/armies/british/soldiers/tommy/tommy.rgm";

    /// BUG-111 offline: the retail fences keep their authored ground line; every other
    /// grounded kind still gets the sunk-floor lift.
    #[test]
    fn bug111_retail_sandbag_fences_keep_their_authored_ground_line() {
        assert!(UnitArtKind::FenceSandbagWall.keeps_authored_ground_line());
        assert!(UnitArtKind::OkwHqSandbagFence.keeps_authored_ground_line());
        assert!(!UnitArtKind::SandbagWall.keeps_authored_ground_line());
        assert!(!UnitArtKind::BritishMortarPit.keeps_authored_ground_line());
        // A fence-like mesh with a buried 1 m skirt: the lift would raise it by the skirt.
        let sub = RgmSubmesh {
            name: "fence".into(),
            group_name: String::new(),
            material_name: "sandbags".into(),
            part_kind: MeshPartKind::Body,
            pivot: [0.0; 3],
            // A dense buried skirt from -1.05 m up to the ground, then the bags to 0.96 m.
            positions: (0..60)
                .map(|i| [0.0, if i < 40 { -1.05 + 1.05 * (i as f32) / 39.0 } else { 0.96 * (i - 39) as f32 / 20.0 }, 0.0])
                .collect(),
            normals: Vec::new(),
            uvs: Vec::new(),
            uvs1: Vec::new(),
            own_share: Vec::new(),
            indices: (0..60).collect(),
            joint_indices: Vec::new(),
            joint_weights: Vec::new(),
            bone_palette: Vec::new(),
        };
        let subs = vec![sub];
        assert_eq!(upload_ground_shift(UnitArtKind::FenceSandbagWall, &subs), 0.0);
        // BUG-135: no grounded kind lifts a ground-at-origin skirt any more ...
        assert_eq!(upload_ground_shift(UnitArtKind::BritishMortarPit, &subs), 0.0, "skirt stays buried");
        // ... but a body sunk wholly below its origin still comes up onto the ground.
        let mut sunk = subs[0].clone();
        for p in &mut sunk.positions {
            p[1] -= 1.2;
        }
        assert!(upload_ground_shift(UnitArtKind::BritishMortarPit, &[sunk]) > 0.5, "sunk shell lifts");
    }

    /// BUG-111 live: the Wehrmacht / British infantry fence and the OKW fence stand 0.65 to
    /// 1.15 m tall on the ground, well under a soldier. Root cause: both are authored with
    /// a 1.05 m skirt below y = 0 (meant to sit buried); the upload's ground anchor read the
    /// skirt as a sunk floor and lifted the fence ~0.99 m, so its top stood at ~1.95 m,
    /// as tall as the 1.9 m soldier beside it.
    #[test]
    fn bug111_live_sandbag_fences_render_at_retail_height_beside_soldiers() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut art = PreloadedUnitArt::load_targets(
            &vfs,
            [
                (UnitArtKind::FenceSandbagWall, FENCE_SANDBAG_RGM),
                (UnitArtKind::OkwHqSandbagFence, OKW_FENCE_RGM),
                (UnitArtKind::BritishInfantry, TOMMY_RGM),
            ],
        );
        let mut shifts = HashMap::new();
        for k in [UnitArtKind::FenceSandbagWall, UnitArtKind::OkwHqSandbagFence] {
            let model = art.models.get(&k).unwrap_or_else(|| panic!("{k:?} loads"));
            let mut ys = indexed_height_samples(&model.submeshes);
            ys.sort_by(f32::total_cmp);
            let skirt = structural_floor_y(&ys);
            assert!(skirt < -0.6, "{k:?}: buried skirt floor {skirt:.2} m (the BUG-111 cause)");
            shifts.insert(k, upload_ground_shift(k, &model.submeshes));
        }
        let lib = upload(&mut art);
        let (smn, smx) = lib.bounds[&UnitArtKind::BritishInfantry];
        let soldier_h = smx.y - smn.y;
        assert!((1.6..2.2).contains(&soldier_h), "tommy {soldier_h:.2} m");
        for k in [UnitArtKind::FenceSandbagWall, UnitArtKind::OkwHqSandbagFence] {
            let (_, mx) = lib.bounds[&k];
            let top = mx.y + shifts[&k];
            assert!((0.65..=1.15).contains(&top), "{k:?} stands {top:.2} m tall");
            assert!(top < soldier_h * 0.62, "{k:?} {top:.2} m vs soldier {soldier_h:.2} m");
        }
    }

    /// BUG-109 live: the British 3-inch Mortar Pit draws retail `pit_mortar.rgm` (its own
    /// pit and sandbag textures, ~10 m across), anchored on the ground.
    #[test]
    fn bug109_live_british_mortar_pit_mesh_loads_and_stands_on_the_ground() {
        assert_eq!(m28_retail_rgm(UnitArtKind::BritishMortarPit), Some(poz2_sim::construction::emplacement_rows::BRITISH_MORTAR_PIT_RGM));
        assert!(UnitArtKind::BritishMortarPit.anchors_to_ground());
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut art = PreloadedUnitArt::load_targets(
            &vfs,
            [(UnitArtKind::BritishMortarPit, poz2_sim::construction::emplacement_rows::BRITISH_MORTAR_PIT_RGM)],
        );
        let model = art.models.get(&UnitArtKind::BritishMortarPit).expect("pit_mortar.rgm loads");
        let mats: Vec<String> = model.materials.values().map(|m| format!("{m:?}").to_ascii_lowercase()).collect();
        assert!(mats.iter().any(|m| m.contains("pit_sandbags")), "{mats:?}");
        let shift = upload_ground_shift(UnitArtKind::BritishMortarPit, &model.submeshes);
        let lib = upload(&mut art);
        let (mn, mx) = lib.bounds[&UnitArtKind::BritishMortarPit];
        let size = mx - mn;
        assert!((8.5..12.0).contains(&size.x) && (8.5..12.0).contains(&size.z), "pit {size}");
        assert!(size.y < 4.0, "pit {size}");
        assert!(mn.y + shift > -1.6 && mx.y + shift > 0.3, "anchored: {} .. {}", mn.y + shift, mx.y + shift);
    }

    fn flat_map() -> poz2_map::ScenarioMap {
        use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo, ScenarioMap};
        let start = |x: f32, owner_id| MapPoint { x, y: 0.0, owner_id, ebp_name: "starting_position".into() };
        ScenarioMap {
            vfs_base: "test".into(),
            info: ScenarioInfo {
                scenario_name: "test".into(),
                max_players: 2,
                playable_width: 256.0,
                playable_height: 256.0,
                points: vec![start(-80.0, 0), start(80.0, 1)],
            },
            heightfield: Heightfield {
                width: 2,
                height: 2,
                cell_size: 256.0,
                heights: vec![0.0; 4],
                min_height: 0.0,
                max_height: 0.0,
            },
            impass: None,
            territory: None,
            cover: CoverGrid { width: 32, height: 32, cells: vec![0u8; 32 * 32], objects: Vec::new() },
            placed_entities: Vec::new(),
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        }
    }

    /// M64 (BUG-217, BUG-218): the soldiers the sim hands the Jaeger G43s or the Heavy
    /// Engineers' Vickers K draw that weapon; the rest keep the squad's own rifle.
    #[test]
    fn m64_jaeger_g43s_and_heavy_engineer_vickers_k_are_drawn_per_soldier() {
        use UnitArtKind as K;
        for (fac, stem, want) in [
            ("german", "jaeger_g43_rifle_mp", K::GermanSniperRifle),
            ("german", "jaeger_panzergren_g43_rifle_mp", K::GermanSniperRifle),
            ("british", "infantry_vickers_k_machine_gun_mp", K::BritishVickersK),
        ] {
            assert_eq!(handheld_kind_for_stem(fac, stem), Some(want), "{fac} {stem}");
        }
        let mut w = poz2_sim::SimWorld::from_map(flat_map(), 64);
        let id = w.spawn_squad(0, SquadRole::LineInfantry).expect("infantry");
        let gren = w.squads.get_mut(&id).unwrap();
        gren.slot_weapons.push(poz2_sim::SlotWeapon {
            upgrade: None,
            commander_upgrade: Some(poz2_sim::CommanderSquadUpgrade::JaegerG43),
            weapon: poz2_sim::stats::retail_slot_weapon("jaeger_g43_rifle_mp").expect("G43"),
            carriers: 2,
            cooldown_secs: 0.0,
            mag_remaining: 9,
            fixed: true,
            item_slots: 0,
        });
        let held = render_visual_states(&w.squads[&id]).held_slot_weapons;
        assert_eq!(held, vec!["jaeger_g43_rifle_mp".to_string(); 2], "two G43 carriers");
        let body = K::GermanInfantry;
        assert_eq!(held_weapon_for_slot("german", body, &held, 0), Some(K::GermanSniperRifle));
        assert_eq!(held_weapon_for_slot("german", body, &held, 1), Some(K::GermanSniperRifle));
        assert_eq!(held_weapon_for_slot("german", body, &held, 2), body.base_rifle_for_infantry());
        let held = vec!["infantry_vickers_k_machine_gun_mp".to_string()];
        let body = K::BritishEngineer;
        assert_eq!(held_weapon_for_slot("british", body, &held, 0), Some(K::BritishVickersK));
        assert_eq!(held_weapon_for_slot("british", body, &held, 1), body.base_rifle_for_infantry());
    }

    fn ctx(vs: &poz2_sim::SquadVisualStates) -> ToggleCtx<'_> {
        ToggleCtx { vs, profile: None, has_quad_fifty: false }
    }

    fn uc_states(vickers: bool, wasp: bool) -> poz2_sim::SquadVisualStates {
        let mut w = poz2_sim::SimWorld::from_map(flat_map(), 56);
        let id = w.spawn_squad(0, SquadRole::ScoutVehicle).expect("carrier");
        let sq = w.squads.get_mut(&id).unwrap();
        sq.retail_squad = "universal_carrier_squad_mp".into();
        if vickers {
            sq.installed_upgrades.push(poz2_sim::vehicles::universal_carrier::UC_VICKERS_STEM.into());
        }
        if wasp {
            sq.installed_upgrades.push(poz2_sim::vehicles::universal_carrier::UC_WASP_STEM.into());
        }
        render_visual_states(&w.squads[&id])
    }

    /// BUG-115 offline: the stock Carrier shows neither package; each fitted package
    /// shows its own part (Vickers K pintle, Wasp `variety_name == flamer`).
    #[test]
    fn bug115_carrier_visual_states_follow_the_fitted_package() {
        let variety = |vs: &poz2_sim::SquadVisualStates| {
            vs.animator_states.iter().find(|a| a.machine == "variety_name").map(|a| a.state.clone())
        };
        let stock = uc_states(false, false);
        assert_eq!(stock.pintle_weapon, None);
        assert_eq!(variety(&stock).as_deref(), Some("default"));
        let vickers = uc_states(true, false);
        assert_eq!(vickers.pintle_weapon, Some(poz2_sim::PintleVisualKind::VickersK));
        assert_eq!(variety(&vickers).as_deref(), Some("default"));
        let wasp = uc_states(false, true);
        assert_eq!(wasp.pintle_weapon, None);
        assert_eq!(variety(&wasp).as_deref(), Some("flamer"));
        // `variant` (the sim's machine name) and `variety_name` (the `.rgo`'s) are one switch.
        let flamer = poz2_art::RgoCondition { machine: "variety_name".into(), state: Some("flamer".into()), negate: false };
        assert!(is_toggle_set(&poz2_art::RgoMeshSet {
            name: "healthy_wasp".into(),
            strips: vec!["geo_flame_tanks".into()],
            conditions: vec![flamer.clone()],
        }));
        assert_eq!(toggle_tag(std::slice::from_ref(&flamer)), VisualToggleTag::FlamerKit);
        assert_eq!(ctx(&wasp).cond_truth("variety_name", "flamer"), Some(true));
        assert_eq!(ctx(&stock).cond_truth("variety_name", "flamer"), Some(false));
        assert_eq!(ctx(&wasp).cond_truth("variant", "flamer"), Some(true));
    }

    /// BUG-115 live: `bren_carrier.rgo` splits the Wasp flame tanks (`healthy_wasp`) and
    /// the Vickers pintle into toggled parts: hidden on a stock Carrier, each shown only
    /// with its package fitted (the tanks used to be merged into every Carrier's hull).
    #[test]
    fn bug115_live_carrier_parts_toggle_with_the_packages() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let path = "data/art/armies/british/vehicles/bren_carrier/bren_carrier.rgm";
        let sets = read_mesh_sets(&vfs, path);
        let wasp_set = sets.iter().find(|s| s.name.eq_ignore_ascii_case("healthy_wasp")).expect("healthy_wasp set");
        assert!(is_toggle_set(wasp_set), "the Wasp tanks are a toggle, not hull");
        let mut art = PreloadedUnitArt::load_targets(&vfs, [(UnitArtKind::BritishCarrier, path)]);
        assert!(art.models.contains_key(&UnitArtKind::BritishCarrier));
        let lib = upload(&mut art);
        let meta = lib.part_meta.get(&UnitArtKind::BritishCarrier).expect("carrier parts");
        let toggles: Vec<&VisualToggle> = meta.iter().filter_map(|m| m.toggle.as_deref()).collect();
        let flamer: Vec<&&VisualToggle> = toggles
            .iter()
            .filter(|t| matches!(t, VisualToggle::Sets { tag: VisualToggleTag::FlamerKit, .. }))
            .collect();
        assert!(!flamer.is_empty(), "a Wasp flame-tank part: {toggles:?}");
        let (stock, wasp, vickers) = (uc_states(false, false), uc_states(false, true), uc_states(true, false));
        for t in &flamer {
            assert!(!t.visible(&ctx(&stock)), "stock carrier: no flame tanks");
            assert!(t.visible(&ctx(&wasp)), "Wasp: flame tanks");
            assert!(!t.visible(&ctx(&vickers)), "Vickers carrier: no flame tanks");
        }
        let pintle: Vec<&&VisualToggle> = toggles
            .iter()
            .filter(|t| matches!(t, VisualToggle::PintleGun { .. } | VisualToggle::Sets { tag: VisualToggleTag::PintleMount, .. }))
            .collect();
        assert!(!pintle.is_empty(), "a Vickers pintle part: {toggles:?}");
        for t in &pintle {
            assert!(!t.visible(&ctx(&stock)), "stock carrier: no Vickers");
            assert!(t.visible(&ctx(&vickers)), "Vickers package: pintle shown");
        }
    }

    /// BUG-117: towed guns split their road wheels into spinning parts (live ZiS-3
    /// `GEO_wheel_left/right`, PaK 40 `geo_pak40_wheel_L/R`).
    #[test]
    fn bug117_towed_gun_wheels_are_spinning_parts() {
        assert!(is_towed_gun_rgm("data/art/armies/soviet/weapons/artillery_76mm_zis3/artillery_76mm_zis3.rgm"));
        assert!(is_towed_gun_rgm("data/art/armies/german/weapons/antitank_75mm_pak40/antitank_75mm_pak40.rgm"));
        assert!(!is_towed_gun_rgm("data/art/armies/german/structures/antitank_88mm_pak43_sandbags/x.rgm"));
        assert!(!is_towed_gun_rgm("data/art/armies/soviet/vehicles/t34_76/t34_76.rgm"));
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut art = PreloadedUnitArt::load_targets(
            &vfs,
            [
                (UnitArtKind::SovietAtGun, "data/art/armies/soviet/weapons/artillery_76mm_zis3/artillery_76mm_zis3.rgm"),
                (UnitArtKind::GermanAtGun, "data/art/armies/german/weapons/antitank_75mm_pak40/antitank_75mm_pak40.rgm"),
            ],
        );
        let lib = upload(&mut art);
        for k in [UnitArtKind::SovietAtGun, UnitArtKind::GermanAtGun] {
            let wheels = lib.part_meta.get(&k).map_or(0, |m| m.iter().filter(|p| p.wheel.is_some()).count());
            assert!(wheels >= 2, "{k:?}: {wheels} spinning wheels");
        }
    }
}

#[cfg(test)]
mod m57_lane_c_units_tests {
    //! Milestone 57 Lane C: the render side of JD's M57 playtest, checked against the live
    //! retail archives (patch 4.0.24336.0). Live tests return early without the install.
    use super::*;

    fn live_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    fn upload(art: &mut PreloadedUnitArt) -> UnitRenderLibrary {
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        UnitRenderLibrary::upload(art, &mut meshes, &mut materials, &mut images, &mut ibp)
    }

    /// The retail `.rgm` `kind` loads from (every target list).
    fn retail_path(kind: UnitArtKind) -> &'static str {
        PreloadedUnitArt::retail_targets()
            .into_iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, p)| p)
            .unwrap_or_else(|| panic!("{kind:?} has no retail target"))
    }

    /// Sorted model-space vertex heights of `kind`'s parsed model.
    fn heights(art: &PreloadedUnitArt, kind: UnitArtKind) -> Vec<f32> {
        let model = art.models.get(&kind).unwrap_or_else(|| panic!("{kind:?} loads"));
        let mut ys = indexed_height_samples(&model.submeshes);
        ys.sort_by(f32::total_cmp);
        ys
    }

    /// BUG-122: the USF tank trap is the retail Czech hedgehog and the Riflemen's sandbag
    /// is the west-German fence, both loaded as their own kinds.
    #[test]
    fn bug122_hedgehog_and_riflemen_fence_are_retail_kinds() {
        assert_eq!(retail_path(UnitArtKind::UsfHedgehogTankTrap), poz2_sim::construction::field_defense_art::HEDGEHOG_TANK_TRAP_RGM);
        assert_eq!(retail_path(UnitArtKind::OkwHqSandbagFence), poz2_sim::construction::field_defense_art::RIFLEMEN_SANDBAG_RGM);
        assert!(UnitArtKind::UsfHedgehogTankTrap.anchors_to_ground());
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut art = PreloadedUnitArt::load_targets(
            &vfs,
            [(UnitArtKind::UsfHedgehogTankTrap, poz2_sim::construction::field_defense_art::HEDGEHOG_TANK_TRAP_RGM)],
        );
        let shift = upload_ground_shift(
            UnitArtKind::UsfHedgehogTankTrap,
            &art.models[&UnitArtKind::UsfHedgehogTankTrap].submeshes,
        );
        assert_eq!(shift, 0.0, "the hedgehog stands on its authored ground line");
        let lib = upload(&mut art);
        let (mn, mx) = lib.bounds[&UnitArtKind::UsfHedgehogTankTrap];
        let size = mx - mn;
        assert!((1.0..2.5).contains(&size.y), "hedgehog {size}");
        assert!(size.x > 1.0 && size.z > 1.0, "a three-legged steel cross, not a slab: {size}");
    }

    /// BUG-135 live: no sandbag piece of any army is lifted off its authored ground line.
    /// Root cause: the sunk-floor lift (`building_ground_shift`) read the buried footing of
    /// every Wehrmacht sandbag-walled piece as a sunk floor (BUG-111 had only exempted the
    /// two fences) and raised the MG bunker 0.75 m, the PaK 43 sandbag ring 0.5 m and the
    /// OKW HQ sandbags ~1 m, so their bags stood level with a soldier's chest or helmet.
    #[test]
    fn bug135_live_sandbag_pieces_of_every_army_keep_their_ground_line() {
        let kinds = [
            UnitArtKind::FenceSandbagWall,
            UnitArtKind::OkwHqSandbagFence,
            UnitArtKind::OkwHqSandbag01,
            UnitArtKind::OkwHqSandbag02,
            UnitArtKind::UsfBaseSandbagWall,
            UnitArtKind::SovietSandbagWall,
            UnitArtKind::SandbagWall,
            UnitArtKind::Pak43Emplacement,
            UnitArtKind::GermanBunker,
            UnitArtKind::GermanBuilding1,
            UnitArtKind::BritishSlitTrench,
        ];
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let art = PreloadedUnitArt::load_targets(&vfs, kinds.map(|k| (k, retail_path(k))));
        let mut was_lifted = 0;
        for k in kinds {
            let ys = heights(&art, k);
            let floor = structural_floor_y(&ys);
            let top = ys[ys.len() - 1];
            // The old rule lifted any dense floor under -0.35 m.
            if floor < -SUNK_BODY_FLOOR {
                was_lifted += 1;
            }
            let shift = upload_ground_shift(k, &art.models[&k].submeshes);
            assert_eq!(shift, 0.0, "{k:?}: floor {floor:.2} top {top:.2} lifted {shift:.2} m");
        }
        assert!(was_lifted >= 5, "the buried footings that tripped the old lift: {was_lifted}");
    }

    /// BUG-141 live: every dropped slot weapon lies on the ground as its retail pickup prop
    /// (LMG 42, Panzerschreck, BAR, Bazooka, PTRS, DP-28, Bren, PIAT, StG 44, flamethrower).
    #[test]
    fn a_feathered_puff_has_no_edge() {
        let (w, h) = (64u32, 64u32);
        let mut rgba = vec![255u8; (w * h * 4) as usize];
        feather_cells(&mut rgba, w, h, FxSheetLayout::grid(2, 2));
        let alpha = |x: usize, y: usize| rgba[(y * 64 + x) * 4 + 3];
        for k in 0..64 {
            for edge in [0, 31, 32, 63] {
                assert!(alpha(edge, k) < 4 && alpha(k, edge) < 4, "cell edge at {edge}, {k}");
            }
        }
        for (x, y) in [(16, 16), (48, 16), (16, 48), (48, 48)] {
            assert!(alpha(x, y) > 240, "and is whole in its middle");
        }
    }

    #[test]
    fn bug141_live_dropped_weapons_load_their_retail_pickup_props() {
        use poz2_sim::SquadUpgrade as U;
        assert_eq!(pickup_art_for_upgrade(U::Mg42Lmg), Some(UnitArtKind::PickupMg42));
        assert_eq!(pickup_art_for_upgrade(U::Bren), Some(UnitArtKind::PickupBren));
        for no_weapon in [U::Stg44, U::SevenMan, U::QuadFifty, U::MineSweeper, U::AmbushCamo] {
            assert_eq!(pickup_art_for_upgrade(no_weapon), None, "{no_weapon:?}");
        }
        assert_eq!(retail_path(UnitArtKind::PickupMg42), "data/art/gameplay/props/axis_mg42/axis_mg42.rgm");
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut art = PreloadedUnitArt::load_targets(&vfs, M57_RETAIL_KINDS.map(|k| (k, retail_path(k))));
        let pickups = &M57_RETAIL_KINDS[2..];
        for &k in pickups {
            let verts: usize = art
                .models
                .get(&k)
                .unwrap_or_else(|| panic!("{k:?} loads from the live archive"))
                .submeshes
                .iter()
                .map(|s| s.positions.len())
                .sum();
            assert!(verts >= 40, "{k:?}: a real weapon mesh, not a brick ({verts} verts)");
        }
        let lib = upload(&mut art);
        for &k in pickups {
            assert!(lib.parts.get(&k).is_some_and(|p| !p.is_empty()), "{k:?} uploads");
            let (mn, mx) = lib.bounds[&k];
            let long = (mx - mn).max_element();
            assert!((0.5..2.6).contains(&long), "{k:?}: {long:.2} m long");
        }
    }

    /// BUG-130 / BUG-138: dismounted US crews wear the retail Vehicle Crew and Medic bodies
    /// the sim names (`DismountedCrewKind::model_rgm`), and every army's medic is its
    /// skinned retail `medic.rgm`.
    #[test]
    fn bug130_dismounted_crews_and_every_armys_medic_wear_retail_bodies() {
        use poz2_sim::squads::dismounted_crews::DismountedCrewKind as D;
        for (stem, role, crew) in [
            (poz2_sim::US_VEHICLE_CREW_SQUAD, SquadRole::LineInfantry, D::VehicleCrew),
            (poz2_sim::US_MEDIC_SQUAD, SquadRole::Pioneer, D::Medics),
        ] {
            let art = UnitArtKind::for_retail_squad("aef", role, stem, "");
            assert_eq!(retail_path(art), crew.model_rgm(), "{stem}");
        }
        let factions = [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British];
        let medics: Vec<UnitArtKind> =
            factions.iter().map(|&f| UnitArtKind::for_attendant(f, AttendantKind::Medic)).collect();
        for (f, m) in factions.iter().zip(&medics) {
            assert!(m.is_medic(), "{f:?}");
            assert!(retail_path(*m).ends_with("/medic/medic.rgm"), "{f:?}: {}", retail_path(*m));
        }
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut kinds: Vec<UnitArtKind> = medics.clone();
        kinds.push(UnitArtKind::UsfVehicleCrew);
        kinds.dedup();
        let mut art = PreloadedUnitArt::load_targets(&vfs, kinds.iter().map(|&k| (k, retail_path(k))));
        let lib = upload(&mut art);
        for k in kinds {
            assert!(lib.skeletons.contains_key(&k), "{k:?} is a skinned retail soldier");
            let (mn, mx) = lib.bounds[&k];
            assert!((1.6..2.2).contains(&(mx.y - mn.y)), "{k:?} {:.2} m tall", mx.y - mn.y);
        }
    }

    /// BUG-139: the oily smoke layer of a burning tank is a retail sprite and blends (it
    /// darkens the sky behind it, it does not glow).
    #[test]
    fn bug139_oily_smoke_layer_is_a_dark_blended_retail_sprite() {
        assert!(!ExplosionFxLayer::OilySmoke.additive());
        assert!(ExplosionFxLayer::ALL.contains(&ExplosionFxLayer::OilySmoke));
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for path in ExplosionFxLayer::OilySmoke.retail_candidates() {
            assert!(vfs.read(path).is_ok(), "{path} is in the live archive");
        }
        let mut images = Assets::<Image>::default();
        let tex = RetailExplosionFxTextures::load(Some(&vfs), &mut images);
        assert!(tex.is_retail(ExplosionFxLayer::OilySmoke));
    }
}

/// #49: every ground vehicle whose folder holds winter paint puts it on, and takes it off again.
#[cfg(test)]
#[test]
fn live_a_winter_coat_comes_off_again() {
    use UnitArtKind as K;
    let Some(vfs) = crate::building_texture_audit::modded_vfs() else {
        eprintln!("skip the winter coats: CoH2 install missing");
        return;
    };
    let kinds = [K::SovietTank, K::SovietInfantry];
    let mut art = PreloadedUnitArt::load_targets(&vfs, kinds.map(|k| (k, retail_rgm_of(k).expect("a retail model"))));
    let (mut meshes, mut materials) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default());
    let (mut images, mut ibp) = (Assets::<Image>::default(), Assets::<SkinnedMeshInverseBindposes>::default());
    let mut lib = UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
    let paint = |lib: &UnitRenderLibrary| -> Vec<_> { lib.parts[&K::SovietTank].iter().map(|(_, m)| m.clone()).collect() };
    let plain = paint(&lib);
    assert!(lib.wants_coat(K::SovietTank) && !lib.wants_coat(K::SovietInfantry), "vehicles only");

    lib.change_season(true);
    let src = lib.order_coat(K::SovietTank);
    assert!(lib.awaits_coat(K::SovietTank) && !lib.wants_coat(K::SovietTank));
    let coat = sew_coat(&vfs, K::SovietTank, &src, Finish::default());
    lib.put_on(K::SovietTank, coat, &mut materials, &mut images);
    assert!(!lib.awaits_coat(K::SovietTank) && !lib.wants_coat(K::SovietTank));
    let winter = paint(&lib);
    let coated: Vec<_> = plain.iter().zip(&winter).filter(|(a, b)| a != b).collect();
    assert!(!coated.is_empty(), "a T-34 has retail winter paint");
    for (plain, coat) in coated {
        let picture = |m: &Handle<StandardMaterial>| materials.get(m).unwrap().base_color_texture.clone();
        assert!(picture(coat).is_some() && picture(plain) != picture(coat));
        assert_eq!(lib.wreck_skins.get(&plain.id()), lib.wreck_skins.get(&coat.id()), "it burns like the plain one");
    }

    let coats: Vec<_> = winter.iter().filter(|m| !plain.contains(m)).map(|m| m.id()).collect();
    drop(winter);
    lib.change_season(false);
    assert_eq!(paint(&lib), plain);
    assert!(coats.iter().all(|id| !lib.wreck_skins.contains_key(id)));
    assert!(!lib.has_coats(), "a coat is not kept on the graphics card");
    assert_eq!(lib.hung_up, 1, "who copied it hears of it");
    lib.change_season(true);
    assert_eq!(paint(&lib), plain);
    assert!(lib.wants_coat(K::SovietTank), "and the next winter it is made again");
}
