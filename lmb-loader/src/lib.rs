//! LMB runs the game as an ordinary, relocated executable (`larp.exe`) with sections added at its
//! end. VIper's own loader only accepts the game at its preferred base and original size, so it
//! never finds it there. This DLL, loaded from LMB's `mods` folder, does for a few mods what that
//! loader would: map them, fill their link blocks, and put their hooks, one after the other, in
//! front of the game's pad handler. Nothing is changed unless the build and the bytes at the hook are the expected ones.

use std::ffi::c_void;
use std::fmt::Write as _;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use viper_layout::{game, link_offsets as lo, HookKind, ABI_VERSION, HOOK_EXPORT, IMPORTS, LINK_EXPORT, LINK_MAGIC};

/// Those that are installed are started, each on its own: one that fails doesn't stop the others.
const MOD_FILES: [&str; 5] = [
    "viper_melee_throw_lock_on.dll",
    "viper_save_now.dll",
    "viper_outfit_swap.dll",
    "viper_phone_dialer.dll",
    "viper_call_vehicle.dll",
];
const PAGE: usize = 0x1000;
/// Where the copied prologue starts in the stub page.
const TRAMPOLINE: usize = 0x40;

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> usize;
    fn GetModuleFileNameW(module: usize, buf: *mut u16, len: u32) -> u32;
    fn LoadLibraryW(name: *const u16) -> usize;
    fn GetProcAddress(module: usize, name: *const u8) -> usize;
    fn VirtualAlloc(at: usize, size: usize, kind: u32, protect: u32) -> usize;
    fn VirtualProtect(at: usize, size: usize, protect: u32, old: *mut u32) -> i32;
    fn FlushInstructionCache(process: isize, at: usize, size: usize) -> i32;
    fn DisableThreadLibraryCalls(module: usize) -> i32;
}

static SELF: AtomicUsize = AtomicUsize::new(0);

/// What the mod gets for `GetCurrentThreadId`. The game runs its pad handler on whichever of its
/// workers is free, and VIper lets a mod act on only one of them, which here is about one frame in
/// eight. VIper's own lock already keeps two calls from running at once, and any worker can become
/// the one it picks, so to the mod they are all the same thread.
extern "system" fn any_worker() -> u32 {
    1
}
static ANY_WORKER: extern "system" fn() -> u32 = any_worker;

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}

fn module_path(module: usize) -> PathBuf {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    PathBuf::from(std::ffi::OsString::from_wide(&buf[..n]))
}

/// A readable mapped executable image.
#[derive(Clone, Copy)]
pub struct Image {
    pub base: usize,
    pub size: usize,
    pub timestamp: u32,
}

impl Image {
    /// # Safety
    /// `base` must be the base of a mapped 64-bit image.
    pub unsafe fn at(base: usize) -> Option<Self> {
        let r32 = |a: usize| (a as *const u32).read_unaligned();
        if base == 0 || (base as *const u16).read_unaligned() != 0x5A4D {
            return None;
        }
        let nt = base + r32(base + 0x3C) as usize;
        (r32(nt) == 0x4550).then(|| Self { base, size: r32(nt + 0x50) as usize, timestamp: r32(nt + 8) })
    }

    unsafe fn bytes(&self, rva: u32, len: usize) -> Option<&[u8]> {
        (rva as usize + len <= self.size).then(|| std::slice::from_raw_parts((self.base + rva as usize) as *const u8, len))
    }

    unsafe fn cstr(&self, rva: u32) -> &str {
        let p = (self.base + rva as usize) as *const u8;
        let n = (0..512).position(|i| *p.add(i) == 0).unwrap_or(0);
        std::str::from_utf8(std::slice::from_raw_parts(p, n)).unwrap_or("")
    }

    /// The address of the import slot of `dll!name`.
    unsafe fn import_slot(&self, dll: &str, name: &str) -> Option<usize> {
        let r32 = |rva: u32| ((self.base + rva as usize) as *const u32).read_unaligned();
        let nt = r32(0x3C);
        let mut d = r32(nt + 24 + 120);
        while d != 0 && r32(d + 12) != 0 {
            let (names, slots) = (r32(d), r32(d + 16));
            if names != 0 && self.cstr(r32(d + 12)).eq_ignore_ascii_case(dll) {
                for i in 0.. {
                    let v = ((self.base + (names + 8 * i) as usize) as *const u64).read_unaligned();
                    if v == 0 {
                        break;
                    }
                    if v >> 63 == 0 && self.cstr(v as u32 + 2) == name {
                        return Some(self.base + (slots + 8 * i) as usize);
                    }
                }
            }
            d += 20;
        }
        None
    }

    /// The known game sites whose bytes aren't the original ones (LMB replaces a few functions).
    ///
    /// # Safety
    /// The image must stay mapped.
    pub unsafe fn changed_sites(&self) -> Vec<&'static str> {
        let commands = game::COMMANDS.iter().flat_map(|c| [&c.handler, &c.id]);
        game::SUPPORTED
            .sites
            .iter()
            .chain(commands)
            .filter(|s| s.is_known() && self.bytes(s.rva, s.bytes.len()) != Some(s.bytes))
            .map(|s| s.name)
            .collect()
    }
}

/// Two pages (code, then data) within reach of a 32-bit jump from anywhere in the image.
unsafe fn alloc_near(image: &Image) -> Option<usize> {
    const STEP: usize = 0x1_0000;
    let low = image.base & !(STEP - 1);
    let high = (image.base + image.size + STEP - 1) & !(STEP - 1);
    (0..0x4000usize).find_map(|i| {
        [high + i * STEP, low.checked_sub((i + 1) * STEP)?].into_iter().find_map(|at| {
            // MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE
            let p = VirtualAlloc(at, 2 * PAGE, 0x3000, 0x04);
            (p != 0).then_some(p)
        })
    })
}

fn jump_to(target: usize) -> [u8; 14] {
    let mut b = [0xFF, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    b[6..].copy_from_slice(&(target as u64).to_le_bytes());
    b
}

/// The mods, started in `image`.
pub struct Installed {
    /// The module of each mod, in the order given, or why it wasn't started.
    pub mods: Vec<Result<usize, String>>,
    /// How often the game has called the hook.
    pub calls: &'static AtomicU64,
}

/// Maps a mod that hasn't been started yet: its module, link block and hook entry.
unsafe fn map(path: &Path) -> Result<(usize, usize, usize), String> {
    let module = LoadLibraryW(wide(path).as_ptr());
    if module == 0 {
        return Err(format!("it didn't load: {}", std::io::Error::last_os_error()));
    }
    let export = |name: &str| match GetProcAddress(module, format!("{name}\0").as_ptr()) {
        0 => Err(format!("it has no {name}")),
        a => Ok(a),
    };
    let (link, entry) = (export(LINK_EXPORT)?, export(HOOK_EXPORT)?);
    let get32 = |o: usize| ((link + o) as *const u32).read_unaligned();
    if ((link + lo::MAGIC) as *const u64).read_unaligned() != LINK_MAGIC || get32(lo::ABI) != ABI_VERSION {
        return Err("it was built for another VIper".into());
    }
    if get32(lo::LINKED) != 0 {
        return Err("it is already running".into());
    }
    Ok((module, link, entry))
}

/// Maps the mods and hooks them into the game. Fails, changing nothing, if none can be started.
///
/// # Safety
/// `image` must be the mapped game, and nothing may be running its pad handler's first bytes.
pub unsafe fn install(image: &Image, paths: &[PathBuf]) -> Result<Installed, String> {
    let build = &game::SUPPORTED;
    if image.timestamp != build.timestamp {
        return Err(format!("this is another game build ({:#x})", image.timestamp));
    }
    let site = build.input_dispatch.site;
    let HookKind::Prologue { len } = build.input_dispatch.kind else {
        return Err("unexpected hook kind".into());
    };
    let len = len as usize;
    let found = image.bytes(site.rva, site.bytes.len()).ok_or("the hook is outside the game")?;
    if found != site.bytes {
        return Err(format!("the pad handler is already changed: {found:02x?}"));
    }
    let mut slots = Vec::new();
    for (dll, name) in IMPORTS {
        slots.push(image.import_slot(dll, name).ok_or_else(|| format!("the game doesn't import {dll}!{name}"))?);
    }

    let found: Vec<_> = paths.iter().map(|p| map(p)).collect();
    let mods: Vec<(usize, usize)> = found.iter().flatten().map(|&(_, link, entry)| (link, entry)).collect();
    let started: Vec<Result<usize, String>> = found.into_iter().map(|m| m.map(|m| m.0)).collect();
    let Some(&(_, first)) = mods.first() else {
        return Err(format!("no mod to start: {started:?}"));
    };

    let page = alloc_near(image).ok_or("no free memory near the game")?;
    let counter = page + PAGE;
    let put = |at: usize, b: &[u8]| std::ptr::copy_nonoverlapping(b.as_ptr(), at as *mut u8, b.len());
    // lock inc qword [rip + counter]; jmp entry
    let mut count = [0xF0, 0x48, 0xFF, 0x05, 0, 0, 0, 0];
    count[4..].copy_from_slice(&((counter - (page + 8)) as u32).to_le_bytes());
    put(page, &count);
    put(page + 8, &jump_to(first));
    // The handler's own first instructions, then the rest of it.
    let target = image.base + site.rva as usize;
    put(page + TRAMPOLINE, &site.bytes[..len]);
    put(page + TRAMPOLINE + len, &jump_to(target + len));
    let mut old = 0;
    if VirtualProtect(page, PAGE, 0x20, &mut old) == 0 {
        return Err("the stub can't be made executable".into());
    }
    FlushInstructionCache(-1, page, PAGE);

    // A lone mod is still mod 0 of 2, so its log and settings go to `mods\<name>` as with VIper's
    // own loader.
    let count = mods.len().max(2) as u32;
    for (n, &(link, _)) in mods.iter().enumerate() {
        let put32 = |o: usize, v: u32| ((link + o) as *mut u32).write_unaligned(v);
        let put64 = |o: usize, v: usize| ((link + o) as *mut u64).write_unaligned(v as u64);
        put64(lo::GAME_BASE, image.base);
        // Each mod goes on to the next one, the last to the game's own handler.
        put64(lo::HOOK_RESUME, mods.get(n + 1).map_or(page + TRAMPOLINE, |next| next.1));
        put32(lo::GAME_TIMESTAMP, image.timestamp);
        put32(lo::MODS, count << 16 | n as u32);
        for (i, s) in slots.iter().enumerate() {
            put64(lo::IMPORTS + 8 * i, *s);
        }
        if let Some(i) = IMPORTS.iter().position(|i| i.1 == "GetCurrentThreadId") {
            put64(lo::IMPORTS + 8 * i, &raw const ANY_WORKER as usize);
        }
        ((link + lo::LINKED) as *mut u32).write_volatile(1);
    }

    let rel = i32::try_from(page as i64 - (target as i64 + 5)).map_err(|_| "the stub is too far away")?;
    let mut patch = vec![0x90u8; len];
    patch[0] = 0xE9;
    patch[1..5].copy_from_slice(&rel.to_le_bytes());
    if VirtualProtect(target, len, 0x40, &mut old) == 0 {
        return Err(format!("the game's code can't be changed: {}", std::io::Error::last_os_error()));
    }
    put(target, &patch);
    VirtualProtect(target, len, old, &mut old);
    FlushInstructionCache(-1, target, len);
    Ok(Installed { mods: started, calls: &*(counter as *const AtomicU64) })
}

fn run() {
    let me = module_path(SELF.load(Ordering::Relaxed));
    let log = me.with_extension("log");
    let mut text = String::new();
    let mut say = |line: String| {
        let _ = writeln!(text, "{line}");
        let _ = std::fs::write(&log, &text);
    };
    let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| Path::new(&d).join("VIper").join("mods")) else {
        return say("LOCALAPPDATA isn't set".into());
    };
    let paths: Vec<PathBuf> = MOD_FILES.iter().map(|f| dir.join(f)).filter(|p| p.is_file()).collect();
    // SAFETY: the process's own executable, and the game hasn't got as far as reading the pad yet.
    unsafe {
        let Some(image) = Image::at(GetModuleHandleW(std::ptr::null())) else {
            return say("no executable image".into());
        };
        say(format!("{} at {:#x}, size {:#x}, build {:#x}", module_path(0).display(), image.base, image.size, image.timestamp));
        let installed = match install(&image, &paths) {
            Ok(i) => i,
            Err(e) => return say(format!("not started: {e}")),
        };
        for (path, started) in paths.iter().zip(&installed.mods) {
            match started {
                Ok(_) => say(format!("{} is hooked in", path.display())),
                Err(e) => say(format!("{} was left out: {e}", path.display())),
            }
        }
        let mut waited = 0;
        for at in [15, 60, 180, 600] {
            std::thread::sleep(std::time::Duration::from_secs(at - waited));
            waited = at;
            say(format!("after {at} s: hook called {} times", installed.calls.load(Ordering::Relaxed)));
        }
        say(format!("functions LMB replaced: {:?}", image.changed_sites()));
    }
}

/// # Safety
/// Called by Windows.
#[no_mangle]
pub unsafe extern "system" fn DllMain(module: usize, reason: u32, _: *mut c_void) -> i32 {
    if reason == 1 {
        SELF.store(module, Ordering::Relaxed);
        DisableThreadLibraryCalls(module);
        // Not here: Windows is still loading this DLL.
        let _ = std::thread::Builder::new().name("lmb-throw-loader".into()).spawn(run);
    }
    1
}
