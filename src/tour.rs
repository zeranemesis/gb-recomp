//! Plays every game of a folder by itself, without a window: what crashes, hangs, stays blank or is slow goes into a report.
//! Games are only read, and no saved game is opened or written.
use crate::{console::{Console, Look}, ui::SHADES, zip::{Entry, Library}};
use std::{collections::HashSet, fs, io::{Read as _, Write as _}, path::Path, process::{Command, Stdio}, sync::{atomic::{AtomicUsize, Ordering}, Mutex}, time::{Duration, Instant}};

/// Pictures played from one place before going on from another.
const LEG: u32 = 240;
/// Places kept to go on from.
const PLACES: usize = 80;
/// A game that takes longer is stuck: at twice its own speed it would be done.
fn patience(frames: u32) -> Duration { Duration::from_secs(20 + frames as u64 / 120) }

struct Dice(u32);
impl Dice { fn roll(&mut self, n: u32) -> u32 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 17; self.0 ^= self.0 << 5; (self.0 >> 8) % n } }
/// Buttons of a player in a hurry: mostly a direction, often A, sometimes the others.
fn buttons(d: &mut Dice) -> u16 {
    let way = [16, 16, 32, 64, 128, 0][d.roll(6) as usize];
    way | match d.roll(12) { 0..=3 => 1, 4..=5 => 2, 6 => 8, 7 if d.roll(4) == 0 => 4, 8 => 256, 9 => 512, _ => 0 }
}

fn dots(c: &Console, w: usize, h: usize) -> Vec<u32> { let s = c.source(); (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| s.small(x, y, w, h)).collect() }
/// What a place looks like from afar: a step or a blinking light does not make another one.
fn sight(d: &[u32]) -> Vec<u8> { d.iter().map(|c| (((c >> 16 & 255) * 2 + (c >> 8 & 255) * 5 + (c & 255)) / 8 / 52) as u8).collect() }

struct Seen { places: usize, speed: f64, worst: f64, late: u32, blank: bool, exact: bool }
fn explore(c: &mut Console, frames: u32) -> Seen {
    let mut dice = Dice(0x2545_F491);
    // Each with the number of times it was left from.
    let mut places: Vec<(Vec<u8>, u32)> = vec![];
    let mut known = HashSet::new();
    let (mut time, mut worst, mut late, mut blank, mut exact) = (Duration::ZERO, Duration::ZERO, 0, true, true);
    let mut keys = 0;
    for f in 0..frames {
        if f % LEG == 0 && f >= 1200 {
            // The place least left from; the newest of them.
            if let Some(p) = places.iter_mut().rev().min_by_key(|p| p.1) { p.1 += 1; c.take(&p.0); }
            // The same place and the same buttons must give the same thing twice.
            if f % (LEG * 16) == 0 {
                let mut state = vec![];
                c.put(&mut state);
                let twice = [0; 2].map(|_| { c.take(&state); for _ in 0..20 { c.frame(1, false); } dots(c, 80, 72) });
                exact &= twice[0] == twice[1];
                c.take(&state);
            }
        }
        // The first seconds are for the titles: START, then A.
        if f < 1200 { keys = if f % 128 < 6 { 8 } else if f % 64 == 40 { 1 } else { 0 }; } else if f % 16 == 0 { keys = buttons(&mut dice); }
        let t = Instant::now();
        c.frame(keys, false);
        let t = t.elapsed();
        time += t;
        // The very first one starts everything: no one feels it.
        if f > 0 { worst = worst.max(t); late += (t > Duration::from_micros(16_742)) as u32; }
        if f % 30 == 29 {
            let d = dots(c, 10, 9);
            // Every dot: a line of text is not nothing.
            if blank { let s = c.source(); blank = s.dots.iter().all(|v| *v == s.dots[0]); }
            if known.insert(sight(&d)) {
                let mut s = vec![];
                c.put(&mut s);
                if places.len() == PLACES { let k = (0..PLACES).max_by_key(|&k| places[k].1).unwrap_or(0); places.swap_remove(k); }
                places.push((s, 0));
            }
        }
    }
    Seen { places: known.len(), speed: frames as f64 / time.as_secs_f64(), worst: worst.as_secs_f64() * 1000.0, late, blank, exact }
}
fn verdict(s: &Seen, frames: u32) -> &'static str {
    // Tests of the picture never move, but no game does so under every button.
    if s.blank { "ECRAN VIDE" } else if s.places < 3 { "FIGE" } else if !s.exact { "ETAT INEXACT" } else if s.speed < 120.0 || s.late > frames / 500 { "LENT" } else { "OK" }
}

/// One game, given on the standard input, in a program of its own.
pub fn one(frames: u32, shot: &str) {
    let mut rom = vec![];
    std::io::stdin().read_to_end(&mut rom).expect("jeu");
    let mut c = match Console::new(rom) { Ok(c) => c, Err(e) => return println!("REFUSE\t0\t0\t0\t0\t{}", e.replace('\n', " ")) };
    c.look(&Look { fine: 4, tint: 0, shades: SHADES[0].1, soft: true });
    let s = explore(&mut c, frames);
    let v = verdict(&s, frames);
    if v != "OK" { let p = c.source(); let _ = crate::bitmap(&[(0..p.h).map(|y| (0..p.w).map(|x| p.small(x, y, p.w, p.h)).collect()).collect()], shot); }
    println!("{v}\t{}\t{:.0}\t{:.1}\t{}\t", s.places, s.speed, s.worst, s.late);
}

/// A line of the report, without the name of the game.
fn played(e: &Entry, frames: u32, shot: &Path) -> String {
    let failed = |what: &str, why: &str| format!("{what}\t0\t0\t0\t0\t{}", why.replace(['\t', '\r', '\n'], " "));
    let rom = match e.read() { Ok(r) => r, Err(why) => return failed("ILLISIBLE", &why) };
    let run = || -> std::io::Result<String> {
        let mut p = Command::new(std::env::current_exe()?).arg("--essai-un").arg(frames.to_string()).arg(shot).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        // A program that dies at once closes its end: its exit says it better.
        if let Some(mut i) = p.stdin.take() { let _ = i.write_all(&rom); }
        let from = Instant::now();
        while p.try_wait()?.is_none() {
            if from.elapsed() > patience(frames) { p.kill()?; p.wait()?; return Ok(failed("BLOQUE", "")); }
            std::thread::sleep(Duration::from_millis(20));
        }
        let o = p.wait_with_output()?;
        let said = String::from_utf8_lossy(&o.stdout).trim_end_matches(['\r', '\n']).to_string();
        Ok(if o.status.success() && !said.is_empty() { said } else { failed("PLANTAGE", &format!("{} {}", o.status, String::from_utf8_lossy(&o.stderr))) })
    };
    run().unwrap_or_else(|e| failed("NON ESSAYE", &e.to_string()))
}

/// Every game of `dir`. The report grows in `out`: started again, it goes on where it was.
pub fn all(dir: &Path, out: &Path, frames: u32) -> std::io::Result<()> {
    #[link(name = "kernel32")]
    extern "system" { fn SetErrorMode(m: u32) -> u32; }
    // No window of Windows for each crash.
    unsafe { SetErrorMode(3); }
    fs::create_dir_all(out)?;
    let path = out.join("rapport.tsv");
    let old = fs::read_to_string(&path).unwrap_or_default();
    // A line cut short by a power cut does not count.
    let done: HashSet<&str> = old.split_inclusive('\n').filter(|l| l.ends_with('\n')).filter_map(|l| l.trim_end().split('\t').next()).collect();
    let mut report = fs::OpenOptions::new().create(true).append(true).open(&path)?;
    if old.is_empty() { writeln!(report, "jeu\tverdict\tecrans\timages/s\tpire ms\timages en retard\tdetail")?; } else if !old.ends_with('\n') { writeln!(report)?; }
    let games: Vec<Entry> = Library::scan(dir).games.into_iter().filter(|e| !done.contains(e.id().as_str())).collect();
    let (next, report) = (AtomicUsize::new(0), Mutex::new(report));
    // Half of the machine: times stay true, and it can still be used.
    let hands = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1));
    std::thread::scope(|s| for _ in 0..hands {
        s.spawn(|| while let Some(e) = games.get(next.fetch_add(1, Ordering::Relaxed)) {
            let line = played(e, frames, &out.join(format!("{}.bmp", e.id())));
            if let Ok(mut r) = report.lock() { let _ = writeln!(r, "{}\t{line}", e.id()); }
        });
    });
    let all = fs::read_to_string(&path)?;
    let mut count = std::collections::BTreeMap::new();
    for l in all.lines().skip(1) { if let Some(v) = l.split('\t').nth(1) { *count.entry(v).or_insert(0) += 1; } }
    let text: String = count.iter().map(|(v, n)| format!("{v}: {n}\r\n")).collect();
    println!("{text}");
    fs::write(out.join("resume.txt"), text)
}

#[test]
fn a_game_is_explored() {
    // One that does nothing.
    let mut c = Console::new(vec![0; 0x8000]).unwrap();
    let s = explore(&mut c, 1500);
    assert!(s.blank && s.exact && s.places == 1);
    assert_eq!(verdict(&s, 1500), "ECRAN VIDE");
    let good = Seen { places: 9, speed: 900.0, worst: 3.0, late: 0, blank: false, exact: true };
    assert_eq!(verdict(&good, 1500), "OK");
    assert_eq!([Seen { places: 2, ..good }, Seen { exact: false, places: 9, ..good }, Seen { late: 9, ..good }].map(|s| verdict(&s, 1500)), ["FIGE", "ETAT INEXACT", "LENT"]);
}
