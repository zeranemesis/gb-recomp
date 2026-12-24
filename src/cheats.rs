//! Cheat codes. Game Boy: Game Genie (`001-23B-1C2`, or its first six digits), GameShark (`0105A2C0`).
//! GBA: Code Breaker (`82025838 03E7`), GameShark and Action Replay, as printed or once decrypted (`3E9C57F1 04B1A2D6`).
//! Both: an address and a value (`C0A1:03`). Several joined by `+` make one cheat. Codes of a game are looked for in the
//! collection of the libretro project.
use crate::{art::{tags, title}, lang::tr, mods::code as escaped, ra::Json};
use std::{collections::HashSet, fs, path::Path};

/// One line of the file of a game, as it was written: codes that make no sense are kept.
#[derive(Clone, PartialEq, Debug)]
pub struct Cheat { pub code: String, pub name: String, pub on: bool }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Test { Eq, Ne, Less, More, /** With signs. */ Below, Above, /** Some of the bits are set; or none. */ Any, None, Never }
/// Done before each picture. `size`: 1, 2 or 4 bytes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Op {
    /// `n` times, `step` further and `more` larger each time.
    Set { at: u32, size: u32, v: u32, n: u32, step: u32, more: u32 },
    Add { at: u32, size: u32, v: u32 }, Or { at: u32, v: u32 }, And { at: u32, v: u32 },
    /// At `off` from the address found at `at`.
    Far { at: u32, size: u32, v: u32, off: u32 },
    /// Otherwise the next `skip` ones are passed over.
    If { test: Test, at: u32, size: u32, v: u32, skip: usize },
    Skip(usize),
}
/// A change of the game itself. Game Boy: an address of the processor, in every bank where `was` is found.
/// GBA: a place in the cartridge, and `to` takes two bytes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Patch { pub at: u32, pub was: Option<u8>, pub to: u16 }
/// What codes do. Each code is one entry of `ops`, whatever it takes: conditions count in codes.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Work { pub ops: Vec<Vec<Op>>, pub patches: Vec<Patch> }

/// The memory of a console, as its processor sees it.
pub trait Memory { fn peek(&mut self, at: u32, size: u32) -> u32; fn poke(&mut self, at: u32, v: u32, size: u32); }
pub fn run(ops: &[Vec<Op>], m: &mut impl Memory) {
    let mut k = 0;
    while let Some(code) = ops.get(k) {
        k += 1;
        for &op in code {
            match op {
                Op::Set { at, size, v, n, step, more } => for i in 0..n { m.poke(at.wrapping_add(i * step), v.wrapping_add(i.wrapping_mul(more)), size); },
                Op::Add { at, size, v } => { let v = m.peek(at, size).wrapping_add(v); m.poke(at, v, size); }
                Op::Or { at, v } => { let v = m.peek(at, 2) | v; m.poke(at, v, 2); }
                Op::And { at, v } => { let v = m.peek(at, 2) & v; m.poke(at, v, 2); }
                Op::Far { at, size, v, off } => { let to = m.peek(at, 4); if to >> 24 != 0 { m.poke(to.wrapping_add(off), v, size); } }
                Op::If { test, at, size, v, skip } => {
                    let now = m.peek(at, size);
                    let sign = |v: u32| (v << (32 - size * 8)) as i32;
                    let yes = match test { Test::Eq => now == v, Test::Ne => now != v, Test::Less => now < v, Test::More => now > v, Test::Below => sign(now) < sign(v), Test::Above => sign(now) > sign(v), Test::Any => now & v != 0, Test::None => now & v == 0, Test::Never => false };
                    if !yes { k += skip; }
                }
                Op::Skip(n) => k += n,
            }
        }
    }
}

/// None if a part of it makes no sense, or asks for what is not done here.
pub fn decode(code: &str, advance: bool) -> Option<Work> {
    let mut w = if code.contains(':') { plain(code, advance)? } else if advance { gba(code)? } else { gb(code)? };
    // A condition never reaches the next cheat.
    let n = w.ops.len();
    for (k, op) in w.ops.iter_mut().enumerate().flat_map(|(k, l)| l.iter_mut().map(move |o| (k, o))) { if let Op::If { skip, .. } | Op::Skip(skip) = op { *skip = (*skip).min(n - k - 1); } }
    Some(w)
}
/// What those turned on do together.
pub fn work(l: &[Cheat], advance: bool) -> Work {
    let mut all = Work::default();
    for w in l.iter().filter(|c| c.on).filter_map(|c| decode(&c.code, advance)) { all.ops.extend(w.ops); all.patches.extend(w.patches); }
    all
}
fn hex(t: &str) -> Option<u32> { (!t.is_empty() && t.len() <= 8 && t.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u32::from_str_radix(t, 16).ok())? }
fn set(at: u32, size: u32, v: u32) -> Op { Op::Set { at, size, v, n: 1, step: 0, more: 0 } }

fn plain(code: &str, advance: bool) -> Option<Work> {
    let ops = code.split('+').map(|c| {
        let (at, v) = c.trim().split_once(':')?;
        let (at, size) = (hex(at)?, v.len() as u32 / 2);
        let fits = if advance { matches!(v.len(), 2 | 4 | 8) && at >> 28 == 0 && real(at) > 0 } else { v.len() == 2 && (0x8000..0x10000).contains(&at) };
        fits.then_some(vec![set(at, size, hex(v)?)])
    }).collect::<Option<_>>()?;
    Some(Work { ops, patches: vec![] })
}

// ---- Game Boy ----
fn gb(code: &str) -> Option<Work> {
    let mut w = Work::default();
    let parts: Vec<&str> = code.split('+').map(str::trim).collect();
    // Some lists write `AFE+79B+A9F` for `AFE-79B-A9F`.
    let joined = parts.join("-");
    let parts = if matches!(parts.len(), 2 | 3) && parts.iter().all(|p| p.len() == 3) { vec![joined.as_str()] } else { parts };
    for p in parts {
        if p.len() == 8 && !p.contains('-') {
            // What memory, the value, then the address, its low half first. The upper byte goes on to the console.
            let x = hex(p)?;
            let (kind, at) = (x >> 24, (x & 255) << 8 | x >> 8 & 255);
            if !matches!(kind, 0 | 1 | 0x80..=0x97) || at < 0x8000 { return None; }
            w.ops.push(vec![set(kind << 16 | at, 1, x >> 16 & 255)]);
            continue;
        }
        let d: Vec<u32> = p.split('-').map(|g| if g.len() == 3 { hex(g) } else { None }).collect::<Option<_>>()?;
        let (&a, &b) = (d.first()?, d.get(1)?);
        if d.len() > 3 { return None; }
        let at = (a & 15) << 8 | b >> 4 | (b & 15 ^ 15) << 12;
        // The digit between the last two only guards against typing errors.
        let was = d.get(2).map(|c| ((c >> 4 & 0xF0 | c & 15) as u8).rotate_right(2) ^ 0xBA);
        if at >= 0x8000 { return None; }
        w.patches.push(Patch { at, was, to: (a >> 4) as u16 });
    }
    Some(w)
}

// ---- GBA ----
fn gba(code: &str) -> Option<Work> {
    // Numbers of 8 digits followed by 4 are of Code Breaker; by 8, of GameShark or Action Replay.
    let all: Vec<&str> = code.split(['+', ' ', '-']).filter(|t| !t.is_empty()).collect();
    if !code.is_ascii() { return None; }
    let mut pairs = vec![];
    let mut rest = &all[..];
    while let Some((&t, after)) = rest.split_first() {
        rest = after;
        let (a, b) = if matches!(t.len(), 12 | 16) { t.split_at(8) } else { let (&n, after) = rest.split_first()?; rest = after; (t, n) };
        if a.len() != 8 || !matches!(b.len(), 4 | 8) { return None; }
        pairs.push((hex(a)?, hex(b)?, b.len()));
    }
    let len = pairs.first()?.2;
    if pairs.iter().any(|p| p.2 != len) { return None; }
    let pairs: Vec<_> = pairs.iter().map(|p| (p.0, p.1)).collect();
    if len == 4 { return breaker(&pairs); }
    // Printed codes are encrypted, by one device or the other; nothing says which but the sense they make.
    let clear = |seeds| pairs.iter().map(|&(a, b)| decrypt(a, b, seeds)).collect::<Vec<_>>();
    let mut tries: Vec<(i32, Vec<(u32, u32)>, bool)> = [(clear(REPLAY), true), (clear(SHARK), false), (pairs.clone(), false), (pairs.clone(), true)].into_iter()
        .map(|(l, replay)| (l.iter().map(|&(a, b)| if replay { replay_sense(a, b) } else { shark_sense(a, b) }).sum(), l, replay)).collect();
    tries.sort_by_key(|t| std::cmp::Reverse(t.0));
    tries.into_iter().take_while(|t| t.0 > 0).find_map(|(_, l, replay)| if replay { action_replay(&l) } else { game_shark(&l) })
}

/// Tiny Encryption Algorithm, with the keys of each device.
const SHARK: [u32; 4] = [0x09F4_FBBD, 0x9681_884A, 0x3520_27E9, 0xF3DE_E5A7];
const REPLAY: [u32; 4] = [0x7AA9_648F, 0x7FAE_6994, 0xC0EF_AAD5, 0x4271_2C57];
fn decrypt(mut a: u32, mut b: u32, s: [u32; 4]) -> (u32, u32) {
    let mut sum = 0xC6EF_3720u32;
    for _ in 0..32 {
        b = b.wrapping_sub((a << 4).wrapping_add(s[2]) ^ a.wrapping_add(sum) ^ (a >> 5).wrapping_add(s[3]));
        a = a.wrapping_sub((b << 4).wrapping_add(s[0]) ^ b.wrapping_add(sum) ^ (b >> 5).wrapping_add(s[1]));
        sum = sum.wrapping_sub(0x9E37_79B9);
    }
    (a, b)
}
/// How much a number looks like an address.
fn real(at: u32) -> i32 {
    let off = at & 0xFF_FFFF;
    match at >> 24 { 2 if off < 0x40000 => 32, 3 if off < 0x8000 => 32, 2 | 3 => -64, 4 if off < 0x400 => 16, 5 | 7 if off < 0x400 => 1, 6 if off < 0x18000 => 1, 8..=13 => -8, _ => -128 }
}
fn shark_sense(a: u32, b: u32) -> i32 {
    if b == 0x001D_C0DE { return 256; }
    let low = |mask: u32| if b & mask != 0 { -16 } else { 0 };
    32 + match a >> 28 { 0 => low(0xFFFF_FF00) + real(a & 0xFFF_FFFF), 1 => low(0xFFFF_0000) + real(a & 0xFFF_FFFF), 2 => real(a & 0xFFF_FFFF), 3 | 8 => -16, 6 => low(0xCFFF_0000), 13 => low(0xFFCF_0000) + real(a & 0xFFF_FFFF), 14 => real(b & 0xFFF_FFFF) - if a & 0x0F00_0000 != 0 { 16 } else { 0 }, 15 => low(0xFFFF_0000), _ => -96 }
}
fn replay_sense(a: u32, b: u32) -> i32 {
    if b == 0x001D_C0DE { return 256; }
    if a == 0 {
        return match b >> 24 { 0x80..=0x85 if b >> 24 & 1 == 0 => 64 + real(far(b)), 0 if b == 0 => 64, 0x18 | 0x1A | 0x1C | 0x1E | 0x08 | 0x10 | 0x12 | 0x14 | 0x40 | 0x60 => 64, _ => 0 };
    }
    let bits = 8 << (a >> 25 & 3);
    let long = if bits < 32 && b >> bits != 0 { 16 } else { 0 };
    if a & 0x3800_0000 != 0 { return if bits > 32 { 0 } else { 32 - long + real(far(a)) }; }
    match a >> 30 { 3 => 32, _ if a >> 24 & 1 != 0 || bits > 32 => 0, k => 32 + real(far(a)) - if k == 2 { long } else { 0 } }
}

fn breaker(l: &[(u32, u32)]) -> Option<Work> {
    let mut w = Work::default();
    let mut l = l.iter();
    while let Some(&(a, v)) = l.next() {
        let at = a & 0xFFF_FFFF;
        let when = |test| Op::If { test, at, size: 2, v, skip: 1 };
        w.ops.push(vec![match a >> 28 {
            // The game it is for, and where the device takes its turn.
            0 | 1 => continue,
            2 => Op::Or { at, v }, 3 => set(at, 1, v & 255), 6 => Op::And { at, v }, 8 => set(at, 2, v), 14 => Op::Add { at, size: 2, v },
            4 => { let &(n, step) = l.next()?; Op::Set { at, size: 2, v, n: n & 0xFFFF, step, more: n >> 16 } }
            5 => {
                // Its bytes follow, six for each code.
                let bytes: Vec<u8> = l.by_ref().take(v.div_ceil(3) as usize).flat_map(|&(a, b)| a.to_be_bytes().into_iter().chain((b as u16).to_be_bytes())).collect();
                if bytes.len() < v as usize * 2 { return None; }
                w.ops.push(bytes.chunks(2).take(v as usize).enumerate().map(|(k, b)| set(at + k as u32 * 2, 2, b[0] as u32 | (b[1] as u32) << 8)).collect());
                continue;
            }
            7 => when(Test::Eq), 10 => when(Test::Ne), 11 => when(Test::More), 12 => when(Test::Less), 15 => when(Test::Any),
            // Buttons: down, their bit is clear.
            13 if at == 0x20 => Op::If { test: Test::None, at: 0x0400_0130, size: 2, v, skip: 1 },
            // shortcut: codes encrypted by a master code of type 9 are refused, decrypt them if players still find some.
            _ => return None,
        }]);
    }
    Some(w)
}

fn game_shark(l: &[(u32, u32)]) -> Option<Work> {
    let mut w = Work::default();
    let mut l = l.iter();
    while let Some(&(a, v)) = l.next() {
        let at = a & 0xFFF_FFFF;
        if v == 0x001D_C0DE { continue; }
        w.ops.push(vec![match a >> 28 {
            0 => set(at, 1, v & 255), 1 => set(at, 2, v & 0xFFFF), 2 => set(at, 4, v),
            3 => {
                let n = a as usize & 0xFFFF;
                let to: Vec<u32> = l.by_ref().take(n.div_ceil(2)).flat_map(|p| [p.0, p.1]).take(n).filter(|&at| at != 0).collect();
                w.ops.push(to.into_iter().map(|at| set(at, 4, v)).collect());
                continue;
            }
            6 => { w.patches.push(Patch { at: (a & 0xFF_FFFF) << 1, was: None, to: v as u16 }); continue; }
            13 if a != 0xDEAD_FACE => { let (test, v) = match v >> 20 { 0 => (Test::Eq, v), 1 => (Test::Ne, v), 2 => (Test::Less, v + 1), 3 => (Test::More, v.wrapping_sub(1)), _ => return None }; Op::If { test, at, size: 2, v: v & 0xFFFF, skip: 1 } }
            14 => Op::If { test: Test::Eq, at: v & 0xFFF_FFFF, size: 2, v: a & 0xFFFF, skip: a as usize >> 16 & 255 },
            15 => continue,
            // Among them: a button of the device itself, and other keys for what follows.
            _ => return None,
        }]);
    }
    Some(w)
}

/// An address as Action Replay packs it.
fn far(x: u32) -> u32 { x & 0xF_FFFF | x << 4 & 0x0F00_0000 }
fn action_replay(l: &[(u32, u32)]) -> Option<Work> {
    let mut w = Work::default();
    // The condition, then the `else`, of the block being read.
    let (mut block, mut other): (Option<usize>, Option<usize>) = (None, None);
    fn close(ops: &mut [Vec<Op>], block: &mut Option<usize>, other: &mut Option<usize>) {
        let n = ops.len();
        for k in [other.take(), block.take()].into_iter().flatten() { if let Some(Op::If { skip, .. } | Op::Skip(skip)) = ops[k].first_mut() { if *skip == 0 { *skip = n - k - 1; } } }
    }
    let mut l = l.iter();
    while let Some(&(a, v)) = l.next() {
        if v == 0x001D_C0DE || a >> 24 == 0xC4 { continue; }
        if a == 0 {
            match v >> 24 {
                0 => {}
                0x18 | 0x1A | 0x1C | 0x1E => { let &(to, _) = l.next()?; w.patches.push(Patch { at: (v & 0xFF_FFFF) << 1, was: None, to: to as u16 }); }
                0x40 => close(&mut w.ops, &mut block, &mut other),
                0x60 => { let b = block?; other = Some(w.ops.len()); w.ops.push(vec![Op::Skip(0)]); let n = w.ops.len(); if let Op::If { skip, .. } = &mut w.ops[b][0] { *skip = n - b - 1; } }
                k @ (0x80 | 0x82 | 0x84) => { let (size, &(x, how)) = (1 << (k >> 1 & 3), l.next()?); w.ops.push(vec![Op::Set { at: far(v), size, v: cut(x, size), n: how >> 16 & 255, step: (how & 0xFFFF) * size, more: how >> 24 }]); }
                _ => return None,
            }
            continue;
        }
        let size = 1 << (a >> 25 & 3);
        if a & 0x3800_0000 != 0 {
            let test = if size > 4 { Test::Never } else { [Test::Eq, Test::Ne, Test::Below, Test::Above, Test::Less, Test::More, Test::Any][(a >> 27 & 7) as usize - 1] };
            let size = size.min(4);
            let skip = match a >> 30 { 0 => 1, 1 => 2, 2 => { close(&mut w.ops, &mut block, &mut other); block = Some(w.ops.len()); 0 } _ => return None };
            w.ops.push(vec![Op::If { test, at: far(a), size, v: cut(v, size), skip }]);
            continue;
        }
        if a >> 30 == 3 {
            if !matches!(a >> 24, 0xC6 | 0xC7) { return None; }
            w.ops.push(vec![set(0x0400_0000 | a & 0xFF_FFFF, if a >> 24 == 0xC7 { 4 } else { 2 }, v)]);
            continue;
        }
        if size > 4 || a >> 24 & 1 != 0 { return None; }
        let more = if size < 4 { v >> (size * 8) } else { 0 };
        let (at, v) = (far(a), cut(v, size));
        w.ops.push(vec![match a >> 30 { 0 => Op::Set { at, size, v, n: more + 1, step: size, more: 0 }, 1 => Op::Far { at, size, v, off: more * size }, _ => Op::Add { at, size, v } }]);
    }
    close(&mut w.ops, &mut block, &mut other);
    Some(w)
}
fn cut(v: u32, size: u32) -> u32 { v & u32::MAX >> (32 - size * 8) }

// ---- The file of a game ----
/// A code and its name on each line; `- ` before those turned off.
pub fn read(t: &str) -> Vec<Cheat> {
    t.trim_start_matches('\u{FEFF}').lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| {
        let (on, l) = l.strip_prefix("- ").map_or((true, l), |l| (false, l.trim_start()));
        let (code, name) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
        Cheat { code: code.into(), name: name.trim_start().into(), on }
    }).collect()
}
pub fn write(l: &[Cheat]) -> String { l.iter().map(|c| format!("{}{}\n", if c.on { "" } else { "- " }, format!("{} {}", c.code, c.name).trim_end())).collect() }
/// As it is kept: without spaces.
pub fn tidy(code: &str) -> String { code.split_whitespace().collect::<Vec<_>>().join("+").to_uppercase() }

// ---- The collection of libretro ----
const SHELF: [&str; 3] = ["Nintendo - Game Boy", "Nintendo - Game Boy Color", "Nintendo - Game Boy Advance"];
const PLACES: [&str; 14] = ["USA", "Europe", "Japan", "Australia", "France", "Germany", "Spain", "Italy", "Korea", "China", "UK", "Netherlands", "Sweden", "Brazil"];
/// Where a version was sold, and its revision.
fn version(name: &str) -> (HashSet<&str>, String) {
    let t = tags(name);
    let at = if t.contains("World") { ["USA", "Europe", "Japan"].into() } else { t.iter().copied().filter(|t| PLACES.contains(t)).collect() };
    (at, name.split_once("(Rev ").and_then(|r| r.1.split_once(')')).map_or("0", |r| r.0).to_uppercase())
}
/// The files for this very version of the game: codes of another one would write anywhere.
fn matching<'a>(files: &'a [String], game: &str) -> Vec<&'a str> {
    let (at, revision) = version(game);
    let near: Vec<_> = files.iter().filter(|f| title(f) == title(game)).filter_map(|f| {
        let (sold, r) = version(f);
        let common = at.intersection(&sold).count();
        // Unknown places are given a chance, behind the others.
        let other: usize = tags(f).iter().filter(|t| matches!(**t, "Beta" | "Proto" | "Demo" | "Virtual" | "Hack")).count();
        (common > 0 || at.is_empty() || sold.is_empty()).then_some(((other == 0, common, r == revision), f.as_str()))
    }).collect();
    let best = near.iter().map(|n| n.0).max();
    near.into_iter().filter(|n| Some(n.0) == best).map(|n| n.1).collect()
}
/// `cheat0_desc = "..."`, `cheat0_code = "..."`: those that work here.
fn listed(t: &str, advance: bool) -> Vec<Cheat> {
    let field = |k: usize, what: &str| { let l = t.lines().find_map(|l| l.trim_start().strip_prefix(&format!("cheat{k}_{what}"))?.trim_start().strip_prefix('='))?; Some(l.split_once('"')?.1.rsplit_once('"')?.0.to_string()) };
    let n = t.lines().filter(|l| l.contains("_code")).count().min(2000);
    (0..n).filter_map(|k| {
        let code = tidy(&field(k, "code")?);
        decode(&code, advance)?;
        Some(Cheat { code, name: field(k, "desc").unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" "), on: false })
    }).collect()
}
/// The codes of a game, all turned off. Runs away from the window. `get`: a page of a site; `dir`: where the lists are kept.
pub fn find(kind: usize, game: &str, dir: &Path, get: &dyn Fn(&str, &str) -> Option<Vec<u8>>) -> Result<Vec<Cheat>, String> {
    let silent = || tr("GITHUB NE REPOND PAS", "GITHUB DOES NOT ANSWER").to_string();
    let tree = |at: &str| get("api.github.com", &format!("/repos/libretro/libretro-database/git/trees/{at}")).and_then(|d| Json::read(&String::from_utf8_lossy(&d))).filter(|j| !j.at("tree").list().is_empty());
    // Games for both of the first consoles are on either shelf.
    let shelves: &[usize] = match kind { 0 => &[0, 1], 1 => &[1, 0], _ => &[2] };
    let mut root = None;
    for &k in shelves {
        let kept = dir.join(format!("{k}.liste"));
        let old = fs::metadata(&kept).and_then(|m| m.modified()).map_or(true, |t| t.elapsed().is_ok_and(|e| e.as_secs() > 30 * 86400));
        let mut fresh = || {
            if root.is_none() { root = tree("master:cht"); }
            let id = root.as_ref()?.at("tree").list().iter().find(|f| f.at("path").text() == SHELF[k])?.at("sha").text().to_string();
            Some(tree(&id)?.at("tree").list().iter().filter_map(|f| f.at("path").text().strip_suffix(".cht")).collect::<Vec<_>>().join("\n"))
        };
        let new = if old { fresh() } else { None };
        if let Some(t) = &new { let _ = fs::create_dir_all(dir).and_then(|_| fs::write(&kept, t)); }
        let names: Vec<String> = new.or_else(|| fs::read_to_string(&kept).ok()).ok_or_else(silent)?.lines().map(String::from).collect();
        let mut all: Vec<Cheat> = vec![];
        for f in matching(&names, game) {
            let d = get("raw.githubusercontent.com", &format!("/libretro/libretro-database/master/cht/{}/{}.cht", escaped(SHELF[k]), escaped(f))).ok_or_else(silent)?;
            for c in listed(&String::from_utf8_lossy(&d), kind == 2) { if !all.iter().any(|o| o.code == c.code) { all.push(c); } }
        }
        if !all.is_empty() { return Ok(all); }
    }
    Err(tr("AUCUN CODE CONNU POUR CETTE VERSION DU JEU", "NO KNOWN CODE FOR THIS VERSION OF THE GAME").into())
}
