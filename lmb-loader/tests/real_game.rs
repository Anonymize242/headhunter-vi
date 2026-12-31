//! Runs against LMB's own `larp.exe`, mapped but never started. LARP_EXE names the file,
//! MOD_DLL and MOD_DLL_2 to MOD_DLL_5 the mods.
use lmb_throw_loader::{install, Image};
use std::os::windows::ffi::OsStrExt;
use viper_layout::{game, link_offsets as lo, IMPORTS};

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: usize, flags: u32) -> usize;
    fn LoadLibraryA(name: *const u8) -> usize;
    fn GetProcAddress(module: usize, name: *const u8) -> usize;
    fn VirtualProtect(at: usize, size: usize, protect: u32, old: *mut u32) -> i32;
    fn AddVectoredExceptionHandler(first: u32, f: extern "system" fn(*const [usize; 2]) -> i32) -> usize;
}

static GAME: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static MODULE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Says where a crash happened, relative to the game and the mod.
extern "system" fn on_exception(p: *const [usize; 2]) -> i32 {
    unsafe {
        let rec = (*p)[0] as *const u32;
        if *rec == 0xC000_0005 {
            let at = *((rec as usize + 16) as *const usize);
            let info = (rec as usize + 32) as *const usize;
            let (g, m) = (GAME.load(std::sync::atomic::Ordering::Relaxed), MODULE.load(std::sync::atomic::Ordering::Relaxed));
            println!("CRASH at {at:#x} (game+{:#x}, mod+{:#x}) kind {} address {:#x} (game+{:#x})", at.wrapping_sub(g), at.wrapping_sub(m), *info, *info.add(1), (*info.add(1)).wrapping_sub(g));
            let ctx = (*p)[1];
            let rsp = *((ctx + 0x98) as *const usize);
            for i in 0..160 {
                let v = *((rsp + 8 * i) as *const usize);
                if v.wrapping_sub(m) < 0xC0000 && m != 0 { print!(" mod+{:#x}", v - m); }
                if v.wrapping_sub(g) < 0xb545000 { print!(" game+{:#x}", v - g); }
            }
            println!();
        }
    }
    0
}

#[test]
fn hooks_the_relocated_game_and_all_mods_register() {
    let exe: Vec<u16> = std::env::var_os("LARP_EXE").unwrap().encode_wide().chain([0]).collect();
    let dll = |n: &str| std::path::PathBuf::from(std::env::var_os(n).unwrap());
    let missing = std::env::temp_dir().join("no-such-mod.dll");
    let paths = [dll("MOD_DLL"), missing, dll("MOD_DLL_2"), dll("MOD_DLL_3"), dll("MOD_DLL_4"), dll("MOD_DLL_5")];
    unsafe {
        // DONT_RESOLVE_DLL_REFERENCES: map and relocate only.
        let image = Image::at(LoadLibraryExW(exe.as_ptr(), 0, 1)).expect("mapped");
        GAME.store(image.base, std::sync::atomic::Ordering::Relaxed);
        AddVectoredExceptionHandler(1, on_exception);
        println!("mapped at {:#x} size {:#x}", image.base, image.size);
        assert_ne!(image.base, 0x1_4000_0000);
        println!("replaced: {:?}", image.changed_sites());
        let i = install(&image, &paths).unwrap();
        assert!(i.mods[1].is_err(), "a mod that isn't there is left out");
        let modules = [0, 2, 3, 4, 5].map(|n| *i.mods[n].as_ref().unwrap());
        MODULE.store(modules[1], std::sync::atomic::Ordering::Relaxed);
        println!("installed; mod at {:#x}", modules[0]);
        let site = game::SUPPORTED.input_dispatch.site;
        let target = image.base + site.rva as usize;
        let code = std::slice::from_raw_parts(target as *const u8, site.bytes.len());
        assert_eq!(code[0], 0xE9);
        assert_eq!(code[7..], site.bytes[7..]);
        let stub = (target as i64 + 5 + i32::from_le_bytes(code[1..5].try_into().unwrap()) as i64) as usize;
        let stub_bytes = std::slice::from_raw_parts(stub as *const u8, 22);
        assert_eq!(stub_bytes[8..14], [0xFF, 0x25, 0, 0, 0, 0]);
        let entry = GetProcAddress(modules[0], b"viper_input_hook\0".as_ptr());
        assert_eq!(usize::from_le_bytes(stub_bytes[14..22].try_into().unwrap()), entry);
        let links = modules.map(|m| GetProcAddress(m, b"VIPER_LINK\0".as_ptr()));
        let resumes = links.map(|l| *((l + lo::HOOK_RESUME) as *const usize));
        for n in 0..4 {
            assert_eq!(resumes[n], GetProcAddress(modules[n + 1], b"viper_input_hook\0".as_ptr()), "each goes on to the next");
        }
        assert_eq!(links.map(|l| *((l + lo::MODS) as *const u32)), [5 << 16, 5 << 16 | 1, 5 << 16 | 2, 5 << 16 | 3, 5 << 16 | 4]);
        let resume = resumes[4];
        let tramp = std::slice::from_raw_parts(resume as *const u8, 21);
        assert_eq!(tramp[..7], site.bytes[..7]);
        assert_eq!(usize::from_le_bytes(tramp[13..21].try_into().unwrap()), target + 7);
        assert!(install(&image, &paths).is_err(), "a second time is refused");

        println!("hook, stub, trampoline and link block are right");

        // Fill the import slots from the system's DLLs, as Windows does when the game really starts
        // (LMB's own DLLs are left out: loading them would start its runtime).
        let r32 = |rva: usize| *((image.base + rva) as *const u32) as usize;
        let mut d = r32(r32(0x3C) + 24 + 120);
        while r32(d + 12) != 0 {
            let dll = (image.base + r32(d + 12)) as *const u8;
            let name = std::ffi::CStr::from_ptr(dll.cast()).to_string_lossy().to_lowercase();
            let system = name.starts_with("api-ms-") || name.starts_with("vcruntime") || name.starts_with("kernel");
            let module = if system { LoadLibraryA(dll) } else { 0 };
            for i in 0.. {
                let v = r32(r32(d) + 8 * i);
                if v == 0 || module == 0 {
                    break;
                }
                let f = GetProcAddress(module, (image.base + v + 2) as *const u8);
                let slot = image.base + r32(d + 16) + 8 * i;
                let mut old = 0;
                assert_ne!(VirtualProtect(slot, 8, 4, &mut old), 0);
                *(slot as *mut usize) = f;
            }
            d += 20;
        }
        for (n, (d, f)) in links.iter().flat_map(|l| IMPORTS.iter().enumerate().map(move |(n, i)| (l + lo::IMPORTS + 8 * n, i))) {
            let slot = *(n as *const usize);
            let real = GetProcAddress(LoadLibraryA(format!("{d}\0").as_ptr()), format!("{f}\0").as_ptr());
            if *f == "GetCurrentThreadId" {
                let id: extern "system" fn() -> u32 = std::mem::transmute(*(slot as *const usize));
                assert_eq!(id(), std::thread::spawn(move || id()).join().unwrap(), "one id for every worker");
                continue;
            }
            assert!(real != 0 && *(slot as *const usize) == real, "{d}!{f}");
        }
        for m in modules {
            let early: extern "C" fn() = std::mem::transmute(GetProcAddress(m, b"viper_early_init\0".as_ptr()));
            early();
        }
        println!("registered");
        // The game has these; VIper looks for them before it changes anything in the game.
        for d in [c"user32.dll", c"xinput1_4.dll"] {
            assert_ne!(LoadLibraryA(d.as_ptr().cast()), 0);
        }
        for m in modules {
            // Only in a Phone Dialer built with its `selftest` feature.
            let f = GetProcAddress(m, b"dialer_selftest\0".as_ptr());
            if f != 0 {
                let run: extern "C" fn() -> u32 = std::mem::transmute(f);
                assert_eq!(run(), 0, "the step that went wrong");
                println!("the dial pad works");
            }
        }
    }
}
