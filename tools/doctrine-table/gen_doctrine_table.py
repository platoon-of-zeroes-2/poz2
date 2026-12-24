#!/usr/bin/env python3
"""Generate `crates/poz2-sim/src/doctrine_table.rs` from the retail commander catalog.

The catalog is the commander export kept outside git (decoded from the installed game's
`AttribArchive.sga`):

    python3 -I tools/doctrine-table/gen_doctrine_table.py \
        ~/data-home/ai-data/opencoh2-decompile/commanders-catalog.json \
        crates/poz2-sim/src/doctrine_table.rs

The table holds the reference graph of every commander ability the 67 retail multiplayer
commanders slot (which squad blueprints, abilities, upgrades and weapons each one uses),
plus the catalog's CP, cost and recharge numbers as the fallback when no install is mounted.
`ArmyStatsDb::load_from_vfs` re-reads the numbers, names and icons live from the archive,
and the stats test `doctrine_table_matches_the_installed_game` checks the references.

The catalog files a dozen unit unlocks as plain passive upgrades with no squad (their
squads require the upgrade instead of naming it); `OVERRIDES` gives those their squad from
the archive's own `attrib/sbps` listing.
"""

import json
import sys

# key -> (kind, [sbps paths]). Kinds: CallIn, Strike, Overwatch, Recon, Buff, Airdrop,
# Emplacement, Trap, Passive.
SB = "attrib/sbps/races/"
OVERRIDES = {
    "paradrop_anti_tank_gun": ("CallIn", [SB + "aef/team_weapons/m1_57mm_at_gun_squad/m1_57mm_at_gun_squad_mp.rgd"]),
    "paradrop_machine_gun": ("CallIn", [SB + "aef/team_weapons/m2hb_50cal_hmg_squad/m2hb_50cal_hmg_squad_mp.rgd"]),
    "paradropped_support_drop": ("CallIn", [SB + "aef/soldiers/paratrooper_squad/paratrooper_combat_group_squad_mp.rgd"]),
    "paratroopers_mp": ("CallIn", [SB + "aef/soldiers/paratrooper_squad/paratrooper_squad_mp.rgd"]),
    "pathfinders": ("CallIn", [SB + "aef/soldiers/pathfinder_squad/pathfinder_squad_mp.rgd"]),
    "m5_halftrack_brits": ("CallIn", [SB + "british/vehicles/m5_halftrack_squad/m5_halftrack_squad_brits_mp.rgd"]),
    "mortar_81mm": ("CallIn", [SB + "british/team_weapons/m1_81mm_mortar_squad/m1_81mm_mortar_british_squad_mp.rgd"]),
    "raid_tommys": ("CallIn", [SB + "british/soldiers/tommy_squad/tommy_squad_raid_mp.rgd"]),
    "ml_20_howitzer_unlock": ("CallIn", [SB + "soviet/vehicles/m1937_152mm_ml_20_artillery/m1937_152mm_ml_20_artillery_mp.rgd"]),
    "howtizer_203mm": ("CallIn", [SB + "soviet/vehicles/m1931_203mm_b-4_howitzer_artillery/m1931_203mm_b-4_howitzer_artillery_commander_mp.rgd"]),
    "dshk_machinegun_paradrop": ("CallIn", [SB + "soviet/soldiers/dshk_38_hmg_squad/dshk_38_hmg_squad_mp.rgd"]),
    "guards_airbourne_troops": ("CallIn", [SB + "soviet/soldiers/troops/guards_airbourne_mp.rgd"]),
    "fallschrimjager_dispatch": ("CallIn", [SB + "west_german/soldiers/fallschirmjager_squad/fallschirmjager_squad_mp.rgd"]),
    "opel_blitz_dispatch": ("CallIn", [SB + "west_german/vehicles/opel_blitz_squad/opel_blitz_squad_mp.rgd"]),
    "relief_infantry": ("CallIn", [SB + "german/soldiers/grenadier_squad/assault_grenadier_squad_mp.rgd"]),
    "howitzer_105mm_emplacement": ("CallIn", [SB + "german/vehicles/howitzer_105mm_le_fh18_artillery/howitzer_105mm_le_fh18_artillery_mp.rgd"]),
    "howitzer_105mm_emplacement_okw": ("CallIn", [SB + "west_german/vehicles/howitzer_105mm_le_fh18_artillery/okw_howitzer_105mm_le_fh18_artillery_mp.rgd"]),
    "weapon_crate_drop": ("Airdrop", []),
    "reinforce_the_front": ("Airdrop", []),
    "m83_cluster_mines": ("Trap", []),
    "mark_vehicle": ("Buff", []),
}

KIND = {
    "unit_callin": "CallIn",
    "offmap_strike": "Strike",
    "overwatch": "Overwatch",
    "recon": "Recon",
    "active_buff": "Buff",
    "airdrop": "Airdrop",
    "emplacement": "Emplacement",
    "trap": "Trap",
    "passive_upgrade": "Passive",
}


def stem(path):
    return path.rsplit("/", 1)[-1][:-4] if path.endswith(".rgd") else path


def rs(s):
    return json.dumps(s, ensure_ascii=False)


def callin_squads(paths, race):
    mp = [p for p in paths if p.endswith("_mp.rgd") and "/campaign/" not in p]
    # Plane and glider carriers are not the squad that fights.
    mp = [p for p in mp if "/paradrop_plane/" not in p and "/glider/" not in p]
    # A reference into another army's folder is a shared requirement, not the call-in.
    own = [p for p in mp if p.split("/")[3:4] == [race]]
    return own or mp or paths[:1]


def main():
    catalog, out = sys.argv[1], sys.argv[2]
    with open(catalog, encoding="utf-8") as fh:
        rows = json.load(fh)
    seen = {}
    for commander in rows:
        if commander["origin"] != "standard" or commander["pool"] != "multiplayer":
            continue
        for ability in commander["abilities"]:
            seen.setdefault(ability["ability_rgd_path"], ability)
    lines = []
    for path in sorted(seen):
        a = seen[path]
        key = stem(path)
        refs = a["references"]
        kind = KIND[a["kind"]]
        squads = []
        if key in OVERRIDES:
            kind, squads = OVERRIDES[key]
        elif kind == "CallIn":
            squads = callin_squads(refs["sbps"], path.split("/")[2])
        abilities = sorted({stem(p) for p in refs["ability"]})
        weapons = sorted({stem(p) for p in refs["weapons"]})
        # The catalog lists every upgrade the card touches; the one it grants
        # (`commander_ability_bag.upgrade`) is named after the card when there is one.
        ups = [stem(p) for p in refs["upgrade"]]
        upgrade = next((u for u in ups if u in (key, key + "_mp")), ups[0] if ups else "")
        lines.append(
            "    da({}, {}, {}, DK::{}, {}, {:.1f}, {:.1f}, {:.1f}, {:.1f}, &[{}], &[{}], {}, &[{}]),".format(
                rs(path),
                rs(a["name"]),
                rs(a["icon_name"]),
                kind,
                int(a["cp_required"]),
                float(a["cost_mp"]),
                float(a["cost_mun"]),
                float(a["cost_fuel"]),
                float(a["recharge_secs"]),
                ", ".join(rs(s) for s in squads),
                ", ".join(rs(s) for s in abilities),
                rs(upgrade),
                ", ".join(rs(s) for s in weapons),
            )
        )
    header = (
        "// @generated by tools/doctrine-table/gen_doctrine_table.py from the retail commander\n"
        "// catalog (decoded from the installed game's AttribArchive.sga). Do not edit by hand;\n"
        "// the stats test `doctrine_table_matches_the_installed_game` checks it against the\n"
        "// mounted archive.\n\n"
        "use crate::doctrine::{da, DoctrineAbility, DoctrineKind as DK};\n\n"
        "/// Every commander ability the 67 retail multiplayer commanders slot, by archive path\n"
        f"/// ({len(lines)} rows).\n"
        "#[rustfmt::skip]\n"
        "pub static RETAIL_DOCTRINE_ABILITIES: &[DoctrineAbility] = &[\n"
    )
    with open(out, "w", encoding="utf-8") as fh:
        fh.write(header + "\n".join(lines) + "\n];\n")
    print(f"{len(lines)} doctrine abilities -> {out}")


if __name__ == "__main__":
    main()
