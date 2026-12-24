# Official CoH2 multiplayer map audit

Read-only audit of the Company of Heroes 2 install at `/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2`, using `<checkout>/target/release/poz2` (no rebuild). Date: 2026-11-30.

The VFS mount reports **225** `.sgb` scenarios. **155** of them live under `data/scenarios/mp/` and are the official multiplayer set. The other 70 are campaign, Theater of War, challenge, and tutorial scenarios and are outside this audit. Two editor backups (`refinery.sgb.bak`, `market.sgb.bak`) match a `.sgb` search but are not scenario files the loader will open.

There is no `map-info` subcommand. Inspection is `poz2 map <full vfs path>`. `poz2 map` matched the requested file on all 155 paths (the query is a first-substring match, so every call used the full path).

## Result

All **155** official multiplayer `.sgb` files parse. `poz2 map` exited 0 on every one. A 42-map `sim-bench --ticks 100 --seed 42` sample (the iconic roster, the flat and missing-`.info` files, `8p_tundra`, and a few empty-impass maps) also exited 0. Both AIs still had 500 victory points at tick 100, and both had built 2 squads. On `4p_another_city` and `8p_tundra` the two players finished with unequal manpower (54 and 24 versus 114). The other benched maps finished level at 114.

No file has a non-finite height, a truncated splat mask, a missing splat stack, or a heightfield whose auxiliary block is a different size. The heightfield auxiliary tail is the same shape on every map: 24 bytes plus 9 bytes per vertex after the float grid.

The territory **sector grid is empty on every map that has one**, and 21 scenarios do not have a territory chunk at all. Every scenario that has an `.info` still lists HQ, victory, and capture points. See [Territory](#territory-sectors).

## Roster

Player count is `.info` `maxplayers` (2 = 1v1, 4 = 2v2, 6 = 3v3, 8 = 4v4), not the folder prefix. Several folders are named `2p_` while the scenario is 4-player; the display string from `RelicCoH2.English.ucs` usually says `(2 - 4)`. Climate is **winter/snow** when `.options` has `uses_ice = true` or a terrain splat layer is snow or winter (base layer, or any layer covering at least 12% of its mask). Otherwise the map is **summer**.

`visible_in_lobby = true` and not an editor leftover: **lobby**. Lobby-visible leftovers (`_temp`, `_stamp`, `_tree_test`, `_flag`, poppies, bacon, german industry test): **lobby test**. `visible_in_lobby = false`: **hidden**.

### Lobby maps

| Players | Summer | Winter/snow | Total |
| --- | ---: | ---: | ---: |
| 2p / 1v1 | 28 | 8 | 36 |
| 4p / 2v2 | 30 | 13 | 43 |
| 6p / 3v3 | 9 | 6 | 15 |
| 8p / 4v4 | 15 | 9 | 24 |
| unknown | 0 | 1 | 1 |
| **Total** | **82** | **37** | **119** |

The unknown row is `outsourcing_winter.sgb`: lobby-visible, winter splat, and no `.info`, so it has no `maxplayers`.

### Lobby tests and leftovers that are still lobby-visible

| Players | Summer | Winter/snow | Total |
| --- | ---: | ---: | ---: |
| 2p / 1v1 | 3 | 0 | 3 |
| 4p / 2v2 | 3 | 0 | 3 |
| **Total** | **6** | **0** | **6** |

Hidden scenarios: **25**. Scenarios with no `.options`: **5**. All multiplayer `.sgb` files: **155**.

### Asked-for names

| Asked | On disk |
| --- | --- |
| langres | `data/scenarios/mp/(2-4)_langres/langres.sgb` (Langreskaya, 2p, summer) and `data/scenarios/mp/2-4_langres_winter/2-4_langres_winter.sgb` |
| faymonville | `data/scenarios/mp/2p_faymonville_approach/2p_faymonville_approach.sgb` (summer; `uses_ice` false, no snow splat). Also `poppies_version_2p_faymonville.sgb` |
| crossroads | `crossroads/crossroads.sgb` (summer) and `crossroads_winter/crossroadswx.sgb` |
| crossing_in_the_woods | `2p_crossing_in_the_woods.sgb` and `4p_crossing_in_the_woods.sgb`, both summer |
| kholodny_ferma | `2p_kholodnaya_ferma_battlefield.sgb` (winter/snow, lobby) and the spring frontline (summer, lobby). The 4-player file `4p_kholodnaya_ferma_battlefield.sgb` is **hidden** (`visible_in_lobby = false`) and has no `TRTY` chunk |
| stalingrad | Multiplayer file is `data/scenarios/mp/8p_stalingrad/anotherstalingrad.sgb` (8p, winter/snow). Its English `scenarioname` is `(6 - 8) Lazur Factory`, not "Stalingrad". Campaign Stalingrad scenarios are under `data/scenarios/sp/` and were not part of this pass |
| minsk_pocket | `2p_minsk_pocket_frontline.sgb` and `4p_minsk_pocket_frontline.sgb`, both summer |
| red_ball_express | `8p_redball_express/8p_redball_express.sgb` (summer) |
| esteppe | No file contains `esteppe` except as a substring of **The Steppes**: `8p_thesteppes_frontline_primary/8p_coh2_thesteppes_frontline.sgb` (8p, summer, `uses_ice` false) |
| lolv | **Not in this install.** `poz2 ls lolv` returned 0 files |
| port_of_hamburg | `6p_port_of_hamburg.sgb` and `8p_port_of_hamburg.sgb` (summer, lobby). `8p_port_of_hamburg_2.sgb` has no `.info` and no `.options` |
| sittard | `8p_sittard_2/8p_sittard_2.sgb` (summer) |
| whiteball | `8p_whiteball_express/8p_whiteball_express.sgb` (summer) |

## Failures and anomalies

Nothing failed to parse. The items below are missing metadata, empty gameplay masks, or under-authored terrain. `sim-bench --ticks 100` still completed on each one that was benched.

### Missing `.info` (no HQs and no victory points)

When the sibling `.info` is absent, `ScenarioMap::load_from_vfs` keeps the heightfield and invents `maxplayers = 2` and an empty point list. `poz2 map` then reports 2 players and 0 map points.

| File | Role | What else is wrong |
| --- | --- | --- |
| `data/scenarios/mp/2p_cheneux/2p_cheneux_temp.sgb` | no options | impass grid 100% passable; no TRTY chunk |
| `data/scenarios/mp/4p_gelsenkirchen_refinery/4p_gelsenkirchen_refinery_temp.sgb` | no options | impass grid 100% passable; no TRTY chunk |
| `data/scenarios/mp/6p_across_the_rhine/6p_across_the_rhine_temp.sgb` | no options | impass grid 100% passable; no TRTY chunk |
| `data/scenarios/mp/8p_port_of_hamburg/8p_port_of_hamburg_2.sgb` | no options | — |
| `data/scenarios/mp/outsourcing_winter/outsourcing_winter.sgb` | lobby | impass grid 100% passable; no TRTY chunk |

`outsourcing_winter.sgb` is the only **lobby-visible** scenario in this group. It is a winter splat with a fully passable impass grid and no territory chunk.

### Flat heightfield

Elevation span is 0. The whole grid sits at 10.00 m.

| Name | File | Role | Also |
| --- | --- | --- | --- |
| 4p_another_city | `4p_another_city.sgb` | lobby | single base splat only; impass grid 100% passable |
| 2p_pro1v1 | `bacon_mirage_round2.sgb` | lobby test | single base splat only; impass grid 100% passable |
| specialtest | `specialtest.sgb` | hidden | single base splat only; impass grid 100% passable; no TRTY chunk; 5 victory points |

`4p_another_city.sgb` is lobby-visible. `bacon_mirage_round2.sgb` (UCS name `2p_pro1v1`) is lobby-visible and looks like a test layout. `specialtest.sgb` is hidden.

### Single grass splat

Six scenarios have exactly one TIPA layer, a full-coverage `grass` base, and an impass grid that is 100% passable. The other 149 scenarios have 2–13 paint layers (typical 7–10).

| Name | File | Role | Height | HQ | VP |
| --- | --- | --- | --- | ---: | ---: |
| 4p_another_city | `4p_another_city.sgb` | lobby | 10.0–10.0 | 4 | 3 |
| 4p_Pump_Station | `4p_pump_station.sgb` | lobby | 4.5–30.0 | 4 | 3 |
| 4p_Rothe_Erde_Station | `4p_rothe_erde_station.sgb` | lobby | 10.0–15.0 | 4 | 3 |
| 8p_tundra | `8p_tundra.sgb` | lobby | 10.0–22.4 | 8 | 3 |
| 2p_pro1v1 | `bacon_mirage_round2.sgb` | lobby test | 10.0–10.0 | 2 | 3 |
| specialtest | `specialtest.sgb` | hidden | 10.0–10.0 | 2 | 5 |

### Impass grid empty on otherwise painted maps

These lobby scenarios are 100% passable (or 99.9%) but still have a normal multi-layer splat. Blocking is not stored in `SCEN/MEAD/IMPE/imps`. Semois summer (`4p_semois.sgb`) is in the same family at 99.2% passable.

| Name | File | Pass | Splats |
| --- | --- | ---: | ---: |
| (2) Bayeux | `2p_bayeux.sgb` | 100.0% | 13 |
| (1) Nexus | `nexus.sgb` | 99.3% | 4 |
| Ploiesti Outskirts | `ploiesti.sgb` | 100.0% | 6 |
| (2) Semoskiy Winter | `2p_semois_winter.sgb` | 99.9% | 8 |
| (2 - 4) Semoskiy | `4p_semois.sgb` | 99.2% | 9 |
| (4) Semoskiy Winter | `4p_semois_winter.sgb` | 99.9% | 8 |
| Wolfheze | `wolfheze.sgb` | 100.0% | 8 |
| outsourcing_winter.sgb | `outsourcing_winter.sgb` | 100.0% | 5 |

### HQ count does not match `maxplayers`

`8p_tundra/8p_tundra.sgb` is lobby-visible. `.info` says `maxplayers = 2` but lists **8** `starting_position` points and 3 victory points. The folder says 8p. The impass grid is 100% passable, the only splat is `grass\grass_mixed_01`, and there is no `TRTY` chunk. `sim-bench` still runs, using the first two of those eight starts.

Every other scenario that has an `.info` has an HQ count equal to `maxplayers`, and at least 2 starting positions.

### Victory-point counts other than 3

144 scenarios with an `.info` have 3 victory points. These do not:

| Name | File | VP | Role |
| --- | --- | ---: | --- |
| (4) Heidelberg Crossings | `4p_heidelberg_crossings.sgb` | 4 | lobby |
| (4) Pripyat Sector | `4p_pripyat_sector.sgb` | 2 | lobby |
| (6 - 8) Lorch Assault | `8p_lorch_assault.sgb` | 5 | lobby |
| (6 - 8) Montargis Region | `8p_montargis_region.sgb` | 5 | lobby |
| German_Industry_Test_Map | `german_industry_test_map.sgb` | 1 | lobby test |
| specialtest | `specialtest.sgb` | 5 | hidden |

Zero victory points only happens when `.info` is missing (table above).

### Folder prefix does not match `maxplayers`

Classification in the inventory uses `maxplayers`. The on-disk folder is a size bracket Relic did not always keep in sync.

| Folder | File | Folder says | maxplayers | UCS name | Role |
| --- | --- | ---: | ---: | --- | --- |
| `2p_cheneux` | `2p_cheneux.sgb` | 2 | 4 | (2 - 4) Lierneux | lobby |
| `2p_divide` | `2p_divide.sgb` | 2 | 4 | (2 - 4) Divide | hidden |
| `2p_don_river` | `2p_don_river_v2.sgb` | 2 | 4 | (2 - 4) Don River | lobby |
| `2p_don_river` | `donriveraibattle.sgb` | 2 | 4 | (2-4) Don River | hidden |
| `2p_karelia` | `2p_karelia.sgb` | 2 | 4 | (2 - 4) Karelia Summer | hidden |
| `2p_road_to_ligneuville` | `2p_road_to_ligneuville.sgb` | 2 | 4 | (2 - 4) Road to Ligneuville | lobby |
| `2p_wiltz_summit` | `2p_wiltz_summit.sgb` | 2 | 4 | (2 - 4) Wiltz Summit | lobby |
| `4p_coh2_okariver_frontline_primary` | `4p_coh2_okariver_frontline.sgb` | 4 | 6 | (6) Oka River Winter | lobby |
| `4p_rzhev_summer_frontline` | `4p_rzhev_summer_frontline.sgb` | 4 | 6 | (4 - 6) Rzhev | hidden |
| `6p_hill_331` | `6p_hill_331.sgb` | 6 | 8 | (6 - 8) Hill 331 | lobby |
| `6p_mud_valley` | `6p_mud_valley.sgb` | 6 | 8 | (6 - 8) Donbas Valley | hidden |
| `6p_swamps` | `6p_swamps.sgb` | 6 | 8 | (6 - 8) Pinsk Marshes | hidden |
| `8p_achelous_river` | `8p_achelous_river.sgb` | 8 | 6 | (2 - 6) Achelous River | lobby |
| `8p_tank_factory` | `8p_tank_factory.sgb` | 8 | 6 | 8p_tank_factory | lobby |
| `8p_tundra` | `8p_tundra.sgb` | 8 | 2 | 8p_tundra | lobby |

### Height range

No non-finite samples. The lowest sample is **-2.13 m** on `(2 - 6) Achelous River` and the highest is **98.44 m** on both Across the Rhine scenarios (4p and 6p share that range). Other maps that dip below 0, which reads as a river bed rather than a broken grid: Heidelberg Crossings (-1.84), Terek Lines (-1.57), Oka River Winter (-0.43), Montherme (-0.38), Hill 331 (-0.09).

### Climate signals that disagree

Winter/snow in the inventory means either signal fired. These five disagree with each other:

| File | uses_ice | Snow splat | Classed as |
| --- | --- | --- | --- |
| `2_4_tereklines.sgb` | false | yes | winter/snow |
| `bialystok_market.sgb` | true | no heavy snow layer | winter/snow |
| `4p_bystraya_voda.sgb` | true | no heavy snow layer | winter/snow |
| `4p_semois_attrition.sgb` | true | no heavy snow layer | winter/snow |
| `6p_rzhev_frontline.sgb` | false | yes | winter/snow |

Faymonville Approach is summer on both signals (`uses_ice = false`, grass and dirt splats). Kholodny Ferma battlefield is winter on both. Langreskaya Winter, Crossroads Winter, City 17 Winter, and Stalingrad (`anotherstalingrad.sgb`) are winter. The Steppes, Sittard, Whiteball Express, Red Ball Express, Port of Hamburg, and Minsk Pocket are summer.

## Territory sectors

The loader reads `SCEN/GEWD/TRTY/TCEL/CELL` as a `u32` width, a `u32` height, then one byte per cell, and masks off `0x80`. On this install that grid is **all zeros** wherever it exists.

| Territory chunk | Scenarios | What the bytes contain |
| --- | ---: | --- |
| `TRTY` present | 134 | `CELL` unique sector ids after the `0x7F` mask: **0**. Sibling `SECT` folder: **1** record. |
| `TRTY` absent | 21 | No sector grid and no `SECT` records. |

Checked on Langreskaya: `CELL` is 176×176 (30,976 bytes) and every byte is 0. Kholodny Ferma battlefield is 192×192 and also all zeros. So this is the shipped scenario format, not a handful of corrupt files. Strategic points still come from `.info` (`territory_point_mp`, `victory_point`, `territory_fuel_point_mp`, `territory_munition_point_mp`, `starting_position_shared_territory`). A sim that looks up `sector_at_world` will get sector 0 on every official multiplayer map.

Lobby or lobby-test scenarios with **no** `TRTY` chunk at all:

| Name | File | Role |
| --- | --- | --- |
| (2) Faymonville Approach | `poppies_version_2p_faymonville.sgb` | lobby test |
| hurtgen tree test | `4p_hurtgen_forest_tree_test.sgb` | lobby test |
| 8p_tundra | `8p_tundra.sgb` | lobby |
| outsourcing_winter.sgb | `outsourcing_winter.sgb` | lobby |

The other missing-`TRTY` files are hidden or have no `.options` (temps, `donriveraibattle`, `4p_kholodnaya_ferma_battlefield.sgb`, attrition variants, `6p_mudroad311_ro.sgb`, Narva, Overgrowth, Volga Timber Yard, Terek Lines, Divide, Karelia Summer, Lemberg Fall, the Kharkov AI battle). They are listed in the inventory.

## sim-bench sample

`poz2 sim-bench <path> --ticks 100 --seed 42`. 100 ticks is 12.5 simulated seconds. All 42 runs exited 0 with `VP [500, 500]` and `winner=None`.

| Scenario | File | Result | State hash |
| --- | --- | --- | --- |
| (2) Langreskaya | `langres.sgb` | pass | `0x102b1e33f56a8f4f` |
| (2) Langreskaya Winter | `2-4_langres_winter.sgb` | pass | `0xbe060760f64c7aab` |
| (2) Faymonville Approach | `2p_faymonville_approach.sgb` | pass | `0xe14ccd69881fb2a8` |
| (2) Crossroads | `crossroads.sgb` | pass | `0x65b2236a9db232d6` |
| (2) Crossroads Winter | `crossroadswx.sgb` | pass | `0xb1a3ab7481b5796d` |
| (2) Crossing in the Woods | `2p_crossing_in_the_woods.sgb` | pass | `0x733e11d6fad8d0a2` |
| (4) Crossing in the Woods | `4p_crossing_in_the_woods.sgb` | pass | `0xe4ba6ce34b64bcad` |
| (2) Kholodny Ferma Winter | `2p_kholodnaya_ferma_battlefield.sgb` | pass | `0xe0999e1d084a7e48` |
| (2) Kholodny Ferma | `2p_kholodnaya_ferma_spring_frontline.sgb` | pass | `0x6d66fecabf4cec8b` |
| (2) Kholodny Ferma Winter | `4p_kholodnaya_ferma_battlefield.sgb` | pass | `0x062152faa2d72376` |
| (6 - 8) Lazur Factory | `anotherstalingrad.sgb` | pass | `0xf75971acf42ad9a8` |
| (2) Minsk Pocket | `2p_minsk_pocket_frontline.sgb` | pass | `0x34b54dc53d5a787a` |
| (4) Minsk Pocket | `4p_minsk_pocket_frontline.sgb` | pass | `0x61e1cfc8dd7e10ef` |
| (6 - 8) Red Ball Express | `8p_redball_express.sgb` | pass | `0xd5c9e8dff0487fca` |
| (6 - 8) Steppes | `8p_coh2_thesteppes_frontline.sgb` | pass | `0x7c21fe62b98b97ef` |
| (6) Port of Hamburg | `6p_port_of_hamburg.sgb` | pass | `0xe30cfff718e35a3b` |
| (8) Port of Hamburg | `8p_port_of_hamburg.sgb` | pass | `0x7bb831a1ffe1a2b2` |
| 8p_port_of_hamburg_2.sgb | `8p_port_of_hamburg_2.sgb` | pass | `0x37dde1e93504feb7` |
| (6 - 8) Sittard Summer | `8p_sittard_2.sgb` | pass | `0x6bea12921ac01e40` |
| (6-8) Whiteball Express | `8p_whiteball_express.sgb` | pass | `0xa7f52e032c0b9219` |
| (2 - 4) Semoskiy | `4p_semois.sgb` | pass | `0x9d21cd27ef7fe93e` |
| (4) Semoskiy Winter | `4p_semois_winter.sgb` | pass | `0x9a1ec21be26abe4b` |
| (2) Semoskiy Winter | `2p_semois_winter.sgb` | pass | `0x7dfb32cd2672b98b` |
| (2) Angoville | `2p_angoville_farms.sgb` | pass | `0x76ac6c6fb172ae0f` |
| (6 - 8) City 17 Winter | `8p_coh2_city_17_winter_battlefield.sgb` | pass | `0x3030cbbeda77f0c3` |
| (6 - 8) City 17 | `8p_coh2_city_17_spring_frontline.sgb` | pass | `0xc60a6e8c0450c1db` |
| (8) General Mud | `8p_general_mud.sgb` | pass | `0xc7f5f38fa8780cf0` |
| (2) Vilshanka | `vilshanka.sgb` | pass | `0x163bb9c717802459` |
| (6) Pavlov's House | `6p_coh2_pavlov_s_house.sgb` | pass | `0xd5d943508c77fae0` |
| (4) Moscow Outskirts Winter | `4p_moscow_outskirts_frontline.sgb` | pass | `0x87aaac779fffddc3` |
| (4) Moscow Outskirts | `4p_moscow_outskirts_fall_frontline.sgb` | pass | `0xed5999ce83236b32` |
| (8) Nordwind | `8p_nordwind.sgb` | pass | `0xa68d7b191394c640` |
| (6 - 8) Lienne Forest winter | `8p_lienne_forest_winter.sgb` | pass | `0x55abb7cfca001270` |
| (4 - 6) Poltava Station | `(2-4)_compound.sgb` | pass | `0xd60ec95629ac3baf` |
| (2) Road to Kharkov | `2p_road_to_kharkov.sgb` | pass | `0xc04c46003cbdac71` |
| 4p_another_city | `4p_another_city.sgb` | pass | `0x93d9255c71566445` |
| 8p_tundra | `8p_tundra.sgb` | pass | `0x7796a16cfe0d9979` |
| outsourcing_winter.sgb | `outsourcing_winter.sgb` | pass | `0x37dde1e93504feb7` |
| 2p_pro1v1 | `bacon_mirage_round2.sgb` | pass | `0x9685044e3c3f66bd` |
| German_Industry_Test_Map | `german_industry_test_map.sgb` | pass | `0xd7640688e61b51d1` |
| (4) Heidelberg Crossings | `4p_heidelberg_crossings.sgb` | pass | `0x4300b2b84e0fa7c0` |
| (2) Bayeux | `2p_bayeux.sgb` | pass | `0xd8ef66eb7af9ac8c` |

## Inventory

Every `data/scenarios/mp/*.sgb`. Territory `0 ids / SECT 1` means the chunk exists and the grid is empty. `missing` means there is no `TRTY` chunk. Pass is the share of `imps` cells equal to 0. Climate uses the rule in [Roster](#roster).

### Lobby

| Name | File | Players | Climate | Role | HQ | VP | Height m | Pass | Splats | Territory | Flags |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| (1) Nexus | nexus.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 9.5–20.0 | 99% | 4 | 0 ids / SECT 1 | impass grid 99.3% passable |
| (1) Rechnaya Pereprava | rechnaya_pereprava.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 8.2–31.0 | 56% | 7 | 0 ids / SECT 1 |  |
| (1) Southern Alblasserwaard | southern_alblasserwaard.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 9.1–33.3 | 74% | 8 | 0 ids / SECT 1 |  |
| (2) Angoville | 2p_angoville_farms.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 9.0–28.4 | 62% | 8 | 0 ids / SECT 1 |  |
| (2) Arnhem Checkpoint | 2p_arnhem_checkpoint.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 2.0–77.4 | 70% | 10 | 0 ids / SECT 1 |  |
| (2) Bayeux | 2p_bayeux.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 7.7–16.6 | 100% | 13 | 0 ids / SECT 1 | impass grid 100% passable |
| (2) Bombarded Refinery | refinery.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 6.0–15.0 | 63% | 9 | 0 ids / SECT 1 |  |
| (2) Bryansk Forest | 2p_bryansk_forest.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 10.0–31.5 | 97% | 8 | 0 ids / SECT 1 |  |
| (2) Caen | 2p_caen.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 0.7–16.1 | 49% | 8 | 0 ids / SECT 1 |  |
| (2) Crossing in the Woods | 2p_crossing_in_the_woods.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 10.0–34.2 | 54% | 9 | 0 ids / SECT 1 |  |
| (2) Crossroads | crossroads.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 9.5–15.0 | 64% | 8 | 0 ids / SECT 1 |  |
| (2) Faymonville Approach | 2p_faymonville_approach.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 11.8–29.5 | 52% | 13 | 0 ids / SECT 1 |  |
| (2) Halbe | 2p_halbe.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 6.8–24.5 | 43% | 5 | 0 ids / SECT 1 |  |
| (2) Kholodny Ferma | 2p_kholodnaya_ferma_spring_frontline.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 13.1–33.7 | 55% | 10 | 0 ids / SECT 1 |  |
| (2) Langreskaya | langres.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 10.0–34.2 | 54% | 9 | 0 ids / SECT 1 |  |
| (2) Lost Glider | lost_glider.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 6.4–22.7 | 66% | 8 | 0 ids / SECT 1 |  |
| (2) Market Ruins | market.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 1.6–18.0 | 46% | 8 | 0 ids / SECT 1 |  |
| (2) Minsk Pocket | 2p_minsk_pocket_frontline.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 0.3–22.6 | 72% | 9 | 0 ids / SECT 1 |  |
| (2) Road to Kharkov | 2p_road_to_kharkov.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 10.0–35.0 | 55% | 8 | 0 ids / SECT 1 |  |
| (2) Rüstungswerke Essen | operation_plunder.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 0.0–20.0 | 58% | 13 | 0 ids / SECT 1 |  |
| (2) Stalingrad | 2p_coh2_resistance.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 6.3–17.6 | 53% | 8 | 0 ids / SECT 1 |  |
| (2) Vilshanka | vilshanka.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 7.9–29.9 | 49% | 8 | 0 ids / SECT 1 |  |
| 8p_tundra | 8p_tundra.sgb | 2p / 1v1 | summer | lobby | 8 | 3 | 10.0–22.4 | 100% | 1 | missing | single base splat only; impass grid 100% passable; no TRTY chunk; HQ 8 != maxplayers 2 |
| Amilly Fields | amilly_fields.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 9.6–21.0 | 62% | 11 | 0 ids / SECT 1 |  |
| Bocage | bocage.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 4.0–12.3 | 69% | 12 | 0 ids / SECT 1 |  |
| deutz.sgb | deutz.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 0.0–23.2 | 67% | 8 | 0 ids / SECT 1 |  |
| Mill Road | mill_road.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 1.7–19.3 | 48% | 4 | 0 ids / SECT 1 |  |
| Ploiesti Outskirts | ploiesti.sgb | 2p / 1v1 | summer | lobby | 2 | 3 | 9.8–30.0 | 100% | 6 | 0 ids / SECT 1 | impass grid 100% passable |
| (1) Ladoga Karelia | ladoga_karelia.sgb | 2p / 1v1 | winter/snow | lobby | 2 | 3 | 9.0–37.7 | 59% | 7 | 0 ids / SECT 1 |  |
| (2) Crossroads Winter | crossroadswx.sgb | 2p / 1v1 | winter/snow | lobby | 2 | 3 | 9.8–20.0 | 64% | 7 | 0 ids / SECT 1 |  |
| (2) Kholodny Ferma Winter | 2p_kholodnaya_ferma_battlefield.sgb | 2p / 1v1 | winter/snow | lobby | 2 | 3 | 10.0–34.5 | 53% | 7 | 0 ids / SECT 1 |  |
| (2) La Gleize Breakout | 2p_la_gleize_breakout.sgb | 2p / 1v1 | winter/snow | lobby | 2 | 3 | 1.3–23.6 | 69% | 7 | 0 ids / SECT 1 |  |
| (2) Langreskaya Winter | 2-4_langres_winter.sgb | 2p / 1v1 | winter/snow | lobby | 2 | 3 | 7.1–27.4 | 60% | 8 | 0 ids / SECT 1 |  |
| (2) Novgorod Outskirts | 2p_novgorodoutskirts.sgb | 2p / 1v1 | winter/snow | lobby | 2 | 3 | 0.0–29.6 | 66% | 5 | 0 ids / SECT 1 |  |
| (2) Semoskiy Winter | 2p_semois_winter.sgb | 2p / 1v1 | winter/snow | lobby | 2 | 3 | 10.0–29.2 | 100% | 8 | 0 ids / SECT 1 | impass grid 100% passable |
| (2) Westwall | operation_queen.sgb | 2p / 1v1 | winter/snow | lobby | 2 | 3 | 6.0–24.0 | 46% | 11 | 0 ids / SECT 1 |  |
| (2 - 4) Eindhoven Country | 4p_einhoven_country.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 0.0–12.0 | 78% | 10 | 0 ids / SECT 1 |  |
| (2 - 4) Gelsenkirchen Refinery | 4p_gelsenkirchen_refinery.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 6.1–29.2 | 75% | 8 | 0 ids / SECT 1 |  |
| (2 - 4) Pripyat | 4p_prypiat_battlefield.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 5.4–28.4 | 64% | 9 | 0 ids / SECT 1 |  |
| (2 - 4) Rails and Metal | 4p_rails_and_metal.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 15.4–30.8 | 61% | 7 | 0 ids / SECT 1 |  |
| (2 - 4) Road to Kharkov | 4p_road_to_kharkov.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 10.0–35.0 | 55% | 8 | 0 ids / SECT 1 |  |
| (2 - 4) Semoskiy | 4p_semois.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 10.0–29.2 | 99% | 9 | 0 ids / SECT 1 | impass grid 99.2% passable |
| (2) Ponary Forest | ponaryforest.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 6.4–15.4 | 45% | 6 | 0 ids / SECT 1 |  |
| (4) Across the Rhine | 4p_across_the_rhine.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 1.8–98.4 | 55% | 8 | 0 ids / SECT 1 |  |
| (4) Crossing in the Woods | 4p_crossing_in_the_woods.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 10.0–34.2 | 54% | 9 | 0 ids / SECT 1 |  |
| (4) Düsseldorf | 4p_dusseldorf.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 1.0–15.4 | 51% | 8 | 0 ids / SECT 1 |  |
| (4) Elst Outskirts | 4p_elst_outskirts.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 6.0–19.2 | 48% | 8 | 0 ids / SECT 1 |  |
| (4) Ettelbruck Station | 4p_ettelbruck_station.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 5.0–22.0 | 40% | 9 | 0 ids / SECT 1 |  |
| (4) Fields of Winnekendonk | 4p_fields_of_winnekendonk.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 3.5–14.7 | 90% | 9 | 0 ids / SECT 1 |  |
| (4) Hamlet | hamlet.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 0.0–12.7 | 82% | 8 | 0 ids / SECT 1 |  |
| (4) Heidelberg Crossings | 4p_heidelberg_crossings.sgb | 4p / 2v2 | summer | lobby | 4 | 4 | -1.8–49.6 | 58% | 11 | 0 ids / SECT 1 | 4 victory points |
| (4) Hürtgen Forest | 4p_hurtgen_forest.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 4.7–30.0 | 61% | 10 | 0 ids / SECT 1 |  |
| (4) Lisores River | 4p_lisores_river.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 9.4–24.3 | 75% | 10 | 0 ids / SECT 1 |  |
| (4) Minsk Pocket | 4p_minsk_pocket_frontline.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 0.3–22.6 | 72% | 9 | 0 ids / SECT 1 |  |
| (4) Moscow Outskirts | 4p_moscow_outskirts_fall_frontline.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 2.0–26.7 | 88% | 7 | 0 ids / SECT 1 |  |
| (4) Poltawa | 4p_poltawa.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 10.0–28.8 | 84% | 8 | 0 ids / SECT 1 |  |
| (4) Pripyat Sector | 4p_pripyat_sector.sgb | 4p / 2v2 | summer | lobby | 4 | 2 | 8.3–17.1 | 29% | 6 | 0 ids / SECT 1 | 2 victory points |
| (4) Stadtschutt | stadtschutt.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 0.0–16.6 | 66% | 7 | 0 ids / SECT 1 |  |
| (4) Trois-Ponts | 4p_trois_pont.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 4.9–27.9 | 61% | 10 | 0 ids / SECT 1 |  |
| (4) Vaux Farmlands | 4p_vaux_farmlands.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 7.0–24.7 | 67% | 9 | 0 ids / SECT 1 |  |
| 4p_another_city | 4p_another_city.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 10.0–10.0 | 100% | 1 | 0 ids / SECT 1 | flat heightfield 10.00 m; single base splat only; impass grid 100% passable |
| 4p_Pump_Station | 4p_pump_station.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 4.5–30.0 | 100% | 1 | 0 ids / SECT 1 | single base splat only; impass grid 100% passable |
| 4p_Rothe_Erde_Station | 4p_rothe_erde_station.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 10.0–15.0 | 100% | 1 | 0 ids / SECT 1 | single base splat only; impass grid 100% passable |
| Belgorod | 4p_belgorod.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 5.1–18.4 | 65% | 10 | 0 ids / SECT 1 |  |
| Highway to Baku | highwaybaku.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 5.4–39.8 | 47% | 11 | 0 ids / SECT 1 |  |
| Wolfheze | wolfheze.sgb | 4p / 2v2 | summer | lobby | 4 | 3 | 5.6–35.3 | 100% | 8 | 0 ids / SECT 1 | impass grid 100% passable |
| (2 - 4) Baugnez Outskirts | 4p_baugnez_outskirts.sgb | 4p / 2v2 | winter/snow | lobby | 4 | 3 | 10.0–49.4 | 67% | 5 | 0 ids / SECT 1 |  |
| (2 - 4) Don River | 2p_don_river_v2.sgb | 4p / 2v2 | winter/snow | lobby | 4 | 3 | 6.8–35.0 | 62% | 7 | 0 ids / SECT 1 |  |
| (2 - 4) Lierneux | 2p_cheneux.sgb | 4p / 2v2 | winter/snow | lobby | 4 | 3 | 11.1–27.0 | 74% | 9 | 0 ids / SECT 1 |  |
| (2 - 4) Pripyat Winter | 4p_prypiat_winter_frontline.sgb | 4p / 2v2 | winter/snow | lobby | 4 | 3 | 5.4–28.4 | 69% | 7 | 0 ids / SECT 1 |  |
| (2 - 4) Road to Ligneuville | 2p_road_to_ligneuville.sgb | 4p / 2v2 | winter/snow | lobby | 4 | 3 | 15.0–37.4 | 50% | 6 | 0 ids / SECT 1 |  |
| (2 - 4) Wiltz Summit | 2p_wiltz_summit.sgb | 4p / 2v2 | winter/snow | lobby | 4 | 3 | 10.0–44.4 | 62% | 6 | 0 ids / SECT 1 |  |
| (2) Bialystok Market | bialystok_market.sgb | 4p / 2v2 | winter/snow | lobby | 4 | 3 | 5.0–12.9 | 49% | 8 | 0 ids / SECT 1 |  |
| (4) Moscow Outskirts Winter | 4p_moscow_outskirts_frontline.sgb | 4p / 2v2 | winter/snow | lobby | 4 | 3 | 2.0–26.7 | 91% | 6 | 0 ids / SECT 1 |  |
| (4) Noville Encirclement | 4p_noville_encirclement.sgb | 4p / 2v2 | winter/snow | lobby | 4 | 3 | 8.7–37.1 | 50% | 9 | 0 ids / SECT 1 |  |
| (4) Rzhev Winter | 4p_rzhev_frontline.sgb | 4p / 2v2 | winter/snow | lobby | 4 | 3 | 1.4–24.3 | 74% | 6 | 0 ids / SECT 1 |  |
| (4) Schilberg Outskirts | 4p_schilberg_outskirts.sgb | 4p / 2v2 | winter/snow | lobby | 4 | 3 | 5.0–17.5 | 55% | 10 | 0 ids / SECT 1 |  |
| (4) Semoskiy Winter | 4p_semois_winter.sgb | 4p / 2v2 | winter/snow | lobby | 4 | 3 | 10.0–29.2 | 100% | 8 | 0 ids / SECT 1 | impass grid 100% passable |
| Dreux Scout | 4p_dreux_scout.sgb | 4p / 2v2 | winter/snow | lobby | 4 | 3 | 0.4–24.7 | 72% | 7 | 0 ids / SECT 1 |  |
| (2 - 6) Achelous River | 8p_achelous_river.sgb | 6p / 3v3 | summer | lobby | 6 | 3 | -2.1–12.3 | 73% | 7 | 0 ids / SECT 1 |  |
| (6 - 8) Angermünde | 6p_angermuende.sgb | 6p / 3v3 | summer | lobby | 6 | 3 | 4.0–18.4 | 66% | 7 | 0 ids / SECT 1 |  |
| (6) Across the Rhine | 6p_across_the_rhine.sgb | 6p / 3v3 | summer | lobby | 6 | 3 | 1.8–98.4 | 55% | 8 | 0 ids / SECT 1 |  |
| (6) Ettelbruck Station | 6p_ettelbruck_station.sgb | 6p / 3v3 | summer | lobby | 6 | 3 | 5.0–22.0 | 40% | 9 | 0 ids / SECT 1 |  |
| (6) Fields of Winnekendonk | 6p_fields_of_winnekendonk.sgb | 6p / 3v3 | summer | lobby | 6 | 3 | 3.5–14.7 | 91% | 9 | 0 ids / SECT 1 |  |
| (6) General Mud | 6p_general_mud.sgb | 6p / 3v3 | summer | lobby | 6 | 3 | 0.0–22.6 | 71% | 10 | 0 ids / SECT 1 |  |
| (6) Hill 400 | 6p_hill_400.sgb | 6p / 3v3 | summer | lobby | 6 | 3 | 10.9–30.6 | 67% | 9 | 0 ids / SECT 1 |  |
| (6) Port of Hamburg | 6p_port_of_hamburg.sgb | 6p / 3v3 | summer | lobby | 6 | 3 | 2.8–20.6 | 64% | 9 | 0 ids / SECT 1 |  |
| 8p_tank_factory | 8p_tank_factory.sgb | 6p / 3v3 | summer | lobby | 6 | 3 | 5.4–25.9 | 66% | 6 | 0 ids / SECT 1 |  |
| (6) Anklet & Archery | 6p_anklet.sgb | 6p / 3v3 | winter/snow | lobby | 6 | 3 | 12.0–30.1 | 50% | 10 | 0 ids / SECT 1 |  |
| (6) Büllingen Spearhead | 6p_bulligen_spearhead_2.sgb | 6p / 3v3 | winter/snow | lobby | 6 | 3 | 13.0–34.3 | 75% | 9 | 0 ids / SECT 1 |  |
| (6) Esch-sur-Sûre | 6p_esch_sur_sure.sgb | 6p / 3v3 | winter/snow | lobby | 6 | 3 | 5.0–35.0 | 60% | 9 | 0 ids / SECT 1 |  |
| (6) Lanzerath Ambush | 6p_lazenrath_ambush.sgb | 6p / 3v3 | winter/snow | lobby | 6 | 3 | 10.0–33.2 | 83% | 7 | 0 ids / SECT 1 |  |
| (6) Oka River Winter | 4p_coh2_okariver_frontline.sgb | 6p / 3v3 | winter/snow | lobby | 6 | 3 | -0.4–16.3 | 65% | 8 | 0 ids / SECT 1 |  |
| (6) Rzhev Winter | 6p_rzhev_frontline.sgb | 6p / 3v3 | winter/snow | lobby | 6 | 3 | 0.8–29.2 | 51% | 2 | 0 ids / SECT 1 |  |
| (6 - 8) City 17 | 8p_coh2_city_17_spring_frontline.sgb | 8p / 4v4 | summer | lobby | 8 | 3 | 10.0–22.3 | 68% | 10 | 0 ids / SECT 1 |  |
| (6 - 8) Essen Steelworks | 8p_essen_steelworks.sgb | 8p / 4v4 | summer | lobby | 8 | 3 | 6.6–23.7 | 69% | 9 | 0 ids / SECT 1 |  |
| (6 - 8) Hill 331 | 6p_hill_331.sgb | 8p / 4v4 | summer | lobby | 8 | 3 | -0.1–26.9 | 85% | 8 | 0 ids / SECT 1 |  |
| (6 - 8) Lienne Forest | 8p_lienne_forest.sgb | 8p / 4v4 | summer | lobby | 8 | 3 | 17.1–39.8 | 62% | 10 | 0 ids / SECT 1 |  |
| (6 - 8) Lorch Assault | 8p_lorch_assault.sgb | 8p / 4v4 | summer | lobby | 8 | 5 | 1.0–59.0 | 67% | 8 | 0 ids / SECT 1 | 5 victory points |
| (6 - 8) Montargis Region | 8p_montargis_region.sgb | 8p / 4v4 | summer | lobby | 8 | 5 | 8.7–31.8 | 85% | 9 | 0 ids / SECT 1 | 5 victory points |
| (6 - 8) Red Ball Express | 8p_redball_express.sgb | 8p / 4v4 | summer | lobby | 8 | 3 | 9.0–29.4 | 79% | 8 | 0 ids / SECT 1 |  |
| (6 - 8) Sittard Summer | 8p_sittard_2.sgb | 8p / 4v4 | summer | lobby | 8 | 3 | 1.5–14.7 | 92% | 10 | 0 ids / SECT 1 |  |
| (6 - 8) Steppes | 8p_coh2_thesteppes_frontline.sgb | 8p / 4v4 | summer | lobby | 8 | 3 | 0.0–25.5 | 87% | 9 | 0 ids / SECT 1 |  |
| (6-8) Whiteball Express | 8p_whiteball_express.sgb | 8p / 4v4 | summer | lobby | 8 | 3 | 9.1–32.2 | 76% | 8 | 0 ids / SECT 1 |  |
| (8) Angermünde | 8p_angermuende.sgb | 8p / 4v4 | summer | lobby | 8 | 3 | 4.0–18.4 | 66% | 7 | 0 ids / SECT 1 |  |
| (8) General Mud | 8p_general_mud.sgb | 8p / 4v4 | summer | lobby | 8 | 3 | 0.0–22.6 | 71% | 10 | 0 ids / SECT 1 |  |
| (8) Hill 400 | 8p_hill_400.sgb | 8p / 4v4 | summer | lobby | 8 | 3 | 10.9–30.6 | 65% | 9 | 0 ids / SECT 1 |  |
| (8) Port of Hamburg | 8p_port_of_hamburg.sgb | 8p / 4v4 | summer | lobby | 8 | 3 | 2.8–20.6 | 64% | 9 | 0 ids / SECT 1 |  |
| (8) Road to Arnhem | roadtoarnhem.sgb | 8p / 4v4 | summer | lobby | 8 | 3 | 0.0–20.8 | 68% | 8 | 0 ids / SECT 1 |  |
| (6 - 8) City 17 Winter | 8p_coh2_city_17_winter_battlefield.sgb | 8p / 4v4 | winter/snow | lobby | 8 | 3 | 10.0–22.7 | 72% | 8 | 0 ids / SECT 1 |  |
| (6 - 8) Faceoff at Rostov | 4_6_rostov.sgb | 8p / 4v4 | winter/snow | lobby | 8 | 3 | 18.3–42.1 | 59% | 6 | 0 ids / SECT 1 |  |
| (6 - 8) La Gleize | 8p_la_gleize.sgb | 8p / 4v4 | winter/snow | lobby | 8 | 3 | 6.3–28.5 | 73% | 7 | 0 ids / SECT 1 |  |
| (6 - 8) Lazur Factory | anotherstalingrad.sgb | 8p / 4v4 | winter/snow | lobby | 8 | 3 | 17.3–29.7 | 59% | 6 | 0 ids / SECT 1 |  |
| (6 - 8) Lienne Forest winter | 8p_lienne_forest_winter.sgb | 8p / 4v4 | winter/snow | lobby | 8 | 3 | 7.1–30.0 | 54% | 10 | 0 ids / SECT 1 |  |
| (8) Anklet & Archery | 8p_anklet.sgb | 8p / 4v4 | winter/snow | lobby | 8 | 3 | 12.0–29.8 | 62% | 10 | 0 ids / SECT 1 |  |
| (8) Lanzerath Ambush | 8p_lazenrath_ambush.sgb | 8p / 4v4 | winter/snow | lobby | 8 | 3 | 10.0–33.2 | 83% | 7 | 0 ids / SECT 1 |  |
| (8) Nordwind | 8p_nordwind.sgb | 8p / 4v4 | winter/snow | lobby | 8 | 3 | 10.0–40.6 | 75% | 9 | 0 ids / SECT 1 |  |
| (8) Vielsalm | 8p_west_wall.sgb | 8p / 4v4 | winter/snow | lobby | 8 | 3 | 4.2–34.8 | 72% | 8 | 0 ids / SECT 1 |  |
| outsourcing_winter.sgb | outsourcing_winter.sgb | ? | winter/snow | lobby | — | — | 0.0–14.7 | 100% | 5 | missing | no .info (loader invents 2 players and 0 points); impass grid 100% passable; no TRTY chunk |

### Lobby tests

| Name | File | Players | Climate | Role | HQ | VP | Height m | Pass | Splats | Territory | Flags |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| (2) Faymonville Approach | poppies_version_2p_faymonville.sgb | 2p / 1v1 | summer | lobby test | 2 | 3 | 11.8–29.5 | 53% | 13 | missing | no TRTY chunk |
| 2p_pro1v1 | bacon_mirage_round2.sgb | 2p / 1v1 | summer | lobby test | 2 | 3 | 10.0–10.0 | 100% | 1 | 0 ids / SECT 1 | flat heightfield 10.00 m; single base splat only; impass grid 100% passable |
| German_Industry_Test_Map | german_industry_test_map.sgb | 2p / 1v1 | summer | lobby test | 2 | 1 | 3.7–13.6 | 100% | 2 | 0 ids / SECT 1 | impass grid 100% passable; 1 victory points |
| (2 - 4) Gelsenkirchen Refinery | 4p_gelsenkirchen_refinery_flag.sgb | 4p / 2v2 | summer | lobby test | 4 | 3 | 6.1–29.2 | 79% | 8 | 0 ids / SECT 1 |  |
| (4) Hürtgen Forest | 4p_hurtgen_forest_stamp.sgb | 4p / 2v2 | summer | lobby test | 4 | 3 | 4.7–30.0 | 61% | 10 | 0 ids / SECT 1 |  |
| hurtgen tree test | 4p_hurtgen_forest_tree_test.sgb | 4p / 2v2 | summer | lobby test | 4 | 3 | 4.7–30.0 | 61% | 10 | missing | no TRTY chunk |

### Hidden (`visible_in_lobby = false`)

| Name | File | Players | Climate | Role | HQ | VP | Height m | Pass | Splats | Territory | Flags |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| (2) Sturzdorf | 2p_sturzdorf.sgb | 2p / 1v1 | summer | hidden | 2 | 3 | 7.9–45.0 | 67% | 9 | 0 ids / SECT 1 |  |
| specialtest | specialtest.sgb | 2p / 1v1 | summer | hidden | 2 | 5 | 10.0–10.0 | 100% | 1 | missing | flat heightfield 10.00 m; single base splat only; impass grid 100% passable; no TRTY chunk; 5 victory points |
| (2 - 4) Divide | 2p_divide.sgb | 4p / 2v2 | summer | hidden | 4 | 3 | 4.0–25.6 | 61% | 10 | missing | no TRTY chunk |
| (2 - 4) Ecliptic Fields | 4p_ecliptic_fields.sgb | 4p / 2v2 | summer | hidden | 4 | 3 | 7.7–21.4 | 54% | 5 | 0 ids / SECT 1 |  |
| (2 - 4) Karelia Summer | 2p_karelia.sgb | 4p / 2v2 | summer | hidden | 4 | 3 | 5.6–40.3 | 97% | 8 | missing | no TRTY chunk |
| (2 - 4) Overgrowth | overgrowth.sgb | 4p / 2v2 | summer | hidden | 4 | 3 | 9.7–25.4 | 100% | 8 | missing | impass grid 100% passable; no TRTY chunk |
| (2 - 4) Road to Kharkov | 4p_road_to_kharkov_ai_battle.sgb | 4p / 2v2 | summer | hidden | 4 | 3 | 10.0–35.0 | 100% | 8 | missing | impass grid 99.7% passable; no TRTY chunk |
| (4) Volga Timber Yard | volga_timber_yard.sgb | 4p / 2v2 | summer | hidden | 4 | 3 | 5.7–26.1 | 40% | 8 | missing | no TRTY chunk |
| Vaux Farmlands - Attrition | 4p_vaux_farmlands_attrition.sgb | 4p / 2v2 | summer | hidden | 4 | 3 | 7.0–24.7 | 67% | 9 | missing | no TRTY chunk |
| (2 - 4) Bystraya Voda | 4p_bystraya_voda.sgb | 4p / 2v2 | winter/snow | hidden | 4 | 3 | 4.3–25.1 | 98% | 6 | 0 ids / SECT 1 |  |
| (2 - 4) Semois - Attrition | 4p_semois_attrition.sgb | 4p / 2v2 | winter/snow | hidden | 4 | 3 | 10.0–29.2 | 100% | 9 | missing | impass grid 100% passable; no TRTY chunk |
| (2 - 4) Terek Lines | 2_4_tereklines.sgb | 4p / 2v2 | winter/snow | hidden | 4 | 3 | -1.6–16.2 | 100% | 8 | missing | impass grid 99.6% passable; no TRTY chunk |
| (2) Kholodny Ferma Winter | 4p_kholodnaya_ferma_battlefield.sgb | 4p / 2v2 | winter/snow | hidden | 4 | 3 | 10.0–34.5 | 60% | 7 | missing | no TRTY chunk |
| (2-4) Don River | donriveraibattle.sgb | 4p / 2v2 | winter/snow | hidden | 4 | 3 | 6.8–35.0 | 98% | 7 | missing | no TRTY chunk |
| (4 - 6) Lemberg Fall 1944 | 4_6_lemberg_fall.sgb | 6p / 3v3 | summer | hidden | 6 | 3 | 1.0–25.0 | 99% | 5 | missing | impass grid 99.4% passable; no TRTY chunk |
| (4 - 6) Montherme | 6p_montherme.sgb | 6p / 3v3 | summer | hidden | 6 | 3 | -0.4–38.3 | 97% | 9 | 0 ids / SECT 1 |  |
| (4 - 6) Poltava Station | (2-4)_compound.sgb | 6p / 3v3 | summer | hidden | 6 | 3 | 6.7–19.1 | 87% | 8 | 0 ids / SECT 1 |  |
| (4 - 6) Rzhev | 4p_rzhev_summer_frontline.sgb | 6p / 3v3 | summer | hidden | 6 | 3 | 0.5–24.3 | 99% | 8 | 0 ids / SECT 1 |  |
| (4 - 6) Wolfs Lair | wolfs_lair.sgb | 6p / 3v3 | summer | hidden | 6 | 3 | 0.0–17.5 | 62% | 5 | 0 ids / SECT 1 |  |
| (6) Pavlov's House | 6p_coh2_pavlov_s_house.sgb | 6p / 3v3 | summer | hidden | 6 | 3 | 18.8–27.4 | 99% | 5 | 0 ids / SECT 1 | impass grid 99.3% passable |
| (6 - 8) Donbas Valley | 6p_mud_valley.sgb | 8p / 4v4 | summer | hidden | 8 | 3 | 16.9–47.3 | 70% | 10 | 0 ids / SECT 1 |  |
| (6 - 8) General Mud | 6p_mudroad311.sgb | 8p / 4v4 | summer | hidden | 8 | 3 | 0.0–22.6 | 71% | 10 | 0 ids / SECT 1 |  |
| (6 - 8) Narva River | 8p_narva_v2.sgb | 8p / 4v4 | summer | hidden | 8 | 3 | 6.9–35.9 | 100% | 10 | missing | impass grid 99.8% passable; no TRTY chunk |
| (6 - 8) Pinsk Marshes | 6p_swamps.sgb | 8p / 4v4 | summer | hidden | 8 | 3 | 0.0–32.0 | 96% | 9 | 0 ids / SECT 1 |  |
| (6 – 8) Brody | 6_8_brody.sgb | 8p / 4v4 | summer | hidden | 8 | 3 | 8.4–23.5 | 67% | 7 | 0 ids / SECT 1 |  |

### No `.options`

| Name | File | Players | Climate | Role | HQ | VP | Height m | Pass | Splats | Territory | Flags |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 6p_MudRoad311 | 6p_mudroad311_ro.sgb | 8p / 4v4 | summer | no options | 8 | 3 | 0.0–22.6 | 100% | 9 | missing | impass grid 100% passable; no TRTY chunk |
| 4p_gelsenkirchen_refinery_temp.sgb | 4p_gelsenkirchen_refinery_temp.sgb | ? | summer | no options | — | — | 6.1–23.7 | 100% | 4 | missing | no .info (loader invents 2 players and 0 points); impass grid 100% passable; no TRTY chunk |
| 6p_across_the_rhine_temp.sgb | 6p_across_the_rhine_temp.sgb | ? | summer | no options | — | — | 9.1–31.1 | 100% | 4 | missing | no .info (loader invents 2 players and 0 points); impass grid 100% passable; no TRTY chunk |
| 8p_port_of_hamburg_2.sgb | 8p_port_of_hamburg_2.sgb | ? | summer | no options | — | — | 5.0–20.6 | 78% | 9 | 0 ids / SECT 1 | no .info (loader invents 2 players and 0 points) |
| 2p_cheneux_temp.sgb | 2p_cheneux_temp.sgb | ? | winter/snow | no options | — | — | 10.0–19.2 | 100% | 4 | missing | no .info (loader invents 2 players and 0 points); impass grid 100% passable; no TRTY chunk |

## Method

1. `poz2 ls ".sgb" --limit 500` listed 227 path hits, of which 225 end in `.sgb` and 2 are `.sgb.bak`. `poz2 info` reports 225 SGB maps, 34 archives, 138,070 VFS files.
2. For each of the 155 `data/scenarios/mp/*.sgb` paths, `poz2 map <path> --cols 1 --rows 1` checked that the loader accepts the scenario and returns that exact path.
3. `poz2 extract` (CRC32 checked) pulled the sibling `.info`, `.options`, and `.sgb`. Points, `maxplayers`, and `uses_ice` come from `.info` and `.options`. Heightfield, impassability, TIPA splat layers, and `TRTY/TCEL/CELL` were read from the extracted chunky with the same layout `poz2-map` uses.
4. Display names are `scenarioname` keys resolved through `CoH2/Locale/English/RelicCoH2.English.ucs`. `deutz.sgb` has an empty `scenarioname`. `8p_tank_factory.sgb` and `4p_another_city.sgb` store a literal name rather than a `$id`.
5. `poz2 sim-bench <path> --ticks 100 --seed 42` on the 42 scenarios in the sample table.

