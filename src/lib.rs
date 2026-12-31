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
mod wheel;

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
/// VIper's `enemy-marker` movie: its colours are those of [`Find`].
/// `root.setFrame("kind,x,y,scale%;...")`, up to 48 marks.
static WEAPONS: &[u8] = include_bytes!("../movie/weapons.gfx");
const WEAPON_MARKS: usize = 48;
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
/// The third of them is no place on the body: the long gun there is carried in the left hand.
const EQUIP_LEFT_HAND: usize = EQUIP_WORN[2];
const HAND_RECORD_OBJECT: usize = 0x18;
/// In a model's archetype: the corners of its bounding box, 16 bytes apart.
const ARCHETYPE_BOX: usize = 0x30;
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
/// The game's own throw, animation included, gets this long to let go of the weapon once the button is
/// up, and this long altogether.
const GAME_THROW_MS: u64 = 1200;
const GAME_THROW_MOST_MS: u64 = 6000;
/// How near the hand the weapon must be when it has just left it.
const RELEASED_RADIUS: f32 = 6.0;
/// A press this long before the lock is ready still throws.
const PRESS_KEPT_MS: u64 = 300;
/// How long the game sees the attack button held for a throw. While it is held the game keeps aiming,
/// with a line of its own on the screen from about 200 ms on; it throws when the button is let go.
const TAP_MS: u64 = 90;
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
const NOTES: u32 = 2_000;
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
/// How long after taking a gun off the body it is looked for.
const BARE_CHECK_MS: u64 = 1_500;
/// How far the middle of a vehicle is at most from someone at its loadout.
const AT_VEHICLE_M: f32 = 5.0;
/// How long after the wheel closes a gun can still be on its way into the hand.
const DRAWING_MS: u64 = 1_500;
const HIDE_NEVER: usize = 0;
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
    /// More guns are carried than the game has places for on the body.
    cycle_guns: bool,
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
            cycle_guns: false,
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
            cycle_guns: flag("cycle_guns", d.cycle_guns),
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
        s.set("cycle_guns", self.cycle_guns)?;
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
    /// The guns taken off the body, and whose.
    bare: logic::Bare,
    bare_of: usize,
    /// Guns just taken off, and when: they must still be there.
    bare_check: Option<(Vec<u32>, u64)>,
    wanted: u32,
    /// The vehicle the player was in last.
    ride: Option<usize>,
    wheel_at: u64,
    /// What the player carries, for which ped, and whether they were in a vehicle since.
    carry: logic::Carry,
    /// Guns the player left at their vehicle.
    stowed: logic::Stowed,
    carry_since: u64,
    room: logic::Room,
    /// The submachine gun that is leaving the first place, how far that is, and since when.
    sorting: Option<(u32, u8, u64)>,
    /// Going through the guns of a slot on the open wheel.
    picker: Picker,
    sort_tries: u32,
    sort_since: Option<u64>,
    /// Rounds for each gun when last looked at, and what they were before a weapon was given back.
    ammo: Vec<(u32, u32)>,
    ammo_before: Option<(u64, Vec<(u32, u32)>)>,
    ammo_at: u64,
    left_out_since: Option<u64>,
    /// Guns that can't be put away: they aren't the player's own.
    stay: Vec<u32>,
    /// Worn weapons this mod made invisible.
    covered: Vec<ScriptHandle>,
    /// The gun strap made invisible, as `(render data, its place, the mask as written)`.
    strap: Vec<(usize, usize, [u32; 2])>,
    /// Guns put out of sight one by one.
    stow: logic::Stow,
    stick_was_down: bool,
    legend: logic::Legend,
    legend_at: u64,
    mine: logic::Mine,
    mine_at: u64,
    /// The guns the game itself gave a place on the body.
    places: logic::Places,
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

/// How long an object is, in metres: the longest side of its model's bounding box.
fn length_of(object: usize) -> Option<f32> {
    let ok = |p: usize| (0x10000..0x0000_8000_0000_0000).contains(&p) && p & 7 == 0;
    // SAFETY: a live object of the game's pool, with its model's archetype; the pointer is checked.
    let (min, max) = unsafe {
        let arch = engine::rd::<usize>(object + layout::entity::ARCHETYPE);
        if !ok(arch) {
            return None;
        }
        (engine::rd::<[f32; 3]>(arch + ARCHETYPE_BOX), engine::rd::<[f32; 3]>(arch + ARCHETYPE_BOX + 16))
    };
    let sides = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
    sides.iter().all(|s| s.is_finite() && *s >= 0.0).then(|| sides.into_iter().fold(0.0, f32::max))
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

/// The game's gun straps: every clothing item of the kind `gunstraps` (0xE6D5B700).
const STRAPS: [u32; 5] = [0x9354_4E80, 0x24E8_9F38, 0xB991_AF9E, 0xD2B6_FD24, 0xC233_82AA];

/// Which of the pieces a ped has on is a gun strap.
fn strap_place(look: usize) -> Option<usize> {
    use layout::{native_mesh as nm, ped_outfit as po};
    // SAFETY: the caller's render data can be read; the list is checked before it is.
    unsafe {
        let count = (engine::rd::<u32>(look + nm::RD_COMP_COUNT) as usize).min(64);
        let pieces = engine::rd::<usize>(look + nm::RD_COMP_RECORDS);
        if count == 0 || !viper::native_vehicle::is_readable(pieces, count * po::RDREC_SIZE) {
            return None;
        }
        (0..count).find(|i| STRAPS.contains(&engine::rd::<u32>(pieces + i * po::RDREC_SIZE + po::RDREC_ITEM_HASH)))
    }
}

/// Whether a weapon is a gun: its definition lists parts and ammunition, which no melee weapon has.
fn is_gun(hash: u32) -> bool {
    let ok = |p: usize| (0x10000..0x0000_8000_0000_0000).contains(&p) && p & 7 == 0;
    // SAFETY: the registry and the lookup are the ones VIper uses; a record is game data that stays.
    unsafe {
        let registry = engine::rd::<usize>(link::game_addr(layout::ITEMDEF_REGISTRY));
        if !ok(registry) {
            return false;
        }
        let find: extern "C" fn(usize, u32) -> usize = core::mem::transmute(link::game_addr(layout::ITEMDEF_FIND.rva));
        let record = find(registry, hash);
        ok(record)
            && engine::rd::<u32>(record + layout::ITEMDEF_REC_TYPE) == layout::ITEM_TYPE_WEAPON
            && engine::rd::<usize>(record + ITEMDEF_REC_PARTS) != 0
            && engine::rd::<u16>(record + ITEMDEF_REC_PARTS + 8) != 0
    }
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
/// In a weapon's definition record: the list of a gun's parts and ammunition, and its length.
const ITEMDEF_REC_PARTS: usize = 0x50;
/// How near a weapon like the one that came back is taken for the one that was dropped.
const COPY_RADIUS: f32 = 30.0;
const COPY_DEPTH: f32 = 150.0;
/// How long a weapon must have been put away before it is equipped again.
const STOWED_MS: u64 = 600;
/// How long one step of the sorting may take.
const SORT_STEP_MS: u64 = 4000;
/// A gun that was just drawn is not put away before this.
const SORT_REST_MS: u64 = 1000;
/// A tap of the button isn't the wheel, which also needs a moment to write what it highlights.
const WHEEL_MS: u64 = 400;
/// The game draws what its wheel had highlighted; the gun from the list comes after that, and is
/// drawn again if it didn't come.
const CHOSEN_MS: u64 = 350;
const CHOSEN_AGAIN_MS: u64 = 1500;
const LIST_EVERY_MS: u64 = 30;
/// The slots of guns, by their number on the wheel: at the top, beside it, at the bottom, at the left.
const TILES: [usize; 4] = [0, 1, 4, 6];
/// How long the middle may name another gun than the slot shows before something is done again.
const NAMED_MS: u64 = 300;
const NAMED_TIMES: u32 = 4;
/// The sound of the game's own menus for a step to something else, and the set it is in
/// ("Frontend_Menu_Sounds").
const MENU_SOUNDS: u32 = 0xC39B_8368;
const MENU_CLICK: u32 = 0x2290_93E8;
/// How long a gun stays chosen before it is drawn on the open wheel.
const SHOW_MS: u64 = 200;
const CYCLE_DOWN: u8 = 100;

/// How long a vehicle's wheel may be gone before every gun is in its list again.
const SORTED_MS: u64 = 250;
/// In an item: the number of the place on the body it belongs to, and those of the four for guns.
const ITEM_WORN_AT: usize = 0x50;
const EQUIP_PLACES: [i32; 4] = [2, 3, 9, 10];
/// In an item: its number, whose it is, and its look.
const ITEM_NUMBER: usize = 0x28;
const ITEM_KEPT_BY: usize = 0x30;
const ITEM_LOOK: usize = 0x80;
const LOOK_NUMBER: usize = 0x20;
const FISTS: u32 = 0x5595_784F;
/// How long the wheel's slots stay filled after it closes.
const FILLED_MS: u64 = 600;
/// How long a submachine gun has been in the first place, with nothing in the hand, before it moves.
const SORT_AFTER_MS: u64 = 2500;
/// How often moving it is tried after a load.
const SORT_TRIES: u32 = 6;
/// How long the game gets to take in a weapon that was given back, before the ammo is compared.
const AMMO_CHECK_MS: u64 = 3000;
/// A drop this big between two looks is written to the log.
const AMMO_DROP: u32 = 15;
/// How long a gun must have been without a place before it goes back into the loadout.
const LEFT_OUT_MS: u64 = 3000;
const WHEEL: [Control; 2] = [Control::named("INPUT_OPEN_WHEEL_MENU"), Control::named("INPUT_SELECT_WEAPON")];

/// The controller, also while Windows doesn't say that the game has the focus: then only what the game
/// itself reads tells that it is played, and Windows is asked for the triggers, which it leaves out.
fn game_pad(now: u64) -> pad::PadState {
    let mut out = pad::read_game_pad(now);
    let Some(own) = pad::read_game_devices() else { return out };
    out.connected = true;
    out.buttons |= own.buttons;
    if win32::focused_window().is_none() {
        for s in (0..4).filter_map(win32::xinput_get_state) {
            out.left_trigger = out.left_trigger.max(s.gamepad.left_trigger);
            out.right_trigger = out.right_trigger.max(s.gamepad.right_trigger);
        }
    }
    out
}

/// Whether the player holds the wheel open. The game's control doesn't always read as held while it
/// is, so the controller's own button counts too.
fn wheel_open(g: &Game<'_>) -> bool {
    WHEEL.iter().any(|&c| controls::pressed(g, c) || controls::raw_value(g, c) > 0.5) || game_pad(g.now_ms()).buttons & pad::BTN_LB != 0
}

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

/// The player's item an entry of the wheel is for.
fn item_of(me: &Ped<'_>, f: &wheel::Face) -> Option<usize> {
    let number = u64::from(f.item[2]) << 32 | u64::from(f.item[3]);
    let items = loadout_items(me, Weapon::from_hash(f.weapon));
    // SAFETY: `loadout_items` returns live items of the player.
    items.into_iter().map(|i| i.0).find(|&i| unsafe { engine::rd::<u64>(i + ITEM_NUMBER) } == number)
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

/// Marks an equipped gun as put away, wherever the game keeps it, without dropping it.
fn take_off(me: &Ped<'_>, gun: u32) -> bool {
    let Ok(model) = me.model() else { return false };
    let who = logic::owner_of(model.hash());
    let items: Vec<_> = loadout_items(me, Weapon::from_hash(gun)).into_iter().filter(|i| i.2).collect();
    let marks: Option<Vec<_>> = items.iter().map(|i| Some((i.0, logic::put_away_mark(i.1, who)?))).collect();
    let Some(marks) = marks.filter(|m| !m.is_empty()) else { return false };
    for (item, mark) in marks {
        // SAFETY: a live item of the player's, whose mark is known.
        unsafe { engine::wr(item + ITEM_MARK, mark) };
    }
    true
}

/// Marks an equipped weapon the player owns as put away, the way the vehicle's loadout does.
fn unequip_owned(me: &Ped<'_>, weapon: Weapon) -> bool {
    let items: Vec<_> = loadout_items(me, weapon).into_iter().filter(|i| i.2).collect();
    if items.is_empty() || items.iter().any(|i| i.1 != logic::OWNED) {
        return false;
    }
    for (item, ..) in items {
        // SAFETY: a live item of the player's, whose mark is known.
        unsafe { engine::wr(item + ITEM_MARK, 0u32) };
    }
    true
}

/// The guns worn on the player's body, place by place.
fn worn_guns(me: &Ped<'_>) -> [Option<u32>; 4] {
    EQUIP_WORN.map(|p| Some(equipped_object(me, p)?.2).filter(|&w| is_gun(w)))
}

/// The weapons of the player's loadout, equipped or not.
fn loadout(me: &Ped<'_>) -> Vec<Weapon> {
    engine::weapon_items().into_iter().map(|w| Weapon::from_hash(w.hash)).filter(|&w| !loadout_items(me, w).is_empty()).collect()
}

/// Where the guns last taken off the body are stored, for each character.
fn left_key(me: &Ped<'_>) -> Result<String> {
    Ok(format!("left_hand_{}", logic::owner_of(me.model()?.hash())))
}

/// Where the weapons to keep equipped are stored, for each character.
fn keep_key(me: &Ped<'_>) -> Result<String> {
    Ok(format!("keep_equipped_{}", logic::owner_of(me.model()?.hash())))
}

/// Where the weapon that always comes back is stored, for each character.
fn legend_key(me: &Ped<'_>) -> Result<String> {
    Ok(format!("legendary_{}", logic::owner_of(me.model()?.hash())))
}

/// Where the weapons that are the player's for good are stored, for each character.
fn mine_key(me: &Ped<'_>) -> Result<String> {
    Ok(format!("permanent_{}", logic::owner_of(me.model()?.hash())))
}

/// Where the guns left at the vehicle are stored, for each character.
fn stowed_key(me: &Ped<'_>) -> Result<String> {
    Ok(format!("left_{}", logic::owner_of(me.model()?.hash())))
}

/// Where the guns known as sidearms (0) and as long guns (1) are stored, for each character.
fn kind_key(me: &Ped<'_>, kind: usize) -> Result<String> {
    Ok(format!("{}_{}", ["sidearms", "long_guns"][kind], logic::owner_of(me.model()?.hash())))
}

/// Where rounds to be given back once are stored, for each character.
fn refill_key(me: &Ped<'_>) -> Result<String> {
    Ok(format!("refill_{}", logic::owner_of(me.model()?.hash())))
}

fn places_key(me: &Ped<'_>) -> Result<String> {
    Ok(format!("places_{}", logic::owner_of(me.model()?.hash())))
}

fn mine_of(g: &Game<'_>, me: &Ped<'_>) -> Vec<Weapon> {
    let text = mine_key(me).ok().and_then(|k| g.store().get(&k)).unwrap_or_default();
    logic::hashes(&text).into_iter().map(Weapon::from_hash).collect()
}

/// Puts a weapon into the player's inventory without drawing it.
fn add_quietly(me: &Ped<'_>, weapon: Weapon) -> Result<()> {
    if !me.is_alive() {
        return Err(Error::EntityGone);
    }
    // SAFETY: a live ped and its own inventory.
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
    add_quietly(&me, weapon)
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
    let pad = game_pad(g.now_ms());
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

/// The controller's right stick, which points at a slot of the open wheel.
fn right_stick() -> Option<(i16, i16)> {
    if win32::focused_window().is_none() && pad::read_game_devices().is_none() {
        return None;
    }
    (0..4).filter_map(win32::xinput_get_state).map(|s| (s.gamepad.thumb_rx, s.gamepad.thumb_ry)).max_by_key(|&(x, y)| {
        let sq = |v: i16| i64::from(v) * i64::from(v);
        sq(x) + sq(y)
    })
}

/// An entry of the wheel, what the game had there, and what this mod made of it.
struct Painted {
    entry: usize,
    was: wheel::Face,
    now: wheel::Face,
}

/// Choosing a gun on the open wheel.
#[derive(Default)]
struct Picker {
    label: wheel::Wheel,
    /// The triggers that were down, left and right.
    down: [bool; 2],
    since: Option<u64>,
    /// The gun to show in the hand while the wheel is still open, and since when it is chosen.
    show: Option<(u32, u64)>,
    /// The triggers don't fire or aim before they are let go.
    hold: bool,
    /// The entries of the wheel that were given another gun, since when the wheel is closed, the guns
    /// for the top and the slot beside it, and what these two show.
    painted: Vec<Painted>,
    /// How many entries there were when there weren't two.
    missing: Option<usize>,
    closed: Option<u64>,
    carried: [Vec<u32>; 3],
    faces: [Option<u32>; 4],
    /// Whether an item has the part its entry has a flag for, as the game had it.
    flags: Vec<([u32; 4], u32)>,
    /// Pistols, long guns or submachine guns, and those carried.
    kind: Option<logic::Group>,
    /// The item the middle should name: since when, how often it was written there, and the text it is
    /// still to replace.
    named: Option<([u32; 4], u64, u32, Option<Vec<u8>>)>,
    /// The last thing the slots were made to say about their number of guns.
    counted: [Option<(u32, u32, bool)>; 4],
    /// The slot highlighted last, and how many changes the screen was told of.
    lit: Option<usize>,
    told: usize,
    /// When guns of the other kind were last left out there.
    sorted: Option<u64>,
    /// The sidearms its wheel seemed to show then (place, slot and gun), and what each of the two places
    /// really shows.
    there: Vec<(usize, usize, u32)>,
    live: [Option<(usize, u32)>; 2],
    /// What the wheel of a vehicle's loadout shows while it is open.
    theirs: Vec<(u32, u32)>,
    /// The slot this is about: at the top, beside it, at the bottom, at the left.
    tile: Option<usize>,
    guns: Vec<u32>,
    at: Option<u32>,
    /// Where the stick points on the wheel, and the gun that has that slot by this mod's rules.
    slot: Option<usize>,
    own: Option<u32>,
    /// The gun to draw, since when, and how often that was tried.
    chosen: Option<(u32, u64, u32)>,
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
            bare: logic::Bare::default(),
            bare_of: 0,
            bare_check: None,
            wanted: 0,
            ride: None,
            wheel_at: 0,
            carry: logic::Carry::default(),
            stowed: logic::Stowed::default(),
            carry_since: 0,
            room: logic::Room::default(),
            sorting: None,
            picker: Picker::default(),
            sort_tries: 0,
            sort_since: None,
            ammo: Vec::new(),
            ammo_before: None,
            ammo_at: 0,
            left_out_since: None,
            stay: Vec::new(),
            covered: Vec::new(),
            strap: Vec::new(),
            stow: logic::Stow::default(),
            stick_was_down: false,
            legend: logic::Legend::default(),
            legend_at: 0,
            mine: logic::Mine::default(),
            mine_at: 0,
            places: logic::Places::default(),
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
        let buttons = game_pad(now).buttons;
        let down = buttons & pad::BTN_LEFT_THUMB != 0 && buttons & pad::BTN_RIGHT_THUMB == 0;
        let click = down && !core::mem::replace(&mut self.stick_was_down, down);
        let open = wheel_open(g);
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

    /// With Hide Guns on, takes the guns off the body for as long as they aren't seen: the game, its
    /// people and its police go by what is there, not by what can be seen. Of two long guns it has the
    /// one that isn't drawn carried in the left hand, which goes too. They wait in the loadout and are
    /// back as soon as the wheel's button is pressed.
    fn bare_body(&mut self, g: &Game<'_>) {
        let now = g.now_ms();
        let Some(me) = g.player().ok().filter(|me| me.is_alive()) else { return };
        let ped = me.entity().address();
        if ped != self.carry_of {
            return;
        }
        if ped != self.bare_of {
            self.bare_of = ped;
            self.bare_check = None;
            self.ride = None;
            self.bare = logic::Bare::default();
            // Saved without them.
            let text = left_key(&me).ok().and_then(|k| g.store().get(&k)).unwrap_or_default();
            self.bare.gone = logic::hashes(&text).into_iter().collect();
        }
        let wanted = me.wanted_level().unwrap_or(0);
        if core::mem::replace(&mut self.wanted, wanted) != wanted {
            let worn = worn_guns(&me);
            let text = format!("wanted level {wanted}; on the body {worn:x?}, taken off {:x?}, in hand {:?}", self.bare.gone, me.weapon_in_hand());
            self.note(format_args!("{text}"));
        }
        let settled = now.saturating_sub(self.carry_since) >= logic::Stowed::SETTLE_MS;
        // The player took it themselves, or doesn't have it any more. Just loaded, the game may not
        // have given it yet.
        self.bare.gone.retain(|&w| {
            let items = loadout_items(&me, Weapon::from_hash(w));
            if items.is_empty() { !settled } else { !items.iter().any(|i| i.2) }
        });
        if let Some((guns, _)) = self.bare_check.take_if(|c| now.saturating_sub(c.1) >= BARE_CHECK_MS) {
            for gun in guns {
                if loadout_items(&me, Weapon::from_hash(gun)).is_empty() && me.has_weapon(Weapon::from_hash(gun)) != Ok(true) {
                    // `keep_mine` gives it back if it is the player's for good.
                    self.bare.off.push(gun);
                    viper::log!("bare: {} is gone after it was taken off, not again", self.name_of(Weapon::from_hash(gun)));
                }
            }
        }
        let wheel = wheel_open(g) || game_pad(now).buttons & pad::BTN_LB != 0 || controls::pressed(g, controls::Control::named("INPUT_SELECT_WEAPON"));
        if !settled && !wheel {
            return;
        }
        let busy = self.thrown.is_some() || self.windup.is_some() || self.leaving.is_some() || self.dropping.is_some() || self.sorting.is_some();
        // The hands are busy for a moment: nothing changes until they aren't.
        if busy && !wheel {
            return;
        }
        if let Ok(Some(v)) = me.vehicle() {
            self.ride = Some(v.entity().address());
        }
        // Its loadout shows what is equipped. Which one it is isn't known right after a load.
        let at_vehicle = g.nearby_vehicles(AT_VEHICLE_M).is_ok_and(|all| all.iter().any(|v| self.ride.is_none_or(|r| v.entity().address() == r)));
        if wheel {
            self.wheel_at = now;
        }
        let needed = wheel
            || at_vehicle
            // What was chosen there is still being drawn.
            || now.saturating_sub(self.wheel_at) < DRAWING_MS
            || self.cfg.hide_guns == HIDE_NEVER
            || !self.cfg.extra_slots
            || g.cutscene_active()
            || !matches!(me.vehicle(), Ok(None));
        let off_body = (!needed).then(|| {
            let held = equipped_object(&me, EQUIP_RIGHT_HAND).map(|o| o.2);
            let fists = me.weapon_in_hand().is_ok_and(|w| w.is_none());
            if self.cfg.hide_guns == HIDE_ALWAYS || fists {
                let on = |w: &Weapon| is_gun(w.hash()) && held != Some(w.hash()) && loadout_items(&me, *w).iter().any(|i| i.2);
                (loadout(&me).into_iter().filter(on).map(|w| w.hash()).collect(), true)
            } else {
                // The one in the left hand, and those put out of sight one by one.
                let left = equipped_object(&me, EQUIP_LEFT_HAND).map(|o| o.2).filter(|&w| is_gun(w));
                let hidden = worn_guns(&me).into_iter().flatten().filter(|&w| Some(w) == left || self.stow.is_away(w) && held != Some(w));
                (hidden.collect(), false)
            }
        });
        match self.bare.update(off_body, now) {
            Some(logic::BareStep::TakeOff(guns)) => {
                for &gun in &guns {
                    let done = take_off(&me, gun);
                    if done {
                        self.bare.gone.push(gun);
                    } else {
                        self.bare.off.push(gun);
                    }
                    viper::log!("bare: {} taken off: {done}", self.name_of(Weapon::from_hash(gun)));
                }
                self.bare_check = Some((guns, now));
                // Kept when they come back: a save made meanwhile may be loaded later.
                if let Ok(key) = left_key(&me) {
                    let _ = g.store().set(&key, &logic::hashes_text(&self.bare.gone));
                }
            }
            Some(logic::BareStep::GiveBack(guns)) => {
                let (back, not): (Vec<u32>, Vec<u32>) = guns.into_iter().partition(|&gun| equip_from_loadout(&me, Weapon::from_hash(gun)));
                if !back.is_empty() {
                    viper::log!("bare: {} guns given back, {} not yet", back.len(), not.len());
                }
                self.bare.gone = not;
            }
            None => {}
        }
    }

    /// Gives them back at once, before the mod goes.
    fn dress_body(&mut self, g: &Game<'_>) {
        let Some(me) = g.player().ok().filter(|me| me.is_alive() && me.entity().address() == self.bare_of) else { return };
        for gun in core::mem::take(&mut self.bare.gone) {
            let done = equip_from_loadout(&me, Weapon::from_hash(gun));
            viper::log!("bare: {gun:08x} given back: {done}");
        }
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
        // Until it is out of the left hand, and where it can't be taken out.
        let left = me.as_ref().filter(|_| self.cfg.hide_guns != HIDE_NEVER).and_then(|me| Some(equipped_object(me, EQUIP_LEFT_HAND)?.2));
        let worn: Vec<ScriptHandle> = me.as_ref().map_or_else(Vec::new, |me| {
            EQUIP_WORN
                .iter()
                .filter_map(|&place| equipped_object(me, place))
                .filter(|&(_, _, weapon)| all || self.stow.is_away(weapon) || left == Some(weapon))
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
        // The strap is made to end at a long gun on the back. Without one in sight there, also while it is
        // in the hands, its ends hang in the air.
        let hide = self.cfg.hide_guns != HIDE_NEVER
            && me.as_ref().is_some_and(|me| {
                let on_back = EQUIP_WORN[2..].iter().any(|&p| equipped_object(me, p).is_some_and(|o| !all && !self.stow.is_away(o.2) && left != Some(o.2)));
                !on_back
            });
        self.cover_strap(me.as_ref().map(|me| &**me), hide);
    }

    /// Hides or shows the gun strap, a piece of clothing the game puts on by itself.
    fn cover_strap(&mut self, me: Option<&Ped<'_>>, hide: bool) {
        if !hide && self.strap.is_empty() {
            return;
        }
        let looks = me.map_or_else(Vec::new, |me| native_mesh::render_data_ptrs(native_mesh::ped_draw_handler(me)));
        let old = core::mem::take(&mut self.strap);
        for look in looks {
            let was = old.iter().find(|s| s.0 == look).map(|s| (s.1, s.2));
            let straps = strap_place(look);
            // SAFETY: `render_data_ptrs` checked that the render data can be read; the game's thread.
            let mask = unsafe { engine::rd::<[u32; 2]>(look + layout::native_mesh::RD_HIDDEN_MASK) };
            let place = straps.filter(|_| hide);
            let new = logic::strap_mask(mask, was, place);
            if new != mask {
                // SAFETY: as above.
                unsafe { ((look + layout::native_mesh::RD_HIDDEN_MASK) as *mut [u32; 2]).write_unaligned(new) };
            }
            if let Some(place) = place {
                if was.is_none() {
                    self.note(format_args!("hide guns: strap hidden, piece {place}"));
                }
                self.strap.push((look, place, new));
            }
        }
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
        self.make_room(g);
        self.go_on_sorting(g);
        self.keep_ammo(g);
        self.keep_legend(g);
        self.keep_mine(g);
        self.mark_legend(g);
        self.stow_from_wheel(g);
        self.bare_body(g);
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
                if w.game.is_some() {
                    // Thrown by the mod it would leave the hand without a movement.
                    let after = g.now_ms().saturating_sub(w.since);
                    self.note(format_args!("the game didn't throw, {after} ms after the press: the weapon stays in the hand"));
                } else if w.weapon == weapon {
                    if let Err(e) = self.throw(g, &me, w, time) {
                        viper::log!("throw failed, weapon kept: {e}");
                    }
                }
            } else if w.game.is_some() && direct {
                // In cover the game can take longer, and may only throw once the button is really let go.
                let (now, whole) = (g.now_ms(), w.since + GAME_THROW_MOST_MS);
                let since = if pressed && now >= w.since + PRESS_KEPT_MS { now } else { w.since };
                let at = if attack { (now + GAME_THROW_MS).min(whole.max(w.at)) } else { w.at };
                self.windup = Some(Windup { since, at, ..w });
                if attack && !logic::tapped(now.saturating_sub(since), TAP_MS) {
                    block_attack(g); // to the game the button is let go: it throws now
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
            let text = places_key(&me).ok().and_then(|k| g.store().get(&k)).unwrap_or_default();
            self.places = logic::Places::new(&logic::hashes(&text));
            let text = stowed_key(&me).ok().and_then(|k| g.store().get(&k)).unwrap_or_default();
            self.stowed = logic::Stowed::new(logic::hashes(&text));
            self.carry_since = now;
            let known = |kind| {
                let text = kind_key(&me, kind).ok().and_then(|k| g.store().get(&k)).unwrap_or_default();
                logic::hashes(&text)
            };
            self.room = logic::Room::new(known(0), known(1));
            self.sorting = None;
            self.sort_tries = 0;
            self.sort_since = None;
            self.ammo.clear();
            self.stay.clear();
            self.ammo_before = None;
            self.left_out_since = None;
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
            // Those taken off the body still count as carried.
            if items.iter().any(|i| i.2) || self.bare.gone.contains(&hash) { on.push(hash) } else { away.push(hash) }
            if items.iter().any(|i| i.1 == logic::ON_PLAYER) {
                loose.push(hash);
            }
        }
        let guns: Vec<u32> = on.iter().copied().filter(|&w| is_gun(w)).collect();
        self.learn_places(g, &me);
        let rode = core::mem::take(&mut self.rode);
        self.carry.see(on, &away, loose, rode);
        let game = rode
            || g.cutscene_active()
            || now.saturating_sub(self.carry_since) < logic::Stowed::SETTLE_MS;
        let guns_away: Vec<u32> = away.iter().copied().filter(|&w| is_gun(w)).collect();
        if self.stowed.see(guns.clone(), &guns_away, game, now) {
            let names: Vec<String> = self.stowed.list().iter().map(|&h| String::from(self.name_of(Weapon::from_hash(h)))).collect();
            self.note(format_args!("guns left at the vehicle: {names:?}"));
            if let Ok(key) = stowed_key(&me) {
                let _ = g.store().set(&key, &logic::hashes_text(self.stowed.list()));
            }
            // Those don't come back with the ones taken off the body.
            if let Ok(key) = left_key(&me) {
                let kept: Vec<u32> = logic::hashes(&g.store().get(&key).unwrap_or_default()).into_iter().filter(|&w| !self.stowed.has(w)).collect();
                let _ = g.store().set(&key, &logic::hashes_text(&kept));
            }
        }
        let mut back = self.carry.wanted().to_vec();
        for w in kept_equipped(g, &me).into_iter().map(|w| w.hash()) {
            if away.contains(&w) && !back.contains(&w) {
                back.push(w);
            }
        }
        // A gun the game has no place for stays put away.
        let more = self.cfg.cycle_guns;
        back.retain(|&w| {
            !is_gun(w) || !self.stowed.has(w) && if more { self.room.knows(w) } else { self.places.can_return(w, &guns) }
        });
        if !more {
            self.put_away_left_out(g, &me, &guns);
        }
        let choosing = wheel_open(g);
        if back.is_empty() || choosing || self.sorting.is_some() {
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

    /// Without a place on the body a gun falls out of the hand when it is aimed. So one that was
    /// equipped as well goes back into the loadout.
    fn put_away_left_out(&mut self, g: &Game<'_>, me: &Ped<'_>, guns: &[u32]) {
        let worn = worn_guns(me);
        let held = equipped_object(me, EQUIP_RIGHT_HAND).map(|o| o.2);
        let out: Vec<u32> = guns.iter().copied().filter(|&w| held != Some(w) && !self.stay.contains(&w) && self.room.left_out(w, worn)).collect();
        if out.is_empty() {
            self.left_out_since = None;
            return;
        }
        if g.now_ms().saturating_sub(*self.left_out_since.get_or_insert(g.now_ms())) < LEFT_OUT_MS {
            return;
        }
        self.left_out_since = None;
        for w in out {
            let done = unequip_owned(me, Weapon::from_hash(w));
            if done {
                self.stowed.not_left(w);
            } else {
                self.stay.push(w);
            }
            let name = String::from(self.name_of(Weapon::from_hash(w)));
            self.note(format_args!("more guns: {name} has no place on the body, put away: {done}"));
        }
    }

    /// Empties a place on the body for a gun that was drawn without having one.
    fn make_room(&mut self, g: &Game<'_>) {
        let now = g.now_ms();
        let Ok(me) = g.player() else { return };
        if !me.is_alive() || me.entity().address() != self.carry_of {
            return;
        }
        let worn = worn_guns(&me);
        let in_hand = equipped_object(&me, EQUIP_RIGHT_HAND).filter(|o| is_gun(o.2));
        let mut new = self.room.learn(worn);
        if let Some((object, _, gun)) = in_hand.filter(|o| !self.room.knows(o.2)) {
            let length = length_of(object);
            if self.room.measure(gun, length.unwrap_or(0.0)) {
                new = true;
                let name = String::from(self.name_of(Weapon::from_hash(gun)));
                self.note(format_args!("more guns: {name} {gun:#x} is new, length {length:?}"));
            }
        }
        if new {
            for (i, guns) in self.room.kinds().iter().enumerate() {
                if let Ok(key) = kind_key(&me, i) {
                    let _ = g.store().set(&key, &logic::hashes_text(guns));
                }
            }
        }
        // A thrown weapon leaves the hand while the game already brings the next one.
        let throwing = self.thrown.is_some() || self.windup.is_some() || self.leaving.is_some() || self.dropping.is_some();
        if throwing || !self.cfg.cycle_guns || !self.cfg.extra_slots || g.cutscene_active() || !matches!(me.vehicle(), Ok(None)) {
            return;
        }
        let free = equipped_object(&me, EQUIP_RIGHT_HAND).is_none() && g.player().and_then(|p| p.wanted_level()) == Ok(0);
        let weapons = &self.weapons;
        let smg = |gun: u32| weapons.iter().any(|w| w.weapon.hash() == gun && logic::is_smg(&w.name));
        if self.sorting.is_some() {
            return;
        }
        let carried: Vec<u32> = loadout(&me)
            .into_iter()
            .filter(|&w| loadout_items(&me, w).iter().any(|i| i.2))
            .map(|w| w.hash())
            .collect();
        let sort = free.then(|| logic::sort(&self.room, &carried, worn, smg)).flatten();
        // Once the game has set everything up.
        let settled = now.saturating_sub(self.carry_since) >= 2 * logic::Stowed::SETTLE_MS;
        if let Some(sort) = sort.filter(|_| settled && self.sort_tries < SORT_TRIES && !wheel_open(g)) {
            if now.saturating_sub(*self.sort_since.get_or_insert(now)) >= SORT_AFTER_MS {
                self.start_sorting(&me, sort, now);
            }
            return;
        }
        self.sort_since = None;
    }

    /// The submachine gun has the place of the pistols. A gun that is drawn leaves its place, and the
    /// game puts one there that has none. So: draw it, then draw the pistol that has the other place.
    /// With two pistols worn the second step is enough.
    fn start_sorting(&mut self, me: &Ped<'_>, sort: logic::Sort, now: u64) {
        self.sort_since = None;
        self.sort_tries += 1;
        let (draw, sub, step) = match sort {
            logic::Sort::Top { sub } => (sub, sub, 0),
            logic::Sort::Beside { pistol, sub } => (pistol, sub, 1),
        };
        let done = me.select_weapon(Weapon::from_hash(draw));
        let name = String::from(self.name_of(Weapon::from_hash(draw)));
        self.note(format_args!("sort: {name} leaves its place, drawn: {done:?}"));
        self.sorting = done.is_ok().then_some((sub, step, now));
    }

    fn go_on_sorting(&mut self, g: &Game<'_>) {
        let Some((sub, step, at)) = self.sorting else { return };
        let now = g.now_ms();
        let Ok(me) = g.player() else { return };
        // The player does something else: leave it as it is.
        if !me.is_alive()
            || me.entity().address() != self.carry_of
            || wheel_open(g)
            || g.cutscene_active()
            || !matches!(me.vehicle(), Ok(None))
        {
            self.sorting = None;
            self.note(format_args!("sort: stopped at step {step}"));
            return;
        }
        let worn = worn_guns(&me);
        let held = equipped_object(&me, EQUIP_RIGHT_HAND).map(|o| o.2);
        let took = now.saturating_sub(at);
        let late = took >= SORT_STEP_MS;
        let ready = match step {
            0 => held == Some(sub) && worn[0].is_some_and(|w| w != sub),
            1 => worn[1] == Some(sub) && took >= SORT_REST_MS,
            _ => took >= SORT_REST_MS,
        };
        if !ready && !late {
            return;
        }
        self.note(format_args!("sort: step {step} after {took} ms, ready {ready}, on the body {worn:x?}, in hand {held:x?}"));
        if step == 0 && ready {
            if let Some(next) = worn[1].filter(|&w| w != sub) {
                let done = me.select_weapon(Weapon::from_hash(next));
                self.note(format_args!("sort: {next:x} leaves the second place, drawn: {done:?}"));
                if done.is_ok() {
                    self.sorting = Some((sub, 1, now));
                    return;
                }
            }
        }
        // The first time it can come while the gun is still being drawn, so it is looked at again.
        self.sorting = (step < 2).then_some((sub, 2, now));
        if step < 2 && !ready {
            // It doesn't work here: not again until the next load.
            self.sort_tries = SORT_TRIES;
        }
        if held.is_some() {
            let _ = me.holster_weapon();
        }
    }

    /// Goes through the guns of the highlighted slot with the triggers, as the game does with melee
    /// weapons. The wheel itself shows no more than one for each place on the body.
    fn pick_gun(&mut self, g: &Game<'_>) {
        let now = g.now_ms();
        let pad = game_pad(now);
        let down = [pad.left_trigger, pad.right_trigger].map(|t| t > CYCLE_DOWN);
        let was = core::mem::replace(&mut self.picker.down, down);
        let open = self.cfg.cycle_guns
            && wheel_open(g)
            && !viper_rt::bus::any_menu_blocking(now)
            && !g.cutscene_active()
            && g.player().is_ok_and(|me| me.is_alive());
        let button = pad.buttons & pad::BTN_LB != 0;
        // The wheel of a vehicle's loadout is the game's own business.
        let theirs = if self.cfg.cycle_guns { wheel::at_vehicle() } else { Vec::new() };
        if !theirs.is_empty() && self.picker.theirs != theirs {
            let names: Vec<String> = theirs.iter().map(|&(l, w)| format!("{}: {}", if l == wheel::SIDEARM { "sidearm" } else { "long" }, self.name_of(Weapon::from_hash(w)))).collect();
            self.note(format_args!("wheel: the vehicle's loadout shows {names:?}"));
        }
        self.sort_there(now, &theirs);
        let (open, button) = (open && theirs.is_empty(), button && theirs.is_empty());
        self.picker.theirs = theirs;
        if (open || button) && !self.bare.gone.is_empty() {
            // The wheel is made from what is equipped.
            self.bare_body(g);
        }
        self.fill_slots(g, now, open, button);
        if open {
            self.count_guns();
            self.name_gun(now);
        } else {
            self.picker.named = None;
            self.picker.lit = None;
            let told = wheel::told();
            if core::mem::replace(&mut self.picker.told, told) != told {
                self.note(format_args!("wheel: the screen was told of {told} changes so far"));
            }
        }
        self.picker.hold &= down != [false; 2];
        if self.picker.hold {
            controls::disable(g, controls::ATTACK);
            controls::disable(g, controls::AIM);
        }
        if !open {
            self.picker.since = None;
            self.picker.show = None;
            self.picker.kind = None;
            self.picker.tile = None;
            self.picker.slot = None;
            let own = self.picker.own.take();
            if let Some(gun) = self.picker.at.take().or(own) {
                self.picker.chosen = Some((gun, now, 0));
            }
            if g.player().is_ok() {
                self.picker.label.kind(now);
            }
            self.draw_chosen(g, now);
            return;
        }
        self.picker.chosen = None;
        if now.saturating_sub(*self.picker.since.get_or_insert(now)) < WHEEL_MS {
            return;
        }
        if let Some(slot) = right_stick().and_then(|(x, y)| logic::slot(x, y)) {
            self.picker.slot = Some(slot);
        }
        let Ok(me) = g.player() else { return };
        let held = equipped_object(&me, EQUIP_RIGHT_HAND).map(|o| o.2);
        let is_smg = |s: &Self, w: u32| logic::is_smg(s.name_of(Weapon::from_hash(w)));
        let faces = self.picker.faces;
        // Long guns can't be used in a vehicle.
        let riding = !matches!(me.vehicle(), Ok(None));
        // The game keeps a slot highlighted when the stick is let go.
        let slot = wheel::highlighted().or(self.picker.slot);
        let tile = match (self.picker.label.kind(now), slot) {
            // The top of the wheel is for pistols, the slot beside it for submachine guns.
            (Some(wheel::SIDEARM), Some(0)) => Some(0),
            (Some(wheel::SIDEARM), Some(1)) => Some(1),
            (Some(wheel::SIDEARM), _) => Some(usize::from(held.is_some_and(|w| is_smg(self, w)))),
            (Some(wheel::LONGARM), _) if riding => None,
            // Kept without a gun: all of them are in the slot at the left.
            (Some(wheel::LONGARM), Some(4)) if faces[2].is_none() => None,
            (Some(wheel::LONGARM), Some(4)) => Some(2),
            (Some(wheel::LONGARM), Some(6)) => Some(3),
            (Some(wheel::LONGARM), _) => Some(if held.is_some() && held == faces[2] { 2 } else { 3 }),
            _ => None,
        };
        let kind = tile.map(|t| [logic::Group::Pistols, logic::Group::Smgs, logic::Group::Long, logic::Group::Long][t]);
        // Going to another slot takes back what was chosen.
        if core::mem::replace(&mut self.picker.tile, tile) != tile {
            self.picker.at = None;
            self.picker.show = None;
            self.picker.kind = kind;
            self.picker.guns = kind.map_or_else(Vec::new, |k| self.guns_of(g, k));
            let names: Vec<String> = self.picker.guns.iter().map(|&w| String::from(self.name_of(Weapon::from_hash(w)))).collect();
            self.note(format_args!("wheel: slot {tile:?} highlighted, guns {names:?}"));
        }
        self.picker.own = None;
        let (Some(tile), Some(kind)) = (tile, kind) else { return };
        if self.picker.guns.is_empty() {
            return;
        }
        let guns = self.picker.guns.clone();
        let first = faces[tile].or_else(|| logic::first_gun(&guns, self.on_wheel(&me), held, kind));
        // Pointed at, the slot gives the gun it shows, whatever the game has there.
        if matches!(self.picker.slot, Some(0 | 1 | 4 | 6)) {
            // In a vehicle the game draws its own, unless the slot shows another one.
            let ours = |f: &u32| !riding || self.picker.painted.iter().any(|p| p.now.weapon == *f);
            self.picker.own = first.filter(|f| guns.contains(f) && ours(f));
        }
        if guns.len() > 1 {
            for (side, forward) in [(0, false), (1, true)] {
                if down[side] && !was[side] {
                    let at = guns.iter().position(|&w| Some(w) == self.picker.at.or(first)).unwrap_or(0);
                    let gun = guns[logic::next_row(at, guns.len(), forward)];
                    self.picker.at = Some(gun);
                    self.picker.show = Some((gun, now));
                    let _ = viper::audio::play_frontend(g, MENU_SOUNDS, MENU_CLICK);
                    let name = String::from(self.name_of(Weapon::from_hash(gun)));
                    self.note(format_args!("wheel: {name} chosen"));
                }
            }
        }
        // Several quick presses draw only the last one.
        if let Some((gun, _)) = self.picker.show.filter(|s| now.saturating_sub(s.1) >= SHOW_MS) {
            self.picker.show = None;
            self.picker.hold = true;
            if held != Some(gun) {
                let done = me.select_weapon(Weapon::from_hash(gun));
                self.note(format_args!("wheel: drawn with the wheel open: {done:?}"));
            }
        }
    }

    /// At a vehicle's or a locker's wheel, the slot at the top goes through pistols only and the one beside
    /// it through SMGs only. The game has every sidearm in both. What a slot shows stays in the list
    /// until the player goes on from it.
    fn sort_there(&mut self, now: u64, theirs: &[(u32, u32)]) {
        let changed = match wheel::lit_there().filter(|&at| !theirs.is_empty() && at < 2) {
            Some(at) => {
                self.picker.sorted = Some(now);
                let all = wheel::sidearms_there();
                let of = |from: &[(usize, usize, u32)], place| -> Vec<(usize, u32)> { from.iter().filter(|a| a.0 == place).map(|a| (a.1, a.2)).collect() };
                for place in 0..2 {
                    self.picker.live[place] = logic::shown_last(&of(&all, place), &of(&self.picker.there, place), self.picker.live[place]);
                }
                self.picker.there = all;
                let live = self.picker.live;
                wheel::leave_out(|w| live.iter().flatten().any(|l| l.1 == w) || logic::is_smg(self.name_of(Weapon::from_hash(w))) == (at == 1))
            }
            // A slot can be gone for a moment while it goes on.
            None if theirs.is_empty() && self.picker.sorted.is_some_and(|at| now.saturating_sub(at) < SORTED_MS) => 0,
            None => {
                self.picker.sorted = None;
                self.picker.live = [None; 2];
                self.picker.there = Vec::new();
                wheel::leave_out(|_| true)
            }
        };
        if changed > 0 {
            self.note(format_args!("wheel: {changed} sidearms sorted for the vehicle's slot {:?}", wheel::lit_there()));
        }
    }

    /// Has the middle of the wheel name the gun its highlighted slot shows.
    fn name_gun(&mut self, now: u64) {
        let Some(slot) = wheel::highlighted() else { return };
        let Some(tile) = TILES.iter().position(|&t| t == slot) else { return };
        let (sidearms, long) = (wheel::in_slots(wheel::SIDEARM), wheel::in_slots(wheel::LONGARM));
        let entry = if tile < 2 { sidearms.get(tile) } else { long.get(tile - 2) };
        let (Some(shown), Some(named)) = (entry.copied().flatten().and_then(wheel::face), wheel::named()) else { return };
        let text = wheel::name_text();
        let (item, since, times, said) = match self.picker.named.take() {
            Some(n) if n.0 == shown.item => n,
            // The mod writes it at once; the text there now is still that of the last gun.
            last => (shown.item, now, 0, last.and(text.clone())),
        };
        if named != item {
            // The first time, or the game took it back.
            if times == 0 || now.saturating_sub(since) >= NAMED_MS {
                let done = wheel::name(item);
                if times < 2 {
                    self.note(format_args!("wheel: the middle is to name {item:x?}, not {named:x?}: {done}"));
                }
                self.picker.named = Some((item, now, times + 1, said));
            } else {
                self.picker.named = Some((item, since, times, said));
            }
            return;
        }
        let same = said.is_some() && said == text;
        if said.is_some() && !same {
            self.note(format_args!("wheel: the middle says {:?} after {} ms", String::from_utf8_lossy(&text.unwrap_or_default()), now.saturating_sub(since)));
        } else if same && times < NAMED_TIMES && now.saturating_sub(since) >= NAMED_MS {
            // The screen may have missed it.
            let done = wheel::name(item);
            self.note(format_args!("wheel: the middle still has the old name, told again: {done}"));
            self.picker.named = Some((item, now, times + 1, said));
            return;
        } else if same {
            self.picker.named = Some((item, since, times, said));
            return;
        }
        self.picker.named = Some((item, now, times, None));
    }

    /// Has the slots for guns say which of how many they show.
    fn count_guns(&mut self) {
        // The numbers are drawn when the slot is highlighted.
        let lit = wheel::highlighted();
        if core::mem::replace(&mut self.picker.lit, lit) != lit {
            wheel::show_counts();
        }
        for i in 0..4 {
            let guns = &self.picker.carried[i.min(2)];
            let Some(at) = self.picker.faces[i].and_then(|f| guns.iter().position(|&g| g == f)) else { continue };
            let (at, of) = (at as u32 + 1, guns.len() as u32);
            let (label, n) = if i < 2 { (wheel::SIDEARM, i) } else { (wheel::LONGARM, i - 2) };
            let Some(done) = wheel::count(label, n, at, of) else { continue };
            if self.picker.counted[i].replace((at, of, done)) != Some((at, of, done)) {
                self.note(format_args!("wheel: slot {i} says {at} / {of}: {done}"));
            }
        }
    }

    /// Makes the slot at the top of the wheel show a pistol and the one beside it a submachine gun, or
    /// the fists without one. From when the button goes down, so that the wheel opens with them, until
    /// a moment after it closes; then the game has its own back.
    fn fill_slots(&mut self, g: &Game<'_>, now: u64, open: bool, button: bool) {
        if !self.cfg.cycle_guns {
            return self.unfill_slots();
        }
        let Ok(me) = g.player() else {
            // The world goes, and the wheel with it.
            self.picker.painted.clear();
            return;
        };
        wheel::watch_entries();
        wheel::listen();
        let playing = me.is_alive() && !g.cutscene_active();
        let riding = !matches!(me.vehicle(), Ok(None));
        if !playing || !(open || button) {
            // The game still reads what was selected as the wheel closes.
            if now.saturating_sub(*self.picker.closed.get_or_insert(now)) >= FILLED_MS || !playing {
                self.unfill_slots();
            }
            return;
        }
        if self.picker.closed.take().is_some() || self.picker.painted.is_empty() {
            self.picker.carried = [logic::Group::Pistols, logic::Group::Smgs, logic::Group::Long].map(|k| self.guns_of(g, k));
        }
        let (sidearms, long) = (wheel::in_slots(wheel::SIDEARM), wheel::in_slots(wheel::LONGARM));
        let ([a, b], [c, d]) = (&sidearms[..], &long[..]) else {
            let n = sidearms.len() * 10 + long.len();
            if self.picker.missing != Some(n) {
                self.picker.missing = Some(n);
                self.note(format_args!("wheel: {} slots for sidearms and {} for long guns, left as it is", sidearms.len(), long.len()));
            }
            return;
        };
        self.picker.missing = None;
        // What the game has there: it may have changed an entry since.
        let game = |p: &Picker, e: usize, f: wheel::Face| p.painted.iter().find(|p| p.entry == e && p.now == f).map_or(f, |p| p.was);
        // The first slot is the one at the top, whichever place on the body its gun has.
        let slots = [*a, *b, *c, *d].map(|e| e.and_then(|e| wheel::face(e).map(|is| (e, is, game(&self.picker, e, is)))));
        for (_, _, was) in slots.into_iter().flatten() {
            if !self.picker.flags.iter().any(|f| f.0 == was.item) {
                self.picker.flags.push((was.item, was.flag));
            }
        }
        let held = equipped_object(&me, EQUIP_RIGHT_HAND).map(|o| o.2);
        let chosen: [Option<u32>; 4] = core::array::from_fn(|i| self.picker.at.filter(|_| self.picker.tile == Some(i)));
        let there = slots.map(|s| s.map(|s| s.2.weapon));
        // All long guns are in the slot at the left, unless the game has made none there.
        let left = slots[3].is_some();
        let long = if left { [None, logic::slot_gun(&self.picker.carried[2], chosen[3], held, there[3], there[2])] } else { logic::long_guns(&self.picker.carried[2], [chosen[2], chosen[3]], held, [there[2], there[3]]) };
        for i in 0..4 {
            if riding && i > 1 {
                // Long guns stay as the game has them.
                self.picker.faces[i] = None;
                continue;
            }
            let Some((entry, is, was)) = slots[i] else { continue };
            let gun = match i {
                0 | 1 => logic::slot_gun(&self.picker.carried[i], chosen[i], held, there[i], there[1 - i]),
                _ => long[i - 2],
            };
            self.picker.faces[i] = gun;
            let want = match gun {
                Some(gun) if gun == was.weapon => Some(was),
                Some(gun) => self.face_of(&me, gun, None),
                // No submachine gun, or the slot at the bottom: the fists. A slot for pistols without one stays as it is.
                None if i == 1 || i == 2 && left => self.face_of(&me, FISTS, Some(&was)),
                None => Some(was),
            };
            let Some(want) = want else { continue };
            if want == is {
                continue;
            }
            // First the copies the open wheel draws, while they are still known by what they were.
            let copies: Vec<usize> = wheel::copies().into_iter().filter(|&c| wheel::face(c).is_some_and(|f| f.item == is.item)).collect();
            for &c in &copies {
                wheel::set_face(c, want);
            }
            let done = wheel::set_face(entry, want);
            if !self.picker.flags.iter().any(|f| f.0 == want.item) {
                self.picker.flags.push((want.item, want.flag));
            }
            self.picker.painted.retain(|p| p.entry != entry);
            if want != was {
                self.picker.painted.push(Painted { entry, was, now: want });
            }
            let (from, to) = (String::from(self.name_of(Weapon::from_hash(is.weapon))), String::from(self.name_of(Weapon::from_hash(want.weapon))));
            self.note(format_args!("wheel: slot {i} showed {from}, now {to}: {done}, {} copies, open {open}", copies.len()));
        }
    }

    /// Gives the game its own entries back.
    fn unfill_slots(&mut self) {
        for p in core::mem::take(&mut self.picker.painted) {
            if wheel::face(p.entry) == Some(p.now) {
                let done = wheel::set_face(p.entry, p.was);
                self.note(format_args!("wheel: the game has {:08x} back: {done}", p.was.weapon));
            }
        }
        self.picker.faces = [None; 4];
    }

    /// The entry the wheel would have for a gun the player carries, or for the fists (`like`: an entry
    /// of the same character).
    fn face_of(&self, me: &Ped<'_>, gun: u32, like: Option<&wheel::Face>) -> Option<wheel::Face> {
        let weapon = Weapon::from_hash(gun);
        let item = match like {
            None => loadout_items(me, weapon).into_iter().find(|i| i.2)?.0,
            Some(f) => {
                // SAFETY: a live ped, its own inventory and the items in it.
                unsafe {
                    let inventory = engine::inventory(me.entity().address());
                    let mine = engine::rd::<usize>(item_of(me, f)? + ITEM_KEPT_BY);
                    let all = if inventory == 0 { Vec::new() } else { engine::find_items(inventory, gun) };
                    all.into_iter().find(|&i| engine::rd::<usize>(i + ITEM_KEPT_BY) == mine)?
                }
            }
        };
        // SAFETY: a live item of the player; its parts are there or 0.
        let (id, look) = unsafe {
            let id = [0x24, 0x20, 0x2C, 0x28].map(|o| engine::rd::<u32>(item + o));
            let parts = engine::rd::<usize>(item + ITEM_LOOK);
            (id, if parts == 0 { 0 } else { engine::rd::<u32>(parts + LOOK_NUMBER) })
        };
        let flag = self.picker.flags.iter().find(|f| f.0 == id).map_or(0, |f| f.1);
        Some(wheel::Face { weapon: gun, item: id, look, flag })
    }

    /// The guns the wheel shows at the top, beside it, and in the two slots of long guns. Each weapon
    /// keeps the number of its place, also one that is not worn there.
    fn on_wheel(&self, me: &Ped<'_>) -> [Option<u32>; 4] {
        let worn = worn_guns(me);
        let mut shown = worn;
        for weapon in loadout(me) {
            for (item, _, on) in loadout_items(me, weapon) {
                // SAFETY: `loadout_items` returns live items of the player.
                let at = unsafe { engine::rd::<i32>(item + ITEM_WORN_AT) };
                if let Some(i) = EQUIP_PLACES.iter().position(|&p| on && p == at) {
                    // Of two with the same place the wheel shows the one that isn't worn.
                    if worn[i] != Some(weapon.hash()) {
                        shown[i] = Some(weapon.hash());
                    }
                }
            }
        }
        shown
    }

    /// The equipped guns of a kind.
    fn guns_of(&self, g: &Game<'_>, kind: logic::Group) -> Vec<u32> {
        let Ok(me) = g.player() else { return Vec::new() };
        let known = &self.room.kinds()[usize::from(kind == logic::Group::Long)];
        let fits = |w: u32| {
            let smg = logic::is_smg(self.name_of(Weapon::from_hash(w)));
            known.contains(&w) && (kind == logic::Group::Long || smg == (kind == logic::Group::Smgs))
        };
        let mut guns: Vec<u32> = loadout(&me)
            .into_iter()
            .filter(|&w| fits(w.hash()) && loadout_items(&me, w).iter().any(|i| i.2))
            .map(|w| w.hash())
            .collect();
        guns.sort_unstable();
        guns.dedup();
        guns
    }

    fn draw_chosen(&mut self, g: &Game<'_>, now: u64) {
        let Some((gun, at, times)) = self.picker.chosen else { return };
        if now.saturating_sub(at) < if times == 0 { CHOSEN_MS } else { CHOSEN_AGAIN_MS } {
            return;
        }
        let Ok(me) = g.player() else { return };
        let held = equipped_object(&me, EQUIP_RIGHT_HAND).map(|o| o.2);
        self.picker.chosen = None;
        if held == Some(gun) {
            // The game may still be about to bring another one.
            self.picker.chosen = (times == 0).then_some((gun, now, 1));
            return;
        }
        if times > 1 {
            return;
        }
        let done = me.select_weapon(Weapon::from_hash(gun));
        let name = String::from(self.name_of(Weapon::from_hash(gun)));
        self.note(format_args!("wheel: draws {name}, in hand {held:x?}: {done:?}"));
        self.picker.chosen = done.is_ok().then_some((gun, now, times + 1));
    }

    /// Watches the guns' ammo. Giving a weapon back must not cost any.
    fn keep_ammo(&mut self, g: &Game<'_>) {
        let now = g.now_ms();
        if now < self.ammo_at + KEEP_LOADOUT_MS || g.cutscene_active() {
            return;
        }
        self.ammo_at = now;
        let Ok(me) = g.player() else { return };
        if !me.is_alive() || me.entity().address() != self.carry_of || now.saturating_sub(self.carry_since) < AMMO_CHECK_MS {
            return;
        }
        let ammo = self.count_ammo(&me);
        if self.ammo.is_empty() && !ammo.is_empty() {
            let text: Vec<String> = ammo.iter().map(|&(w, n)| format!("{} {n}", self.name_of(Weapon::from_hash(w)))).collect();
            self.note(format_args!("ammo: {text:?}"));
            self.refill(g, &me, &ammo);
        }
        for (gun, was, is) in logic::ammo_lost(&self.ammo, &ammo, AMMO_DROP) {
            let name = String::from(self.name_of(Weapon::from_hash(gun)));
            self.note(format_args!("ammo: {name} went from {was} to {is}"));
        }
        if let Some((at, before)) = self.ammo_before.take() {
            if now.saturating_sub(at) < AMMO_CHECK_MS {
                self.ammo_before = Some((at, before));
            } else {
                for (gun, was, is) in logic::ammo_lost(&before, &ammo, 1) {
                    let name = String::from(self.name_of(Weapon::from_hash(gun)));
                    let done = me.set_ammo(Weapon::from_hash(gun), was);
                    self.note(format_args!("ammo: {name} lost rounds when a weapon was given back, {is} instead of {was}: {done:?}"));
                }
            }
        }
        self.ammo = ammo;
    }

    /// The rounds for every gun carried; one entry for guns that share them.
    fn count_ammo(&self, me: &Ped<'_>) -> Vec<(u32, u32)> {
        let mut types = Vec::new();
        let mut all = Vec::new();
        for &gun in self.room.kinds().iter().flatten() {
            let weapon = Weapon::from_hash(gun);
            if me.has_weapon(weapon) != Ok(true) {
                continue;
            }
            let (Ok(Some(kind)), Ok(rounds)) = (me.ammo_type(weapon), me.ammo(weapon)) else { continue };
            if !types.contains(&kind) {
                types.push(kind);
                all.push((gun, rounds));
            }
        }
        all
    }

    /// Gives rounds back once, to guns that have none, as noted in the store: `gun:rounds`.
    fn refill(&mut self, g: &Game<'_>, me: &Ped<'_>, ammo: &[(u32, u32)]) {
        let Ok(key) = refill_key(me) else { return };
        let Some(text) = g.store().get(&key).filter(|t| !t.is_empty()) else { return };
        let _ = g.store().set(&key, "");
        for (gun, rounds) in logic::rounds(&text) {
            let empty = ammo.iter().any(|&(w, n)| w == gun && n == 0);
            let done = empty.then(|| me.set_ammo(Weapon::from_hash(gun), rounds));
            let name = String::from(self.name_of(Weapon::from_hash(gun)));
            self.note(format_args!("ammo: {rounds} rounds back for {name}: {done:?}"));
        }
    }

    /// Remembers which guns the game wears on the body, and over a restart too.
    fn learn_places(&mut self, g: &Game<'_>, me: &Ped<'_>) {
        let before = self.places;
        self.places.see(EQUIP_WORN.map(|p| Some(equipped_object(me, p)?.2).filter(|&w| is_gun(w))));
        if self.places == before {
            return;
        }
        let names: Vec<String> = self.places.hashes().iter().map(|&h| String::from(self.name_of(Weapon::from_hash(h)))).collect();
        self.note(format_args!("guns with a place on the body: {names:?}"));
        if let Ok(key) = places_key(me) {
            let _ = g.store().set(&key, &logic::hashes_text(&self.places.hashes()));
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
            || wheel_open(g);
        let items = loadout_items(&me, weapon);
        // Any item of it counts, wherever the game keeps it: there must never be two.
        let has = if items.is_empty() {
            carried(&me, weapon) > 0 || me.has_weapon(weapon) != Ok(false)
        } else {
            items.iter().any(|i| i.2) || self.bare.gone.contains(&weapon.hash())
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

    /// Gives back the weapons that are the player's for good, and keeps them on the wheel.
    fn keep_mine(&mut self, g: &Game<'_>) {
        let now = g.now_ms();
        if now < self.mine_at + KEEP_LOADOUT_MS {
            return;
        }
        self.mine_at = now;
        let Ok(me) = g.player() else { return };
        if !me.is_alive() {
            return;
        }
        let legend = legend_of(g, &me);
        let list: Vec<(u32, bool)> = mine_of(g, &me)
            .into_iter()
            .filter(|&w| Some(w) != legend)
            .map(|w| {
                let items = loadout_items(&me, w);
                let has = if items.is_empty() {
                    carried(&me, w) > 0 || me.has_weapon(w) != Ok(false)
                } else {
                    // Without the extra slots the game would put it away again at once, and a gun
                    // comes back only to a place of its own, which `keep_loadout` sees to.
                    !self.cfg.extra_slots || is_gun(w.hash()) || items.iter().any(|i| i.2)
                };
                (w.hash(), has)
            })
            .collect();
        let busy = self.thrown.is_some()
            || self.windup.is_some()
            || self.leaving.is_some()
            || self.dropping.is_some()
            || g.cutscene_active()
            || !matches!(me.vehicle(), Ok(None))
            || wheel_open(g);
        let Some(hash) = self.mine.due(me.entity().address(), &list, busy, now) else { return };
        let weapon = Weapon::from_hash(hash);
        let name = String::from(self.name_of(weapon));
        if !loadout_items(&me, weapon).is_empty() {
            let done = equip_from_loadout(&me, weapon);
            self.note(format_args!("permanent: {name} {weapon} was put away, equipped again: {done}"));
            return;
        }
        // A gun without a place would push out one of the others.
        if !self.cfg.cycle_guns && self.room.left_out(hash, worn_guns(&me)) {
            if !self.stay.contains(&hash) {
                self.stay.push(hash);
                self.note(format_args!("permanent: {name} waits, both places for its kind are taken"));
            }
            return;
        }
        self.ammo_before = Some((now, self.count_ammo(&me)));
        let done = add_quietly(&me, weapon);
        self.note(format_args!("permanent: {name} {weapon} was gone, given back: {done:?}"));
        if done.is_ok() {
            // Only melee weapons are known by their looks: guns on the ground stay there.
            self.clear_copies(g, weapon);
        }
    }

    /// While the weapon wheel is open with the legendary weapon in hand, marks its card in gold.
    fn mark_legend(&mut self, g: &Game<'_>) {
        let now = g.now_ms();
        let open = wheel_open(g);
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

    /// While seek is on, points at every weapon, valuable and collectable lying nearby. The marks are drawn over the picture, so
    /// walls don't hide them.
    fn mark_weapons(&mut self, g: &Game<'_>) {
        let now = g.now_ms();
        let buttons = game_pad(now).buttons;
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
        self.cover_strap(g.player().ok().as_ref().map(|me| &**me), false);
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
        self.seek_marks.release(g);
    }
}

struct Settings {
    state: Shared,
    /// The weapons on the open loadout page.
    stored: Vec<Weapon>,
    /// The legendary weapon's name, for its row.
    legend: String,
    /// The weapons on the open permanent loadout page.
    mine: Vec<Weapon>,
}

fn store_mine(g: &Game<'_>, me: &Ped<'_>, list: &[Weapon]) -> Result<()> {
    let hashes: Vec<u32> = list.iter().map(|w| w.hash()).collect();
    g.store().set(&mine_key(me)?, &logic::hashes_text(&hashes))
}

const PAGE_MAIN: u32 = 0;
const PAGE_TRUCK: u32 = 1;
const PAGE_MINE: u32 = 2;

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
const ROW_MINE: usize = 15;
const ROW_MORE: usize = 16;
const ROW_AMMO: usize = 17;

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
            Row::toggle("Reticle", c.marker)
                .description("Circle on the head. Red: clear throw. Amber: something is in the way."),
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
            Row::submenu("Permanent Loadout")
                .description("Make weapons you find yours for good, guns too. They stay on your wheel and come back if you lose them."),
            Row::toggle("Cycle Guns (Test)", c.cycle_guns)
                .description("Carry more than two sidearms and two long guns. On the wheel, highlight one and press LT or RT to go through them. The top is for pistols, the slot beside it for SMGs. Needs Extra Weapon Slots."),
            Row::action("Refill Ammo").description("Fills up the ammo of every gun you carry."),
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

    fn mine_page(&mut self, g: &Game<'_>) -> Result<Page> {
        let rows = self.mine_rows(g)?;
        Ok(Page::new(PAGE_MINE, "Permanent Loadout", rows))
    }

    fn mine_rows(&mut self, g: &Game<'_>) -> Result<Vec<Row>> {
        self.mine = mine_of(g, &*g.player()?);
        let mut rows = alloc::vec![Row::action("Add Weapon in Hand")
            .description("Hold a weapon you found and select this. It is then yours for good.")];
        rows.extend(self.mine.iter().map(|&w| {
            Row::toggle(self.weapon_name(w), true).description("Turn off to take it off the list. You keep the weapon, but it no longer comes back.")
        }));
        Ok(rows)
    }

    fn add_mine(&self, g: &Game<'_>) -> Result<()> {
        let me = g.player()?;
        let Some(weapon) = me.weapon_in_hand()? else { return g.notify("Hold the weapon you want to keep first.") };
        let (name, extra) = (self.weapon_name(weapon), self.state.borrow().cfg.extra_slots);
        let known = {
            let st = self.state.borrow();
            let model = st.weapons.iter().find(|w| w.weapon == weapon);
            let melee = holds_kind(&me, CARRY_KIND_MELEE) || model.is_some_and(is_melee);
            melee || is_gun(weapon.hash())
        };
        if !known {
            viper::log!("permanent: {name} {weapon} can't be added");
            return g.notify("This can't be added. Guns and melee weapons can.");
        }
        let mut list = mine_of(g, &me);
        if list.contains(&weapon) {
            return g.notify(&format!("{name} is already in your permanent loadout."));
        }
        list.push(weapon);
        store_mine(g, &me, &list)?;
        viper::log!("permanent: {name} {weapon} added, {} in all", list.len());
        g.notify(&if extra {
            format!("{name} is now in your permanent loadout.")
        } else {
            format!("{name} added. Turn on Extra Weapon Slots as well, to keep it on your wheel.")
        })
    }

    fn drop_mine(&self, g: &Game<'_>, weapon: Weapon) -> Result<()> {
        let me = g.player()?;
        let mut list = mine_of(g, &me);
        list.retain(|&w| w != weapon);
        store_mine(g, &me, &list)?;
        viper::log!("permanent: {weapon} taken off, {} in all", list.len());
        g.notify(&format!("{} is an ordinary weapon again.", self.weapon_name(weapon)))
    }

    fn keep_equipped(&self, g: &Game<'_>, weapon: Weapon, on: bool) -> Result<()> {
        let me = g.player()?;
        let mut kept = kept_equipped(g, &me);
        kept.retain(|&w| w != weapon);
        if on {
            kept.push(weapon);
            let mut st = self.state.borrow_mut();
            st.stowed.forget(weapon.hash());
            g.store().set(&stowed_key(&me)?, &logic::hashes_text(st.stowed.list()))?;
        }
        let hashes: Vec<u32> = kept.iter().map(|w| w.hash()).collect();
        g.store().set(&keep_key(&me)?, &logic::hashes_text(&hashes))?;
        viper::log!("keep equipped: {weapon} {on}, {} in all", kept.len());
        if on && !self.state.borrow().cfg.extra_slots {
            return g.notify("Turn on Extra Weapon Slots as well.");
        }
        let st = self.state.borrow();
        if on && is_gun(weapon.hash()) && !st.places.has(weapon.hash()) && !(st.cfg.cycle_guns && st.room.knows(weapon.hash())) {
            return g.notify("Equip this gun at your vehicle once. After that it is kept while it has a place on you: two long guns and two sidearms fit.");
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
            Event::Selected { page: PAGE_MAIN, row: ROW_MINE } => {
                let page = self.mine_page(g)?;
                menu.push(page);
                return Ok(());
            }
            Event::Selected { page: PAGE_MINE, row } | Event::Toggled { page: PAGE_MINE, row, .. } => {
                match row.checked_sub(1) {
                    None => self.add_mine(g)?,
                    Some(i) => {
                        let Some(&weapon) = self.mine.get(i) else { return Ok(()) };
                        self.drop_mine(g, weapon)?;
                    }
                }
                let rows = self.mine_rows(g)?;
                if let Some(page) = menu.page_mut() {
                    page.set_rows(rows);
                }
                return Ok(());
            }
            Event::Selected { page: PAGE_MAIN, row: ROW_AMMO } => {
                let me = g.player()?;
                let mut filled = 0;
                for weapon in loadout(&me) {
                    // Weapons without ammo are passed over.
                    let (Ok(have), Ok(most)) = (me.ammo(weapon), me.max_ammo(weapon)) else { continue };
                    if !is_gun(weapon.hash()) || me.has_weapon(weapon) != Ok(true) || have >= most {
                        continue;
                    }
                    let done = me.set_ammo(weapon, most);
                    viper::log!("refill: {weapon} from {have} to {most}: {done:?}");
                    filled += u32::from(done.is_ok());
                }
                return g.notify(if filled > 0 { "Ammo refilled." } else { "Your guns are full already." });
            }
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
                Event::Toggled { row: ROW_MORE, on, .. } => c.cycle_guns = on,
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

    m.mod_menu(Settings { state: state.clone(), stored: Vec::new(), legend: String::new(), mine: Vec::new() });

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
        let (st, picking) = (st.clone(), st.clone());
        g.every(16, move |g| {
            st.borrow_mut().tick(g);
            Ok(Flow::Continue)
        });
        let st = picking.clone();
        g.every(LIST_EVERY_MS, move |g| {
            let mut st = st.borrow_mut();
            st.pick_gun(g);
            Ok(Flow::Continue)
        });
        Ok(())
    });

    m.on_unload(move |g| {
        wheel::leave_out(|_| true);
        wheel::stop();
        state.borrow_mut().unfill_slots();
        state.borrow_mut().dress_body(g);
        state.borrow_mut().unload(g);
        Ok(())
    });
}
