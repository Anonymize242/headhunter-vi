//! Headhunter VI: throw a melee weapon the way Hitman: World of Assassination does.
//!
//! Holding aim with a melee weapon locks onto the person or animal nearest the crosshair and marks them (red:
//! a clear throw, amber: something is in the way). Attack throws. What flies is a prop made from the
//! model in the player's hand, moved along a path that homes in on the target, while the weapon
//! itself leaves the inventory. What flies and lands is the game's own dropped weapon, picked up with the game's own prompt.

#![cfg_attr(not(test), no_std)]
#![cfg_attr(test, allow(dead_code))]

extern crate alloc;

mod logic;

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::fmt::Write;

use viper::controls::{self, Control};
use viper::menu::{Event, Menu, MenuHandler, Page, Row};
use viper::pad;
use viper::query::{Force, Hits};
use viper::{
    commands, native_mesh, CameraView, DeathState, Error, Flow, Game, Item, Mod, Model, Movie, MovieArg, Object, Ped, Result, Rotation, ScriptHandle,
    Vec3, Weapon, WeaponModel,
};
use viper_rt::command::{self as raw, Args};
use viper_rt::layout::game as layout;
use viper_rt::{engine, link, math, sys, ui, win32};

use logic::{Find, Flight, SeekPress, Step};

#[cfg(not(test))]
viper::register!(register);

/// The reticle movie of VIper's `driveby-any-weapon` example.
/// `root.configure(x, y, scale, radius, style, colour)`.
static RETICLE: &[u8] = include_bytes!("../movie/reticle.gfx");
/// VIper's `enemy-marker` movie with its red kind made white.
/// `root.setFrame("kind,x,y,scale%;...")`, up to 48 marks.
static ARC: &[u8] = include_bytes!("../movie/arc.gfx");
/// VIper's `enemy-marker` movie as it is: its colours are those of [`Find`].
static WEAPONS: &[u8] = include_bytes!("../movie/weapons.gfx");
const WEAPON_MARKS: usize = 48;
const ARC_CLEAR: u32 = 0; // white
const ARC_BLOCKED: u32 = 2; // amber
const ARC_MARKS: usize = 40;
const STYLE_CIRCLE_DOT: i32 = 0;
const COLOR_LEGEND: i32 = 0xFF_C832; // gold
/// The corner of the melee card in the weapon wheel, from the middle of a 1080 lines high screen.
const LEGEND_BADGE: (f32, f32) = (373.0, -62.0);
const LEGEND_BADGE_RADIUS: i32 = 12;
/// The wheel button is held this long before the wheel is there.
const WHEEL_SHOWN_MS: u64 = 250;
const COLOR_CLEAR: i32 = 0xFF_2A2A; // red
const COLOR_BLOCKED: i32 = 0xFF_B020; // amber
/// The circle's radius around a head, in metres, and its limits on a 1080-line screen.
const HEAD_RADIUS: f32 = 0.2;
const RADIUS_LIMITS: (f32, f32) = (16.0, 64.0);

// Verified for 1.0.2.1 by the VIper examples that use them; looked up in the running game.
const IS_PED_HUMAN: u64 = 0x566D_8862_467F_F9E2;
const GET_SECONDARY_PLAYER_PED: u64 = 0xDA47_D31E_9BE2_9968;
const GET_CAM_RELATIVE_HEADING: u64 = 0xFB76_6755_3B54_0AC9;
const GET_CAM_RELATIVE_PITCH: u64 = 0x57FC_07D8_6655_2144;
const SET_CAM_RELATIVE_HEADING_AND_PITCH: u64 = 0x9DE5_429C_2D9A_B686;
const SET_ENTITY_COLLISION: u64 = 0xF6BA_C473_0990_7DF6;

/// `EquipComponent* (u32 entityId)`, its first bytes, and where it keeps the right hand's record.
const EQUIP_COMPONENT_RVA: u32 = 0x050E_1520;
const EQUIP_COMPONENT_CODE: [u8; 16] =
    [0x89, 0xC8, 0x25, 0x00, 0x00, 0x3E, 0x00, 0x3D, 0x00, 0x00, 0x06, 0x00, 0x75, 0x3A, 0x81, 0xE1];
const EQUIP_RIGHT_HAND: usize = 0x88;
/// The weapons worn on the body (holster, back, sling): records like the hands', after them.
const EQUIP_WORN: [usize; 4] = [0xD8, 0x100, 0x128, 0x150];
const HAND_RECORD_OBJECT: usize = 0x18;
const HAND_RECORD_WEAPON: usize = 0x28;

/// Where the game puts away what the hands hold: `test byte [weapon data + 0x358], 2; jne drop`.
/// The rule is set on the big melee weapons (bats, pipes, hammers, machetes...) and on nothing else.
const PUT_AWAY_CHECK_RVA: u32 = 0x04AC_0A86;
const PUT_AWAY_CHECK_CODE: [u8; 9] = [0xF6, 0x80, 0x58, 0x03, 0x00, 0x00, 0x02, 0x75, 0x2B];
const WEAPON_DATA_PUT_AWAY: usize = 0x358;
const DROPPED_WHEN_PUT_AWAY: u8 = 2;
/// The game's `bool Weapon_HasTrait(WeaponInfo*, u32 trait)`: reads the weapon's own copy of the
/// traits, at `WEAPON_INFO_TRAITS`. Most of the code that decides on dropping asks here, not the
/// shared data; the put-away rule is trait 0x81.
const HAS_TRAIT_RVA: u32 = 0x050E_1330;
const HAS_TRAIT_CODE: [u8; 12] = [0x89, 0xD0, 0xC1, 0xE8, 0x05, 0x8B, 0x44, 0x81, 0x74, 0x0F, 0xA3, 0xD0];
const WEAPON_INFO_TRAITS: usize = 0x74;
const WEAPON_INFO_PUT_AWAY: usize = WEAPON_INFO_TRAITS + 0x81 / 8;
/// The carry kind of melee weapons.
const CARRY_KIND_MELEE: u32 = 1;

/// The player's special ability (seek) writes a byte on every update: `mov byte [SEEK_ACTIVE], 0` as it
/// begins, `mov byte [SEEK_ACTIVE], 1` where it goes on because the ability is running.
const SEEK_CLEAR_RVA: u32 = 0x0280_FB75;
const SEEK_CLEAR_CODE: [u8; 7] = [0xC6, 0x05, 0xA0, 0x1F, 0x0A, 0x05, 0x00];
const SEEK_SET_RVA: u32 = 0x0280_FD3B;
const SEEK_SET_CODE: [u8; 7] = [0xC6, 0x05, 0xDA, 0x1D, 0x0A, 0x05, 0x01];
const SEEK_ACTIVE_RVA: u32 = 0x078B_1B1C;
/// How much of a pickup's component is searched for the item it holds.
const PICKUP_SCAN_BYTES: usize = 0x200;

/// `void CObject::SetPosition(CObject*, const float4*, bool, bool, bool warp)` and its first bytes:
/// the props' own version of the entity one, which VIper's `set_position` doesn't know and refuses.
const OBJECT_SET_POSITION_RVA: u32 = 0x052A_E040;
const OBJECT_SET_POSITION_CODE: [u8; 16] =
    [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x40, 0x66, 0x83, 0xB9, 0xC0, 0x00, 0x00, 0x00, 0x0A, 0x48];

const ATTACK_2: Control = Control::named("INPUT_ATTACK2");
const MELEE_ATTACK: Control = Control::named("INPUT_MELEE_ATTACK");
const MELEE_ATTACK_LIGHT: Control = Control::named("INPUT_MELEE_ATTACK_LIGHT");
const MELEE_ATTACK_HEAVY: Control = Control::named("INPUT_MELEE_ATTACK_HEAVY");
const MELEE_ATTACK_ALTERNATE: Control = Control::named("INPUT_MELEE_ATTACK_ALTERNATE");
/// What the aim button does with no gun out.
const INTERACT_LOCKON: Control = Control::named("INPUT_INTERACT_LOCKON");
const VK_LBUTTON: i32 = 0x01;
const VK_RBUTTON: i32 = 0x02;
const TRIGGER_DOWN: u8 = 60;

/// Nearer than this, attack stays the game's own melee hit.
const MIN_RANGE: f32 = 2.5;
/// From the press to the weapon leaving the hand.
const RELEASE_MS: u64 = 30;
/// The game's own throw, animation included, gets this long to let go of the weapon. After that the
/// mod throws it itself.
const GAME_THROW_MS: u64 = 900;
/// How near the hand the weapon must be when it has just left it.
const RELEASED_RADIUS: f32 = 6.0;
/// A press this long before the lock is ready still throws.
const PRESS_KEPT_MS: u64 = 300;
/// The circle closes in on a new target for this long.
const CLOSE_IN_MS: f32 = 70.0;
const SCAN_MS: u64 = 50;
/// The weapon list is read again at most this often.
const WEAPONS_RETRY_MS: u64 = 1000;
/// Weapon data the game has loaded since gets its rule changed this often.
const KEEP_EVERY_MS: u64 = 1000;
/// How long after a melee weapon was put away the log says whether it is still carried.
const PUT_AWAY_MS: u64 = 2000;
/// Lines about locks and throws written to the log per session.
const NOTES: u32 = 400;
/// A locked target may go this much beyond the lock range, and be out of sight this long.
const KEEP_RANGE: f32 = 1.25;
const LOST_MS: u64 = 350;
/// Look stick: past `FLICK` switches target, once, until it is back under `FLICK_REST`.
const FLICK: f32 = 0.7;
const FLICK_REST: f32 = 0.3;
/// Ticks in a row the camera may fail to turn towards the target.
const STEER_TRIES: u32 = 30;
/// Most sight lines checked per scan.
const MAX_PROBES: usize = 4;
/// Someone hit who isn't down yet is dealt with again this often, for this long.
const FINISH_EVERY_MS: u64 = 50;
const FINISH_MS: u64 = 2000;
/// How long a blunt weapon knocks out for.
const KNOCKOUT_MS: u64 = 60_000;
const BONE_HEAD: u32 = layout::native_mesh::BONE_HEAD;
const BONE_NONE: u32 = u32::MAX;
const BONE_CHEST: u32 = layout::native_mesh::BONE_SPINE3;
/// A weapon that hasn't landed after this long drops where it is.
const FLIGHT_TIMEOUT_MS: u32 = 4000;
const SPIN: f32 = 20.0; // radians per second
/// A thrown weapon the game hasn't taken out of the hand after this long isn't waited for.
const LEAVING_MS: u64 = 1500;

const PICKUP_RADIUS: f32 = 1.7;
const PICKUP_AFTER_MS: u32 = 700;
const PICKUP_RETRY_MS: u32 = 3000;
/// How long the game may take to turn the dropped weapon into a pickup, and how near it appears.
const DROP_MS: u64 = 3000;
const DROP_RADIUS: f32 = 5.0;
/// The most thrown weapons remembered at once.
const MAX_LANDED: usize = 24;
/// When a landed weapon is checked for hanging in the air: one that hasn't moved, any.
const STILL_MS: u32 = 500;
const SETTLE_MS: u32 = 2500;

/// Weapons this near are marked in seek; the list is read again this often.
const SEEK_RANGE: f32 = 60.0;
const SEEK_EVERY_MS: u64 = 250;
/// The marks stay this long after seek was last seen running.
const SEEK_KEPT_MS: u64 = 150;
/// The most pickups looked into for the first time per reading.
const SEEK_NEW: usize = 16;
/// The mark's tip is this far above the weapon.
const SEEK_LIFT: f32 = 0.15;

const RANGES: [f32; 4] = [10.0, 15.0, 25.0, 40.0];
/// Lock cones as `1 - cos(angle)`: about 8, 15 and 25 degrees to the side.
const CONES: [(f32, &str); 3] = [(0.0097, "Narrow"), (0.0343, "Normal"), (0.0952, "Wide")];
const SPEEDS: [(f32, &str); 3] = [(16.0, "Slow"), (24.0, "Normal"), (36.0, "Fast")];
const IMPACTS: [&str; 3] = ["Auto", "Lethal", "Knockout"];

type Shared = Rc<RefCell<State>>;

const HIDE_GUNS: [&str; 3] = ["Off", "Fists Out", "Always"];
const HIDE_WITH_FISTS: usize = 1;
const HIDE_ALWAYS: usize = 2;

#[derive(Clone, Copy)]
struct Config {
    enabled: bool,
    marker: bool,
    protect_partner: bool,
    /// The camera is held on the locked target's head.
    camera_lock: bool,
    /// The game's limit on weapons per wheel slot is lifted.
    extra_slots: bool,
    /// Big melee weapons are put away instead of dropped when another weapon is drawn.
    keep_melee: bool,
    /// Weapons lying around are marked in red while seek is on.
    seek_weapons: bool,
    animals: bool,
    /// When the guns worn on the body are invisible: an index of [`HIDE_GUNS`].
    hide_guns: usize,
    range: usize,
    cone: usize,
    speed: usize,
    impact: usize,
}

impl Config {
    const DEFAULT: Self =
        Self {
            enabled: true,
            marker: true,
            protect_partner: true,
            camera_lock: true,
            extra_slots: true,
            keep_melee: true,
            seek_weapons: true,
            animals: true,
            hide_guns: HIDE_WITH_FISTS,
            range: 2,
            cone: 2,
            speed: 2,
            impact: 0,
        };

    fn load(g: &Game<'_>) -> Self {
        let (s, d) = (g.settings(), Self::DEFAULT);
        let flag = |key, default| s.get_bool(key).unwrap_or(default);
        let pick = |key, len: usize, default| s.get_u64(key).map(|v| v as usize).filter(|&v| v < len).unwrap_or(default);
        Self {
            enabled: flag("enabled", d.enabled),
            marker: flag("marker", d.marker),
            protect_partner: flag("protect_partner", d.protect_partner),
            camera_lock: flag("camera_lock", d.camera_lock),
            extra_slots: flag("extra_slots", d.extra_slots),
            keep_melee: flag("keep_melee", d.keep_melee),
            seek_weapons: flag("seek_weapons", d.seek_weapons),
            animals: flag("animals", d.animals),
            hide_guns: pick("hide_guns", HIDE_GUNS.len(), d.hide_guns),
            range: pick("range", RANGES.len(), d.range),
            cone: pick("cone", CONES.len(), d.cone),
            speed: pick("speed", SPEEDS.len(), d.speed),
            impact: pick("impact", IMPACTS.len(), d.impact),
        }
    }

    fn save(&self, g: &Game<'_>) -> Result<()> {
        let s = g.settings();
        s.set("enabled", self.enabled)?;
        s.set("marker", self.marker)?;
        s.set("protect_partner", self.protect_partner)?;
        s.set("camera_lock", self.camera_lock)?;
        s.set("extra_slots", self.extra_slots)?;
        s.set("keep_melee", self.keep_melee)?;
        s.set("seek_weapons", self.seek_weapons)?;
        s.set("animals", self.animals)?;
        s.set("hide_guns", self.hide_guns)?;
        s.set("range", self.range)?;
        s.set("cone", self.cone)?;
        s.set("speed", self.speed)?;
        s.set("impact", self.impact)?;
        s.save()
    }
}

#[derive(Clone, Copy)]
struct Lock {
    ped: ScriptHandle,
    since: u64,
    /// When the target was last in sight.
    seen: u64,
    /// A throw would reach them.
    clear: bool,
    /// Within reach of a normal melee hit.
    near: bool,
    path: Path,
}

/// How a throw gets to its target.
#[derive(Clone, Copy)]
struct Path {
    /// Released over the shoulder, or right over the head where that is blocked.
    shoulder: bool,
    /// See [`logic::ARC_HEIGHTS`].
    height: f32,
}

impl Path {
    const DEFAULT: Self = Self { shoulder: true, height: logic::ARC_HEIGHTS[0] };
}

impl Lock {
    fn new(ped: ScriptHandle, path: Option<Path>, now: u64) -> Self {
        Self { ped, since: now, seen: now, clear: path.is_some(), near: false, path: path.unwrap_or(Path::DEFAULT) }
    }
}

/// Attack was pressed; the weapon leaves the hand at `at`.
#[derive(Clone, Copy)]
struct Windup {
    target: ScriptHandle,
    path: Path,
    weapon: Weapon,
    at: u64,
    since: u64,
    /// Waiting for the game's own throw: the object in the hand, its model, and how many the player has.
    game: Option<(ScriptHandle, u64, u32)>,
}

struct Thrown {
    prop: ScriptHandle,
    /// The game's own dropped weapon, not a stand-in.
    real: bool,
    /// The game threw it and its object isn't found yet: what was in the hand, and its model.
    wanted: Option<(ScriptHandle, u64)>,
    weapon: Weapon,
    target: ScriptHandle,
    from: Vec3,
    goal: Vec3,
    path: Flight,
    /// The game refused to move the prop (said once).
    refused: bool,
    started: u32,
    last: u32,
}

/// Someone a thrown weapon hit.
struct Victim {
    ped: ScriptHandle,
    /// Dead, or knocked out: the game has no lasting knockout for scripts, so that is a death which
    /// is undone later.
    lethal: bool,
    since: u64,
    next: u64,
    down: bool,
}

/// The game was told to drop the held weapon; its pickup appears a moment later and takes the place
/// of the stand-in that is already flying.
struct Dropping {
    stand_in: ScriptHandle,
    weapon: Weapon,
    model: u64,
    from: Vec3,
    /// Pickups that were there before.
    old: Vec<ScriptHandle>,
    /// How many of the weapon the player had.
    had: u32,
    since: u64,
}

/// A thrown weapon lying in the world.
struct Landed {
    prop: ScriptHandle,
    /// The game's own dropped weapon: the game lets the player pick it up.
    real: bool,
    weapon: Weapon,
    at: Vec3,
    /// Where it was let go.
    dropped: Vec3,
    since: u32,
    settled: bool,
    retry_at: u32,
}

/// A movie over the game, loaded the first time it is needed.
struct Overlay {
    data: &'static [u8],
    movie: Option<Movie>,
    failed: bool,
    on: bool,
}

impl Overlay {
    const fn new(data: &'static [u8]) -> Self {
        Self { data, movie: None, failed: false, on: false }
    }

    /// The movie, once it is on screen.
    fn show(&mut self, g: &Game<'_>) -> Option<&Movie> {
        if self.movie.is_none() && !self.failed {
            match g.load_movie(self.data) {
                Ok(m) => self.movie = Some(m),
                Err(e) => {
                    self.failed = true;
                    viper::log!("an overlay movie didn't load: {e}");
                }
            }
        }
        let movie = self.movie.as_mut()?;
        if !self.on {
            // NotReady for the first frames.
            movie.show(g).ok()?;
            let _ = movie.call(g, "root.setVisible", &[MovieArg::Bool(true)]);
            self.on = true;
        }
        Some(movie)
    }

    fn hide(&mut self, g: &Game<'_>) {
        if !core::mem::take(&mut self.on) {
            return;
        }
        if let Some(movie) = self.movie.as_mut() {
            let _ = movie.call(g, "root.setVisible", &[MovieArg::Bool(false)]);
            movie.hide(g);
        }
    }

    fn release(&mut self, g: &Game<'_>) {
        self.hide(g);
        if let Some(movie) = self.movie.take() {
            movie.release(g);
        }
    }
}

struct State {
    cfg: Config,
    weapons: Vec<WeaponModel>,
    weapons_at: u64,
    /// How many melee weapons the log has the names of.
    weapons_told: usize,
    /// The weapon in hand as last logged, and how many more lines may be.
    noted_weapon: Option<Weapon>,
    notes_left: u32,
    aim_was_down: bool,
    ticks: u32,
    ticks_since: u64,
    lock: Option<Lock>,
    windup: Option<Windup>,
    thrown: Option<Thrown>,
    landed: Vec<Landed>,
    victims: Vec<Victim>,
    /// When a weapon was thrown that the game still shows as held.
    leaving: Option<u64>,
    /// The hand's object made invisible by a throw, and when.
    hidden: Option<(ScriptHandle, u64)>,
    last_scan: u64,
    attack_was_down: bool,
    /// When attack was last pressed, until it is used.
    pressed_at: Option<u64>,
    /// The `throw_melee` key was pressed: lock and throw on the next tick.
    quick_throw: bool,
    hinted: bool,
    flick_ready: bool,
    /// When the camera was last turned (0: not steering), how far off it was, and for how many
    /// ticks it hasn't come closer.
    last_steer: u64,
    /// Who the camera has been turned to, and for how many ticks.
    steered: Option<(ScriptHandle, u32)>,
    steer_error: f32,
    steer_stuck: u32,
    steer_failed: bool,
    /// The slot limit is still to be lifted (at start the player may not be there yet).
    slots_pending: bool,
    loadout_at: u64,
    stowed_since: Option<u64>,
    /// What the player carries, for which ped, and whether they were in a vehicle since.
    carry: logic::Carry,
    /// Worn weapons this mod made invisible.
    covered: Vec<ScriptHandle>,
    /// Guns put out of sight one by one.
    stow: logic::Stow,
    stick_was_down: bool,
    legend: logic::Legend,
    legend_at: u64,
    /// The model of each melee weapon that has been in the hand.
    held_models: Vec<(Weapon, u64)>,
    carry_of: usize,
    rode: bool,
    /// This mod lifted the slot limit, so it puts it back on unload.
    slots_lifted: bool,
    /// Weapons whose drop rule this mod switched off, so it can put it back.
    kept: Vec<u32>,
    kept_at: u64,
    /// The melee weapon last in hand, and one just put away (when).
    last_melee: Option<Weapon>,
    put_away: Option<(Weapon, u64)>,
    dropping: Option<Dropping>,
    reticle: Overlay,
    /// The gold mark on the legendary weapon's card in the wheel.
    badge: Overlay,
    badge_since: Option<u64>,
    badge_set: bool,
    arc: Overlay,
    /// What the reticle shows now: x, y, radius, colour.
    drawn: Option<(i32, i32, i32, i32)>,
    /// When seek was last seen running, and when its weapons were last listed.
    seek_seen: Option<u64>,
    seek_press: SeekPress,
    seek_listed: u64,
    /// Pickups already looked into, and what each is.
    seek_known: Vec<(ScriptHandle, Option<Find>)>,
    seek_finds: Vec<(ScriptHandle, Find)>,
    seek_marks: Overlay,
}

/// Whether the player is using seek; `None` if this build of the game isn't the known one.
fn seek_active() -> Option<bool> {
    // SAFETY: both instructions that write the byte are checked before it is read.
    unsafe {
        (engine::rd::<[u8; 7]>(link::game_addr(SEEK_CLEAR_RVA)) == SEEK_CLEAR_CODE
            && engine::rd::<[u8; 7]>(link::game_addr(SEEK_SET_RVA)) == SEEK_SET_CODE)
            .then(|| engine::rd::<u8>(link::game_addr(SEEK_ACTIVE_RVA)) == 1)
    }
}

/// What a pickup holds: its component names the item, at a place that isn't fixed.
/// The same search as VIper's `collectibles-highlighter` example.
fn look_into(g: &Game<'_>, pickup: &Object<'_>) -> Option<Find> {
    // SAFETY: a live pickup, listed in this same update; the lookup is the one VIper uses.
    let component = unsafe {
        let find: extern "C" fn(u32) -> usize = core::mem::transmute(link::game_addr(layout::PICKUP_COMPONENT.rva));
        find(engine::entity_id(pickup.entity().address()))
    };
    let region = (component != 0).then(|| sys::query(component)).flatten().filter(|r| r.readable())?;
    let end = (component + PICKUP_SCAN_BYTES).min(region.base + region.size);
    let mut best = None;
    for at in (component..end.saturating_sub(3)).step_by(4) {
        // SAFETY: inside the readable region.
        let hash = unsafe { engine::rd::<u32>(at) };
        if hash <= 0xFFFF || hash == u32::MAX {
            continue;
        }
        let Some(item) = g.item_info(Item::from_hash(hash)) else { continue };
        if item.is_weapon {
            return Some(Find::Weapon);
        }
        let find = if item.item == Item::CURRENCY_CASH { Some(Find::Cash) } else { logic::find_by_name(item.name.as_deref().unwrap_or("")) };
        best = best.or(find);
    }
    best
}

/// The rendered camera, half its vertical field of view as a tangent, and the screen's size.
fn view_of(g: &Game<'_>) -> (Vec3, Rotation, f32, (f32, f32)) {
    // SAFETY: inside the hook, on VIper's thread.
    let screen = unsafe { ui::ui_size() }
        .filter(|&(w, h)| w.is_finite() && h.is_finite() && w >= 320.0 && h >= 240.0)
        .unwrap_or((1920.0, 1080.0));
    let CameraView { position, rotation, fov } = g.rendered_camera();
    // `math::forward` is (-sin, cos).
    let half = math::forward(fov.clamp(5.0, 150.0).to_radians() * 0.5);
    (position, rotation, -half.x / half.y, screen)
}

fn object_of<'g>(g: &'g Game<'_>, h: ScriptHandle) -> Option<Object<'g>> {
    g.entity_from_handle(h).ok()?.as_object()
}

fn is_standing(ped: &Ped<'_>) -> bool {
    ped.is_alive() && ped.death_state() == Ok(DeathState::Alive)
}

fn can_target(ped: &Ped<'_>) -> bool {
    is_standing(ped) && matches!(ped.vehicle(), Ok(None))
}

/// Where to throw at a ped: the head, or about there on one whose skeleton can't be read. The body
/// of an animal whose skeleton names no head: anything higher would pass over it.
fn aim_point(ped: &Ped<'_>) -> Result<Vec3> {
    ped.head_position().or_else(|_| {
        let lift = if native_mesh::ped_skeleton(ped) == 0 { 0.65 } else { 0.0 };
        Ok(ped.position()? + Vec3::UP * lift)
    })
}

fn is_human(g: &Game<'_>, ped: &Ped<'_>) -> bool {
    let Ok(h) = ped.handle() else { return false };
    let mut a = Args::new();
    a.handle(h);
    // SAFETY: (Handle) -> bool.
    unsafe { g.call_by_hash(IS_PED_HUMAN, &a, 1) }.is_some_and(|r| r.bool())
}

/// The other protagonist, while they are around.
fn partner(g: &Game<'_>) -> Option<usize> {
    // SAFETY: () -> Handle.
    let h = unsafe { g.call_by_hash(GET_SECONDARY_PLAYER_PED, &Args::new(), 2) }?.handle();
    Some(g.entity_from_handle(h).ok()?.address())
}

fn set_collision(g: &Game<'_>, h: ScriptHandle, on: bool) {
    let mut a = Args::new();
    a.handle(h).bool(on).bool(false).bool(false);
    // SAFETY: (Handle, bool, bool, bool).
    let _ = unsafe { g.call_by_hash(SET_ENTITY_COLLISION, &a, 0) };
}

/// Puts a prop somewhere, turned to `axes` (right, forward, up) if given.
fn place(prop: &Object<'_>, at: Vec3, axes: Option<[Vec3; 3]>) -> Result<()> {
    if !at.is_finite() || axes.is_some_and(|a| a.iter().any(|v| !v.is_finite())) {
        return Err(Error::InvalidArgument("position must be finite"));
    }
    let known = link::game_addr(OBJECT_SET_POSITION_RVA);
    let object = prop.entity().address();
    // Fails for a prop that is gone.
    prop.position()?;
    // SAFETY: a live object; its setter is called only if it is the known one, with its first bytes
    // checked; the axes are the three float rows the setter reads along with the position.
    unsafe {
        let setter = engine::rd::<usize>(engine::rd::<usize>(object) + layout::VT_SET_POSITION as usize);
        if setter != known || engine::rd::<[u8; 16]>(known) != OBJECT_SET_POSITION_CODE {
            return prop.set_position(at);
        }
        if let Some(axes) = axes {
            for (row, v) in [layout::entity::RIGHT, layout::entity::FORWARD, layout::entity::UP].into_iter().zip(axes) {
                engine::wr(object + row, [v.x, v.y, v.z]);
            }
        }
        #[repr(C, align(16))]
        struct Float4([f32; 4]);
        let to = Float4([at.x, at.y, at.z, 0.0]);
        let set: extern "C" fn(usize, *const Float4, u8, u8, u8) = core::mem::transmute(setter);
        set(object, &to, 1, 1, 1);
    }
    Ok(())
}

/// Address and model of the weapon object in the player's right hand.
fn weapon_in_hand_object(me: &Ped<'_>) -> Option<(usize, Model)> {
    equipped_object(me, EQUIP_RIGHT_HAND).map(|(object, model, _)| (object, model))
}

/// The weapon object at a place of the player's body (a hand, or where weapons are worn), its model,
/// and which weapon it is.
fn equipped_object(me: &Ped<'_>, place: usize) -> Option<(usize, Model, u32)> {
    let ok = |p: usize| (0x10000..0x0000_8000_0000_0000).contains(&p) && p & 7 == 0;
    let ped = me.entity().address();
    if !me.is_alive() || !ok(ped) {
        return None;
    }
    let lookup = link::game_addr(EQUIP_COMPONENT_RVA);
    // SAFETY: the function's first bytes are checked before it is called; `ped` is live; every
    // pointer read is checked; the object handle's generation is checked against its pool.
    unsafe {
        if engine::rd::<[u8; 16]>(lookup) != EQUIP_COMPONENT_CODE {
            return None;
        }
        let equip_of: extern "C" fn(u32) -> usize = core::mem::transmute(lookup);
        let equip = equip_of(engine::rd::<u32>(ped + layout::entity::ID));
        if !ok(equip) {
            return None;
        }
        let record = engine::rd::<usize>(equip + place);
        if !ok(record) {
            return None;
        }
        let handle = engine::rd::<u32>(record + HAND_RECORD_OBJECT);
        let pool = engine::rd::<usize>(link::game_addr(layout::OBJECT_POOL));
        let slot = (handle & 0x1_FFFF) as usize;
        if slot == 0x1_FFFF || !ok(pool) {
            return None;
        }
        let (slots, flags) = (engine::rd::<usize>(pool), engine::rd::<usize>(pool + 40));
        if !ok(slots) || !ok(flags) {
            return None;
        }
        let flag = engine::rd::<u32>(flags + 4 * slot);
        if engine::rd::<u32>(pool + 48) & !flag != 0 || flag & 0x7FE_0000 != handle & 0xFFFE_0000 {
            return None;
        }
        let object = slots + engine::rd::<u32>(pool + 8) as usize * slot;
        let model = engine::model_of(object);
        (model != 0).then(|| (object, Model::from_hash(model), engine::rd::<u32>(record + HAND_RECORD_WEAPON)))
    }
}

/// Whether what the ped holds is of a kind: 1 melee, 2 guns, 4 thrown.
fn holds_kind(me: &Ped<'_>, kind: u32) -> bool {
    let Ok(h) = me.handle() else { return false };
    let mut a = Args::new();
    a.handle(h).u32(kind);
    // SAFETY: (Handle, i32 kinds) -> bool.
    unsafe { raw::call(&layout::IS_PED_ARMED, &a, 1) }.bool()
}

/// Whether a listed weapon is a melee one. Some, like the hunting knife, come without a group VIper
/// has a name for; those go by their own name.
fn is_melee(w: &WeaponModel) -> bool {
    w.group == "Melee" || w.group.is_empty() && logic::is_blade(&w.name)
}

/// Addresses of a loaded melee weapon's put-away rule: its own copy and the one it shares with its
/// kind. `None` for any other weapon, and in a game whose code doesn't read the rule there.
fn put_away_rule(hash: u32) -> Option<[usize; 2]> {
    let ok = |p: usize| (0x10000..0x0000_8000_0000_0000).contains(&p) && p & 7 == 0;
    // SAFETY: the code that reads the rule is checked first; the lookup is the one VIper uses, and
    // returns null or a weapon's info; every pointer read is checked.
    unsafe {
        if engine::rd::<[u8; 9]>(link::game_addr(PUT_AWAY_CHECK_RVA)) != PUT_AWAY_CHECK_CODE
            || engine::rd::<[u8; 12]>(link::game_addr(HAS_TRAIT_RVA)) != HAS_TRAIT_CODE
        {
            return None;
        }
        let find: extern "C" fn(u32) -> usize = core::mem::transmute(link::game_addr(layout::WEAPON_INFO_FIND.rva));
        let info = find(hash);
        if !ok(info) {
            return None;
        }
        let weapon = engine::rd::<usize>(info + layout::WEAPON_INFO_WEAPON);
        if !ok(weapon) {
            return None;
        }
        let data = engine::rd::<usize>(weapon + layout::WEAPON_INFO_DATA);
        (ok(data) && engine::rd::<u32>(data + layout::WEAPON_DATA_CARRY_KIND) == CARRY_KIND_MELEE)
            .then_some([info + WEAPON_INFO_PUT_AWAY, data + WEAPON_DATA_PUT_AWAY])
    }
}

/// Takes one `weapon` out of the player's inventory.
fn take_weapon(me: &Ped<'_>, weapon: Weapon) -> Result<()> {
    if !me.is_alive() {
        return Err(Error::EntityGone);
    }
    // SAFETY: a live ped, its own inventory and an item of it.
    unsafe {
        let inventory = engine::inventory(me.entity().address());
        if inventory == 0 {
            return Err(Error::NoInventory);
        }
        let item = engine::find_item(inventory, weapon.hash());
        if item == 0 {
            return Err(Error::NotFound);
        }
        if !engine::remove_item(inventory, item, layout::AMMO_SET_REASONS[0]) {
            return Err(Error::Refused("the inventory did not take the removal"));
        }
    }
    Ok(())
}

/// The weapon the game has just thrown: what was in the hand, or the nearest loose one like it.
fn released<'g>(
    g: &'g Game<'_>,
    me: &Ped<'_>,
    hand: ScriptHandle,
    model: u64,
    landed: &[Landed],
) -> Option<(Object<'g>, ScriptHandle)> {
    let here = me.position().ok()?;
    // SAFETY: live objects, listed or looked up in this same update.
    let same = |o: &Object<'_>| unsafe { engine::model_of(o.entity().address()) } == model;
    if let Some(o) = object_of(g, hand).filter(|o| same(o) && o.position().is_ok_and(|p| p.distance(here) < RELEASED_RADIUS)) {
        return Some((o, hand));
    }
    g.objects_near(here, RELEASED_RADIUS).into_iter().find_map(|o| {
        let h = o.handle().ok()?;
        (same(&o) && !landed.iter().any(|l| l.prop == h)).then_some((o, h))
    })
}

/// In an item: which store it belongs to, whether it is equipped, and whose it is.
const ITEM_PLACE: usize = 0x40;
const ITEM_MARK: usize = 0x58;
const ITEM_OWNER: usize = 0x5C;
const KEEP_LOADOUT_MS: u64 = 250;
/// How near a weapon like the one that came back is taken for the one that was dropped.
const COPY_RADIUS: f32 = 30.0;
const COPY_DEPTH: f32 = 150.0;
/// How long a weapon must have been put away before it is equipped again.
const STOWED_MS: u64 = 600;
const WHEEL: [Control; 2] = [Control::named("INPUT_OPEN_WHEEL_MENU"), Control::named("INPUT_SELECT_WEAPON")];

/// The player's items of this weapon that belong to their loadout, and whether each is equipped.
fn loadout_items(me: &Ped<'_>, weapon: Weapon) -> Vec<(usize, u32, bool)> {
    let Some(who) = me.model().ok().filter(|_| me.is_alive()).map(|m| logic::owner_of(m.hash())) else { return Vec::new() };
    // SAFETY: a live ped, its own inventory and the items in it.
    unsafe {
        let inventory = engine::inventory(me.entity().address());
        if inventory == 0 {
            return Vec::new();
        }
        let mut items: Vec<_> = engine::find_items(inventory, weapon.hash())
            .into_iter()
            .filter_map(|i| {
                let place = engine::rd::<u32>(i + ITEM_PLACE);
                logic::equipped(place, engine::rd(i + ITEM_MARK), engine::rd(i + ITEM_OWNER), who).map(|on| (i, place, on))
            })
            .collect();
        // A copy on the player goes before the one in the vehicle, as when the player takes it.
        items.sort_by_key(|i| i.1 == logic::IN_VEHICLE);
        items
    }
}

/// Marks a weapon that was put away as equipped, as the vehicle's loadout does. Returns whether it is.
fn equip_from_loadout(me: &Ped<'_>, weapon: Weapon) -> bool {
    let items = loadout_items(me, weapon);
    if items.iter().any(|i| i.2) {
        return true;
    }
    let (Some(&(item, ..)), Ok(model)) = (items.first(), me.model()) else { return false };
    // SAFETY: `loadout_items` returns live items of the player, whose mark it knows.
    unsafe { engine::wr(item + ITEM_MARK, logic::EQUIPPED | logic::owner_of(model.hash())) };
    true
}

/// The weapons of the player's loadout, equipped or not.
fn loadout(me: &Ped<'_>) -> Vec<Weapon> {
    engine::weapon_items().into_iter().map(|w| Weapon::from_hash(w.hash)).filter(|&w| !loadout_items(me, w).is_empty()).collect()
}

/// Where the weapons to keep equipped are stored, for each character.
fn keep_key(me: &Ped<'_>) -> Result<String> {
    Ok(format!("keep_equipped_{}", logic::owner_of(me.model()?.hash())))
}

/// Where the weapon that always comes back is stored, for each character.
fn legend_key(me: &Ped<'_>) -> Result<String> {
    Ok(format!("legendary_{}", logic::owner_of(me.model()?.hash())))
}

fn legend_of(g: &Game<'_>, me: &Ped<'_>) -> Option<Weapon> {
    let text = g.store().get(&legend_key(me).ok()?)?;
    logic::hashes(&text).first().map(|&h| Weapon::from_hash(h))
}

fn kept_equipped(g: &Game<'_>, me: &Ped<'_>) -> Vec<Weapon> {
    let text = keep_key(me).ok().and_then(|k| g.store().get(&k)).unwrap_or_default();
    logic::hashes(&text).into_iter().map(Weapon::from_hash).collect()
}

/// How many of a weapon the player carries.
fn carried(me: &Ped<'_>, weapon: Weapon) -> u32 {
    if !me.is_alive() {
        return 0;
    }
    // SAFETY: a live ped and its own inventory.
    unsafe {
        match engine::inventory(me.entity().address()) {
            0 => 0,
            inventory => engine::item_count(inventory, weapon.hash()),
        }
    }
}

/// Puts a weapon back: drawn if the hands are empty, else into the inventory only.
fn return_weapon(g: &Game<'_>, weapon: Weapon) -> Result<()> {
    let me = g.player()?;
    if me.weapon_in_hand()?.is_none() {
        // Things picked up on the spot (pipes, spades) are refused with a round in them.
        return me.give_weapon(weapon, 1).or_else(|_| me.give_weapon(weapon, 0));
    }
    // SAFETY: `player` returned a live ped; the inventory is its own.
    unsafe {
        let inventory = engine::inventory(me.entity().address());
        if inventory == 0 {
            return Err(Error::NoInventory);
        }
        if !engine::add_weapon_item(inventory, weapon.hash(), 1) && !engine::add_weapon_item(inventory, weapon.hash(), 0) {
            return Err(Error::Refused("the inventory did not take the weapon"));
        }
    }
    Ok(())
}

/// Where a throw leaves the thrower: beside the head, so low walls and railings are cleared.
fn release_point(me: &Ped<'_>, shoulder: bool, to: Vec3) -> Result<Vec3> {
    let head = aim_point(me)?;
    let side = if shoulder { math::basis_of(math::look_rotation(head, to))[0] * 0.25 } else { Vec3::ZERO };
    Ok(head + side + Vec3::UP * 0.1)
}

/// The first person between two points who is neither the thrower nor the target.
fn person_between<'g>(g: &'g Game<'_>, me: &Ped<'_>, from: Vec3, to: Vec3, target: ScriptHandle) -> Option<(Ped<'g>, Vec3)> {
    let hit = g.raycast(from, to, Hits::PEDS, Some(&me.entity())).ok()??;
    let ped = hit.entity?.as_ped()?;
    (ped.handle().ok()? != target && is_standing(&ped)).then_some((ped, hit.position))
}

/// Whether the player can see someone's head: nothing solid between it and both the camera and the
/// player's own head (the camera alone can look around a corner the player stands behind).
fn in_sight(g: &Game<'_>, me: &Ped<'_>, target: &Ped<'_>) -> bool {
    let (Ok(eyes), Ok(head)) = (aim_point(me), aim_point(target)) else { return false };
    let solid = Hits::MAP | Hits::OBJECTS | Hits::VEHICLES;
    [g.gameplay_camera().position, eyes].into_iter().all(|from| {
        let hit = g.raycast(from, head, solid, Some(&me.entity()));
        hit.is_ok_and(|hit| hit.is_none_or(|h| h.position.distance(head) < 0.5))
    })
}

/// The highest arc to the target's head with nothing in the way.
fn find_path(g: &Game<'_>, me: &Ped<'_>, target: &Ped<'_>) -> Option<Path> {
    const PARTS: usize = 4;
    let (to, handle) = (aim_point(target).ok()?, target.handle().ok()?);
    let solid = Hits::MAP | Hits::OBJECTS | Hits::VEHICLES;
    let clear = |a: Vec3, b: Vec3| {
        let wall = match g.raycast(a, b, solid, Some(&me.entity())) {
            Ok(hit) => hit.is_some_and(|h| h.position.distance(to) >= 0.5),
            Err(_) => true,
        };
        !wall && person_between(g, me, a, b, handle).is_none()
    };
    [true, false].into_iter().find_map(|shoulder| {
        let from = release_point(me, shoulder, to).ok()?;
        logic::ARC_HEIGHTS.into_iter().find_map(|height| {
            let parts = if height == 0.0 { 1 } else { PARTS };
            let at = |i: usize| logic::arc_point(from, to, height, i as f32 / parts as f32);
            (0..parts).all(|i| clear(at(i), at(i + 1))).then_some(Path { shoulder, height })
        })
    })
}

/// The aim and throw buttons.
struct Input {
    aim: bool,
    attack: bool,
    /// Read from the pad or mouse itself, so it still works while the game's own attack is blocked.
    direct: bool,
}

/// Aim is the left trigger or right mouse button and nothing else: with a melee weapon out the game
/// also aims its own throw on the attack button, so its own "is aiming" doesn't tell the two apart. The game's
/// controls are only asked when there is no pad to read (a pad only the runtime sees).
fn read_input(g: &Game<'_>) -> Input {
    let pad = pad::read_game_pad(g.now_ms());
    let mouse = |vk| win32::focused_window().is_some() && win32::async_key_down(vk);
    let pad_aim = pad.left_trigger > TRIGGER_DOWN;
    let mouse_aim = mouse(VK_RBUTTON);
    let ask = !pad.connected && !mouse_aim;
    Input {
        aim: pad_aim
            || mouse_aim
            || ask && (controls::pressed(g, controls::AIM) || controls::pressed(g, INTERACT_LOCKON)),
        attack: pad.right_trigger > TRIGGER_DOWN
            || mouse(VK_LBUTTON)
            || ask && (controls::pressed(g, controls::ATTACK) || controls::pressed(g, ATTACK_2)),
        direct: !ask,
    }
}

/// Keeps the game from using the attack button itself. Lasts until its next input update.
fn block_attack(g: &Game<'_>) {
    controls::disable_with_related(g, controls::ATTACK);
    for c in [ATTACK_2, MELEE_ATTACK, MELEE_ATTACK_LIGHT, MELEE_ATTACK_HEAVY, MELEE_ATTACK_ALTERNATE] {
        controls::disable(g, c);
    }
}

impl State {
    fn new() -> Self {
        Self {
            cfg: Config::DEFAULT,
            weapons: Vec::new(),
            weapons_at: 0,
            weapons_told: 0,
            noted_weapon: None,
            notes_left: NOTES,
            aim_was_down: false,
            ticks: 0,
            ticks_since: 0,
            lock: None,
            windup: None,
            thrown: None,
            landed: Vec::new(),
            victims: Vec::new(),
            leaving: None,
            hidden: None,
            last_scan: 0,
            attack_was_down: false,
            pressed_at: None,
            quick_throw: false,
            hinted: false,
            flick_ready: false,
            last_steer: 0,
            steered: None,
            steer_error: 0.0,
            steer_stuck: 0,
            steer_failed: false,
            slots_pending: false,
            loadout_at: 0,
            stowed_since: None,
            carry: logic::Carry::default(),
            covered: Vec::new(),
            stow: logic::Stow::default(),
            stick_was_down: false,
            legend: logic::Legend::default(),
            legend_at: 0,
            held_models: Vec::new(),
            carry_of: 0,
            rode: false,
            slots_lifted: false,
            kept: Vec::new(),
            kept_at: 0,
            last_melee: None,
            put_away: None,
            dropping: None,
            reticle: Overlay::new(RETICLE),
            badge: Overlay::new(RETICLE),
            badge_since: None,
            badge_set: false,
            arc: Overlay::new(ARC),
            drawn: None,
            seek_seen: None,
            seek_press: SeekPress::default(),
            seek_listed: 0,
            seek_known: Vec::new(),
            seek_finds: Vec::new(),
            seek_marks: Overlay::new(WEAPONS),
        }
    }

    /// The melee weapon the player could throw now (on foot, on their feet, nothing in the way), or
    /// why there is none.
    fn throwable(&self, g: &Game<'_>, me: &Ped<'_>) -> core::result::Result<Weapon, &'static str> {
        if !self.cfg.enabled {
            return Err("switched off in the menu");
        }
        if g.cutscene_active() {
            return Err("a cutscene is on");
        }
        if viper::host::any_menu_blocking() {
            return Err("a mod menu is open");
        }
        if !is_standing(me) {
            return Err("the player isn't on their feet");
        }
        if !matches!(me.vehicle(), Ok(None)) {
            return Err("the player is in a vehicle");
        }
        if self.leaving.is_some() {
            return Err("the last weapon is still leaving the hand");
        }
        let Ok(Some(held)) = me.weapon_in_hand() else { return Err("empty hands") };
        let melee = match self.weapons.iter().find(|w| w.weapon == held) {
            Some(w) if is_melee(w) => true,
            Some(w) if !w.group.is_empty() => false,
            // No known group: the game's own word.
            _ => holds_kind(me, 1) && !holds_kind(me, 2 | 4),
        };
        if melee { Ok(held) } else { Err("not a melee weapon") }
    }

    fn note(&mut self, line: core::fmt::Arguments<'_>) {
        if self.notes_left > 0 {
            self.notes_left -= 1;
            viper::log!("{line}");
        }
    }

    /// Reads the weapon list again when another weapon is drawn: the game fills it in over time.
    fn refresh_weapons(&mut self, g: &Game<'_>, me: &Ped<'_>) {
        let held = me.weapon_in_hand().ok().flatten();
        if held == self.noted_weapon || g.now_ms() < self.weapons_at + WEAPONS_RETRY_MS {
            return;
        }
        self.noted_weapon = held;
        let Some(h) = held else { return };
        self.weapons_at = g.now_ms();
        self.weapons = g.weapons();
        let (name, group) =
            self.weapons.iter().find(|w| w.weapon == h).map_or(Default::default(), |w| (w.name.clone(), w.group.clone()));
        let id = engine::weapon_items().into_iter().find(|w| w.hash == h.hash()).map_or(0, |w| w.group);
        let model = weapon_in_hand_object(me).is_some();
        let kinds = [1, 2, 4].map(|k| holds_kind(me, k));
        let melee = self.weapons.iter().filter(|w| is_melee(w)).count();
        let all = self.weapons.len();
        if self.weapons_told != melee {
            self.weapons_told = melee;
            let list: Vec<String> = self
                .weapons
                .iter()
                .filter(|w| is_melee(w))
                .map(|w| format!("{} ({})", w.name, if logic::is_blade(&w.name) { "sharp" } else { "blunt" }))
                .collect();
            self.note(format_args!("melee weapons: {}", list.join(", ")));
        }
        self.note(format_args!(
            "in hand: {name}, group {group:?} {id:#x}, melee/gun/thrown {kinds:?}, model found: {model}; {melee} of {all} weapons are melee"
        ));
    }

    /// After a throw: waits for the weapon to leave the hand, and undoes the hiding of its object
    /// once that is over.
    fn watch_hand(&mut self, g: &Game<'_>, me: &Ped<'_>) {
        let now = g.now_ms();
        let held = matches!(me.weapon_in_hand(), Ok(Some(_)));
        if self.leaving.is_some_and(|at| !held || now.saturating_sub(at) > LEAVING_MS) {
            self.leaving = None;
        }
        if self.leaving.is_none() && self.hidden.is_some_and(|(_, at)| held || now.saturating_sub(at) > LEAVING_MS) {
            self.unhide(g);
        }
    }

    fn unhide(&mut self, g: &Game<'_>) {
        if let Some(object) = self.hidden.take().and_then(|(h, _)| object_of(g, h)) {
            let _ = object.entity().reset_alpha();
        }
    }

    /// The left stick, clicked while the weapon wheel is open, puts the chosen gun out of sight. (The
    /// right one turns the page of the gun's stats there.)
    fn stow_from_wheel(&mut self, g: &Game<'_>) {
        let now = g.now_ms();
        let Some(me) = g.player().ok().filter(|me| me.is_alive()) else { return };
        let buttons = pad::read_game_pad(now).buttons;
        let down = buttons & pad::BTN_LEFT_THUMB != 0 && buttons & pad::BTN_RIGHT_THUMB == 0;
        let click = down && !core::mem::replace(&mut self.stick_was_down, down);
        let open = WHEEL.iter().any(|&c| controls::pressed(g, c) || controls::raw_value(g, c) > 0.5);
        let held = me.weapon_in_hand().ok().flatten();
        match self.stow.update(open, click, held.map(|w| w.hash()), now) {
            Some(logic::StowStep::Marked(on)) => {
                let _ = g.help_text(if on { "Fists: the gun you pick will be hidden." } else { "The gun you pick will be drawn." }, 2500);
            }
            Some(logic::StowStep::PutAway(hash)) => self.empty_hands(&me, hash),
            None => {}
        }
    }

    fn empty_hands(&mut self, me: &Ped<'_>, hash: u32) {
        let name = String::from(self.name_of(Weapon::from_hash(hash)));
        let done = me.holster_weapon();
        viper::log!("stow: {name} put out of sight: {done:?}");
    }

    /// Puts the gun in hand out of sight, for the key.
    fn stow_held(&mut self, g: &Game<'_>) -> Result<()> {
        let me = g.player()?;
        if let Some(w) = me.weapon_in_hand()? {
            self.stow.put_away(w.hash(), g.now_ms());
            self.empty_hands(&me, w.hash());
        }
        Ok(())
    }

    /// Makes the weapons worn on the body invisible, or shows them again. They stay on the wheel, and
    /// one that is drawn is seen.
    fn cover_guns(&mut self, g: &Game<'_>) {
        let me = g.player().ok().filter(|me| me.is_alive());
        let all = me.as_ref().is_some_and(|me| match self.cfg.hide_guns {
            HIDE_ALWAYS => true,
            HIDE_WITH_FISTS => me.weapon_in_hand().is_ok_and(|w| w.is_none()),
            _ => false,
        });
        let worn: Vec<ScriptHandle> = me.as_ref().map_or_else(Vec::new, |me| {
            EQUIP_WORN
                .iter()
                .filter_map(|&place| equipped_object(me, place))
                .filter(|&(_, _, weapon)| all || self.stow.is_away(weapon))
                // SAFETY: a live object, looked up in this same update.
                .map(|(object, ..)| ScriptHandle(unsafe { engine::script_handle(object) }))
                .collect()
        });
        for h in self.covered.iter().filter(|h| !worn.contains(h)) {
            if let Some(o) = object_of(g, *h) {
                let _ = o.entity().reset_alpha();
            }
        }
        for h in worn.iter().filter(|h| !self.covered.contains(h)) {
            let done = object_of(g, *h).map(|o| o.entity().set_alpha(0));
            viper::log!("hide guns: worn weapon hidden: {done:?}");
        }
        self.covered = worn;
    }

    fn name_of(&self, weapon: Weapon) -> &str {
        self.weapons.iter().find(|w| w.weapon == weapon).map_or("", |w| &w.name)
    }

    fn tick(&mut self, g: &Game<'_>) {
        let time = commands::game_timer(g);
        self.adopt_drop(g, time);
        self.fly(g, time);
        self.watch_landed(g, time);
        self.watch_victims(g);
        if self.slots_pending {
            self.lift_slot_limit(g);
        }
        self.keep_loadout(g);
        self.keep_legend(g);
        self.mark_legend(g);
        self.stow_from_wheel(g);
        self.cover_guns(g);
        self.keep_melee(g);
        self.mark_weapons(g);

        let quick = core::mem::take(&mut self.quick_throw);
        let Input { aim, attack, direct } = read_input(g);
        let pressed = attack && !self.attack_was_down;
        self.attack_was_down = attack;
        if pressed {
            self.pressed_at = Some(g.now_ms());
        }
        if !aim {
            self.pressed_at = None;
            self.steer_failed = false;
            self.steer_stuck = 0;
            self.flick_ready = false;
        }

        let me = g.player().ok();
        if let Some(me) = &me {
            self.refresh_weapons(g, me);
            self.watch_hand(g, me);
            self.watch_put_away(g, me);
        }
        self.ticks += 1;
        let watched = g.now_ms().saturating_sub(self.ticks_since);
        if watched >= 30_000 {
            if self.ticks_since != 0 {
                let rate = u64::from(self.ticks) * 1000 / watched;
                self.note(format_args!("{rate} updates a second"));
            }
            (self.ticks, self.ticks_since) = (0, g.now_ms());
        }
        if let (Some(w), Some(me)) = (self.windup, &me) {
            if let Some((hand, model, had)) = w.game.filter(|_| weapon_in_hand_object(me).is_none()) {
                // Out of the hand: thrown, unless the player put it away or lost it otherwise.
                let found = released(g, me, hand, model, &self.landed);
                if is_standing(me) && (found.is_some() || carried(me, w.weapon) < had) {
                    self.windup = None;
                    self.follow_game_throw(g, me, w, (hand, model), time);
                } else if g.now_ms() >= w.at {
                    self.windup = None;
                }
            }
        }
        let aimed = aim && !self.aim_was_down;
        self.aim_was_down = aim;
        let locked_before = self.lock.map(|l| l.ped);
        let weapon = me.as_ref().map_or(Err("no player"), |me| self.throwable(g, me));
        if let (true, Err(why)) = (aimed, weapon) {
            self.note(format_args!("aim: no lock, {why}"));
        }
        let (Some(me), Ok(weapon)) = (me, weapon) else {
            self.lock = None;
            self.windup = self.windup.filter(|w| w.game.is_some() && g.now_ms() < w.at);
            self.last_steer = 0;
            self.hide_marker(g);
            // The rest of the press that threw must not become a punch.
            if self.leaving.is_some() && direct {
                block_attack(g);
            }
            return;
        };

        if let Some(w) = self.windup {
            if g.now_ms() >= w.at {
                self.windup = None;
                self.lock = None;
                if w.weapon == weapon {
                    if w.game.is_some() {
                        self.note(format_args!("the game didn't throw within {GAME_THROW_MS} ms: thrown by the mod"));
                    }
                    if let Err(e) = self.throw(g, &me, w, time) {
                        viper::log!("throw failed, weapon kept: {e}");
                    }
                }
            }
        } else if self.thrown.is_some() || !(aim || quick) {
            self.lock = None;
        } else {
            if quick || g.now_ms() >= self.last_scan + SCAN_MS {
                self.last_scan = g.now_ms();
                self.lock = self.keep_lock(g, &me).or_else(|| self.find_target(g, &me));
            }
            if self.cfg.camera_lock {
                self.switch_target(g, &me);
            }
            if let Some(l) = self.lock.filter(|l| Some(l.ped) != locked_before) {
                let away = g.ped_from_handle(l.ped).and_then(|p| Some(p.position().ok()?.distance(me.position().ok()?)));
                self.note(format_args!("locked: {:.1} m away, clear {}, arc {}", away.unwrap_or(-1.0), l.clear, l.path.height));
            } else if aimed && self.lock.is_none() {
                let near = g.nearby_peds(RANGES[self.cfg.range]).map_or(0, |p| p.len());
                let fit = self.candidates(g).len();
                self.note(format_args!("aim: nobody to lock ({near} people near, {fit} could be thrown at)"));
            }
            let asked = quick || self.pressed_at.is_some_and(|at| g.now_ms().saturating_sub(at) <= PRESS_KEPT_MS);
            if let Some(lock) = self.lock.filter(|l| l.clear && asked) {
                self.pressed_at = None;
                // The attack button itself makes the game throw; a key bound to the mod doesn't.
                let game = if quick {
                    None
                } else {
                    weapon_in_hand_object(&me).map(|(object, model)| {
                        // SAFETY: the object was read from the hand just now.
                        (ScriptHandle(unsafe { engine::script_handle(object) }), model.hash(), carried(&me, weapon))
                    })
                };
                let now = g.now_ms();
                let wait = if game.is_some() { GAME_THROW_MS } else { RELEASE_MS };
                self.windup = Some(Windup { target: lock.ped, path: lock.path, weapon, at: now + wait, since: now, game });
            }
        }
        // With a clear throw the attack button is the game's own: it throws, with its animation. With
        // the way blocked it does nothing. Up close it stays a melee hit.
        if aim && direct && self.windup.is_none() && self.lock.is_some_and(|l| !l.near && !l.clear) {
            block_attack(g);
        }
        self.steer(g, aim);
        self.draw_marker(g);
    }

    /// Lifts the weapon slot limit once, unless another mod already has. VIper keeps it lifted
    /// across deaths and character changes.
    fn lift_slot_limit(&mut self, g: &Game<'_>) {
        let Ok(me) = g.player() else { return };
        match me.weapon_slot_limit() {
            Ok(true) if me.set_weapon_slot_limit(false).is_ok() => self.slots_lifted = true,
            Ok(false) => {}
            _ => return, // not ready: next tick
        }
        self.slots_pending = false;
    }

    /// Puts the game's own slot limit back. Takes no weapon away.
    fn restore_slot_limit(&mut self, g: &Game<'_>) -> Result<()> {
        self.slots_pending = false;
        g.player()?.set_weapon_slot_limit(true)?;
        self.slots_lifted = false;
        Ok(())
    }

    /// Equips weapons again that the game put away for another one, and those chosen in the menu.
    fn keep_loadout(&mut self, g: &Game<'_>) {
        let now = g.now_ms();
        if !self.cfg.extra_slots || now < self.loadout_at + KEEP_LOADOUT_MS {
            return;
        }
        self.loadout_at = now;
        let Ok(me) = g.player() else { return };
        if !me.is_alive() {
            return;
        }
        // Another ped (a loaded save, the other character) has weapons of its own.
        let ped = me.entity().address();
        if ped != self.carry_of {
            self.carry_of = ped;
            self.carry = logic::Carry::default();
            self.stowed_since = None;
        }
        if !matches!(me.vehicle(), Ok(None)) {
            self.rode = true;
            self.stowed_since = None;
            return;
        }
        // A weapon in the air is neither put away nor carried.
        if self.thrown.is_some() || self.windup.is_some() || self.leaving.is_some() || self.dropping.is_some() {
            return;
        }
        let (mut on, mut away, mut loose) = (Vec::new(), Vec::new(), Vec::new());
        for hash in engine::weapon_items().into_iter().map(|w| w.hash) {
            let items = loadout_items(&me, Weapon::from_hash(hash));
            if items.is_empty() {
                continue;
            }
            if items.iter().any(|i| i.2) { on.push(hash) } else { away.push(hash) }
            if items.iter().any(|i| i.1 == logic::ON_PLAYER) {
                loose.push(hash);
            }
        }
        let rode = core::mem::take(&mut self.rode);
        self.carry.see(on, &away, loose, rode);
        let mut back = self.carry.wanted().to_vec();
        for w in kept_equipped(g, &me).into_iter().map(|w| w.hash()) {
            if away.contains(&w) && !back.contains(&w) {
                back.push(w);
            }
        }
        let choosing = WHEEL.iter().any(|&c| controls::pressed(g, c) || controls::raw_value(g, c) > 0.5);
        if back.is_empty() || choosing {
            self.stowed_since = None;
            return;
        }
        if now.saturating_sub(*self.stowed_since.get_or_insert(now)) < STOWED_MS {
            return;
        }
        self.stowed_since = None;
        for hash in back {
            if !self.carry.again(hash, now) {
                continue;
            }
            let weapon = Weapon::from_hash(hash);
            let done = equip_from_loadout(&me, weapon);
            let name = String::from(self.name_of(weapon));
            self.note(format_args!("keep equipped: {name} {weapon} was put away, equipped again: {done}"));
            // Dropped, the game leaves it on the ground and still counts it as the player's.
            if done {
                self.clear_copies(g, weapon);
            }
        }
    }

    /// Gives the legendary weapon back when it is gone: thrown, dropped, taken or left in a vehicle.
    fn keep_legend(&mut self, g: &Game<'_>) {
        let now = g.now_ms();
        if now < self.legend_at + KEEP_LOADOUT_MS {
            return;
        }
        self.legend_at = now;
        let Ok(me) = g.player() else { return };
        if !me.is_alive() {
            return;
        }
        let Some(weapon) = legend_of(g, &me) else { return };
        let busy = self.thrown.is_some()
            || self.windup.is_some()
            || self.leaving.is_some()
            || self.dropping.is_some()
            || g.cutscene_active()
            || !matches!(me.vehicle(), Ok(None))
            || WHEEL.iter().any(|&c| controls::pressed(g, c) || controls::raw_value(g, c) > 0.5);
        let items = loadout_items(&me, weapon);
        // Any item of it counts, wherever the game keeps it: there must never be two.
        let has = if items.is_empty() {
            carried(&me, weapon) > 0 || me.has_weapon(weapon) != Ok(false)
        } else {
            items.iter().any(|i| i.2)
        };
        if !self.legend.update(weapon.hash(), has, busy, now) {
            return;
        }
        let name = String::from(self.name_of(weapon));
        if !items.is_empty() {
            let done = equip_from_loadout(&me, weapon);
            viper::log!("legendary: {name} was put away, equipped again: {done}");
            return;
        }
        let done = return_weapon(g, weapon);
        viper::log!("legendary: {name} was gone, given back: {done:?}");
        if done.is_ok() {
            self.clear_copies(g, weapon);
        }
    }

    /// While the weapon wheel is open with the legendary weapon in hand, marks its card in gold.
    fn mark_legend(&mut self, g: &Game<'_>) {
        let now = g.now_ms();
        let open = WHEEL.iter().any(|&c| controls::pressed(g, c) || controls::raw_value(g, c) > 0.5);
        let held = || {
            let me = g.player().ok().filter(|me| me.is_alive() && matches!(me.vehicle(), Ok(None)))?;
            let weapon = me.weapon_in_hand().ok()??;
            (legend_of(g, &me) == Some(weapon)).then_some(())
        };
        if !open || g.cutscene_active() || held().is_none() {
            self.badge_since = None;
            self.badge_set = false;
            self.badge.hide(g);
            return;
        }
        if now.saturating_sub(*self.badge_since.get_or_insert(now)) < WHEEL_SHOWN_MS || self.badge_set {
            return;
        }
        let screen = view_of(g).3;
        let scale = screen.1 / 1080.0;
        let Some(movie) = self.badge.show(g) else { return };
        let args = [
            MovieArg::Num(f64::from(screen.0 * 0.5 + LEGEND_BADGE.0 * scale)),
            MovieArg::Num(f64::from(screen.1 * 0.5 + LEGEND_BADGE.1 * scale)),
            MovieArg::Num(f64::from(scale)),
            MovieArg::Num(f64::from(LEGEND_BADGE_RADIUS)),
            MovieArg::Int(STYLE_CIRCLE_DOT),
            MovieArg::Int(COLOR_LEGEND),
        ];
        self.badge_set = movie.call(g, "root.configure", &args).is_ok();
    }

    /// A weapon that came back by itself still lies where it was dropped or thrown: removes that
    /// one, so that there is only ever one of it.
    fn clear_copies(&mut self, g: &Game<'_>, weapon: Weapon) {
        let mut spare: Vec<ScriptHandle> = Vec::new();
        self.landed.retain(|l| {
            if l.weapon == weapon {
                spare.push(l.prop);
            }
            l.weapon != weapon
        });
        let model = self.held_models.iter().find(|(w, _)| *w == weapon).map(|&(_, m)| m);
        let here = g.player().and_then(|me| me.position());
        if let (Some(model), Ok(here)) = (model, here) {
            for lying in g.pickups() {
                // SAFETY: a live object, listed in this same update.
                let same = unsafe { engine::model_of(lying.entity().address()) } == model;
                if same && lying.position().is_ok_and(|at| at.distance(here) < COPY_RADIUS) {
                    spare.extend(lying.handle().ok().filter(|h| !spare.contains(h)));
                }
            }
        }
        // What somebody holds isn't lying around.
        let held: Vec<usize> = g.peds().iter().filter_map(|p| Some(weapon_in_hand_object(p)?.0)).collect();
        let (mut gone, mut failed) = (0, 0);
        for h in spare {
            let Some(prop) = object_of(g, h).filter(|o| !held.contains(&o.entity().address())) else { continue };
            // Only what the mod made can be deleted. The game's own goes out of the world, where the
            // game clears it away itself.
            let done = prop.entity().delete().is_ok() || {
                set_collision(g, h, false);
                let _ = prop.entity().set_alpha(0);
                prop.position().and_then(|at| place(&prop, at - Vec3::UP * COPY_DEPTH, None)).is_ok()
            };
            if done { gone += 1 } else { failed += 1 }
        }
        if gone + failed > 0 {
            let name = String::from(self.name_of(weapon));
            viper::log!("{name} came back: {gone} left lying around removed, {failed} couldn't be");
        }
    }

    /// Remembers what the melee weapon in the hand looks like, to know it again on the ground.
    fn learn_model(&mut self, me: &Ped<'_>) {
        let Ok(Some(weapon)) = me.weapon_in_hand() else { return };
        if !holds_kind(me, CARRY_KIND_MELEE) {
            return;
        }
        let Some((object, _)) = weapon_in_hand_object(me) else { return };
        // SAFETY: the object in the hand of a live ped, looked up in this same update.
        let model = unsafe { engine::model_of(object) };
        match self.held_models.iter_mut().find(|(w, _)| *w == weapon) {
            Some(known) => known.1 = model,
            None => self.held_models.push((weapon, model)),
        }
    }

    /// Has the game put big melee weapons away instead of dropping them when another weapon is
    /// drawn. Weapon data is loaded as it is needed, so this looks again now and then.
    fn keep_melee(&mut self, g: &Game<'_>) {
        if !self.cfg.keep_melee || g.now_ms() < self.kept_at + KEEP_EVERY_MS {
            return;
        }
        self.kept_at = g.now_ms();
        let before = self.kept.len();
        for hash in engine::weapon_items().into_iter().map(|w| w.hash) {
            for at in put_away_rule(hash).into_iter().flatten() {
                // SAFETY: `put_away_rule` returns bytes of the weapon's loaded data.
                unsafe {
                    let rule = engine::rd::<u8>(at);
                    if rule & DROPPED_WHEN_PUT_AWAY != 0 {
                        engine::wr(at, rule & !DROPPED_WHEN_PUT_AWAY);
                        if !self.kept.contains(&hash) {
                            self.kept.push(hash);
                        }
                    }
                }
            }
        }
        if self.kept.len() != before {
            let total = self.kept.len();
            self.note(format_args!("{total} kinds of melee weapon are now put away instead of dropped"));
        }
    }

    /// Gives the weapons their own put-away rule back.
    fn restore_put_away(&mut self) {
        for hash in core::mem::take(&mut self.kept) {
            for at in put_away_rule(hash).into_iter().flatten() {
                // SAFETY: as in `keep_melee`.
                unsafe { engine::wr(at, engine::rd::<u8>(at) | DROPPED_WHEN_PUT_AWAY) };
            }
        }
        self.kept_at = 0;
    }

    /// Logs whether a melee weapon that was put away is still carried.
    fn watch_put_away(&mut self, g: &Game<'_>, me: &Ped<'_>) {
        self.learn_model(me);
        let now = g.now_ms();
        if let Some((weapon, _)) = self.put_away.filter(|&(_, at)| now.saturating_sub(at) > PUT_AWAY_MS) {
            self.put_away = None;
            let name = String::from(self.name_of(weapon));
            self.note(format_args!("put away: {name}, still carried: {}", carried(me, weapon)));
        }
        let held = me.weapon_in_hand().ok().flatten();
        if held == self.last_melee {
            return;
        }
        // One that was thrown wasn't put away.
        let threw = self.thrown.is_some() || self.windup.is_some() || self.leaving.is_some() || self.dropping.is_some();
        if let Some(weapon) = self.last_melee.filter(|_| !threw) {
            self.put_away = Some((weapon, now));
        }
        self.last_melee = held.filter(|_| holds_kind(me, 1) && !holds_kind(me, 2 | 4));
    }

    /// Draws the next melee weapon the player carries (the first, with none in hand).
    fn next_melee(&self, g: &Game<'_>) -> Result<()> {
        let me = g.player()?;
        let held = me.weapon_in_hand()?;
        let owned: Vec<&WeaponModel> = self
            .weapons
            .iter()
            .filter(|w| is_melee(w) && me.has_weapon(w.weapon).unwrap_or(false))
            .collect();
        let next = match owned.iter().position(|w| Some(w.weapon) == held) {
            Some(i) => owned.get((i + 1) % owned.len()),
            None => owned.first(),
        };
        match next {
            Some(w) if Some(w.weapon) != held => me.select_weapon(w.weapon),
            Some(_) => g.notify("No other melee weapon carried"),
            None => g.notify("No melee weapon carried"),
        }
    }

    /// Everyone near who can be thrown at, with their body and head, and whether they are human.
    fn candidates(&self, g: &Game<'_>) -> Vec<(ScriptHandle, Vec3, Vec3, bool)> {
        let partner = if self.cfg.protect_partner { partner(g) } else { None };
        let mut out = Vec::new();
        for ped in g.nearby_peds(RANGES[self.cfg.range]).unwrap_or_default() {
            let (Ok(body), Ok(head), Ok(handle)) = (ped.position(), aim_point(&ped), ped.handle()) else { continue };
            if partner == Some(ped.entity().address()) || !can_target(&ped) {
                continue;
            }
            let human = is_human(g, &ped);
            if human || self.cfg.animals {
                out.push((handle, body, head, human));
            }
        }
        out
    }

    /// The current lock, brought up to date: it holds until aim is released, the target is down,
    /// gets away, or stays out of sight.
    fn keep_lock(&self, g: &Game<'_>, me: &Ped<'_>) -> Option<Lock> {
        let mut l = self.lock?;
        let ped = g.ped_from_handle(l.ped).filter(can_target)?;
        let distance = me.position().ok()?.distance(ped.position().ok()?);
        if distance > RANGES[self.cfg.range] * KEEP_RANGE {
            return None;
        }
        let path = find_path(g, me, &ped);
        if let Some(path) = path {
            l.path = path;
        }
        if path.is_some() || in_sight(g, me, &ped) {
            l.seen = g.now_ms();
        } else if g.now_ms().saturating_sub(l.seen) > LOST_MS {
            return None;
        }
        l.near = distance < MIN_RANGE;
        l.clear = path.is_some() && !l.near;
        Some(l)
    }

    /// A new target: the best in the lock cone with a clear throw, else the best one in
    /// plain sight. Never someone behind a wall.
    fn find_target(&self, g: &Game<'_>, me: &Ped<'_>) -> Option<Lock> {
        let view = g.gameplay_camera();
        let (range, cone) = (RANGES[self.cfg.range], CONES[self.cfg.cone].0);
        let here = me.position().ok()?;

        let mut found: Vec<(f32, ScriptHandle)> = Vec::new();
        for (handle, body, head, human) in self.candidates(g) {
            let distance = here.distance(body);
            if distance < MIN_RANGE {
                continue;
            }
            // Looking at the chest counts as much as looking at the head.
            let off = [head, (head + body) * 0.5, body]
                .into_iter()
                .map(|p| {
                    let to = math::look_rotation(view.position, p);
                    logic::off_axis(math::wrap_angle(to.yaw - view.rotation.yaw), to.pitch - view.rotation.pitch)
                })
                .fold(f32::MAX, f32::min);
            if let Some(score) = logic::score(off, cone, distance, range) {
                found.push((if human { score } else { score + logic::ANIMAL_WEIGHT }, handle));
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));

        let path = |h| find_path(g, me, &g.ped_from_handle(h)?);
        let clear = found.iter().take(MAX_PROBES).find_map(|&(_, h)| Some((h, path(h)?)));
        let (ped, path) = match clear {
            Some((h, path)) => (h, Some(path)),
            None => {
                let seen = |h| g.ped_from_handle(h).is_some_and(|p| in_sight(g, me, &p));
                (found.iter().take(MAX_PROBES).find(|f| seen(f.1))?.1, None)
            }
        };
        Some(Lock::new(ped, path, g.now_ms()))
    }

    /// A flick of the look stick moves the lock to the next person on that side.
    fn switch_target(&mut self, g: &Game<'_>, me: &Ped<'_>) {
        let stick = controls::value(g, controls::LOOK_LR);
        if stick.abs() < FLICK_REST {
            self.flick_ready = true;
        }
        let Some(lock) = self.lock.filter(|_| self.flick_ready && stick.abs() > FLICK) else { return };
        self.flick_ready = false;
        let Ok(here) = me.position() else { return };
        let view = g.gameplay_camera();
        let mut others = self.candidates(g);
        let path = |h| find_path(g, me, &g.ped_from_handle(h)?);
        others.retain(|&(h, body, ..)| h != lock.ped && here.distance(body) >= MIN_RANGE && path(h).is_some());
        let angle = |head| math::wrap_angle(math::look_rotation(view.position, head).yaw - view.rotation.yaw);
        if let Some(i) = logic::beside(others.iter().map(|o| angle(o.2)), stick > 0.0) {
            self.lock = Some(Lock::new(others[i].0, path(others[i].0), g.now_ms()));
        }
    }

    /// Turns the gameplay camera onto the locked target's head and holds it there.
    fn steer(&mut self, g: &Game<'_>, aim: bool) {
        let on = aim && self.cfg.camera_lock && !self.steer_failed && !g.cameras_rendering();
        let head = self.lock.filter(|_| on).and_then(|l| aim_point(&g.ped_from_handle(l.ped)?).ok());
        let (Some(head), Some(lock)) = (head, self.lock) else {
            self.last_steer = 0;
            self.steered = None;
            return;
        };
        let now = g.now_ms();
        let dt = now.saturating_sub(self.last_steer) as f32 / 1000.0;
        self.last_steer = now;
        // Snaps to a new target in one go, waits a tick for the view to show it, then follows.
        let ticks = self.steered.filter(|s| s.0 == lock.ped).map_or(0, |s| s.1);
        self.steered = Some((lock.ped, ticks.saturating_add(1)));
        if ticks == 1 {
            return;
        }
        let first = ticks == 0;
        let turn = |error| if first { error } else { logic::turn(error, dt) };

        let view = g.gameplay_camera();
        let want = math::look_rotation(view.position, head);
        let yaw = math::wrap_angle(want.yaw - view.rotation.yaw);
        let pitch = want.pitch - view.rotation.pitch;
        if first || ticks == 10 {
            self.note(format_args!("camera, tick {ticks}: {yaw:.3} rad to the side, {pitch:.3} up from the head"));
        }
        // SAFETY: () -> f32, both.
        let (heading_now, pitch_now) = unsafe {
            let none = Args::new();
            (g.call_by_hash(GET_CAM_RELATIVE_HEADING, &none, 1), g.call_by_hash(GET_CAM_RELATIVE_PITCH, &none, 1))
        };
        let (Some(heading_now), Some(pitch_now)) = (heading_now, pitch_now) else {
            self.steer_failed = true;
            viper::log!("no camera lock: the game has no command for it");
            return;
        };
        let heading = math::wrap_angle(heading_now.f32() + turn(yaw));
        let pitch = (pitch_now.f32() + turn(pitch)).clamp(-1.3, 1.3);
        if !(heading.is_finite() && pitch.is_finite()) {
            return;
        }

        // A camera that doesn't come round (another mod or a scene holds it) is left alone.
        let off = yaw.abs();
        self.steer_stuck = if !first && off > 0.15 && off >= self.steer_error * 0.98 { self.steer_stuck + 1 } else { 0 };
        self.steer_error = off;
        if self.steer_stuck > STEER_TRIES {
            self.steer_failed = true;
            viper::log!("camera lock off until aim is released: the camera doesn't follow ({off} rad off)");
            return;
        }
        let mut a = Args::new();
        a.f32(heading).f32(pitch).f32(0.0);
        // SAFETY: (f32 heading, f32 pitch, f32 smoothing; 0 is at once), radians, relative to the
        // player. Read from the command's code in 1.0.2.1.
        if unsafe { g.call_by_hash(SET_CAM_RELATIVE_HEADING_AND_PITCH, &a, 0) }.is_none() {
            self.steer_failed = true;
            viper::log!("no camera lock: the game has no command for it");
        }
    }

    fn throw(&mut self, g: &Game<'_>, me: &Ped<'_>, w: Windup, time: u32) -> Result<()> {
        let target = g.ped_from_handle(w.target).ok_or(Error::EntityGone)?;
        let goal = aim_point(&target)?;
        let (in_hand, model) = weapon_in_hand_object(me).ok_or(Error::Refused("no weapon model in the hand"))?;
        let from = release_point(me, w.path.shoulder, goal)?;
        let heading = me.heading()?;

        // The prop first: if anything is refused, the player still has the weapon.
        let prop = g.spawn_object(model, from, heading)?;
        let old = g.pickups().iter().filter_map(|o| o.handle().ok()).collect();
        let had = carried(me, w.weapon);
        // The game's own drop: what it leaves can be picked up again and has its textures.
        let handle = match prop.handle().and_then(|h| me.drop_weapon().map(|()| h)) {
            Ok(h) => h,
            Err(e) => {
                let _ = prop.entity().delete();
                return Err(e);
            }
        };
        self.dropping =
            Some(Dropping { stand_in: handle, weapon: w.weapon, model: model.hash(), from, old, had, since: g.now_ms() });
        // The game takes a moment to empty the hand: what is in it goes out of sight now.
        self.unhide(g);
        self.leaving = Some(g.now_ms());
        // SAFETY: the object was live above, in this same update.
        let in_hand = ScriptHandle(unsafe { engine::script_handle(in_hand) });
        if object_of(g, in_hand).is_some_and(|o| o.entity().set_alpha(0).is_ok()) {
            self.hidden = Some((in_hand, g.now_ms()));
        }
        set_collision(g, handle, false);
        self.note(format_args!("thrown at a head {:.1} m away, {:.1} m up", from.distance(goal), goal.z - from.z));
        self.thrown = Some(Thrown {
            prop: handle,
            real: false,
            wanted: None,
            weapon: w.weapon,
            target: w.target,
            from,
            goal,
            path: Flight::new(from, goal, w.path.height, SPEEDS[self.cfg.speed].0),
            refused: false,
            started: time,
            last: time,
        });
        Ok(())
    }

    /// The game threw the weapon: from here on the mod guides it to the head.
    fn follow_game_throw(&mut self, g: &Game<'_>, me: &Ped<'_>, w: Windup, wanted: (ScriptHandle, u64), time: u32) {
        self.lock = None;
        self.leaving = Some(g.now_ms());
        let goal = g.ped_from_handle(w.target).and_then(|p| aim_point(&p).ok()).or_else(|| Some(me.ahead(8.0).ok()? + Vec3::UP * 0.6));
        let Some(goal) = goal else { return };
        let found = released(g, me, wanted.0, wanted.1, &self.landed);
        let at = found.as_ref().and_then(|(o, _)| o.position().ok());
        let Some(from) = at.or_else(|| release_point(me, w.path.shoulder, goal).ok()) else { return };
        if let Some((_, h)) = &found {
            set_collision(g, *h, false);
        }
        self.note(format_args!(
            "the game threw it after {} ms, a head {:.1} m away; its object found: {}",
            g.now_ms().saturating_sub(w.since),
            from.distance(goal),
            found.is_some()
        ));
        self.thrown = Some(Thrown {
            prop: found.as_ref().map_or(wanted.0, |f| f.1),
            real: true,
            wanted: found.is_none().then_some(wanted),
            weapon: w.weapon,
            target: w.target,
            from,
            goal,
            path: Flight::new(from, goal, w.path.height, SPEEDS[self.cfg.speed].0),
            refused: false,
            started: time,
            last: time,
        });
    }

    /// Swaps the stand-in for the weapon the game dropped, as soon as that exists.
    fn adopt_drop(&mut self, g: &Game<'_>, time: u32) {
        let Some(d) = self.dropping.take() else { return };
        let age = g.now_ms().saturating_sub(d.since);
        let found = g.pickups().into_iter().find_map(|o| {
            let h = o.handle().ok()?;
            let near = o.position().ok()?.distance(d.from) < DROP_RADIUS;
            // SAFETY: a live object, listed in this same update.
            let same = unsafe { engine::model_of(o.entity().address()) } == d.model;
            (near && same && !d.old.contains(&h)).then_some((o, h))
        });
        let Some((pickup, handle)) = found else {
            if age <= DROP_MS {
                self.dropping = Some(d);
                return;
            }
            // No pickup: the stand-in stays, and walking over it gives the weapon back.
            let left = g.player().map_or(0, |me| carried(&me, d.weapon));
            viper::log!("the game left no pickup for the thrown weapon (carried {} -> {left})", d.had);
            if left > 0 && left >= d.had {
                if let Err(e) = g.player().and_then(|me| take_weapon(&me, d.weapon)) {
                    viper::log!("couldn't take the thrown weapon out of the inventory: {e}");
                }
            }
            return;
        };
        // It may be the very object that was hidden in the hand.
        self.unhide(g);
        let _ = pickup.entity().reset_alpha();
        let mut moved = false;
        if let Some(t) = self.thrown.as_mut().filter(|t| t.prop == d.stand_in) {
            set_collision(g, handle, false);
            moved = place(&pickup, t.path.pos, None).is_ok();
            t.prop = handle;
            t.real = true;
        } else if let Some(l) = self.landed.iter_mut().find(|l| l.prop == d.stand_in) {
            moved = place(&pickup, l.at + Vec3::UP * 0.1, None).is_ok();
            let _ = pickup.activate_physics();
            *l = Landed { prop: handle, real: true, weapon: l.weapon, at: l.at, dropped: l.at, since: time, settled: false, retry_at: time };
        }
        if let Some(o) = object_of(g, d.stand_in) {
            let _ = o.entity().delete();
        }
        self.note(format_args!("the game's own dropped weapon took over after {age} ms; moved: {moved}"));
    }

    /// Moves the weapon in the air along its path.
    fn fly(&mut self, g: &Game<'_>, time: u32) {
        let Some(mut t) = self.thrown.take() else { return };
        if let (Some((hand, model)), Ok(me)) = (t.wanted, g.player()) {
            if let Some((_, h)) = released(g, &me, hand, model, &self.landed) {
                set_collision(g, h, false);
                t.prop = h;
                t.wanted = None;
            }
        }
        // Without its object the throw still counts.
        let prop = if t.wanted.is_some() { None } else { object_of(g, t.prop) };
        if prop.is_none() && !t.real {
            viper::log!("the thrown weapon's prop disappeared");
            if self.dropping.is_none() {
                self.give_back(g, t.weapon);
            }
            return;
        }
        let own = prop.as_ref().map(|p| p.entity());
        let dt = (time.wrapping_sub(t.last) as f32 / 1000.0).min(0.1);
        if dt <= 0.0 {
            self.thrown = Some(t); // paused
            return;
        }
        t.last = time;

        // A target that is gone or already down: carry on to where they were.
        let target = g.ped_from_handle(t.target).filter(is_standing);
        if let Some(p) = target.as_ref().and_then(|p| aim_point(p).ok()) {
            t.goal = p;
        }
        let before = t.path.pos;
        let step = t.path.step(t.goal, dt);
        let after = t.path.pos;
        let velocity = (after - before) * (1.0 / dt);

        let solid = Hits::MAP | Hits::OBJECTS | Hits::VEHICLES;
        let wall = g.raycast(before, after, solid, own.as_ref()).ok().flatten();
        // What touches the thrower's hand or the target isn't in the way.
        let wall = wall.filter(|h| h.position.distance(t.from) > 0.6 && h.position.distance(t.goal) > 0.5);
        let person = match (&wall, g.player()) {
            (None, Ok(me)) => person_between(g, &me, before, after, t.target),
            _ => None,
        };
        if let Some((other, at)) = person {
            // Someone stepped in the way: they take it.
            self.note(format_args!("hit someone in the way, {:.1} m short", at.distance(t.goal)));
            let spare = self.cfg.protect_partner && partner(g) == Some(other.entity().address());
            if !spare {
                if let Err(e) = self.hit(g, &other, t.weapon, velocity, BONE_CHEST) {
                    viper::log!("the hit was refused: {e}");
                }
            }
            self.land(g, prop.as_ref(), &t, at, Vec3::UP, time);
        } else if let Some(hit) = wall {
            self.note(format_args!("stopped by something solid, {:.1} m short", hit.position.distance(t.goal)));
            self.land(g, prop.as_ref(), &t, hit.position + hit.normal * 0.1, hit.normal * 1.5, time);
        } else if step == Step::Arrived {
            match &target {
                Some(target) => {
                    let health = target.health().unwrap_or(-1);
                    let headless = target.head_position().is_err();
                    match self.hit(g, target, t.weapon, velocity, if headless { BONE_NONE } else { BONE_HEAD }) {
                        Ok(()) => {
                            let left = target.health().unwrap_or(-1);
                            self.note(format_args!("hit the {}: health {health} -> {left}", if headless { "body" } else { "head" }));
                        }
                        Err(e) => viper::log!("the hit was refused: {e}"),
                    }
                }
                None => self.note(format_args!("arrived, but the target was already down")),
            }
            let speed = velocity.length().max(1.0);
            self.land(g, prop.as_ref(), &t, after, velocity * (-1.2 / speed) + Vec3::UP, time);
        } else if time.wrapping_sub(t.started) > FLIGHT_TIMEOUT_MS {
            self.land(g, prop.as_ref(), &t, after, Vec3::ZERO, time);
        } else {
            // End over end, so that it arrives point first.
            let [right, ahead, up] = math::basis_of(math::look_rotation(before, after));
            let turn = math::forward(after.distance(t.goal) / SPEEDS[self.cfg.speed].0 * SPIN);
            let (sin, cos) = (-turn.x, turn.y);
            let axes = [right, ahead * sin - up * cos, ahead * cos + up * sin];
            if let Some(prop) = &prop {
                if let (Err(e), false) = (place(prop, after, Some(axes)), t.refused) {
                    t.refused = true;
                    viper::log!("the thrown weapon can't be moved: {e}");
                }
                // Keeps it moving on the frames between two ticks.
                let _ = prop.set_velocity(velocity);
            }
            self.thrown = Some(t);
        }
    }

    /// The weapon reaches someone: sharp ones kill, blunt ones knock out. Animals always die: waking
    /// up again is made for people.
    fn hit(&mut self, g: &Game<'_>, target: &Ped<'_>, weapon: Weapon, velocity: Vec3, bone: u32) -> Result<()> {
        let lethal = match self.cfg.impact {
            0 => logic::is_blade(self.name_of(weapon)),
            i => i == 1,
        } || !is_human(g, target);
        let ped = target.handle()?;
        let damage = target.health()?.max(1).saturating_mul(4).saturating_add(500);
        let mut a = Args::new();
        a.handle(ped).i32(damage).u32(bone).handle(g.player()?.handle()?).bool(false).u32(weapon.hash());
        // SAFETY: (Handle ped, i32 damage, u32 bone id, Handle source, bool, u32 weapon). With no
        // bone (-1) the game takes the pelvis.
        unsafe { raw::call(&layout::APPLY_DAMAGE_TO_PED, &a, 0) };
        let push = velocity * (90.0 / velocity.length().max(1.0));
        let _ = target.apply_force(Force::Impulse, push, Vec3::UP * 0.5, false);
        self.victims.retain(|v| v.ped != ped);
        self.victims.push(Victim { ped, lethal, since: g.now_ms(), next: g.now_ms() + FINISH_EVERY_MS, down: false });
        Ok(())
    }

    /// Damage alone leaves people wounded on the ground (the game's downed state): finishes those,
    /// and wakes the knocked out ones when their time is up.
    fn watch_victims(&mut self, g: &Game<'_>) {
        let now = g.now_ms();
        let mut victims = core::mem::take(&mut self.victims);
        victims.retain_mut(|v| {
            let Some(ped) = g.ped_from_handle(v.ped) else { return false };
            let Ok(state) = ped.death_state() else { return false };
            let age = now.saturating_sub(v.since);
            if state.is_dead() {
                if !v.down {
                    v.down = true;
                    self.note(format_args!("{} after {age} ms", if v.lethal { "killed" } else { "knocked out" }));
                }
                if v.lethal {
                    return false;
                }
                if age < KNOCKOUT_MS {
                    return true;
                }
                let woke = ped.resurrect();
                self.note(format_args!("the knocked out person wakes up: {woke:?}"));
                return false;
            }
            if v.down {
                return false; // something else brought them back
            }
            if age > FINISH_MS {
                self.note(format_args!("still {state:?} after {age} ms, health {}", ped.health().unwrap_or(-1)));
                return false;
            }
            if now >= v.next {
                v.next = now + FINISH_EVERY_MS;
                if let Ok(me) = g.player().and_then(|me| me.handle()) {
                    let mut a = Args::new();
                    a.handle(v.ped).i32(0).handle(me).bool(false).bool(true);
                    // SAFETY: (Handle entity, i32 health, Handle source, bool, bool as_damage).
                    unsafe { raw::call(&layout::SET_ENTITY_HEALTH, &a, 0) };
                }
            }
            true
        });
        self.victims = victims;
    }

    /// Hands the prop to the game's physics where the throw ended.
    fn land(&mut self, g: &Game<'_>, prop: Option<&Object<'_>>, t: &Thrown, at: Vec3, velocity: Vec3, time: u32) {
        let Some(prop) = prop else {
            self.note(format_args!("the weapon's object was never found: it lies where the game threw it"));
            return;
        };
        // Where it really is: shows whether it flew.
        let short = prop.position().map_or(-1.0, |p| p.distance(at));
        let placed = place(prop, at, None).is_ok();
        let far = prop.position().map_or(-1.0, |p| p.distance(t.from));
        self.note(format_args!("the weapon was {short:.1} m from there; placed: {placed}, now {far:.1} m from the hand"));
        set_collision(g, t.prop, true);
        let _ = prop.activate_physics();
        let _ = prop.set_velocity(velocity);
        if self.landed.len() >= MAX_LANDED {
            self.landed.remove(0);
        }
        self.landed.push(Landed { prop: t.prop, real: t.real, weapon: t.weapon, at, dropped: at, since: time, settled: false, retry_at: time });
    }

    fn watch_landed(&mut self, g: &Game<'_>, time: u32) {
        if self.landed.is_empty() {
            return;
        }
        let Ok(me) = g.player() else { return };
        let Ok(here) = me.position() else { return };
        let on_foot = is_standing(&me) && matches!(me.vehicle(), Ok(None));

        let pending = self.dropping.as_ref().map(|d| d.stand_in);
        let mut landed = core::mem::take(&mut self.landed);
        landed.retain_mut(|l| {
            // Far away the game may clear a prop; the weapon is still remembered where it lay.
            let prop = object_of(g, l.prop);
            if prop.is_none() && l.real {
                viper::log!("a thrown weapon was picked up, or cleared away by the game ({:.1} m away)", here.distance(l.at));
                return false;
            }
            if let Some(p) = prop.as_ref().and_then(|p| p.position().ok()) {
                l.at = p;
            }
            let age = time.wrapping_sub(l.since);
            let still = age > STILL_MS && l.at.distance(l.dropped) < 0.03;
            if let (false, true, Some(prop)) = (l.settled, still || age > SETTLE_MS, &prop) {
                l.settled = true;
                // A prop whose physics never woke hangs where it was left: put it on the ground.
                let down = l.at - Vec3::UP * 50.0;
                let ground = g.raycast(l.at, down, Hits::MAP | Hits::OBJECTS | Hits::VEHICLES, Some(&prop.entity()));
                if let Ok(Some(ground)) = ground {
                    if l.at.z - ground.position.z > 0.4 {
                        // On its side.
                        let flat = [Vec3::UP, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
                        let _ = place(prop, ground.position + Vec3::UP * 0.03, Some(flat));
                    }
                }
            }
            if l.real || pending == Some(l.prop) {
                return true; // the game's own prompt does the rest
            }
            let due = time.wrapping_sub(l.retry_at) as i32 >= 0;
            if !(on_foot && due && age > PICKUP_AFTER_MS && here.distance(l.at) < PICKUP_RADIUS) {
                return true;
            }
            match return_weapon(g, l.weapon) {
                Ok(()) => {
                    if let Some(prop) = &prop {
                        let _ = prop.entity().delete();
                    }
                    false
                }
                Err(e) => {
                    // SAFETY: `player` returned a live ped.
                    let fits = unsafe { engine::can_take_weapon(me.entity().address(), l.weapon.hash()) };
                    viper::log!("couldn't pick the weapon up: {e} (carried {}, fits: {fits})", carried(&me, l.weapon));
                    l.retry_at = time.wrapping_add(PICKUP_RETRY_MS);
                    true
                }
            }
        });
        self.landed = landed;
    }

    fn give_back(&self, g: &Game<'_>, weapon: Weapon) {
        if let Err(e) = return_weapon(g, weapon) {
            viper::log!("couldn't give {} back: {e}", self.name_of(weapon));
        }
    }

    /// The circle around the locked target's head.
    fn draw_marker(&mut self, g: &Game<'_>) {
        let lock = self.lock.filter(|_| self.cfg.marker);
        let place = lock.and_then(|l| Some((l, aim_point(&g.ped_from_handle(l.ped)?).ok()?)));
        let Some((lock, at)) = place else {
            self.hide_marker(g);
            return;
        };
        let (position, rotation, tan, screen) = view_of(g);
        let Some((x, y, depth)) = logic::project(position, math::basis_of(rotation), tan, screen, at) else {
            self.hide_marker(g);
            return;
        };
        self.draw_arc(g, at, &lock, (position, rotation, tan, screen));
        if !self.reticle.on {
            self.drawn = None;
        }
        let Some(movie) = self.reticle.show(g) else { return };
        // Closes in on the head when the lock is new.
        let fresh = 1.0 - (g.now_ms().saturating_sub(lock.since) as f32 / CLOSE_IN_MS).min(1.0);
        let fit = (HEAD_RADIUS * 540.0 / (depth * tan)).clamp(RADIUS_LIMITS.0, RADIUS_LIMITS.1);
        let radius = fit * (1.0 + 0.8 * fresh);
        let color = if lock.clear { COLOR_CLEAR } else { COLOR_BLOCKED };
        // The movie redraws itself on every call, so it is only told about visible changes.
        let drawn = (x as i32, y as i32, radius as i32, color);
        if self.drawn != Some(drawn) {
            let args = [
                MovieArg::Num(f64::from(drawn.0)),
                MovieArg::Num(f64::from(drawn.1)),
                MovieArg::Num(f64::from(screen.1 / 1080.0)),
                MovieArg::Num(f64::from(drawn.2)),
                MovieArg::Int(STYLE_CIRCLE_DOT),
                MovieArg::Int(color),
            ];
            let shown = movie.call(g, "root.configure", &args).is_ok();
            if shown {
                self.drawn = Some(drawn);
            }
        }
        if lock.clear && !self.hinted {
            self.hinted = true;
            let _ = g.help_text("Target locked. Right trigger to throw.", 4000);
        }
    }

    /// The path the weapon will take to the head.
    fn draw_arc(&mut self, g: &Game<'_>, to: Vec3, lock: &Lock, view: (Vec3, Rotation, f32, (f32, f32))) {
        let (camera, rotation, tan, screen) = view;
        let from = g.player().and_then(|me| release_point(&me, lock.path.shoulder, to)).ok();
        let Some(from) = from.filter(|p| p.is_finite()) else {
            self.arc.hide(g);
            return;
        };
        let Some(movie) = self.arc.show(g) else { return };
        let basis = math::basis_of(rotation);
        let kind = if lock.clear { ARC_CLEAR } else { ARC_BLOCKED };
        let mut frame = String::new();
        for i in 1..ARC_MARKS {
            let t = i as f32 / ARC_MARKS as f32;
            let point = logic::arc_point(from, to, lock.path.height, t);
            if let Some((x, y, _)) = logic::project(camera, basis, tan, screen, point) {
                // Thinner towards the target; the movie draws nothing under 30%.
                let scale = (30.0 + 20.0 * (1.0 - t)) * screen.1 / 1080.0;
                let _ = write!(frame, "{kind},{},{},{};", x as i32, y as i32, scale as i32);
            }
        }
        let _ = movie.call(g, "root.setFrame", &[MovieArg::Str(&frame)]);
    }

    /// While seek is on, points at every weapon, valuable and collectable lying nearby. The marks are drawn over the picture, so
    /// walls don't hide them.
    fn mark_weapons(&mut self, g: &Game<'_>) {
        let now = g.now_ms();
        let buttons = pad::read_game_pad(now).buttons;
        let on_foot = !g.cutscene_active() && g.player().is_ok_and(|me| is_standing(&me) && matches!(me.vehicle(), Ok(None)));
        // The game's own byte doesn't cover every way seek runs, the press does.
        let sticks = pad::BTN_LEFT_THUMB | pad::BTN_RIGHT_THUMB;
        let pressed = self.seek_press.update(buttons & sticks == sticks, on_foot, now);
        if self.cfg.seek_weapons && (pressed || seek_active() == Some(true)) {
            if self.seek_seen.is_none() {
                self.seek_listed = 0;
            }
            self.seek_seen = Some(now);
        }
        let on = self.cfg.seek_weapons && self.seek_seen.is_some_and(|at| now.saturating_sub(at) <= SEEK_KEPT_MS);
        if !on {
            if self.seek_seen.take().is_some() {
                self.seek_finds.clear();
                self.seek_known.clear();
            }
            self.seek_marks.hide(g);
            return;
        }
        if self.seek_listed == 0 || now.saturating_sub(self.seek_listed) >= SEEK_EVERY_MS {
            let first = self.seek_listed == 0;
            self.seek_listed = now.max(1);
            self.list_finds(g);
            if first {
                self.note(format_args!(
                    "seek: {} marked, {} pickups looked into",
                    self.seek_finds.len(),
                    self.seek_known.len()
                ));
            }
        }
        let (camera, rotation, tan, screen) = view_of(g);
        let basis = math::basis_of(rotation);
        let mut frame = String::new();
        for (at, find) in self.seek_finds.iter().filter_map(|&(h, f)| Some((object_of(g, h)?.position().ok()?, f))) {
            if let Some((x, y, depth)) = logic::project(camera, basis, tan, screen, at + Vec3::UP * SEEK_LIFT) {
                // Full size within 5 m, down to half at the edge of the range.
                let near = 1.0 - ((depth - 5.0) / (SEEK_RANGE - 5.0)).clamp(0.0, 1.0);
                let scale = (50.0 + 50.0 * near) * screen.1 / 1080.0;
                let _ = write!(frame, "{},{},{},{};", find as u32, x as i32, y as i32, scale as i32);
            }
        }
        if let Some(movie) = self.seek_marks.show(g) {
            let _ = movie.call(g, "root.setFrame", &[MovieArg::Str(&frame)]);
        }
    }

    /// The nearest finds: the game's pickups, and what this mod threw.
    fn list_finds(&mut self, g: &Game<'_>) {
        let Ok(here) = g.player().and_then(|me| me.position()) else { return };
        let mut found: Vec<(f32, ScriptHandle, Find)> = Vec::new();
        let mut fresh = 0;
        for pickup in g.pickups() {
            let (Ok(at), Ok(h)) = (pickup.position(), pickup.handle()) else { continue };
            let far = at.distance(here);
            if !(far <= SEEK_RANGE) {
                continue;
            }
            let find = match self.seek_known.iter().find(|(k, _)| *k == h) {
                Some(&(_, find)) => find,
                None if fresh < SEEK_NEW => {
                    fresh += 1;
                    let find = look_into(g, &pickup);
                    self.seek_known.push((h, find));
                    find
                }
                None => continue,
            };
            if let Some(find) = find {
                found.push((far, h, find));
            }
        }
        for l in &self.landed {
            let far = l.at.distance(here);
            if far <= SEEK_RANGE && !found.iter().any(|(_, h, _)| *h == l.prop) {
                found.push((far, l.prop, Find::Weapon));
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.seek_finds = found.into_iter().take(WEAPON_MARKS).map(|(_, h, f)| (h, f)).collect();
    }

    fn hide_marker(&mut self, g: &Game<'_>) {
        self.reticle.hide(g);
        self.arc.hide(g);
    }

    /// Hands every thrown weapon back and removes what the mod put in the world.
    fn unload(&mut self, g: &Game<'_>) {
        let dropped = self.dropping.take().map(|d| d.stand_in);
        let thrown = self.thrown.take().map(|t| (t.prop, t.real, t.weapon));
        let landed = core::mem::take(&mut self.landed);
        for (prop, real, weapon) in thrown.into_iter().chain(landed.into_iter().map(|l| (l.prop, l.real, l.weapon))) {
            if real {
                set_collision(g, prop, true);
                continue; // the game's own: stays where it is
            }
            if let Some(o) = object_of(g, prop) {
                let _ = o.entity().delete();
            }
            if dropped != Some(prop) {
                self.give_back(g, weapon);
            }
        }
        self.unhide(g);
        for h in core::mem::take(&mut self.covered) {
            if let Some(o) = object_of(g, h) {
                let _ = o.entity().reset_alpha();
            }
        }
        if self.slots_lifted {
            if let Err(e) = self.restore_slot_limit(g) {
                viper::log!("couldn't put the weapon slot limit back: {e}");
            }
        }
        self.restore_put_away();
        self.reticle.release(g);
        self.badge.release(g);
        self.arc.release(g);
        self.seek_marks.release(g);
    }
}

struct Settings {
    state: Shared,
    /// The weapons on the open loadout page.
    stored: Vec<Weapon>,
    /// The legendary weapon's name, for its row.
    legend: String,
}

const PAGE_MAIN: u32 = 0;
const PAGE_TRUCK: u32 = 1;

const ROW_ENABLED: usize = 0;
const ROW_RANGE: usize = 1;
const ROW_CONE: usize = 2;
const ROW_SPEED: usize = 3;
const ROW_IMPACT: usize = 4;
const ROW_PARTNER: usize = 5;
const ROW_MARKER: usize = 6;
const ROW_SLOTS: usize = 7;
const ROW_CAMERA: usize = 8;
const ROW_KEEP: usize = 9;
const ROW_SEEK: usize = 10;
const ROW_ANIMALS: usize = 11;
const ROW_TRUCK: usize = 12;
const ROW_HIDE: usize = 13;
const ROW_LEGEND: usize = 14;

impl Settings {
    fn rows(&self) -> Vec<Row> {
        let c = self.state.borrow().cfg;
        let range: String = format!("{:.0} m", RANGES[c.range]);
        alloc::vec![
            Row::toggle("Throw Lock-On", c.enabled).description("Aim with a melee weapon to lock on, attack to throw it."),
            Row::action("Lock Range").detail(range).description("How far away a target can be locked."),
            Row::action("Lock Cone").detail(CONES[c.cone].1).description("How near the screen centre someone must be to get locked."),
            Row::action("Throw Speed").detail(SPEEDS[c.speed].1).description("How fast the thrown weapon flies."),
            Row::action("Impact")
                .detail(IMPACTS[c.impact])
                .description("Auto: sharp weapons kill, blunt ones knock out for a minute. Or always one of them."),
            Row::toggle("Protect Partner", c.protect_partner).description("Never lock onto Jason or Lucia."),
            Row::toggle("Reticle and Arc", c.marker)
                .description("Circle on the head and the throw's path. Red: clear throw. Amber: something is in the way."),
            Row::toggle("Extra Weapon Slots", c.extra_slots)
                .description("Carry more than the game allows per slot. Covers every weapon type, melee included."),
            Row::toggle("Camera Lock", c.camera_lock)
                .description("Holds the camera on the target's head while you aim. Flick the look stick to switch target."),
            Row::toggle("Keep Melee Weapons", c.keep_melee)
                .description("Bats, pipes and other big melee weapons are put away, not dropped, when you draw something else."),
            Row::toggle("Finds in Seek", c.seek_weapons)
                .description("While you use seek, markers show through walls: red for weapons, amber for cash and valuables, blue for collectables."),
            Row::toggle("Lock Onto Animals", c.animals)
                .description("Animals can be locked and thrown at like people. A hit always kills them."),
            Row::submenu("Keep Equipped")
                .description("Choose several weapons of your vehicle's loadout to carry at once, also in the same slot."),
            Row::action("Hide Guns")
                .detail(HIDE_GUNS[c.hide_guns])
                .description("Guns on your body are not seen. Fists Out: while your hands are empty. Always: until you draw them. For one gun: click L3 on it in the weapon wheel."),
            Row::action("Legendary Weapon")
                .detail(self.legend.clone())
                .description("Hold a melee weapon and select this: it always comes back to you, thrown, dropped or lost. Select again to undo."),
        ]
    }

    /// The player's loadout, with a switch for each weapon.
    fn truck_page(&mut self, g: &Game<'_>) -> Result<Page> {
        let me = g.player()?;
        self.stored = loadout(&me);
        Ok(Page::new(PAGE_TRUCK, "Keep Equipped", self.truck_rows(&kept_equipped(g, &me))))
    }

    fn truck_rows(&self, kept: &[Weapon]) -> Vec<Row> {
        let st = self.state.borrow();
        let mut rows: Vec<Row> = self
            .stored
            .iter()
            .map(|&w| {
                let name = match st.name_of(w) {
                    "" => format!("{w}"),
                    name => String::from(name),
                };
                Row::toggle(name, kept.contains(&w)).description("On: stays on your weapon wheel, whatever else you equip.")
            })
            .collect();
        if rows.is_empty() {
            rows.push(Row::action("Your loadout is empty"));
        }
        rows
    }

    fn weapon_name(&self, weapon: Weapon) -> String {
        match self.state.borrow().name_of(weapon) {
            "" => format!("{weapon}"),
            name => String::from(name),
        }
    }

    fn name_legend(&mut self, g: &Game<'_>) {
        let weapon = g.player().ok().and_then(|me| legend_of(g, &me));
        self.legend = weapon.map_or_else(|| String::from("None"), |w| self.weapon_name(w));
    }

    /// Makes the melee weapon in hand the legendary one, or an ordinary one again.
    fn choose_legend(&self, g: &Game<'_>) -> Result<()> {
        let me = g.player()?;
        let held = me.weapon_in_hand()?.filter(|_| holds_kind(&me, CARRY_KIND_MELEE));
        let Some(weapon) = held else { return g.notify("Hold the melee weapon you want first.") };
        let name = self.weapon_name(weapon);
        let on = legend_of(g, &me) != Some(weapon);
        let text = if on { logic::hashes_text(&[weapon.hash()]) } else { String::new() };
        g.store().set(&legend_key(&me)?, &text)?;
        viper::log!("legendary: {name} {weapon} {on}");
        g.notify(&if on { format!("{name} is legendary: it always comes back to you.") } else { format!("{name} is an ordinary weapon again.") })
    }

    fn keep_equipped(&self, g: &Game<'_>, weapon: Weapon, on: bool) -> Result<()> {
        let me = g.player()?;
        let mut kept = kept_equipped(g, &me);
        kept.retain(|&w| w != weapon);
        if on {
            kept.push(weapon);
        }
        let hashes: Vec<u32> = kept.iter().map(|w| w.hash()).collect();
        g.store().set(&keep_key(&me)?, &logic::hashes_text(&hashes))?;
        viper::log!("keep equipped: {weapon} {on}, {} in all", kept.len());
        if on && !self.state.borrow().cfg.extra_slots {
            return g.notify("Turn on Extra Weapon Slots as well.");
        }
        Ok(())
    }
}

impl MenuHandler for Settings {
    fn open(&mut self, g: &Game<'_>) -> Result<Page> {
        self.name_legend(g);
        Ok(Page::new(PAGE_MAIN, "Headhunter VI", self.rows()))
    }

    fn event(&mut self, g: &Game<'_>, menu: &mut Menu, event: Event) -> Result<()> {
        match event {
            Event::Selected { page: PAGE_MAIN, row: ROW_TRUCK } => {
                let page = self.truck_page(g)?;
                menu.push(page);
                return Ok(());
            }
            Event::Toggled { page: PAGE_TRUCK, row, on } => {
                let Some(&weapon) = self.stored.get(row) else { return Ok(()) };
                self.keep_equipped(g, weapon, on)?;
                let rows = self.truck_rows(&kept_equipped(g, &*g.player()?));
                if let Some(page) = menu.page_mut() {
                    page.set_rows(rows);
                }
                return Ok(());
            }
            Event::Selected { page: PAGE_TRUCK, .. } => return Ok(()),
            Event::Selected { page: PAGE_MAIN, row: ROW_LEGEND } => {
                self.choose_legend(g)?;
                self.name_legend(g);
                if let Some(page) = menu.page_mut() {
                    page.set_rows(self.rows());
                }
                return Ok(());
            }
            _ => {}
        }
        let cfg = {
            let mut st = self.state.borrow_mut();
            let c = &mut st.cfg;
            match event {
                Event::Toggled { row: ROW_ENABLED, on, .. } => c.enabled = on,
                Event::Toggled { row: ROW_PARTNER, on, .. } => c.protect_partner = on,
                Event::Toggled { row: ROW_MARKER, on, .. } => c.marker = on,
                Event::Toggled { row: ROW_CAMERA, on, .. } => c.camera_lock = on,
                Event::Toggled { row: ROW_SLOTS, on, .. } => c.extra_slots = on,
                Event::Toggled { row: ROW_KEEP, on, .. } => c.keep_melee = on,
                Event::Toggled { row: ROW_SEEK, on, .. } => c.seek_weapons = on,
                Event::Toggled { row: ROW_ANIMALS, on, .. } => c.animals = on,
                Event::Selected { row: ROW_HIDE, .. } => c.hide_guns = (c.hide_guns + 1) % HIDE_GUNS.len(),
                Event::Selected { row: ROW_RANGE, .. } => c.range = (c.range + 1) % RANGES.len(),
                Event::Selected { row: ROW_CONE, .. } => c.cone = (c.cone + 1) % CONES.len(),
                Event::Selected { row: ROW_SPEED, .. } => c.speed = (c.speed + 1) % SPEEDS.len(),
                Event::Selected { row: ROW_IMPACT, .. } => c.impact = (c.impact + 1) % IMPACTS.len(),
                _ => return Ok(()),
            }
            *c
        };
        if let Some(page) = menu.page_mut() {
            page.set_rows(self.rows());
        }
        cfg.save(g)?;
        if let Event::Toggled { row: ROW_SLOTS, on, .. } = event {
            let mut st = self.state.borrow_mut();
            if on {
                st.slots_pending = true;
            } else {
                st.restore_slot_limit(g)?;
            }
        }
        if let Event::Toggled { row: ROW_KEEP, on: false, .. } = event {
            self.state.borrow_mut().restore_put_away();
        }
        Ok(())
    }
}

fn register(m: &mut Mod) {
    m.description("Hitman-style throw lock-on for melee weapons.");
    let state: Shared = Rc::new(RefCell::new(State::new()));

    m.mod_menu(Settings { state: state.clone(), stored: Vec::new(), legend: String::new() });

    let st = state.clone();
    m.unbound_action("throw_melee", move |_| {
        st.borrow_mut().quick_throw = true;
        Ok(())
    });

    let st = state.clone();
    m.unbound_action("next_melee", move |g| st.borrow().next_melee(g));

    let st = state.clone();
    m.unbound_action("stow_gun", move |g| st.borrow_mut().stow_held(g));

    let st = state.clone();
    m.on_start(move |g| {
        {
            let mut s = st.borrow_mut();
            s.cfg = Config::load(g);
            s.slots_pending = s.cfg.extra_slots;
            s.weapons = g.weapons();
            // Indexes the game's commands now (about 50 ms) instead of at the first lock.
            g.command_handler(IS_PED_HUMAN);
            let melee = s.weapons.iter().filter(|w| is_melee(w)).count();
            viper::log!("ready: {melee} of {} weapons are melee so far", s.weapons.len());
        }
        let st = st.clone();
        g.every(16, move |g| {
            st.borrow_mut().tick(g);
            Ok(Flow::Continue)
        });
        Ok(())
    });

    m.on_unload(move |g| {
        state.borrow_mut().unload(g);
        Ok(())
    });
}
