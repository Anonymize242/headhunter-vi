//! What is highlighted on the game's own wheel. The wheel writes its kind in the middle ("Sidearm",
//! "Longarm"), and the label keeps the number of that text, the same in every language. Where the
//! label lies differs each time the game starts, so a thread looks for it. All reads go through
//! Windows, which refuses a bad address instead of crashing.
//!
//! The wheel keeps an entry for each weapon carried, with the place on the body it has. Weapons of one
//! place share a slot, and the game goes through them with the triggers. For sidearms it has entries
//! for no more than the two on the body, so which guns those two entries are for is written here while
//! the wheel is open: the item, by its number, and its look, just as the game fills them in.

use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::mem::size_of;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use viper_rt::hooks::{CallSite, HookStatus};
use viper_rt::{engine, hooks, link, sys, win32};

use crate::logic;

/// A slot also has the wheel, with the number of the slot that is highlighted (clockwise from the top,
/// more than there are for none), and the middle, with the item it names, as in an entry.
const SLOT_WHEEL: usize = 0x08;
const SLOT_MIDDLE: usize = 0x28;
const HIGHLIGHTED: usize = 0xFC;
const MIDDLE_WHEEL: usize = 0x08;
const MIDDLE_ITEM: usize = 0x3C;
/// What the open wheel draws for a slot, and from there: whether it is highlighted, a part that is 1
/// for every slot that is drawn, and which of how many weapons it shows, and whether it says so, with the triggers beside it.
const SLOT_TILE: usize = 0x18;
const TILE_LIT: usize = 0x5C;
const TILE_IS: usize = 0x84;
/// Also in it, twice: which slot of the wheel it is, clockwise from the top.
const TILE_PLACE: usize = 0x08;
const TILE_AT: usize = 0x70;
const TILE_OF: usize = 0x74;
const TILE_SHOWN: usize = 0x78;
const TILE_MOST: u32 = 64;
/// The wheel belongs to one of the game's scripts. `Changed(&value)`: a script tells the screen that a
/// value it shows is another one now. It needs what is there only while a script runs, so the mod does
/// the same right after the scripts do it themselves. And calls that show what these functions are.
const SCRIPT_CHANGED_RVA: u32 = 0x0151_7F10;
const SCRIPT_TELLS_RVA: u32 = 0x044C_C9C4;
const PROOF: [(u32, u32); 3] = [(0x0151_7F1A, 0x0078_7A40), (0x0151_7F2A, 0x0151_7F50), (0x0151_7F3E, 0x0151_7F60)];
/// The scripts' memory: where it starts, how many parts of 64 KiB it has, and what comes after those.
const HEAP_FROM: usize = 0x0ABC_E178;
const HEAP_PARTS: usize = 0x0ABC_E180;
const HEAP_REST: usize = 0x0ABC_E198;
const HEAP_MOST: usize = 256 << 20;
/// What every item's number starts with.
const ITEM: u32 = 0x8000_0000;
/// The label with the name, before the one with the kind, and its text.
const NAME_BEFORE: usize = 0x2B0;
const NAME_TEXT: usize = 0x58;

/// The class of a label's text, and from there: the label's own number, and the text's.
const LABEL_CLASS: usize = 0x061A_2ED0;
const LABEL_ID: usize = 0x24;
const TEXT_ID: usize = 0x40;
const KIND: u32 = 0x8606_E983;
pub const SIDEARM: u32 = 0xCFC6_1056;
pub const LONGARM: u32 = 0x7690_A28F;
/// The game's own memory, where the label was found.
const FROM: usize = 0x1_0000_0000;
const TO: usize = 0x1_8000_0000;
const STEP: usize = 1 << 20;
/// How long to wait before looking again: longer each time.
const AGAIN_MS: u64 = 5_000;
const LONGEST_MS: u64 = 80_000;

/// The entry of a weapon, and from there: the weapon, the kind of slot with a flag, and the place.
const ENTRY_WEAPON: usize = 0x18;
const ENTRY_ITEM: usize = 0x1C;
const ENTRY_KIND: usize = 0x40;
const ENTRY_FLAG: usize = 0x44;
const ENTRY_LOOK: usize = 0x48;
const ENTRY_PLACE: usize = 0x58;
const ENTRY_SIDEARM: u32 = 0xFE66_18C2;
const ENTRY_LONG: u32 = 0x92D6_2A42;
/// The scripts' list of the weapons the player has, wherever they are, has a row for each: from the
/// row's kind of slot, its item before that, the weapon, and a part that is 0 or 1. A vehicle's loadout
/// goes through the rows of its slot's kind.
const ROW: usize = 0x28;
const ROW_ITEM: usize = 0x10;
const ROW_WEAPON: usize = 0x04;
const ROW_FLAG: usize = 0x0C;
/// The kind this mod gives a sidearm that a slot is to leave out. No weapon of the game has it, so such
/// a row is known again, whatever happened in between.
const LEFT_OUT: u32 = ENTRY_SIDEARM ^ 1;

/// A slot, and from there: the entry it shows, and its label with a flag.
const SLOT_ENTRY: usize = 0x10;
const SLOT_LABEL: usize = 0x20;
/// How far around the known entries new ones are looked for, and how often.
const AROUND: usize = 4 << 20;
const SWEEP_MS: u32 = 100;
/// How many times in a row the slots aren't where they were before everything is looked through.
const MISSES: u32 = 100;
/// Two for sidearms and two for long guns.
const ALL_SLOTS: usize = 4;
const MOST: usize = 24;

/// The entries of sidearms, and the slots that show them.
static ENTRIES: [AtomicUsize; MOST] = [const { AtomicUsize::new(0) }; MOST];
static SLOTS: [AtomicUsize; MOST] = [const { AtomicUsize::new(0) }; MOST];
/// The rows of sidearms in the scripts' list, by where their kind is.
static ROWS: [AtomicUsize; MOST] = [const { AtomicUsize::new(0) }; MOST];
static SWEEPING: AtomicBool = AtomicBool::new(false);
/// The wheel of a vehicle's loadout or a locker has slots like these, with something else as the middle.
static OTHERS: [AtomicUsize; MOST] = [const { AtomicUsize::new(0) }; MOST];
/// Where on the wheel each slot is, as its tile said when it was last drawn: the slot's address with
/// that number in its lowest three bits. The slots lie in the memory in any order.
static PLACES: [AtomicUsize; MOST] = [const { AtomicUsize::new(0) }; MOST];
static NEXT_PLACE: AtomicUsize = AtomicUsize::new(0);
/// Values the screen is still to be told about, and how many it was.
static TELL: [AtomicUsize; 64] = [const { AtomicUsize::new(0) }; 64];
static TOLD: AtomicUsize = AtomicUsize::new(0);
static LISTENING: AtomicBool = AtomicBool::new(false);

/// The wheel has two of them, with the same text.
static FOUND: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static LOOKING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);

type ReadMemory = unsafe extern "system" fn(*mut c_void, *const c_void, *mut c_void, usize, *mut usize) -> i32;
type Query = unsafe extern "system" fn(*const c_void, *mut Region, usize) -> usize;

/// `MEMORY_BASIC_INFORMATION`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Region {
    base: usize,
    whole: usize,
    whole_protect: u32,
    partition: u32,
    size: usize,
    state: u32,
    protect: u32,
    kind: u32,
    pad: u32,
}

/// Fills `out` from `at`; `false` if that can't be read.
fn read_into(at: usize, out: &mut [u8]) -> bool {
    // SAFETY: only looks up a function of a library every process has.
    let Some(f) = (unsafe { win32::resolve_proc("kernel32.dll", "ReadProcessMemory") }) else { return false };
    let mut n = 0;
    // SAFETY: the documented signature; -1 is this process, and the buffer has that many bytes.
    unsafe {
        let f: ReadMemory = core::mem::transmute(f);
        f(usize::MAX as *mut c_void, at as *const c_void, out.as_mut_ptr().cast(), out.len(), &mut n) != 0 && n == out.len()
    }
}

fn read<const N: usize>(at: usize) -> Option<[u8; N]> {
    let mut b = [0; N];
    read_into(at, &mut b).then_some(b)
}

fn word(at: usize) -> Option<usize> {
    read(at).map(usize::from_le_bytes)
}

fn number(at: usize) -> Option<u32> {
    read(at).map(u32::from_le_bytes)
}

fn is_label(at: usize, class: usize) -> bool {
    word(at) == Some(class) && number(at - LABEL_ID) == Some(KIND)
}

/// The weapon of an entry for a gun.
fn gun_of(at: usize) -> Option<u32> {
    let kind = word(at + ENTRY_KIND)?;
    let place = word(at + ENTRY_PLACE)?;
    let own = [0x8, 0x10, 0x30].iter().all(|o| word(at + o).is_some_and(|p| p > FROM));
    // Highlighted, it has its number in the slot there.
    let row = (place >> 32) as u32;
    let fits = matches!(kind as u32, ENTRY_SIDEARM | ENTRY_LONG) && kind >> 32 <= 1 && (row == u32::MAX || row < 64) && own;
    number(at + ENTRY_WEAPON).filter(|&w| fits && w != 0)
}

/// The label of a slot for guns.
fn slot_label(at: usize) -> Option<u32> {
    let label = word(at + SLOT_LABEL)?;
    [SIDEARM, LONGARM].into_iter().find(|&l| label == 1 << 32 | l as usize)
}

fn is_slot(at: usize) -> bool {
    slot_label(at).is_some()
        && word(at + SLOT_ENTRY).is_some_and(|e| e == 0 || gun_of(e).is_some())
        && [0x0, 0x8, 0x28].iter().all(|o| word(at + o).is_some_and(|p| p > FROM))
}

/// Whether a slot is of the player's own wheel: only that one's middle belongs to the wheel.
fn is_own(slot: usize) -> bool {
    word(slot + SLOT_MIDDLE).and_then(|m| word(m + MIDDLE_WHEEL)).is_some_and(|w| Some(w) == word(slot + SLOT_WHEEL))
}

/// Looks for the label.
fn search(from: usize, to: usize, class: usize) -> Vec<usize> {
    let mut found = Vec::new();
    each_word(from, to, |at, w| {
        if w == class && is_label(at, class) {
            found.push(at);
        }
    });
    found
}

/// The weapon of a sidearm's row in the scripts' list.
fn row_gun(at: usize) -> Option<u32> {
    let item = |at: usize| word(at - ROW_ITEM) == Some(ITEM as usize);
    let known = matches!(number(at), Some(ENTRY_SIDEARM | LEFT_OUT)) && item(at) && number(at + ROW_FLAG).is_some_and(|f| f <= 1);
    number(at + ROW_WEAPON).filter(|&w| w != 0 && known && (item(at - ROW) || item(at + ROW)))
}

/// Has a vehicle's or a locker's wheel leave out the sidearms that don't fit. Returns how many rows
/// changed.
pub fn leave_out(fits: impl Fn(u32) -> bool) -> usize {
    let mut changed = Vec::new();
    for at in ROWS.iter().map(|r| r.load(Ordering::Acquire)).filter(|&r| r != 0) {
        let Some(gun) = row_gun(at) else { continue };
        let kind = if fits(gun) { ENTRY_SIDEARM } else { LEFT_OUT };
        if number(at) != Some(kind) {
            // SAFETY: just read, and still the row of a sidearm.
            unsafe { engine::wr(at, kind) };
            changed.push(at);
        }
    }
    let n = changed.len();
    tell(changed.into_iter());
    n
}

/// Looks for entries of sidearms, and slots, and rows of sidearms.
fn search_entries(from: usize, to: usize, rows: &mut Vec<usize>) -> (Vec<usize>, Vec<usize>) {
    let (mut entries, mut slots) = (Vec::new(), Vec::new());
    each_word(from, to, |at, w| {
        if matches!(w as u32, ENTRY_SIDEARM | LEFT_OUT) && row_gun(at).is_some() {
            rows.push(at);
        } else if matches!(w as u32, ENTRY_SIDEARM | ENTRY_LONG) && gun_of(at - ENTRY_KIND).is_some() {
            entries.push(at - ENTRY_KIND);
        } else if (w == 1 << 32 | SIDEARM as usize || w == 1 << 32 | LONGARM as usize) && is_slot(at - SLOT_LABEL) {
            slots.push(at - SLOT_LABEL);
        }
    });
    (entries, slots)
}

fn put(to: &[AtomicUsize; MOST], from: &[usize]) {
    for (i, t) in to.iter().enumerate() {
        t.store(from.get(i).copied().unwrap_or(0), Ordering::Release);
    }
}

/// The scripts' memory, where the wheel keeps its slots. They are there once it was opened.
fn heap() -> Option<(usize, usize)> {
    let base = hooks::game_base();
    let [from, parts, rest] = [HEAP_FROM, HEAP_PARTS, HEAP_REST].map(|o| word(base + o));
    let (from, len) = (from?, parts?.checked_mul(1 << 16)?.checked_add(rest?)?);
    (base != 0 && from >= FROM && (1..=HEAP_MOST).contains(&len)).then(|| (from, from + len))
}

unsafe extern "system" fn sweep(_: *mut c_void) -> u32 {
    let (mut near, mut told): (Option<(usize, usize)>, Option<usize>) = (None, None);
    let (mut missed, mut listed) = (0, 0);
    while !STOP.load(Ordering::Acquire) {
        sys::sleep_ms(SWEEP_MS);
        // Without a gun the slots can show something else for a while. They stay where they are.
        let Some((from, to)) = near.filter(|_| missed < MISSES).or_else(heap) else { continue };
        let mut rows = Vec::new();
        let (entries, slots) = search_entries(from, to, &mut rows);
        put(&ROWS, &rows);
        if listed != rows.len() {
            listed = rows.len();
            viper::log!("wheel: {listed} sidearms in the list of all weapons");
        }
        put(&ENTRIES, &entries);
        if told != Some(slots.len()) {
            told = Some(slots.len());
            viper::log!("wheel: {} slots for guns found: {slots:x?}", slots.len());
        }
        let (slots, others): (Vec<usize>, Vec<usize>) = slots.into_iter().partition(|&s| is_own(s));
        put(&OTHERS, &others);
        if slots.len() == ALL_SLOTS {
            put(&SLOTS, &slots);
            missed = 0;
            let all = || entries.iter().chain(&slots).chain(&others).copied();
            near = all().min().zip(all().max()).map(|(a, b)| (a.saturating_sub(AROUND).max(FROM), b + AROUND));
        } else if near.is_some() {
            missed = if missed < MISSES { missed + 1 } else { 0 };
        }
    }
    SWEEPING.store(false, Ordering::Release);
    0
}

/// Starts looking for the wheel's entries, once.
pub fn watch_entries() {
    if !STOP.load(Ordering::Acquire) && !SWEEPING.swap(true, Ordering::AcqRel) {
        // SAFETY: `sweep` needs no argument, and `stop` waits for it before the mod goes.
        if !unsafe { sys::spawn_thread(sweep, core::ptr::null_mut()) } {
            SWEEPING.store(false, Ordering::Release);
        }
    }
}

/// What an entry is for: the weapon, its item's number, its look, and whether it has a certain part.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Face {
    pub weapon: u32,
    pub item: [u32; 4],
    pub look: u32,
    pub flag: u32,
}

/// The wheel and its middle, by any of its slots.
fn wheel_of() -> Option<(usize, usize)> {
    let slot = SLOTS.iter().map(|s| s.load(Ordering::Acquire)).find(|&s| s != 0 && is_slot(s))?;
    let (wheel, middle) = (word(slot + SLOT_WHEEL)?, word(slot + SLOT_MIDDLE)?);
    (word(middle + MIDDLE_WHEEL) == Some(wheel)).then_some((wheel, middle))
}

/// The number of the slot that is highlighted, clockwise from the top.
pub fn highlighted() -> Option<usize> {
    number(wheel_of()?.0 + HIGHLIGHTED).filter(|&n| n < 8).map(|n| n as usize)
}

/// The item the middle of the open wheel names.
pub fn named() -> Option<[u32; 4]> {
    let b: [u8; 16] = read(wheel_of()?.1 + MIDDLE_ITEM)?;
    let item = core::array::from_fn(|i| u32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]));
    (item[0] == ITEM).then_some(item)
}

/// Has the scripts tell the screen that these values changed, with the next one of their own.
fn tell(values: impl IntoIterator<Item = usize>) {
    for v in values {
        if TELL.iter().any(|t| t.load(Ordering::Acquire) == v) {
            continue;
        }
        let _ = TELL.iter().any(|t| t.compare_exchange(0, v, Ordering::AcqRel, Ordering::Acquire).is_ok());
    }
}

/// Whether this is still a value of the wheel's middle, of a slot, or of what the slot shows, or a row
/// of the scripts' list.
fn is_shown(value: usize) -> bool {
    if wheel_of().is_some_and(|(_, m)| (m + MIDDLE_ITEM..m + MIDDLE_ITEM + 16).contains(&value)) {
        return true;
    }
    if ROWS.iter().any(|r| r.load(Ordering::Acquire) == value) && row_gun(value).is_some() {
        return true;
    }
    SLOTS.iter().map(|s| s.load(Ordering::Acquire)).filter(|&s| s != 0 && is_slot(s)).any(|s| {
        let within = |at: usize, len: usize| word(s + at).is_some_and(|p| p > FROM && (p..p + len).contains(&value));
        value == s + SLOT_ENTRY || within(SLOT_ENTRY, ENTRY_PLACE) || within(SLOT_TILE, TILE_SHOWN + 1)
    })
}

unsafe extern "system" fn script_changed(value: usize) {
    let original: unsafe extern "system" fn(usize) = core::mem::transmute(link::game_addr(SCRIPT_CHANGED_RVA));
    original(value);
    if STOP.load(Ordering::Acquire) {
        return;
    }
    for t in &TELL {
        if t.load(Ordering::Acquire) != 0 {
            let v = t.swap(0, Ordering::AcqRel);
            if v != 0 && is_shown(v) {
                original(v);
                TOLD.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// How many values the screen was told about.
pub fn told() -> usize {
    TOLD.load(Ordering::Relaxed)
}

/// Steps in where the scripts tell the screen that a value changed, once.
pub fn listen() {
    if LISTENING.swap(true, Ordering::AcqRel) || !link::is_linked() {
        return;
    }
    let is = PROOF.iter().all(|&(from, to)| read::<5>(link::game_addr(from)).and_then(|c| logic::calls(from, c)) == Some(to));
    let site = CallSite { call_rva: SCRIPT_TELLS_RVA, original_rva: SCRIPT_CHANGED_RVA, replacement: script_changed as *const c_void };
    // SAFETY: the call and what it calls were just checked; `script_changed` takes the same argument and
    // stays for as long as the game runs.
    let done = is && matches!(unsafe { hooks::redirect_with_tail_jumps(hooks::game_base(), hooks::game_size(), &[site], &[]) }, Ok(HookStatus::Installed));
    viper::log!("wheel: the screen can be told of changes: {done}");
}

/// Has the screen read again which of how many weapons the slots show.
pub fn show_counts() {
    let slots = [slots_of(SIDEARM), slots_of(LONGARM)].concat();
    tell(slots.iter().filter_map(|&s| word(s + SLOT_TILE)).filter(|&t| t > FROM).flat_map(|t| [TILE_AT, TILE_OF, TILE_SHOWN].map(|o| t + o)));
}

/// Has the middle name this item, without the game's own way. `false` if the wheel isn't open on one.
pub fn name(item: [u32; 4]) -> bool {
    let Some((_, middle)) = wheel_of().filter(|_| named().is_some() && item[0] == ITEM) else { return false };
    // SAFETY: the middle of the wheel, which names an item just now.
    unsafe { engine::wr(middle + MIDDLE_ITEM, item) };
    tell([0, 4, 8, 12].map(|o| middle + MIDDLE_ITEM + o));
    true
}

/// Has a slot say which of how many weapons it shows, as the one for melee weapons does. `None` if the
/// wheel doesn't draw it now or the slot already does, else whether it was done.
pub fn count(label: u32, i: usize, at: u32, of: u32) -> Option<bool> {
    let tile = word(*slots_of(label).get(i)? + SLOT_TILE).filter(|&t| t > FROM)?;
    let [was_at, was_of, shown] = [TILE_AT, TILE_OF, TILE_SHOWN].map(|o| number(tile + o));
    let (was_at, was_of, shown) = (was_at?, was_of?, shown?);
    let want = (at, of, u32::from(of > 1));
    if (was_at, was_of, shown & 0xFF) == want {
        return None;
    }
    let is = number(tile + TILE_LIT).is_some_and(|n| n <= 1) && number(tile + TILE_IS) == Some(1) && was_at <= was_of && (1..=TILE_MOST).contains(&was_of) && shown <= 1;
    if !is || !(1..=of).contains(&at) || of > TILE_MOST {
        return Some(false);
    }
    // SAFETY: just read, and a tile like the others by its parts.
    unsafe {
        engine::wr(tile + TILE_AT, [at, of]);
        engine::wr(tile + TILE_SHOWN, want.2 as u8);
    }
    tell([tile + TILE_AT, tile + TILE_OF, tile + TILE_SHOWN]);
    Some(true)
}

/// The name written in the middle, with the game's marks for colours.
pub fn name_text() -> Option<Vec<u8>> {
    let label = FOUND.iter().map(|f| f.load(Ordering::Acquire)).find(|&f| f != 0)?;
    let text: [u8; 64] = read(word(label.checked_sub(NAME_BEFORE)? + NAME_TEXT).filter(|&t| t > 0xFFFF)?)?;
    Some(text.iter().copied().take_while(|&c| c != 0).collect())
}

pub fn face(entry: usize) -> Option<Face> {
    let weapon = gun_of(entry)?;
    let b: [u8; 16] = read(entry + ENTRY_ITEM)?;
    let part = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    Some(Face {
        weapon,
        item: [part(0), part(4), part(8), part(12)],
        look: number(entry + ENTRY_LOOK)?,
        flag: number(entry + ENTRY_FLAG)?,
    })
}

/// Makes an entry be for this item. `false` if it is gone.
pub fn set_face(entry: usize, f: Face) -> bool {
    if gun_of(entry).is_none() {
        return false;
    }
    // SAFETY: just read, and still an entry of the wheel for a sidearm.
    unsafe {
        engine::wr(entry + ENTRY_WEAPON, f.weapon);
        engine::wr(entry + ENTRY_ITEM, f.item);
        engine::wr(entry + ENTRY_LOOK, f.look);
        engine::wr(entry + ENTRY_FLAG, f.flag);
    }
    let slot = SLOTS.iter().map(|s| s.load(Ordering::Acquire)).find(|&s| s != 0 && word(s + SLOT_ENTRY) == Some(entry));
    let values = [ENTRY_WEAPON, ENTRY_ITEM, ENTRY_ITEM + 4, ENTRY_ITEM + 8, ENTRY_ITEM + 12, ENTRY_LOOK, ENTRY_FLAG];
    tell(slot.into_iter().flat_map(|s| values.map(|o| entry + o).into_iter().chain([s + SLOT_ENTRY])));
    true
}

/// The entries in the two slots with this label, `None` for an empty one. Of sidearms: at the top, then
/// beside it. Of long guns: at the bottom, then at the left.
pub fn in_slots(label: u32) -> Vec<Option<usize>> {
    slots_of(label).into_iter().map(|s| word(s + SLOT_ENTRY).filter(|&e| gun_of(e).is_some())).collect()
}

/// Which slot of the wheel this is, clockwise from the top. `None` until it was drawn once.
fn place_of(slot: usize) -> Option<usize> {
    let known = PLACES.iter().find(|p| p.load(Ordering::Acquire) & !7 == slot);
    let tile = word(slot + SLOT_TILE).filter(|&t| t > FROM);
    let says = tile.and_then(|t| number(t + TILE_PLACE).filter(|&n| n < 8 && number(t + TILE_PLACE + 4) == Some(n)));
    if let Some(n) = says {
        let now = slot | n as usize;
        match known {
            Some(p) => p.store(now, Ordering::Release),
            None => PLACES[NEXT_PLACE.fetch_add(1, Ordering::AcqRel) % MOST].store(now, Ordering::Release),
        }
        return Some(n as usize);
    }
    known.map(|p| p.load(Ordering::Acquire) & 7)
}

/// The player's own slots with this label, clockwise from the top. None of them while it isn't known
/// where each is.
fn slots_of(label: u32) -> Vec<usize> {
    let mut slots: Vec<usize> = SLOTS.iter().map(|s| s.load(Ordering::Acquire)).filter(|&s| s != 0 && is_slot(s) && slot_label(s) == Some(label)).collect();
    if slots.iter().any(|&s| place_of(s).is_none()) {
        return Vec::new();
    }
    slots.sort_unstable_by_key(|&s| place_of(s));
    slots
}

fn others() -> impl Iterator<Item = usize> {
    OTHERS.iter().map(|s| s.load(Ordering::Acquire)).filter(|&s| s != 0 && is_slot(s))
}

/// What the open wheel of a vehicle's loadout shows in its slots for guns: the label and the weapon.
/// Empty when it isn't open.
pub fn at_vehicle() -> Vec<(u32, u32)> {
    if !others().any(|s| word(s + SLOT_TILE).is_some_and(|t| t > FROM)) {
        return Vec::new();
    }
    others().filter_map(|s| Some((slot_label(s)?, word(s + SLOT_ENTRY).and_then(gun_of).unwrap_or(0)))).collect()
}

/// The sidearms a vehicle's or a locker's wheel shows: the slot's number, the slot, and the gun. A slot
/// that was replaced is still there for a while.
pub fn sidearms_there() -> Vec<(usize, usize, u32)> {
    let guns = others().filter(|&s| slot_label(s) == Some(SIDEARM));
    guns.filter_map(|s| Some((place_of(s)?, s, word(s + SLOT_ENTRY).and_then(gun_of)?))).collect()
}

/// Which slot of a vehicle's or a locker's wheel is highlighted, clockwise from the top.
pub fn lit_there() -> Option<usize> {
    let any = others().find(|&s| word(s + SLOT_TILE).is_some_and(|t| t > FROM))?;
    Some(number(word(any + SLOT_WHEEL)? + HIGHLIGHTED)? as usize)
}

/// The copies of entries that the open wheel draws.
pub fn copies() -> Vec<usize> {
    let mut own = [in_slots(SIDEARM), in_slots(LONGARM)].concat();
    own.extend(others().map(|s| word(s + SLOT_ENTRY)));
    let all = ENTRIES.iter().map(|e| e.load(Ordering::Acquire)).filter(|&e| e != 0 && !own.contains(&Some(e)));
    all.filter(|&e| gun_of(e).is_some()).collect()
}

/// Goes through the words of the game's memory from `from` to `to`.
fn each_word(from: usize, to: usize, mut see: impl FnMut(usize, usize)) {
    const COMMITTED: u32 = 0x1000;
    const PRIVATE: u32 = 0x20000;
    const READ_WRITE: u32 = 0x04;
    const READ_WRITE_RUN: u32 = 0x40;
    const GUARD: u32 = 0x100;
    // SAFETY: only looks up a function of a library every process has.
    let Some(proc) = (unsafe { win32::resolve_proc("kernel32.dll", "VirtualQuery") }) else { return };
    // SAFETY: the documented signature.
    let query: Query = unsafe { core::mem::transmute(proc) };
    let mut part: Vec<u8> = vec![0; STEP];
    // The copy being looked through can hold a copy of the label.
    let own = part.as_ptr() as usize..part.as_ptr() as usize + STEP;
    let mut at = from;
    while at < to {
        let mut r = Region::default();
        // SAFETY: the struct is the one Windows fills, with its size.
        if unsafe { query(at as *const c_void, &mut r, size_of::<Region>()) } == 0 || r.size == 0 {
            break;
        }
        let end = r.base.saturating_add(r.size);
        let plain = r.protect & (READ_WRITE | READ_WRITE_RUN) != 0 && r.protect & GUARD == 0;
        while r.state == COMMITTED && r.kind == PRIVATE && plain && at < end.min(to) {
            if STOP.load(Ordering::Acquire) {
                return;
            }
            let len = (end.min(to) - at).min(STEP);
            if read_into(at, &mut part[..len]) {
                for (i, w) in part[..len].chunks_exact(8).enumerate() {
                    if !own.contains(&(at + 8 * i)) {
                        see(at + 8 * i, usize::from_le_bytes(w.try_into().unwrap_or([0; 8])));
                    }
                }
            }
            at += len;
        }
        at = end;
    }
}

unsafe extern "system" fn look(_: *mut c_void) -> u32 {
    let since = sys::now_ms();
    let found = search(FROM, TO, hooks::game_base() + LABEL_CLASS);
    viper::log!("the wheel's label: found {}, after {} ms", found.len(), sys::now_ms().saturating_sub(since));
    for (i, f) in FOUND.iter().enumerate() {
        f.store(found.get(i).copied().unwrap_or(0), Ordering::Release);
    }
    LOOKING.store(false, Ordering::Release);
    0
}

#[derive(Default)]
pub struct Wheel {
    next: u64,
    wait: u64,
}

impl Wheel {
    /// The number of the text in the middle of the wheel. It stays when the wheel closes.
    pub fn kind(&mut self, now: u64) -> Option<u32> {
        let base = hooks::game_base();
        if base == 0 || LOOKING.load(Ordering::Acquire) {
            return None;
        }
        let labels = FOUND.iter().map(|f| f.load(Ordering::Acquire));
        let kind = labels.filter(|&a| a != 0 && is_label(a, base + LABEL_CLASS)).find_map(|a| number(a + TEXT_ID));
        if kind.is_none() && now >= self.next && !LOOKING.swap(true, Ordering::AcqRel) {
            self.wait = (self.wait * 2).clamp(AGAIN_MS, LONGEST_MS);
            self.next = now + self.wait;
            // SAFETY: `look` needs no argument, and `stop` waits for it before the mod goes.
            if !unsafe { sys::spawn_thread(look, core::ptr::null_mut()) } {
                LOOKING.store(false, Ordering::Release);
            }
        }
        if kind.is_some() {
            self.wait = 0;
        }
        kind
    }
}

/// Ends the search and waits for it, before the mod is unloaded.
pub fn stop() {
    STOP.store(true, Ordering::Release);
    for _ in 0..100 {
        if !LOOKING.load(Ordering::Acquire) && !SWEEPING.load(Ordering::Acquire) {
            // Let its last few instructions go by before the mod may be unloaded.
            sys::sleep_ms(20);
            break;
        }
        sys::sleep_ms(10);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_is_known_by_its_class_and_number() {
        const CLASS: usize = 0x7FF6_5432_0000;
        let mut o = vec![0u64; 32];
        let at = o.as_ptr() as usize + 0x80;
        o[16] = CLASS as u64;
        o[(0x80 - LABEL_ID) / 8] = u64::from(KIND) << 32;
        o[16 + TEXT_ID / 8] = u64::from(SIDEARM);
        assert_eq!((0x80 - LABEL_ID) % 8, 4);
        assert!(is_label(at, CLASS) && !is_label(at, CLASS + 8));
        assert_eq!(number(at + TEXT_ID), Some(SIDEARM));
        assert_eq!(search(at & !0xFFF, at + 0x40, CLASS), [at]);
        o[(0x80 - LABEL_ID) / 8] = 0;
        assert!(!is_label(at, CLASS), "another label");
        assert_eq!(search(at & !0xFFF, at + 0x40, CLASS), []);
        assert_eq!(word(8), None);
    }

    #[test]
    fn rows_of_the_list_are_left_out_and_come_back() {
        const LONG: u32 = 0xA4C5_1AAE;
        let row = |kind: u32, gun: u32| [ITEM, 0, 7, 9, kind, gun, 0xC000_0003, 1, 5, u32::MAX];
        // On its own a row isn't known, and a long gun's is none of these.
        let mut o: Vec<u64> = vec![0; 80];
        let at = o.as_mut_ptr() as usize;
        let mut set = |i: usize, r: [u32; 10]| {
            for (k, p) in r.chunks(2).enumerate() {
                o[10 + i * 5 + k] = u64::from(p[1]) << 32 | u64::from(p[0]);
            }
        };
        set(0, row(ENTRY_SIDEARM, 0x5875_B5DC));
        let kind = |i: usize| at + 80 + i * ROW + ROW_ITEM;
        assert_eq!(row_gun(kind(0)), None, "alone");
        set(1, row(ENTRY_LONG, LONG));
        set(2, row(ENTRY_SIDEARM, 0x817F_229B));
        let find = || {
            let mut rows = Vec::new();
            search_entries(at & !0xFFF, at + 640, &mut rows);
            rows
        };
        assert_eq!(find(), [kind(0), kind(2)]);
        put(&ROWS, &find());
        assert_eq!(leave_out(|w| w != 0x817F_229B), 1);
        assert!(is_shown(kind(2)) && !is_shown(kind(1)), "the scripts are told");
        assert_eq!([0, 1, 2].map(|i| number(kind(i))), [ENTRY_SIDEARM, ENTRY_LONG, LEFT_OUT].map(Some));
        assert_eq!(leave_out(|w| w != 0x817F_229B), 0, "already so");
        assert_eq!(find(), [kind(0), kind(2)], "still known");
        assert_eq!(leave_out(|_| true), 1);
        assert_eq!([0, 1, 2].map(|i| number(kind(i))), [ENTRY_SIDEARM, ENTRY_LONG, ENTRY_SIDEARM].map(Some));
        put(&ROWS, &[]);
    }

    #[test]
    fn a_sidearm_entry_and_its_slot_are_known() {
        let far = FROM as u64 + 0x1000;
        let mut o = vec![0u64; 64];
        let at = o.as_ptr() as usize;
        for i in [0, 1, 2, 6] {
            o[i] = far;
        }
        o[ENTRY_WEAPON / 8] = 0x10DF_1CEF_5875_B5DC;
        o[ENTRY_KIND / 8] = 1 << 32 | u64::from(ENTRY_SIDEARM);
        o[ENTRY_PLACE / 8] = 0xFFFF_FFFF << 32 | 0x2005F;
        // A slot that shows it.
        let slot = at + 0x100;
        o[32] = far;
        o[33] = far;
        o[34] = at as u64;
        o[36] = 1 << 32 | u64::from(SIDEARM);
        o[37] = far;
        assert_eq!(gun_of(at), Some(0x5875_B5DC));
        assert_eq!(search_entries(at & !0xFFF, at + 0x200, &mut Vec::new()), (vec![at], vec![slot]));
        put(&SLOTS, &[slot]);
        assert!(in_slots(SIDEARM).is_empty(), "not known where it is");
        PLACES[0].store(slot, Ordering::Release);
        assert_eq!(in_slots(SIDEARM), [Some(at)]);
        // Highlighted: the entry has its number in the slot, the wheel that of the slot.
        o[ENTRY_PLACE / 8] = 0x2005F;
        assert_eq!(in_slots(SIDEARM), [Some(at)]);
        o[ENTRY_PLACE / 8] = 0xFFFF_FFFF << 32 | 0x2005F;
        let (mut wheel, mut middle) = (vec![0u32; 80], vec![0u32; 32]);
        o[33] = wheel.as_mut_ptr() as u64;
        o[37] = middle.as_mut_ptr() as u64;
        assert!(highlighted().is_none() && !is_own(slot), "not the wheel's middle");
        middle[2] = o[33] as u32;
        middle[3] = (o[33] >> 32) as u32;
        wheel[HIGHLIGHTED / 4] = 4;
        assert!(is_own(slot));
        assert_eq!((highlighted(), named()), (Some(4), None));
        middle[MIDDLE_ITEM / 4..][..4].copy_from_slice(&[ITEM, 0, 1, 2]);
        assert_eq!(named(), Some([ITEM, 0, 1, 2]));
        // What the wheel draws for the slot.
        assert_eq!(count(SIDEARM, 0, 2, 4), None, "not drawn");
        let mut tile = vec![0u32; 40];
        o[35] = tile.as_mut_ptr() as u64;
        assert_eq!(count(SIDEARM, 0, 2, 4), Some(false), "something else");
        for i in [TILE_IS, TILE_AT, TILE_OF] {
            tile[i / 4] = 1;
        }
        assert_eq!(count(SIDEARM, 0, 1, 1), None, "one gun needs no numbers");
        assert_eq!(count(SIDEARM, 0, 5, 4), Some(false));
        assert_eq!(count(SIDEARM, 0, 2, 4), Some(true));
        assert_eq!(tile[TILE_AT / 4..][..4], [2, 4, 1, 0]);
        assert_eq!(count(SIDEARM, 0, 2, 4), None, "already so");
        // The tile says where the slot is.
        tile[TILE_PLACE / 4] = 1;
        assert_eq!(place_of(slot), Some(0), "said once only");
        tile[TILE_PLACE / 4 + 1] = 1;
        assert_eq!(place_of(slot), Some(1));
        assert_eq!(PLACES.iter().filter(|p| p.load(Ordering::Acquire) & !7 == slot).count(), 1);
        tile[TILE_LIT / 4] = 1;
        assert_eq!(count(SIDEARM, 0, 3, 4), Some(true), "highlighted");
        tile[TILE_LIT / 4] = 7;
        assert_eq!(count(SIDEARM, 0, 2, 4), Some(false), "something else");
        assert_eq!(count(SIDEARM, 1, 2, 4), None, "no such slot");
        o[35] = 0;
        o[33] = far;
        o[37] = far;
        o[34] = 0;
        assert_eq!(in_slots(SIDEARM), [None], "an empty slot keeps its place");
        o[34] = at as u64;
        assert!(copies().is_empty());
        let was = face(at).unwrap();
        let other = Face { weapon: 0x817F_229B, item: [0x8000_0000, 0, 0x5004_E0F6, 0x23DA_9891], look: 7, flag: 0 };
        assert!(set_face(at, other));
        assert_eq!(face(at), Some(other));
        assert_eq!((o[3], o[4], o[5] as u32), (0x8000_0000_817F_229B, 0x5004_E0F6_0000_0000, 0x23DA_9891), "as the game has it");
        assert_eq!((o[6], o[ENTRY_PLACE / 8]), (far, 0xFFFF_FFFF << 32 | 0x2005F), "the rest stays");
        assert_eq!(o[ENTRY_KIND / 8] as u32, ENTRY_SIDEARM);
        assert!(set_face(at, was));
        assert_eq!(face(at), Some(was));
        put(&SLOTS, &[]);
        put(&ENTRIES, &[at]);
        assert_eq!(copies(), [at]);
        put(&ENTRIES, &[]);
        o[ENTRY_KIND / 8] = u64::from(ENTRY_LONG);
        assert!(gun_of(at).is_some(), "a long gun");
        o[36] = 1 << 32 | u64::from(LONGARM);
        put(&SLOTS, &[slot]);
        assert_eq!((in_slots(LONGARM), in_slots(SIDEARM)), (vec![Some(at)], vec![]));
        o[ENTRY_KIND / 8] = 0x8474_4457;
        assert_eq!(gun_of(at), None, "binoculars stay as they are");
        assert!(!set_face(at, was));
        put(&SLOTS, &[]);
    }
}
