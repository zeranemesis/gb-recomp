//! gb-recomp: Game Boy, Color and Advance games turned into native code in memory, then run. No emulated processor, nothing of a game on the disk.
#![windows_subsystem = "windows"]
#![allow(function_casts_as_integer)]
mod arm; mod art; mod asm; mod bios; mod cheats; mod console; mod crash; mod disk; mod filter; mod gb; mod gba; mod gpu; mod image; mod jit; mod lang; mod mods; mod music; mod net; mod pace; mod psg; mod ra; mod sm83; mod tour; mod ui; mod win; mod zip;
#[cfg(test)] mod roms;

/// Year, month, day, day of the week, hours, minutes, seconds.
pub fn local_time() -> (u64, u64, u64, u64, u64, u64, u64) {
    #[link(name = "kernel32")]
    extern "system" { fn GetLocalTime(t: *mut [u16; 8]); }
    let mut t = [0; 8];
    unsafe { GetLocalTime(&mut t); }
    let [y, mo, w, d, h, mi, s, _] = t.map(|v| v as u64);
    (y, mo, d, w, h, mi, s)
}
/// Windows would run a program it finds unimportant on its slowest cores, or stretch its waits.
fn full_speed() {
    #[link(name = "kernel32")]
    extern "system" { fn GetCurrentProcess() -> isize; fn SetProcessInformation(p: isize, what: i32, d: *const [u32; 3], size: u32) -> i32; }
    // Power throttling: version 1, speed and timers under control, both off.
    unsafe { SetProcessInformation(GetCurrentProcess(), 4, &[1, 5, 0], 12); }
}

/// Pictures side by side in a file, each as rows of dots.
fn bitmap(shots: &[Vec<Vec<u32>>], out: &str) -> std::io::Result<()> {
    let (w, h) = (shots[0][0].len() * shots.len(), shots[0].len());
    let mut o = b"BM".to_vec();
    for v in [54 + (w * h * 4) as u32, 0, 54, 40, w as u32, h as u32, 1 | 32 << 16, 0, (w * h * 4) as u32, 0, 0, 0, 0] { o.extend(v.to_le_bytes()); }
    for y in (0..h).rev() { for s in shots { for d in &s[y] { o.extend(d.to_le_bytes()); } } }
    std::fs::write(out, o)
}
/// Plays a game without a window: its speed, and four moments side by side in a picture.
fn bench(rom: &str, n: u32, out: &str) {
    let rom = std::fs::read(rom).expect("jeu");
    let t = std::time::Instant::now();
    let mut c = console::Console::new(rom).expect("jeu");
    let load = t.elapsed();
    let t = std::time::Instant::now();
    let mut shots = vec![];
    for f in 0..n {
        c.frame(if f % 128 < 6 { 8 } else if f % 64 == 40 { 1 } else { 0 }, false);
        if (f + 1) % (n / 4).max(1) == 0 { let s = c.source(); shots.push((0..s.h).map(|y| (0..s.w).map(|x| s.small(x, y, s.w, s.h)).collect::<Vec<_>>()).collect::<Vec<_>>()); }
    }
    println!("chargement {load:?}, {:.0} images/s", n as f64 / t.elapsed().as_secs_f64());
    bitmap(&shots, out).expect("image");
}

fn main() {
    full_speed();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Without a window, whoever started the program reads what it says.
    crash::watch(if args.first().is_some_and(|a| a.starts_with("--")) { None } else { Some(win::config_path().with_file_name(crash::NEW)) });
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--bench", rom, n, out] => bench(rom, n.parse().expect("nombre d'images"), out),
        ["--essai", dir, out] => tour::all(dir.as_ref(), out.as_ref(), 20000).expect("rapport"),
        ["--essai", dir, out, n] => tour::all(dir.as_ref(), out.as_ref(), n.parse().expect("nombre d'images")).expect("rapport"),
        ["--essai-un", n, shot] => tour::one(n.parse().expect("nombre d'images"), shot),
        [path, ..] => win::direct(std::path::Path::new(path)),
        [] => win::launcher(None),
    }
}
