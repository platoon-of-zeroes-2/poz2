//! The textures of the units, read when they are worn.
//!
//! The game knows some three hundred kinds of units and buildings of five armies, and every one
//! of their textures used to be on the card from the start screen on. Now their materials are
//! made with nothing but a plain stand-in behind them. A texture is read, in the background,
//!
//! * for the armies of a match, as soon as it begins ([`UnitSheets::muster`]), in the time the
//!   frames leave over;
//! * for anything else, when the first thing that wears it is on the field: a captured model of
//!   another army, whatever a mod or the sandbox brings.
//!
//! What is on the field in the first frames of a match is waited for, so that nobody starts among
//! grey soldiers. With the next match the armies that are gone leave the card again.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError, mpsc};

use bevy::asset::AssetEventSystems;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::tasks::AsyncComputeTaskPool;
use poz2_sim::Faction;
use poz2_vfs::Vfs;

use crate::engine_helpers::pixels;
use crate::frame_threads::in_spare_time;
use crate::{SimResource, TerrainSurface};
use crate::lobby::{GameOptions, LobbyState};
use crate::seated::SeatedMaterial;
use crate::tank_wrecks::WreckMaterial;
use crate::texture_pack::{Finish, takes_blocks};
use crate::texture_upload::{FLUSH_BYTES, ReadyTextures, make_each, on_card};
use crate::units::{LateSheet, UnitArtKind};

/// Frames at the start of a match in which what is worn is waited for: the armies are set up over
/// the first few.
const PARADE_FRAMES: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Is {
    /// Nothing but the stand-in is on the card.
    Away,
    /// Among those that may be seen soon.
    Waiting,
    /// Being read in the time the frames leave over.
    Strolling,
    /// Seen on the field: among those to be read first, or being read as fast as can be.
    Hurried,
    Here,
}

/// Where each sheet is, and in what order those that are to come are read.
#[derive(Default)]
struct Orders {
    is: Vec<Is>,
    /// Seen on the field, to be read first.
    now: VecDeque<usize>,
    /// May be seen soon.
    soon: VecDeque<usize>,
}

impl Orders {
    fn place(&mut self, sheet: usize, at_once: bool) {
        match (self.is[sheet], at_once) {
            (Is::Away, false) => {
                self.is[sheet] = Is::Waiting;
                self.soon.push_back(sheet);
            }
            // One that is read at leisure may take long while the frames have none to spare: it is
            // read again, and whichever is done first is taken.
            (Is::Away | Is::Waiting | Is::Strolling, true) => {
                self.soon.retain(|s| *s != sheet);
                self.is[sheet] = Is::Hurried;
                self.now.push_back(sheet);
            }
            (Is::Waiting | Is::Strolling, false) | (Is::Hurried | Is::Here, _) => {}
        }
    }

    /// The next to be read at leisure.
    fn stroll(&mut self) -> Option<usize> {
        let sheet = self.soon.pop_front()?;
        self.is[sheet] = Is::Strolling;
        Some(sheet)
    }

    /// One has been read. `false` when nobody waits for it any more: it was sent away meanwhile,
    /// or has come before.
    fn arrive(&mut self, sheet: usize) -> bool {
        if matches!(self.is[sheet], Is::Away | Is::Here) {
            return false;
        }
        // It may have been sent away and ordered again while it was read.
        for queue in [&mut self.now, &mut self.soon] {
            queue.retain(|s| *s != sheet);
        }
        self.is[sheet] = Is::Here;
        true
    }

    /// Nothing waits any more, and what `stays` says no to goes. Returns what of that was here.
    fn clear(&mut self, stays: impl Fn(usize) -> bool) -> Vec<usize> {
        for sheet in self.now.drain(..).chain(self.soon.drain(..)) {
            self.is[sheet] = Is::Away;
        }
        // What is still being read is not taken when it is done.
        let going = (0..self.is.len()).filter(|sheet| !stays(*sheet));
        going.filter(|sheet| std::mem::replace(&mut self.is[*sheet], Is::Away) == Is::Here).collect()
    }
}

/// The images of a sheet, not on the card yet.
type Pictures = Vec<(AssetId<Image>, Image)>;

/// A sheet, how it was finished, and its images on the card.
type Made = (usize, Finish, Vec<(AssetId<Image>, GpuImage)>);

/// Every texture of the units: where it comes from and whether it is on the card.
#[derive(Resource)]
pub(crate) struct UnitSheets {
    sheets: Vec<LateSheet>,
    orders: Orders,
    of_image: HashMap<AssetId<Image>, usize>,
    worn_by: HashMap<UnitArtKind, Vec<usize>>,
    /// The archives as they were when the models were read.
    vfs: Arc<Vfs>,
    device: RenderDevice,
    queue: RenderQueue,
    ready: ReadyTextures,
    stand_in: StandIn,
    /// Readers that are at work.
    running: usize,
    done: mpsc::Sender<Made>,
    made: Mutex<mpsc::Receiver<Made>>,
    /// The cut those on the card were made with.
    max_px: Option<u32>,
    /// Waits for everything that is worn, in every frame.
    pub always_wait: bool,
    parade: u8,
    /// The kinds of the match, when those of the last are still to go.
    clear_for: Option<HashSet<usize>>,
    /// Images that are another texture now, whose materials do not know it yet.
    changed: HashSet<AssetId<Image>>,
}

/// What a material shows while its texture is not here: plain paint, level, matt.
struct StandIn {
    colour: GpuImage,
    normal: GpuImage,
    orm: GpuImage,
}

impl StandIn {
    fn new(device: &RenderDevice, queue: &RenderQueue) -> Self {
        let plain = |texel: [u8; 4]| crate::props::prop_linear_image(4, 4, texel.repeat(16), crate::props::MipMode::Linear);
        let make = |image: Image| match &image.sampler {
            ImageSampler::Descriptor(sampler) => on_card(device, queue, &image, sampler),
            _ => unreachable!("props have a sampler of their own"),
        };
        let mut colour = plain([104, 100, 84, 255]);
        colour.texture_descriptor.format = bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb;
        Self {
            colour: make(colour),
            normal: make(crate::props::normal_image_rg8(4, 4, [128, 128, 255, 255].repeat(16))),
            orm: make(plain([255, 205, 0, 255])),
        }
    }

    fn of(&self, sheet: &LateSheet) -> Vec<(AssetId<Image>, GpuImage)> {
        let one = |id: Option<AssetId<Image>>, image: &GpuImage| id.map(|id| (id, image.clone()));
        let two = [one(sheet.colour, &self.colour), one(sheet.normal, &self.normal)];
        two.into_iter().flatten().chain(sheet.orms.iter().map(|id| (*id, self.orm.clone()))).collect()
    }
}

/// The folders under `art/armies` an army's models are in.
fn folders(army: Faction) -> &'static [&'static str] {
    match army {
        Faction::Soviet => &["soviet"],
        Faction::Wehrmacht => &["german"],
        Faction::UsForces => &["aef"],
        // Half of what it drives is the Wehrmacht's.
        Faction::Okw => &["west_german", "german"],
        Faction::British => &["british"],
    }
}

const ALL: [Faction; 5] = [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British];

/// What lies in the folder of one army and is fielded by others too: Lend-Lease, or captured.
const LENT: [(UnitArtKind, &[Faction]); 17] = [
    (UnitArtKind::GermanTank, &[Faction::Wehrmacht]),
    (UnitArtKind::GermanPanther, &[Faction::Wehrmacht]),
    (UnitArtKind::GermanAssaultGrenadier, &[Faction::Wehrmacht]),
    (UnitArtKind::GermanLuftwaffeGuard, &[Faction::Wehrmacht]),
    (UnitArtKind::OkwBrigadefuhrer, &[Faction::Wehrmacht]),
    (UnitArtKind::OkwPuma, &[Faction::Wehrmacht]),
    (UnitArtKind::UsfSherman76, &[Faction::Soviet]),
    (UnitArtKind::UsfC47Plane, &[Faction::Soviet, Faction::British]),
    (UnitArtKind::SovietHalftrack, &[Faction::UsForces, Faction::British]),
    (UnitArtKind::UsfM3Halftrack, &[Faction::British]),
    (UnitArtKind::UsfM10, &[Faction::British]),
    (UnitArtKind::UsfMortar81, &[Faction::British]),
    (UnitArtKind::BritishAtGun, &[Faction::British]),
    (UnitArtKind::BritishFlamethrower, &[Faction::British]),
    (UnitArtKind::FightingPosition, &[Faction::British]),
    (UnitArtKind::GermanStg44, &[Faction::Wehrmacht]),
    (UnitArtKind::SupplyTent, &[Faction::Soviet]),
];

/// What lies there as well, and is laid, thrown or dropped by everybody.
const SHARED: [UnitArtKind; 23] = [
    UnitArtKind::BarbedWire,
    UnitArtKind::LandMine,
    UnitArtKind::M7LightMine,
    UnitArtKind::M6MineBatch,
    UnitArtKind::TellerMine,
    UnitArtKind::SMineField,
    UnitArtKind::MineFieldSign,
    UnitArtKind::TankTrap,
    UnitArtKind::MortarPit,
    UnitArtKind::Pak43Emplacement,
    UnitArtKind::FenceSandbagWall,
    UnitArtKind::SatchelCharge,
    UnitArtKind::GammonBomb,
    UnitArtKind::DemoCharge,
    UnitArtKind::StukaRocketProjectile,
    UnitArtKind::P47RocketProjectile,
    UnitArtKind::AircraftBombProjectile,
    UnitArtKind::Il2AntiTankBombProjectile,
    UnitArtKind::UsfParachute,
    UnitArtKind::ParadropCrate,
    UnitArtKind::SupplyMunitions,
    UnitArtKind::SupplyFuel,
    UnitArtKind::SupplyMedical,
];

/// Whether a match between `armies` is likely to show `kind`, whose model is at `path`.
pub(crate) fn may_march(kind: UnitArtKind, path: &str, armies: &[Faction]) -> bool {
    if SHARED.contains(&kind) || LENT.iter().any(|(lent, to)| *lent == kind && to.iter().any(|army| armies.contains(army))) {
        return true;
    }
    let folder = |army: &Faction| folders(*army).iter().any(|f| path.contains(&format!("/armies/{f}/")));
    let anybodys = !ALL.iter().any(folder);
    anybodys || armies.iter().any(folder)
}

impl UnitSheets {
    pub fn new(
        sheets: Vec<LateSheet>,
        worn_by: HashMap<UnitArtKind, Vec<usize>>,
        vfs: Arc<Vfs>,
        (device, queue, ready): (RenderDevice, RenderQueue, ReadyTextures),
    ) -> Self {
        let stand_in = StandIn::new(&device, &queue);
        ready.push(sheets.iter().flat_map(|sheet| stand_in.of(sheet)));
        let of_image = sheets.iter().enumerate().flat_map(|(i, s)| s.images().map(move |id| (id, i))).collect();
        let (done, made) = mpsc::channel();
        Self {
            orders: Orders { is: vec![Is::Away; sheets.len()], ..default() },
            sheets,
            of_image,
            worn_by,
            vfs,
            device,
            queue,
            ready,
            stand_in,
            running: 0,
            done,
            made: Mutex::new(made),
            max_px: None,
            always_wait: false,
            parade: PARADE_FRAMES,
            // So that the first frame looks up the size the options ask for.
            clear_for: Some(HashSet::new()),
            changed: HashSet::new(),
        }
    }

    /// A match between `armies` begins: theirs is read, and what only the last one had goes. With
    /// no armies (the menu) all of it does.
    pub fn muster(&mut self, armies: &[Faction]) {
        let marching = self.worn_by.iter().filter(|(kind, _)| {
            !armies.is_empty() && crate::units::retail_rgm_of(**kind).is_some_and(|path| may_march(**kind, path, armies))
        });
        let wanted: HashSet<usize> = marching.flat_map(|(_, sheets)| sheets.iter().copied()).collect();
        self.clear_for = Some(wanted);
        self.parade = PARADE_FRAMES;
    }

    fn finish(&self) -> Finish {
        Finish { blocks: takes_blocks(&self.device), max_px: self.max_px }
    }

    /// What a reader has sent, or, to `wait` for, will send next.
    fn next_made(&mut self, wait: bool) -> Option<Made> {
        let made = self.made.get_mut().unwrap_or_else(PoisonError::into_inner);
        let one = if wait { made.recv().ok() } else { made.try_recv().ok() }?;
        self.running -= 1;
        Some(one)
    }

    fn take(&mut self, (sheet, finish, images): Made) {
        // In another size than is wanted now it was sent away, and may be on its way again.
        if finish != self.finish() || !self.orders.arrive(sheet) {
            return;
        }
        self.changed.extend(images.iter().map(|(id, _)| *id));
        self.ready.push(images);
    }

    /// Takes everything off the card that is neither in `wanted` nor `worn`.
    fn clear(&mut self, wanted: &HashSet<usize>, worn: &HashSet<usize>) {
        for sheet in self.orders.clear(|sheet| wanted.contains(&sheet) || worn.contains(&sheet)) {
            self.changed.extend(self.sheets[sheet].images());
            self.ready.push(self.stand_in.of(&self.sheets[sheet]));
        }
    }

    /// Reads all of `sheets` before it returns.
    fn read_now(&mut self, sheets: Vec<usize>) {
        let (finish, mut waiting) = (self.finish(), 0);
        let mut made = Vec::new();
        make_each(
            sheets,
            |sheet| {
                let images = self.sheets[sheet].make(&self.vfs, finish);
                let bytes: usize = images.iter().map(|(_, image)| pixels(image).len()).sum();
                Some((sheet, bytes, to_card(&self.device, &self.queue, images)))
            },
            |(sheet, bytes, images)| {
                made.push((sheet, finish, images));
                waiting += bytes;
                if waiting >= FLUSH_BYTES {
                    waiting = 0;
                    self.queue.submit([]);
                    let _ = self.device.poll(bevy::render::render_resource::PollType::wait_indefinitely());
                }
            },
        );
        for one in made {
            self.take(one);
        }
    }

    /// Sends readers off: at once for what is seen, and a few at a time for what may be, who take
    /// only the time the frames leave over.
    fn read_on(&mut self) {
        let pool = AsyncComputeTaskPool::get();
        while let Some(sheet) = self.orders.now.pop_front() {
            let (read, bring) = self.job(sheet);
            pool.spawn(async move { bring(read()) }).detach();
        }
        while self.running < pool.thread_num().max(1) {
            let Some(sheet) = self.orders.stroll() else { return };
            let (read, bring) = self.job(sheet);
            // The way to the card has locks a frame may wait for, so that is not for spare time.
            let whole = move || {
                let images = read();
                pool.spawn(async move { bring(images) }).detach();
            };
            if !in_spare_time(whole) {
                // Then it is read when it is seen.
                self.running -= 1;
                self.orders.is[sheet] = Is::Away;
                return;
            }
        }
    }

    /// The two halves of a reader's work on `sheet`: to read it, and to bring it to the card.
    fn job(&mut self, sheet: usize) -> (impl FnOnce() -> Pictures + Send + 'static, impl FnOnce(Pictures) + Send + 'static) {
        self.running += 1;
        let (job, vfs, finish, done) = (self.sheets[sheet].clone(), self.vfs.clone(), self.finish(), self.done.clone());
        let (device, queue) = (self.device.clone(), self.queue.clone());
        let bring = move |images| {
            // The game may be over.
            let _ = done.send((sheet, finish, to_card(&device, &queue, images)));
        };
        (move || job.make(&vfs, finish), bring)
    }
}

fn to_card(device: &RenderDevice, queue: &RenderQueue, images: Pictures) -> Vec<(AssetId<Image>, GpuImage)> {
    let one = |(id, image): (AssetId<Image>, Image)| match &image.sampler {
        ImageSampler::Descriptor(sampler) => Some((id, on_card(device, queue, &image, sampler))),
        _ => None,
    };
    images.into_iter().filter_map(one).collect()
}

/// A material that may wear a unit's textures.
trait Wears: Asset {
    fn images(&self) -> impl Iterator<Item = AssetId<Image>>;
}

impl Wears for StandardMaterial {
    fn images(&self) -> impl Iterator<Item = AssetId<Image>> {
        let all = [
            &self.base_color_texture,
            &self.normal_map_texture,
            &self.metallic_roughness_texture,
            &self.occlusion_texture,
            &self.emissive_texture,
        ];
        all.into_iter().flatten().map(Handle::id)
    }
}

impl Wears for SeatedMaterial {
    fn images(&self) -> impl Iterator<Item = AssetId<Image>> {
        self.base.images()
    }
}

impl Wears for WreckMaterial {
    fn images(&self) -> impl Iterator<Item = AssetId<Image>> {
        self.base.images().chain(self.extension.skin.as_ref().map(Handle::id))
    }
}

/// The materials of one type on the field.
#[derive(bevy::ecs::system::SystemParam)]
struct Worn<'w, 's, M: Material + Wears> {
    new: Query<'w, 's, &'static MeshMaterial3d<M>, Changed<MeshMaterial3d<M>>>,
    all: Query<'w, 's, &'static MeshMaterial3d<M>>,
    materials: Option<ResMut<'w, Assets<M>>>,
}

impl<M: Material + Wears> Worn<'_, '_, M> {
    fn sheets(&self, sheets: &UnitSheets, all: bool, out: &mut HashSet<usize>) {
        let Some(materials) = &self.materials else { return };
        let mut seen = HashSet::new();
        let mut look = |worn: &MeshMaterial3d<M>| {
            if seen.insert(worn.id())
                && let Some(material) = materials.get(&worn.0)
            {
                out.extend(material.images().filter_map(|id| sheets.of_image.get(&id)));
            }
        };
        if all { self.all.iter().for_each(&mut look) } else { self.new.iter().for_each(&mut look) }
    }

    /// Has the renderer bind the materials that show one of `changed` anew.
    fn rebind(&mut self, changed: &HashSet<AssetId<Image>>) {
        let Some(materials) = &mut self.materials else { return };
        let stale: Vec<_> =
            materials.iter().filter(|(_, m)| m.images().any(|id| changed.contains(&id))).map(|(id, _)| id).collect();
        for id in stale {
            if let Some(mut material) = materials.get_mut(id) {
                // Written to: that is what the renderer goes by.
                let _ = &mut *material;
            }
        }
    }
}

/// Runs when everything that will be drawn is there, and before the renderer hears of the
/// materials of the frame, so that a texture that is here is seen in the same one.
fn keep_dressed(
    sheets: Option<ResMut<UnitSheets>>,
    options: Option<Res<GameOptions>>,
    mut plain: Worn<StandardMaterial>,
    mut seated: Worn<SeatedMaterial>,
    mut wrecks: Worn<WreckMaterial>,
) {
    let Some(mut sheets) = sheets else { return };
    let sheets = &mut *sheets;
    let cleared = sheets.clear_for.take();
    let mut worn = HashSet::new();
    plain.sheets(sheets, cleared.is_some(), &mut worn);
    seated.sheets(sheets, cleared.is_some(), &mut worn);
    wrecks.sheets(sheets, cleared.is_some(), &mut worn);
    if let Some(wanted) = &cleared {
        let max_px = crate::graphics_presets::profile_of(options.as_deref()).texture_px;
        // Another cut makes every one of them anew.
        let nothing = HashSet::new();
        let same = std::mem::replace(&mut sheets.max_px, max_px) == max_px;
        let (wanted, worn) = if same { (wanted, &worn) } else { (&nothing, &nothing) };
        sheets.clear(wanted, worn);
    }
    for sheet in &worn {
        sheets.orders.place(*sheet, true);
    }
    for sheet in cleared.into_iter().flatten() {
        sheets.orders.place(sheet, false);
    }
    while let Some(made) = sheets.next_made(false) {
        sheets.take(made);
    }
    if sheets.always_wait || sheets.parade > 0 {
        sheets.parade = sheets.parade.saturating_sub(1);
        let mine: Vec<usize> = sheets.orders.now.drain(..).collect();
        if !mine.is_empty() {
            sheets.read_now(mine);
        }
        // Those a reader has been sent for come from him.
        while sheets.running > 0 && worn.iter().any(|sheet| sheets.orders.is[*sheet] == Is::Hurried) {
            let Some(made) = sheets.next_made(true) else { break };
            sheets.take(made);
        }
        if sheets.always_wait {
            while let Some(sheet) = sheets.orders.soon.pop_front() {
                sheets.orders.is[sheet] = Is::Away;
            }
        }
    }
    sheets.read_on();
    if !sheets.changed.is_empty() {
        let changed = std::mem::take(&mut sheets.changed);
        plain.rebind(&changed);
        seated.rebind(&changed);
        wrecks.rebind(&changed);
    }
}

/// The match whose armies were called up last: its map, how far it was and who plays.
type CalledUp = (String, u64, Vec<Faction>);

/// Calls up the armies of the match on the screen, and sends them away in a menu nobody goes back
/// to a match from.
fn call_up(
    sheets: Option<ResMut<UnitSheets>>,
    sim: Option<Res<SimResource>>,
    lobby: Option<Res<LobbyState>>,
    ground: Query<(), With<TerrainSurface>>,
    mut last: Local<Option<CalledUp>>,
) {
    let (Some(mut sheets), Some(sim)) = (sheets, sim) else { return };
    let mut armies: Vec<Faction> = Vec::new();
    // While the next map loads the world is still that of the last match, but its field is gone.
    if !ground.is_empty() && !lobby.is_some_and(|lobby| lobby.leaves_no_match()) {
        for player in &sim.world.players {
            if !armies.contains(&player.faction) {
                armies.push(player.faction);
            }
        }
    }
    let map = &sim.world.map().vfs_base;
    let same = last.as_ref().is_some_and(|(on, tick, who)| on == map && *tick <= sim.world.tick && *who == armies);
    if same {
        if let Some((_, tick, _)) = last.as_mut() {
            *tick = sim.world.tick;
        }
    } else {
        sheets.muster(&armies);
        *last = Some((map.clone(), sim.world.tick, armies));
    }
}

pub(crate) struct UnitSheetsPlugin {
    /// For pictures, which must not show a stand-in.
    pub always_wait: bool,
}

impl Plugin for UnitSheetsPlugin {
    fn build(&self, app: &mut App) {
        let always_wait = self.always_wait;
        let wait = move |sheets: Option<ResMut<UnitSheets>>| {
            if let Some(mut sheets) = sheets {
                sheets.always_wait = always_wait;
            }
        };
        app.add_systems(PostStartup, wait).add_systems(
            PostUpdate,
            (call_up, keep_dressed)
                .chain()
                .after(crate::building_wear::wear_structures)
                .after(crate::seated::dress_skirts)
                .before(AssetEventSystems),
        );
    }
}

#[cfg(test)]
#[path = "unit_sheets_tests.rs"]
mod tests;
