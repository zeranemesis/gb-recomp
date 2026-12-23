//! Public test ROMs, folder given by GB_TEST_ROMS: c-sp/game-boy-test-roms in `gb`, jsmolka/gba-tests in `gba`. No game.
use std::path::{Path, PathBuf};

fn files(at: &Path, out: &mut Vec<PathBuf>) {
    let Ok(dir) = std::fs::read_dir(at) else { return };
    for f in dir { let p = f.unwrap().path(); if p.is_dir() { files(&p, out) } else { out.push(p) } }
    out.sort();
}

/// None: still running. With it, what the test says of its failure.
fn gb(rom: Vec<u8>, blargg: bool) -> (Option<bool>, String) {
    let mut c = crate::gb::Console::new(rom).unwrap();
    let mut text = String::new();
    for f in 1..=3600 {
        c.frame();
        if f % 30 != 0 { continue; }
        if blargg {
            // The tiles of the text have the numbers of its letters.
            text = (0x9800..0x9C00).map(|a| match c.seen(a) & 127 { b @ 33..=126 => b as char, _ => ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
            if text.contains("passed") { return (Some(true), text); }
            if text.contains("failed") { return (Some(false), text); }
        } else {
            // C B E D L H, as mooneye leaves them.
            if c.cpu.r[..6] == [5, 3, 13, 8, 34, 21] { return (Some(true), text); }
            if c.cpu.r[..6] == [0x42; 6] { return (Some(false), text); }
        }
    }
    (None, text)
}

fn gba(rom: Vec<u8>, thumb: bool) -> (Option<bool>, String) {
    let mut c = crate::gba::Console::new(rom).unwrap();
    for _ in 0..600 { c.frame(); }
    // Without a text on the screen the test never reached its end, whatever the register says.
    let s = c.source();
    if s.dots.iter().all(|&d| d == s.dots[0]) { return (None, String::new()); }
    let n = c.cpu.r[if thumb { 7 } else { 12 }];
    (Some(n == 0), format!("test {n}"))
}

/// Every ROM of a folder. Those named in `must` have no excuse; the rest is a measure of exactness.
fn all(dir: &str, least: usize, must: &[&str]) {
    let root = PathBuf::from(std::env::var("GB_TEST_ROMS").expect("GB_TEST_ROMS"));
    let mut list = vec![];
    files(&root.join(dir), &mut list);
    let (mut good, mut ran, mut bad) = (0, 0, vec![]);
    for p in list {
        let name = p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        let old = name.ends_with(".gb") || name.ends_with(".gbc");
        // Pictures to look at, or made for another console.
        if !old && !name.ends_with(".gba") || ["/ppu/", "manual-only", "/utils/", "-sgb", "-S.gb"].iter().any(|k| name.contains(k)) { continue; }
        // Said first: a crash of native code leaves no message.
        println!("essai {name}");
        let rom = std::fs::read(&p).unwrap();
        let (r, why) = if old { gb(rom, name.contains("blargg")) } else { gba(rom, name.contains("thumb")) };
        println!("{name} {}", match r { Some(true) => "OK".into(), Some(false) => format!("ECHEC {why}"), None => format!("SANS FIN {why}") });
        ran += 1;
        if r == Some(true) { good += 1; } else { bad.push(name); }
    }
    println!("{dir} : {good} sur {ran}");
    assert!(ran >= least, "ROM absentes");
    assert!(!bad.iter().any(|b| must.iter().any(|m| b.contains(m))), "{bad:?}");
}

#[test]
#[ignore = "needs GB_TEST_ROMS"]
fn public_blargg() { all("gb/blargg", 5, &["cpu_instrs", "instr_timing"]); }
#[test]
#[ignore = "needs GB_TEST_ROMS"]
fn public_mooneye() { all("gb/mooneye-test-suite", 50, &[]); }
#[test]
#[ignore = "needs GB_TEST_ROMS"]
fn public_gba() { all("gba", 8, &["arm/arm.gba", "thumb/thumb.gba"]); }
