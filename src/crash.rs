//! What is known when the program dies: a file for the next start, or a line for the one that started it.
use crate::{jit, lang::{tr, trf}};
use std::{ffi::c_void, fs, io::Write as _, path::{Path, PathBuf}, sync::{atomic::{AtomicBool, Ordering::Relaxed}, Mutex, OnceLock}};

type Ptr = *const c_void;
#[repr(C)]
struct Record { code: u32, flags: u32, next: Ptr, at: usize, n: u32, info: [usize; 15] }
#[repr(C)]
struct Pointers { record: *const Record, context: *const u8 }
#[link(name = "kernel32")]
extern "system" {
    fn AddVectoredExceptionHandler(first: u32, f: unsafe extern "system" fn(*const Pointers) -> i32) -> Ptr;
    fn SetUnhandledExceptionFilter(f: unsafe extern "system" fn(*const Pointers) -> i32) -> Ptr;
    fn SetThreadStackGuarantee(n: *mut u32) -> i32;
    fn GetModuleHandleExW(flags: u32, at: usize, m: *mut usize) -> i32;
    fn GetModuleFileNameW(m: usize, name: *mut u16, n: u32) -> u32;
    fn GetCurrentThreadStackLimits(low: *mut usize, high: *mut usize);
}

/// The file to write; none: the standard error.
static TO: OnceLock<Option<PathBuf>> = OnceLock::new();
static GAME: Mutex<String> = Mutex::new(String::new());
static DONE: AtomicBool = AtomicBool::new(false);
/// The game being played, or nothing.
pub fn playing(id: &str) { if let Ok(mut g) = GAME.lock() { *g = id.into(); } }

/// The module at an address, and where it starts.
unsafe fn module(at: usize) -> Option<(String, usize)> {
    let (mut m, mut name) = (0, [0; 512]);
    // From an address, without holding it.
    if GetModuleHandleExW(6, at, &mut m) == 0 { return None; }
    let n = GetModuleFileNameW(m, name.as_mut_ptr(), 512) as usize;
    let name = String::from_utf16_lossy(&name[..n]);
    // Only the name: the folders tell who the player is.
    Some((name.rsplit('\\').next().unwrap_or("").into(), m))
}
unsafe fn place(at: usize) -> String {
    if let Some(k) = jit::within(at) { return trf!("code natif du jeu +{k:X}", "native code of the game +{k:X}"); }
    module(at).map_or(format!("{at:X}"), |(n, m)| format!("{n}+{:X}", at - m))
}
fn tell(what: &str) {
    if DONE.swap(true, Relaxed) { return; }
    let (y, mo, d, _, h, mi, s) = crate::local_time();
    let game = GAME.try_lock().map(|g| g.clone()).unwrap_or_default();
    let key = jit::key().map_or(String::new(), |k| trf!("\r\nadresse dans le jeu: {k:08X}", "\r\naddress in the game: {k:08X}"));
    let text = format!("gb-recomp {}  {y}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}\r\n{}: {}{key}\r\n{what}\r\n", env!("CARGO_PKG_VERSION"), tr("jeu", "game"), if game.is_empty() { tr("aucun", "none") } else { &game });
    match TO.get() {
        Some(Some(p)) => { if let Some(d) = p.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(p, text); }
        _ => { let _ = std::io::stderr().write_all(text.as_bytes()); }
    }
}
unsafe fn describe(p: *const Pointers) -> String {
    let (r, c) = (&*(*p).record, (*p).context);
    let reg = |k: usize| (c.add(0x78 + k * 8) as *const usize).read();
    const NAMES: [&str; 16] = ["RAX", "RCX", "RDX", "RBX", "RSP", "RBP", "RSI", "RDI", "R8", "R9", "R10", "R11", "R12", "R13", "R14", "R15"];
    let mut t = trf!("erreur {:08X} dans {}", "error {:08X} in {}", r.code, place(r.at));
    if r.code == 0xC000_0005 && r.n >= 2 { t += &format!(" ({} {:X})", ["read", "write"].get(r.info[0]).unwrap_or(&"run"), r.info[1]); }
    t += "\r\n";
    for (k, n) in NAMES.iter().enumerate() { t += &format!("{n}={:X}{}", reg(k), if k % 4 == 3 { "\r\n" } else { " " }); }
    // Numbers of the stack that lead into the program: who called whom, and a few leftovers.
    let (mut low, mut high) = (0, 0);
    GetCurrentThreadStackLimits(&mut low, &mut high);
    let (sp, ours) = (reg(4) & !7, module(describe as *const () as usize).map_or(0, |m| m.1));
    if (low..high).contains(&sp) {
        t += tr("pile:", "stack:");
        let calls = (sp..high.min(sp + 0x4000)).step_by(8).map(|a| (a as *const usize).read()).filter(|&v| v > ours && v < ours + (64 << 20) && module(v).is_some_and(|m| m.1 == ours));
        for v in calls.take(24) { t += &format!(" +{:X}", v - ours); }
    }
    t
}
fn fatal(code: u32) -> bool { matches!(code, 0xC000_0005 | 0xC000_0006 | 0xC000_001D | 0xC000_0094 | 0xC000_0096 | 0xC000_00FD) }
/// First to know. Windows cannot find its way out of the native code of a game, and would not call `last`.
unsafe extern "system" fn first(p: *const Pointers) -> i32 {
    let r = &*(*p).record;
    // Others may expect their own errors, and recover.
    if fatal(r.code) && (jit::within(r.at).is_some() || module(r.at).is_none_or(|m| Some(m.1) == module(first as *const () as usize).map(|m| m.1))) { tell(&describe(p)); }
    0
}
unsafe extern "system" fn last(p: *const Pointers) -> i32 { tell(&describe(p)); 0 }

pub fn watch(to: Option<PathBuf>) {
    let _ = TO.set(to);
    std::panic::set_hook(Box::new(|i| {
        let why = i.payload().downcast_ref::<&str>().map(|s| s.to_string()).or(i.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
        tell(&format!("{why}\r\n{}", i.location().map_or(String::new(), |l| format!("{}:{}", l.file(), l.line()))));
    }));
    unsafe {
        // Room to say that the stack is full.
        SetThreadStackGuarantee(&mut 0x10000);
        AddVectoredExceptionHandler(1, first);
        SetUnhandledExceptionFilter(last);
    }
}
/// The report left by the last run, put away beside the others: where it is now.
pub fn left(home: &Path) -> Option<PathBuf> {
    let new = home.join(NEW);
    let when = fs::read_to_string(&new).ok()?.lines().next()?.split_once("  ")?.1.replace(':', "-");
    let to = home.join("plantages").join(format!("{when}.txt"));
    fs::create_dir_all(to.parent()?).ok()?;
    fs::rename(new, &to).ok()?;
    Some(to)
}
pub const NEW: &str = "plantage.txt";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::Console;
    /// Dies for real, in a program of its own.
    #[test]
    fn a_crash_is_told() {
        if let Ok(how) = std::env::var("GB_CRASH") {
            let to = PathBuf::from(std::env::var("GB_CRASH_TO").unwrap());
            watch(Some(to));
            playing("Essai.gb");
            // LD A,1 then forever: the native code is there, and the registers hold the console.
            let mut rom = vec![0; 0x8000];
            rom[0x100..0x104].copy_from_slice(&[0x3E, 1, 0x18, 0xFC]);
            let mut c = Console::new(rom).unwrap();
            c.frame(0, false);
            match how.as_str() { "natif" => jit::ruin(&mut c), "panique" => { let _ = std::thread::spawn(|| panic!("exprès")).join(); std::process::exit(3); } _ => unsafe { (8 as *mut u8).write_volatile(1); } }
            c.frame(0, false);
            unreachable!();
        }
        let dir = std::env::temp_dir().join(format!("gb-plantage-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for (how, says) in [("natif", "code natif du jeu"), ("panique", "exprès"), ("adresse", "write 8")] {
            let o = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "crash::tests::a_crash_is_told"]).env("GB_CRASH", how).env("GB_CRASH_TO", dir.join(NEW)).output().unwrap();
            assert!(!o.status.success(), "{how}");
            let at = left(&dir).unwrap_or_else(|| panic!("{how}: {}", String::from_utf8_lossy(&o.stderr)));
            let t = fs::read_to_string(&at).unwrap();
            println!("{t}");
            assert!(t.contains(says) && t.contains("Essai.gb") && t.contains("adresse dans le jeu: 0000010"), "{how}: {t}");
            fs::remove_file(at).unwrap();
        }
        assert_eq!(left(&dir), None);
        fs::remove_dir_all(&dir).unwrap();
    }
}
