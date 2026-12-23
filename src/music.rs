//! The music functions kept in the BIOS of the Advance: half of the games copy their addresses (call 2A), then use them as their own.
//! Each one is a call back to here. Layouts are those of the sound library that nearly every game shares.
use crate::gba::Gba;

/// Where the functions seem to be, and their number.
pub const AT: u32 = 0x200;
pub const COUNT: u32 = 36;
/// Calls to this BIOS that no game makes: function `k` is call `FIRST + k`.
pub const FIRST: u32 = 0x40;

// Fields of a track.
const FLAGS: u32 = 0; const LEVEL: u32 = 2; const TURNS: u32 = 3; const KEY: u32 = 5; const KEY_M: u32 = 8; const PITCH_M: u32 = 9; const SHIFT: u32 = 10; const SHIFT_X: u32 = 11; const TUNE: u32 = 12; const PITCH_X: u32 = 13;
const BEND: u32 = 14; const RANGE: u32 = 15; const RIGHT: u32 = 16; const LEFT: u32 = 17; const VOL: u32 = 18; const VOL_X: u32 = 19; const PAN: u32 = 20; const PAN_X: u32 = 21; const MOD_M: u32 = 22; const MOD: u32 = 23; const MOD_T: u32 = 24;
const SPEED: u32 = 25; const SPEED_C: u32 = 26; const DELAY: u32 = 27; const RANK: u32 = 29; const VOICES: u32 = 32; const TONE: u32 = 36; const NEXT: u32 = 64; const STACK: u32 = 68;
/// What changed: volume, pitch.
const VOLUME: u32 = 3; const PITCH: u32 = 12;

impl Gba {
    fn b(&mut self, at: u32) -> u32 { self.read(at, 1) }
    fn sb(&mut self, at: u32) -> i32 { self.read(at, 17) as i32 }
    fn set_b(&mut self, at: u32, v: u32) { self.write(at, v & 255, 1); }
    fn h(&mut self, at: u32) -> u32 { self.read(at, 2) }
    fn w(&mut self, at: u32) -> u32 { self.read(at, 4) }
    /// The next byte of the score.
    fn note(&mut self, t: u32) -> u32 { let p = self.w(t + NEXT); self.write(t + NEXT, p + 1, 4); self.b(p) }
    fn flag(&mut self, t: u32, f: u32) { let v = self.b(t + FLAGS); self.set_b(t + FLAGS, v | f); }
    fn jump(&mut self, t: u32) { let p = self.w(t + NEXT); let to = (0..4).fold(0, |s, k| s | self.b(p + k) << (k * 8)); self.write(t + NEXT, to, 4); }
    /// Takes a voice out of the list of its track.
    fn unchain(&mut self, v: u32) {
        let t = self.w(v + 0x2C);
        if t == 0 { return; }
        let (before, after) = (self.w(v + 0x30), self.w(v + 0x34));
        if before != 0 { self.write(before + 0x34, after, 4); } else { self.write(t + VOICES, after, 4); }
        if after != 0 { self.write(after + 0x30, before, 4); }
        self.write(v + 0x2C, 0, 4);
    }
    /// The voices of a track. A broken list ends anyway.
    fn voices(&mut self, t: u32) -> Vec<u32> { let mut l = vec![]; let mut v = self.w(t + VOICES); while v != 0 && l.len() < 32 { l.push(v); v = self.w(v + 0x34); } l }
    fn end(&mut self, t: u32) {
        for v in self.voices(t) { let s = self.b(v); if s & 0xC7 != 0 { self.set_b(v, s | 0x40); } self.unchain(v); }
        self.set_b(t + FLAGS, 0);
    }
    fn still(&mut self, t: u32) { self.set_b(t + SPEED_C, 0); self.set_b(t + MOD_M, 0); let f = if self.b(t + MOD_T) == 0 { PITCH } else { VOLUME }; self.flag(t, f); }
    fn silence(&mut self, t: u32) {
        if self.b(t + FLAGS) & 0x80 == 0 { return; }
        for v in self.voices(t) {
            if self.b(v) != 0 {
                const OFF: [&[(u32, u32)]; 5] = [&[], &[(0x63, 8), (0x65, 0x80)], &[(0x69, 8), (0x6D, 0x80)], &[(0x70, 0)], &[(0x79, 8), (0x7D, 0x80)]];
                let kind = self.b(v + 1) as usize & 7;
                for &(r, x) in *OFF.get(kind).unwrap_or(&OFF[0]) { self.write(0x0400_0000 + r, x, 1); }
                self.set_b(v, 0);
            }
            self.write(v + 0x2C, 0, 4);
        }
        self.write(t + VOICES, 0, 4);
    }
    fn fade(&mut self, p: u32) {
        let every = self.h(p + 0x24);
        if every == 0 { return; }
        let left = self.h(p + 0x26).wrapping_sub(1) & 0xFFFF;
        self.write(p + 0x26, left, 2);
        if left != 0 { return; }
        self.write(p + 0x26, every, 2);
        let (n, tracks) = (self.b(p + 8).min(16), self.w(p + 0x2C));
        let mut vol = self.h(p + 0x28);
        if vol & 2 != 0 { vol += 16; if vol >= 256 { vol = 256; self.write(p + 0x24, 0, 2); } }
        else {
            vol = vol.wrapping_sub(16) & 0xFFFF;
            if vol as i16 <= 0 {
                let soon = vol & 1 != 0;
                for k in 0..n { let t = tracks + k * 0x50; self.silence(t); if !soon { self.set_b(t + FLAGS, 0); } }
                let s = self.w(p + 4);
                self.write(p + 4, if soon { s | 1 << 31 } else { 1 << 31 }, 4);
                self.write(p + 0x24, 0, 2);
                self.write(p + 0x28, vol, 2);
                return;
            }
        }
        self.write(p + 0x28, vol, 2);
        for k in 0..n { let t = tracks + k * 0x50; if self.b(t + FLAGS) & 0x80 != 0 { self.set_b(t + VOL_X, vol >> 2); self.flag(t, VOLUME); } }
    }
    fn settle(&mut self, t: u32) {
        let f = self.b(t + FLAGS);
        let (kind, wave) = (self.b(t + MOD_T), self.sb(t + MOD_M));
        if f & 1 != 0 {
            let mut v = (self.b(t + VOL) * self.b(t + VOL_X) >> 5) as i32;
            if kind == 1 { v = v * (wave + 128) >> 7; }
            let mut side = 2 * self.sb(t + PAN) + self.sb(t + PAN_X);
            if kind == 2 { side += wave; }
            let side = side.clamp(-128, 127);
            self.set_b(t + RIGHT, ((side + 128) * v >> 8) as u32);
            self.set_b(t + LEFT, ((127 - side) * v >> 8) as u32);
        }
        if f & 4 != 0 {
            let bend = self.sb(t + BEND) * self.b(t + RANGE) as i32;
            let mut x = (self.sb(t + TUNE) + bend) * 4 + (self.sb(t + SHIFT) << 8) + (self.sb(t + SHIFT_X) << 8) + self.b(t + PITCH_X) as i32;
            if kind == 0 { x += 16 * wave; }
            self.set_b(t + KEY_M, (x >> 8) as u32);
            self.set_b(t + PITCH_M, x as u32);
        }
        self.set_b(t + FLAGS, f & !5);
    }
    /// Samples a second of the driver: 1 to 12 in bits 16 to 19.
    fn pace(&mut self, f: u32) {
        let i = self.w(0x0300_7FF0);
        let f = f >> 16 & 15;
        let Some(&n) = [96, 132, 176, 224, 264, 304, 352, 448, 528, 608, 672, 704].get((f as usize).wrapping_sub(1)) else { return };
        let rate = (597275 * n + 5000) / 10000;
        self.set_b(i + 8, f); self.set_b(i + 11, 0x630 / n);
        for (o, v) in [(0x10, n), (0x14, rate), (0x18, (16777216 / rate + 1) >> 1)] { self.write(i + o, v, 4); }
        self.write(0x0400_0102, 0, 2);
        self.write(0x0400_0100, 0x10000 - 280896 / n, 2);
        self.write(0x0400_0102, 0x80, 2);
    }

    /// Function `n`, with its arguments in R0 and R1.
    pub fn music(&mut self, n: u32) {
        let (p, t) = (self.cpu.r[0], self.cpu.r[1]);
        // A value of the score, kept in the track, and what it changes.
        let mut take = |m: &mut Gba, field: u32, less: u32, f: u32| { let v = m.note(t); m.set_b(t + field, v.wrapping_sub(less)); m.flag(t, f); v };
        match n {
            1 => self.jump(t),
            2 => { let l = self.b(t + LEVEL); if l < 3 { let next = self.w(t + NEXT) + 4; self.write(t + STACK + l * 4, next, 4); self.set_b(t + LEVEL, l + 1); self.jump(t); } else { self.end(t); } }
            3 => { let l = self.b(t + LEVEL); if l > 0 { self.set_b(t + LEVEL, l - 1); let to = self.w(t + STACK + (l - 1) * 4); self.write(t + NEXT, to, 4); } }
            4 => {
                let times = self.note(t);
                let done = if times == 0 { 0 } else { self.b(t + TURNS) + 1 };
                if times == 0 { self.jump(t); } else if done < times { self.set_b(t + TURNS, done); self.jump(t); } else { self.set_b(t + TURNS, 0); let to = self.w(t + NEXT) + 4; self.write(t + NEXT, to, 4); }
            }
            9 => { take(self, RANK, 0, 0); }
            10 => { let v = self.note(t) * 2; self.write(p + 0x1C, v, 2); let u = self.h(p + 0x1E); self.write(p + 0x20, v * u >> 8, 2); }
            11 => { take(self, SHIFT, 0, PITCH); }
            12 => { let v = self.note(t); let from = self.w(p + 0x30) + v * 12; for k in 0..3 { let x = self.w(from + k * 4); self.write(t + TONE + k * 4, x, 4); } }
            13 => { take(self, VOL, 0, VOLUME); }
            14 => { take(self, PAN, 64, VOLUME); }
            15 => { take(self, BEND, 64, PITCH); }
            16 => { take(self, RANGE, 0, PITCH); }
            17 => if take(self, SPEED, 0, 0) == 0 { self.still(t); },
            18 => { take(self, DELAY, 0, 0); }
            19 => if take(self, MOD, 0, 0) == 0 { self.still(t); },
            20 => { let old = self.b(t + MOD_T); let v = self.note(t); if v != old { self.set_b(t + MOD_T, v); self.flag(t, 15); } }
            23 => { take(self, TUNE, 64, PITCH); }
            27 => { let r = self.note(t); let v = self.note(t); self.write(0x0400_0060 + r, v, 1); }
            29 => {
                let next = self.w(t + NEXT);
                if self.b(next) < 0x80 { let k = self.note(t); self.set_b(t + KEY, k); }
                let key = self.b(t + KEY);
                for v in self.voices(t) { let s = self.b(v); if s & 0x83 != 0 && s & 0x40 == 0 && self.b(v + 0x11) == key { self.set_b(v, s | 0x40); break; } }
            }
            30 => self.pace(p),
            31 => self.silence(t),
            32 => self.fade(p),
            33 => self.settle(t),
            34 => self.unchain(p),
            35 => for k in 0..16 { self.write(p + k * 4, 0, 4); },
            _ => self.end(t),
        }
        self.cpu.cyc += 40;
    }
}

#[test]
fn a_track_follows_its_score() {
    let mut c = crate::gba::Console::new(vec![0; 0x200]).unwrap();
    let (p, t, s) = (0x0200_0000, 0x0200_0100, 0x0200_0200u32);
    // Volume 100, a pattern at +32 that ends at once, then twice from +7.
    for (k, v) in [100, 0x20, 2, 0, 2, 0x55, 0, 2].into_iter().chain((s + 5).to_le_bytes()).enumerate() { c.write(s + k as u32, v as u32, 1); }
    c.write(t + NEXT, s, 4);
    (c.cpu.r[0], c.cpu.r[1]) = (p, t);
    c.music(13);
    assert_eq!((c.read(t + VOL, 1), c.read(t, 1), c.read(t + NEXT, 4)), (100, VOLUME, s + 1));
    c.music(2);
    assert_eq!((c.read(t + NEXT, 4), c.read(t + LEVEL, 1)), (s + 32, 1));
    c.music(3);
    assert_eq!((c.read(t + NEXT, 4), c.read(t + LEVEL, 1)), (s + 5, 0));
    c.write(t + NEXT, s + 7, 4);
    c.music(4);
    assert_eq!(c.read(t + NEXT, 4), s + 5);
    c.write(t + NEXT, s + 7, 4);
    c.music(4);
    assert_eq!(c.read(t + NEXT, 4), s + 12);
}
