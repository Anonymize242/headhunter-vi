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

pub fn hashes(text: &str) -> Vec<u32> {
    text.split_whitespace().filter_map(|h| u32::from_str_radix(h, 16).ok()).collect()
}

pub fn hashes_text(hashes: &[u32]) -> String {
    hashes.iter().map(|h| format!("{h:08x}")).collect::<Vec<_>>().join(" ")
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
}
