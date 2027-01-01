//! Milestone 26 Lane B: the retail animated mouse cursors.
//!
//! Retail CoH2 draws its own pointer from `data/art/cursor/`:
//!
//! - `cursorlist.lua` lists every cursor `Name` with its `XHotspot` / `YHotspot` (the pixel
//!   that is the click point), or an `Alias` of another cursor (`modal_*_cancel` → `cant_move`).
//! - `<name>/cursor.lua` holds `cursorparameters.AnimationDuration` (seconds per loop; the
//!   red attack reticle is `.5`) and sometimes its own hotspot.
//! - `<name>/<name>_NNNNN.rgt` (or `<name>NNNNN.rgt`, or one `<name>/<any>.rgt`) are the
//!   animation frames; single-frame cursors may also sit at `data/art/cursor/<name>.rgt`.
//!
//! [`RetailCursorPlugin`] decodes the cursors POZ2 uses once the mounted VFS is
//! available, hides the OS pointer while the retail one is drawn, and draws the active
//! cursor as a top-layer UI image at `cursor - hotspot`, divided by [`UiScale`] so the
//! hotspot pixel is exact at every HUD scale. With no install (headless runs, tests) it
//! leaves the OS pointer alone.

use std::collections::HashMap;

use bevy::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::window::{CursorOptions, PrimaryWindow};
use poz2_art::rgt::RgtTexture;
use poz2_vfs::{Vfs, normalize_vfs_path};

use crate::input::{PlacementMode, PlayerControlState};

/// Folder of the retail cursors inside the VFS.
pub const CURSOR_DIR: &str = "data/art/cursor";
/// The retail cursor table (names, hotspots, aliases).
pub const CURSOR_LIST_PATH: &str = "data/art/cursor/cursorlist.lua";
/// Loop length when a cursor folder has no `cursor.lua` (retail default is one second).
pub const DEFAULT_ANIMATION_SECS: f32 = 1.0;
/// UI layer of the cursor: above every menu, modal and tooltip.
pub const CURSOR_Z: i32 = 10_000;
/// How close (metres) the hover point must be to a squad for it to count as hovered.
pub const HOVER_SQUAD_RADIUS_M: f32 = 2.6;

/// One `cursorlist.lua` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorListEntry {
    pub name: String,
    pub hotspot: Option<(u32, u32)>,
    pub alias: Option<String>,
}

/// `cursorparameters` of one `<name>/cursor.lua`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CursorParams {
    pub animation_duration: Option<f32>,
    pub hotspot: Option<(u32, u32)>,
}

/// Lines of a Lua file without `--` comments.
fn strip_lua_comments(text: &str) -> String {
    text.lines()
        .map(|line| line.split("--").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `key = value` pairs of a flat Lua table body (`Name = "x", XHotspot = 17, ...`).
fn lua_pairs(body: &str) -> Vec<(String, String)> {
    body.split([',', '\n'])
        .filter_map(|piece| {
            let (k, v) = piece.split_once('=')?;
            let key = k.trim().trim_matches(['{', '}']).trim();
            let val = v.trim().trim_matches(['{', '}']).trim().trim_matches('"');
            (!key.is_empty() && !val.is_empty()).then(|| (key.to_string(), val.to_string()))
        })
        .collect()
}

/// Parse a Lua number the way the retail files write them (`.5`, `1.25`, `17`).
fn lua_number(text: &str) -> Option<f32> {
    let t = text.trim();
    let t = if t.starts_with('.') {
        format!("0{t}")
    } else {
        t.to_string()
    };
    t.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// Parse `cursorlist.lua`: every inner `{ ... }` block of the top-level table.
pub fn parse_cursor_list(text: &str) -> Vec<CursorListEntry> {
    let text = strip_lua_comments(text);
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut block = String::new();
    for ch in text.chars() {
        match ch {
            '{' => {
                depth += 1;
                if depth == 2 {
                    block.clear();
                }
            }
            '}' => {
                if depth == 2 {
                    let mut name = None;
                    let (mut hx, mut hy, mut alias) = (None, None, None);
                    for (k, v) in lua_pairs(&block) {
                        match k.as_str() {
                            "Name" => name = Some(v),
                            "XHotspot" => hx = lua_number(&v).map(|n| n.max(0.0) as u32),
                            "YHotspot" => hy = lua_number(&v).map(|n| n.max(0.0) as u32),
                            "Alias" => alias = Some(v),
                            _ => {}
                        }
                    }
                    if let Some(name) = name {
                        out.push(CursorListEntry {
                            name,
                            hotspot: hx.zip(hy),
                            alias,
                        });
                    }
                }
                depth = depth.saturating_sub(1);
            }
            _ if depth == 2 => block.push(ch),
            _ => {}
        }
    }
    out
}

/// Parse a `<name>/cursor.lua` (`cursorparameters = { AnimationDuration = .5, ... }`).
pub fn parse_cursor_params(text: &str) -> CursorParams {
    let text = strip_lua_comments(text);
    let body = text
        .split_once('{')
        .map(|(_, rest)| rest.rsplit_once('}').map_or(rest, |(b, _)| b))
        .unwrap_or("");
    let mut params = CursorParams::default();
    let (mut hx, mut hy) = (None, None);
    for (k, v) in lua_pairs(body) {
        match k.as_str() {
            "AnimationDuration" => params.animation_duration = lua_number(&v).filter(|d| *d > 0.0),
            "XHotspot" => hx = lua_number(&v).map(|n| n.max(0.0) as u32),
            "YHotspot" => hy = lua_number(&v).map(|n| n.max(0.0) as u32),
            _ => {}
        }
    }
    params.hotspot = hx.zip(hy);
    params
}

/// The `.rgt` frames of cursor `name`, in frame order: every `.rgt` directly inside
/// `data/art/cursor/<name>/`, else the single `data/art/cursor/<name>.rgt`.
pub fn cursor_frame_paths<'a>(paths: impl IntoIterator<Item = &'a str>, name: &str) -> Vec<String> {
    let name = name.to_ascii_lowercase();
    let folder = format!("{CURSOR_DIR}/{name}/");
    let single = format!("{CURSOR_DIR}/{name}.rgt");
    let mut frames = Vec::new();
    let mut has_single = false;
    for raw in paths {
        let p = normalize_vfs_path(raw);
        if let Some(rest) = p.strip_prefix(&folder) {
            if rest.ends_with(".rgt") && !rest.contains('/') {
                frames.push(p.clone());
            }
        } else if p == single {
            has_single = true;
        }
    }
    frames.sort();
    frames.dedup();
    if frames.is_empty() && has_single {
        frames.push(single);
    }
    frames
}

/// Index of the frame to show `elapsed` seconds into a `duration`-second loop of `count`.
pub fn cursor_frame_index(elapsed: f32, duration: f32, count: usize) -> usize {
    if count <= 1 || !elapsed.is_finite() || duration.is_nan() || duration <= 0.0 {
        return 0;
    }
    let phase = (elapsed / duration).rem_euclid(1.0);
    ((phase * count as f32) as usize).min(count - 1)
}

/// One decoded RGBA8 cursor frame.
#[derive(Debug, Clone)]
pub struct CursorFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A retail cursor decoded from the VFS, before upload to the GPU.
#[derive(Debug, Clone)]
pub struct DecodedCursor {
    pub name: String,
    pub hotspot: (u32, u32),
    pub duration: f32,
    pub frames: Vec<CursorFrame>,
}

/// Follow `Alias` rows (`modal_attack_cancel` → `cant_move`) to the cursor that has art.
pub fn resolve_cursor_alias<'a>(list: &'a [CursorListEntry], name: &str) -> Option<&'a CursorListEntry> {
    let mut current = list.iter().find(|e| e.name.eq_ignore_ascii_case(name))?;
    for _ in 0..4 {
        match &current.alias {
            Some(alias) => current = list.iter().find(|e| e.name.eq_ignore_ascii_case(alias))?,
            None => return Some(current),
        }
    }
    None
}

/// Decode cursor `name` (alias followed) from the mounted VFS.
pub fn load_decoded_cursor(vfs: &Vfs, list: &[CursorListEntry], name: &str) -> Option<DecodedCursor> {
    let entry = resolve_cursor_alias(list, name);
    let art_name = entry.map_or(name, |e| e.name.as_str());
    let params = vfs
        .read(&format!("{CURSOR_DIR}/{art_name}/cursor.lua"))
        .ok()
        .map(|bytes| parse_cursor_params(&String::from_utf8_lossy(&bytes)))
        .unwrap_or_default();
    let paths: Vec<&str> = vfs
        .iter()
        .map(|e| e.vfs_path.as_str())
        .filter(|p| p.starts_with(CURSOR_DIR))
        .collect();
    let mut frames = Vec::new();
    for path in cursor_frame_paths(paths, art_name) {
        let Ok(bytes) = vfs.read(&path) else { continue };
        let Ok(tex) = RgtTexture::parse(&bytes) else { continue };
        let rgba = tex.decode_rgba8();
        if tex.width == 0 || tex.height == 0 || rgba.len() < (tex.width * tex.height * 4) as usize {
            continue;
        }
        frames.push(CursorFrame {
            width: tex.width,
            height: tex.height,
            rgba,
        });
    }
    if frames.is_empty() {
        return None;
    }
    let hotspot = entry
        .and_then(|e| e.hotspot)
        .or(params.hotspot)
        .unwrap_or((0, 0));
    Some(DecodedCursor {
        name: art_name.to_string(),
        hotspot,
        duration: params.animation_duration.unwrap_or(DEFAULT_ANIMATION_SECS),
        frames,
    })
}

/// What the pointer is doing, which picks the retail cursor art.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CursorKind {
    #[default]
    Default,
    /// Units selected, hovering an enemy: the animated red reticle.
    Attack,
    /// Nothing selected, hovering an enemy.
    Enemy,
    /// Units selected, hovering a friendly unit.
    Ally,
    AttackMove,
    AttackGround,
    /// Grenades, smoke, barrages, commander and kit abilities aimed at the ground.
    Ability,
    Build,
    Repair,
    ReverseMove,
    /// Infantry selected, hovering a garrisonable building.
    Garrison,
    /// Infantry selected, hovering a decrewed team weapon, or a weapon rack they can use.
    Recrew,
    /// Infantry selected, hovering low cover they would vault.
    Vault,
    CoverHeavy,
    CoverLight,
    CoverNegative,
    DeepSnow,
    DeepMud,
    /// BUG-166: the pointer is off the playable map, where no order goes. Drawn as a red
    /// no-entry sign ([`no_entry_sign`]) in place of the small retail `cant_move` arrow.
    CantMove,
}

impl CursorKind {
    /// Every kind, in a fixed order (the cursors the plugin decodes).
    pub const ALL: [CursorKind; 19] = [
        CursorKind::Default,
        CursorKind::Attack,
        CursorKind::Enemy,
        CursorKind::Ally,
        CursorKind::AttackMove,
        CursorKind::AttackGround,
        CursorKind::Ability,
        CursorKind::Build,
        CursorKind::Repair,
        CursorKind::ReverseMove,
        CursorKind::Garrison,
        CursorKind::Recrew,
        CursorKind::Vault,
        CursorKind::CoverHeavy,
        CursorKind::CoverLight,
        CursorKind::CoverNegative,
        CursorKind::DeepSnow,
        CursorKind::DeepMud,
        CursorKind::CantMove,
    ];

    /// The retail `cursorlist.lua` name.
    pub fn retail_name(self) -> &'static str {
        match self {
            CursorKind::Default => "default",
            CursorKind::Attack => "attack",
            CursorKind::Enemy => "enemy",
            CursorKind::Ally => "ally",
            CursorKind::AttackMove => "modal_attack_move",
            CursorKind::AttackGround => "modal_attack_ground",
            CursorKind::Ability => "modal_ability",
            CursorKind::Build => "modal_build",
            CursorKind::Repair => "modal_repair",
            CursorKind::ReverseMove => "modal_reverse_move",
            CursorKind::Garrison => "modal_load",
            CursorKind::Recrew => "modal_pickup_slotitem",
            CursorKind::Vault => "modal_vault",
            CursorKind::CoverHeavy => "cursor_cover_area_heavy",
            CursorKind::CoverLight => "cursor_cover_area_light",
            CursorKind::CoverNegative => "cursor_cover_negative",
            CursorKind::DeepSnow => "deep_snow",
            CursorKind::DeepMud => "deep_mud",
            CursorKind::CantMove => "cant_move",
        }
    }
}

/// The modal (armed order) part of the cursor context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModalCursor {
    #[default]
    None,
    AttackMove,
    AttackGround,
    Ability,
    Build,
    Repair,
    ReverseMove,
}

/// Retail deep-terrain movement penalties under the cursor. The sim has no deep snow or
/// deep mud ground data yet, so nothing sets this outside tests; the cursors are loaded
/// and [`select_cursor_kind`] honours it as soon as a terrain query exists.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainCursor {
    DeepSnow,
    DeepMud,
}

/// Everything [`select_cursor_kind`] looks at.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CursorContextInput {
    /// The pointer is over a HUD button, menu or the minimap.
    pub over_ui: bool,
    pub modal: ModalCursor,
    pub has_selection: bool,
    /// The selection holds infantry (cover and garrison cursors are infantry-only).
    pub selection_has_infantry: bool,
    pub hover_enemy: bool,
    pub hover_friendly: bool,
    pub hover_garrison: bool,
    pub hover_recrew: bool,
    pub hover_vault: bool,
    /// A weapon rack, or a badge over one, that a selected squad can take a weapon from
    /// (retail `modal_pickup_slotitem`, the grabbing hand).
    pub hover_rack: bool,
    /// An unfinished or damaged friendly building or field defense a selected squad can
    /// build, assist or repair (retail build / repair cursor).
    pub hover_build_site: bool,
    /// Milestone 44: a tank wreck a selected squad can salvage, or a damaged or collapsed
    /// bridge a selected engineer can repair (retail repair cursor).
    pub hover_salvage_site: bool,
    /// BUG-287: map barbed wire a selected squad's wire cutters would cut.
    pub hover_cut_wire: bool,
    /// Milestone 56 (BUG-120): a damaged friendly vehicle a selected repairer would repair on
    /// right click (retail `modal_repair` wrench).
    pub hover_repair_vehicle: bool,
    /// Conscript Merge is armed and the pointer is on a friendly squad that can take it.
    pub hover_merge_target: bool,
    /// Attack-Move is armed and the pointer is on a downed team weapon to destroy.
    pub hover_abandoned_weapon: bool,
    /// Milestone 39: the pointer is on a visible, targetable enemy demolition charge and a
    /// selected combat squad can shoot it (right click or `A`-click attacks it).
    pub hover_demo_charge: bool,
    /// M58 R4 (BUG-148): a friendly transport with a free seat that a right click would
    /// board a selected squad into (retail `modal_load`).
    pub hover_board_transport: bool,
    pub cover: Option<crate::gui::CoverTier>,
    pub terrain: Option<TerrainCursor>,
    /// BUG-166: the pointer is outside the playable map, where clicks order nothing.
    pub off_map: bool,
}

/// Which retail cursor the context calls for (retail priority: UI, armed order, enemy,
/// friendly / interact, cover, deep terrain, default).
pub fn select_cursor_kind(input: &CursorContextInput) -> CursorKind {
    use crate::gui::CoverTier;
    if input.over_ui {
        return CursorKind::Default;
    }
    // BUG-166: off the playable map no order goes anywhere.
    if input.off_map {
        return CursorKind::CantMove;
    }
    // `A`-click on a downed team weapon shoots it: the red attack reticle.
    if input.modal == ModalCursor::AttackMove && input.hover_abandoned_weapon {
        return CursorKind::Attack;
    }
    // An enemy demolition charge a selected squad can shoot: right click or `A`-click
    // attacks it, so the pointer is the attack reticle (Milestone 39).
    if input.hover_demo_charge
        && input.has_selection
        && matches!(input.modal, ModalCursor::None | ModalCursor::AttackMove)
    {
        return CursorKind::Attack;
    }
    // Armed Conscript Merge over a squad that can take it: the ally pointer.
    if input.hover_merge_target && input.has_selection {
        return CursorKind::Ally;
    }
    match input.modal {
        ModalCursor::AttackMove => return CursorKind::AttackMove,
        ModalCursor::AttackGround => return CursorKind::AttackGround,
        ModalCursor::Ability => return CursorKind::Ability,
        ModalCursor::Build => return CursorKind::Build,
        ModalCursor::Repair => return CursorKind::Repair,
        ModalCursor::ReverseMove => return CursorKind::ReverseMove,
        ModalCursor::None => {}
    }
    if input.has_selection && input.selection_has_infantry && (input.hover_recrew || input.hover_rack) {
        return CursorKind::Recrew;
    }
    if input.hover_enemy {
        return if input.has_selection {
            CursorKind::Attack
        } else {
            CursorKind::Enemy
        };
    }
    if !input.has_selection {
        return CursorKind::Default;
    }
    // Unfinished or damaged friendly structure a selected squad can work on.
    if input.hover_build_site || input.hover_salvage_site || input.hover_repair_vehicle || input.hover_cut_wire {
        return CursorKind::Repair;
    }
    // A transport with room for the selection: the load pointer, not the ally one.
    if input.hover_board_transport {
        return CursorKind::Garrison;
    }
    if input.hover_friendly {
        return CursorKind::Ally;
    }
    if input.selection_has_infantry {
        if input.hover_recrew {
            return CursorKind::Recrew;
        }
        if input.hover_garrison {
            return CursorKind::Garrison;
        }
        if input.hover_vault {
            return CursorKind::Vault;
        }
        match input.cover {
            Some(CoverTier::Heavy) => return CursorKind::CoverHeavy,
            Some(CoverTier::Light) => return CursorKind::CoverLight,
            Some(CoverTier::Negative) => return CursorKind::CoverNegative,
            Some(CoverTier::Open) | None => {}
        }
    }
    match input.terrain {
        Some(TerrainCursor::DeepSnow) => CursorKind::DeepSnow,
        Some(TerrainCursor::DeepMud) => CursorKind::DeepMud,
        None => CursorKind::Default,
    }
}

/// The modal cursor of an armed placement mode or command-card order.
pub fn modal_cursor_for(ctrl: &PlayerControlState) -> ModalCursor {
    if ctrl.arm_kit_ability.is_some()
        || ctrl.arm_radio_beacon
        || ctrl.arm_tripwire_flare
        || ctrl.arm_target_weak_point
        || ctrl.arm_base_artillery.is_some()
        || ctrl.arm_emplacement_ability.is_some()
    {
        return ModalCursor::Ability;
    }
    match ctrl.mode {
        PlacementMode::Normal => ModalCursor::None,
        PlacementMode::AttackMove => ModalCursor::AttackMove,
        PlacementMode::AttackGround => ModalCursor::AttackGround,
        PlacementMode::ReverseMove => ModalCursor::ReverseMove,
        PlacementMode::Repair => ModalCursor::Repair,
        PlacementMode::Build(_) | PlacementMode::BuildDefense(_) | PlacementMode::BuildRetail(_) => {
            ModalCursor::Build
        }
        _ => ModalCursor::Ability,
    }
}

/// A decoded cursor uploaded as Bevy images.
#[derive(Debug, Clone)]
pub struct RetailCursorAnim {
    pub hotspot: (u32, u32),
    pub size: (u32, u32),
    pub duration: f32,
    pub frames: Vec<Handle<Image>>,
}

/// Every retail cursor that decoded, keyed by [`CursorKind`]. Inserted once; empty when
/// the install is missing, so the OS pointer stays.
#[derive(Resource, Default)]
pub struct RetailCursorBank {
    pub cursors: HashMap<CursorKind, RetailCursorAnim>,
}

impl RetailCursorBank {
    /// The art for `kind`, falling back to the default pointer.
    pub fn get(&self, kind: CursorKind) -> Option<(CursorKind, &RetailCursorAnim)> {
        self.cursors
            .get(&kind)
            .map(|a| (kind, a))
            .or_else(|| self.cursors.get(&CursorKind::Default).map(|a| (CursorKind::Default, a)))
    }

    /// Whether the retail pointer can be drawn at all.
    pub fn ready(&self) -> bool {
        self.cursors.contains_key(&CursorKind::Default)
    }
}

/// Current cursor context and when it started (animations restart on a change).
#[derive(Resource, Debug, Default)]
pub struct RetailCursorState {
    pub kind: CursorKind,
    pub since_secs: f32,
}

/// Marks the cursor image node.
#[derive(Component)]
pub struct RetailCursorImage;

/// Draws the retail animated cursors. Needs `crate::VfsResource`; without it nothing changes.
pub struct RetailCursorPlugin;

impl Plugin for RetailCursorPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RetailCursorState>().add_systems(
            Update,
            (
                load_retail_cursor_bank,
                select_retail_cursor_context,
                draw_retail_cursor,
            )
                .chain()
                .after(crate::input::handle_player_rts_input),
        );
    }
}

/// Off the card until the pointer looks like it ([`crate::on_first_use`]): the install has about
/// a thousand frames, and a match shows a few of them.
fn frame_image(frame: CursorFrame) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: frame.width,
            height: frame.height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        frame.rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD,
    );
    image.texture_descriptor.label = Some("pointers");
    image
}

/// Side of the no-entry sign on the screen (px), and of its picture: twice that, so that it stays
/// crisp on a screen that magnifies the window.
const NO_ENTRY_SIZE_PX: u32 = 36;
const NO_ENTRY_PX: u32 = 2 * NO_ENTRY_SIZE_PX;

/// A red circle with a slash from upper left to lower right, edged in black so that it reads
/// on snow and on the dark ground past the map.
fn no_entry_sign() -> CursorFrame {
    const SUB: u32 = 4;
    let (mid, outer, stroke, edge) = (NO_ENTRY_PX as f32 * 0.5, 31.0f32, 9.2f32, 3.2f32);
    // How far (px) a point lies inside the strokes; negative outside.
    let depth = |x: f32, y: f32| {
        let (x, y) = (x - mid, y - mid);
        let r = x.hypot(y);
        let ring = stroke * 0.5 - (r - (outer - stroke * 0.5)).abs();
        let slash = (stroke * 0.5 - ((x - y) * std::f32::consts::FRAC_1_SQRT_2).abs()).min(outer - r);
        ring.max(slash)
    };
    let mut rgba = Vec::with_capacity((NO_ENTRY_PX * NO_ENTRY_PX * 4) as usize);
    for i in 0..NO_ENTRY_PX * NO_ENTRY_PX {
        let (mut red, mut cover) = (0.0f32, 0.0f32);
        for k in 0..SUB * SUB {
            let at = |p: u32, q: u32| p as f32 + (q as f32 + 0.5) / SUB as f32;
            let d = depth(at(i % NO_ENTRY_PX, k % SUB), at(i / NO_ENTRY_PX, k / SUB));
            red += f32::from(d >= 0.0);
            cover += f32::from(d >= -edge);
        }
        let share = red / cover.max(1.0);
        let shade = |c: f32| (c * share).round() as u8;
        rgba.extend([shade(235.0), shade(28.0), shade(24.0), (cover / (SUB * SUB) as f32 * 255.0).round() as u8]);
    }
    CursorFrame { width: NO_ENTRY_PX, height: NO_ENTRY_PX, rgba }
}

/// Decode the retail cursors from the VFS (every [`CursorKind`]).
pub fn decode_retail_cursors(vfs: &Vfs) -> Vec<(CursorKind, DecodedCursor)> {
    let Ok(bytes) = vfs.read(CURSOR_LIST_PATH) else {
        return Vec::new();
    };
    let list = parse_cursor_list(&String::from_utf8_lossy(&bytes));
    CursorKind::ALL
        .iter()
        .filter_map(|&kind| Some((kind, load_decoded_cursor(vfs, &list, kind.retail_name())?)))
        .collect()
}

/// Build the cursor bank once the mounted VFS is available.
fn load_retail_cursor_bank(
    mut commands: Commands,
    bank: Option<Res<RetailCursorBank>>,
    vfs: Option<Res<crate::VfsResource>>,
    mut images: ResMut<Assets<Image>>,
) {
    if bank.is_some() {
        return;
    }
    let Some(vfs) = vfs else {
        return;
    };
    let mut cursors = HashMap::new();
    let mut names = Vec::new();
    for (kind, decoded) in decode_retail_cursors(&vfs.vfs) {
        names.push(format!("{} ({})", decoded.name, decoded.frames.len()));
        let size = decoded
            .frames
            .first()
            .map_or((32, 32), |f| (f.width, f.height));
        let frames = decoded
            .frames
            .into_iter()
            .map(|f| images.add(frame_image(f)))
            .collect();
        cursors.insert(
            kind,
            RetailCursorAnim {
                hotspot: decoded.hotspot,
                size,
                duration: decoded.duration,
                frames,
            },
        );
    }
    if !cursors.is_empty() {
        let sign = no_entry_sign();
        cursors.insert(
            CursorKind::CantMove,
            RetailCursorAnim {
                hotspot: (NO_ENTRY_SIZE_PX / 2, NO_ENTRY_SIZE_PX / 2),
                size: (NO_ENTRY_SIZE_PX, NO_ENTRY_SIZE_PX),
                duration: 0.0,
                frames: vec![images.add(frame_image(sign))],
            },
        );
        println!(
            "Loaded {} retail animated cursors from data/art/cursor: {}",
            cursors.len(),
            names.join(", ")
        );
    }
    commands.insert_resource(RetailCursorBank { cursors });
}

/// Pick the cursor for this frame from the armed order and what is under the pointer.
#[allow(clippy::too_many_arguments)]
fn select_retail_cursor_context(
    time: Res<Time>,
    ctrl: Option<Res<PlayerControlState>>,
    sim: Option<Res<crate::SimResource>>,
    fog: Option<Res<crate::fog::FogShroudState>>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    pause: Option<Res<crate::gui::PauseMenuState>>,
    minimap: Option<Res<crate::gui::MinimapActionsState>>,
    mut state: ResMut<RetailCursorState>,
) {
    let menu_open = lobby.as_deref().is_some_and(|l| l.open) || pause.as_deref().is_some_and(|p| p.open || p.input_frozen);
    let input = match (ctrl.as_deref(), sim.as_deref()) {
        (Some(ctrl), Some(sim)) if !menu_open => cursor_context_from_world(ctrl, sim, fog.as_deref()),
        _ => CursorContextInput {
            over_ui: true,
            ..default()
        },
    };
    let mut input = input;
    // The minimap Attack Ping waits for a battlefield click: show the ability reticle.
    if minimap.as_deref().is_some_and(|m| m.attack_ping_armed) && input.modal == ModalCursor::None {
        input.modal = ModalCursor::Ability;
    }
    let kind = select_cursor_kind(&input);
    if kind != state.kind {
        state.kind = kind;
        state.since_secs = time.elapsed_secs();
    }
}

/// Read the cursor context out of the control state and the sim world.
pub(crate) fn cursor_context_from_world(
    ctrl: &PlayerControlState,
    sim: &crate::SimResource,
    fog: Option<&crate::fog::FogShroudState>,
) -> CursorContextInput {
    let world = &sim.world;
    let local_pid = sim.local_player_id;
    let local_team = world.players.get(local_pid as usize).map(|p| p.team);
    let selected: Vec<&poz2_sim::Squad> = ctrl
        .selected
        .iter()
        .filter_map(|id| world.squads.get(id))
        .collect();
    let has_selection = !selected.is_empty() || ctrl.selected_building.is_some();
    let selection_has_infantry = selected.iter().any(|s| !s.role.is_vehicle());
    // The maps are pictures of the ground: past the edge of the map they say no too.
    let past_map_edge = ctrl.minimap_off_map || (ctrl.map_cursor.is_some() && ctrl.pointer_off_map);
    let mut input = CursorContextInput {
        over_ui: ctrl.ui_pointer_busy && !past_map_edge,
        modal: modal_cursor_for(ctrl),
        has_selection,
        selection_has_infantry,
        hover_recrew: ctrl.recrew_hover.is_some(),
        hover_vault: ctrl.vault_hover.is_some(),
        hover_rack: ctrl.rack_hover,
        hover_cut_wire: ctrl.wire_hover == Some(crate::input::WireHover::Cut),
        ..default()
    };
    input.off_map = ctrl.pointer_off_map || ctrl.minimap_off_map;
    if input.off_map {
        return input;
    }
    let Some(hit) = ctrl.hover_world else {
        return input;
    };
    input.off_map |= !crate::input::inside_playable(world, hit.x, hit.z);
    if input.off_map {
        return input;
    }
    // On the model of a bunker or a wall it is that one, whatever ground lies behind it.
    let low = ctrl.hover_low.map_or((hit.x, hit.z), |low| (low.x, low.z));
    let visible = |x: f32, z: f32| fog.is_none_or(|f| f.reveals(x, z));
    let r2 = HOVER_SQUAD_RADIUS_M * HOVER_SQUAD_RADIUS_M;
    let nearest = world
        .squads
        .values()
        .filter(|s| s.models > 0)
        .map(|s| ((s.x - hit.x).powi(2) + (s.z - hit.z).powi(2), s))
        .filter(|(d2, _)| *d2 <= r2)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, s)| s);
    // An intact friendly or neutral house a selected squad can enter (retail `modal_load`).
    // M75b (BUG-411): so does a finished friendly slit trench or fighting position.
    input.hover_garrison =
        crate::input::garrison_hover_target(world, local_pid, &ctrl.selected, hit.x, hit.z).is_some()
            || crate::input::fighting_position_at(world, local_pid, &ctrl.selected, low.0, low.1).is_some();
    if let Some(s) = nearest {
        if Some(s.team) == local_team {
            // A friendly squad sitting inside the hovered house is part of the house: the
            // pointer loads into it rather than pointing at the ally.
            input.hover_friendly = !ctrl.selected.contains(&s.id)
                && !(input.hover_garrison && s.garrisoned_in.is_some());
        } else if visible(s.x, s.z) {
            input.hover_enemy = true;
        }
    }
    if !input.hover_enemy {
        // One that was scouted can be attacked in the fog too.
        let known = crate::scouted::Known { world, viewer: local_team };
        input.hover_enemy = known.buildings().into_iter().any(|b| {
            Some(b.team) != local_team && b.hp > 0.0 && (b.x - low.0).powi(2) + (b.z - low.1).powi(2) <= 16.0
        });
    }
    // The armed Salvage says at once whether what lies here can be taken apart.
    if let Some((squad, stem, ..)) = &ctrl.arm_kit_ability
        && crate::input::is_salvage_stem(stem)
        && crate::input::salvage_aim_site(world, *squad, hit.x, hit.z).is_some()
    {
        input.modal = ModalCursor::Repair;
    }
    if input.modal == ModalCursor::None && !ctrl.selected.is_empty() {
        input.hover_build_site =
            crate::input::build_assist_hover(world, local_pid, &ctrl.selected, low.0, low.1)
                || crate::input::build_assist_hover(world, local_pid, &ctrl.selected, hit.x, hit.z);
        input.hover_salvage_site =
            crate::input::salvage_or_bridge_click(world, local_pid, &ctrl.selected, hit.x, hit.z).is_some();
        input.hover_repair_vehicle =
            crate::input::repair_vehicle_hover_target(world, &ctrl.selected, hit.x, hit.z).is_some();
        input.hover_board_transport =
            crate::input::transport_board_hover(world, local_pid, &ctrl.selected, hit.x, hit.z);
    }
    if input.modal == ModalCursor::AttackMove {
        // Milestone 55 (BUG-106): a neutral sandbag wall, wire or tank trap (or an enemy
        // defense) shows the same red attack cursor as a decrewed AT gun.
        input.hover_abandoned_weapon = crate::input::abandoned_weapon_at(world, hit.x, hit.z)
            .is_some_and(|w| {
                !crate::input::attack_abandoned_weapon_commands(world, local_pid, &ctrl.selected, w.id)
                    .is_empty()
            })
            || crate::input::attack_field_defense_hover(world, local_pid, &ctrl.selected, hit.x, hit.z);
    }
    if ctrl.merge_armed {
        input.hover_merge_target = merge_target_under(world, local_pid, ctrl, hit.x, hit.z).is_some();
    }
    if matches!(input.modal, ModalCursor::None | ModalCursor::AttackMove) {
        input.hover_demo_charge = demo_charge_attack_hover(world, local_pid, &ctrl.selected, hit.x, hit.z);
    }
    input.cover = Some(crate::gui::cover_tier(world.cover_at(hit.x, hit.z)));
    input
}

/// Whether the pointer at `(x, z)` is on an enemy demolition charge the local team can see
/// and target (`crate::input::enemy_demo_charge_at`: never under fog, never a Ranger
/// charge) while a selected squad can shoot it.
pub fn demo_charge_attack_hover(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &std::collections::HashSet<poz2_sim::SquadId>,
    x: f32,
    z: f32,
) -> bool {
    selected
        .iter()
        .any(|id| world.squads.get(id).is_some_and(|s| crate::input::squad_can_shoot_demo_charge(s, pid)))
        && crate::input::enemy_demo_charge_at(world, pid, x, z).is_some()
}

/// The friendly squad an armed Conscript Merge click at `(x, z)` would merge into: the
/// nearest own, non-full foot squad or team weapon (`poz2_sim::is_m26_merge_target`)
/// within [`HOVER_SQUAD_RADIUS_M`] that is not itself merging.
pub fn merge_target_under(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ctrl: &PlayerControlState,
    x: f32,
    z: f32,
) -> Option<poz2_sim::SquadId> {
    let r2 = crate::gui::MERGE_HOVER_RADIUS_M * crate::gui::MERGE_HOVER_RADIUS_M;
    world
        .squads
        .values()
        .filter(|s| s.owner == pid && !ctrl.selected.contains(&s.id) && poz2_sim::is_m26_merge_target(s))
        .map(|s| ((s.x - x).powi(2) + (s.z - z).powi(2), s.id))
        .filter(|(d2, _)| *d2 <= r2)
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, id)| id)
}

/// Show the retail cursor image at the pointer and hide the OS pointer while it is drawn.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw_retail_cursor(
    mut commands: Commands,
    time: Res<Time>,
    ui_scale: Option<Res<UiScale>>,
    bank: Option<Res<RetailCursorBank>>,
    state: Res<RetailCursorState>,
    capture: Option<Res<crate::CaptureSuiteState>>,
    mut windows: Query<(&Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut cursor_q: Query<(Entity, &mut Node, &mut ImageNode, &mut Visibility), With<RetailCursorImage>>,
) {
    let Ok((window, mut options)) = windows.single_mut() else {
        return;
    };
    let position = window.cursor_position();
    // `--capture-suite` screenshots never show a pointer.
    let art = bank
        .as_deref()
        .filter(|b| b.ready() && capture.is_none())
        .and_then(|b| b.get(state.kind));
    let draw = match (position, art) {
        (Some(pos), Some((_, anim))) if !anim.frames.is_empty() => Some((pos, anim)),
        _ => None,
    };
    let want_os_visible = draw.is_none();
    if options.visible != want_os_visible {
        options.visible = want_os_visible;
    }
    let existing = cursor_q.single_mut().ok();
    let Some((pos, anim)) = draw else {
        if let Some((_, _, _, mut vis)) = existing {
            vis.set_if_neq(Visibility::Hidden);
        }
        return;
    };
    let scale = ui_scale.map_or(1.0, |s| s.0).max(0.01);
    let layout = cursor_node_layout(pos, anim.hotspot, anim.size, scale);
    let index = cursor_frame_index(
        time.elapsed_secs() - state.since_secs,
        anim.duration,
        anim.frames.len(),
    );
    let image = anim.frames[index].clone();
    match existing {
        Some((_, mut node, mut img, mut vis)) => {
            if node.left != layout.left {
                node.left = layout.left;
            }
            if node.top != layout.top {
                node.top = layout.top;
            }
            if node.width != layout.width {
                node.width = layout.width;
            }
            if node.height != layout.height {
                node.height = layout.height;
            }
            if img.image != image {
                img.image = image;
            }
            vis.set_if_neq(Visibility::Visible);
        }
        None => {
            commands.spawn((
                ImageNode::new(image),
                Node {
                    position_type: PositionType::Absolute,
                    left: layout.left,
                    top: layout.top,
                    width: layout.width,
                    height: layout.height,
                    ..default()
                },
                GlobalZIndex(CURSOR_Z),
                ZIndex(CURSOR_Z),
                Pickable::IGNORE,
                Visibility::Visible,
                RetailCursorImage,
            ));
        }
    }
}

/// Node rectangle of the cursor image: the hotspot pixel lands on the pointer and the art
/// keeps its native pixel size, whatever the [`UiScale`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CursorNodeLayout {
    pub left: Val,
    pub top: Val,
    pub width: Val,
    pub height: Val,
}

pub fn cursor_node_layout(
    pointer: Vec2,
    hotspot: (u32, u32),
    size: (u32, u32),
    ui_scale: f32,
) -> CursorNodeLayout {
    let s = ui_scale.max(0.01);
    CursorNodeLayout {
        left: Val::Px((pointer.x - hotspot.0 as f32) / s),
        top: Val::Px((pointer.y - hotspot.1 as f32) / s),
        width: Val::Px(size.0 as f32 / s),
        height: Val::Px(size.1 as f32 / s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::CoverTier;

    const SAMPLE_LIST: &str = r#"cursorlist =
{
	{
		Name		=	"attack",
		XHotspot	=	17,
		YHotspot	=	1,
	},
	{
		Name		=	"modal_attack_cancel",
		Alias		=	"cant_move",
	},
	{
		Name		=	"cant_move",
		XHotspot	=	3,
		YHotspot	=	1,
	},
	{
		Name		=	"move",
		XHotspot	=	16,
		YHotspot	=	16,
	},
}"#;

    fn live_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    #[test]
    fn parses_cursorlist_names_hotspots_and_aliases() {
        let list = parse_cursor_list(SAMPLE_LIST);
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].name, "attack");
        assert_eq!(list[0].hotspot, Some((17, 1)));
        assert_eq!(list[1].alias.as_deref(), Some("cant_move"));
        assert_eq!(list[1].hotspot, None);
        assert_eq!(resolve_cursor_alias(&list, "modal_attack_cancel").unwrap().name, "cant_move");
        assert_eq!(list[3].hotspot, Some((16, 16)));
    }

    #[test]
    fn parses_cursor_lua_duration_and_hotspot() {
        let attack = "cursorparameters = \n{\n  -- time in seconds \n  AnimationDuration  =  .5,\n}";
        assert_eq!(parse_cursor_params(attack).animation_duration, Some(0.5));
        assert_eq!(parse_cursor_params(attack).hotspot, None);
        let default = "cursorparameters = \n{\n AnimationDuration = 1,\n\t\tXHotspot\t=\t17,\n\t\tYHotspot\t=\t1,\n}";
        let p = parse_cursor_params(default);
        assert_eq!(p.animation_duration, Some(1.0));
        assert_eq!(p.hotspot, Some((17, 1)));
        assert_eq!(parse_cursor_params("cursorparameters = { AnimationDuration = 1.25 }").animation_duration, Some(1.25));
    }

    #[test]
    fn frame_paths_prefer_the_folder_then_the_single_file() {
        let paths = [
            "data/art/cursor/attack/attack_00001.rgt",
            "data/art/cursor/attack/attack_00000.rgt",
            "data/art/cursor/attack/cursor.lua",
            "data/art/cursor/attack_ground/x.rgt",
            "data/art/cursor/enemy.rgt",
            "data/art/cursor/reposition.rgt",
            "data/art/cursor/reposition/reposition_00000.rgt",
        ];
        assert_eq!(
            cursor_frame_paths(paths, "attack"),
            vec![
                "data/art/cursor/attack/attack_00000.rgt".to_string(),
                "data/art/cursor/attack/attack_00001.rgt".to_string()
            ]
        );
        assert_eq!(cursor_frame_paths(paths, "enemy"), vec!["data/art/cursor/enemy.rgt".to_string()]);
        assert_eq!(cursor_frame_paths(paths, "reposition").len(), 1);
        assert!(cursor_frame_paths(paths, "reposition")[0].contains("/reposition/"));
        assert!(cursor_frame_paths(paths, "missing").is_empty());
    }

    #[test]
    fn animation_frames_wrap_over_the_loop() {
        // Retail attack reticle: 0.5 s loop.
        assert_eq!(cursor_frame_index(0.0, 0.5, 30), 0);
        assert_eq!(cursor_frame_index(0.25, 0.5, 30), 15);
        assert_eq!(cursor_frame_index(0.499, 0.5, 30), 29);
        assert_eq!(cursor_frame_index(0.5, 0.5, 30), 0);
        assert_eq!(cursor_frame_index(1.26, 0.5, 30), 15);
        assert_eq!(cursor_frame_index(-0.25, 0.5, 30), 15);
        assert_eq!(cursor_frame_index(3.0, 1.0, 1), 0);
        assert_eq!(cursor_frame_index(3.0, 0.0, 10), 0);
        assert_eq!(cursor_frame_index(f32::NAN, 1.0, 10), 0);
    }

    #[test]
    fn hotspot_tip_is_pixel_exact_at_every_ui_scale() {
        for scale in [0.75_f32, 1.0, 1.15, 1.5] {
            let l = cursor_node_layout(Vec2::new(500.0, 300.0), (17, 1), (32, 32), scale);
            let (Val::Px(left), Val::Px(top), Val::Px(w)) = (l.left, l.top, l.width) else {
                panic!("px layout");
            };
            // UI Px values are multiplied by UiScale when laid out.
            assert!(((left + 17.0 / scale) * scale - 500.0).abs() < 1e-3);
            assert!(((top + 1.0 / scale) * scale - 300.0).abs() < 1e-3);
            assert!((w * scale - 32.0).abs() < 1e-4);
        }
    }

    #[test]
    fn context_selects_attack_cover_terrain_and_default() {
        let base = CursorContextInput {
            has_selection: true,
            selection_has_infantry: true,
            ..default()
        };
        assert_eq!(select_cursor_kind(&CursorContextInput::default()), CursorKind::Default);
        assert_eq!(
            select_cursor_kind(&CursorContextInput { hover_enemy: true, ..base }),
            CursorKind::Attack
        );
        assert_eq!(
            select_cursor_kind(&CursorContextInput {
                hover_enemy: true,
                ..CursorContextInput::default()
            }),
            CursorKind::Enemy
        );
        assert_eq!(
            select_cursor_kind(&CursorContextInput { cover: Some(CoverTier::Heavy), ..base }),
            CursorKind::CoverHeavy
        );
        assert_eq!(
            select_cursor_kind(&CursorContextInput { cover: Some(CoverTier::Light), ..base }),
            CursorKind::CoverLight
        );
        assert_eq!(
            select_cursor_kind(&CursorContextInput { cover: Some(CoverTier::Negative), ..base }),
            CursorKind::CoverNegative
        );
        assert_eq!(
            select_cursor_kind(&CursorContextInput { cover: Some(CoverTier::Open), ..base }),
            CursorKind::Default
        );
        // Vehicles get no cover cursors.
        assert_eq!(
            select_cursor_kind(&CursorContextInput {
                cover: Some(CoverTier::Heavy),
                selection_has_infantry: false,
                ..base
            }),
            CursorKind::Default
        );
        assert_eq!(
            select_cursor_kind(&CursorContextInput {
                terrain: Some(TerrainCursor::DeepSnow),
                ..base
            }),
            CursorKind::DeepSnow
        );
        assert_eq!(
            select_cursor_kind(&CursorContextInput {
                terrain: Some(TerrainCursor::DeepMud),
                ..base
            }),
            CursorKind::DeepMud
        );
        // An armed order beats the hover, and the HUD beats everything.
        assert_eq!(
            select_cursor_kind(&CursorContextInput {
                modal: ModalCursor::AttackMove,
                hover_enemy: true,
                ..base
            }),
            CursorKind::AttackMove
        );
        assert_eq!(
            select_cursor_kind(&CursorContextInput {
                over_ui: true,
                hover_enemy: true,
                ..base
            }),
            CursorKind::Default
        );
        assert_eq!(
            select_cursor_kind(&CursorContextInput { hover_friendly: true, ..base }),
            CursorKind::Ally
        );
        assert_eq!(
            select_cursor_kind(&CursorContextInput { hover_garrison: true, cover: Some(CoverTier::Heavy), ..base }),
            CursorKind::Garrison
        );
    }

    #[test]
    fn armed_modes_pick_modal_cursors() {
        let mut ctrl = PlayerControlState::default();
        assert_eq!(modal_cursor_for(&ctrl), ModalCursor::None);
        ctrl.mode = PlacementMode::AttackGround;
        assert_eq!(modal_cursor_for(&ctrl), ModalCursor::AttackGround);
        ctrl.mode = PlacementMode::Grenade;
        assert_eq!(modal_cursor_for(&ctrl), ModalCursor::Ability);
        ctrl.mode = PlacementMode::CreepingBarrage;
        assert_eq!(modal_cursor_for(&ctrl), ModalCursor::Ability);
        ctrl.mode = PlacementMode::Repair;
        assert_eq!(modal_cursor_for(&ctrl), ModalCursor::Repair);
        ctrl.mode = PlacementMode::Normal;
        ctrl.arm_radio_beacon = true;
        assert_eq!(modal_cursor_for(&ctrl), ModalCursor::Ability);
    }

    #[test]
    fn every_kind_names_a_retail_cursor() {
        let mut names: Vec<&str> = CursorKind::ALL.iter().map(|k| k.retail_name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), CursorKind::ALL.len());
    }

    /// With a CoH2 install present: the live `cursorlist.lua`, `cursor.lua` files and
    /// `.rgt` frames decode, with the retail hotspots and loop lengths.
    #[test]
    fn live_vfs_cursors_decode_with_retail_hotspots_and_durations() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping live cursor check: CoH2 install not found");
            return;
        };
        let list = parse_cursor_list(&String::from_utf8_lossy(&vfs.read(CURSOR_LIST_PATH).unwrap()));
        assert!(list.len() >= 60, "{} rows", list.len());
        let row = |n: &str| list.iter().find(|e| e.name == n).unwrap().clone();
        assert_eq!(row("default").hotspot, Some((17, 1)));
        assert_eq!(row("attack").hotspot, Some((17, 1)));
        assert_eq!(row("move").hotspot, Some((16, 16)));
        assert_eq!(row("cursor_cover_area_heavy").hotspot, Some((3, 1)));
        assert_eq!(row("modal_repair").hotspot, Some((22, 1)));
        assert_eq!(resolve_cursor_alias(&list, "modal_attack_cancel").unwrap().name, "cant_move");

        let attack = load_decoded_cursor(&vfs, &list, "attack").expect("attack decodes");
        assert_eq!(attack.duration, 0.5);
        assert_eq!(attack.hotspot, (17, 1));
        assert!(attack.frames.len() >= 20, "{} attack frames", attack.frames.len());
        let heavy = load_decoded_cursor(&vfs, &list, "cursor_cover_area_heavy").unwrap();
        assert_eq!(heavy.duration, 1.25);
        assert!(heavy.frames.len() > 1);
        let negative = load_decoded_cursor(&vfs, &list, "cursor_cover_negative").unwrap();
        assert_eq!(negative.frames.len(), 1, "single top-level .rgt");
        let default = load_decoded_cursor(&vfs, &list, "default").unwrap();
        assert_eq!(default.hotspot, (17, 1));
        let f = &default.frames[0];
        assert_eq!(f.rgba.len(), (f.width * f.height * 4) as usize);
        // The tip of the pointer sits on the hotspot: some opaque pixel within 3 px of it.
        let (hx, hy) = default.hotspot;
        let tip_opaque = (hy.saturating_sub(1)..=(hy + 3).min(f.height - 1)).any(|y| {
            (hx.saturating_sub(3)..=(hx + 3).min(f.width - 1))
                .any(|x| f.rgba[((y * f.width + x) * 4 + 3) as usize] > 128)
        });
        assert!(tip_opaque, "default pointer tip is drawn at its hotspot");

        let all = decode_retail_cursors(&vfs);
        for kind in CursorKind::ALL {
            assert!(all.iter().any(|(k, _)| *k == kind), "{} missing", kind.retail_name());
        }
        println!(
            "live cursors: {} kinds, attack {} frames @ {}s, cover heavy {} frames",
            all.len(),
            attack.frames.len(),
            attack.duration,
            heavy.frames.len()
        );
    }

    #[test]
    fn cursor_plugin_systems_initialize_and_survive_headless() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Assets<Image>>()
            .add_plugins(RetailCursorPlugin);
        // No window, no VFS, no sim: the systems must not panic.
        app.update();
        app.update();
        assert!(app.world().get_resource::<RetailCursorBank>().is_none());
        assert_eq!(app.world().resource::<RetailCursorState>().kind, CursorKind::Default);
    }
}

#[cfg(test)]
mod m26_pass_2b_cursor_tests {
    use super::*;

    fn base() -> CursorContextInput {
        CursorContextInput {
            has_selection: true,
            selection_has_infantry: true,
            ..Default::default()
        }
    }

    #[test]
    fn build_sites_show_the_repair_cursor_but_enemies_win() {
        let site = CursorContextInput {
            hover_build_site: true,
            ..base()
        };
        assert_eq!(select_cursor_kind(&site), CursorKind::Repair);
        assert_eq!(
            select_cursor_kind(&CursorContextInput {
                hover_enemy: true,
                ..site
            }),
            CursorKind::Attack
        );
        // Nothing selected: no build cursor.
        assert_eq!(
            select_cursor_kind(&CursorContextInput {
                has_selection: false,
                ..site
            }),
            CursorKind::Default
        );
        // Over the HUD: always the plain pointer.
        assert_eq!(
            select_cursor_kind(&CursorContextInput {
                over_ui: true,
                ..site
            }),
            CursorKind::Default
        );
    }

    #[test]
    fn armed_merge_over_a_target_shows_the_ally_cursor_over_the_modal_one() {
        let armed = CursorContextInput {
            modal: ModalCursor::Repair,
            ..base()
        };
        assert_eq!(select_cursor_kind(&armed), CursorKind::Repair);
        assert_eq!(
            select_cursor_kind(&CursorContextInput {
                hover_merge_target: true,
                ..armed
            }),
            CursorKind::Ally
        );
    }

    #[test]
    fn attack_move_over_a_downed_weapon_shows_the_red_attack_cursor() {
        let am = CursorContextInput {
            modal: ModalCursor::AttackMove,
            ..base()
        };
        assert_eq!(select_cursor_kind(&am), CursorKind::AttackMove);
        assert_eq!(
            select_cursor_kind(&CursorContextInput {
                hover_abandoned_weapon: true,
                ..am
            }),
            CursorKind::Attack
        );
        // Without Attack-Move armed, a downed weapon is a recrew target.
        assert_eq!(
            select_cursor_kind(&CursorContextInput {
                hover_abandoned_weapon: true,
                hover_recrew: true,
                ..base()
            }),
            CursorKind::Recrew
        );
    }
}

#[cfg(test)]
mod m31_lane_c_cursor_tests {
    use super::*;
    use poz2_sim::SquadRole;

    #[test]
    fn hovering_an_open_house_with_infantry_shows_the_retail_load_cursor() {
        assert_eq!(CursorKind::Garrison.retail_name(), "modal_load");
        let mut w = crate::gui::m31_lane_c_hud_tests::world();
        let inf = crate::gui::m31_lane_c_hud_tests::squad_at(&mut w, 0, SquadRole::LineInfantry, -40.0, 40.0);
        let tank = crate::gui::m31_lane_c_hud_tests::squad_at(&mut w, 0, SquadRole::LightTank, -44.0, 40.0);
        let enemy = crate::gui::m31_lane_c_hud_tests::squad_at(&mut w, 1, SquadRole::LineInfantry, 60.0, 60.0);
        w.world_buildings.push(poz2_sim::WorldBuilding {
            id: 3,
            x: -60.0,
            z: 60.0,
            radius: 6.0,
            hp: 1000.0,
            max_hp: 1000.0,
            num_slots: 6,
            num_squad_slots: 1,
            half_w: 5.0,
            half_d: 4.0,
            ..Default::default()
        });
        let mut sim = crate::gui::m31_lane_c_hud_tests::sim_resource(w);
        let mut ctrl = PlayerControlState {
            hover_world: Some(Vec3::new(-58.0, 0.0, 61.0)),
            ..Default::default()
        };
        ctrl.selected.insert(inf);
        let kind = |ctrl: &PlayerControlState, sim: &crate::SimResource| {
            select_cursor_kind(&cursor_context_from_world(ctrl, sim, None))
        };
        assert_eq!(kind(&ctrl, &sim), CursorKind::Garrison);
        // A vehicle-only selection cannot enter: no load cursor.
        ctrl.selected.clear();
        ctrl.selected.insert(tank);
        assert_ne!(kind(&ctrl, &sim), CursorKind::Garrison);
        // An enemy-held house is an attack target, not a load.
        ctrl.selected.clear();
        ctrl.selected.insert(inf);
        {
            let e = sim.world.squads.get_mut(&enemy).unwrap();
            e.x = -60.0;
            e.z = 60.0;
            e.garrisoned_in = Some(3);
        }
        sim.world.world_buildings[0].occupants = vec![enemy];
        assert_eq!(kind(&ctrl, &sim), CursorKind::Attack);
        // Collapsed: no load either.
        sim.world.world_buildings[0].occupants.clear();
        sim.world.squads.remove(&enemy);
        sim.world.world_buildings[0].destroyed = true;
        assert_ne!(kind(&ctrl, &sim), CursorKind::Garrison);
        // Friendly-held with room: the friendly squad inside does not turn it into the
        // ally pointer.
        sim.world.world_buildings[0].destroyed = false;
        sim.world.world_buildings[0].num_squad_slots = 2;
        sim.world.world_buildings[0].num_slots = 12;
        let friend = crate::gui::m31_lane_c_hud_tests::squad_at(&mut sim.world, 0, SquadRole::LineInfantry, -60.0, 60.0);
        sim.world.squads.get_mut(&friend).unwrap().garrisoned_in = Some(3);
        sim.world.world_buildings[0].occupants = vec![friend];
        assert_eq!(kind(&ctrl, &sim), CursorKind::Garrison);
    }
}

#[cfg(test)]
mod m39_lane_b1_cursor_tests {
    use super::*;
    use poz2_sim::SquadRole;

    fn plant(world: &mut poz2_sim::SimWorld, id: u32, owner: u8, x: f32, z: f32, stem: &str) {
        let team = world.players[owner as usize].team;
        world.demo_charges.push(poz2_sim::DemoCharge {
            id,
            owner,
            team,
            x,
            z,
            fuse_secs: 30.0,
            damage: 300.0,
            radius: 8.0,
            planted_by: 1,
            player_triggered: true,
            arm_secs: 0.0,
            detonating: false,
        });
        world.m39.demo_charge_stems.insert(id, stem.to_string());
    }

    #[test]
    fn hovering_a_visible_enemy_charge_with_a_combat_squad_shows_the_attack_cursor() {
        let mut w = crate::gui::m31_lane_c_hud_tests::world();
        w.squads.clear();
        let inf = crate::gui::m31_lane_c_hud_tests::squad_at(&mut w, 0, SquadRole::LineInfantry, -40.0, 40.0);
        plant(&mut w, 21, 1, -36.0, 40.0, "pioneer_demo_charge_mp");
        plant(&mut w, 22, 1, -40.0, 46.0, "ranger_limited_demo_mp");
        let mut sim = crate::gui::m31_lane_c_hud_tests::sim_resource(w);
        let mut ctrl = PlayerControlState {
            hover_world: Some(Vec3::new(-36.5, 0.0, 40.5)),
            ..Default::default()
        };
        let kind = |ctrl: &PlayerControlState, sim: &crate::SimResource| {
            select_cursor_kind(&cursor_context_from_world(ctrl, sim, None))
        };
        // Nothing selected: no attack reticle on the charge.
        assert_ne!(kind(&ctrl, &sim), CursorKind::Attack);
        ctrl.selected.insert(inf);
        assert!(cursor_context_from_world(&ctrl, &sim, None).hover_demo_charge);
        assert_eq!(kind(&ctrl, &sim), CursorKind::Attack);
        // `A` armed: still the attack reticle over the charge.
        ctrl.mode = crate::input::PlacementMode::AttackMove;
        assert_eq!(kind(&ctrl, &sim), CursorKind::Attack);
        ctrl.mode = crate::input::PlacementMode::Normal;
        // A Ranger charge is not targetable: no attack cursor.
        ctrl.hover_world = Some(Vec3::new(-40.0, 0.0, 46.0));
        assert!(!cursor_context_from_world(&ctrl, &sim, None).hover_demo_charge);
        // Out of sight (the squad walks away): the charge hides under fog.
        ctrl.hover_world = Some(Vec3::new(-36.5, 0.0, 40.5));
        let far = sim.world.squads.get_mut(&inf).unwrap();
        far.x = 60.0;
        far.z = -60.0;
        assert!(!cursor_context_from_world(&ctrl, &sim, None).hover_demo_charge);
        // Pure selector: over the HUD the pointer stays the default.
        let over_ui = CursorContextInput {
            over_ui: true,
            has_selection: true,
            hover_demo_charge: true,
            ..Default::default()
        };
        assert_eq!(select_cursor_kind(&over_ui), CursorKind::Default);
    }
}

#[cfg(test)]
mod m44_lane_b_cursor_tests {
    use super::*;

    #[test]
    fn a_salvageable_wreck_or_broken_bridge_shows_the_repair_cursor() {
        let salvage = CursorContextInput {
            has_selection: true,
            selection_has_infantry: true,
            hover_salvage_site: true,
            ..Default::default()
        };
        assert_eq!(select_cursor_kind(&salvage), CursorKind::Repair);
        // An enemy under the pointer still wins.
        assert_eq!(
            select_cursor_kind(&CursorContextInput { hover_enemy: true, ..salvage }),
            CursorKind::Attack
        );
        // Nothing selected: the plain pointer.
        assert_eq!(
            select_cursor_kind(&CursorContextInput { has_selection: false, ..salvage }),
            CursorKind::Default
        );
    }

    #[test]
    fn hovering_a_wreck_with_engineers_selected_reads_from_the_world() {
        use crate::input::m44_lane_b_input_tests as fx;
        let mut w = fx::world();
        fx::sherman_wreck(&mut w, 11, -20.0, 5.0);
        let eng = fx::squad_at(&mut w, 0, poz2_sim::SquadRole::Pioneer, -40.0, 0.0);
        let sim = crate::gui::m31_lane_c_hud_tests::sim_resource(w);
        let mut ctrl = PlayerControlState {
            hover_world: Some(Vec3::new(-20.5, 0.0, 5.5)),
            ..Default::default()
        };
        ctrl.selected.insert(eng);
        let ctx = cursor_context_from_world(&ctrl, &sim, None);
        assert!(ctx.hover_salvage_site);
        assert_eq!(select_cursor_kind(&ctx), CursorKind::Repair);
        ctrl.hover_world = Some(Vec3::new(10.0, 0.0, 5.0));
        assert!(!cursor_context_from_world(&ctrl, &sim, None).hover_salvage_site);
    }
}

#[cfg(test)]
mod m56_lane_c_cursor_tests {
    use super::*;

    /// BUG-120: a damaged friendly vehicle under the pointer with a repairer selected shows
    /// the wrench (repair) cursor; a whole one shows the ally pointer.
    #[test]
    fn bug120_damaged_friendly_vehicle_shows_the_wrench() {
        let ctx = CursorContextInput {
            has_selection: true,
            selection_has_infantry: true,
            hover_friendly: true,
            hover_repair_vehicle: true,
            ..Default::default()
        };
        assert_eq!(select_cursor_kind(&ctx), CursorKind::Repair);
        assert_eq!(
            select_cursor_kind(&CursorContextInput { hover_repair_vehicle: false, ..ctx }),
            CursorKind::Ally
        );

        use crate::input::m44_lane_b_input_tests as fx;
        let mut w = fx::world();
        w.squads.clear();
        let eng = fx::squad_at(&mut w, 0, poz2_sim::SquadRole::Pioneer, -40.0, 0.0);
        let tank = fx::squad_at(&mut w, 0, poz2_sim::SquadRole::LightTank, -20.0, 5.0);
        let mut ctrl = PlayerControlState {
            hover_world: Some(Vec3::new(-20.0, 0.0, 5.0)),
            ..Default::default()
        };
        ctrl.selected.insert(eng);
        let sim = crate::gui::m31_lane_c_hud_tests::sim_resource(w.clone());
        let whole = cursor_context_from_world(&ctrl, &sim, None);
        assert!(!whole.hover_repair_vehicle);
        assert_eq!(select_cursor_kind(&whole), CursorKind::Ally);
        let s = w.squads.get_mut(&tank).unwrap();
        let hp = s.hp_per_model * 0.4;
        s.model_hps.fill(hp);
        s.current_model_hp = hp;
        let sim = crate::gui::m31_lane_c_hud_tests::sim_resource(w);
        let hurt = cursor_context_from_world(&ctrl, &sim, None);
        assert!(hurt.hover_repair_vehicle);
        assert_eq!(select_cursor_kind(&hurt), CursorKind::Repair);
    }
}

/// Milestone 60 Lane C (BUG-166): the pointer off the playable map with a selection or an
/// armed order is retail `cant_move`.
#[cfg(test)]
mod m60_lane_c_cursor_tests {
    use super::*;

    #[test]
    fn bug166_off_map_pointer_is_cant_move() {
        assert!(CursorKind::ALL.contains(&CursorKind::CantMove));
        let off = CursorContextInput { off_map: true, has_selection: true, ..Default::default() };
        assert_eq!(select_cursor_kind(&off), CursorKind::CantMove);
        let armed = CursorContextInput { off_map: true, modal: ModalCursor::AttackMove, ..Default::default() };
        assert_eq!(select_cursor_kind(&armed), CursorKind::CantMove);
        let idle = CursorContextInput { off_map: true, ..Default::default() };
        assert_eq!(select_cursor_kind(&idle), CursorKind::CantMove, "with nothing selected too");
        let on_ui = CursorContextInput { off_map: true, has_selection: true, over_ui: true, ..Default::default() };
        assert_eq!(select_cursor_kind(&on_ui), CursorKind::Default);
        let on_map = CursorContextInput { has_selection: true, ..Default::default() };
        assert_ne!(select_cursor_kind(&on_map), CursorKind::CantMove);
    }

    /// Past the edge of the ground and on the sky, where the pointer has no ground point.
    #[test]
    fn the_world_context_knows_the_edge_of_the_map() {
        let mut world = crate::m20_replay_tests::flat_world(3);
        // The painted frame, off the middle of the map as on most of retail's.
        let b = poz2_map::PlayableBounds { min_x: -70.0, max_x: 50.0, min_z: -30.0, max_z: 90.0 };
        world.playable_frame = Some(b);
        let sim = crate::m21_render_clarity_tests::sim_with(world, crate::FogPov::Team0Blue);
        let kind = |x: f32, z: f32| {
            let ctrl = PlayerControlState { hover_world: Some(Vec3::new(x, 0.0, z)), ..Default::default() };
            select_cursor_kind(&cursor_context_from_world(&ctrl, &sim, None))
        };
        for (x, z) in [(b.max_x - 0.5, 0.0), (b.min_x + 0.5, 0.0), (0.0, b.min_z + 0.5), (0.0, b.max_z - 0.5)] {
            assert_ne!(kind(x, z), CursorKind::CantMove, "({x}, {z})");
        }
        for (x, z) in [(b.max_x + 0.5, 0.0), (b.min_x - 0.5, 0.0), (0.0, b.min_z - 0.5), (0.0, b.max_z + 0.5)] {
            assert_eq!(kind(x, z), CursorKind::CantMove, "({x}, {z})");
        }
        let sky = PlayerControlState { pointer_off_map: true, ..Default::default() };
        assert_eq!(select_cursor_kind(&cursor_context_from_world(&sky, &sim, None)), CursorKind::CantMove);
        // The corner minimap is part of the HUD, where the plain arrow is right on the map.
        for (minimap_off_map, sign) in [(true, CursorKind::CantMove), (false, CursorKind::Default)] {
            let hover = Some(Vec3::ZERO);
            let ctrl = PlayerControlState { ui_pointer_busy: true, minimap_off_map, hover_world: hover, ..Default::default() };
            assert_eq!(select_cursor_kind(&cursor_context_from_world(&ctrl, &sim, None)), sign);
        }
    }

    #[test]
    fn the_no_entry_sign_is_a_red_ring_with_a_slash() {
        let sign = no_entry_sign();
        let px = |x: u32, y: u32| {
            let i = ((y * sign.width + x) * 4) as usize;
            [sign.rgba[i], sign.rgba[i + 1], sign.rgba[i + 2], sign.rgba[i + 3]]
        };
        let red = |c: [u8; 4]| c[0] > 200 && c[1] < 60 && c[3] == 255;
        let mid = sign.width / 2;
        assert!(red(px(mid, 10)) && red(px(mid, sign.height - 11)) && red(px(10, mid)), "the ring");
        assert!(red(px(mid, mid)) && red(px(mid - 12, mid - 12)) && red(px(mid + 12, mid + 12)), "the slash");
        assert_eq!(px(mid + 12, mid - 12)[3], 0, "open beside the slash");
        assert_eq!(px(0, 0)[3], 0, "clear corners");
        assert!(px(mid, 3)[3] > 200 && px(mid, 3)[0] < 60, "a dark edge: {:?}", px(mid, 3));
    }
}
