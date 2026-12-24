//! Retail `.rgo` mesh-set selectors (Milestone 37).
//!
//! Next to every vehicle `.rgm` retail ships a chunky `.rgo` whose `FOLD:MSBP` lists
//! which strips the animator draws in which state. Each `DATA:MSD ` (v2) names a mesh
//! set and its strips; the `DATA:CNBP` (v3) that follows holds the conditions that show
//! it:
//!
//! ```text
//! MSD : u32 len + set name, u32 n, n × (u32 len + strip name)
//! CNBP: u32 n, n × (u32 kind, u8 negate, u32 len + machine, [kind 2: u32 len + state])
//! ```
//!
//! `panzer_iv_sdkfz_ausf_i.rgo`, for example, shows `healthy_armor`
//! (`geo_armoured_up`, `geo_armoured_down_left`, `geo_armoured_down_right`, the Schürzen)
//! only when `upgrade_armor == on && damage_state == healthy`, which veterancy rank 2 sets.

use std::collections::{BTreeMap, BTreeSet};

use poz2_chunky::{Chunk, ChunkKind, ChunkyFile};

use crate::Result;

/// One condition of a mesh set: `machine == state`, or its negation. A condition of
/// another kind (retail `kind` 1: a random or event flag) has no `state`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgoCondition {
    /// Animator state machine, lowercase (`upgrade_armor`, `damage_state`).
    pub machine: String,
    /// State the machine must (or, negated, must not) be in, lowercase (`on`, `healthy`).
    pub state: Option<String>,
    pub negate: bool,
}

/// One retail mesh set: the strips it draws and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgoMeshSet {
    pub name: String,
    /// Strip names, lowercase.
    pub strips: Vec<String>,
    pub conditions: Vec<RgoCondition>,
}

fn read_u32(d: &[u8], o: &mut usize) -> Option<u32> {
    let v = u32::from_le_bytes(d.get(*o..*o + 4)?.try_into().ok()?);
    *o += 4;
    Some(v)
}

fn read_f32(d: &[u8], o: &mut usize) -> Option<f32> {
    read_u32(d, o).map(f32::from_bits)
}

fn read_str(d: &[u8], o: &mut usize) -> Option<String> {
    let n = read_u32(d, o)? as usize;
    if n > 4096 {
        return None;
    }
    let s = String::from_utf8_lossy(d.get(*o..*o + n)?).to_ascii_lowercase();
    *o += n;
    Some(s)
}

fn parse_msd(d: &[u8]) -> Option<(String, Vec<String>)> {
    let mut o = 0;
    let name = read_str(d, &mut o)?;
    let n = read_u32(d, &mut o)?;
    if n > 4096 {
        return None;
    }
    let strips = (0..n).map(|_| read_str(d, &mut o)).collect::<Option<Vec<_>>>()?;
    Some((name, strips))
}

fn parse_cnbp(d: &[u8]) -> Vec<RgoCondition> {
    let mut o = 0;
    let Some(n) = read_u32(d, &mut o) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for _ in 0..n.min(256) {
        let Some(kind) = read_u32(d, &mut o) else { break };
        let Some(&negate) = d.get(o) else { break };
        o += 1;
        let Some(machine) = read_str(d, &mut o) else { break };
        let state = if kind == 2 {
            match read_str(d, &mut o) {
                Some(s) => Some(s),
                None => break,
            }
        } else {
            None
        };
        out.push(RgoCondition {
            machine,
            state,
            negate: negate == 1,
        });
        if kind != 2 {
            // Other kinds carry a payload this decoder does not know: stop here rather
            // than misread the rest.
            break;
        }
    }
    out
}

fn walk(chunk: &Chunk<'_>, pending: &mut Option<(String, Vec<String>)>, out: &mut Vec<RgoMeshSet>) {
    match chunk.id_str() {
        "MSD " => *pending = parse_msd(chunk.data),
        "CNBP" => {
            if let Some((name, strips)) = pending.take() {
                out.push(RgoMeshSet {
                    name,
                    strips,
                    conditions: parse_cnbp(chunk.data),
                });
            }
        }
        _ => {}
    }
    for child in &chunk.children {
        walk(child, pending, out);
    }
}

/// Every mesh set a retail `.rgo` declares, in file order.
pub fn parse_rgo_mesh_sets(bytes: &[u8]) -> Result<Vec<RgoMeshSet>> {
    let file = ChunkyFile::parse(bytes)?;
    let mut out = Vec::new();
    let mut pending = None;
    for chunk in &file.chunks {
        walk(chunk, &mut pending, &mut out);
    }
    Ok(out)
}

/// M75 (BUG-417): the state machine a modular house picks its storefront, signs and shop
/// windows by (`plaster01_2x2_02`: `fleuriste`, `notaire`, `cafe`, `bazar`).
pub const BUILDING_VARIATION: &str = "building_variation";

/// The state variables a `.rgo` declares (`DATA:DTBP` v3), at the values a freshly placed
/// object starts with until told otherwise.
///
/// ```text
/// u32 n, n × event name
/// u32 n, n × (state machine, u32 k, k × state, default state)
/// u32 n, n × (variable, f32 default, f32 min, f32 max), n × u8
/// ```
#[derive(Debug, Default, Clone)]
struct AnimatorState {
    machines: BTreeMap<String, String>,
    /// Every state each machine declares, in file order.
    states: BTreeMap<String, Vec<String>>,
    numbers: BTreeMap<String, f32>,
    /// What has happened to the object; nothing, on a freshly placed one.
    events: BTreeSet<String>,
}

impl AnimatorState {
    fn parse(d: &[u8]) -> Self {
        let mut out = Self::default();
        let mut o = 0;
        let mut read = || -> Option<()> {
            for _ in 0..read_u32(d, &mut o)?.min(4096) {
                read_str(d, &mut o)?;
            }
            for _ in 0..read_u32(d, &mut o)?.min(4096) {
                let machine = read_str(d, &mut o)?;
                let mut states = Vec::new();
                for _ in 0..read_u32(d, &mut o)?.min(4096) {
                    states.push(read_str(d, &mut o)?);
                }
                out.states.insert(machine.clone(), states);
                out.machines.insert(machine, read_str(d, &mut o)?);
            }
            for _ in 0..read_u32(d, &mut o)?.min(4096) {
                let name = read_str(d, &mut o)?;
                let [default, _min, max] = [read_f32(d, &mut o)?, read_f32(d, &mut o)?, read_f32(d, &mut o)?];
                // A barricade starts at no build progress; one that is on the map is built.
                let value = if matches!(name.as_str(), "progress" | "build") { max } else { default };
                out.numbers.insert(name, value);
            }
            Some(())
        };
        let _ = read();
        out
    }

    /// Whether `conditions` hold: every one outside the group of alternatives, and one of the
    /// group if there is one. A wall's healthy left half shows for `damage == full_health` or
    /// `damage == right`.
    fn meets(&self, Conditions(all): &Conditions) -> bool {
        let mut any = all.iter().filter(|c| c.any).peekable();
        all.iter().all(|c| c.any || self.holds(c)) && (any.peek().is_none() || any.any(|c| self.holds(c)))
    }

    /// A condition on a variable the file never declares does not hold, nor does its opposite.
    fn holds(&self, c: &Condition) -> bool {
        let number = self.numbers.get(&c.name).copied();
        let truth = match &c.test {
            Test::Happened => Some(self.events.contains(&c.name)),
            Test::Is(state) => self.machines.get(&c.name).map(|s| s == state),
            Test::Against(value, op) => number.map(|n| match op {
                0 => n == *value,
                1 => n != *value,
                2 => n < *value,
                3 => n > *value,
                4 => n <= *value,
                _ => n >= *value,
            }),
            Test::Within(low, high) => number.map(|n| (*low..=*high).contains(&n)),
        };
        truth.is_some_and(|t| t != c.negate)
    }
}

/// One condition of a mesh set or motion.
#[derive(Debug, Clone, PartialEq)]
struct Condition {
    name: String,
    test: Test,
    negate: bool,
    /// One of a group of alternatives.
    any: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Test {
    Happened,
    Is(String),
    /// A value and one of the operators `== != < > <= >=`.
    Against(f32, u32),
    Within(f32, f32),
}

/// What shows a mesh set or plays a motion (`DATA:CNBP` v3).
///
/// ```text
/// u32 n, n × (u32 kind, u8 negate, name, payload), n × u32 any
/// kind 1: the event has happened, no payload    kind 2: state
/// kind 3: f32 value, u32 operator               kind 4: f32 low, f32 high
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
struct Conditions(Vec<Condition>);

impl Conditions {
    /// The conditions of a payload; none, when it does not read.
    fn read(d: &[u8]) -> Self {
        Self::try_read(d).unwrap_or_default()
    }

    fn try_read(d: &[u8]) -> Option<Self> {
        let mut o = 0;
        let mut out = Vec::new();
        for _ in 0..read_u32(d, &mut o)?.min(4096) {
            let kind = read_u32(d, &mut o)?;
            let negate = *d.get(o)? == 1;
            o += 1;
            let name = read_str(d, &mut o)?;
            let test = match kind {
                1 => Test::Happened,
                2 => Test::Is(read_str(d, &mut o)?),
                3 => Test::Against(read_f32(d, &mut o)?, read_u32(d, &mut o)?),
                4 => Test::Within(read_f32(d, &mut o)?, read_f32(d, &mut o)?),
                _ => return None,
            };
            out.push(Condition { name, test, negate, any: false });
        }
        for c in &mut out {
            c.any = read_u32(d, &mut o)? == 1;
        }
        Some(Self(out))
    }
}

/// Which strips a level-of-detail selector (`DATA:LSD ` v1) draws up close: name → drawn.
///
/// ```text
/// name, u32 levels, levels × f32 distance, mask, u32 n, n × (strip, mask)
/// mask: u32 32, u32 levels, u32 bits (bit 0 is full detail)
/// ```
fn parse_lsd(d: &[u8]) -> Option<Vec<(String, bool)>> {
    let mut o = 0;
    read_str(d, &mut o)?;
    o += 4 * read_u32(d, &mut o)? as usize;
    let mask = |o: &mut usize| {
        *o += 8;
        read_u32(d, o)
    };
    mask(&mut o)?;
    (0..read_u32(d, &mut o)?.min(4096)).map(|_| Some((read_str(d, &mut o)?, mask(&mut o)? & 1 == 1))).collect()
}

/// Which strips (lowercase) retail draws, up close, on a freshly placed object, by the `.rgo`
/// beside its model. Names do not tell: `horsa_left_wing` keeps its skin in `crs_debris_01` to
/// `_15`, `coal_elevator_01` at full health is the strip `damaged_05`, a tree's fallen trunk is
/// `dam_03_trunk_03`, and a shipping container's smashed hulls are `DMG_01` and `DMG_02`.
///
/// A strip in neither list is one the `.rgo` does not mention.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RgoDefaultStrips {
    pub shown: BTreeSet<String>,
    /// Shown in another state only (smashed, crushed, garrisoned, capped), or from afar.
    pub hidden: BTreeSet<String>,
    /// The strips a level-of-detail selector draws up close, whatever their names say
    /// (`driftwood_l_01` draws `lod_01`).
    pub full_detail: BTreeSet<String>,
    /// M75 (BUG-417): hidden strips another [`BUILDING_VARIATION`] would show (another
    /// storefront's windows, door and signs), not a damage state.
    pub other_variation: BTreeSet<String>,
    /// The house's declared variations, its default first; empty for most props.
    pub variations: Vec<String>,
}

impl RgoDefaultStrips {
    /// The name `strips` knows the strip or mesh `name` by: a DATA v5 mesh is `part:material`.
    fn has(strips: &BTreeSet<String>, name: &str) -> bool {
        let l = name.to_ascii_lowercase();
        strips.contains(&l) || l.split_once(':').is_some_and(|(part, _)| strips.contains(part))
    }

    pub fn shows(&self, name: &str) -> bool {
        Self::has(&self.shown, name)
    }

    pub fn hides(&self, name: &str) -> bool {
        Self::has(&self.hidden, name)
    }

    pub fn is_full_detail(&self, name: &str) -> bool {
        Self::has(&self.full_detail, name)
    }

    /// Whether `name` is hidden only because the house stands in another variation.
    pub fn in_other_variation(&self, name: &str) -> bool {
        Self::has(&self.other_variation, name)
    }
}

/// How a retail object looks in a state of the caller's choosing: the strips its `.rgo` draws,
/// and the clips it holds its parts by.
///
/// Many a structure's model lies in another pose than the finished structure stands in: the
/// parts of the British Company Post lie about its yard as a kit, and the guns on a British
/// weapon rack two metres under it. The motion tree (`FOLD:MTRE`) puts them in place: nested
/// `FOLD:NODE`s, each with its conditions and, on a leaf, the clip it plays.
///
/// ```text
/// DATA:INFO: u8 group, 3 × u8, u8 beside (the nodes after it play too), …
/// DATA:MOTN: clip name, u32 how (0 plays once, 1 plays once and holds its end, 2 loops),
///            f32 start, 3 × f32, u32, u32 driven (1 or 4: a number says where in the clip
///            it stands, 2: how fast it runs, 3: how strongly it shows), name of the number,
///            f32 offset, f32 scale, …
/// ```
#[derive(Debug, Clone, Default)]
pub struct RgoAnimator {
    state: AnimatorState,
    /// The strips of each mesh set, in file order.
    sets: Vec<(Vec<String>, Conditions)>,
    /// The strips the level-of-detail selectors list, and whether they draw them up close.
    detail: Vec<(String, bool)>,
    motions: Vec<MotionNode>,
}

#[derive(Debug, Clone, Default)]
struct MotionNode {
    name: String,
    conditions: Conditions,
    /// The nodes that follow it play as well; one without this is the last to play.
    beside: bool,
    clip: Option<Clip>,
    children: Vec<MotionNode>,
}

/// What a leaf of the motion tree plays.
#[derive(Debug, Clone, Default)]
struct Clip {
    name: String,
    how: u32,
    start: f32,
    /// The number that says where in the clip it stands, with an offset and a scale.
    driven: Option<(String, f32, f32)>,
}

impl Clip {
    fn parse(d: &[u8]) -> Option<Self> {
        let mut o = 0;
        let name = read_str(d, &mut o).filter(|n| !n.is_empty())?;
        let how = read_u32(d, &mut o)?;
        let start = read_f32(d, &mut o).unwrap_or_default();
        o += 16;
        let driver = read_u32(d, &mut o).zip(read_str(d, &mut o));
        let by = read_f32(d, &mut o).zip(read_f32(d, &mut o));
        let driven = driver.zip(by).filter(|((kind, name), _)| matches!(kind, 1 | 4) && !name.is_empty());
        Some(Self { name, how, start, driven: driven.map(|((_, name), (offset, scale))| (name, offset, scale)) })
    }
}

/// A clip that holds an object's parts in place while it rests in its state.
#[derive(Debug, Clone, PartialEq)]
pub struct RgoRest {
    /// The nodes of the motion tree that lead to it, lowercase: `building/idle`.
    pub node: String,
    /// The clip's name in the `.rga`, lowercase.
    pub clip: String,
    /// Where in the clip it stands, 0 to 1: one that loops at its start, one that has
    /// played and holds at its end, one that a number drives where that puts it.
    pub at: f32,
}

impl MotionNode {
    fn parse(chunk: &Chunk<'_>) -> Self {
        let mut out = Self { name: chunk.name.to_ascii_lowercase(), ..Self::default() };
        for c in &chunk.children {
            match c.id_str() {
                "CNBP" => out.conditions = Conditions::read(c.data),
                "INFO" => out.beside = c.data.get(4).is_some_and(|&b| b != 0),
                "MOTN" => out.clip = Clip::parse(c.data),
                "NODE" if c.kind == ChunkKind::Fold => out.children.push(Self::parse(c)),
                _ => {}
            }
        }
        out
    }

    /// The clips that hold among `siblings`: those whose conditions are met, up to the first
    /// that lets none play beside it. Those that only play once on the way to a rest are passed
    /// over, or with `once` held at their end.
    fn rest(siblings: &[Self], path: &str, state: &AnimatorState, once: bool, out: &mut Vec<RgoRest>) {
        for node in siblings.iter().filter(|n| state.meets(&n.conditions)) {
            let path = if path.is_empty() { node.name.clone() } else { format!("{path}/{}", node.name) };
            if let Some(clip) = &node.clip {
                let at = match &clip.driven {
                    Some((number, offset, scale)) => {
                        let value = state.numbers.get(number).copied().unwrap_or_default();
                        ((value + offset) * scale).clamp(0.0, 1.0)
                    }
                    None if clip.how == 0 && !once => continue,
                    None if clip.how <= 1 => 1.0,
                    None => clip.start.clamp(0.0, 1.0),
                };
                out.push(RgoRest { node: path, clip: clip.name.clone(), at });
            } else {
                Self::rest(&node.children, &path, state, once, out);
            }
            if !node.beside {
                break;
            }
        }
    }
}

impl RgoAnimator {
    /// The animator of a retail `.rgo`, in the state of a freshly placed, finished object;
    /// `None` when the file does not read.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        fn walk(chunks: &[Chunk<'_>], pending: &mut Option<Vec<String>>, state: &mut Option<AnimatorState>, out: &mut RgoAnimator) {
            for c in chunks {
                match c.id_str() {
                    "DTBP" if state.is_none() => *state = Some(AnimatorState::parse(c.data)),
                    "MSD " => *pending = parse_msd(c.data).map(|(_, strips)| strips),
                    "CNBP" => {
                        if let Some(strips) = pending.take() {
                            out.sets.push((strips, Conditions::read(c.data)));
                        }
                    }
                    "LSD " => out.detail.extend(parse_lsd(c.data).unwrap_or_default()),
                    "MTRE" if c.kind == ChunkKind::Fold => {
                        // The tree hangs from a root (`<rootnode>`) that plays nothing itself.
                        for root in c.children.iter().filter(|n| n.kind == ChunkKind::Fold && n.id_str() == "NODE") {
                            out.motions.extend(MotionNode::parse(root).children);
                        }
                        continue;
                    }
                    _ => {}
                }
                walk(&c.children, pending, state, out);
            }
        }
        let file = ChunkyFile::parse(bytes).ok()?;
        let mut out = Self::default();
        let mut state = None;
        walk(&file.chunks, &mut None, &mut state, &mut out);
        out.state = state.unwrap_or_default();
        Some(out)
    }

    /// The state machines the object declares, each with its states.
    pub fn machines(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.state.states.iter().map(|(machine, states)| (machine.as_str(), states.as_slice()))
    }

    /// Puts `machine` into `state`; `false`, and nothing done, if it declares no such state.
    pub fn set(&mut self, machine: &str, state: &str) -> bool {
        let (machine, state) = (machine.to_ascii_lowercase(), state.to_ascii_lowercase());
        let known = self.state.states.get(&machine).is_some_and(|all| all.contains(&state));
        if known {
            self.state.machines.insert(machine, state);
        }
        known
    }

    /// Sets a number (`health`, `build`); `false`, and nothing done, if none has that name.
    pub fn set_number(&mut self, name: &str, value: f32) -> bool {
        self.state.numbers.get_mut(&name.to_ascii_lowercase()).map(|n| *n = value).is_some()
    }

    /// An event the object has been through, such as its `death`.
    pub fn happened(&mut self, event: &str) {
        self.state.events.insert(event.to_ascii_lowercase());
    }

    /// The clips that hold the object's parts in this state. A part that several move goes
    /// with the first of them; one that none moves stays where the model has it.
    pub fn rests(&self) -> Vec<RgoRest> {
        let mut out = Vec::new();
        MotionNode::rest(&self.motions, "", &self.state, false, &mut out);
        out
    }

    /// The clips that play when the object comes into this state, each with the end it plays
    /// to: those of [`Self::rests`], and those that play once and then let go. One of these
    /// that lets none play beside it stands for what comes after it.
    pub fn plays(&self) -> Vec<RgoRest> {
        let mut out = Vec::new();
        MotionNode::rest(&self.motions, "", &self.state, true, &mut out);
        out
    }

    /// The strips drawn in this state; `None` when the file lists no strips.
    pub fn strips(&self) -> Option<RgoDefaultStrips> {
        let state = &self.state;
        let declared = state.states.get(BUILDING_VARIATION).map(Vec::as_slice).unwrap_or_default();
        // Each other variation the house could stand in, to tell its hidden storefronts
        // from damage states.
        let others: Vec<AnimatorState> = declared
            .iter()
            .filter(|v| state.machines.get(BUILDING_VARIATION) != Some(*v))
            .map(|v| {
                let mut alt = state.clone();
                alt.machines.insert(BUILDING_VARIATION.to_string(), v.clone());
                alt
            })
            .collect();

        let mut out = RgoDefaultStrips::default();
        if let Some(current) = state.machines.get(BUILDING_VARIATION) {
            out.variations.push(current.clone());
            out.variations.extend(declared.iter().filter(|v| *v != current).cloned());
        }
        for (strips, conditions) in &self.sets {
            let strips = strips.iter().cloned();
            if state.meets(conditions) {
                out.shown.extend(strips);
            } else {
                if others.iter().any(|alt| alt.meets(conditions)) {
                    out.other_variation.extend(strips.clone());
                }
                out.hidden.extend(strips);
            }
        }
        let (near, mut far): (BTreeSet<_>, BTreeSet<_>) = (
            self.detail.iter().filter(|(_, near)| *near).map(|(s, _)| s.clone()).collect(),
            self.detail.iter().filter(|(_, near)| !near).map(|(s, _)| s.clone()).collect(),
        );
        out.full_detail = near;
        // A strip that any set shows is shown; one that no selector draws up close is not.
        out.hidden.retain(|s| !out.shown.contains(s));
        far.retain(|s| !out.full_detail.contains(s));
        out.shown.retain(|s| !far.contains(s));
        out.hidden.extend(far);
        out.other_variation.retain(|s| out.hidden.contains(s));
        (!out.shown.is_empty() || !out.hidden.is_empty()).then_some(out)
    }
}

/// [`RgoDefaultStrips`] of a retail `.rgo`; `None` when the file lists no strips.
pub fn parse_rgo_default_strips(bytes: &[u8]) -> Option<RgoDefaultStrips> {
    RgoAnimator::parse(bytes)?.strips()
}

/// [`RgoDefaultStrips`] of a house placed in `variation` of its [`BUILDING_VARIATION`]
/// machine instead of the default the `.rgo` declares. An unknown variation keeps the
/// default. This is the hook for a map placement that names its own storefront.
pub fn parse_rgo_strips_in_variation(bytes: &[u8], variation: Option<&str>) -> Option<RgoDefaultStrips> {
    let mut animator = RgoAnimator::parse(bytes)?;
    if let Some(v) = variation {
        animator.set(BUILDING_VARIATION, v);
    }
    animator.strips()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> Vec<u8> {
        let mut b = (v.len() as u32).to_le_bytes().to_vec();
        b.extend_from_slice(v.as_bytes());
        b
    }

    fn cond(kind: u32, negate: bool, name: &str, tail: &[u8]) -> Vec<u8> {
        let mut d = kind.to_le_bytes().to_vec();
        d.push(u8::from(negate));
        d.extend(s(name));
        d.extend(tail);
        d
    }

    /// A `DATA:CNBP` of `(condition, any)`.
    fn cnbp(conditions: &[(Vec<u8>, u32)]) -> Vec<u8> {
        let mut d = (conditions.len() as u32).to_le_bytes().to_vec();
        conditions.iter().for_each(|(c, _)| d.extend(c));
        conditions.iter().for_each(|(_, any)| d.extend(any.to_le_bytes()));
        d
    }

    #[test]
    fn bug397_conditions_are_read_against_the_declared_defaults() {
        let mut dtbp = 1u32.to_le_bytes().to_vec();
        dtbp.extend(s("death"));
        dtbp.extend(2u32.to_le_bytes());
        for (machine, states, default) in [("damage", ["left", "full_health"], "full_health"), ("crush", ["true", "false"], "false")] {
            dtbp.extend(s(machine));
            dtbp.extend(2u32.to_le_bytes());
            states.iter().for_each(|v| dtbp.extend(s(v)));
            dtbp.extend(s(default));
        }
        dtbp.extend(3u32.to_le_bytes());
        for (name, default, max) in [("health", 1.0f32, 1.0f32), ("criticalstate", 0.0, 200.0), ("progress", 0.0, 1.0)] {
            dtbp.extend(s(name));
            [default, 0.0, max].iter().for_each(|v| dtbp.extend(v.to_le_bytes()));
        }
        dtbp.extend([0u8; 3]);
        let state = AnimatorState::parse(&dtbp);

        let is = |m: &str, v: &str| cond(2, false, m, &s(v));
        let not = |m: &str, v: &str| cond(2, true, m, &s(v));
        let op = |m: &str, v: f32, op: u32| cond(3, false, m, &[v.to_le_bytes(), op.to_le_bytes()].concat());
        let between = |m: &str, a: f32, b: f32| cond(4, false, m, &[a.to_le_bytes(), b.to_le_bytes()].concat());
        for (why, d, shows) in [
            ("no conditions", vec![], true),
            ("above 66%", vec![(op("health", 0.66, 3), 0)], true),
            ("the middle state", vec![(op("health", 0.66, 4), 0), (op("health", 0.33, 3), 0)], false),
            ("dead", vec![(op("health", 0.0, 4), 0)], false),
            ("exactly dead", vec![(op("health", 0.0, 0), 0)], false),
            ("below full", vec![(op("health", 1.0, 2), 0)], false),
            ("a window's closed pane", vec![(between("criticalstate", 0.0, 0.99), 0)], true),
            ("a window's broken pane", vec![(between("criticalstate", 1.0, 3.99), 0)], false),
            ("a finished barricade", vec![(between("progress", 0.99, 1.0), 0)], true),
            ("a half-built barricade", vec![(between("progress", 0.3, 0.6), 0)], false),
            ("a healthy half", vec![(is("damage", "full_health"), 1), (is("damage", "left"), 1)], true),
            ("a smashed half", vec![(is("damage", "right"), 1), (is("damage", "left"), 1)], false),
            ("branches", vec![(is("damage", "full_health"), 1), (is("damage", "left"), 1), (is("crush", "false"), 0)], true),
            ("crushed branches", vec![(is("damage", "full_health"), 1), (is("crush", "true"), 0)], false),
            ("not smashed", vec![(not("damage", "left"), 0)], true),
            ("not whole", vec![(not("damage", "full_health"), 0)], false),
            ("a machine nobody declares", vec![(is("repair", "repair"), 0)], false),
        ] {
            assert_eq!(state.meets(&Conditions::read(&cnbp(&d))), shows, "{why}");
        }
    }

    #[test]
    fn m85_a_state_rests_on_some_clips_and_passes_through_others() {
        let node = |name: &str, beside: bool, work: Option<&str>, clip: Option<Clip>, children: Vec<MotionNode>| MotionNode {
            name: name.to_string(),
            conditions: Conditions::read(&cnbp(&work.map(|w| (cond(2, false, "work", &s(w)), 0)).into_iter().collect::<Vec<_>>())),
            beside,
            clip,
            children,
        };
        let clip = |how: u32| Some(Clip { name: format!("how_{how}"), how, start: 0.25, driven: None });
        let driven = Some(Clip { name: "by_work".to_string(), how: 1, start: 0.0, driven: Some(("build".to_string(), -0.5, 2.0)) });
        let mut site = RgoAnimator {
            motions: vec![
                node("building", true, None, None, vec![
                    node("rise", true, Some("going_on"), driven, vec![]),
                    node("dust", true, Some("going_on"), clip(0), vec![]),
                    node("settle", false, Some("done"), clip(0), vec![]),
                    node("idle", false, Some("done"), clip(2), vec![]),
                    node("flag", true, None, clip(2), vec![]),
                ]),
                node("door", false, None, clip(1), vec![]),
                node("after_the_door", true, None, clip(2), vec![]),
            ],
            ..RgoAnimator::default()
        };
        let seen = |rests: Vec<RgoRest>| rests.into_iter().map(|r| (r.node, r.at)).collect::<Vec<_>>();
        let want = |v: &[(&str, f32)]| v.iter().map(|(n, at)| (n.to_string(), *at)).collect::<Vec<_>>();

        // The number says where the first clip stands; one that lets go is no rest.
        site.state.machines.insert("work".to_string(), "going_on".to_string());
        for (build, risen) in [(0.2, 0.0), (0.75, 0.5), (1.0, 1.0)] {
            site.state.numbers.insert("build".to_string(), build);
            assert_eq!(seen(site.rests()), want(&[("building/rise", risen), ("building/flag", 0.25), ("door", 1.0)]));
            assert_eq!(
                seen(site.plays()),
                want(&[("building/rise", risen), ("building/dust", 1.0), ("building/flag", 0.25), ("door", 1.0)])
            );
        }
        // Done: what settles comes before the idle that it settles into, and nothing plays
        // after a clip that lets none play beside it.
        site.state.machines.insert("work".to_string(), "done".to_string());
        assert_eq!(seen(site.rests()), want(&[("building/idle", 0.25), ("door", 1.0)]));
        assert_eq!(seen(site.plays()), want(&[("building/settle", 1.0), ("door", 1.0)]));
    }

    #[test]
    fn bug397_lod_selector_masks_tell_full_detail_strips() {
        let mask = |bits: u32| [32u32.to_le_bytes(), 5u32.to_le_bytes(), bits.to_le_bytes()].concat();
        let mut d = s("main");
        d.extend(5u32.to_le_bytes());
        d.extend([0u8; 20]);
        d.extend(mask(0));
        d.extend(3u32.to_le_bytes());
        for (name, bits) in [("post", 0b1), ("LOD_healthy_post", 0b11110), ("never", 0)] {
            d.extend(s(name));
            d.extend(mask(bits));
        }
        let want = [("post", true), ("lod_healthy_post", false), ("never", false)].map(|(n, near)| (n.to_string(), near));
        assert_eq!(parse_lsd(&d).unwrap(), want);
        assert_eq!(parse_lsd(&0u32.to_le_bytes()), None, "a v1 stub holds no selector");
    }

    #[test]
    fn decodes_msd_and_cnbp_payloads() {
        let mut msd = s("healthy_armor");
        msd.extend(3u32.to_le_bytes());
        for n in ["GEO_armoured_up", "geo_armoured_down_left", "geo_armoured_down_right"] {
            msd.extend(s(n));
        }
        let (name, strips) = parse_msd(&msd).unwrap();
        assert_eq!(name, "healthy_armor");
        assert_eq!(strips, ["geo_armoured_up", "geo_armoured_down_left", "geo_armoured_down_right"]);

        let mut cnbp = 2u32.to_le_bytes().to_vec();
        cnbp.extend(2u32.to_le_bytes());
        cnbp.push(0);
        cnbp.extend(s("upgrade_armor"));
        cnbp.extend(s("on"));
        cnbp.extend(2u32.to_le_bytes());
        cnbp.push(1);
        cnbp.extend(s("turret_mg42_state"));
        cnbp.extend(s("invisible"));
        cnbp.extend([0u8; 8]);
        let c = parse_cnbp(&cnbp);
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].machine.as_str(), c[0].state.as_deref(), c[0].negate), ("upgrade_armor", Some("on"), false));
        assert_eq!(
            (c[1].machine.as_str(), c[1].state.as_deref(), c[1].negate),
            ("turret_mg42_state", Some("invisible"), true)
        );
    }
}
