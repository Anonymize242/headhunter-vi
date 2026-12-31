//! The parts that don't touch the game: picking a target, the throw's path, projecting the marker.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use viper::Vec3;

/// How much distance counts against a target, next to its angle.
const DISTANCE_WEIGHT: f32 = 0.004;
/// How much an angle up or down counts next to one to the side: people on a balcony or down a ramp
/// are picked as readily as those on the level.
const VERTICAL_WEIGHT: f32 = 0.35;
/// Once on the target, the camera makes up for its movement in about this long (seconds).
const TURN_TIME: f32 = 0.05;
/// How far to the side a flick of the stick looks for another target (radians).
const SWITCH_ANGLE: f32 = 1.2;
/// The weapon hits when it is this close to the aim point (metres).
const HIT_RADIUS: f32 = 0.25;

/// How far off the crosshair something is, from its angles to the side and up or down (radians):
/// about `1 - cos(angle)`.
pub fn off_axis(yaw: f32, pitch: f32) -> f32 {
    let pitch = pitch * VERTICAL_WEIGHT;
    (yaw * yaw + pitch * pitch) * 0.5
}

/// Added to an animal's score: with both about equally near the crosshair (some 4 degrees), the
/// person is locked and not their dog.
pub const ANIMAL_WEIGHT: f32 = 0.003;

/// A target's score, lower is better; `None` outside the cone or the range.
pub fn score(off_axis: f32, cone: f32, distance: f32, range: f32) -> Option<f32> {
    (off_axis <= cone && distance <= range).then(|| off_axis + DISTANCE_WEIGHT * distance / range)
}

/// How far to turn the camera in `dt` seconds when it is `error` radians off: most of the way in a
/// few frames, without ever passing the target.
pub fn turn(error: f32, dt: f32) -> f32 {
    error * (dt / TURN_TIME).clamp(0.0, 1.0)
}

/// The nearest target to the right (or left) of the current view, from each one's angle to it
/// (radians, positive to the left).
pub fn beside(angles: impl Iterator<Item = f32>, right: bool) -> Option<usize> {
    angles
        .map(|a| if right { -a } else { a })
        .enumerate()
        .filter(|&(_, a)| a > 0.01 && a < SWITCH_ANGLE)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// Tops of a throw's arc above the straight line, as a part of its length: the first that is clear
/// is used, so a throw goes flat under a low ceiling.
pub const ARC_HEIGHTS: [f32; 3] = [0.05, 0.02, 0.0];

/// How far above the straight line a throw is, `t` (0 to 1) of the way along.
fn lift(top: f32, t: f32) -> Vec3 {
    Vec3::UP * (4.0 * top * t * (1.0 - t))
}

/// A point on the path of a throw at a target standing still.
pub fn arc_point(from: Vec3, to: Vec3, height: f32, t: f32) -> Vec3 {
    from + (to - from) * t + lift(from.distance(to) * height, t)
}

/// A thrown weapon homing in on a point that may move.
#[derive(Clone, Copy, Debug)]
pub struct Flight {
    /// On the straight line to the target; `pos` is this plus the arc.
    base: Vec3,
    pub pos: Vec3,
    travelled: f32,
    speed: f32,
    /// How far the arc rises above the straight line, in metres.
    top: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Flying,
    Arrived,
}

impl Flight {
    pub fn new(from: Vec3, to: Vec3, height: f32, speed: f32) -> Self {
        Self { base: from, pos: from, travelled: 0.0, speed, top: from.distance(to) * height }
    }

    /// Moves the weapon `dt` seconds towards `goal`.
    pub fn step(&mut self, goal: Vec3, dt: f32) -> Step {
        let to = goal - self.base;
        let left = to.length();
        let advance = self.speed * dt;
        if left <= advance + HIT_RADIUS {
            self.base = goal;
            self.pos = goal;
            return Step::Arrived;
        }
        self.base = self.base + to * (advance / left);
        self.travelled += advance;
        let t = self.travelled / (self.travelled + left - advance);
        self.pos = self.base + lift(self.top, t);
        Step::Flying
    }
}

/// Where a world point is on a `width` x `height` screen: x, y and depth in metres. `None` when it
/// is behind the camera or off the screen.
pub fn project(
    camera: Vec3,
    [right, forward, up]: [Vec3; 3],
    tan_half_fov: f32,
    (width, height): (f32, f32),
    point: Vec3,
) -> Option<(f32, f32, f32)> {
    let d = point - camera;
    let depth = d.dot(forward);
    if depth <= 0.35 {
        return None;
    }
    let x = d.dot(right) / (depth * tan_half_fov * width / height);
    let y = d.dot(up) / (depth * tan_half_fov);
    if !(x.abs() <= 1.0 && y.abs() <= 1.0) {
        return None;
    }
    Some(((0.5 + 0.5 * x) * width, (0.5 - 0.5 * y) * height, depth))
}

/// Whether a weapon's (English) name says it cuts or stabs.
pub fn is_blade(name: &str) -> bool {
    const WORDS: &[&str] = &[
        "knife", "machete", "hatchet", "axe", "blade", "dagger", "katana", "sword", "cleaver", "sickle", "scythe",
        "razor", "scissors", "screwdriver", "ice pick", "shiv", "spear", "stiletto", "shears", "box cutter", "scalpel",
        "saber", "sabre", "cutlass", "rapier", "kukri", "karambit", "bayonet", "tomahawk", "pitchfork", "chisel",
        "hacksaw", "handsaw", "skewer", "spike", "throwing star", "shuriken", "broken bottle", "needle",
    ];
    let name = name.to_lowercase();
    WORDS.iter().any(|w| name.contains(w))
}

/// Whether a gun's name is that of a submachine gun or machine pistol. Special versions keep the
/// model's name ("Chromium W-10").
pub fn is_smg(name: &str) -> bool {
    const MODELS: &[&str] = &["VF5", "VF5C", "Vatra", "W-10", "DW-9", "DSG", "PD-90"];
    name.split_whitespace().any(|w| MODELS.iter().any(|m| m.eq_ignore_ascii_case(w))) || name.to_lowercase().ends_with("type 9")
}

/// Which of the guns a slot seems to show it really does. A slot that was replaced is still there for a
/// while, so it is the one that came last. `was` is what there was before, `last` the answer to that.
pub fn shown_last(is: &[(usize, u32)], was: &[(usize, u32)], last: Option<(usize, u32)>) -> Option<(usize, u32)> {
    let new = is.iter().rev().find(|i| !was.contains(i)).copied();
    new.or(last.filter(|l| is.contains(l))).or(is.last().copied())
}

/// Tells from the player's own presses of both sticks whether seek is on.
#[derive(Default)]
pub struct SeekPress {
    down: bool,
    until: u64,
}

/// How long the game keeps seek on after a press.
pub const SEEK_LASTS_MS: u64 = 6_000;

impl SeekPress {
    /// `both`: both sticks are pressed in now. `can`: the player can use seek at all.
    pub fn update(&mut self, both: bool, can: bool, now: u64) -> bool {
        let pressed = both && !self.down;
        self.down = both;
        if !can {
            self.until = 0;
        } else if pressed {
            self.until = if now < self.until { 0 } else { now + SEEK_LASTS_MS };
        }
        now < self.until
    }
}

/// What seek points at; the number is the marker movie's colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Find {
    /// Red.
    Weapon = 0,
    /// Blue.
    Collectable = 1,
    /// Amber.
    Cash = 2,
}

const CASH_WORDS: &[&str] = &[
    "cash", "money", "dollar", "wallet", "purse", "jewel", "jewellery", "gold", "silver", "platinum", "diamond", "ruby", "emerald",
    "sapphire", "pearl", "necklace", "bracelet", "watch", "ring", "rings", "earring", "earrings", "chain", "gem", "gems", "bond", "bonds",
    "valuable", "valuables",
];
const COLLECTABLE_WORDS: &[&str] = &[
    "collectable", "collectible", "card", "cards", "figure", "figurine", "token", "relic", "artifact", "artefact", "trophy", "souvenir",
    "postcard", "idol", "statue", "statuette", "badge", "coin", "coins", "antique", "photo", "photograph", "record", "vinyl", "comic",
    "magazine", "book", "journal", "letter", "note", "newspaper", "map", "treasure", "shell", "shells", "toy", "stamp",
];

/// Sorts what isn't a weapon by its name in the game; `None` for food, ammo and junk. Whole words
/// only: a "Spring" is no ring.
pub fn find_by_name(name: &str) -> Option<Find> {
    let name = name.to_ascii_lowercase();
    let has = |list: &[&str]| name.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| list.contains(&w));
    if has(&["ammo", "rounds", "shotgun", "gauge", "cartridge", "cartridges"]) {
        None
    } else if has(CASH_WORDS) {
        Some(Find::Cash)
    } else if has(COLLECTABLE_WORDS) {
        Some(Find::Collectable)
    } else {
        None
    }
}

/// Stores of an inventory: weapons on the player, in their vehicle, and owned for good.
pub const ON_PLAYER: u32 = 0x1D27_57A5;
pub const IN_VEHICLE: u32 = 0xB0D7_7466;
pub const OWNED: u32 = 0x7A78_C04D;
/// Where a weapon goes when the player takes it out of the vehicle.
pub const TAKEN: u32 = 0x2AE8_F328;
/// The mark of an equipped weapon, and of one that was put away, with the character's number.
pub const EQUIPPED: u32 = 0xC000_0000;
pub const PUT_AWAY: u32 = 0xC000_0100;
const LUCIA: u64 = 0x6B13_B6B4_3F95_9856;

/// The number items carry for the character with this model.
pub fn owner_of(model: u64) -> u32 {
    if model == LUCIA {
        2
    } else {
        3
    }
}

/// Whether an item is equipped; `None` unless it is a loadout weapon of `who`, marked in a way
/// that is known.
pub fn equipped(place: u32, mark: u32, owner: u32, who: u32) -> Option<bool> {
    match (place, mark) {
        (ON_PLAYER | IN_VEHICLE | TAKEN, m) if m == EQUIPPED | who => Some(true),
        (ON_PLAYER | IN_VEHICLE | TAKEN, m) if m == PUT_AWAY | who => Some(false),
        (OWNED, m) if owner == EQUIPPED | who && m == owner => Some(true),
        (OWNED, 0) if owner == EQUIPPED | who => Some(false),
        _ => None,
    }
}

/// Which weapons the game put away only because the player took another one.
#[derive(Default)]
pub struct Carry {
    /// Equipped when last seen.
    on: Vec<u32>,
    /// Loose on the player when last seen.
    loose: Vec<u32>,
    /// To be equipped again.
    want: Vec<u32>,
    /// Equipped again lately, and when: a weapon the game keeps putting away is given up on.
    done: Vec<(u32, u64)>,
}

impl Carry {
    const TRIES: usize = 4;
    const TRIES_MS: u64 = 15_000;

    /// Takes in what is equipped, what is put away, and which of those are loose on the player.
    /// A weapon that was put away as another one was equipped, or while riding, is wanted back; so
    /// is a loose one first seen put away, as nothing in the game can draw it. One that was put
    /// away alone was the player's choice.
    pub fn see(&mut self, on: Vec<u32>, away: &[u32], loose: Vec<u32>, rode: bool) {
        let swapped = rode || on.iter().any(|w| !self.on.contains(w));
        for &w in away {
            let left = self.on.contains(&w) && swapped;
            let stuck = loose.contains(&w) && !self.loose.contains(&w) && !self.on.contains(&w);
            if (left || stuck) && !self.want.contains(&w) {
                self.want.push(w);
            }
        }
        self.want.retain(|w| away.contains(w));
        self.on = on;
        self.loose = loose;
    }

    pub fn wanted(&self) -> &[u32] {
        &self.want
    }

    /// Whether to equip this weapon again now; counts the try.
    pub fn again(&mut self, weapon: u32, now: u64) -> bool {
        self.done.retain(|d| now.saturating_sub(d.1) < Self::TRIES_MS);
        self.want.retain(|w| *w != weapon);
        if self.done.iter().filter(|d| d.0 == weapon).count() >= Self::TRIES {
            return false;
        }
        self.done.push((weapon, now));
        if !self.on.contains(&weapon) {
            self.on.push(weapon);
        }
        true
    }
}

/// Guns the player put away at their vehicle. They stay there until the player takes them again,
/// whatever else is set to come back.
#[derive(Default)]
pub struct Stowed {
    list: Vec<u32>,
    /// Guns equipped when last seen.
    on: Vec<u32>,
    /// The last one put away, and when.
    last: Option<(u32, u64)>,
}

impl Stowed {
    /// Taking another gun into the same slot puts the first one away a moment before.
    const SWAP_MS: u64 = 1000;

    /// After a load the game moves weapons about by itself.
    pub const SETTLE_MS: u64 = 15_000;

    pub fn new(list: Vec<u32>) -> Self {
        Self { list, on: Vec::new(), last: None }
    }

    /// Takes in the guns that are equipped and those put away; returns whether the list changed.
    /// `game`: the game may have put them away itself. It also does when another gun is taken.
    pub fn see(&mut self, on: Vec<u32>, away: &[u32], game: bool, now: u64) -> bool {
        let before = self.list.len();
        self.list.retain(|w| !on.contains(w));
        let taken = on.iter().any(|w| !self.on.contains(w));
        if let Some((gun, _)) = self.last.filter(|l| taken && now.saturating_sub(l.1) <= Self::SWAP_MS) {
            self.list.retain(|&w| w != gun);
        }
        let mut changed = self.list.len() != before;
        if !game && !taken {
            for &w in away.iter().filter(|w| self.on.contains(w)) {
                if !self.list.contains(&w) {
                    self.list.push(w);
                    self.last = Some((w, now));
                    changed = true;
                }
            }
        }
        self.on = on;
        changed
    }

    pub fn has(&self, gun: u32) -> bool {
        self.list.contains(&gun)
    }

    pub fn forget(&mut self, gun: u32) {
        self.list.retain(|&w| w != gun);
    }

    /// The mod itself put this gun away: the player didn't leave it.
    pub fn not_left(&mut self, gun: u32) {
        self.forget(gun);
        self.on.retain(|&w| w != gun);
    }

    pub fn list(&self) -> &[u32] {
        &self.list
    }
}

/// Which guns are sidearms and which are long guns. The game has places on the body for two of each.
#[derive(Default)]
pub struct Room {
    /// Guns seen in the places of sidearms, and in those of long guns.
    kinds: [Vec<u32>; 2],
}

impl Room {
    /// Pistols are about 0.2 m long, rifles and shotguns about 1 m.
    const LONG: f32 = 0.45;

    pub fn new(sidearms: Vec<u32>, long: Vec<u32>) -> Self {
        Self { kinds: [sidearms, long] }
    }

    pub fn kinds(&self) -> &[Vec<u32>; 2] {
        &self.kinds
    }

    fn kind(&self, gun: u32) -> Option<usize> {
        self.kinds.iter().position(|k| k.contains(&gun))
    }

    pub fn knows(&self, gun: u32) -> bool {
        self.kind(gun).is_some()
    }

    /// Learns the kind of the guns worn; returns whether something is new.
    pub fn learn(&mut self, worn: [Option<u32>; 4]) -> bool {
        let mut new = false;
        for (i, gun) in worn.into_iter().enumerate() {
            if let Some(gun) = gun.filter(|&g| self.kind(g) != Some(i / 2)) {
                self.kinds[1 - i / 2].retain(|&g| g != gun);
                self.kinds[i / 2].push(gun);
                new = true;
            }
        }
        new
    }

    /// Tells the kind of a gun never worn yet, such as one just picked up, by how long it is in
    /// metres. Where the game then wears it counts for more. Returns whether something is new.
    pub fn measure(&mut self, gun: u32, length: f32) -> bool {
        if self.knows(gun) || !(0.05..3.0).contains(&length) {
            return false;
        }
        self.kinds[(length >= Self::LONG) as usize].push(gun);
        true
    }

    /// Whether this gun has no place, and both of its kind are taken by others.
    pub fn left_out(&self, gun: u32, worn: [Option<u32>; 4]) -> bool {
        let Some(k) = self.kind(gun) else { return false };
        !worn.contains(&Some(gun)) && worn[k * 2..k * 2 + 2].iter().all(|w| w.is_some())
    }
}

/// The guns taken off the body while they aren't wanted there. An invisible one still counts for the
/// game: people and the police react to it. They go into the loadout, and come back for the wheel.
#[derive(Default)]
pub struct Bare {
    /// Guns to take off, seen since.
    seen: Option<(Vec<u32>, u64)>,
    pub gone: Vec<u32>,
    /// Whether they went because the hands are empty, not only out of the left hand.
    all: bool,
    /// The game won't have these put away.
    pub off: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BareStep {
    TakeOff(Vec<u32>),
    GiveBack(Vec<u32>),
}

impl Bare {
    /// The game may only be moving a gun from one place to another.
    const STILL_MS: u64 = 400;

    /// `off_body`: the guns that shouldn't be on the body, and whether these are all of them; `None`
    /// while the player needs them, above all for the wheel.
    pub fn update(&mut self, off_body: Option<(Vec<u32>, bool)>, now: u64) -> Option<BareStep> {
        let back = match &off_body {
            None => true,
            Some((_, all)) => self.all && !all,
        };
        if back {
            self.seen = None;
            self.all = false;
            return (!self.gone.is_empty()).then(|| BareStep::GiveBack(self.gone.clone()));
        }
        let (guns, all) = off_body?;
        let guns: Vec<u32> = guns.into_iter().filter(|g| !self.gone.contains(g) && !self.off.contains(g)).collect();
        if guns.is_empty() {
            self.seen = None;
            return None;
        }
        match &self.seen {
            Some((before, since)) if *before == guns => {
                if now.saturating_sub(*since) < Self::STILL_MS {
                    return None;
                }
            }
            _ => {
                self.seen = Some((guns, now));
                return None;
            }
        }
        self.seen = None;
        self.all = all;
        Some(BareStep::TakeOff(guns))
    }
}

/// The mark of an item the player put away, by the store it is in; `None` for stores not known.
pub fn put_away_mark(place: u32, who: u32) -> Option<u32> {
    match place {
        OWNED => Some(0),
        ON_PLAYER | IN_VEHICLE | TAKEN => Some(PUT_AWAY | who),
        _ => None,
    }
}

/// Putting one gun out of sight from the weapon wheel: a click while the wheel is open, on the gun
/// that is then chosen. Until it is drawn again, it is not seen on the body.
#[derive(Default)]
pub struct Stow {
    open: bool,
    /// The click was made: the gun chosen as the wheel closes is put away.
    marked: bool,
    closed_at: u64,
    /// What has been in the hand, and since when.
    held: (Option<u32>, u64),
    /// Guns out of sight, and when each was put there.
    away: Vec<(u32, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StowStep {
    Marked(bool),
    /// Empty the hands of this gun.
    PutAway(u32),
}

impl Stow {
    /// The gun must have been in the hand this long: the last one may still be there at first.
    const SETTLE_MS: u64 = 500;
    const GIVE_UP_MS: u64 = 3000;
    /// Holstering takes a moment, in which the gun is still in the hand.
    const HOLSTER_MS: u64 = 2000;

    pub fn update(&mut self, open: bool, click: bool, held: Option<u32>, now: u64) -> Option<StowStep> {
        if held != self.held.0 {
            self.held = (held, now);
        }
        // One that is drawn again is seen again.
        self.away.retain(|a| held != Some(a.0) || now.saturating_sub(a.1) < Self::HOLSTER_MS && self.held.1 <= a.1);
        if open {
            if !self.open {
                self.marked = false;
            }
            self.open = true;
            if click {
                self.marked = !self.marked;
                return Some(StowStep::Marked(self.marked));
            }
            return None;
        }
        if core::mem::take(&mut self.open) {
            self.closed_at = now;
        }
        if !self.marked {
            return None;
        }
        if now.saturating_sub(self.closed_at) > Self::GIVE_UP_MS {
            self.marked = false;
            return None;
        }
        let weapon = held?;
        if now.saturating_sub(self.closed_at.max(self.held.1)) < Self::SETTLE_MS {
            return None;
        }
        self.marked = false;
        self.put_away(weapon, now);
        Some(StowStep::PutAway(weapon))
    }

    pub fn put_away(&mut self, weapon: u32, now: u64) {
        self.away.retain(|a| a.0 != weapon);
        self.away.push((weapon, now));
    }

    pub fn is_away(&self, weapon: u32) -> bool {
        self.away.iter().any(|a| a.0 == weapon)
    }
}

/// The one melee weapon that always comes back: when to give it again.
#[derive(Default)]
pub struct Legend {
    weapon: u32,
    missing_since: Option<u64>,
    tried_at: Option<u64>,
}

impl Legend {
    /// Long enough to pick a thrown one up, or for the game to finish what it does with it.
    pub const RETURN_MS: u64 = 4000;
    const RETRY_MS: u64 = 5000;

    /// True when it is to be given back now. `busy`: it is in the air, or this isn't the time.
    pub fn update(&mut self, weapon: u32, has: bool, busy: bool, now: u64) -> bool {
        if weapon != self.weapon {
            *self = Legend { weapon, ..Legend::default() };
        }
        if has || busy {
            self.missing_since = None;
            if has {
                self.tried_at = None;
            }
            return false;
        }
        let since = *self.missing_since.get_or_insert(now);
        if now.saturating_sub(since) < Self::RETURN_MS
            || self.tried_at.is_some_and(|t| now.saturating_sub(t) < Self::RETRY_MS)
        {
            return false;
        }
        self.tried_at = Some(now);
        true
    }
}

/// The weapons the player made theirs for good: which one to give back or equip again now.
#[derive(Default)]
pub struct Mine {
    ped: usize,
    since: u64,
    each: Vec<Legend>,
}

impl Mine {
    /// After a load or a change of character the weapons take a while to be there.
    pub const SETTLE_MS: u64 = 15_000;

    /// `weapons`: each of them, and whether the player has it. One at a time.
    pub fn due(&mut self, ped: usize, weapons: &[(u32, bool)], busy: bool, now: u64) -> Option<u32> {
        if ped != self.ped {
            *self = Mine { ped, since: now, each: Vec::new() };
        }
        let busy = busy || now.saturating_sub(self.since) < Self::SETTLE_MS;
        self.each.retain(|l| weapons.iter().any(|w| w.0 == l.weapon));
        for &(weapon, has) in weapons {
            let at = self.each.iter().position(|l| l.weapon == weapon).unwrap_or_else(|| {
                self.each.push(Legend { weapon, ..Legend::default() });
                self.each.len() - 1
            });
            if self.each[at].update(weapon, has, busy, now) {
                return Some(weapon);
            }
        }
        None
    }
}

/// The guns the game itself put in its places on the body: two sidearms, two long guns. A gun that
/// is only marked as equipped gets no place, and falls out of the hand when it is aimed.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Places([u32; 4]);

impl Places {
    pub fn new(hashes: &[u32]) -> Self {
        let mut p = Self::default();
        for (place, &h) in p.0.iter_mut().zip(hashes) {
            *place = h;
        }
        p
    }

    pub fn hashes(&self) -> [u32; 4] {
        self.0
    }

    /// Takes in what is worn now. An empty place keeps its gun: that one is in the hand, or away.
    pub fn see(&mut self, worn: [Option<u32>; 4]) {
        for (i, w) in worn.into_iter().enumerate() {
            if let Some(w) = w {
                self.0.iter_mut().filter(|p| **p == w).for_each(|p| *p = 0);
                self.0[i] = w;
            }
        }
    }

    pub fn has(&self, gun: u32) -> bool {
        gun != 0 && self.0.contains(&gun)
    }

    /// Whether a gun that was put away can come back: it had a place, and no gun without one is
    /// equipped that may be about to take it.
    pub fn can_return(&self, gun: u32, equipped: &[u32]) -> bool {
        self.has(gun) && equipped.iter().all(|&e| self.has(e))
    }
}

pub fn hashes(text: &str) -> Vec<u32> {
    text.split_whitespace().filter_map(|h| u32::from_str_radix(h, 16).ok()).collect()
}

/// How the sidearms worn get their right places: a pistol in the first (the top of the wheel), a
/// submachine gun in the second. A gun that is drawn leaves its place, and the game puts one there
/// that has none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    /// The submachine gun leaves the first place to a pistol.
    Top { sub: u32 },
    /// The pistol leaves the second place to a submachine gun.
    Beside { pistol: u32, sub: u32 },
}

pub fn sort(room: &Room, carried: &[u32], worn: [Option<u32>; 4], smg: impl Fn(u32) -> bool) -> Option<Sort> {
    let waiting = |want: bool| {
        let mut guns = carried.iter().copied().filter(|&g| room.kinds()[0].contains(&g) && smg(g) == want);
        guns.find(|&g| !worn.contains(&Some(g)))
    };
    let (top, beside) = (worn[0]?, worn[1]?);
    match (smg(top), smg(beside)) {
        (true, _) if waiting(false).is_some() => Some(Sort::Top { sub: top }),
        (false, false) => waiting(true).map(|sub| Sort::Beside { pistol: beside, sub }),
        _ => None,
    }
}

/// The guns of one kind of slot on the wheel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Pistols,
    Smgs,
    Long,
}

/// The slot a stick points at: 0 at the top, then clockwise to 7. `None` near the middle.
pub fn slot(x: i16, y: i16) -> Option<usize> {
    let (x, y) = (f32::from(x), f32::from(y));
    if x * x + y * y < 16_000.0 * 16_000.0 {
        return None;
    }
    // tan 22.5 degrees: a slot is 45 degrees wide.
    const HALF: f32 = 0.414_213_56;
    let (ax, ay) = (x.abs(), y.abs());
    Some(match (ax < ay * HALF, ay < ax * HALF) {
        (true, _) => if y > 0.0 { 0 } else { 4 },
        (_, true) => if x > 0.0 { 2 } else { 6 },
        _ => match (x > 0.0, y > 0.0) {
            (true, true) => 1,
            (true, false) => 3,
            (false, false) => 5,
            (false, true) => 7,
        },
    })
}

/// Whether the game sees the attack button held, this long after the press: for a tap, and for another
/// one now and then in case it didn't take the first, as when it was still going into aiming.
pub fn tapped(since: u64, tap: u64) -> bool {
    const AGAIN_AFTER: u64 = 1000;
    const EVERY: u64 = 700;
    since < tap || since >= AGAIN_AFTER && (since - AGAIN_AFTER) % EVERY < 2 * tap
}

/// Where the `call` at `rva` goes, given its bytes.
pub fn calls(rva: u32, code: [u8; 5]) -> Option<u32> {
    let far = i32::from_le_bytes([code[1], code[2], code[3], code[4]]);
    (code[0] == 0xE8).then(|| (rva + 5).wrapping_add_signed(far))
}

/// Which gun a slot for sidearms shows: the one chosen there, the one in the hand, the one the game
/// has there, the one it has in the other slot, or any. Only guns of the slot's kind.
pub fn slot_gun(guns: &[u32], chosen: Option<u32>, held: Option<u32>, there: Option<u32>, other: Option<u32>) -> Option<u32> {
    [chosen, held, there, other].into_iter().flatten().find(|g| guns.contains(g)).or(guns.first().copied())
}

/// Which guns the two slots of long guns show: what was chosen there, else what the game has there.
/// One in the hand that has neither slot gets the second. Never the same in both.
pub fn long_guns(guns: &[u32], chosen: [Option<u32>; 2], held: Option<u32>, there: [Option<u32>; 2]) -> [Option<u32>; 2] {
    let mut out = chosen;
    if let Some(h) = held.filter(|h| guns.contains(h) && !chosen.contains(&Some(*h)) && !there.contains(&Some(*h))) {
        if let Some(free) = [1, 0].into_iter().find(|&i| out[i].is_none()) {
            out[free] = Some(h);
        }
    }
    for i in 0..2 {
        if out[i].is_none() {
            let mut any = [there[i], there[1 - i]].into_iter().flatten().chain(guns.iter().copied());
            out[i] = any.find(|g| !out.contains(&Some(*g)));
        }
    }
    out
}

/// The gun a slot stands for until another is chosen: the one the wheel shows there, else the one in the
/// hand, else the first.
pub fn first_gun(guns: &[u32], shown: [Option<u32>; 4], held: Option<u32>, group: Group) -> Option<u32> {
    let place = match group {
        Group::Pistols => shown[0],
        Group::Smgs => shown[1],
        Group::Long => None,
    };
    [place, held].into_iter().flatten().find(|g| guns.contains(g)).or(guns.first().copied())
}

/// The row after or before `at` of `len`, round and round.
pub fn next_row(at: usize, len: usize, forward: bool) -> usize {
    (at + if forward { 1 } else { len.max(1) - 1 }) % len.max(1)
}

/// Guns with fewer rounds than before, by `least` or more, or none left: gun, before, now.
pub fn ammo_lost(before: &[(u32, u32)], now: &[(u32, u32)], least: u32) -> Vec<(u32, u32, u32)> {
    let find = |gun| now.iter().find(|n| n.0 == gun).map(|n| n.1);
    before.iter().filter_map(|&(gun, was)| Some((gun, was, find(gun)?))).filter(|&(_, was, is)| is.saturating_add(least) <= was).collect()
}

/// `gun:rounds` pairs, the gun in hexadecimal.
pub fn rounds(text: &str) -> Vec<(u32, u32)> {
    let pair = |t: &str| t.split_once(':').and_then(|(g, n)| Some((u32::from_str_radix(g, 16).ok()?, n.parse().ok()?)));
    text.split_whitespace().filter_map(pair).collect()
}

pub fn hashes_text(hashes: &[u32]) -> String {
    hashes.iter().map(|h| format!("{h:08x}")).collect::<Vec<_>>().join(" ")
}

/// The game's mask of clothing pieces that are not drawn, with the gun strap's bit set or cleared.
/// `was`: where this mod set a bit and the mask it left. When the game has written the mask since,
/// that bit is the game's own.
pub fn strap_mask(mask: [u32; 2], was: Option<(usize, [u32; 2])>, place: Option<usize>) -> [u32; 2] {
    let mut out = mask;
    if let Some((i, _)) = was.filter(|w| w.1 == mask && Some(w.0) != place) {
        out[i >> 5 & 1] &= !(1 << (i & 31));
    }
    if let Some(i) = place {
        out[i >> 5 & 1] |= 1 << (i & 31);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FWD: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    const CONE: f32 = 0.095;

    #[test]
    fn a_target_outside_the_cone_or_range_is_never_locked() {
        assert_eq!(score(off_axis(0.8, 0.0), CONE, 7.0, 25.0), None);
        let ahead = off_axis(0.0, 0.0);
        assert_eq!(score(ahead, CONE, 30.0, 25.0), None);
        assert!(score(ahead, CONE, 20.0, 25.0).is_some());
        assert_eq!(score(f32::NAN, CONE, 5.0, 25.0), None);
        assert_eq!(score(off_axis(3.14, 0.0), CONE, 5.0, 25.0), None);
    }

    #[test]
    fn people_above_and_below_are_locked_too() {
        for pitch in [-1.0, -0.5, 0.5, 1.0] {
            assert!(score(off_axis(0.05, pitch), CONE, 10.0, 25.0).is_some(), "{pitch}");
        }
        assert!(off_axis(0.0, 0.3) < off_axis(0.3, 0.0));
    }

    #[test]
    fn a_throw_up_or_down_ends_on_the_head() {
        for z in [-12.0, 0.0, 12.0] {
            for height in ARC_HEIGHTS {
                let head = Vec3::new(4.0, 9.0, z);
                let mut f = Flight::new(Vec3::new(0.0, 0.0, 1.7), head, height, 36.0);
                let mut steps = 0;
                while f.step(head, 1.0 / 60.0) == Step::Flying {
                    steps += 1;
                    assert!(steps < 60, "over a second");
                }
                assert_eq!(f.pos, head);
            }
        }
    }

    #[test]
    fn the_camera_settles_on_the_target_without_passing_it() {
        for dt in [1.0 / 60.0, 1.0 / 30.0, 0.2] {
            let mut error = -1.0_f32;
            for _ in 0..30 {
                let next = error - turn(error, dt);
                assert!(next <= 0.0 && next.abs() <= error.abs());
                error = next;
            }
            assert!(error.abs() < 0.01, "{error} left at dt {dt}");
        }
        assert_eq!(turn(1.0, 0.0), 0.0);
    }

    #[test]
    fn a_flick_takes_the_nearest_target_on_that_side() {
        let angles = [0.0, 0.5, 0.2, -0.3, -0.9, -2.5];
        assert_eq!(beside(angles.into_iter(), false), Some(2));
        assert_eq!(beside(angles.into_iter(), true), Some(3));
        assert_eq!(beside([0.0, -2.5].into_iter(), true), None);
    }

    #[test]
    fn the_weapon_reaches_a_running_target_at_low_frame_rates() {
        for dt in [1.0 / 60.0, 1.0 / 15.0, 0.1] {
            let mut goal = Vec3::new(0.0, 20.0, 1.6);
            let mut f = Flight::new(Vec3::new(0.0, 0.0, 1.2), goal, ARC_HEIGHTS[0], 16.0);
            let mut t = 0.0;
            loop {
                goal = goal + Vec3::new(7.0, 3.0, 0.0) * dt;
                if f.step(goal, dt) == Step::Arrived {
                    break;
                }
                t += dt;
                assert!(t < 4.0, "never arrived at dt {dt}");
            }
            assert_eq!(f.pos, goal);
        }
    }

    #[test]
    fn the_weapon_flies_along_the_drawn_arc() {
        let (from, to) = (Vec3::new(0.0, 0.0, 1.2), Vec3::new(3.0, 14.0, 1.7));
        let mut f = Flight::new(from, to, ARC_HEIGHTS[0], 24.0);
        let mut top = 0.0_f32;
        while f.step(to, 1.0 / 60.0) == Step::Flying {
            let t = (f.pos.y - from.y) / (to.y - from.y);
            assert!(f.pos.distance(arc_point(from, to, ARC_HEIGHTS[0], t)) < 0.01, "off the arc at {t}");
            top = top.max(f.pos.z);
        }
        assert!(top > 1.9);
        assert_eq!(arc_point(from, to, ARC_HEIGHTS[0], 0.0), from);
        assert!(arc_point(from, to, ARC_HEIGHTS[0], 1.0).distance(to) < 1e-3);
    }

    #[test]
    fn a_paused_game_does_not_move_the_weapon() {
        let from = Vec3::new(1.0, 2.0, 3.0);
        let mut f = Flight::new(from, Vec3::new(1.0, 12.0, 3.0), 0.0, 22.0);
        assert_eq!(f.step(Vec3::new(1.0, 12.0, 3.0), 0.0), Step::Flying);
        assert_eq!(f.pos, from);
    }

    #[test]
    fn projection_puts_the_view_centre_in_the_middle() {
        let basis = [Vec3::new(1.0, 0.0, 0.0), FWD, Vec3::UP];
        let screen = (1920.0, 1080.0);
        let (x, y, depth) = project(Vec3::ZERO, basis, 0.5, screen, Vec3::new(0.0, 10.0, 0.0)).unwrap();
        assert_eq!((x, y, depth), (960.0, 540.0, 10.0));
        let (x, y, _) = project(Vec3::ZERO, basis, 0.5, screen, Vec3::new(1.0, 10.0, 1.0)).unwrap();
        assert!(x > 960.0 && y < 540.0);
        assert!(project(Vec3::ZERO, basis, 0.5, screen, Vec3::new(0.0, -10.0, 0.0)).is_none());
        assert!(project(Vec3::ZERO, basis, 0.5, screen, Vec3::new(50.0, 10.0, 0.0)).is_none());
    }

    #[test]
    fn blades_and_blunt_weapons() {
        assert!(is_blade("Hunting Knife"));
        for n in ["Combat Knife", "MACHETE", "Fire Axe", "Switchblade"] {
            assert!(is_blade(n), "{n}");
        }
        assert!(is_blade("Screwdriver") && is_blade("Box Cutter"));
        for n in ["Baseball Bat", "Crowbar", "Hammer", "Pool Cue", "Golf Club", "Wrench", "Flashlight", "Bottle", ""] {
            assert!(!is_blade(n), "{n}");
        }
    }

    #[test]
    fn a_press_of_both_sticks_is_seek_until_it_runs_out_or_the_next() {
        let mut s = SeekPress::default();
        assert!(!s.update(false, true, 100));
        assert!(s.update(true, true, 200));
        assert!(s.update(true, true, 900), "holding the sticks isn't a second press");
        assert!(s.update(false, true, 200 + SEEK_LASTS_MS - 1));
        assert!(!s.update(false, true, 200 + SEEK_LASTS_MS));
        assert!(s.update(true, true, 10_000));
        s.update(false, true, 10_500);
        assert!(!s.update(true, true, 11_000), "the second press ends it");
        assert!(!s.update(false, true, 11_100));
        assert!(!s.update(true, false, 20_000), "not in a car");
    }

    #[test]
    fn a_person_goes_before_the_dog_beside_them() {
        let at = |degrees: f32| score(off_axis(degrees.to_radians(), 0.0), 1.0, 10.0, 30.0).unwrap();
        assert!(at(3.0) < at(0.0) + ANIMAL_WEIGHT);
        assert!(at(8.0) > at(0.0) + ANIMAL_WEIGHT, "aimed at the dog itself");
    }

    #[test]
    fn finds_are_sorted_by_whole_words() {
        for n in ["Cash", "Gold Necklace", "Men's Watch", "Diamond Ring"] {
            assert_eq!(find_by_name(n), Some(Find::Cash), "{n}");
        }
        for n in ["Trading Card", "Vintage Comic Book", "Old Coin", "Postcard (Vice City)"] {
            assert_eq!(find_by_name(n), Some(Find::Collectable), "{n}");
        }
        for n in ["Spring Water", "Shotgun Shells", "Burger", "9mm Rounds", "Watchman's Beer", ""] {
            assert_eq!(find_by_name(n), None, "{n}");
        }
    }

    #[test]
    fn loadout_marks_as_seen_in_the_game() {
        // Swapping the bat for the spade changed exactly these marks.
        assert_eq!(equipped(IN_VEHICLE, 0xC000_0003, 0, 3), Some(true));
        assert_eq!(equipped(IN_VEHICLE, 0xC000_0103, 0, 3), Some(false));
        assert_eq!(equipped(ON_PLAYER, 0xC000_0103, 0, 3), Some(false));
        assert_eq!(equipped(TAKEN, 0xC000_0003, 0, 3), Some(true));
        assert_eq!(equipped(OWNED, 0, 0xC000_0003, 3), Some(false));
        assert_eq!(equipped(OWNED, 0xC000_0003, 0xC000_0003, 3), Some(true));
        // The other character's, the bare hands, other stores and unknown marks are left alone.
        assert_eq!(equipped(OWNED, 0, 0xC000_0002, 3), None);
        assert_eq!(equipped(OWNED, 0, 0, 3), None);
        assert_eq!(equipped(0xC4DE_1C03, 0xC000_0003, 0, 3), None);
        assert_eq!(equipped(IN_VEHICLE, 0xC000_0203, 0, 3), None);
        assert_eq!(equipped(IN_VEHICLE, 0xC000_0103, 0, 2), None);
    }

    #[test]
    fn a_swap_keeps_both_weapons() {
        const BAT: u32 = 1;
        const SPADE: u32 = 2;
        const GUN: u32 = 3;
        let mut c = Carry::default();
        c.see(vec![BAT, GUN], &[SPADE], vec![BAT], false);
        assert!(c.wanted().is_empty(), "the spade is in the vehicle by choice");
        // Taking the spade puts the bat away.
        c.see(vec![SPADE, GUN], &[BAT], vec![BAT, SPADE], false);
        assert_eq!(c.wanted(), [BAT]);
        assert!(c.again(BAT, 0));
        c.see(vec![SPADE, GUN, BAT], &[], vec![BAT, SPADE], false);
        assert!(c.wanted().is_empty());
        // Put away alone: it stays away.
        c.see(vec![SPADE, GUN], &[BAT], vec![BAT, SPADE], false);
        assert!(c.wanted().is_empty());
        // Put away on a ride: it comes back.
        c.see(vec![GUN], &[BAT, SPADE], vec![BAT, SPADE], true);
        assert_eq!(c.wanted(), [SPADE]);
    }

    #[test]
    fn a_gun_put_in_the_vehicle_stays_there() {
        const AK: u32 = 1;
        const RIFLE: u32 = 2;
        const PISTOL: u32 = 3;
        let mut s = Stowed::default();
        assert!(!s.see(vec![AK, RIFLE], &[PISTOL], false, 0), "away from the start: not put there now");
        assert!(s.see(vec![AK], &[RIFLE, PISTOL], false, 0));
        assert!(s.has(RIFLE) && !s.has(PISTOL));
        assert!(!s.see(vec![AK], &[RIFLE, PISTOL], false, 0));
        // The other one too, and kept over a restart.
        assert!(s.see(vec![], &[AK, RIFLE, PISTOL], false, 0));
        let mut s = Stowed::new(s.list().to_vec());
        assert!(!s.see(vec![], &[AK, RIFLE, PISTOL], true, 0));
        assert!(s.has(AK) && s.has(RIFLE));
        // Taken out again: an ordinary gun.
        assert!(s.see(vec![AK], &[RIFLE, PISTOL], false, 0));
        assert!(!s.has(AK) && s.has(RIFLE));
        // Put away by the game, on a ride or for another gun.
        assert!(!s.see(vec![], &[AK, RIFLE, PISTOL], true, 0));
        assert!(!s.has(AK));
        s.see(vec![AK], &[RIFLE, PISTOL], false, 0);
        assert!(!s.see(vec![PISTOL], &[AK, RIFLE], false, 0));
        assert!(!s.has(AK));
        // The game takes one off just before it puts the other on: a swap too.
        let mut s = Stowed::default();
        s.see(vec![AK], &[RIFLE], false, 0);
        assert!(s.see(vec![], &[AK, RIFLE], false, 100));
        assert!(s.see(vec![RIFLE], &[AK], false, 400));
        assert!(!s.has(AK));
    }

    fn pistols(_: u32) -> bool {
        false
    }

    #[test]
    fn submachine_guns_by_name() {
        for n in ["Zhang Wu Type 9", "Neon Sunset Type 9", "Chromium W-10", "Vom Feuer VF5C", "VF5 SMG", "BZI Vatra", "Schlamm DW-9", "Eris Fresh DSG", "ADB PD-90"] {
            assert!(is_smg(n), "{n}");
        }
        for n in ["Klose K17", "Scorpio Nipper .38", "Girardi ES9", "Schlamm DRX", "Duke 1922", "Wortham WCR1", "Arras Bullhead", ""] {
            assert!(!is_smg(n), "{n}");
        }
    }

    #[test]
    fn a_gun_the_mod_put_away_was_not_left() {
        let mut s = Stowed::default();
        s.see(vec![1, 2], &[], false, 0);
        s.not_left(2);
        assert!(!s.see(vec![1], &[2], false, 5000) && !s.has(2));
        s.see(vec![1, 2], &[], false, 9000);
        assert!(s.see(vec![1], &[2], false, 12_000) && s.has(2), "the player did");
    }

    #[test]
    fn pistols_go_to_the_top_and_submachine_guns_beside_them() {
        let r = Room::new(vec![1, 2, 3, 50, 51], vec![10]);
        let smg = |g: u32| g >= 50;
        let long = Some(10);
        assert_eq!(sort(&r, &[50, 1, 2, 10], [Some(50), Some(1), long, None], smg), Some(Sort::Top { sub: 50 }));
        assert_eq!(sort(&r, &[50, 1, 2, 10], [Some(1), Some(2), long, None], smg), Some(Sort::Beside { pistol: 2, sub: 50 }));
        assert_eq!(sort(&r, &[50, 1, 2, 10], [Some(1), Some(50), long, None], smg), None, "as it should be");
        assert_eq!(sort(&r, &[1, 2, 3], [Some(1), Some(2), None, None], smg), None, "no submachine gun");
        assert_eq!(sort(&r, &[50, 51], [Some(50), Some(51), None, None], smg), None, "no pistol");
        assert_eq!(sort(&r, &[50, 1], [Some(50), Some(1), None, None], smg), None, "none to take the place");
    }

    #[test]
    fn a_slot_stands_for_its_own_kind() {
        assert_eq!([slot(0, 32767), slot(23000, 23000), slot(32767, 0), slot(0, -32768)], [Some(0), Some(1), Some(2), Some(4)]);
        assert_eq!([slot(-23000, -23000), slot(-32768, 0), slot(-23000, 23000), slot(9000, 9000)], [Some(5), Some(6), Some(7), None]);
        let worn = [Some(1), Some(2), None, None];
        assert_eq!(first_gun(&[1, 2], worn, Some(2), Group::Pistols), Some(1));
        assert_eq!(first_gun(&[50], worn, Some(2), Group::Smgs), Some(50));
        assert_eq!(first_gun(&[1, 2], [None; 4], Some(2), Group::Pistols), Some(2));
        assert_eq!(first_gun(&[], worn, None, Group::Smgs), None);
    }

    #[test]
    fn the_kinds_of_guns_are_learned() {
        let full = [Some(1), Some(2), Some(10), Some(11)];
        let mut r = Room::default();
        assert!(r.learn(full) && !r.learn(full));
        assert!(!r.measure(20, f32::NAN) && !r.measure(20, 0.0));
        assert!(r.measure(20, 0.96) && !r.measure(20, 0.17));
        assert!(r.measure(21, 0.19));
        assert!(r.left_out(20, full) && r.left_out(21, full) && !r.left_out(11, full) && !r.left_out(99, full));
        assert!(!r.left_out(20, [Some(1), Some(2), None, Some(11)]), "there is room");
        // The place the game wears it at decides.
        assert!(r.learn([Some(1), Some(2), Some(21), Some(11)]));
        assert_eq!(r.kinds(), &[vec![1, 2], vec![10, 11, 20, 21]]);
    }

    #[test]
    fn the_list_goes_round() {
        assert_eq!([next_row(0, 3, true), next_row(2, 3, true), next_row(0, 3, false), next_row(2, 3, false)], [1, 0, 2, 1]);
        assert_eq!(next_row(0, 0, false), 0);
    }

    #[test]
    fn lost_ammo_is_noticed() {
        assert_eq!(ammo_lost(&[(1, 83), (2, 30), (3, 5)], &[(1, 0), (2, 29)], 1), [(1, 83, 0), (2, 30, 29)]);
        assert_eq!(ammo_lost(&[(1, 83), (2, 30)], &[(1, 0), (2, 29)], 15), [(1, 83, 0)]);
        assert_eq!(ammo_lost(&[(1, 83)], &[(1, 90)], 1), []);
        assert_eq!(rounds("5875b5dc:83 x a0f6d6a7:50 1:"), [(0x5875_B5DC, 83), (0xA0F6_D6A7, 50)]);
    }

    #[test]
    fn stuck_weapons_are_freed_but_not_forever() {
        let mut c = Carry::default();
        c.see(vec![], &[7, 8], vec![7], false);
        assert_eq!(c.wanted(), [7]);
        for n in 0..Carry::TRIES as u64 {
            assert!(c.again(7, n));
        }
        assert!(!c.again(7, 10));
        assert!(c.again(7, 10 + Carry::TRIES_MS));
    }

    #[test]
    fn a_gun_is_stowed_from_the_wheel() {
        const PISTOL: u32 = 1;
        const RIFLE: u32 = 2;
        let mut s = Stow::default();
        assert_eq!(s.update(false, true, Some(PISTOL), 0), None, "the click means nothing without the wheel");
        assert_eq!(s.update(true, false, Some(PISTOL), 1000), None);
        assert_eq!(s.update(true, true, Some(PISTOL), 1100), Some(StowStep::Marked(true)));
        // The wheel closes on the rifle; the pistol is in the hand a moment longer.
        assert_eq!(s.update(false, false, Some(PISTOL), 1200), None);
        assert_eq!(s.update(false, false, Some(RIFLE), 1500), None);
        assert_eq!(s.update(false, false, Some(RIFLE), 2000), Some(StowStep::PutAway(RIFLE)));
        assert_eq!(s.update(false, false, Some(RIFLE), 2100), None);
        assert!(s.is_away(RIFLE) && !s.is_away(PISTOL));
        // Empty hands, then the pistol: the rifle stays out of sight until it is drawn.
        s.update(false, false, None, 2500);
        s.update(false, false, Some(PISTOL), 3000);
        assert!(s.is_away(RIFLE));
        s.update(false, false, Some(RIFLE), 3100);
        assert!(!s.is_away(RIFLE));
    }

    #[test]
    fn empty_hands_take_the_guns_off_and_the_wheel_brings_them_back() {
        let mut b = Bare::default();
        let all = |guns: &[u32]| Some((guns.to_vec(), true));
        assert_eq!(b.update(all(&[7]), 0), None);
        // Another gun came meanwhile: it starts anew.
        assert_eq!(b.update(all(&[7, 8]), 300), None);
        assert_eq!(b.update(all(&[7, 8]), 699), None);
        assert_eq!(b.update(all(&[7, 8]), 700), Some(BareStep::TakeOff(vec![7, 8])));
        b.gone = vec![7, 8];
        assert_eq!(b.update(all(&[]), 800), None);
        // The wheel: until they are back.
        assert_eq!(b.update(None, 900), Some(BareStep::GiveBack(vec![7, 8])));
        assert_eq!(b.update(None, 930), Some(BareStep::GiveBack(vec![7, 8])));
        b.gone.clear();
        assert_eq!(b.update(None, 960), None);
        // The game won't have one put away: only the other goes.
        b.off = vec![7];
        assert_eq!(b.update(all(&[7, 8]), 1000), None);
        assert_eq!(b.update(all(&[7, 8]), 1400), Some(BareStep::TakeOff(vec![8])));
    }

    #[test]
    fn with_a_weapon_drawn_only_the_left_hand_stays_empty() {
        let mut b = Bare::default();
        assert_eq!(b.update(Some((vec![8], false)), 0), None);
        assert_eq!(b.update(Some((vec![8], false)), 400), Some(BareStep::TakeOff(vec![8])));
        b.gone = vec![8];
        assert_eq!(b.update(Some((vec![], false)), 500), None, "it stays off");
        // Fists: the rest too. A weapon again: they are worn again.
        b.update(Some((vec![7], true)), 600);
        assert_eq!(b.update(Some((vec![7], true)), 1000), Some(BareStep::TakeOff(vec![7])));
        b.gone.push(7);
        assert_eq!(b.update(Some((vec![], false)), 1100), Some(BareStep::GiveBack(vec![8, 7])));
    }

    #[test]
    fn a_gun_put_away_is_known_as_such() {
        for (place, owner) in [(OWNED, EQUIPPED | 3), (ON_PLAYER, 0), (IN_VEHICLE, 0), (TAKEN, 0)] {
            assert_eq!(equipped(place, EQUIPPED | 3, owner, 3), Some(true));
            assert_eq!(equipped(place, put_away_mark(place, 3).unwrap(), owner, 3), Some(false));
        }
        assert_eq!(put_away_mark(5, 3), None);
    }

    #[test]
    fn a_stow_can_be_taken_back() {
        let mut s = Stow::default();
        s.update(true, true, Some(1), 0);
        assert_eq!(s.update(true, true, Some(1), 100), Some(StowStep::Marked(false)));
        assert_eq!(s.update(false, false, Some(1), 5000), None);
        // The fist was chosen: nothing to put away, and the click is forgotten.
        s.update(true, true, None, 6000);
        s.update(false, false, None, 6100);
        s.update(false, false, None, 9500);
        assert_eq!(s.update(false, false, Some(1), 20_000), None);
        assert_eq!(s.update(false, false, Some(1), 21_000), None);
        // A gun that doesn't leave the hand is not hidden for good.
        s.put_away(1, 22_000);
        s.update(false, false, Some(1), 22_100);
        assert!(s.is_away(1));
        s.update(false, false, Some(1), 24_100);
        assert!(!s.is_away(1));
    }

    #[test]
    fn weapons_made_mine_come_back_one_by_one() {
        let mut m = Mine::default();
        let both = [(1, false), (2, false)];
        // Just loaded: the game hasn't given them yet.
        assert_eq!(m.due(9, &both, false, 0), None);
        assert_eq!(m.due(9, &both, false, 14_000), None);
        assert_eq!(m.due(9, &both, false, 15_000), None);
        assert_eq!(m.due(9, &both, false, 19_000), Some(1));
        let one = [(1, true), (2, false)];
        assert_eq!(m.due(9, &one, false, 19_250), Some(2));
        assert_eq!(m.due(9, &one, false, 19_500), None, "refused: not asked for all the time");
        assert_eq!(m.due(9, &[(1, true), (2, true)], false, 20_000), None);
        // The other character: the wait starts again.
        assert_eq!(m.due(8, &both, false, 30_000), None);
        assert_eq!(m.due(8, &both, false, 40_000), None);
        // In a vehicle nothing happens.
        assert_eq!(m.due(8, &both, true, 90_000), None);
        assert_eq!(m.due(8, &both, false, 90_250), None);
        assert_eq!(m.due(8, &both, false, 94_250), Some(1));
        // Taken off the list.
        assert_eq!(m.due(8, &[(2, true)], false, 99_000), None);
        assert_eq!(m.each.len(), 1);
    }

    #[test]
    fn only_guns_the_game_gave_a_place_come_back() {
        const AK: u32 = 0x5DD5_E66D;
        const LAIRD: u32 = 0x13A8_DC79;
        const HAWK: u32 = 0xE685_E32F;
        let mut p = Places::default();
        p.see([None, None, Some(AK), Some(LAIRD)]);
        // The AK is drawn: its place is empty for now, but still its own.
        p.see([None, None, None, Some(LAIRD)]);
        assert!(p.can_return(AK, &[LAIRD]));
        // As in the log: the game had put the Hawk away because there was no place for it.
        assert!(!p.can_return(HAWK, &[AK, LAIRD]));
        // The player takes the Hawk instead of the AK, which must not push in again.
        assert!(!p.can_return(AK, &[HAWK, LAIRD]));
        p.see([None, None, Some(HAWK), Some(LAIRD)]);
        assert!(p.can_return(HAWK, &[LAIRD]) && !p.has(AK));
        // The same gun on the other side is still one gun.
        p.see([None, None, None, Some(HAWK)]);
        assert_eq!(p.hashes(), [0, 0, 0, HAWK]);
        assert_eq!(Places::new(&p.hashes()), p);
        assert!(!p.has(0));
    }

    #[test]
    fn the_legendary_weapon_comes_back() {
        const PIPE: u32 = 7;
        let mut l = Legend::default();
        assert!(!l.update(PIPE, true, false, 0));
        // Thrown: nothing happens while it flies, then it has a moment to be picked up.
        assert!(!l.update(PIPE, false, true, 1000));
        assert!(!l.update(PIPE, false, false, 2000));
        assert!(!l.update(PIPE, false, false, 5900));
        assert!(l.update(PIPE, false, false, 6000));
        // Refused: tried again later, not all the time.
        assert!(!l.update(PIPE, false, false, 6250));
        assert!(l.update(PIPE, false, false, 11_000));
        assert!(!l.update(PIPE, true, false, 11_250));
        // Picked up in time: no second one.
        assert!(!l.update(PIPE, false, false, 20_000));
        assert!(!l.update(PIPE, true, false, 23_000));
        assert!(!l.update(PIPE, false, false, 24_100));
        // Another one is chosen: it starts from the beginning.
        assert!(!l.update(8, false, false, 40_000));
        assert!(l.update(8, false, false, 44_000));
    }

    #[test]
    fn kept_weapons_survive_being_stored() {
        let all = [0xA856_495A, 0x44B3_E022, 7];
        assert_eq!(hashes(&hashes_text(&all)), all);
        assert!(hashes("").is_empty());
    }

    #[test]
    fn only_the_strap_is_hidden_and_shown_again() {
        let game = [0x0006_5011, 0];
        let hidden = strap_mask(game, None, Some(19));
        assert_eq!(hidden, [0x000E_5011, 0]);
        // Again and again while hidden: no change.
        assert_eq!(strap_mask(hidden, Some((19, hidden)), Some(19)), hidden);
        assert_eq!(strap_mask(hidden, Some((19, hidden)), None), game);
        // Other clothes: the strap is somewhere else now.
        assert_eq!(strap_mask(hidden, Some((19, hidden)), Some(33)), [game[0], 2]);
        // The game wrote the mask itself: its bits stay as they are.
        let new = [0x0008_0001, 0];
        assert_eq!(strap_mask(new, Some((19, hidden)), None), new);
    }

    #[test]
    fn the_long_gun_slots_reach_every_long_gun() {
        let guns = [1, 2, 9];
        let there = [Some(1), Some(2)];
        assert_eq!(long_guns(&guns, [None, None], None, there), there);
        assert_eq!(long_guns(&guns, [None, None], Some(5), there), there, "a pistol in the hand");
        assert_eq!(long_guns(&guns, [None, None], Some(9), there), [Some(1), Some(9)], "just picked up");
        assert_eq!(long_guns(&guns, [None, Some(9)], Some(2), there), [Some(1), Some(9)]);
        // Drawn while the wheel is still open.
        assert_eq!(long_guns(&guns, [Some(9), None], Some(9), there), [Some(9), Some(2)]);
        assert_eq!(long_guns(&guns, [Some(2), None], None, there), [Some(2), Some(1)], "never twice");
        assert_eq!(long_guns(&guns, [None, Some(1)], Some(1), there), [Some(2), Some(1)], "they swap");
        assert_eq!(long_guns(&[1], [None, None], None, [Some(1), None]), [Some(1), None]);
    }

    #[test]
    fn each_slot_shows_a_gun_of_its_kind() {
        let (pistols, smgs) = ([1, 2, 3], [8, 9]);
        // The game has pistol 3 at the top and pistol 2 beside it.
        assert_eq!(slot_gun(&pistols, None, None, Some(3), Some(2)), Some(3));
        assert_eq!(slot_gun(&smgs, None, None, Some(2), Some(3)), Some(8), "never a pistol");
        // The game has an SMG at the top.
        assert_eq!(slot_gun(&pistols, None, Some(9), Some(9), Some(2)), Some(2));
        assert_eq!(slot_gun(&smgs, None, Some(9), Some(2), Some(9)), Some(9));
        assert_eq!(slot_gun(&pistols, Some(1), Some(2), Some(3), Some(2)), Some(1), "what was chosen");
        assert_eq!(slot_gun(&[], None, Some(2), Some(2), Some(3)), None);
    }

    #[test]
    fn the_gun_that_came_last_is_the_one_shown() {
        assert_eq!(shown_last(&[], &[(1, 5)], Some((1, 5))), None);
        assert_eq!(shown_last(&[(1, 5)], &[], None), Some((1, 5)));
        // A second slot comes, and the first stays for a while.
        let both = [(0, 9), (1, 5)];
        assert_eq!(shown_last(&both, &[(1, 5)], Some((1, 5))), Some((0, 9)));
        assert_eq!(shown_last(&both, &both, Some((0, 9))), Some((0, 9)));
        assert_eq!(shown_last(&[(1, 5)], &both, Some((0, 9))), Some((1, 5)));
        assert_eq!(shown_last(&[(1, 6)], &[(1, 5)], Some((1, 5))), Some((1, 6)), "another gun in the same slot");
    }

    #[test]
    fn a_throw_is_a_tap_and_then_another() {
        assert!(tapped(0, 90) && tapped(89, 90));
        assert!(!tapped(90, 90) && !tapped(999, 90));
        assert!(tapped(1000, 90) && tapped(1179, 90) && !tapped(1180, 90) && tapped(1700, 90));
    }

    #[test]
    fn a_call_is_read_from_its_bytes() {
        assert_eq!(calls(0x1000, [0xE8, 0xFB, 0x0F, 0, 0]), Some(0x2000));
        assert_eq!(calls(0x1000, [0xE9, 0xFB, 0x0F, 0, 0]), None);
    }
}
