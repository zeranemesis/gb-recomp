//! gb-recomp: Game Boy, Color and Advance games turned into native code in memory, then run. No emulated processor, nothing on disk.
#![allow(function_casts_as_integer)]
mod arm; mod asm; mod bios; mod filter; mod gb; mod gba; mod gpu; mod jit; mod music; mod psg; mod sm83;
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

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n: u32 = a[1].parse().unwrap();
    let rom = std::fs::read(&a[0]).unwrap();
    let press = |f: u32| if f % 128 < 6 { 8 } else if f % 64 == 40 { 1 } else { 0 };
    macro_rules! go { ($m:ident, $kind:ident) => {{
        let t = std::time::Instant::now();
        let mut c = $m::Console::new(rom).unwrap();
        let load = t.elapsed();
        let t = std::time::Instant::now();
        // Four moments side by side.
        let mut shots = vec![];
        for f in 0..n { c.keys = press(f); if std::env::var("STEP").is_ok() { c.step = true; } if std::env::var("AT").is_ok_and(|v| v.parse() == Ok(f)) { unsafe { gb::TRACE = 150000; gba::TRACE = 150000; } c.jit.lone = true; c.jit.flush(); c.marks.fill(0); } c.frame(); if (f + 1) % (n / 4) == 0 { let s = c.source(); shots.push((0..s.h).map(|y| { let k = s.scale[y].0 as usize; (0..s.w).map(|x| s.dots[y * s.stride + x * k]).collect::<Vec<_>>() }).collect::<Vec<_>>()); } }
        if shots.iter().all(|s| s.iter().all(|l| l.iter().all(|&d| d == s[0][0]))) { print!("VIDE "); }
        println!("{:?} chargement {load:?}, {} blocs, {:.0} images/s, {} blocs, key {:08x}, {} sons", c.$kind, c.ahead, n as f64 / t.elapsed().as_secs_f64(), c.jit.count, c.cpu.key, c.pcm.len());
        if std::env::var("SEE").is_ok() { eprintln!("io {:02x?}", (0..0x60).map(|k| c.seen(0x0400_0000 + k)).collect::<Vec<_>>()); eprintln!("ie {:02x} if {:02x} lcdc {:02x} ime {} stat {:02x}", c.seen(0xFFFF), c.seen(0xFF0F), c.seen(0xFF40), 0, c.seen(0xFF41)); eprintln!("cyc {} next {} halt {}", c.cpu.cyc, c.cpu.next, c.cpu.halt); }
        if let Ok(f) = std::env::var("MEM") { std::fs::write(f, &c.mem[..]).unwrap(); }
        let (w, h) = (shots[0][0].len() * shots.len(), shots[0].len());
        let mut o = b"BM".to_vec();
        for v in [54 + (w * h * 4) as u32, 0, 54, 40, w as u32, h as u32, 1 | 32 << 16, 0, (w * h * 4) as u32, 0, 0, 0, 0] { o.extend(v.to_le_bytes()); }
        for y in (0..h).rev() { for s in &shots { for d in &s[y] { o.extend(d.to_le_bytes()); } } }
        std::fs::write(&a[2], o).unwrap();
    }} }
    if a[0].ends_with(".gba") { go!(gba, kept) } else { go!(gb, chip) }
}
