# Behavioral parity audit, 2026-12-28

Base: v0.96.0. The audit runs units and abilities in a live `SimWorld` and compares them with
`AttribArchive.sga`, patch 4.0.24336.0. It adds two test suites in `crates/poz2-sim/src/`:

- `laws_of_physics_tests.rs`: 18 tests of the rules every army shares, on the built-in stats.
- `faction_behavioral_parity_tests.rs`: 22 tests of the five armies, plus a printed duel bench.
  Tests named `live_` read the installed game and return early without it.

```
cargo test -p poz2-sim --lib laws_of_physics_tests
cargo test -p poz2-sim --lib faction_behavioral_parity_tests
cargo test -p poz2-sim --lib report_duel_bench -- --ignored --nocapture
```

## SU-76 against Jagdpanzer IV

With the game installed, both units already carried their retail numbers:

| | Health | Front / rear armor | Target size | Sight | Damage | Range | Accuracy | Penetration |
|---|---|---|---|---|---|---|---|---|
| Jagdpanzer IV | 640 | 230 / 80 | 17 | 45 | 160 | 60 | .06 / .05 / .04 | 200 / 185 / 170 |
| SU-76M | 400 | 70 / 35 | 20 | 35 | 120 | 60 | .05 / .04 / .0375 | 180 / 170 / 160 |

The Jagdpanzer won every plain duel, 20-0 at 20, 35, 45 and 58 m, and 197 of 200 on five retail
maps (the other three were undecided). It also won 20-0 from a bad hull angle, against two
SU-76s, and with Conscripts standing nearer than the SU-76. v0.95.2 gave the same result.

**One loss was reproduced.** Given an attack order on an infantry squad, the Jagdpanzer keeps its
gun on that squad while an SU-76 shoots it, and loses 0-20. This is still so after the audit: an
attack order names one target, and the archive does not say whether the retail game ever overrides
it. This is the likeliest source of the playtest reports, but it is an inference; no replay of
such a fight was available.

Two things were fixed on the way:

- The gun also stayed silent after the ordered target was lost in the fog. It now fires at what it
  can see. This did not change the 20-seed Jagdpanzer result (20-0 before and after once the squad
  is lost), because the order ends soon afterwards anyway.
- The built-in Jagdpanzer row, used without the installed game, had 140 / 60 armor, 120 damage and
  target size 20. It now has the retail row. It won 20-0 with the old row too.

## British officer

No production card listed the officer (`air_support_officer_squad_mp`), so nobody could train him.
He now trains at the Platoon Command Post for 300 manpower: four men, 28 s, population 8, one at a
time, capture rate x1.25. His Heroic Charge and Recon Sweep were stand-ins and are now real (see
below).

`forward_observation_squad_mp` and `brit_medic_squad_mp` exist in the archive but are not on a
building list that was found, so they were left out. The Valentine observation tank was already
available through its commander.

## Fixed

| Area | Before | Now |
|---|---|---|
| British officer | Could not be trained | Trains at the Platoon Command Post |
| Heroic Charge | +10 % accuracy for the officer himself | 15 s on another friendly infantry squad: accuracy x1.2, received accuracy x0.8 |
| Officer Recon Sweep | Marked one target | Flies a recon plane |
| Pathfinder beacon | Pressed as a squad ability, gave an accuracy bonus | Places the radio beacon |
| Attack Ground, mortars | Burst on the exact point on the tick of the order, at any distance | Lays, aims, scatters, and refuses inside minimum range |
| Attack Ground, all shells | Full damage to every man in the blast: a sniper died 4 m away | Each man takes damage by his own distance |
| Medics in a blast | Never less than 15 % damage | Same falloff as everyone else |
| Attack order, target lost in fog | Gun stayed silent | Fires at visible enemies |
| Built-in stats, no game installed | Ten assault guns and tank destroyers shared two guessed hulls; six other vehicles and the mortar cadence were off | Retail rows |

The remaining laws needed no fix: directional cover and its loss within 10 m, retreat, pinning,
firing reveals, front and rear penetration, turret tracking, houses stopping shells, the PaK 43,
anti-tank guns reversing, and command experience.

## Rosters

Every army climbed its tech tree by its own orders, on built-in and on live stats. Every unit
offered was trained, had health and population, and damaged a target. So did every commander unit
trained at a base and every commander call-in, on live stats. Four emplacements (Bofors,
17-pounder, mortar pit, PaK 43) opened fire. The officer was the only core unit found missing.
Supply trucks and the ambulance carry no gun, as in retail.

## Abilities

Each listed ability was triggered next to a twin match in which nobody pressed the button.

| Army | Triggered in the new suite | Covered by existing tests |
|---|---|---|
| UKF | Churchill grenade, War Speed (Hammer only), heavy Gammon (Hammer only), Mills bomb, five officer abilities | Heavy Engineers, weapon racks, forward assembly |
| OKW | Combat Blitz, Goliath blast and crater, booby trap, salvage, Panzerfaust, Valiant Assault duration | sWS truck, King Tiger, forward retreat, Prioritize Vehicles, cover camouflage, G43, trap refund, For the Fatherland |
| Wehrmacht | Brummbar barrage, leFH 18 barrage and airburst, bundled grenade, Panzerfaust | LMG handoff and repurchase, sniper aim, S-mines, Panzergrenadier suppression |
| Soviet | KV-8 gun toggle and no Hull Down, flame splash, ram, AT grenade, Merge, Molotov, ZiS-3 barrage | Maxim setup, AT grenade recharge, gun reversing |
| USF | Major's retreat point, beacon, crew repair, HE / AP toggle, white phosphorus, grenade, rifle grenade | Weapon racks, crew dismount and veterancy, phosphorus drain |

`live_m72_every_active_ability_takes_effect` also presses every ability button of every squad.

## Duel bench

Twenty seeds each, live stats, neither side given orders except where they close in. "Keeps" is the
winner's average remaining health. These are results after the audit. The full bench was not run on
v0.96.0; only the Jagdpanzer duel was, with the same 20-0.

| First v second | Distance | Ground | Wins | Seconds | Keeps |
|---|---|---|---|---|---|
| Jagdpanzer IV v SU-76 | 35 m | open | 20-0 | 10 | 81 % |
| Jagdpanzer IV v SU-76 | 50 m | open | 20-0 | 12 | 84 % |
| Sturmpioneers v Conscripts | 5 m | open | 20-0 | 8 | 68 % |
| Sturmpioneers v Conscripts | 5 m | Conscripts behind sandbags | 20-0 | 8 | 68 % |
| Sturmpioneers v Conscripts | 25 m | Conscripts behind sandbags | 0-20 | 33 | 88 % |
| Infantry Section v Grenadiers | 25 m | both behind sandbags | 16-4 | 152 | 28 / 26 % |
| Infantry Section v Grenadiers | 25 m | open | 14-6 | 35 | 35 / 25 % |
| Infantry Section v Grenadiers | 40 m | closing in | 14-6 | 45 | 40 / 28 % |
| Panzergrenadiers v Conscripts | 10 m | open | 20-0 | 10 | 66 % |
| Panzergrenadiers v Conscripts | 25 m | open | 20-0 | 23 | 66 % |
| T-34/76 v Panzer IV | 30 m | open | 4-15, 1 undecided | 35 | 37 / 61 % |
| T-34/76 v Panzer IV | 45 m | closing in | 8-12 | 47 | 35 / 48 % |
| Churchill Mk VII v PaK 40 | 40 m | open | 2-18 | 45 | 14 / 61 % |
| Riflemen v Volksgrenadiers | 20 m | open | 14-6 | 39 | 29 / 17 % |
| Riflemen v Volksgrenadiers | 30 m | closing in | 11-9 | 55 | 33 / 20 % |
| Combat Engineers, flamethrower v Grenadiers | 15 m | open | 0-20 | 18 | 42 % |
| Combat Engineers, flamethrower v Grenadiers | 15 m | Grenadiers behind sandbags | 4-16 | 19 | 10 / 21 % |
| Combat Engineers, flamethrower v Grenadiers | 15 m | Grenadiers in a house | 20-0 | 9 | 57 % |
| Combat Engineers, carbines only v Grenadiers | 15 m | Grenadiers behind sandbags | 0-20 | 16 | 91 % |

- Sandbags change nothing at 5 m, and Panzergrenadiers inflicted no suppression at all.
- The Churchill (1400 health) stands still in front of the gun and lasts about 45 s.
- The flamethrower burns men behind sandbags harder (x1.25 in the archive), and they stand closer
  together there.
- The test bands follow these results and the unit cards. They are not measurements of the retail
  game.

## Remaining gaps

- **Attack orders on infantry.** Whether retail holds the gun on the ordered target under fire from
  a tank needs a recording from the retail game.
- **Recon planes** reveal a 40 m lane. The archive gives the plane an outer sight of 100 m.
- **Valiant Assault** lasts 25 s here. The archive has 45 s and 60 s, and its card text says 30 s.
- **The AI** does not train the British officer.
- **Retail gating** of the British medic squad and the OKW infrared half-track was not settled.
- **Built-in stats** of other infantry, light vehicles and call-ins remain approximate. On them the
  Churchill AVRE and the Land Mattress damaged nothing; both work on live stats.
- **Officer interface.** His tile uses the existing British card code. The render tests pass, but
  the tile was not checked on screen, and he has no row in the render crate's squad asset audit.

## Compatibility

The officer changes what the loader reads, so `OFFICIAL_VANILLA_STATS_HASH` was retaken. Clients
that compare it will not match v0.96.0.
