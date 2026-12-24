//! The consoles behind one door, put into bytes and back: saved states, going back in time, and playing a few pictures ahead.
use crate::{cheats::{self, Cheat}, filter::Source, gb, gba, lang::tr};
use std::collections::VecDeque;

/// Change it whenever what a state holds changes.
const FORMAT: u32 = 1;
const PIECE: usize = 64;

pub enum Console { Gb(gb::Console), Gba(gba::Console) }
macro_rules! both { ($s:expr, $c:ident => $e:expr) => { match $s { Console::Gb($c) => $e, Console::Gba($c) => $e } } }

/// Choices of the player that change the picture or the sound: dots for one where a layer turns, colours, shades of the first model, sound.
#[derive(Clone, Copy, PartialEq)]
pub struct Look { pub fine: u8, pub tint: u8, pub shades: [[u32; 4]; 3], pub soft: bool }

fn sum(d: &[u8]) -> u32 { d.iter().fold(0x811C_9DC5, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193)) }

impl Console {
    pub fn new(rom: Vec<u8>) -> Result<Console, String> {
        let logo = rom.get(0x104..0x108) == Some(&[0xCE, 0xED, 0x66, 0x66]);
        // The first instruction of a GBA game jumps over its header.
        let advance = !logo && (rom.get(0xB2) == Some(&0x96) || rom.get(3) == Some(&0xEA));
        if advance { gba::Console::new(rom).map(Console::Gba) } else { gb::Console::new(rom).map(Console::Gb) }
    }
    /// Runs to the next picture; without drawing it when `skip`.
    pub fn frame(&mut self, keys: u16, skip: bool) {
        match self { Console::Gb(c) => { c.keys = keys; c.skip = skip; c.frame(); } Console::Gba(c) => { c.keys = keys; c.screen.skip = skip; c.frame(); } }
    }
    /// The cheat codes turned on, instead of those before.
    pub fn cheat(&mut self, l: &[Cheat]) { let w = cheats::work(l, matches!(self, Console::Gba(_))); both!(self, c => c.cheat(w.ops, &w.patches)) }
    pub fn reset(&mut self) { both!(self, c => c.reset()) }
    pub fn source(&self) -> Source<'_> { both!(self, c => c.source()) }
    pub fn pcm(&self) -> &[[i16; 2]] { both!(self, c => &c.pcm) }
    /// Memory in the order of RetroAchievements.
    pub fn seen(&self, at: u32) -> u8 { both!(self, c => c.seen(at)) }
    pub fn battery(&mut self) -> &mut [u8] { both!(self, c => c.battery()) }
    pub fn look(&mut self, l: &Look) {
        match self {
            Console::Gb(c) => { c.shades = l.shades; c.tint(l.tint); }
            Console::Gba(c) => { c.screen.fine = l.fine; c.screen.tint(l.tint); c.soft = l.soft; }
        }
    }

    /// The console between two pictures.
    pub fn put(&mut self, out: &mut Vec<u8>) {
        out.clear();
        both!(self, c => { out.extend_from_slice(&c.mem); out.extend_from_slice(c.parts()); })
    }
    /// Back to what `put` gave. Code translated from memory that differs is forgotten, the rest stays.
    pub fn take(&mut self, from: &[u8]) {
        let waits = if let Console::Gba(c) = self { c.waitcnt() } else { 0 };
        both!(self, c => {
            let (mem, parts) = from.split_at(c.mem.len());
            for (k, new) in mem.chunks_exact(PIECE).enumerate() {
                let at = k * PIECE..(k + 1) * PIECE;
                if c.mem[at.clone()] == *new { continue; }
                if c.marks[at.clone()] == [0; PIECE] { c.mem[at].copy_from_slice(new); continue; }
                for (at, &v) in at.zip(new) { if c.mem[at] != v { c.mem[at] = v; c.rewritten(at); } }
            }
            c.parts().copy_from_slice(parts);
        });
        match self { Console::Gb(c) => c.restored(), Console::Gba(c) => c.restored(waits) }
    }
    /// The header tells games apart; reading 32 MB each time would be felt.
    fn game(&self) -> u32 {
        both!(self, c => {
            let mut head: Vec<u8> = c.rom[..0x150].into();
            // As it was before the cheat codes.
            for &(at, v) in c.undo.iter().rev() { if at < head.len() { head[at] = v; } }
            sum(&head[..0xC0]) ^ sum(&head[0x100..0x150]).rotate_left(16) ^ c.rom.len() as u32
        })
    }
    /// As kept in a file: format, game, contents, then the bytes without their repetitions.
    pub fn save(&mut self) -> Vec<u8> {
        let mut all = vec![];
        self.put(&mut all);
        let mut out: Vec<u8> = [FORMAT, self.game(), sum(&all)].iter().flat_map(|v| v.to_le_bytes()).collect();
        pack(&all, &mut out);
        out
    }
    /// Goes back to a saved state; nothing changes if it is refused.
    pub fn load(&mut self, state: &[u8]) -> Result<(), &'static str> {
        let word = |k: usize| state.get(k * 4..k * 4 + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or(tr("ETAT ILLISIBLE", "STATE CANNOT BE READ"));
        if word(0)? != FORMAT { return Err(tr("ETAT D'UNE AUTRE VERSION", "STATE FROM ANOTHER VERSION")); }
        if word(1)? != self.game() { return Err(tr("ETAT D'UN AUTRE JEU", "STATE FROM ANOTHER GAME")); }
        let size = both!(self, c => c.mem.len() + c.parts().len());
        let all = unpack(&state[12..], size).ok_or(tr("ETAT ILLISIBLE", "STATE CANNOT BE READ"))?;
        if all.len() != size || word(2)? != sum(&all) { return Err(tr("ETAT ILLISIBLE", "STATE CANNOT BE READ")); }
        self.take(&all);
        Ok(())
    }
}

/// Lengths of what comes as it is, then of a byte repeated.
fn pack(d: &[u8], out: &mut Vec<u8>) {
    let mut at = 0;
    while at < d.len() {
        let from = at;
        while at < d.len() && at - from < 0xFFFF && !(at + 8 <= d.len() && d[at..at + 8] == [d[at]; 8]) { at += 1; }
        let v = d.get(at).copied().unwrap_or(0);
        let run = d[at..].iter().take(0xFFFF).take_while(|&&b| b == v).count();
        let run = if run < 8 { 0 } else { run };
        out.extend(((at - from) as u16).to_le_bytes());
        out.extend(&d[from..at]);
        out.extend((run as u16).to_le_bytes());
        out.push(v);
        at += run;
    }
}
fn unpack(mut d: &[u8], most: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(most);
    while !d.is_empty() {
        let n = u16::from_le_bytes([*d.first()?, *d.get(1)?]) as usize;
        out.extend(d.get(2..2 + n)?);
        let t = d.get(2 + n..5 + n)?;
        out.resize(out.len() + u16::from_le_bytes([t[0], t[1]]) as usize, t[2]);
        if out.len() > most { return None; }
        d = &d[5 + n..];
    }
    Some(out)
}

/// The last minutes of play: the latest state, and what changed from each one to the next.
#[derive(Default)]
pub struct Rewind { now: Vec<u8>, new: Vec<u8>, past: VecDeque<Vec<u8>>, size: usize }
impl Rewind {
    /// Pictures between two states.
    pub const EVERY: u32 = 6;
    /// Bytes kept.
    const ROOM: usize = 96 << 20;

    pub fn push(&mut self, m: &mut Console) {
        m.put(&mut self.new);
        if !self.now.is_empty() {
            let mut d = vec![];
            for (i, (a, b)) in self.now.chunks(32).zip(self.new.chunks(32)).enumerate() {
                if a != b { d.extend((i as u32).to_le_bytes()); d.extend(a.iter().zip(b).map(|(a, b)| a ^ b)); }
            }
            self.size += d.len();
            self.past.push_back(d);
            while self.size > Self::ROOM { self.size -= self.past.pop_front().map_or(0, |d| d.len()); }
        }
        std::mem::swap(&mut self.now, &mut self.new);
    }
    /// One state back; stays on the oldest one.
    pub fn back(&mut self, m: &mut Console) {
        if self.now.is_empty() { return; }
        m.take(&self.now);
        let Some(d) = self.past.pop_back() else { return };
        self.size -= d.len();
        // Only the last piece may be shorter.
        for p in d.chunks(36) {
            let at = u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as usize * 32;
            for (o, x) in self.now[at..].iter_mut().zip(&p[4..]) { *o ^= x; }
        }
    }
}

#[test]
fn states_come_back() {
    // Both games count in memory, forever.
    let mut gb = vec![0; 0x8000];
    gb[0x100..0x106].copy_from_slice(&[0x21, 0x00, 0xC0, 0x34, 0x18, 0xFD]); // LD HL,C000; INC (HL); JR back
    let mut gba = vec![0; 0x200];
    for (at, x) in [(0, 0xEA00_0030u32), (0xC8, 0xE3A0_0402), (0xCC, 0xE590_1000), (0xD0, 0xE281_1001), (0xD4, 0xE580_1000), (0xD8, 0xEAFF_FFFB)] { gba[at..at + 4].copy_from_slice(&x.to_le_bytes()); }
    let mut kept = vec![];
    for (rom, at) in [(gb, 0xC000), (gba, 0x8000)] {
        let mut c = Console::new(rom).unwrap();
        assert_eq!(matches!(c, Console::Gba(_)), at == 0x8000);
        for _ in 0..3 { c.frame(0, false); }
        let state = c.save();
        let run = |c: &mut Console| (0..5).map(|_| { c.frame(0, false); (c.seen(at), c.seen(at + 1)) }).collect::<Vec<_>>();
        let after = run(&mut c);
        assert!(after[0] != after[1], "{after:?}");
        assert_eq!(c.load(&state), Ok(()));
        assert_eq!(run(&mut c), after);
        let mut r = Rewind::default();
        let mut seen = vec![];
        for _ in 0..4 { c.frame(0, false); seen.push((c.seen(at), c.seen(at + 1))); r.push(&mut c); }
        for k in [3, 2, 1, 0, 0] { r.back(&mut c); assert_eq!((c.seen(at), c.seen(at + 1)), seen[k]); }
        let mut bad = state.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(c.load(&bad).is_err() && c.load(&state[..40]).is_err() && c.load(&[]).is_err());
        kept.push((c, state));
    }
    let other = kept[1].1.clone();
    assert_eq!(kept[0].0.load(&other), Err("ETAT D'UN AUTRE JEU"));
}
