//! When the players' matches drift apart, or a player's line to the match breaks.
//!
//! Every computer plays the same match for itself. Should one of them come out differently,
//! the match stops for everybody and a window in the middle of the screen says so:
//!
//! - whoever is out of step presses **Resync Now** and gets the host's world, or **Rejoin Match**
//!   to join the same seat again from the start, with no address or room code to type;
//! - the host may go on without a player who cannot be helped (**Continue Without Them**);
//! - everybody else reads who is waited for, and how far they are.
//!
//! The same window comes up when the line to the host is gone.
//!
//! [`MatchSync`] holds all of it. `step_simulation` feeds it for LAN and room-code matches
//! ([`poz2_net::NetClient::poll_resync`], [`poz2_net::NetHost::poll_desync_events`]),
//! `drive_session_peer` for matches on a server.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError};

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_net::{DesyncEvent, NetClient, NetHost, ResyncMsg, TickBundle};
use poz2_sim::SimWorld;

use crate::input::PlayerControlState;
use crate::lobby::leave_prompt::{LeaveVia, ask_before_leaving, leave_risk};
use crate::lobby::online::OnlineState;
use crate::lobby::rejoin::RejoinState;
use crate::lobby::widgets::{button, text};
use crate::lobby::{LobbyState, NetMode, ReplayPlaybackState};
use crate::ui_chrome::{Chrome, Plate};
use crate::ui_button::Interaction;
use crate::{CorpseTracker, PauseMenuState, SimPoseInterpolation, SimResource, net_status};

/// Over the Esc menu (215) and the Options window (236): nothing else matters until it is gone.
const WINDOW_Z: i32 = 238;

/// What the player may do about it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SyncAction {
    /// Take the host's world in place of this one.
    Resync,
    /// Join the same seat again from the start.
    Rejoin,
    /// The host goes on without whoever is out of step.
    DropPlayers,
    /// Give up and go to the menu.
    Leave,
}

impl SyncAction {
    const ALL: [Self; 4] = [Self::Resync, Self::Rejoin, Self::DropPlayers, Self::Leave];

    fn label(self) -> &'static str {
        match self {
            Self::Resync => "Resync Now",
            Self::Rejoin => "Rejoin Match",
            Self::DropPlayers => "Continue Without Them",
            Self::Leave => "Leave Match",
        }
    }
}

/// How this machine takes part in the match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Part {
    #[default]
    Guest,
    /// The LAN or room-code host, whose world is the right one.
    Host,
    /// On a server, which sends the match's world by itself.
    Session,
}

/// Somebody's match is no longer the others'.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Alert {
    tick: u64,
    names: Vec<String>,
    /// This player is one of them.
    mine: bool,
}

/// How far this player's own resync is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Resync {
    #[default]
    NotAsked,
    Asked,
    /// The host's world is in, up to this tick.
    Loaded(u64),
}

/// The way back into the match.
#[derive(Default)]
enum WayBack {
    #[default]
    None,
    /// The host is being called again.
    Dialing(Mutex<Receiver<Redial>>),
    /// The host answered, or is asked for by its room code; the match so far is on its way.
    Joining,
    /// It came to nothing. `line`: the old connection is still there.
    Failed { why: String, line: bool },
}

/// The connection that was, the player's seat and token on it, and the new one.
struct Redial {
    old: NetClient,
    seat: Option<u8>,
    token: Option<String>,
    new: Result<NetClient, String>,
}

/// Whether everybody still plays the same match, and what is done about it if not.
#[derive(Resource, Default)]
pub(crate) struct MatchSync {
    alert: Option<Alert>,
    resync: Resync,
    /// Why the line to the match is gone.
    lost: Option<String>,
    /// How this machine takes part, as the last of the two said.
    part: Part,
    way_back: WayBack,
    /// Pressed, and not carried out yet.
    asked: Option<SyncAction>,
    /// The world was swapped: whatever is drawn of the old one goes.
    world_replaced: bool,
}

impl MatchSync {
    /// The match fell apart at `tick`, for the players called `names`.
    pub fn fell_apart(&mut self, tick: u64, names: Vec<String>, mine: bool, part: Part) {
        let known = self.alert.as_ref().is_some_and(|a| a.mine == mine);
        if !known {
            self.resync = Resync::NotAsked;
        }
        self.alert = Some(Alert { tick, names, mine });
        self.part = part;
    }

    /// Everybody plays the same match again.
    pub fn in_step_again(&mut self) {
        self.alert = None;
        self.resync = Resync::NotAsked;
    }

    /// The host's world is loaded, and played up to `tick`.
    pub fn world_loaded(&mut self, tick: u64) {
        self.resync = Resync::Loaded(tick);
        self.world_replaced = true;
    }

    /// The line to the match is gone, for the reason `why` if anybody gave one.
    pub fn line_lost(&mut self, why: Option<String>, part: Part) {
        self.part = part;
        if self.lost.is_none() {
            self.lost = Some(why.unwrap_or_else(|| "The host does not answer any more.".into()));
        }
    }

    /// The old world stands still while its player is on the way back into the match.
    pub fn holds_the_world(&self) -> bool {
        !matches!(self.way_back, WayBack::None | WayBack::Failed { line: true, .. })
    }

    /// The window is up.
    pub fn is_open(&self) -> bool {
        self.alert.is_some() || self.lost.is_some() || !matches!(self.way_back, WayBack::None)
    }

    /// `action`, if it was pressed and not carried out yet.
    pub fn take(&mut self, action: SyncAction) -> bool {
        self.asked.take_if(|asked| *asked == action).is_some()
    }

    /// The world was asked for.
    pub fn resync_asked(&mut self) {
        self.resync = Resync::Asked;
    }

    fn view(&self) -> Option<View> {
        let mut view = match (&self.lost, &self.alert) {
            (Some(why), _) => View {
                title: "CONNECTION LOST",
                line: why.clone(),
                progress: "Your seat is kept. Rejoin Match brings you back, with nothing to type.".into(),
                actions: vec![SyncAction::Rejoin, SyncAction::Leave],
            },
            (None, Some(alert)) => alert.view(self.resync, self.part),
            (None, None) if !matches!(self.way_back, WayBack::None) => View {
                title: "REJOINING",
                line: String::new(),
                progress: String::new(),
                actions: Vec::new(),
            },
            (None, None) => return None,
        };
        match &self.way_back {
            WayBack::None => {}
            WayBack::Dialing(_) => view.under_way("Rejoining: calling the host..."),
            WayBack::Joining => view.under_way("Rejoining: waiting for the match so far..."),
            WayBack::Failed { why, .. } => view.progress = format!("Could not rejoin: {why}"),
        }
        Some(view)
    }
}

impl Alert {
    fn view(&self, resync: Resync, part: Part) -> View {
        let who = named(&self.names);
        let is = if self.names.len() > 1 { "are" } else { "is" };
        let at = crate::postgame::mmss_from_tick(self.tick);
        let (line, progress, actions) = if self.mine {
            let line = format!("Since {at} your game shows another match than the others'.");
            let progress = match (resync, part) {
                (Resync::NotAsked, Part::Session) => "The server is sending you the match...".to_string(),
                (Resync::NotAsked, _) => "Resync Now loads the host's match. It takes a few seconds.".to_string(),
                (Resync::Asked, _) => "Resyncing: waiting for the host's match...".to_string(),
                (Resync::Loaded(tick), _) => {
                    let to = crate::postgame::mmss_from_tick(tick);
                    format!("Resynced to {to}. The match goes on when everybody is ready.")
                }
            };
            let actions = match resync {
                Resync::Loaded(_) => vec![SyncAction::Rejoin],
                _ => vec![SyncAction::Resync, SyncAction::Rejoin, SyncAction::Leave],
            };
            (line, progress, actions)
        } else {
            let line = format!("{who} {is} out of step since {at}.");
            let progress = "Waiting for them to resync. The match goes on by itself.".to_string();
            let actions = if part == Part::Host { vec![SyncAction::DropPlayers] } else { Vec::new() };
            (line, progress, actions)
        };
        View { title: "OUT OF SYNC - MATCH PAUSED", line, progress, actions }
    }
}

/// `Ann`, `Ann and Bob`, `Ann, Bob and Cid`.
fn named(names: &[String]) -> String {
    match names {
        [] => "A player".to_string(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What the window says and offers.
#[derive(Debug, Clone, PartialEq, Eq)]
struct View {
    title: &'static str,
    line: String,
    progress: String,
    actions: Vec<SyncAction>,
}

impl View {
    /// Nothing to press but the way out.
    fn under_way(&mut self, progress: &str) {
        self.progress = progress.to_string();
        self.actions = vec![SyncAction::Leave];
    }
}

// ---------------------------------------------------------------------------------------
// LAN and room codes
// ---------------------------------------------------------------------------------------

/// What the host said to a guest about worlds out of step. Returns the lines for the chat, and
/// whether `world` is the host's now: the ticks that waited belong to the old one.
pub(crate) fn guest_hears(
    sync: &mut MatchSync,
    client: &NetClient,
    seat: Option<u8>,
    world: &mut SimWorld,
    messages: Vec<ResyncMsg>,
) -> (Vec<String>, bool) {
    let mut notes = Vec::new();
    let mut replaced = false;
    for message in messages {
        match message {
            ResyncMsg::DesyncAlert { tick, players, names } => {
                let mine = seat.is_some_and(|seat| players.contains(&seat));
                notes.push(format!("OUT OF SYNC: {} at tick {tick}. The match is paused.", named(&names)));
                sync.fell_apart(tick, names, mine, Part::Guest);
            }
            ResyncMsg::ResyncSnapshot { tick, state_hash, snapshot_bytes, catch_up } => {
                match load_world(tick, state_hash, &snapshot_bytes) {
                    Ok(loaded) => {
                        *world = loaded;
                        let _ = client.ack_resync(tick, state_hash);
                        play_catch_up(client, world, &catch_up);
                        sync.world_loaded(world.tick);
                        notes.push(format!("Resynced with the host at tick {}.", world.tick));
                        replaced = true;
                    }
                    Err((why, hash)) => {
                        // A wrong hash makes the host say so, and the match goes on waiting.
                        let _ = client.ack_resync(tick, hash);
                        sync.resync = Resync::NotAsked;
                        notes.push(format!("Resync failed: {why}. Try again, or press Rejoin Match."));
                    }
                }
            }
            ResyncMsg::DesyncResolved { .. } => {
                sync.in_step_again();
                notes.push("Everybody is in step again. The match goes on.".into());
            }
        }
    }
    (notes, replaced)
}

/// The host's world from its bytes. The error comes with the hash of what was loaded instead.
fn load_world(tick: u64, state_hash: u64, bytes: &[u8]) -> Result<SimWorld, (String, u64)> {
    // The scenario's water table needs no loading: this match's map stands already.
    let world = SimWorld::from_snapshot_bytes(bytes).map_err(|why| (why, !state_hash))?;
    let hash = world.state_hash();
    if world.tick != tick || hash != state_hash {
        return Err(("the host's match does not come out the same here".into(), hash));
    }
    Ok(world)
}

fn play_catch_up(client: &NetClient, world: &mut SimWorld, ticks: &[TickBundle]) {
    for bundle in ticks {
        let check = net_status::apply_lan_bundle(world, bundle, |_| {});
        report_hash(client, bundle.tick, check);
    }
}

/// Tell the host what this world hashed to before the orders of `tick`, if it asked.
pub(crate) fn report_hash(client: &NetClient, tick: u64, check: net_status::TickCheck) {
    if let Some(hash) = check.own_hash {
        let _ = client.report_state_hash(tick, hash);
    }
}

/// The hosting game's share: tell its player, and hand in the world when a guest needs it.
/// Returns the lines for the chat.
pub(crate) fn host_hears(sync: &mut MatchSync, host: &NetHost, world: &SimWorld) -> Vec<String> {
    let mut notes = Vec::new();
    if sync.take(SyncAction::DropPlayers) {
        host.drop_desynced_players();
        notes.push("Going on without the players who are out of step. They may rejoin.".into());
    }
    for event in host.poll_desync_events() {
        match event {
            DesyncEvent::Detected { tick, names, .. } => {
                notes.push(format!("OUT OF SYNC: {} at tick {tick}. The match is paused.", named(&names)));
                sync.fell_apart(tick, names, false, Part::Host);
            }
            DesyncEvent::SnapshotWanted => {
                let sent = world
                    .snapshot_bytes()
                    .and_then(|bytes| host.provide_resync_snapshot(world.tick, world.state_hash(), &bytes));
                if let Err(why) = sent {
                    notes.push(format!("The match could not be sent to a player: {why}."));
                }
            }
            DesyncEvent::Resolved => {
                sync.in_step_again();
                notes.push("Everybody is in step again. The match goes on.".into());
            }
        }
    }
    notes
}

/// The match is over, left or begun anew: nothing of the last one counts. A replay has no line.
pub(crate) fn forget_the_last_match(
    lobby: Res<LobbyState>,
    replay: Option<Res<ReplayPlaybackState>>,
    sim: Res<SimResource>,
    mut sync: ResMut<MatchSync>,
) {
    let another = lobby.open || lobby.pending_launch.is_some() || lobby.pending_replay.is_some();
    let over = sim.world.winner_team.is_some() && !sync.holds_the_world();
    if (another || over || replay.is_some_and(|r| r.active)) && (sync.is_open() || sync.asked.is_some()) {
        *sync = MatchSync::default();
    }
}

/// Carry out Rejoin Match and Leave Match, and follow the way back into the match.
#[allow(clippy::too_many_arguments)]
pub(crate) fn drive_way_back(
    mut sync: ResMut<MatchSync>,
    mut sim: ResMut<SimResource>,
    mut lobby: ResMut<LobbyState>,
    mut pause_menu: ResMut<PauseMenuState>,
    online: Option<ResMut<OnlineState>>,
    rejoin: Option<ResMut<RejoinState>>,
    bridge: Option<Res<crate::SessionPeerBridge>>,
) {
    if !sync.is_open() {
        return;
    }
    if sync.take(SyncAction::Leave) {
        // The window stays under the question until the player has really left.
        let risk = leave_risk(Some(&lobby), online.as_deref(), bridge.as_deref());
        if !ask_before_leaving(&mut lobby, risk, LeaveVia::Match) {
            return;
        }
        lobby.net = NetMode::Offline;
        pause_menu.quit_to_lobby_requested = true;
        *sync = MatchSync::default();
        return;
    }
    if sync.take(SyncAction::Rejoin) && !matches!(sync.way_back, WayBack::Dialing(_) | WayBack::Joining) {
        lobby.join_refusal = None;
        sync.way_back = match (sync.part, online, rejoin) {
            (Part::Session, Some(mut online), Some(mut rejoin)) => {
                rejoin.status.clear();
                rejoin.start(&mut lobby, &mut online, crate::lobby::unix_now());
                WayBack::Joining
            }
            _ if matches!(sim.active_net, NetMode::Client { .. }) => redial(&mut sim),
            _ => join_the_saved_seat(&mut lobby),
        };
        return;
    }
    let failed = match &sync.way_back {
        WayBack::Dialing(answer) => {
            let answer = answer.lock().unwrap_or_else(|poison| poison.into_inner()).try_recv();
            match answer {
                Ok(redial) => {
                    sync.way_back = take_up(redial, &mut sim, &mut lobby);
                    None
                }
                Err(TryRecvError::Disconnected) => Some("nobody answered".to_string()),
                Err(TryRecvError::Empty) => None,
            }
        }
        WayBack::Joining if sync.part == Part::Session => {
            rejoin.filter(|r| !r.busy() && lobby.pending_launch.is_none()).map(|r| r.status.clone())
        }
        WayBack::Joining => match &lobby.net {
            _ if lobby.join_refusal.is_some() => lobby.join_refusal.take(),
            NetMode::Client { assigned_player_id: Some(_), .. } => {
                // Let in without a match: it ended meanwhile, and everybody is in the lobby.
                sim.active_net = NetMode::Offline;
                lobby.open = true;
                None
            }
            NetMode::Offline if lobby.pending_room_rejoin.is_none() && online.is_none_or(|o| !o.p2p_busy()) => {
                Some(lobby.status_text.clone())
            }
            _ => None,
        },
        WayBack::None | WayBack::Failed { .. } => None,
    };
    if let Some(why) = failed {
        lobby.lobby.started = true;
        let line = matches!(&sim.active_net, NetMode::Client { client, .. } if client.is_connected());
        sync.way_back = WayBack::Failed { why, line };
    }
}

/// Call the host again on another thread: a dead address takes seconds to say so.
fn redial(sim: &mut SimResource) -> WayBack {
    let NetMode::Client { client, assigned_player_id, rejoin_token } =
        std::mem::replace(&mut sim.active_net, NetMode::Offline)
    else {
        return WayBack::None;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().name("poz2-redial".into()).spawn(move || {
        let new = client.rejoin().map_err(|err| format!("{err:#}"));
        let _ = tx.send(Redial { old: client, seat: assigned_player_id, token: rejoin_token, new });
    });
    match spawned {
        Ok(_) => WayBack::Dialing(Mutex::new(rx)),
        Err(err) => WayBack::Failed { why: err.to_string(), line: false },
    }
}

/// Go on with what [`redial`] brought: the new line goes to the lobby, which launches the match
/// it is sent. Without one, a room code is looked up and dialled again; it is remembered.
fn take_up(redial: Redial, sim: &mut SimResource, lobby: &mut LobbyState) -> WayBack {
    let Redial { old, seat, token, new } = redial;
    match new {
        Ok(client) => {
            lobby.net = NetMode::Client { client, assigned_player_id: None, rejoin_token: token };
            // The lobby listens until the match launches.
            lobby.lobby.started = false;
            WayBack::Joining
        }
        Err(why) => {
            sim.active_net = NetMode::Client { client: old, assigned_player_id: seat, rejoin_token: token };
            sim.paused = false;
            if lobby.saved_rejoin.as_ref().is_some_and(|saved| crate::lobby::is_room_code(&saved.addr)) {
                return join_the_saved_seat(lobby);
            }
            let line = matches!(&sim.active_net, NetMode::Client { client, .. } if client.is_connected());
            WayBack::Failed { why, line }
        }
    }
}

/// Join the seat kept in `last_rejoin.json`, by its room code or address.
fn join_the_saved_seat(lobby: &mut LobbyState) -> WayBack {
    lobby.net = NetMode::Offline;
    lobby.lobby.started = false;
    crate::lobby::rejoin_last(lobby);
    WayBack::Joining
}

type OfTheOldWorld = crate::ReplaySeekStaleFilter;

/// Another world stands in place of the old one: what was drawn of that goes.
pub(crate) fn clear_the_old_world(
    mut commands: Commands,
    mut sync: ResMut<MatchSync>,
    mut corpses: ResMut<CorpseTracker>,
    mut interp: ResMut<SimPoseInterpolation>,
    pings: Option<ResMut<crate::minimap::TypedPingBeacons>>,
    stale: Query<Entity, OfTheOldWorld>,
) {
    if !sync.world_replaced {
        return;
    }
    sync.world_replaced = false;
    for entity in &stale {
        commands.entity(entity).despawn();
    }
    corpses.prev_squads.clear();
    corpses.spawned_corpses.clear();
    interp.reset();
    if let Some(mut pings) = pings {
        pings.clear();
    }
}

// ---------------------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------------------

#[derive(Component)]
pub(crate) struct SyncWindow;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SyncLine {
    Title,
    Line,
    Progress,
}

const ALARM: Color = Color::srgb(1.0, 0.42, 0.34);
const STEEL: Color = Color::srgba(0.16, 0.19, 0.23, 0.98);
const STEEL_EDGE: Color = Color::srgb(0.58, 0.64, 0.70);
const GO: Color = Color::srgba(0.16, 0.38, 0.18, 0.98);
const GO_EDGE: Color = Color::srgb(0.52, 0.88, 0.46);

fn action_colors(action: SyncAction) -> (Color, Color) {
    match action {
        SyncAction::Resync => (GO, GO_EDGE),
        _ => (STEEL, STEEL_EDGE),
    }
}

pub(crate) fn spawn_sync_window(mut commands: Commands) {
    commands
        .spawn((
            SyncWindow,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: Display::None,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.01, 0.01, 0.55)),
            FocusPolicy::Block,
            ZIndex(WINDOW_Z),
            GlobalZIndex(WINDOW_Z),
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: Val::Px(620.0),
                    max_width: Val::Percent(94.0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(12.0),
                    padding: UiRect::all(Val::Px(26.0)),
                    border: UiRect::all(Val::Px(3.0)),
                    ..default()
                },
                Chrome::Plate(Plate::Dialog),
                BackgroundColor(Color::srgba(0.07, 0.05, 0.05, 0.98)),
                BorderColor::all(ALARM),
            ))
            .with_children(|panel| {
                text(panel, "", 30.0, ALARM, None, SyncLine::Title);
                text(panel, "", 17.0, Color::srgb(0.95, 0.94, 0.90), None, SyncLine::Line);
                text(panel, "", 15.0, Color::srgb(0.98, 0.83, 0.42), None, SyncLine::Progress);
                panel
                    .spawn(Node {
                        margin: UiRect::top(Val::Px(8.0)),
                        column_gap: Val::Px(10.0),
                        row_gap: Val::Px(8.0),
                        flex_wrap: FlexWrap::Wrap,
                        justify_content: JustifyContent::Center,
                        ..default()
                    })
                    .with_children(|row| {
                        for action in SyncAction::ALL {
                            let (bg, edge) = action_colors(action);
                            let wide = if action == SyncAction::DropPlayers { 250.0 } else { 176.0 };
                            button(row, action, action.label(), (), Val::Px(wide), 44.0, 17.0, bg, edge);
                        }
                    });
            });
        });
}

/// Show the window, fill it, and take its clicks.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_sync_window(
    mut sync: ResMut<MatchSync>,
    lobby: Res<LobbyState>,
    mut ctrl: ResMut<PlayerControlState>,
    clicks: Query<(&Interaction, &SyncAction), Changed<Interaction>>,
    mut windows: Query<&mut Node, (With<SyncWindow>, Without<SyncAction>)>,
    mut buttons: Query<(&Interaction, &SyncAction, &mut Node, &mut BackgroundColor), Without<SyncWindow>>,
    mut lines: Query<(&SyncLine, &mut Text)>,
) {
    let mut view = sync.view().filter(|_| !lobby.open);
    let pressed = clicks.iter().find(|(i, _)| **i == Interaction::Pressed).map(|(_, action)| *action);
    if let Some(action) = pressed.filter(|a| view.as_ref().is_some_and(|v| v.actions.contains(a))) {
        sync.asked = Some(action);
        view = sync.view();
    }
    for mut node in &mut windows {
        let display = if view.is_some() { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
    let Some(view) = view else { return };
    ctrl.ui_pointer_busy = true;
    for (interaction, action, mut node, mut bg) in &mut buttons {
        let display = if view.actions.contains(action) { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
        let fill = action_colors(*action).0;
        let fill = match *interaction {
            Interaction::Pressed => fill.lighter(0.16),
            Interaction::Hovered => fill.lighter(0.08),
            Interaction::None => fill,
        };
        bg.set_if_neq(BackgroundColor(fill));
    }
    for (line, mut shown) in &mut lines {
        let want = match line {
            SyncLine::Title => view.title,
            SyncLine::Line => &view.line,
            SyncLine::Progress => &view.progress,
        };
        if shown.0 != want {
            shown.0 = want.to_string();
        }
    }
}

/// Everything of this module that runs each frame.
pub(crate) struct DesyncRecoveryPlugin;

impl Plugin for DesyncRecoveryPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MatchSync>()
            .add_systems(Startup, spawn_sync_window)
            .add_systems(
                Update,
                (forget_the_last_match, drive_way_back, sync_sync_window)
                    .chain()
                    .after(crate::lobby::rejoin::drive_rejoin)
                    .before(crate::sync_lobby_launch_and_chat),
            )
            .add_systems(
                Update,
                clear_the_old_world.after(crate::step_simulation).before(crate::drive_session_peer),
            );
    }
}

/// Send the wish for the match's world to its server.
pub(crate) fn ask_the_server(sync: &mut MatchSync, peer: &mut poz2_net::GamePeer) {
    if sync.take(SyncAction::Resync) && peer.request_resync().is_ok() {
        sync.resync_asked();
    }
}

/// What a round of session events means for the window.
pub(crate) fn session_hears(sync: &mut MatchSync, fx: &crate::SessionEffects, me: Option<u8>, tick: u64) {
    if let Some((tick, players, names)) = &fx.fell_apart {
        let mine = me.is_some_and(|me| players.contains(&me));
        sync.fell_apart(*tick, names.clone(), mine, Part::Session);
    }
    if fx.world_replaced && sync.alert.as_ref().is_some_and(|a| a.mine) {
        sync.resync = Resync::Loaded(tick);
    }
    if fx.in_step_again {
        sync.in_step_again();
    }
    if let Some(why) = &fx.lost {
        sync.line_lost(Some(why.clone()), Part::Session);
    }
}

#[cfg(test)]
#[path = "desync_recovery_tests.rs"]
mod tests;
