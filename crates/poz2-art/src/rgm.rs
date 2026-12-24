use std::collections::HashMap;
use std::io::Cursor;

use byteorder::{LittleEndian, ReadBytesExt};
use poz2_chunky::{Chunk, ChunkKind, ChunkyFile};

use crate::{ArtError, Result, RgoDefaultStrips};

/// One `FOLD:MTRL` material: its retail shader and every texture slot Relic authors.
///
/// Retail `MTRL` `VAR` keys (census over all 4,158 `data/art/**/*.rgm`): `diffusetex`,
/// `normalmap` (units) / `normaltex` (building panels), `speculartex`, `glosstex`,
/// `alphatex`, `teamtex`, `occlusiontex`, `dirttex`, plus building-panel
/// `accessory*`/`damagealphatex`/`interiortex`. For army units only `_dif` and `_nrm`
/// exist on disk; spec and gloss live packed in `_nrm` (see [`crate::pbr`]).
#[derive(Debug, Clone, Default)]
pub struct RgmMaterial {
    pub name: String,
    /// `MTRL/INFO` shader, e.g. `coh2_soldier`, `coh2_vehicle`, `coh2_object`, `coh2_foliage`.
    pub shader: String,
    pub diffuse_tex: Option<String>,
    pub alpha_tex: Option<String>,
    pub normal_tex: Option<String>,
    pub specular_tex: Option<String>,
    pub gloss_tex: Option<String>,
    pub occlusion_tex: Option<String>,
    pub dirt_tex: Option<String>,
    pub team_tex: Option<String>,
    /// `coh2_building_panel` only: what lies over the wall's own texture, read with the
    /// second UV set ([`RgmSubmesh::uvs1`]).
    pub decals: Option<Box<RgmDecalSheet>>,
    /// `coh2_building_panel` only (`interiortex`): the texture of the wall's inner face.
    pub interior_tex: Option<String>,
}

/// The decal sheet of a `coh2_building_panel` material (its `accessory*` slots): window
/// and door trims, signs and grime painted over the panels of a whole building set.
///
/// The alpha of `alpha_tex` says what a panel shows at a point: 0 is cut away (a window or
/// door opening), one half is the panel's own texture, and from there to 1 the sheet covers
/// it more and more.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct RgmDecalSheet {
    pub diffuse_tex: Option<String>,
    pub alpha_tex: Option<String>,
    pub normal_tex: Option<String>,
    pub specular_tex: Option<String>,
    pub gloss_tex: Option<String>,
}

/// The shader that seats an object in the ground ([`RgmMaterial::blends_into_ground`]).
const GROUND_BLEND_SHADER: &str = "coh2_terrainblend";

impl RgmMaterial {
    /// Whether the map's ground shows through this material where the mesh says so
    /// ([`RgmSubmesh::own_share`]): the earth banked up against a base building, the lowest
    /// course of a sandbag wall.
    pub fn blends_into_ground(&self) -> bool {
        self.shader == GROUND_BLEND_SHADER
    }

    fn decals_mut(&mut self) -> &mut RgmDecalSheet {
        self.decals.get_or_insert_with(Default::default)
    }

    /// Texture refs this material names, in slot order (diffuse, normal, specular, gloss,
    /// alpha, occlusion, dirt, team).
    pub fn texture_refs(&self) -> impl Iterator<Item = &str> {
        [
            &self.diffuse_tex,
            &self.normal_tex,
            &self.specular_tex,
            &self.gloss_tex,
            &self.alpha_tex,
            &self.occlusion_tex,
            &self.dirt_tex,
            &self.team_tex,
        ]
        .into_iter()
        .filter_map(|r| r.as_deref())
    }

    /// Sibling map by stem convention: `..._dif` → `..._<suffix>` (e.g. `"nrm"`, `"spc"`).
    /// Callers must confirm the result exists in the VFS before using it.
    pub fn sibling_tex(&self, suffix: &str) -> Option<String> {
        let dif = self.diffuse_tex.as_deref()?;
        let lower = dif.to_ascii_lowercase();
        let i = lower.rfind("_dif")?;
        let mut out = dif.to_string();
        out.replace_range(i..i + 4, &format!("_{suffix}"));
        Some(out)
    }
}

/// Level of detail encoded in a retail strip or mesh name (`0` = full detail).
///
/// Retail names LODs several ways: `conscript_LOD1`, `LOD1_body`, `GibletsLOD01`,
/// `Body_LOD` / `Body_LOD01` (Fallschirmjäger: bare `_LOD` is the first reduction),
/// `LOD_02`, and bush scatter cards `Scatter12_LOD009_25` (LOD0, card 09). Words that only
/// contain the letters (`exploding`, `kholodnaya`) and tags such as `LOD_healthy_wheel`
/// or `lod_leaves` are not LOD markers.
pub fn strip_lod_level(name: &str) -> u8 {
    let orig = name.as_bytes();
    let l = name.to_ascii_lowercase();
    let b = l.as_bytes();
    let mut level = 0u8;
    let mut start = 0usize;
    while let Some(off) = l[start..].find("lod") {
        let i = start + off;
        start = i + 3;
        // Token start: beginning, a separator, or a camel-case boundary (`GibletsLOD01`).
        let before_ok = i == 0
            || !b[i - 1].is_ascii_alphabetic()
            || (orig[i].is_ascii_uppercase() && orig[i - 1].is_ascii_lowercase());
        if !before_ok {
            continue;
        }
        let mut j = i + 3;
        let underscored = j + 1 < b.len() && b[j] == b'_' && b[j + 1].is_ascii_digit();
        if underscored {
            j += 1;
        }
        let digits = l[j..].bytes().take_while(u8::is_ascii_digit).count();
        let after = j + digits;
        if digits == 0 {
            // Bare trailing `_LOD` (`PE_Fallshirmjager_Body_LOD`) is the first reduction.
            if i > 0 && b[i - 1] == b'_' && i + 3 == b.len() {
                level = level.max(1);
            }
            continue;
        }
        if after < b.len() && b[after].is_ascii_alphabetic() {
            continue;
        }
        let text = &l[j..after];
        let lvl = if !underscored && digits >= 3 && text.starts_with('0') {
            // `LOD009_25`, `LOD010`: LOD0 scatter card 09, 10.
            0
        } else {
            text.parse::<u32>().unwrap_or(0).min(9) as u8
        };
        level = level.max(lvl);
    }
    level
}

/// Anatomical role of a parsed `.rgm` submesh so vehicles can rotate turrets and
/// recoil gun barrels independently of the hull.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MeshPartKind {
    #[default]
    Body,
    Turret,
    Barrel,
}

/// One skeleton bone, in engine (right-handed) model space: the relic rest pose
/// conjugated by the model reflection ([`crate::relic_quat_to_engine`]).
#[derive(Debug, Clone)]
pub struct RgmBone {
    pub name: String,
    pub parent: i32,
    pub local_pos: [f32; 3],
    /// Local rest-pose rotation as a unit quaternion `[qx, qy, qz, qw]` in column-vector space.
    pub local_rot: [f32; 4],
}

/// One named marker of `DATA:MRKS`, in engine model space. Buildings carry a
/// `combat slot` marker for every place a garrisoned soldier stands: subtype `medium` at
/// the windows, `doorway`, and `destroyed panel` for the gaps a blown-out wall opens. The
/// entity blueprint's `marker_ext` holds the same list.
#[derive(Debug, Clone, PartialEq)]
pub struct RgmMarker {
    pub name: String,
    /// The bone it hangs from (empty for the model root).
    pub parent: String,
    /// `marker_type`, such as `combat slot` (empty when the file gives none).
    pub kind: String,
    /// `marker_subtype`, such as `medium` (empty when the file gives none).
    pub subtype: String,
    pub pos: [f32; 3],
    /// The marker's rows: right, forward and up. A `medium` combat slot looks out of its
    /// window along `basis[1]`.
    pub basis: [[f32; 3]; 3],
}

impl RgmMarker {
    /// A firing position a garrisoned soldier takes while the walls stand.
    pub fn is_firing_slot(&self) -> bool {
        self.kind == "combat slot" && matches!(self.subtype.as_str(), "medium" | "infantry only")
    }
}

/// One entry from a `DATA v8` submesh's trailing bone palette.
#[derive(Debug, Clone)]
pub struct RgmPaletteBone {
    pub name: String,
    /// 4×4 inverse bind matrix in column-major (`glam::Mat4::from_cols_array_2d`) layout.
    pub inv_bind_cols: [[f32; 4]; 4],
}

#[derive(Debug, Clone)]
pub struct RgmSubmesh {
    pub name: String,
    pub group_name: String,
    pub material_name: String,
    pub part_kind: MeshPartKind,
    /// Local pivot offset (for `Turret`/`Barrel` submeshes, vertices are shifted by `-pivot`
    /// so rotating a child node placed at `pivot` turns cleanly around the turret ring!).
    pub pivot: [f32; 3],
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Second UV set: where a building panel reads its decal sheet ([`RgmDecalSheet`]).
    /// Empty on everything else.
    pub uvs1: Vec<[f32; 2]>,
    /// How much of its own surface each vertex shows over the ground's: 0 is the ground, 255
    /// the object. Empty unless the material blends into the ground
    /// ([`RgmMaterial::blends_into_ground`]).
    pub own_share: Vec<u8>,
    pub indices: Vec<u32>,
    /// Per-vertex palette joint indices (empty for static / unskinned submeshes).
    pub joint_indices: Vec<[u16; 4]>,
    /// Per-vertex normalized skinning weights (empty for static / unskinned submeshes).
    pub joint_weights: Vec<[f32; 4]>,
    /// Submesh bone palette referenced by `joint_indices` (index 0 is typically `"identity"`).
    pub bone_palette: Vec<RgmPaletteBone>,
}

/// A parsed `.rgm`, mirrored once from retail's left-handed model space into the
/// engine's right-handed one (see the handedness notes in `poz2_art`): front stays on
/// local `+Z`, up on `+Y`, and relic `+X` becomes engine `-X`.
#[derive(Debug, Clone)]
pub struct RgmModel {
    pub materials: HashMap<String, RgmMaterial>,
    pub submeshes: Vec<RgmSubmesh>,
    pub bones: Vec<RgmBone>,
    /// `DATA:MRKS`, in file order.
    pub markers: Vec<RgmMarker>,
}

impl RgmModel {
    /// Parse a retail `.rgm`, keeping only its highest-detail LOD.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        Self::parse_with_strip_filter(bytes, |_| true)
    }

    /// Parse a retail `.rgm`, keeping only strips (DATA v8) and meshes (DATA v5) whose
    /// name passes `keep`. Shared libraries such as `common/base/basehead/basehead.rgm`
    /// pack every head, hand and eye variant into one file; this picks the ones to draw.
    ///
    /// Only the lowest LOD level present survives ([`strip_lod_level`]): retail soldiers
    /// pack `conscript`, `conscript_LOD1` and `conscript_LOD2` (or `body`, `LOD1_body`,
    /// `LOD2_body`) into one vertex buffer, and the `.rgo` `LSD` selector shows only one
    /// of them at a time. Drawing all three z-fights the faces and gear into mush.
    pub fn parse_with_strip_filter(bytes: &[u8], keep: impl Fn(&str) -> bool) -> Result<Self> {
        Self::parse_with_strip_split(bytes, keep, |_| None)
    }

    /// [`Self::parse_with_strip_filter`], also lifting every DATA v8 strip that `split`
    /// gives a key out of its merged material submesh: strips sharing a key form their
    /// own submesh, named after the key, holding only the vertices they use.
    ///
    /// Retail packs optional parts (Schürzen, dozer blades, pintle brackets, wheels) as
    /// strips inside one merged vertex buffer; the renderer needs them as separate
    /// meshes to show, hide or spin them. Part kinds and the turret pivot are the same as
    /// an unsplit parse: a split strip keeps the kind its name gives it.
    pub fn parse_with_strip_split(
        bytes: &[u8],
        keep: impl Fn(&str) -> bool,
        split: impl Fn(&str) -> Option<String>,
    ) -> Result<Self> {
        let split = |n: &str| split(n).map(Lift::Named);
        Ok(Self::parse_passes(bytes, &split, &|collect| intact_by_name(collect, &keep))?.0)
    }

    /// Parse a retail `.rgm` as the `.rgo` beside it draws a freshly placed object (BUG-397).
    ///
    /// The `.rgo` decides about every strip (DATA v8) and mesh (DATA v5) it lists, whatever
    /// their names say about damage or detail; the names only decide about the others, such as
    /// a house's `Foundation_Compiled`.
    pub fn parse_placed(bytes: &[u8], strips: &RgoDefaultStrips) -> Result<Self> {
        let named = |n: &str| strips.shows(n);
        let unlisted = |n: &str| !strips.shows(n) && !strips.hides(n);
        let full_detail = |n: &str| strips.is_full_detail(n);
        Ok(Self::parse_passes(bytes, &|_| None, &|collect| drawn_strips(collect, &named, &unlisted, &full_detail))?.0)
    }

    /// Parse a retail `.rgm` once for up to 32 looks of its object (whole, burnt out, with an
    /// upgrade): every submesh that at least one of `looks` draws, and with each the looks
    /// that draw it, bit `i` for `looks[i]`. The submeshes of one look are the triangles
    /// [`Self::parse_placed`] gives for it.
    pub fn parse_looks(bytes: &[u8], looks: &[RgoDefaultStrips]) -> Result<(Self, Vec<u32>)> {
        let in_looks = |n: &str| {
            let shown = looks.iter().take(32).enumerate().filter(|(_, l)| l.shows(n));
            shown.fold(0u32, |mask, (i, _)| mask | 1 << i)
        };
        // A strip that the `.rgo` does not mention belongs to every look.
        let listed = |n: &str| looks.iter().any(|l| l.shows(n) || l.hides(n));
        let split = |n: &str| Some(Lift::Looks(if listed(n) { in_looks(n) } else { u32::MAX }));
        let named = |n: &str| in_looks(n) != 0;
        let unlisted = |n: &str| !listed(n);
        let full_detail = |n: &str| looks.iter().any(|l| l.is_full_detail(n));
        Self::parse_passes(bytes, &split, &|collect| drawn_strips(collect, &named, &unlisted, &full_detail))
    }

    /// Parse a `.rgm`, drawing the meshes `pick` collects from it at their highest detail, and
    /// with each the looks it was lifted out for ([`Lift::Looks`]).
    fn parse_passes(
        bytes: &[u8],
        split: &dyn Fn(&str) -> Option<Lift>,
        pick: &dyn Fn(&Collect) -> Leveled,
    ) -> Result<(Self, Vec<u32>)> {
        let chunky = ChunkyFile::parse(bytes)?;
        let modl = chunky
            .chunks
            .iter()
            .find(|c| c.id_str() == "MODL")
            .ok_or_else(|| ArtError::InvalidRgm("missing FOLD:MODL chunk".into()))?;

        let mut materials = HashMap::new();
        let mut bones = Vec::new();
        let mut markers = Vec::new();
        collect_markers(modl, &mut markers);
        for child in &modl.children {
            if child.kind == ChunkKind::Fold && child.id_str() == "MTRL" {
                if let Some(mat) = parse_mtrl(child) {
                    materials.insert(mat.name.to_ascii_lowercase(), mat);
                }
            } else if child.kind == ChunkKind::Fold && child.id_str() == "SKEL" {
                collect_bones(child, &mut bones);
            }
        }

        let collect = |states: StateFilter, keep: &dyn Fn(&str) -> bool| {
            let mut leveled = Vec::new();
            for child in &modl.children {
                if child.kind == ChunkKind::Fold && child.id_str() == "MESH" {
                    collect_meshes(child, &child.name, states, keep, split, &mut leveled);
                }
            }
            leveled
        };
        let leveled = pick(&collect);
        let min_lod = leveled.iter().map(|(_, tag)| tag.lod).min().unwrap_or(0);
        let (mut submeshes, looks): (Vec<RgmSubmesh>, Vec<u32>) =
            leveled.into_iter().filter(|(_, tag)| tag.lod == min_lod).map(|(sub, tag)| (sub, tag.looks)).unzip();

        // Retail art is left-handed: mirror everything into right-handed engine model
        // space once, here, before anything derives positions from it.
        for sub in &mut submeshes {
            reflect_submesh_to_engine(sub);
            // Other shaders use the vertex colour for other things.
            if !materials.get(&sub.material_name.to_ascii_lowercase()).is_some_and(RgmMaterial::blends_into_ground) {
                sub.own_share = Vec::new();
            }
        }
        for bone in &mut bones {
            bone.local_pos = crate::relic_vec3_to_engine(bone.local_pos);
            bone.local_rot = crate::relic_quat_to_engine(bone.local_rot);
        }

        // Compute turret ring pivot (X/Z centroid of all Turret vertices) and shift Turret & Barrel
        // submeshes into pivot-local coordinates so they rotate cleanly on their turret ring!
        recenter_turret_and_barrel_parts(&mut submeshes);

        Ok((
            Self {
                materials,
                submeshes,
                bones,
                markers,
            },
            looks,
        ))
    }
}

/// What a strip is lifted out of its merged submesh for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Lift {
    /// To be a part of its own, of this name.
    Named(String),
    /// Because only these looks draw it, a bit for each; it keeps the name of its mesh.
    Looks(u32),
}

impl Lift {
    fn looks(lift: Option<&Self>) -> u32 {
        match lift {
            Some(Self::Looks(mask)) => *mask,
            _ => u32::MAX,
        }
    }
}

/// The level of detail a submesh belongs to, and the looks that draw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Tag {
    lod: u8,
    looks: u32,
}

type Leveled = Vec<(RgmSubmesh, Tag)>;

/// Collects every submesh of a model that passes a state filter and a strip name filter.
type Collect<'a> = dyn Fn(StateFilter, &dyn Fn(&str) -> bool) -> Leveled + 'a;

/// The undamaged submeshes of a model whose strips pass `keep`, told by their names.
fn intact_by_name(collect: &Collect, keep: &dyn Fn(&str) -> bool) -> Leveled {
    let mut leveled = collect(StateFilter::INTACT_MODEL, keep);
    // BUG-123: a model whose every mesh is wreck-named (`panzer_iv_wreck.rgm`:
    // `merged material-[panzer_iv_wreck,SHD_Wreck_Panzer]`) is the wreck itself, not
    // an intact vehicle carrying its wrecked state. There the word is part of the
    // model's name, so it stops being a state marker; `damage`, `debris`, `crush` and
    // `critical` strips stay filtered either way.
    // The same holds one step further for a model that is nothing but remains
    // (`stuka_debris.rgm`, strips `debris_01_dmg_01`): `debris` and `rubble` name it.
    if leveled.is_empty() && collect(StateFilter::INTACT_MODEL, &|_| true).is_empty() {
        leveled = collect(StateFilter::WRECK_MODEL, keep);
        if leveled.is_empty() && collect(StateFilter::WRECK_MODEL, &|_| true).is_empty() {
            leveled = collect(StateFilter::REMAINS_MODEL, keep);
        }
    }
    leveled
}

/// The strips a `.rgo` draws: those it `named`, at full detail whatever their names say when
/// a selector says so, and of the `unlisted` ones those that belong to an intact object.
fn drawn_strips(
    collect: &Collect,
    named: &dyn Fn(&str) -> bool,
    unlisted: &dyn Fn(&str) -> bool,
    full_detail: &dyn Fn(&str) -> bool,
) -> Leveled {
    let mut leveled = collect(StateFilter::NOTHING, &|n| named(n) && !full_detail(n));
    leveled.extend(
        collect(StateFilter::NOTHING, &|n| named(n) && full_detail(n))
            .into_iter()
            .map(|(sub, tag)| (sub, Tag { lod: 0, ..tag })),
    );
    let by_name = if leveled.is_empty() {
        intact_by_name(collect, unlisted)
    } else {
        collect(StateFilter::INTACT_MODEL, unlisted)
    };
    leveled.extend(by_name);
    leveled
}

/// Mirror one parsed submesh from relic (left-handed) into engine (right-handed)
/// model space with `S_x` ([`crate::relic_vec3_to_engine`]): positions, normals and
/// pivot reflect, triangles rewind so `Face::Back` culling keeps the outside, and the
/// inverse bind matrices are conjugated (`S M S`) so skinning stays consistent.
///
/// Public so renderer-side parsers that read `.rgm` buffers the model parse skips
/// (building `PANM` panels, leaf-card scatter buffers) land in the same space.
pub fn reflect_submesh_to_engine(sub: &mut RgmSubmesh) {
    for p in &mut sub.positions {
        *p = crate::relic_vec3_to_engine(*p);
    }
    for n in &mut sub.normals {
        *n = crate::relic_vec3_to_engine(*n);
    }
    sub.pivot = crate::relic_vec3_to_engine(sub.pivot);
    crate::relic_indices_to_engine(&mut sub.indices);
    for bone in &mut sub.bone_palette {
        bone.inv_bind_cols = crate::relic_mat4_cols_to_engine(bone.inv_bind_cols);
    }
}

fn collect_markers(chunk: &Chunk<'_>, out: &mut Vec<RgmMarker>) {
    for child in &chunk.children {
        if child.kind == ChunkKind::Data && child.id_str() == "MRKS" {
            out.extend(parse_markers(child.data));
        } else if child.kind == ChunkKind::Fold {
            collect_markers(child, out);
        }
    }
}

/// `DATA:MRKS`: a count, then per marker its name, its parent bone, a 4x3 row matrix and a property list
/// (`key`, value type, value; type 11 is a string, every other a 32-bit number). Stops at
/// the first entry that does not fit.
fn parse_markers(buf: &[u8]) -> Vec<RgmMarker> {
    const TYPE_STRING: u32 = 11;
    let text = |pos: &mut usize| -> Option<String> {
        let n = read_u32(buf, pos)? as usize;
        let s = buf.get(*pos..pos.checked_add(n)?)?;
        *pos += n;
        Some(String::from_utf8_lossy(s).into_owned())
    };
    let marker = |pos: &mut usize| -> Option<RgmMarker> {
        let name = text(pos)?;
        let parent = text(pos)?;
        let mut rows = [[0.0f32; 3]; 4];
        for v in rows.iter_mut().flatten() {
            *v = f32::from_bits(read_u32(buf, pos)?);
        }
        let (mut kind, mut subtype) = (String::new(), String::new());
        for _ in 0..read_u32(buf, pos)? {
            let key = text(pos)?;
            if read_u32(buf, pos)? != TYPE_STRING {
                read_u32(buf, pos)?;
                continue;
            }
            let value = text(pos)?;
            match key.as_str() {
                "marker_type" => kind = value,
                "marker_subtype" => subtype = value,
                _ => {}
            }
        }
        let [right, forward, up, at] = rows.map(crate::relic_vec3_to_engine);
        Some(RgmMarker { name, parent, kind, subtype, pos: at, basis: [right, forward, up] })
    };
    let mut pos = 0;
    let count = read_u32(buf, &mut pos).unwrap_or(0);
    (0..count).map_while(|_| marker(&mut pos)).collect()
}

fn collect_bones(chunk: &Chunk<'_>, out: &mut Vec<RgmBone>) {
    for child in &chunk.children {
        if child.kind == ChunkKind::Data && child.id_str() == "BONE" && child.data.len() >= 56 {
            let parent = i32::from_le_bytes(child.data[0..4].try_into().unwrap_or([0; 4]));
            let mut f = [0.0f32; 12];
            for (i, fi) in f.iter_mut().enumerate() {
                let off = 8 + i * 4;
                *fi = f32::from_le_bytes(child.data[off..off + 4].try_into().unwrap_or([0; 4]));
            }
            let local_rot =
                mat3_cols_to_quat([f[0], f[1], f[2]], [f[3], f[4], f[5]], [f[6], f[7], f[8]]);
            out.push(RgmBone {
                name: child.name.trim_end_matches('\0').to_string(),
                parent,
                local_pos: [f[9], f[10], f[11]],
                local_rot,
            });
        } else if child.kind == ChunkKind::Fold {
            collect_bones(child, out);
        }
    }
}

/// Convert a 3×3 orthonormal rotation matrix given by its 3 columns into a unit quaternion `[x, y, z, w]`.
fn mat3_cols_to_quat(col0: [f32; 3], col1: [f32; 3], col2: [f32; 3]) -> [f32; 4] {
    let (m00, m10, m20) = (col0[0], col0[1], col0[2]);
    let (m01, m11, m21) = (col1[0], col1[1], col1[2]);
    let (m02, m12, m22) = (col2[0], col2[1], col2[2]);

    let trace = m00 + m11 + m22;
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [(m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, 0.25 * s]
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).max(1e-8).sqrt() * 2.0;
        [0.25 * s, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s]
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).max(1e-8).sqrt() * 2.0;
        [(m01 + m10) / s, 0.25 * s, (m12 + m21) / s, (m02 - m20) / s]
    } else {
        let s = (1.0 + m22 - m00 - m11).max(1e-8).sqrt() * 2.0;
        [(m02 + m20) / s, (m12 + m21) / s, 0.25 * s, (m10 - m01) / s]
    };
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if len > 1e-6 && len.is_finite() {
        [q[0] / len, q[1] / len, q[2] / len, q[3] / len]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

fn recenter_turret_and_barrel_parts(submeshes: &mut [RgmSubmesh]) {
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_z = f32::INFINITY;
    let mut max_z = f32::NEG_INFINITY;
    let mut found = false;

    for sub in submeshes.iter() {
        if sub.part_kind != MeshPartKind::Turret {
            continue;
        }
        for &idx in &sub.indices {
            if let Some(&[x, _y, z]) = sub.positions.get(idx as usize) {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_z = min_z.min(z);
                max_z = max_z.max(z);
                found = true;
            }
        }
    }
    if !found {
        return;
    }

    let pivot = [0.5 * (min_x + max_x), 0.0, 0.5 * (min_z + max_z)];
    for sub in submeshes.iter_mut() {
        if matches!(sub.part_kind, MeshPartKind::Turret | MeshPartKind::Barrel) {
            sub.pivot = pivot;
            for p in &mut sub.positions {
                p[0] -= pivot[0];
                p[1] -= pivot[1];
                p[2] -= pivot[2];
            }
        }
    }
}

fn parse_mtrl(chunk: &Chunk<'_>) -> Option<RgmMaterial> {
    let mut mat = RgmMaterial {
        name: chunk.name.clone(),
        ..Default::default()
    };

    for child in &chunk.children {
        if child.kind == ChunkKind::Data && child.id_str() == "INFO" && child.data.len() >= 4 {
            let slen = u32::from_le_bytes(child.data[0..4].try_into().unwrap_or([0; 4])) as usize;
            if 4 + slen <= child.data.len() {
                mat.shader = String::from_utf8_lossy(&child.data[4..4 + slen])
                    .trim_end_matches('\0')
                    .to_ascii_lowercase();
            }
        }
        if child.kind == ChunkKind::Data
            && (child.id_str() == "\0VAR" || child.id_str() == " VAR")
            && child.data.len() >= 12
        {
            let mut c = Cursor::new(child.data);
            let klen = c.read_u32::<LittleEndian>().ok()? as usize;
            let kstart = 4;
            let kend = kstart + klen;
            if kend + 8 > child.data.len() {
                continue;
            }
            let key = String::from_utf8_lossy(&child.data[kstart..kend]).to_ascii_lowercase();
            c.set_position(kend as u64);
            let vtype = c.read_u32::<LittleEndian>().ok()?;
            if vtype == 9 {
                let vlen = c.read_u32::<LittleEndian>().ok()? as usize;
                let vstart = kend + 8;
                let vend = vstart + vlen;
                if vend <= child.data.len() {
                    let val = String::from_utf8_lossy(&child.data[vstart..vend])
                        .trim_end_matches('\0')
                        .to_string();
                    if !val.is_empty() {
                        match key.as_str() {
                            "diffusetex" | "albedotex" | "basetex" => {
                                mat.diffuse_tex = Some(val);
                            }
                            "alphatex" => {
                                mat.alpha_tex = Some(val);
                            }
                            "normalmap" | "normaltex" => {
                                mat.normal_tex = Some(val);
                            }
                            "speculartex" => mat.specular_tex = Some(val),
                            "glosstex" => mat.gloss_tex = Some(val),
                            "occlusiontex" => mat.occlusion_tex = Some(val),
                            "dirttex" => mat.dirt_tex = Some(val),
                            "teamtex" => mat.team_tex = Some(val),
                            "interiortex" => mat.interior_tex = Some(val),
                            "accessorydiffusetex" => mat.decals_mut().diffuse_tex = Some(val),
                            "accessoryalphatex" => mat.decals_mut().alpha_tex = Some(val),
                            "accessorynormaltex" => mat.decals_mut().normal_tex = Some(val),
                            "accessoryspeculartex" => mat.decals_mut().specular_tex = Some(val),
                            "accessoryglosstex" => mat.decals_mut().gloss_tex = Some(val),
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    Some(mat)
}

/// One drawable part of a retail `.rgm`: a DATA v8 strip or a DATA v5 mesh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgmStrip {
    /// Its own name; a nameless v8 strip has none.
    pub name: String,
    /// The mesh chunk it lies in.
    pub mesh: String,
    pub triangles: usize,
}

/// Every strip and mesh a retail `.rgm` packs, whatever state or level of detail it belongs
/// to: what [`RgmModel::parse`] and the `.rgo` choose from.
pub fn rgm_strips(bytes: &[u8]) -> Result<Vec<RgmStrip>> {
    fn walk(chunk: &Chunk<'_>, out: &mut Vec<RgmStrip>) {
        for child in &chunk.children {
            if child.kind == ChunkKind::Fold {
                walk(child, out);
            } else if child.id_str() == "DATA" && child.version == 8 {
                let strips = read_v8_strips(child.data, &mut 1).unwrap_or_default();
                out.extend(strips.into_iter().map(|(name, idx)| RgmStrip {
                    name,
                    mesh: chunk.name.clone(),
                    triangles: idx.len() / 3,
                }));
            } else if child.id_str() == "DATA" && child.version == 5 {
                let subs = parse_mrgm_data_v5_inner(child.data, &chunk.name).unwrap_or_default();
                out.extend(subs.into_iter().map(|sub| RgmStrip {
                    name: chunk.name.clone(),
                    mesh: chunk.name.clone(),
                    triangles: sub.indices.len() / 3,
                }));
            }
        }
    }
    let file = ChunkyFile::parse(bytes)?;
    let mut out = Vec::new();
    for modl in file.chunks.iter().filter(|c| c.id_str() == "MODL") {
        walk(modl, &mut out);
    }
    Ok(out)
}

fn collect_meshes(
    chunk: &Chunk<'_>,
    group_name: &str,
    states: StateFilter,
    keep: &dyn Fn(&str) -> bool,
    split: &dyn Fn(&str) -> Option<Lift>,
    out: &mut Leveled,
) {
    let nl = chunk.name.to_ascii_lowercase();
    // Skip damaged/wreckage/clone/interior/upgrade-state duplicates (like Medic_Mod red cross tarp
    // on bunkers, or dmg01/dmg02 wrecked variants on intact base buildings!).
    if states != StateFilter::NOTHING
        && (nl.contains("damage")
            || nl.contains("dmg01")
            || nl.contains("dmg02")
            || nl.contains("-clone")
            || nl.contains("_interior")
            || (states.wreck_is_state && nl.contains("wreck"))
            || (states.remains_are_state && (nl.contains("rubble") || nl.contains("debris")))
            || nl.contains("medic_mod")
            || nl.contains("full_health_flag")
            || nl.contains("flag_damage"))
    {
        return;
    }

    let next_group = if chunk.id_str() == "MGRP" && !chunk.name.is_empty() {
        chunk.name.as_str()
    } else {
        group_name
    };

    // DATA v8 lives under FOLD:MRGM. DATA v5 lives under FOLD:TRIM (one mesh per chunk).
    for child in &chunk.children {
        if child.kind == ChunkKind::Data && child.id_str() == "DATA" && child.version == 8 {
            for (mut sub, tag) in parse_mrgm_data_v8(child.data, &chunk.name, states, keep, split) {
                if !sub.indices.is_empty() && !sub.positions.is_empty() {
                    sub.group_name = next_group.to_string();
                    out.push((sub, tag));
                }
            }
        } else if child.kind == ChunkKind::Data && child.id_str() == "DATA" && child.version == 5 {
            if !keep(&chunk.name) {
                continue;
            }
            let tag = Tag {
                lod: strip_lod_level(&chunk.name),
                looks: Lift::looks(split(&chunk.name).as_ref()),
            };
            for mut sub in parse_mrgm_data_v5_in(child.data, &chunk.name, states) {
                if !sub.indices.is_empty() && !sub.positions.is_empty() {
                    sub.group_name = next_group.to_string();
                    out.push((sub, tag));
                }
            }
        } else if child.kind == ChunkKind::Fold {
            collect_meshes(child, next_group, states, keep, split, out);
        }
    }
}

/// Which mesh, strip and material names mark a damage state the parser leaves out.
///
/// An intact vehicle packs its wrecked look into the same file (`T34_76_Wrecked`,
/// `WRK_maingun_barrel`), so there `wreck` marks a state. A wreck model
/// (`panzer_iv_wreck.rgm`) carries the word in every name, so there it does not (BUG-123).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StateFilter {
    wreck_is_state: bool,
    /// `debris` and `rubble` mark a state; false only for a model that is all remains.
    remains_are_state: bool,
    /// `damage`, `crush` and `critical` mark a state; false only when the caller names the
    /// strips to draw ([`RgmModel::parse_placed`]).
    damage_is_state: bool,
}

impl StateFilter {
    const INTACT_MODEL: Self = Self { wreck_is_state: true, remains_are_state: true, damage_is_state: true };
    const WRECK_MODEL: Self = Self { wreck_is_state: false, remains_are_state: true, damage_is_state: true };
    const REMAINS_MODEL: Self = Self { wreck_is_state: false, remains_are_state: false, damage_is_state: true };
    const NOTHING: Self = Self { wreck_is_state: false, remains_are_state: false, damage_is_state: false };

    /// A strip or material name that belongs to a damage state.
    fn skips(self, s: &str) -> bool {
        let l = s.to_ascii_lowercase();
        (self.wreck_is_state && l.contains("wreck"))
            || (self.damage_is_state
                && ["crush", "critical", "damage", "dmg01", "dmg02"].iter().any(|w| l.contains(w)))
            || (self.remains_are_state && (l.contains("rubble") || l.contains("debris")))
    }

    /// A DATA v5 mesh that belongs to a damage state. v5 wreck parts are named `WRK_*`
    /// (`WRK_maingun_barrel`), which does not contain "wreck".
    fn skips_v5_part(self, name: &str) -> bool {
        (self.wreck_is_state && name.to_ascii_lowercase().starts_with("wrk_")) || self.skips(name)
    }
}

#[cfg(test)]
fn is_wreck_or_damaged_name(s: &str) -> bool {
    StateFilter::INTACT_MODEL.skips(s)
}

fn classify_strip_part(name: &str) -> MeshPartKind {
    let l = name.to_ascii_lowercase();
    if (l.contains("barrel")
        || l.contains("main_gun")
        || l.contains("maingun")
        || l.contains("cannon"))
        && !l.contains("mg_barrel")
        && !l.contains("hull")
    {
        MeshPartKind::Barrel
    } else if l.contains("turret")
        || l.contains("mantlet")
        || l.contains("cupola")
        || l.contains("pintle")
        || l.contains("commander_hatch")
    {
        MeshPartKind::Turret
    } else {
        MeshPartKind::Body
    }
}

#[cfg(test)]
fn is_v5_skipped_part(name: &str) -> bool {
    StateFilter::INTACT_MODEL.skips_v5_part(name)
}

#[cfg(test)]
fn parse_mrgm_data_v5(buf: &[u8], mesh_name: &str) -> Vec<RgmSubmesh> {
    parse_mrgm_data_v5_in(buf, mesh_name, StateFilter::INTACT_MODEL)
}

fn parse_mrgm_data_v5_in(buf: &[u8], mesh_name: &str, states: StateFilter) -> Vec<RgmSubmesh> {
    if states.skips_v5_part(mesh_name) {
        return Vec::new();
    }
    parse_mrgm_data_v5_inner(buf, mesh_name).unwrap_or_default()
}

/// `DATA v5` (FOLD:TRIM) is the per-mesh layout used by Sherman, Tiger I, and Churchill.
/// It is not v8 with a different version: the vertex declaration and vertex buffer come
/// first, then one triangle list, the material name, and an optional bone palette.
fn parse_mrgm_data_v5_inner(buf: &[u8], mesh_name: &str) -> Option<Vec<RgmSubmesh>> {
    if buf.len() < 24 {
        return None;
    }
    let mut pos = 0usize;
    let attr_count = read_u32(buf, &mut pos)? as usize;
    if attr_count == 0 || attr_count > 32 {
        return None;
    }

    let mut pos_off: Option<(usize, u32)> = None;
    let mut bi_off: Option<(usize, u32)> = None;
    let mut bw_off: Option<(usize, u32)> = None;
    let mut nrm_off: Option<(usize, u32)> = None;
    let mut uv_off: Option<(usize, u32)> = None;
    let mut colour_off: Option<usize> = None;
    let mut cur_off = 0usize;
    for _ in 0..attr_count {
        let usage = read_u32(buf, &mut pos)?;
        let _slot = read_u32(buf, &mut pos)?;
        let fmt = read_u32(buf, &mut pos)?;
        let size = attr_byte_size(fmt)?;
        match usage {
            0 if pos_off.is_none() => pos_off = Some((cur_off, fmt)),
            1 if bi_off.is_none() => bi_off = Some((cur_off, fmt)),
            2 if bw_off.is_none() => bw_off = Some((cur_off, fmt)),
            3 if nrm_off.is_none() => nrm_off = Some((cur_off, fmt)),
            6 if fmt == 2 && colour_off.is_none() => colour_off = Some(cur_off),
            8 if uv_off.is_none() => uv_off = Some((cur_off, fmt)),
            _ => {}
        }
        cur_off += size;
    }
    let (p_off, p_fmt) = pos_off?;

    let vert_count = read_u32(buf, &mut pos)? as usize;
    let vert_stride = read_u32(buf, &mut pos)? as usize;
    if vert_count == 0 || vert_count > 200_000 || vert_stride != cur_off || vert_stride < 12 {
        return None;
    }
    let vb_len = vert_count.checked_mul(vert_stride)?;
    if pos + vb_len > buf.len() {
        return None;
    }
    let vb = &buf[pos..pos + vb_len];
    pos += vb_len;

    // u32 0, u32 index_count, u32 3 (triangle list), u32 index_count
    let index_tag = read_u32(buf, &mut pos)?;
    let index_count = read_u32(buf, &mut pos)? as usize;
    let topology = read_u32(buf, &mut pos)?;
    let index_count_dup = read_u32(buf, &mut pos)? as usize;
    if index_tag != 0 || topology != 3 || index_count != index_count_dup {
        return None;
    }
    if index_count == 0
        || index_count > 600_000
        || !index_count.is_multiple_of(3)
        || pos + index_count * 2 > buf.len()
    {
        return None;
    }
    let mut indices = Vec::with_capacity(index_count);
    for _ in 0..index_count {
        let idx = u16::from_le_bytes([buf[pos], buf[pos + 1]]);
        if idx as usize >= vert_count {
            return None;
        }
        indices.push(u32::from(idx));
        pos += 2;
    }

    let name_len = read_u32(buf, &mut pos)? as usize;
    if name_len > 256 || pos + name_len > buf.len() {
        return None;
    }
    let name_bytes = &buf[pos..pos + name_len];
    pos += name_len;
    let material_name = if name_bytes
        .iter()
        .all(|b| b.is_ascii_graphic() || *b == b' ')
    {
        String::from_utf8_lossy(name_bytes).into_owned()
    } else {
        extract_material_from_chunk_name(mesh_name).unwrap_or_default()
    };
    // Material id is a texture name (`sherman_wreck` on intact `CRS_Orphan_*` pieces).
    // Damage state is the mesh name, filtered above.

    let bone_palette = parse_v5_bone_palette(buf, pos).unwrap_or_default();
    let has_skinning = !bone_palette.is_empty() && bi_off.is_some() && bw_off.is_some();
    let max_bone_idx = bone_palette.len().saturating_sub(1) as u16;

    let mut positions = Vec::with_capacity(vert_count);
    let mut normals = Vec::with_capacity(vert_count);
    let mut uvs = Vec::with_capacity(vert_count);
    let own_share: Vec<u8> =
        colour_off.map_or_else(Vec::new, |at| vb.iter().skip(at).step_by(vert_stride).copied().collect());
    let mut joint_indices = if has_skinning {
        Vec::with_capacity(vert_count)
    } else {
        Vec::new()
    };
    let mut joint_weights = if has_skinning {
        Vec::with_capacity(vert_count)
    } else {
        Vec::new()
    };

    for vi in 0..vert_count {
        let v = &vb[vi * vert_stride..(vi + 1) * vert_stride];
        let (px, py, pz) = if p_fmt == 14 && p_off + 8 <= vert_stride {
            (
                f16_to_f32(u16::from_le_bytes([v[p_off], v[p_off + 1]])),
                f16_to_f32(u16::from_le_bytes([v[p_off + 2], v[p_off + 3]])),
                f16_to_f32(u16::from_le_bytes([v[p_off + 4], v[p_off + 5]])),
            )
        } else if p_off + 12 <= vert_stride {
            (
                f32::from_le_bytes(v[p_off..p_off + 4].try_into().ok()?),
                f32::from_le_bytes(v[p_off + 4..p_off + 8].try_into().ok()?),
                f32::from_le_bytes(v[p_off + 8..p_off + 12].try_into().ok()?),
            )
        } else {
            return None;
        };
        if !px.is_finite() || !py.is_finite() || !pz.is_finite() {
            return None;
        }
        positions.push([px, py, pz]);

        if has_skinning
            && let (Some((io, ifmt)), Some((wo, wfmt))) = (bi_off, bw_off) {
                if ifmt == 2 && wfmt == 2 && io + 4 <= vert_stride && wo + 4 <= vert_stride {
                    // Same packing as DATA v8: UBYTE4 indices, D3DCOLOR BGRA weights.
                    let idx = [
                        (v[io] as u16).min(max_bone_idx),
                        (v[io + 1] as u16).min(max_bone_idx),
                        (v[io + 2] as u16).min(max_bone_idx),
                        (v[io + 3] as u16).min(max_bone_idx),
                    ];
                    let w0 = v[wo + 2] as f32 / 255.0;
                    let w1 = v[wo + 1] as f32 / 255.0;
                    let w2 = v[wo] as f32 / 255.0;
                    let w3 = v[wo + 3] as f32 / 255.0;
                    let sum = w0 + w1 + w2 + w3;
                    let w = if sum > 1e-4 {
                        [w0 / sum, w1 / sum, w2 / sum, w3 / sum]
                    } else {
                        [1.0, 0.0, 0.0, 0.0]
                    };
                    joint_indices.push(idx);
                    joint_weights.push(w);
                } else {
                    joint_indices.push([0, 0, 0, 0]);
                    joint_weights.push([1.0, 0.0, 0.0, 0.0]);
                }
            }

        if let Some((no, nfmt)) = nrm_off {
            if nfmt == 4 && no + 12 <= vert_stride {
                let nx = f32::from_le_bytes(v[no..no + 4].try_into().ok()?);
                let ny = f32::from_le_bytes(v[no + 4..no + 8].try_into().ok()?);
                let nz = f32::from_le_bytes(v[no + 8..no + 12].try_into().ok()?);
                let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-5);
                normals.push([nx / len, ny / len, nz / len]);
            } else if nfmt == 2 && no + 4 <= vert_stride {
                // D3DCOLOR BGRA packed normal (same swizzle as DATA v8).
                let nx = (v[no + 2] as f32 / 127.5) - 1.0;
                let ny = (v[no + 1] as f32 / 127.5) - 1.0;
                let nz = (v[no] as f32 / 127.5) - 1.0;
                let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-5);
                normals.push([nx / len, ny / len, nz / len]);
            } else {
                normals.push([0.0, 1.0, 0.0]);
            }
        } else {
            normals.push([0.0, 1.0, 0.0]);
        }

        if let Some((uo, fmt)) = uv_off {
            if (fmt == 13 && uo + 4 <= vert_stride) || (fmt == 14 && uo + 8 <= vert_stride) {
                // Half-float UV pair (fmt 14 carries two more halves after it).
                let u = f16_to_f32(u16::from_le_bytes([v[uo], v[uo + 1]]));
                let vc = f16_to_f32(u16::from_le_bytes([v[uo + 2], v[uo + 3]]));
                uvs.push([u, vc]);
            } else if fmt == 2 && uo + 4 <= vert_stride {
                // D3DCOLOR BGRA packed UV0 (R = byte 2 = U, G = byte 1 = V).
                let u = v[uo + 2] as f32 / 255.0;
                let v_coord = v[uo + 1] as f32 / 255.0;
                uvs.push([u, v_coord]);
            } else if fmt == 3 && uo + 8 <= vert_stride {
                let u = f32::from_le_bytes(v[uo..uo + 4].try_into().ok()?);
                let vc = f32::from_le_bytes(v[uo + 4..uo + 8].try_into().ok()?);
                uvs.push([u, vc]);
            } else {
                uvs.push([0.0, 0.0]);
            }
        } else {
            uvs.push([0.0, 0.0]);
        }
    }

    Some(vec![RgmSubmesh {
        name: mesh_name.to_string(),
        group_name: String::new(),
        material_name,
        part_kind: classify_strip_part(mesh_name),
        pivot: [0.0, 0.0, 0.0],
        positions,
        normals,
        uvs,
        uvs1: Vec::new(),
        own_share,
        indices,
        joint_indices,
        joint_weights,
        bone_palette,
    }])
}

/// Bone palette after the v5 material name: `u32 count`, then per bone 48B bind + 48B
/// inverse-bind (4×3 row-vector) + name. Same matrix layout `DATA v8` stores.
fn parse_v5_bone_palette(buf: &[u8], mut pos: usize) -> Option<Vec<RgmPaletteBone>> {
    let bone_cnt = read_u32(buf, &mut pos)? as usize;
    if bone_cnt > 256 {
        return None;
    }
    let mut parsed = Vec::with_capacity(bone_cnt);
    for _ in 0..bone_cnt {
        if pos + 100 > buf.len() {
            return None;
        }
        pos += 48;
        let mut inv_f = [0.0f32; 12];
        for slot in &mut inv_f {
            *slot = f32::from_le_bytes(buf[pos..pos + 4].try_into().ok()?);
            pos += 4;
        }
        let inv_bind_cols = [
            [inv_f[0], inv_f[1], inv_f[2], 0.0],
            [inv_f[3], inv_f[4], inv_f[5], 0.0],
            [inv_f[6], inv_f[7], inv_f[8], 0.0],
            [inv_f[9], inv_f[10], inv_f[11], 1.0],
        ];
        let nlen = read_u32(buf, &mut pos)? as usize;
        if nlen == 0 || nlen > 128 || pos + nlen > buf.len() {
            return None;
        }
        let bname = String::from_utf8_lossy(&buf[pos..pos + nlen])
            .trim_end_matches('\0')
            .to_string();
        if bname.is_empty() || !bname.bytes().all(|b| b.is_ascii_graphic() || b == b' ') {
            return None;
        }
        pos += nlen;
        parsed.push(RgmPaletteBone {
            name: bname,
            inv_bind_cols,
        });
    }
    // Eight trailing zero bytes follow the palette (also present when count is 0).
    if pos + 8 > buf.len() {
        return None;
    }
    Some(parsed)
}

fn parse_mrgm_data_v8(
    buf: &[u8],
    fallback_name: &str,
    states: StateFilter,
    keep: &dyn Fn(&str) -> bool,
    split: &dyn Fn(&str) -> Option<Lift>,
) -> Leveled {
    parse_mrgm_data_v8_inner(buf, fallback_name, states, keep, split).unwrap_or_default()
}

/// The strip table a DATA v8 buffer opens with: each strip's name and triangle indices.
fn read_v8_strips(buf: &[u8], pos: &mut usize) -> Option<Vec<(String, Vec<u32>)>> {
    let strip_count = read_u32(buf, pos)? as usize;
    if strip_count == 0 || strip_count > 1024 {
        return None;
    }

    let mut strips: Vec<(String, Vec<u32>)> = Vec::with_capacity(strip_count);
    for _ in 0..strip_count {
        let icnt = read_u32(buf, pos)? as usize;
        if icnt > 200_000 || *pos + icnt * 2 > buf.len() {
            return None;
        }
        let mut s_indices = Vec::with_capacity(icnt);
        for _ in 0..icnt {
            let idx = u16::from_le_bytes([buf[*pos], buf[*pos + 1]]);
            s_indices.push(u32::from(idx));
            *pos += 2;
        }
        // 12-byte bounding/center floats + 1-byte optional bone/part name flag
        if *pos + 13 > buf.len() {
            return None;
        }
        *pos += 12;
        let has_name = buf[*pos];
        *pos += 1;
        let mut s_name = String::new();
        if has_name != 0 {
            let blen = read_u32(buf, pos)? as usize;
            if *pos + blen > buf.len() {
                return None;
            }
            s_name = String::from_utf8_lossy(&buf[*pos..*pos + blen])
                .trim_end_matches('\0')
                .to_string();
            *pos += blen;
        }
        strips.push((s_name, s_indices));
    }
    Some(strips)
}

fn parse_mrgm_data_v8_inner(
    buf: &[u8],
    fallback_name: &str,
    states: StateFilter,
    keep: &dyn Fn(&str) -> bool,
    split: &dyn Fn(&str) -> Option<Lift>,
) -> Option<Leveled> {
    if buf.len() < 32 {
        return None;
    }
    let mut pos = 1usize; // skip leading flag byte
    let strips = read_v8_strips(buf, &mut pos)?;

    let attr_count = read_u32(buf, &mut pos)? as usize;
    if attr_count == 0 || attr_count > 32 || pos + attr_count * 12 + 8 > buf.len() {
        return None;
    }

    let mut pos_off: Option<(usize, u32)> = None;
    let mut bi_off: Option<(usize, u32)> = None;
    let mut bw_off: Option<(usize, u32)> = None;
    let mut nrm_off: Option<(usize, u32)> = None;
    let mut uv_off: Option<(usize, u32)> = None;
    let mut colour_off: Option<usize> = None;
    let mut cur_off = 0usize;

    for _ in 0..attr_count {
        let usage = read_u32(buf, &mut pos)?;
        let _slot = read_u32(buf, &mut pos)?;
        let fmt = read_u32(buf, &mut pos)?;
        let size = attr_byte_size(fmt)?;
        match usage {
            0 if pos_off.is_none() => pos_off = Some((cur_off, fmt)),
            1 if bi_off.is_none() => bi_off = Some((cur_off, fmt)),
            2 if bw_off.is_none() => bw_off = Some((cur_off, fmt)),
            3 if nrm_off.is_none() => nrm_off = Some((cur_off, fmt)),
            // A D3DCOLOR: blue, green and red are alike, alpha is always full.
            6 if fmt == 2 && colour_off.is_none() => colour_off = Some(cur_off),
            8 if uv_off.is_none() => uv_off = Some((cur_off, fmt)),
            _ => {}
        }
        cur_off += size;
    }

    let vert_count = read_u32(buf, &mut pos)? as usize;
    let vert_stride = read_u32(buf, &mut pos)? as usize;
    if vert_count == 0 || vert_stride < 12 || vert_count > 200_000 {
        return None;
    }
    let vb_len = vert_count.checked_mul(vert_stride)?;
    if pos + vb_len > buf.len() {
        return None;
    }
    let vb = &buf[pos..pos + vb_len];
    pos += vb_len;

    // Validate all strip indices against vert_count
    if strips
        .iter()
        .any(|(_, idxs)| idxs.iter().any(|&i| (i as usize) >= vert_count))
    {
        return None;
    }

    // Material name follows vertex buffer: u32 version (3), u32 name_len, bytes
    let mut material_name = extract_material_from_chunk_name(fallback_name).unwrap_or_default();
    if pos + 8 <= buf.len() {
        let _tag = read_u32(buf, &mut pos)?;
        if let Some(mlen) = read_u32(buf, &mut pos) {
            let mlen = mlen as usize;
            if mlen > 0 && mlen < 256 && pos + mlen <= buf.len() {
                let s = String::from_utf8_lossy(&buf[pos..pos + mlen]);
                if s.chars().all(|ch| ch.is_ascii_graphic() || ch == ' ') {
                    material_name = s.into_owned();
                }
                pos += mlen;
            }
        }
    }

    // Skip entire wrecked / critical-tread / damaged submeshes (e.g. T34_76_Wrecked, Critical_Treads!)
    if states.skips(&material_name) {
        return Some(Vec::new());
    }

    // Optional trailing bone palette: u32 bone_count, then per bone:
    //   48B bind 4x3 (row-vector) + 48B inv_bind 4x3 (row-vector) + u32 name_len + ASCII name
    let mut bone_palette = Vec::new();
    if pos + 4 <= buf.len() {
        let mut ppos = pos;
        if let Some(bone_cnt) = read_u32(buf, &mut ppos) {
            let bone_cnt = bone_cnt as usize;
            if bone_cnt > 0 && bone_cnt <= 256 {
                let mut parsed = Vec::with_capacity(bone_cnt);
                let mut ok = true;
                for _ in 0..bone_cnt {
                    if ppos + 100 > buf.len() {
                        ok = false;
                        break;
                    }
                    // Skip 48B bind matrix, read 48B inverse-bind matrix (12 floats = 4 rows of 3)
                    // Reading those 4 rows as 4 columns gives the exact column-vector Mat4!
                    ppos += 48;
                    let mut inv_f = [0.0f32; 12];
                    for slot in &mut inv_f {
                        *slot =
                            f32::from_le_bytes(buf[ppos..ppos + 4].try_into().unwrap_or([0; 4]));
                        ppos += 4;
                    }
                    let inv_bind_cols = [
                        [inv_f[0], inv_f[1], inv_f[2], 0.0],
                        [inv_f[3], inv_f[4], inv_f[5], 0.0],
                        [inv_f[6], inv_f[7], inv_f[8], 0.0],
                        [inv_f[9], inv_f[10], inv_f[11], 1.0],
                    ];
                    let Some(nlen) = read_u32(buf, &mut ppos) else {
                        ok = false;
                        break;
                    };
                    let nlen = nlen as usize;
                    if nlen == 0 || nlen > 128 || ppos + nlen > buf.len() {
                        ok = false;
                        break;
                    }
                    let bname = String::from_utf8_lossy(&buf[ppos..ppos + nlen])
                        .trim_end_matches('\0')
                        .to_string();
                    ppos += nlen;
                    parsed.push(RgmPaletteBone {
                        name: bname,
                        inv_bind_cols,
                    });
                }
                if ok && parsed.len() == bone_cnt {
                    bone_palette = parsed;
                }
            }
        }
    }

    let (p_off, p_fmt) = pos_off.unwrap_or((0, 4));
    let has_skinning = !bone_palette.is_empty() && bi_off.is_some() && bw_off.is_some();
    let max_bone_idx = bone_palette.len().saturating_sub(1) as u16;
    let mut positions = Vec::with_capacity(vert_count);
    let mut normals = Vec::with_capacity(vert_count);
    let mut uvs = Vec::with_capacity(vert_count);
    let own_share: Vec<u8> = match colour_off {
        Some(at) if at < vert_stride => vb.iter().skip(at).step_by(vert_stride).copied().collect(),
        _ => Vec::new(),
    };
    let mut joint_indices = if has_skinning {
        Vec::with_capacity(vert_count)
    } else {
        Vec::new()
    };
    let mut joint_weights = if has_skinning {
        Vec::with_capacity(vert_count)
    } else {
        Vec::new()
    };

    for vi in 0..vert_count {
        let v = &vb[vi * vert_stride..(vi + 1) * vert_stride];
        let (px, py, pz) = if p_fmt == 14 && p_off + 8 <= vert_stride {
            (
                f16_to_f32(u16::from_le_bytes([v[p_off], v[p_off + 1]])),
                f16_to_f32(u16::from_le_bytes([v[p_off + 2], v[p_off + 3]])),
                f16_to_f32(u16::from_le_bytes([v[p_off + 4], v[p_off + 5]])),
            )
        } else {
            (
                f32::from_le_bytes(v[p_off..p_off + 4].try_into().ok()?),
                f32::from_le_bytes(v[p_off + 4..p_off + 8].try_into().ok()?),
                f32::from_le_bytes(v[p_off + 8..p_off + 12].try_into().ok()?),
            )
        };
        positions.push([px, py, pz]);

        if has_skinning
            && let (Some((io, ifmt)), Some((wo, wfmt))) = (bi_off, bw_off) {
                if ifmt == 2 && wfmt == 2 && io + 4 <= vert_stride && wo + 4 <= vert_stride {
                    // BLENDINDICES is UBYTE4 [i0, i1, i2, i3];
                    // BLENDWEIGHT is D3DCOLOR BGRA so (x,y,z,w) = (R=b[2], G=b[1], B=b[0], A=b[3]).
                    let idx = [
                        (v[io] as u16).min(max_bone_idx),
                        (v[io + 1] as u16).min(max_bone_idx),
                        (v[io + 2] as u16).min(max_bone_idx),
                        (v[io + 3] as u16).min(max_bone_idx),
                    ];
                    let w0 = v[wo + 2] as f32 / 255.0;
                    let w1 = v[wo + 1] as f32 / 255.0;
                    let w2 = v[wo] as f32 / 255.0;
                    let w3 = v[wo + 3] as f32 / 255.0;
                    let sum = w0 + w1 + w2 + w3;
                    let w = if sum > 1e-4 {
                        [w0 / sum, w1 / sum, w2 / sum, w3 / sum]
                    } else {
                        [1.0, 0.0, 0.0, 0.0]
                    };
                    joint_indices.push(idx);
                    joint_weights.push(w);
                } else {
                    joint_indices.push([0, 0, 0, 0]);
                    joint_weights.push([1.0, 0.0, 0.0, 0.0]);
                }
            }

        if let Some((no, nfmt)) = nrm_off {
            if nfmt == 4 && no + 12 <= vert_stride {
                let nx = f32::from_le_bytes(v[no..no + 4].try_into().ok()?);
                let ny = f32::from_le_bytes(v[no + 4..no + 8].try_into().ok()?);
                let nz = f32::from_le_bytes(v[no + 8..no + 12].try_into().ok()?);
                let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-5);
                normals.push([nx / len, ny / len, nz / len]);
            } else if nfmt == 2 && no + 4 <= vert_stride {
                // D3DCOLOR BGRA packed normal
                let nx = (v[no + 2] as f32 / 127.5) - 1.0;
                let ny = (v[no + 1] as f32 / 127.5) - 1.0;
                let nz = (v[no] as f32 / 127.5) - 1.0;
                let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-5);
                normals.push([nx / len, ny / len, nz / len]);
            } else {
                normals.push([0.0, 1.0, 0.0]);
            }
        } else {
            normals.push([0.0, 1.0, 0.0]);
        }

        if let Some((uo, fmt)) = uv_off {
            if fmt == 13 && uo + 4 <= vert_stride {
                // D3DDECLTYPE_FLOAT16_2 (used by CoH2 soldiers, tanks, & base structures!)
                let u = f16_to_f32(u16::from_le_bytes([v[uo], v[uo + 1]]));
                let vc = f16_to_f32(u16::from_le_bytes([v[uo + 2], v[uo + 3]]));
                uvs.push([u, vc]);
            } else if fmt == 14 && uo + 8 <= vert_stride {
                let u = f16_to_f32(u16::from_le_bytes([v[uo], v[uo + 1]]));
                let vc = f16_to_f32(u16::from_le_bytes([v[uo + 2], v[uo + 3]]));
                uvs.push([u, vc]);
            } else if fmt == 2 && uo + 4 <= vert_stride {
                // D3DCOLOR BGRA packed UV0 (R = b2 = U, G = b1 = V)
                let u = v[uo + 2] as f32 / 255.0;
                let v_coord = v[uo + 1] as f32 / 255.0;
                uvs.push([u, v_coord]);
            } else if fmt == 3 && uo + 8 <= vert_stride {
                let u = f32::from_le_bytes(v[uo..uo + 4].try_into().ok()?);
                let vc = f32::from_le_bytes(v[uo + 4..uo + 8].try_into().ok()?);
                uvs.push([u, vc]);
            } else {
                uvs.push([0.0, 0.0]);
            }
        } else {
            uvs.push([0.0, 0.0]);
        }
    }

    // Group non-wreck strips by LOD level and anatomical part kind (Body / Turret / Barrel),
    // and by split key for strips the caller lifts out.
    type GroupKey = (u8, MeshPartKind, Option<Lift>);
    let mut groups: Vec<(GroupKey, Vec<u32>)> = Vec::new();
    for (sname, idxs) in strips {
        if !sname.is_empty() && states.skips(&sname) {
            continue;
        }
        if !keep(&sname) {
            continue;
        }
        let key = (strip_lod_level(&sname), classify_strip_part(&sname), split(&sname));
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, acc)) => acc.extend(idxs),
            None => groups.push((key, idxs)),
        }
    }
    groups.sort_by(|((la, ka, sa), _), ((lb, kb, sb), _)| {
        (*la, *ka as u8, sa.is_some(), sa).cmp(&(*lb, *kb as u8, sb.is_some(), sb))
    });

    let mut out = Vec::new();
    for ((lod, kind, lift), idxs) in groups {
        if idxs.is_empty() {
            continue;
        }
        let tag = Tag { lod, looks: Lift::looks(lift.as_ref()) };
        if let Some(lift) = lift {
            let name = match lift {
                Lift::Named(name) => name,
                Lift::Looks(_) => fallback_name.to_string(),
            };
            out.push((
                compact_split_submesh(
                    name,
                    &material_name,
                    kind,
                    &idxs,
                    [&positions, &normals],
                    &uvs,
                    &own_share,
                    &joint_indices,
                    &joint_weights,
                    &bone_palette,
                ),
                tag,
            ));
            continue;
        }
        out.push((
            RgmSubmesh {
                name: fallback_name.to_string(),
                group_name: String::new(),
                material_name: material_name.clone(),
                part_kind: kind,
                pivot: [0.0, 0.0, 0.0],
                positions: positions.clone(),
                normals: normals.clone(),
                uvs: uvs.clone(),
                uvs1: Vec::new(),
                own_share: own_share.clone(),
                indices: idxs,
                joint_indices: joint_indices.clone(),
                joint_weights: joint_weights.clone(),
                bone_palette: bone_palette.clone(),
            },
            tag,
        ));
    }
    Some(out)
}

/// A split strip group as its own submesh, carrying only the vertices its triangles use.
#[allow(clippy::too_many_arguments)]
fn compact_split_submesh(
    name: String,
    material_name: &str,
    kind: MeshPartKind,
    idxs: &[u32],
    [positions, normals]: [&Vec<[f32; 3]>; 2],
    uvs: &[[f32; 2]],
    own_share: &[u8],
    joint_indices: &[[u16; 4]],
    joint_weights: &[[f32; 4]],
    bone_palette: &[RgmPaletteBone],
) -> RgmSubmesh {
    let mut remap: HashMap<u32, u32> = HashMap::new();
    let mut used: Vec<usize> = Vec::new();
    let indices: Vec<u32> = idxs
        .iter()
        .map(|&i| {
            *remap.entry(i).or_insert_with(|| {
                used.push(i as usize);
                (used.len() - 1) as u32
            })
        })
        .collect();
    let pick = |v: &[[f32; 3]]| used.iter().map(|&i| v.get(i).copied().unwrap_or_default()).collect();
    let skinned = joint_indices.len() == positions.len() && joint_weights.len() == positions.len();
    RgmSubmesh {
        name,
        group_name: String::new(),
        material_name: material_name.to_string(),
        part_kind: kind,
        pivot: [0.0, 0.0, 0.0],
        positions: pick(positions),
        normals: pick(normals),
        uvs: used.iter().map(|&i| uvs.get(i).copied().unwrap_or_default()).collect(),
        uvs1: Vec::new(),
        own_share: if own_share.is_empty() { Vec::new() } else { used.iter().map(|&i| own_share[i]).collect() },
        indices,
        joint_indices: if skinned { used.iter().map(|&i| joint_indices[i]).collect() } else { Vec::new() },
        joint_weights: if skinned { used.iter().map(|&i| joint_weights[i]).collect() } else { Vec::new() },
        bone_palette: if skinned { bone_palette.to_vec() } else { Vec::new() },
    }
}

fn attr_byte_size(fmt: u32) -> Option<usize> {
    match fmt {
        0 => Some(4),  // f32
        2 => Some(4),  // D3DCOLOR / u8x4
        3 => Some(8),  // f32x2
        4 => Some(12), // f32x3
        5 => Some(16), // f32x4
        13 => Some(4), // f16x2 / u8x4
        14 => Some(8), // f16x4
        _ => None,
    }
}

fn extract_material_from_chunk_name(name: &str) -> Option<String> {
    let start = name.find('[')? + 1;
    let end = name[start..].find(']')? + start;
    let inner = &name[start..end];
    inner.rsplit(',').next().map(|s| s.trim().to_string())
}

fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits & 0x8000) as u32) << 16;
    let exp = ((bits >> 10) & 0x1f) as u32;
    let frac = (bits & 0x03ff) as u32;
    let f_bits = if exp == 0 {
        if frac == 0 {
            sign
        } else {
            let mut m = frac;
            let mut e = 127 - 14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03ff;
            sign | (e << 23) | (m << 13)
        }
    } else if exp == 31 {
        sign | 0x7f80_0000 | (frac << 13)
    } else {
        sign | ((exp + (127 - 15)) << 23) | (frac << 13)
    };
    f32::from_bits(f_bits)
}

fn read_u32(buf: &[u8], pos: &mut usize) -> Option<u32> {
    if *pos + 4 > buf.len() {
        return None;
    }
    let v = u32::from_le_bytes(buf[*pos..*pos + 4].try_into().ok()?);
    *pos += 4;
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RgoAnimator;

    #[test]
    fn filters_wreck_and_critical_names() {
        assert!(is_wreck_or_damaged_name("T34_76_Wrecked"));
        assert!(is_wreck_or_damaged_name("Critical_Treads"));
        assert!(is_wreck_or_damaged_name("CRUSH_Turret"));
        assert!(is_wreck_or_damaged_name("dmg01_roof"));
        assert!(!is_wreck_or_damaged_name("T34_76_Healthy"));
        assert!(!is_wreck_or_damaged_name("dmg00_roof"));
    }

    /// The structures of the player's own game say, point by point, how much of the ground
    /// shows on them: on the parts made for it only, all of it on the skirts that go into
    /// the ground and none of it on top.
    /// M85: one reading of a structure's model for all its looks gives each look the very
    /// strips that a reading for that look alone gives.
    #[test]
    fn m85_one_reading_gives_every_look_of_a_structure() {
        let Some(vfs) = mount_retail() else {
            eprintln!("CoH2 install not found, skipped");
            return;
        };
        // Every triangle by its corners, to the millimetre.
        let sheet = |subs: &mut dyn Iterator<Item = &RgmSubmesh>| {
            let mut out: Vec<[[i32; 3]; 3]> = Vec::new();
            for s in subs {
                let at = |i: u32| [0, 1, 2].map(|k| ((s.positions[i as usize][k] + s.pivot[k]) * 1000.0).round() as i32);
                out.extend(s.indices.as_chunks::<3>().0.iter().map(|t| [at(t[0]), at(t[1]), at(t[2])]));
            }
            out.sort_unstable();
            out
        };
        for (path, machine, states) in [
            ("british/structures/base_pickup_01", "upgrade", ["off", "on"].as_slice()),
            ("british/structures/base_02", "damage_state", &["green", "yellow", "red", "dead"]),
            ("aef/structures/aef_weapon_rack", "physical_state", &["inactive", "bar", "m9_bazooka"]),
            ("aef/structures/aef_base_building_2", "physical_state", &["inactive", "active"]),
            ("german/structures/base_defense", "health", &["green", "yellow", "red", "death"]),
            ("west_german/structures/base_building_03", "damage_state", &["healthy", "damage_01", "damage_02", "wreck"]),
        ] {
            let stem = format!("data/art/armies/{path}/{}", path.rsplit('/').next().unwrap());
            let model = vfs.read(&format!("{stem}.rgm")).unwrap();
            let animator = RgoAnimator::parse(&vfs.read(&format!("{stem}.rgo")).unwrap()).unwrap();
            let looks: Vec<RgoDefaultStrips> = states
                .iter()
                .map(|s| {
                    let mut a = animator.clone();
                    assert!(a.set(machine, s), "{path} has no {machine} {s}");
                    a.strips().unwrap()
                })
                .collect();
            let (all, masks) = RgmModel::parse_looks(&model, &looks).unwrap();
            assert_eq!(all.submeshes.len(), masks.len());
            let mut seen = Vec::new();
            for (i, look) in looks.iter().enumerate() {
                let alone = RgmModel::parse_placed(&model, look).unwrap();
                let one = sheet(&mut all.submeshes.iter().zip(&masks).filter(|(_, m)| **m >> i & 1 == 1).map(|(s, _)| s));
                assert_eq!(one, sheet(&mut alone.submeshes.iter()), "{path} {}", states[i]);
                assert!(!seen.contains(&one), "{path}: {} looks like another state", states[i]);
                seen.push(one);
            }
        }
    }

    #[test]
    fn retail_structures_say_where_they_go_into_the_ground() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: Company of Heroes 2 is not installed");
            return;
        };
        let vfs = poz2_vfs::Vfs::mount(&dir, "english").expect("mount");
        for (path, whole) in [
            ("aef/structures/aef_sandbagwall/aef_sandbagwall", true),
            ("aef/structures/aef_mg_nest/aef_mg_nest", true),
            ("aef/structures/aef_base_building_1/aef_base_building_1", false),
            ("british/structures/base_hq/base_hq", false),
            ("british/structures/base_01/base_01", false),
            ("british/structures/base_pickup_01/base_pickup_01", false),
            ("soviet/structures/command_post/command_post", false),
            // Its dirt is stored in the older mesh format.
            ("soviet/structures/base_building_4/base_building_4", false),
            ("german/structures/base_building_1/base_building_1", false),
        ] {
            let bytes = vfs.read(&format!("data/art/armies/{path}.rgm")).unwrap_or_else(|e| panic!("{path}: {e}"));
            let model = RgmModel::parse(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
            let (mut seated, mut plain) = (0usize, 0usize);
            // Heights of the points that are all ground and of those that are all object.
            let (mut ground, mut own) = (Vec::new(), Vec::new());
            let (mut high, mut high_own) = (0usize, 0usize);
            for sub in &model.submeshes {
                let blends = model.materials[&sub.material_name.to_ascii_lowercase()].blends_into_ground();
                assert_eq!(!sub.own_share.is_empty(), blends, "{path}: {}", sub.name);
                if !blends {
                    plain += sub.indices.len() / 3;
                    continue;
                }
                assert_eq!(sub.own_share.len(), sub.positions.len(), "{path}: {}", sub.name);
                seated += sub.indices.len() / 3;
                for (p, &share) in sub.positions.iter().zip(&sub.own_share) {
                    match share {
                        0 => ground.push(p[1]),
                        255 => own.push(p[1]),
                        _ => {}
                    }
                    if p[1] > 0.7 {
                        high += 1;
                        high_own += usize::from(share == 255);
                    }
                }
            }
            let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len().max(1) as f32;
            println!(
                "{path}: {seated} seated triangles, {plain} others; {} points of ground at {:.2} m, {} of its own at {:.2} m",
                ground.len(), mean(&ground), own.len(), mean(&own),
            );
            assert!(seated > 200 && (plain == 0) == whole, "{path}");
            let low = ground.iter().filter(|y| **y < 0.6).count();
            assert!(ground.len() > 25 && low * 10 >= ground.len() * 9, "{path}: the ground is at its foot");
            assert!(high_own * 20 >= high * 19, "{path}: {high_own} of {high} high points are the object's own");
        }
    }

    #[test]
    fn classifies_tank_turret_and_barrel_strips() {
        assert_eq!(classify_strip_part("T34_76_Turret"), MeshPartKind::Turret);
        assert_eq!(classify_strip_part("T34_76_Mantlet"), MeshPartKind::Turret);
        assert_eq!(
            classify_strip_part("T34_76_Main_Barrel"),
            MeshPartKind::Barrel
        );
        assert_eq!(classify_strip_part("T34_76_Main_Gun"), MeshPartKind::Barrel);
        // Bow hull MG stays on the hull!
        assert_eq!(classify_strip_part("T34_76_MG_Barrel"), MeshPartKind::Body);
        assert_eq!(classify_strip_part("T34_76_Hull"), MeshPartKind::Body);
    }

    #[test]
    fn recenters_turret_and_barrel_around_turret_ring_pivot() {
        let mut subs = vec![
            RgmSubmesh {
                name: "hull".into(),
                group_name: String::new(),
                material_name: "T34_76_Healthy".into(),
                part_kind: MeshPartKind::Body,
                pivot: [0.0; 3],
                positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                normals: vec![[0.0, 1.0, 0.0]; 3],
                uvs: vec![[0.0, 0.0]; 3],
                uvs1: Vec::new(),
                own_share: Vec::new(),
                indices: vec![0, 1, 2],
                joint_indices: Vec::new(),
                joint_weights: Vec::new(),
                bone_palette: Vec::new(),
            },
            RgmSubmesh {
                name: "turret".into(),
                group_name: String::new(),
                material_name: "T34_76_Healthy".into(),
                part_kind: MeshPartKind::Turret,
                pivot: [0.0; 3],
                positions: vec![[-1.0, 2.0, 1.0], [1.0, 2.0, 3.0], [0.0, 2.5, 2.0]],
                normals: vec![[0.0, 1.0, 0.0]; 3],
                uvs: vec![[0.0, 0.0]; 3],
                uvs1: Vec::new(),
                own_share: Vec::new(),
                indices: vec![0, 1, 2],
                joint_indices: Vec::new(),
                joint_weights: Vec::new(),
                bone_palette: Vec::new(),
            },
            RgmSubmesh {
                name: "barrel".into(),
                group_name: String::new(),
                material_name: "T34_76_Healthy".into(),
                part_kind: MeshPartKind::Barrel,
                pivot: [0.0; 3],
                positions: vec![[0.0, 2.1, 4.0], [0.1, 2.1, 4.0], [0.0, 2.2, 5.0]],
                normals: vec![[0.0, 1.0, 0.0]; 3],
                uvs: vec![[0.0, 0.0]; 3],
                uvs1: Vec::new(),
                own_share: Vec::new(),
                indices: vec![0, 1, 2],
                joint_indices: Vec::new(),
                joint_weights: Vec::new(),
                bone_palette: Vec::new(),
            },
        ];
        recenter_turret_and_barrel_parts(&mut subs);
        assert_eq!(subs[0].pivot, [0.0, 0.0, 0.0]);
        assert_eq!(subs[1].pivot, [0.0, 0.0, 2.0]);
        assert_eq!(subs[2].pivot, [0.0, 0.0, 2.0]);
        assert!((subs[1].positions[0][2] - (-1.0)).abs() < 1e-5);
        assert!((subs[2].positions[0][2] - 2.0).abs() < 1e-5);
    }

    #[test]
    fn mat3_cols_to_quat_round_trips_orthonormal_rotations() {
        // Test identity, +90° Z, and the CoH2 pelvis rest-pose flip
        let cases = [
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([-1.0, 0.0, 0.0], [0.0, -0.0028, 1.0], [0.0, 1.0, 0.0028]),
        ];
        for (c0, c1, c2) in cases {
            let [x, y, z, w] = mat3_cols_to_quat(c0, c1, c2);
            // Reconstruct column 0, 1, 2 from unit quaternion
            let r0 = [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y + w * z),
                2.0 * (x * z - w * y),
            ];
            let r1 = [
                2.0 * (x * y - w * z),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z + w * x),
            ];
            let r2 = [
                2.0 * (x * z + w * y),
                2.0 * (y * z - w * x),
                1.0 - 2.0 * (x * x + y * y),
            ];
            for i in 0..3 {
                assert!(
                    (r0[i] - c0[i]).abs() < 1e-3,
                    "c0[{i}]: {} vs {}",
                    r0[i],
                    c0[i]
                );
                assert!(
                    (r1[i] - c1[i]).abs() < 1e-3,
                    "c1[{i}]: {} vs {}",
                    r1[i],
                    c1[i]
                );
                assert!(
                    (r2[i] - c2[i]).abs() < 1e-3,
                    "c2[{i}]: {} vs {}",
                    r2[i],
                    c2[i]
                );
            }
        }
    }

    fn push_u32(buf: &mut Vec<u8>, v: u32) {
        buf.extend_from_slice(&v.to_le_bytes());
    }

    fn push_u16(buf: &mut Vec<u8>, v: u16) {
        buf.extend_from_slice(&v.to_le_bytes());
    }

    fn push_f32(buf: &mut Vec<u8>, v: f32) {
        buf.extend_from_slice(&v.to_le_bytes());
    }

    /// One triangle: float3 position, D3DCOLOR normal, D3DCOLOR UV, material name, no bones.
    fn synthetic_v5_triangle(mesh_material: &str) -> Vec<u8> {
        let mut buf = Vec::new();
        push_u32(&mut buf, 3); // attr count
        for (usage, fmt) in [(0u32, 4u32), (3, 2), (8, 2)] {
            push_u32(&mut buf, usage);
            push_u32(&mut buf, 3); // slot
            push_u32(&mut buf, fmt);
        }
        push_u32(&mut buf, 3); // vert count
        push_u32(&mut buf, 20); // stride = 12 + 4 + 4
        let positions = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        // BGRA normal with R=255, G=127, B=127 → roughly +X.
        let nrm = [127u8, 127, 255, 0];
        // BGRA UV with G=64, R=128 → u=128/255, v=64/255.
        let uv = [0u8, 64, 128, 255];
        for p in positions {
            push_f32(&mut buf, p[0]);
            push_f32(&mut buf, p[1]);
            push_f32(&mut buf, p[2]);
            buf.extend_from_slice(&nrm);
            buf.extend_from_slice(&uv);
        }
        push_u32(&mut buf, 0);
        push_u32(&mut buf, 3);
        push_u32(&mut buf, 3);
        push_u32(&mut buf, 3);
        for idx in [0u16, 1, 2] {
            push_u16(&mut buf, idx);
        }
        push_u32(&mut buf, mesh_material.len() as u32);
        buf.extend_from_slice(mesh_material.as_bytes());
        push_u32(&mut buf, 0); // bone count
        buf.extend_from_slice(&[0u8; 8]);
        buf
    }

    #[test]
    fn decodes_data_v5_triangle_and_skips_wreck_prefixes() {
        let subs = parse_mrgm_data_v5(&synthetic_v5_triangle("sherman_wreck"), "CRS_Orphan_02");
        assert_eq!(subs.len(), 1);
        let sub = &subs[0];
        assert_eq!(sub.part_kind, MeshPartKind::Body);
        assert_eq!(sub.material_name, "sherman_wreck");
        assert_eq!(sub.indices, vec![0, 1, 2]);
        assert_eq!(sub.positions[1], [1.0, 0.0, 0.0]);
        let n = sub.normals[0];
        assert!(n[0] > 0.9, "packed normal should face +X, got {n:?}");
        assert!((sub.uvs[0][0] - 128.0 / 255.0).abs() < 1e-5);
        assert!((sub.uvs[0][1] - 64.0 / 255.0).abs() < 1e-5);

        let barrel =
            parse_mrgm_data_v5(&synthetic_v5_triangle("sherman_page"), "GEO_maingun_barrel");
        assert_eq!(barrel.len(), 1);
        assert_eq!(barrel[0].part_kind, MeshPartKind::Barrel);
        let turret = parse_mrgm_data_v5(&synthetic_v5_triangle("sherman_page"), "GEO_turret_horiz");
        assert_eq!(turret[0].part_kind, MeshPartKind::Turret);

        assert!(parse_mrgm_data_v5(&synthetic_v5_triangle("x"), "Wrecked_Hull").is_empty());
        assert!(parse_mrgm_data_v5(&synthetic_v5_triangle("x"), "WRK_maingun_barrel").is_empty());
        assert!(parse_mrgm_data_v5(&synthetic_v5_triangle("x"), "critical_tread_LM").is_empty());
        assert!(parse_mrgm_data_v5(&synthetic_v5_triangle("x"), "Crushed_Mesh_01").is_empty());
    }

    fn world_bounds(model: &RgmModel) -> Option<([f32; 3], [f32; 3], usize)> {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let mut tris = 0usize;
        let mut any = false;
        for sub in &model.submeshes {
            tris += sub.indices.len() / 3;
            for &idx in &sub.indices {
                let p = *sub.positions.get(idx as usize)?;
                let w = [
                    p[0] + sub.pivot[0],
                    p[1] + sub.pivot[1],
                    p[2] + sub.pivot[2],
                ];
                for i in 0..3 {
                    min[i] = min[i].min(w[i]);
                    max[i] = max[i].max(w[i]);
                }
                any = true;
            }
        }
        any.then_some((min, max, tris))
    }

    fn assert_tank_mesh(model: &RgmModel, expect_tris: usize, expect_size: [f32; 3]) {
        let (min, max, tris) = world_bounds(model).expect("indexed positions");
        assert_eq!(tris, expect_tris, "triangle count");
        let size = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
        for i in 0..3 {
            assert!(
                (size[i] - expect_size[i]).abs() < 0.05,
                "axis {i}: {:.3} vs {:.3} (min {:?} max {:?})",
                size[i],
                expect_size[i],
                min,
                max
            );
        }
        let longest = size[0].max(size[1]).max(size[2]);
        assert!((7.0..11.0).contains(&longest), "longest axis {longest}");
        assert!(
            model
                .submeshes
                .iter()
                .any(|s| s.part_kind == MeshPartKind::Turret && !s.indices.is_empty()),
            "missing turret"
        );
        assert!(
            model
                .submeshes
                .iter()
                .any(|s| s.part_kind == MeshPartKind::Barrel && !s.indices.is_empty()),
            "missing barrel"
        );
        let mut uv_used = false;
        for sub in &model.submeshes {
            let lname = sub.name.to_ascii_lowercase();
            assert!(
                !is_v5_skipped_part(&lname),
                "skipped part leaked: {}",
                sub.name
            );
            assert_eq!(sub.uvs.len(), sub.positions.len());
            assert_eq!(sub.normals.len(), sub.positions.len());
            for uv in &sub.uvs {
                assert!(uv[0].is_finite() && uv[1].is_finite());
                assert!(uv[0].abs() < 32.0 && uv[1].abs() < 32.0);
                if uv[0].abs() > 1e-4 || uv[1].abs() > 1e-4 {
                    uv_used = true;
                }
            }
            for n in &sub.normals {
                let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                assert!((len - 1.0).abs() < 0.05, "{} normal len {len}", sub.name);
            }
        }
        assert!(uv_used, "UVs were all zero");
        let tread = model
            .submeshes
            .iter()
            .find(|s| {
                s.name.eq_ignore_ascii_case("geo_tread_left")
                    || s.name.eq_ignore_ascii_case("GEO_tread_left")
            })
            .expect("left tread");
        assert!(!tread.bone_palette.is_empty(), "tread bone palette");
        assert_eq!(tread.joint_weights.len(), tread.positions.len());
        let w = tread.joint_weights[0];
        let sum = w[0] + w[1] + w[2] + w[3];
        assert!((sum - 1.0).abs() < 1e-3, "weight sum {sum}");
    }

    #[test]
    fn decodes_retail_data_v5_sherman_tiger_and_churchill() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping DATA v5 install test: CoH2 install not found");
            return;
        };
        let Ok(vfs) = poz2_vfs::Vfs::mount(&dir, "english") else {
            eprintln!("skipping DATA v5 install test: VFS mount failed");
            return;
        };
        // Sizes are indexed-vertex AABBs with turret/barrel pivots added back.
        // Length (Z, including the gun) is the ~7–10 m axis.
        let cases = [
            (
                "data/art/armies/aef/vehicles/sherman_m4a3/sherman_m4a3.rgm",
                18102usize,
                [3.737f32, 4.043, 8.696],
                "crs_orphan",
            ),
            (
                "data/art/armies/german/vehicles/tiger/tiger.rgm",
                6300,
                [4.768, 3.703, 10.176],
                "geo_hull",
            ),
            (
                "data/art/armies/british/vehicles/churchill/churchill.rgm",
                19730,
                [4.143, 2.989, 9.381],
                "geo_chassis_shaker",
            ),
        ];
        for (path, tris, size, marker) in cases {
            let bytes = vfs
                .read(path)
                .unwrap_or_else(|err| panic!("read {path}: {err}"));
            let model = RgmModel::parse(&bytes).unwrap_or_else(|err| panic!("parse {path}: {err}"));
            assert_tank_mesh(&model, tris, size);
            assert!(
                model
                    .submeshes
                    .iter()
                    .any(|s| s.name.to_ascii_lowercase().contains(marker)),
                "{path} missing {marker}"
            );
        }
    }

    #[test]
    fn lod_levels_follow_every_retail_naming_scheme() {
        for (name, lvl) in [
            ("conscript", 0u8),
            ("conscript_LOD1", 1),
            ("Hat_LOD2", 2),
            ("LOD1_body", 1),
            ("LOD2_accessory_05", 2),
            ("lod0_officer", 0),
            ("PE_Fallshirmjager_Body_LOD", 1),
            ("PE_Fallshirmjager_Body_LOD01", 1),
            ("GibletsLOD01", 1),
            ("LOD_02", 2),
            ("LOD1", 1),
            ("Scatter12_LOD009_25", 0),
            ("Scatter12_LOD010", 0),
            ("Scatter02_LOD0_2_25", 0),
            ("Scatter27_LOD1", 1),
            ("Exploding_Cow_01_LOD1", 1),
            ("Exploding_Cow_01", 0),
            ("kholodnaya_ferma", 0),
            ("lodidodi", 0),
            ("LOD_healthy_wheel_l", 0),
            ("lod_leaves_02", 0),
            ("healthy_lod_hay", 0),
            ("GEO_base_head_07", 0),
        ] {
            assert_eq!(strip_lod_level(name), lvl, "{name}");
        }
    }

    fn mount_retail() -> Option<poz2_vfs::Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        poz2_vfs::Vfs::mount(&dir, "english").ok()
    }

    fn tris(model: &RgmModel) -> usize {
        model.submeshes.iter().map(|s| s.indices.len() / 3).sum()
    }

    /// BUG-123 (M58): every retail vehicle prop model parses to geometry with the plain
    /// parser, the wreck models included, and the wrecks draw no `damage`/`debris`/`crush`
    /// strip. Intact vehicles keep their wrecked state filtered out.
    #[test]
    fn m58_every_retail_vehicle_prop_model_parses_to_geometry() {
        let Some(vfs) = mount_retail() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let mut wrecks = 0;
        let mut empty = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for prop in poz2_map::RETAIL_VEHICLE_PROPS {
            if !seen.insert(prop.rgm) {
                continue;
            }
            let Ok(bytes) = vfs.read(prop.rgm) else {
                empty.push(format!("{}: missing {}", prop.stem, prop.rgm));
                continue;
            };
            let model = RgmModel::parse(&bytes).unwrap_or_else(|e| panic!("{}: {e}", prop.rgm));
            if tris(&model) == 0 {
                empty.push(format!("{}: no triangles in {}", prop.stem, prop.rgm));
                continue;
            }
            if prop.group == poz2_map::VehiclePropGroup::Wreck {
                wrecks += 1;
            }
            for sub in &model.submeshes {
                assert_eq!(sub.normals.len(), sub.positions.len(), "{}", prop.rgm);
                assert_eq!(sub.uvs.len(), sub.positions.len(), "{}", prop.rgm);
                assert!(
                    sub.positions.iter().flatten().all(|c| c.is_finite() && c.abs() < 200.0),
                    "{}: vertex out of range in {}",
                    prop.rgm,
                    sub.name
                );
                let n = sub.name.to_ascii_lowercase();
                assert!(
                    !["damage", "crush", "critical", "dmg01", "dmg02"].iter().any(|w| n.contains(w)),
                    "{}: damage-state mesh {} leaked",
                    prop.rgm,
                    sub.name
                );
            }
        }
        assert!(empty.is_empty(), "vehicle props with no geometry:\n{}", empty.join("\n"));
        assert!(wrecks >= 40, "only {wrecks} wreck models parsed");

        // The filter still hides the wrecked state of an intact vehicle.
        for path in [
            "data/art/armies/soviet/vehicles/t34_76/t34_76.rgm",
            "data/art/armies/german/vehicles/panzer_iv/panzer_iv.rgm",
            "data/art/armies/aef/vehicles/m4a3_sherman/m4a3_sherman.rgm",
        ] {
            let Ok(bytes) = vfs.read(path) else { continue };
            let model = RgmModel::parse(&bytes).expect(path);
            assert!(tris(&model) > 2000, "{path}");
            for sub in &model.submeshes {
                assert!(
                    !StateFilter::INTACT_MODEL.skips_v5_part(&sub.name)
                        && !StateFilter::INTACT_MODEL.skips(&sub.material_name)
                        || sub.material_name.to_ascii_lowercase().contains("wreck")
                            && sub.name.to_ascii_lowercase().starts_with("crs_"),
                    "{path}: wrecked state {} / {} leaked",
                    sub.name,
                    sub.material_name
                );
            }
        }
    }

    /// Diagnostic for the M58 render audit: every retail `.rgm` that parsed to nothing
    /// before the wreck/remains relaxation and parses to geometry now.
    #[test]
    #[ignore = "diagnostic: lists the models BUG-123's parser fix makes drawable"]
    fn report_m58_models_the_state_relaxation_makes_drawable() {
        let Some(vfs) = mount_retail() else { return };
        let mut paths: Vec<String> = vfs
            .iter()
            .map(|e| e.vfs_path.clone())
            .filter(|p| p.ends_with(".rgm"))
            .collect();
        paths.sort();
        let (mut total, mut empty_still) = (0, 0);
        for path in paths {
            let Ok(bytes) = vfs.read(&path) else { continue };
            let Ok(model) = RgmModel::parse(&bytes) else { continue };
            total += 1;
            if tris(&model) == 0 {
                empty_still += 1;
                continue;
            }
            let Ok(chunky) = ChunkyFile::parse(&bytes) else { continue };
            let Some(modl) = chunky.chunks.iter().find(|c| c.id_str() == "MODL") else { continue };
            let mut strict = Vec::new();
            for child in &modl.children {
                if child.kind == ChunkKind::Fold && child.id_str() == "MESH" {
                    collect_meshes(child, &child.name, StateFilter::INTACT_MODEL, &|_| true, &|_| None, &mut strict);
                }
            }
            if strict.is_empty() {
                println!("NOW-DRAWN {path} tris={}", tris(&model));
            }
        }
        println!("models {total}, still empty {empty_still}");
    }

    #[test]
    fn m58_wreck_models_keep_wreck_named_strips_and_drop_damage_strips() {
        assert!(StateFilter::INTACT_MODEL.skips("SHD_Wreck_Panzer"));
        assert!(!StateFilter::WRECK_MODEL.skips("SHD_Wreck_Panzer"));
        assert!(!StateFilter::WRECK_MODEL.skips_v5_part("WRK_maingun_barrel"));
        for name in ["damage_hull_01", "debris_03", "CRUSH_Turret", "Critical_Treads", "dmg01_roof"] {
            assert!(StateFilter::WRECK_MODEL.skips(name), "{name}");
            assert!(StateFilter::INTACT_MODEL.skips(name), "{name}");
        }
        assert!(!StateFilter::REMAINS_MODEL.skips("debris_01_dmg_01"));
        assert!(!StateFilter::REMAINS_MODEL.skips("rubble_pile"));
        for name in ["damage_hull_01", "CRUSH_Turret", "Critical_Treads", "dmg01_roof"] {
            assert!(StateFilter::REMAINS_MODEL.skips(name), "{name}");
        }
        // A v5 part of a wreck model parses instead of being dropped by name.
        let data = synthetic_v5_triangle("panzer_iv_wreck");
        assert!(parse_mrgm_data_v5(&data, "WRK_hull").is_empty());
        assert_eq!(parse_mrgm_data_v5_in(&data, "WRK_hull", StateFilter::WRECK_MODEL).len(), 1);
    }

    /// Retail soldiers pack LOD0/LOD1/LOD2 in one buffer. Only LOD0 may draw.
    #[test]
    fn retail_soldiers_keep_only_lod0() {
        let Some(vfs) = mount_retail() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        // (path, LOD0 triangles from the strip table: e.g. conscript 1374 + Hat 384 +
        //  accessory_01..06 = 86+98+194+120+340+98)
        for (path, lod0_tris, all_lods_tris) in [
            (
                "data/art/armies/soviet/soldiers/conscript/conscript.rgm",
                2694usize,
                5398usize,
            ),
            (
                "data/art/armies/german/soldiers/grenadier/grenadier.rgm",
                3147,
                6909,
            ),
            (
                "data/art/armies/soviet/soldiers/penal_battalion/penal_battalion.rgm",
                2423,
                0,
            ),
        ] {
            let bytes = vfs.read(path).expect(path);
            let model = RgmModel::parse(&bytes).expect(path);
            assert_eq!(tris(&model), lod0_tris, "{path} LOD0 triangle count");
            if all_lods_tris > 0 {
                let every = RgmModel::parse_with_strip_filter(&bytes, |_| true).expect(path);
                assert_eq!(
                    tris(&every),
                    lod0_tris,
                    "{path}: filter must not re-admit LODs"
                );
                assert!(lod0_tris * 2 <= all_lods_tris);
            }
        }
        // Vehicles have no LOD strips and keep every triangle.
        let t34 = RgmModel::parse(
            &vfs.read("data/art/armies/soviet/vehicles/t34_76/t34_76.rgm")
                .unwrap(),
        )
        .unwrap();
        assert!(tris(&t34) > 5000, "t34 tris {}", tris(&t34));
    }

    #[test]
    fn retail_materials_expose_every_slot_and_shader() {
        let Some(vfs) = mount_retail() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let m = RgmModel::parse(
            &vfs.read("data/art/armies/soviet/soldiers/conscript/conscript.rgm")
                .unwrap(),
        )
        .unwrap();
        let c = &m.materials["conscript"];
        assert_eq!(c.shader, "coh2_soldier");
        assert!(c.diffuse_tex.as_deref().unwrap().ends_with("conscript_dif"));
        assert!(c.normal_tex.as_deref().unwrap().ends_with("conscript_nrm"));
        assert!(
            c.specular_tex
                .as_deref()
                .unwrap()
                .ends_with("conscript_spc")
        );
        assert!(c.gloss_tex.as_deref().unwrap().ends_with("conscript_gls"));
        assert!(c.alpha_tex.as_deref().unwrap().ends_with("conscript_alp"));
        assert_eq!(
            c.sibling_tex("ocl").as_deref(),
            Some("art\\armies\\soviet\\soldiers\\conscript\\conscript_ocl")
        );

        let t = RgmModel::parse(
            &vfs.read("data/art/armies/soviet/vehicles/t34_76/t34_76.rgm")
                .unwrap(),
        )
        .unwrap();
        let hull = &t.materials["t34_76_healthy"];
        assert_eq!(hull.shader, "coh2_vehicle");
        assert!(
            hull.team_tex
                .as_deref()
                .unwrap()
                .ends_with("badges\\default_dif")
        );
        assert_eq!(hull.texture_refs().count(), 6);
    }

    /// BUG-300: the church's `DATA:MRKS` reads to the last byte, and its firing slots look
    /// out of the wall they stand at.
    #[test]
    fn bug300_church_combat_slots_carry_outward_normals() {
        let Some(vfs) = mount_retail() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let model = RgmModel::parse(
            &vfs.read(
                "data/art/environment/buildings/eastern_rural/buildings/\
                 plaster_wooden_5x6x2_church_01/plaster_wooden_5x6x2_church_01.rgm",
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(model.markers.len(), 172);
        let slots: Vec<&RgmMarker> = model.markers.iter().filter(|m| m.is_firing_slot()).collect();
        assert_eq!(slots.len(), 12);
        for m in &slots {
            let n = m.basis[1];
            assert!(n[1].abs() < 0.01 && (n[0].hypot(n[2]) - 1.0).abs() < 0.01, "{m:?}");
            assert!(n[0] * m.pos[0] + n[2] * m.pos[2] > 0.0, "looks out: {m:?}");
        }
        // The clerestory stands well inside the aisle walls below it.
        let upper: Vec<_> = slots.iter().filter(|m| m.pos[1] > 4.0).collect();
        assert!(!upper.is_empty());
        assert!(upper.iter().all(|m| m.pos[0].abs() < 3.0), "{upper:?}");
    }

    /// The shared soldier head library: one strip per head variant, three hand variants.
    #[test]
    fn basehead_strip_filter_picks_one_head_and_one_hand_set() {
        let Some(vfs) = mount_retail() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let bytes = vfs
            .read("data/art/armies/common/base/basehead/basehead.rgm")
            .unwrap();
        let all = RgmModel::parse(&bytes).unwrap();
        assert!(all.materials.contains_key("base_head_04"));
        let one = RgmModel::parse_with_strip_filter(&bytes, |n| {
            let l = n.to_ascii_lowercase();
            l == "geo_base_head_04" || l == "geo_base_hands"
        })
        .unwrap();
        let mats: Vec<&str> = one
            .submeshes
            .iter()
            .map(|s| s.material_name.as_str())
            .collect();
        assert_eq!(mats.len(), 2, "{mats:?}");
        assert!(mats.contains(&"base_head_04"));
        assert!(mats.contains(&"soviet_engineer_hand"));
        let hands = one
            .submeshes
            .iter()
            .find(|s| s.material_name == "soviet_engineer_hand")
            .unwrap();
        assert_eq!(
            hands.indices.len() / 3,
            794,
            "one hand variant, not three stacked"
        );
        let head = one
            .submeshes
            .iter()
            .find(|s| s.material_name == "base_head_04")
            .unwrap();
        assert!(head.bone_palette.iter().any(|b| b.name == "metarig_head"));
        assert_eq!(head.joint_weights.len(), head.positions.len());
    }
}
