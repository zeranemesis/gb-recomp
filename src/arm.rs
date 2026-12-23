//! ARM7TDMI to x86-64. ARM and Thumb are decoded into the same few operations, then written as native code.
use crate::{asm::*, gba::Gba, jit::{Jit, MARKS}};
use std::mem::offset_of;

/// Bit 0 of a key: Thumb. The rest is the address.
pub const T: u32 = 1;

/// Registers. N is bit 31 of `n`, Z means `z` is zero.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Cpu {
    pub cyc: u64, pub next: u64, pub key: u32,
    pub n: u32, pub z: u32, pub c: u8, pub v: u8,
    /// Waits for an interrupt.
    pub halt: u8,
    /// A register that changes with time was read: the loop doing it is no idle one.
    pub timed: u8,
    pub r: [u32; 16],
    /// I, F and mode bits of the status register; T is in the key.
    pub mode: u32, pub spsr: u32,
    /// R13, R14 and SPSR of the other modes; R8 to R12 of the user and of the fast interrupt.
    banks: [[u32; 3]; 6], high: [[u32; 5]; 2],
    /// Inside a BIOS call that waits for these interrupts.
    pub waiting: u32,
    /// What stays readable of the BIOS: the last instruction it fetched.
    pub bios: u32,
}
const CYC: i32 = offset_of!(Cpu, cyc) as i32; const NEXT: i32 = offset_of!(Cpu, next) as i32; const KEY: i32 = offset_of!(Cpu, key) as i32;
const N: i32 = offset_of!(Cpu, n) as i32; const Z_: i32 = offset_of!(Cpu, z) as i32; const C_: i32 = offset_of!(Cpu, c) as i32; const V_: i32 = offset_of!(Cpu, v) as i32;
const REGS: i32 = offset_of!(Cpu, r) as i32;
pub const KEY_AT: i32 = KEY; pub const CYC_AT: i32 = CYC;

const fn bank(mode: u32) -> usize { match mode & 31 { 0x11 => 1, 0x12 => 2, 0x13 => 3, 0x17 => 4, 0x1B => 5, _ => 0 } }
impl Cpu {
    pub fn cpsr(&self) -> u32 { self.n & 1 << 31 | ((self.z == 0) as u32) << 30 | (self.c as u32) << 29 | (self.v as u32) << 28 | (self.key & T) << 5 | self.mode }
    pub fn set_flags(&mut self, v: u32) { self.n = v; self.z = !v & 1 << 30; self.c = (v >> 29 & 1) as u8; self.v = (v >> 28 & 1) as u8; }
    /// Changes the mode: registers of the old one are put aside.
    pub fn set_mode(&mut self, v: u32) {
        let (old, new) = (bank(self.mode), bank(v));
        if old != new {
            self.banks[old] = [self.r[13], self.r[14], self.spsr];
            [self.r[13], self.r[14], self.spsr] = self.banks[new];
            if (old == 1) != (new == 1) {
                self.high[(old == 1) as usize].copy_from_slice(&self.r[8..13]);
                self.r[8..13].copy_from_slice(&self.high[(new == 1) as usize]);
            }
        }
        // An interrupt may have been waiting for this.
        if self.mode & !v & 0x80 != 0 { self.next = 0; }
        self.mode = v & 0xDF;
    }
    pub fn set_cpsr(&mut self, v: u32) { self.set_flags(v); self.set_mode(v); }
    /// Register `r` as the user sees it.
    fn user(&mut self, r: usize) -> &mut u32 {
        let b = bank(self.mode);
        if b == 1 && (8..13).contains(&r) { &mut self.high[0][r - 8] } else if b != 0 && (13..15).contains(&r) { &mut self.banks[0][r - 13] } else { &mut self.r[r] }
    }
}

extern "win64" fn get_status(m: &mut Gba, saved: u32) -> u32 { if saved != 0 { m.cpu.spsr } else { m.cpu.cpsr() } }
/// `what`: 1 for the control byte, 8 for the flags, 16 for the saved register, 32 to take the value from there.
extern "win64" fn set_status(m: &mut Gba, v: u32, what: u32) {
    let c = &mut m.cpu;
    // Without a saved status, nothing comes back.
    let v = if what & 32 == 0 { v } else if bank(c.mode) != 0 { c.spsr } else { return };
    let mask = (if what & 8 != 0 { 0xFF00_0000 } else { 0 }) | if what & 1 != 0 { 0xFF } else { 0 };
    if what & 16 != 0 { c.spsr = c.spsr & !mask | v & mask; return; }
    if what & 8 != 0 { c.set_flags(v); }
    if what & 1 != 0 && c.mode & 31 != 0x10 { c.set_mode(v | 0x10); }
}
/// Return from an interrupt: the saved status comes back with the address.
extern "win64" fn comeback(m: &mut Gba, to: u32) {
    let s = m.cpu.spsr;
    m.cpu.set_cpsr(s);
    if m.cpu.bios == 0xE25E_F004 { m.cpu.bios = 0xE55E_C002; }
    m.cpu.key = if s & 0x20 != 0 { to | T } else { to & !3 };
}
/// The store returning to `at` must leave the native code: an interrupt, a halt, or its own code was rewritten.
/// Where to go on after the store that returns to `at`: out of the block, unless it only changed the two instructions the
/// processor had already read. The old ones run then: the Famicom Mini games look at that.
extern "win64" fn leave_at(m: &mut Gba, at: usize) -> usize {
    let next = m.jit.resume(at);
    if m.already_read(next) { return at; }
    m.cpu.key = next;
    m.jit.exit
}
/// Nothing but reads since the start of this loop, and nothing they see changes before the next event.
extern "win64" fn idle(m: &mut Gba) { let c = &mut m.cpu; if c.timed == 0 { c.cyc = c.cyc.max(c.next); } c.timed = 0; }

const LOAD: u32 = 1 << 20; const UP: u32 = 1 << 21; const PRE: u32 = 1 << 22; const BACK: u32 = 1 << 23; const USER: u32 = 1 << 24; const THUMB: u32 = 1 << 25;
/// Several registers at once, when they are not in one piece of plain memory. `what`: list, base, then the flags above.
extern "win64" fn several(m: &mut Gba, what: u32, pc: u32) {
    let (mut list, rn) = (what & 0xFFFF, (what >> 16 & 15) as usize);
    let base = m.cpu.r[rn];
    // An empty list moves R15 and counts for sixteen.
    let size = if list == 0 { list = 0x8000; 64 } else { list.count_ones() * 4 };
    let end = if what & UP != 0 { base.wrapping_add(size) } else { base.wrapping_sub(size) };
    let mut at = if what & UP != 0 { base } else { end };
    if (what & PRE != 0) == (what & UP != 0) { at = at.wrapping_add(4); }
    let load = what & LOAD != 0;
    let user = what & USER != 0 && !(load && list & 0x8000 != 0);
    if load && what & BACK != 0 { m.cpu.r[rn] = end; }
    let mut first = true;
    for r in 0..16 {
        if list >> r & 1 == 0 { continue; }
        if load {
            let v = m.read32(at & !3, first);
            if r == 15 {
                if what & USER != 0 { comeback(m, v); } else { m.cpu.key = if what & THUMB != 0 { v | T } else { v & !3 }; }
            } else if user { *m.cpu.user(r) = v; } else { m.cpu.r[r] = v; }
        } else {
            let v = if r == 15 { pc } else if user { *m.cpu.user(r) } else { m.cpu.r[r] };
            m.write32(at & !3, v, first);
            if first && what & BACK != 0 { m.cpu.r[rn] = end; }
        }
        first = false;
        at = at.wrapping_add(4);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Val {
    /// The carry it gives: 0 as before, 1 clear, 2 set.
    Imm(u32, u8),
    /// Register, kind (LSL, LSR, ASR, ROR, RRX), and by how much: 1 to 32, or 0 for LSL.
    Shift(u8, u8, u8),
    /// The same by a register.
    By(u8, u8, u8),
}
use Val::*;
#[derive(Clone, Copy, PartialEq, Debug)]
enum Do {
    Alu { op: u8, s: bool, rd: u8, rn: u8, b: Val },
    /// `rn` 16: nothing to add.
    Mul { s: bool, rd: u8, rn: u8, rs: u8, rm: u8 },
    Long { signed: bool, add: bool, s: bool, lo: u8, hi: u8, rs: u8, rm: u8 },
    Mem { load: bool, size: u8, sign: bool, rd: u8, rn: u8, off: Val, up: bool, pre: bool, back: bool },
    Several(u32),
    Jump { to: u32, link: bool },
    /// Halves of a Thumb call, when they are apart.
    CallHigh(u32), CallLow(u32),
    Bx(u8),
    Swap { byte: bool, rd: u8, rn: u8, rm: u8 },
    GetStatus { rd: u8, saved: bool }, SetStatus { what: u8, b: Val },
    Swi(u8), Bad,
}
use Do::*;
#[derive(Clone, Copy, Debug)]
struct Ins { at: u32, len: u32, cond: u8, what: Do }

const AND_: u8 = 0; const SUB_: u8 = 2; const RSB: u8 = 3; const ADD_: u8 = 4; const ADC_: u8 = 5; const SBC: u8 = 6; const RSC: u8 = 7; const TST: u8 = 8; const TEQ: u8 = 9; const CMP_: u8 = 10; const CMN: u8 = 11; const ORR: u8 = 12; const MOV: u8 = 13; const BIC: u8 = 14; const MVN: u8 = 15;
const AL: u8 = 14;
const fn logic(op: u8) -> bool { matches!(op, 0 | 1 | 8 | 9 | 12..=15) }

fn shift(rm: u8, kind: u8, n: u8) -> Val { match (kind, n) { (0, n) => Shift(rm, 0, n), (3, 0) => Shift(rm, 4, 1), (k, 0) => Shift(rm, k, 32), (k, n) => Shift(rm, k, n) } }

fn arm(x: u32, at: u32) -> Do {
    let r = |k: u32| (x >> k & 15) as u8;
    let bit = |k: u32| x >> k & 1 != 0;
    let imm = || { let (v, n) = (x & 255, (x >> 8 & 15) * 2); let v = v.rotate_right(n); Imm(v, if n == 0 { 0 } else { 1 + (v >> 31) as u8 }) };
    match x >> 25 & 7 {
        0 if x & 0x90 == 0x90 => match x >> 5 & 3 {
            0 if bit(24) => Swap { byte: bit(22), rd: r(12), rn: r(16), rm: r(0) },
            0 if bit(23) => Long { signed: bit(22), add: bit(21), s: bit(20), lo: r(12), hi: r(16), rs: r(8), rm: r(0) },
            0 => Mul { s: bit(20), rd: r(16), rn: if bit(21) { r(12) } else { 16 }, rs: r(8), rm: r(0) },
            k => {
                if !bit(20) && k != 1 { return Bad; }
                let off = if bit(22) { Imm(x >> 4 & 0xF0 | x & 15, 0) } else { Shift(r(0), 0, 0) };
                Mem { load: bit(20), size: if k == 2 { 1 } else { 2 }, sign: k > 1, rd: r(12), rn: r(16), off, up: bit(23), pre: bit(24), back: !bit(24) || bit(21) }
            }
        },
        0 if x & 0x0FFF_FFF0 == 0x012F_FF10 => Bx(r(0)),
        k @ (0 | 1) if x >> 23 & 3 == 2 && !bit(20) => {
            if !bit(21) { return GetStatus { rd: r(12), saved: bit(22) }; }
            SetStatus { what: (x >> 16 & 9) as u8 | (bit(22) as u8) << 4, b: if k == 1 { imm() } else { Shift(r(0), 0, 0) } }
        }
        // A comparison to R15 is an old way to bring the saved status back.
        0 | 1 if x >> 23 & 3 == 2 && r(12) == 15 => SetStatus { what: 32 | 9, b: Imm(0, 0) },
        k @ (0 | 1) => {
            let b = if k == 1 { imm() } else if bit(4) { By(r(0), (x >> 5 & 3) as u8, r(8)) } else { shift(r(0), (x >> 5 & 3) as u8, (x >> 7 & 31) as u8) };
            Alu { op: r(21), s: bit(20), rd: r(12), rn: r(16), b }
        }
        3 if bit(4) => Bad,
        k @ (2 | 3) => {
            let off = if k == 2 { Imm(x & 0xFFF, 0) } else { shift(r(0), (x >> 5 & 3) as u8, (x >> 7 & 31) as u8) };
            Mem { load: bit(20), size: if bit(22) { 1 } else { 4 }, sign: false, rd: r(12), rn: r(16), off, up: bit(23), pre: bit(24), back: !bit(24) || bit(21) }
        }
        4 => Several(x & 0xF_FFFF | x & LOAD | [(23, UP), (24, PRE), (21, BACK), (22, USER)].iter().map(|&(k, f)| if bit(k) { f } else { 0 }).sum::<u32>()),
        5 => Jump { to: at.wrapping_add(8).wrapping_add((x << 8) as i32 as u32 >> 6 | if bit(23) { 0xFC00_0000 } else { 0 }) & 0x0FFF_FFFC, link: bit(24) },
        7 if bit(24) => Swi((x >> 16) as u8),
        _ => Bad,
    }
}

/// `next`: the half word that follows.
fn thumb(x: u32, next: u32, at: u32) -> (Do, u8) {
    let r = |k: u32| (x >> k & 7) as u8;
    let alu = |op, rd, rn, b| Alu { op, s: true, rd, rn, b };
    let mem = |load, size, sign, rd, rn, off| Mem { load, size, sign, rd, rn, off, up: true, pre: true, back: false };
    let to = |off: u32| at.wrapping_add(4).wrapping_add(off) & 0x0FFF_FFFE | T;
    let far = |x: u32| ((x & 0x7FF) << 21) as i32 >> 9;
    let what = match x >> 11 {
        k @ 0..=2 => alu(MOV, r(0), 0, shift(r(3), k as u8, (x >> 6 & 31) as u8)),
        3 => alu(if x & 0x200 != 0 { SUB_ } else { ADD_ }, r(0), r(3), if x & 0x400 != 0 { Imm(x >> 6 & 7, 0) } else { Shift(r(6), 0, 0) }),
        k @ 4..=7 => alu([MOV, CMP_, ADD_, SUB_][k as usize & 3], r(8), r(8), Imm(x & 255, 0)),
        8 if x & 0x400 == 0 => {
            let (rd, rs) = (r(0), r(3));
            let plain = Shift(rs, 0, 0);
            match x >> 6 & 15 {
                0 => alu(0, rd, rd, plain), 1 => alu(1, rd, rd, plain), 2 => alu(MOV, rd, 0, By(rd, 0, rs)), 3 => alu(MOV, rd, 0, By(rd, 1, rs)), 4 => alu(MOV, rd, 0, By(rd, 2, rs)),
                5 => alu(ADC_, rd, rd, plain), 6 => alu(SBC, rd, rd, plain), 7 => alu(MOV, rd, 0, By(rd, 3, rs)), 8 => alu(TST, rd, rd, plain), 9 => alu(RSB, rd, rs, Imm(0, 0)),
                10 => alu(CMP_, rd, rd, plain), 11 => alu(CMN, rd, rd, plain), 12 => alu(ORR, rd, rd, plain), 13 => Mul { s: true, rd, rn: 16, rs: rd, rm: rs }, 14 => alu(BIC, rd, rd, plain), _ => alu(MVN, rd, 0, plain),
            }
        }
        8 => {
            let (rd, rs) = (r(0) | (x >> 4 & 8) as u8, (x >> 3 & 15) as u8);
            match x >> 8 & 3 {
                0 => Alu { op: ADD_, s: false, rd, rn: rd, b: Shift(rs, 0, 0) },
                1 => alu(CMP_, rd, rd, Shift(rs, 0, 0)),
                2 => Alu { op: MOV, s: false, rd, rn: 0, b: Shift(rs, 0, 0) },
                _ => Bx(rs),
            }
        }
        9 => mem(true, 4, false, r(8), 15, Imm((x & 255) * 4, 0)),
        10 | 11 => { let (load, size, sign) = [(false, 4, false), (false, 2, false), (false, 1, false), (true, 1, true), (true, 4, false), (true, 2, false), (true, 1, false), (true, 2, true)][x as usize >> 9 & 7]; mem(load, size, sign, r(0), r(3), Shift(r(6), 0, 0)) }
        k @ 12..=15 => { let size = if k & 2 != 0 { 1 } else { 4 }; mem(k & 1 != 0, size, false, r(0), r(3), Imm((x >> 6 & 31) * size as u32, 0)) }
        k @ (16 | 17) => mem(k & 1 != 0, 2, false, r(0), r(3), Imm((x >> 6 & 31) * 2, 0)),
        k @ (18 | 19) => mem(k & 1 != 0, 4, false, r(8), 13, Imm((x & 255) * 4, 0)),
        20 => Alu { op: MOV, s: false, rd: r(8), rn: 0, b: Imm((at + 4 & !3) + (x & 255) * 4, 0) },
        21 => Alu { op: ADD_, s: false, rd: r(8), rn: 13, b: Imm((x & 255) * 4, 0) },
        22 | 23 => match x >> 8 & 15 {
            0 => Alu { op: if x & 128 != 0 { SUB_ } else { ADD_ }, s: false, rd: 13, rn: 13, b: Imm((x & 127) * 4, 0) },
            4 | 5 => Several(x & 255 | (x & 256) << 6 | 13 << 16 | PRE | BACK | THUMB),
            12 | 13 => Several(x & 255 | (x & 256) << 7 | 13 << 16 | LOAD | UP | BACK | THUMB),
            _ => Bad,
        },
        k @ (24 | 25) => Several(x & 255 | (r(8) as u32) << 16 | UP | BACK | THUMB | if k & 1 != 0 { LOAD } else { 0 }),
        26 | 27 => match (x >> 8 & 15) as u8 { 14 => Bad, 15 => Swi(x as u8), c => return (Jump { to: to(((x << 24) as i32 >> 23) as u32), link: false }, c) },
        28 => Jump { to: to(((x << 21) as i32 >> 20) as u32), link: false },
        30 if next >> 11 == 31 => Jump { to: to((far(x) as u32).wrapping_add((next & 0x7FF) << 1)), link: true },
        30 => CallHigh(at.wrapping_add(4).wrapping_add(far(x) as u32)),
        31 => CallLow((x & 0x7FF) << 1),
        _ => Bad,
    };
    (what, AL)
}

// Flags an instruction needs, and those it always replaces.
const FN: u8 = 1; const FZ: u8 = 2; const FC: u8 = 4; const FV: u8 = 8;
fn needs(i: &Ins) -> u8 {
    let c = match i.cond { 0 | 1 => FZ, 2 | 3 => FC, 4 | 5 => FN, 6 | 7 => FV, 8 | 9 => FC | FZ, 10 | 11 => FN | FV, 12 | 13 => FN | FZ | FV, _ => 0 };
    c | match i.what {
        Alu { s: true, rd: 15, .. } | GetStatus { .. } | SetStatus { .. } | Swi(_) | Bad | Jump { .. } | Bx(_) | CallLow(_) => 15,
        Alu { op, b, .. } => if matches!(op, ADC_ | SBC | RSC) || matches!(b, Shift(_, 4, _)) { FC } else { 0 },
        _ => 0,
    }
}
fn gives(i: &Ins) -> u8 {
    match i.what {
        Alu { s: true, op, b, .. } => if !logic(op) { 15 } else { FN | FZ | match b { Imm(_, 0) | Shift(_, 0, 0) | By(..) => 0, _ => FC } },
        Mul { s: true, .. } | Long { s: true, .. } => FN | FZ,
        _ => 0,
    }
}
/// Registers read, registers written.
fn uses(i: &Ins) -> (u32, u32) {
    let v = |b: Val| match b { Imm(..) => 0, Shift(r, ..) => 1 << r, By(r, _, s) => 1 << r | 1 << s };
    match i.what {
        Alu { op, rd, rn, b, .. } => (v(b) | if matches!(op, MOV | MVN) { 0 } else { 1 << rn }, if op & 12 == 8 { 0 } else { 1 << rd }),
        Mem { load: true, rd, rn, off, back: false, .. } => (1 << rn | v(off), 1 << rd),
        Jump { link: false, .. } => (0, 0),
        _ => (!0, !0),
    }
}

/// Shared routines: they read or write at ESI, with the time it takes.
#[derive(Clone, Copy)]
pub struct Bus { rd: [usize; 5], wr: [usize; 3] }
/// One entry for each 32K: a host address less that of the page, or 0 when Rust must answer; then clocks for a first
/// access of 16 or 32 bits, and for a following one of 32 bits.
#[repr(C)]
pub struct Map { pub rd: [usize; PAGES], pub wr: [usize; PAGES], pub wr8: [usize; PAGES], pub n16: [u8; PAGES], pub n32: [u8; PAGES], pub s32: [u8; PAGES] }
pub const PAGES: usize = 0x20000;
const WR: i32 = PAGES as i32 * 8; const WR8: i32 = PAGES as i32 * 16; const N16: i32 = PAGES as i32 * 24; const N32: i32 = PAGES as i32 * 25; const S32: i32 = PAGES as i32 * 26;

extern "win64" fn read_slow(m: &mut Gba, at: u32, size: u32) -> u32 { m.read(at, size) }
extern "win64" fn write_slow(m: &mut Gba, at: u32, v: u32, size: u32) { m.write(at, v, size); }
extern "win64" fn changed(m: &mut Gba, host: usize, size: u32) {
    let (at, before) = (host - m.mem.as_ptr() as usize, m.cpu.next);
    for k in 0..size as usize { m.rewritten(at + k); }
    m.wrote = if before != 0 && m.cpu.next == 0 { at } else { usize::MAX };
}

impl Bus {
    pub fn new(j: &mut Jit) -> Bus {
        let far = |a: &mut Asm, f: usize| { a.st(8, At(RBX, CYC), R12); a.mov(8, RCX, RBP); a.alui(SUB, 8, R(RSP), 40); a.call_far(f); a.alui(ADD, 8, R(RSP), 40); a.ld(8, R12, At(RBX, CYC)); };
        // Result in EAX, turned when the address is not aligned, as the console does.
        let mut read = |size: u8, sign: bool| j.shared(|a| {
            a.mov(4, RCX, RSI); a.sh(SHR, 4, R(RCX), 15);
            a.ld(8, RAX, Ix(R13, RCX, 3, 0)); a.ld(1, RDX, Ix(R13, RCX, 0, if size == 4 { N32 } else { N16 }));
            a.alu(ADD, 8, R12, R(RDX));
            a.test(8, RAX, RAX);
            let slow = a.jcc(Z);
            let odd = if size > 1 { a.testi(1, R(RSI), size as u32 - 1); Some(a.jcc(NZ)) } else { None };
            if sign { a.lds(size, RAX, Ix(RAX, RSI, 0, 0)); } else { a.ld(size, RAX, Ix(RAX, RSI, 0, 0)); }
            a.ret();
            if let Some(odd) = odd {
                a.land(odd);
                if sign { a.lds(1, RAX, Ix(RAX, RSI, 0, 0)); a.ret(); } else {
                    a.mov(4, RCX, RSI); a.alui(AND, 4, R(RCX), size as u32 - 1); a.alu(SUB, 8, RSI, R(RCX));
                    a.ld(size, RAX, Ix(RAX, RSI, 0, 0)); a.sh(SHL, 4, R(RCX), 3); a.shc(ROR, 4, R(RAX)); a.ret();
                }
            }
            a.land(slow);
            a.mov(4, RDX, RSI); a.movi(R8, size as u32 | (sign as u32) << 4); far(a, read_slow as usize); a.ret();
        });
        let rd = [read(1, false), read(2, false), read(4, false), read(1, true), read(2, true)];
        let mut write = |size: u8| j.shared(|a| {
            a.mov(4, RCX, RSI); a.sh(SHR, 4, R(RCX), 15);
            a.ld(8, RAX, Ix(R13, RCX, 3, if size == 1 { WR8 } else { WR })); a.ld(1, RDX, Ix(R13, RCX, 0, if size == 4 { N32 } else { N16 }));
            a.alu(ADD, 8, R12, R(RDX));
            a.test(8, RAX, RAX);
            let slow = a.jcc(Z);
            if size > 1 { a.alui(AND, 4, R(RSI), !(size as u32 - 1)); }
            a.st(size, Ix(RAX, RSI, 0, 0), RDI); a.alui(CMP, size, Ix(RAX, RSI, 0, MARKS as i32), 0);
            let code = a.jcc(NZ);
            a.ret();
            a.land(code);
            a.lea(8, RDX, Ix(RAX, RSI, 0, 0)); a.movi(R8, size as u32); far(a, changed as usize);
            let end = a.jmp();
            a.land(slow);
            a.mov(4, RDX, RSI); a.mov(4, R8, RDI); a.movi(R9, size as u32); far(a, write_slow as usize);
            a.land(end);
            a.alui(CMP, 8, At(RBX, NEXT), 0);
            let stop = a.jcc(Z);
            a.ret();
            // The block is left right here: its return address tells where it was.
            a.land(stop);
            a.pop(RDX); a.mov(8, RCX, RBP); a.call_far(leave_at as usize); a.jmp_m(R(RAX));
        });
        let wr = [write(1), write(2), write(4)];
        Bus { rd, wr }
    }
}

/// Clocks to fetch an instruction: following the previous one, or not; and whether the cartridge is read ahead.
#[derive(Clone, Copy)]
pub struct Fetch { pub s: u32, pub n: u32, pub ahead: bool }

/// Host flags still hold the result of the last operation.
#[derive(Clone, Copy, PartialEq)]
enum Fresh { No, Sub, Add, Logic }

struct Tr<'a> {
    a: &'a mut Asm, j: &'a mut Jit, b: Bus, out: &'a mut Vec<u32>,
    t: bool, i: Ins,
    /// Clocks not yet added to R12; clocks the cartridge had to read ahead.
    late: u32, credit: u32, f: Fetch,
    fresh: Fresh, live: u8,
}
const fn reg(r: u8) -> Rm { At(RBX, REGS + r as i32 * 4) }
/// Longest block, in instructions.
const LONG: usize = 40;

/// Writes the block at `key`. `code` reads the original, `fixed` tells whether it can never change. Returns the length read.
#[allow(clippy::too_many_arguments)]
pub fn translate(b: Bus, j: &mut Jit, a: &mut Asm, key: u32, code: &dyn Fn(u32) -> Option<u32>, fixed: bool, f: Fetch, out: &mut Vec<u32>) -> u32 {
    let t = key & T != 0;
    let start = key & if t { !1 } else { !3 };
    let size = if t { 2 } else { 4 };
    let half = |at: u32| code(at & !3).map(|w| w >> (at & 2) * 8 & 0xFFFF);
    let mut list: Vec<Ins> = Vec::with_capacity(LONG);
    let mut at = start;
    while list.len() < LONG {
        let i = if t {
            let Some(x) = half(at) else { break };
            let (what, cond) = thumb(x, half(at + 2).unwrap_or(0), at);
            Ins { at, len: if matches!(what, Jump { link: true, .. }) { 4 } else { 2 }, cond, what }
        } else {
            let Some(x) = code(at) else { break };
            // The condition "never".
            if x >> 28 == 15 { Ins { at, len: 4, cond: AL, what: Alu { op: MOV, s: false, rd: 0, rn: 0, b: Shift(0, 0, 0) } } } else { Ins { at, len: 4, cond: (x >> 28) as u8, what: arm(x, at) } }
        };
        at += i.len;
        list.push(i);
        let over = match i.what {
            Jump { .. } | Bx(_) | CallLow(_) | Bad | Alu { rd: 15, op: 0..=7 | 12..=15, .. } | Mem { load: true, rd: 15, .. } => true,
            Several(w) => w & LOAD != 0 && (w & 0x8000 != 0 || w & 0xFFFF == 0),
            Swi(_) => true,
            _ => false,
        };
        if over && i.cond == AL || matches!(i.what, Swi(_) | Bad | SetStatus { .. }) { break; }
    }
    let mut live = vec![15u8; list.len() + 1];
    for k in (0..list.len()).rev() {
        let i = &list[k];
        let leaves = matches!(i.what, Jump { .. } | Bx(_) | Several(_) | Alu { rd: 15, .. } | Mem { rd: 15, .. });
        live[k] = if leaves { 15 } else { live[k + 1] & if i.cond == AL { !gives(i) } else { 15 } | needs(i) };
    }
    let mut x = Tr { a, j, b, out, t, i: Ins { at: start, len: size, cond: AL, what: Bad }, late: 0, credit: 0, f, fresh: Fresh::No, live: 15 };
    x.a.alu(CMP, 8, R12, At(RBX, NEXT));
    let exit = x.j.exit;
    x.a.jcc_to(NC, exit);
    let mut k = 0;
    let mut open = true;
    while k < list.len() {
        let i = list[k];
        x.i = i;
        x.live = live[k + 1];
        if let Jump { to, link: false } = i.what {
            x.fetch(1);
            // A loop back to the start that only looks at memory.
            let wait = to == key && waits(&list[..=k]);
            let skip = if i.cond == AL { vec![] } else { x.unless(i.cond) };
            let kept = (x.late, x.fresh);
            x.late += x.f.n + x.f.s;
            x.settle();
            if wait { x.a.mov(8, RCX, RBP); x.a.st(8, At(RBX, CYC), R12); x.a.call_far(idle as usize); x.a.ld(8, R12, At(RBX, CYC)); }
            x.link(to);
            (x.late, x.fresh) = kept;
            for s in skip { x.a.land(s); }
            if i.cond == AL { open = false; }
            k += 1;
            continue;
        }
        if i.cond != AL {
            // Neighbours under the same condition share one test.
            let mut n = 1;
            while k + n < list.len() && list[k + n].cond == i.cond && gives(&list[k + n - 1]) == 0 && !matches!(list[k + n - 1].what, SetStatus { .. } | Several(_)) && !matches!(list[k + n].what, Jump { link: false, .. }) { n += 1; }
            x.fetch(n as u32);
            x.settle();
            let skip = x.unless(i.cond);
            for (d, &i) in list[k..k + n].iter().enumerate() { x.fresh = Fresh::No; x.i = i; x.live = live[k + d + 1]; x.one(fixed, code); }
            x.settle();
            for s in skip { x.a.land(s); }
            x.fresh = Fresh::No;
            k += n;
            continue;
        }
        x.fetch(1);
        x.fresh = Fresh::No;
        open = x.one(fixed, code);
        k += 1;
    }
    // Nothing readable there: the game has crashed, time goes on.
    if list.is_empty() { x.late = 1000; }
    if open { x.settle(); x.link(at | t as u32); }
    if list.is_empty() { size } else { at - start }
}

/// Only loads and comparisons, and every turn starts from the same registers.
fn waits(list: &[Ins]) -> bool {
    let (mut inputs, mut written, mut flags_in, mut flags) = (0, 0, 0, 0);
    for i in list {
        let (r, w) = uses(i);
        if r == !0 || w >> 15 != 0 { return false; }
        inputs |= r & !written;
        flags_in |= if matches!(i.what, Jump { .. }) { needs(&Ins { what: Mul { s: false, rd: 0, rn: 0, rs: 0, rm: 0 }, ..*i }) } else { needs(i) } & !flags;
        if i.cond == AL { written |= w; flags |= gives(i); } else if w != 0 || gives(i) != 0 { return false; }
    }
    inputs & written & !(1 << 15) == 0 && flags_in & flags == 0
}

impl Tr<'_> {
    fn fetch(&mut self, n: u32) {
        for _ in 0..n {
            let saved = self.credit.min(self.f.s - 1);
            self.credit -= saved;
            self.late += self.f.s - saved;
        }
    }
    /// The processor leaves the bus of its code for about `n` clocks.
    fn away(&mut self, n: u32) { if self.f.ahead { self.credit = (self.credit + n).min(8 * self.f.s); } else { self.late += self.f.n - self.f.s; } }
    /// Keeps the host flags.
    fn settle(&mut self) { if self.late > 0 { self.a.lea(8, R12, At(R12, self.late as i32)); self.late = 0; } }
    fn link(&mut self, key: u32) { self.out.push(key); self.j.link(self.a, KEY, key); }
    fn next(&self) -> u32 { (self.i.at + self.i.len) | self.t as u32 }
    /// R15 as this instruction reads it.
    fn pc(&self) -> u32 { self.i.at + if self.t { 4 } else { 8 } }

    /// Jumps taken when the condition is false.
    fn unless(&mut self, c: u8) -> Vec<usize> {
        const DIRECT: [u8; 14] = [4, 5, 3, 2, 8, 9, 0, 1, 7, 6, 13, 12, 15, 14];
        let cc = match (self.fresh, c) { (Fresh::Sub, _) | (Fresh::Add, 0 | 1 | 4..=7 | 10..=13) | (Fresh::Logic, 0 | 1 | 4 | 5) => Some(DIRECT[c as usize]), (Fresh::Add, 2 | 3) => Some(DIRECT[c as usize] ^ 1), _ => None };
        let a = &mut *self.a;
        if let Some(cc) = cc { return vec![a.jcc(cc ^ 1)]; }
        let zero = |a: &mut Asm| a.alui(CMP, 4, At(RBX, Z_), 0);
        let sides = |a: &mut Asm| { a.ld(4, RAX, At(RBX, N)); a.sh(SHR, 4, R(RAX), 31); a.alu(CMP, 1, RAX, At(RBX, V_)); };
        match c {
            0 => { zero(a); vec![a.jcc(NZ)] } 1 => { zero(a); vec![a.jcc(Z)] }
            2 => { a.alui(CMP, 1, At(RBX, C_), 0); vec![a.jcc(Z)] } 3 => { a.alui(CMP, 1, At(RBX, C_), 0); vec![a.jcc(NZ)] }
            4 => { a.alui(CMP, 4, At(RBX, N), 0); vec![a.jcc(9)] } 5 => { a.alui(CMP, 4, At(RBX, N), 0); vec![a.jcc(8)] }
            6 => { a.alui(CMP, 1, At(RBX, V_), 0); vec![a.jcc(Z)] } 7 => { a.alui(CMP, 1, At(RBX, V_), 0); vec![a.jcc(NZ)] }
            8 => { a.alui(CMP, 1, At(RBX, C_), 0); let one = a.jcc(Z); zero(a); vec![one, a.jcc(Z)] }
            9 => { a.alui(CMP, 1, At(RBX, C_), 0); let yes = a.jcc(Z); zero(a); let no = a.jcc(NZ); a.land(yes); vec![no] }
            10 => { sides(a); vec![a.jcc(NZ)] } 11 => { sides(a); vec![a.jcc(Z)] }
            12 => { zero(a); let one = a.jcc(Z); sides(a); vec![one, a.jcc(NZ)] }
            _ => { zero(a); let yes = a.jcc(Z); sides(a); let no = a.jcc(Z); a.land(yes); vec![no] }
        }
    }

    fn get(&mut self, to: u8, r: u8) { if r == 15 { let v = self.pc(); self.a.movi(to, v); } else { self.a.ld(4, to, reg(r)); } }
    fn put(&mut self, r: u8, from: u8) { self.a.st(4, reg(r), from); }
    /// Calls Rust with the console first; the others are ready in RDX, R8, R9.
    fn far(&mut self, f: usize) { self.settle(); self.a.st(8, At(RBX, CYC), R12); self.a.mov(8, RCX, RBP); self.a.call_far(f); self.a.ld(8, R12, At(RBX, CYC)); }
    /// To the key in EAX.
    fn go(&mut self) { self.late += self.f.n + self.f.s; self.settle(); let i = self.j.indirect; self.a.jmp_to(i); }

    /// The value into `to` (EAX or EDX), its carry kept if `carry`. ECX is lost.
    fn value(&mut self, to: u8, b: Val, carry: bool) {
        match b {
            Imm(v, c) => { if carry && c > 0 { self.a.sti(1, At(RBX, C_), c as u32 - 1); } self.a.movi(to, v); }
            Shift(r, 4, _) => { self.get(to, r); self.a.ld(1, RCX, At(RBX, C_)); self.a.un(3, 1, R(RCX)); self.a.sh(RCR, 4, R(to), 1); if carry { self.a.set(C, At(RBX, C_)); } }
            Shift(r, k, n) => {
                self.get(to, r);
                match (k, n) {
                    (_, 0) => {}
                    (0..=2, 32) => { let left = k == 0; if carry { self.a.mov(4, RCX, to); self.a.sh(SHR, 4, R(RCX), if left { 0 } else { 31 }); self.a.alui(AND, 4, R(RCX), 1); self.a.st(1, At(RBX, C_), RCX); } if k == 2 { self.a.sh(SAR, 4, R(to), 31); } else { self.a.movi(to, 0); } }
                    _ => { self.a.sh([SHL, SHR, SAR, ROR][k as usize], 4, R(to), n); if carry { self.a.set(C, At(RBX, C_)); } }
                }
            }
            By(r, k, s) => {
                // R15 is one instruction further when a register gives the amount.
                if r == 15 { let v = self.pc() + 4; self.a.movi(to, v); } else { self.a.ld(4, to, reg(r)); }
                if s == 15 { let v = self.pc() + 4 & 255; self.a.movi(RCX, v); } else { self.a.ld(1, RCX, reg(s)); }
                let none = if carry { self.a.test(4, RCX, RCX); Some(self.a.jcc(Z)) } else { None };
                if k == 3 {
                    self.a.shc(ROR, 4, R(to));
                    if carry { self.a.mov(4, RCX, to); self.a.sh(SHR, 4, R(RCX), 31); self.a.st(1, At(RBX, C_), RCX); }
                } else {
                    // On 64 bits, amounts up to 63 give the right value and carry; beyond, the same as 63.
                    self.a.movi(R8, 63); self.a.alu(CMP, 4, RCX, R(R8)); self.a.cmov(7, 4, RCX, R(R8));
                    if k == 0 {
                        self.a.shc(SHL, 8, R(to));
                        if carry { self.a.mov(8, RCX, to); self.a.sh(SHR, 8, R(RCX), 32); self.a.alui(AND, 4, R(RCX), 1); self.a.st(1, At(RBX, C_), RCX); }
                        self.a.mov(4, to, to);
                    } else {
                        self.a.sh(SHL, 8, R(to), 32);
                        self.a.shc(if k == 1 { SHR } else { SAR }, 8, R(to));
                        if carry { self.a.mov(4, RCX, to); self.a.sh(SHR, 4, R(RCX), 31); self.a.st(1, At(RBX, C_), RCX); }
                        self.a.sh(SHR, 8, R(to), 32);
                    }
                }
                if let Some(n) = none { self.a.land(n); }
                self.late += 1;
            }
        }
    }

    fn alu(&mut self, op: u8, s: bool, rd: u8, rn: u8, b: Val) {
        let test = op & 12 == 8;
        let back = s && rd == 15 && !test;
        let flags = if s && !back { self.live } else { 0 };
        let later = matches!(b, By(..)) && rn == 15;
        if matches!(op, MOV | MVN) {
            if let (Imm(v, c), true) = (b, rd != 15) {
                let v = if op == MVN { !v } else { v };
                self.a.sti(4, reg(rd), v);
                if flags & FN != 0 { self.a.sti(4, At(RBX, N), v); }
                if flags & FZ != 0 { self.a.sti(4, At(RBX, Z_), v); }
                if flags & FC != 0 && c > 0 { self.a.sti(1, At(RBX, C_), c as u32 - 1); }
                return;
            }
            self.value(RAX, b, flags & FC != 0);
            if op == MVN { self.a.un(2, 4, R(RAX)); }
        } else {
            // Second operand: a register as it is, a number, or worked out in EDX.
            let mut from = match b {
                Shift(r, 0, 0) if r != 15 => reg(r),
                Imm(..) => R(RDX),
                _ => { self.value(RDX, b, logic(op) && flags & FC != 0); R(RDX) }
            };
            let mut number = if let Imm(v, c) = b { if logic(op) && flags & FC != 0 && c > 0 { self.a.sti(1, At(RBX, C_), c as u32 - 1); } Some(v) } else { None };
            if matches!(op, RSB | RSC) {
                if let Some(v) = number.take() { self.a.movi(RAX, v); } else { self.a.ld(4, RAX, from); }
                if rn == 15 { let v = self.pc() + 4 * later as u32; self.a.movi(RDX, v); from = R(RDX); } else { from = reg(rn); }
            } else if rn == 15 { let v = self.pc() + 4 * later as u32; self.a.movi(RAX, v); } else { self.a.ld(4, RAX, reg(rn)); }
            if op == BIC { if let Some(v) = &mut number { *v = !*v; } else { if !matches!(from, R(_)) { self.a.ld(4, RDX, from); from = R(RDX); } self.a.un(2, 4, R(RDX)); } }
            let host = match op { AND_ | TST | BIC => AND, 1 | TEQ => XOR, SUB_ | RSB | CMP_ => SUB, ADD_ | CMN => ADD, ADC_ => ADC, SBC | RSC => SBB, _ => OR };
            // The carry of a subtraction is the other way round.
            if op == ADC_ { self.a.ld(1, RCX, At(RBX, C_)); self.a.un(3, 1, R(RCX)); } else if matches!(op, SBC | RSC) { self.a.alui(CMP, 1, At(RBX, C_), 1); }
            match number { Some(v) => self.a.alui(host, 4, R(RAX), v), None => self.a.alu(host, 4, RAX, from) }
            // Only what the game asked for: its flags are older otherwise.
            self.fresh = if !s { Fresh::No } else if logic(op) { Fresh::Logic } else if matches!(host, SUB | SBB) { Fresh::Sub } else { Fresh::Add };
        }
        if back { self.a.mov(4, RDX, RAX); self.late += self.f.n + self.f.s; self.far(comeback as usize); let e = self.j.exit; self.a.jmp_to(e); return; }
        if !test && rd != 15 { self.put(rd, RAX); }
        if flags & FN != 0 { self.a.st(4, At(RBX, N), RAX); }
        if flags & FZ != 0 { self.a.st(4, At(RBX, Z_), RAX); }
        if !logic(op) {
            let sub = !matches!(op, ADD_ | ADC_ | CMN);
            if flags & FC != 0 { self.a.set(if sub { NC } else { C }, At(RBX, C_)); }
            if flags & FV != 0 { self.a.set(O, At(RBX, V_)); }
        }
        if !test && rd == 15 { if self.t { self.a.alui(OR, 4, R(RAX), 1); } self.go(); }
    }

    /// False when nothing follows.
    fn one(&mut self, fixed: bool, code: &dyn Fn(u32) -> Option<u32>) -> bool {
        match self.i.what {
            Alu { op, s, rd, rn, b } => { self.alu(op, s, rd, rn, b); return rd != 15 || op & 12 == 8; }
            Mul { s, rd, rn, rs, rm } => {
                self.get(RAX, rm);
                if rs == 15 { self.get(RDX, 15); self.a.imul(4, RAX, R(RDX)); } else { self.a.imul(4, RAX, reg(rs)); }
                if rn < 15 { self.a.alu(ADD, 4, RAX, reg(rn)); }
                if rd != 15 { self.put(rd, RAX); }
                if s { self.a.st(4, At(RBX, N), RAX); self.a.st(4, At(RBX, Z_), RAX); }
                // shortcut: two clocks whatever the number, measure it if a game depends on it.
                self.late += 2 + (rn < 16) as u32; self.away(2);
            }
            Long { signed, add, s, lo, hi, rs, rm } => {
                self.get(RAX, rm); self.get(RDX, rs);
                if signed { self.a.movsxd(RAX, RAX); self.a.movsxd(RDX, RDX); }
                self.a.imul(8, RAX, R(RDX));
                if add { self.a.ld(4, RCX, reg(hi)); self.a.sh(SHL, 8, R(RCX), 32); self.a.ld(4, RDX, reg(lo)); self.a.alu(OR, 8, RCX, R(RDX)); self.a.alu(ADD, 8, RAX, R(RCX)); }
                self.a.mov(8, RDX, RAX); self.a.sh(SHR, 8, R(RDX), 32);
                self.put(lo, RAX); self.put(hi, RDX);
                if s { self.a.st(4, At(RBX, N), RDX); self.a.alu(OR, 4, RDX, R(RAX)); self.a.st(4, At(RBX, Z_), RDX); }
                self.late += 3 + add as u32; self.away(3);
            }
            Mem { load, size, sign, rd, rn, off, up, pre, back } => {
                let base = if self.t { self.pc() & !3 } else { self.pc() };
                if let (15, Imm(v, _), true) = (rn, off, load && pre && !back) {
                    let at = if up { base + v } else { base.wrapping_sub(v) };
                    // A constant beside the code: it becomes part of it.
                    if let (true, 4, 0, Some(v)) = (fixed && rd != 15, size, at & 3, code(at)) {
                        self.a.sti(4, reg(rd), v);
                        self.late += 1 + self.f.n * if self.t { 2 } else { 1 };
                        // The address of a function, most likely.
                        if v & 1 != 0 && v >> 25 == 4 { self.out.push(v); }
                        self.away(1);
                        return true;
                    }
                }
                let moved = |x: &mut Self| match off {
                    // ESI is the base; the result goes to EAX.
                    Imm(v, _) => { x.a.lea(4, RAX, At(RSI, if up { v as i32 } else { -(v as i32) })); }
                    b => { x.value(RAX, b, false); if up { x.a.alu(ADD, 4, RAX, R(RSI)); } else { x.a.un(3, 4, R(RAX)); x.a.alu(ADD, 4, RAX, R(RSI)); } }
                };
                if rn == 15 { self.a.movi(RSI, base); } else { self.a.ld(4, RSI, reg(rn)); }
                if !load { if rd == 15 { let v = self.pc() + 4; self.a.movi(RDI, v); } else { self.a.ld(4, RDI, reg(rd)); } }
                let plain = matches!(off, Imm(0, _));
                match (plain, pre) {
                    (true, _) => {}
                    (_, true) => { moved(self); self.a.mov(4, RSI, RAX); if back { self.put(rn, RAX); } }
                    (_, false) => { moved(self); if rn != 15 { self.put(rn, RAX); } }
                }
                self.late += load as u32;
                self.settle();
                if load {
                    let f = self.b.rd[if sign { 2 + size as usize } else { size as usize / 2 }];
                    self.a.call_to(f);
                    self.away(2);
                    if rd == 15 { if self.t { self.a.alui(OR, 4, R(RAX), 1); } else { self.a.alui(AND, 4, R(RAX), !3); } self.go(); return false; }
                    self.put(rd, RAX);
                } else {
                    let f = self.b.wr[size as usize / 2];
                    self.a.call_to(f);
                    let (at, key) = (self.a.here(), self.next());
                    self.j.may_leave(at, key);
                    self.away(1);
                }
            }
            Several(w) => return self.several(w),
            Jump { to, .. } => { let n = self.next(); self.a.sti(4, reg(14), n & if self.t { !0 } else { !1 }); self.late += self.f.n + self.f.s; self.settle(); self.out.push(n); self.link(to); return false; }
            CallHigh(v) => self.a.sti(4, reg(14), v),
            CallLow(v) => { let n = self.next(); self.a.ld(4, RAX, reg(14)); self.a.alui(ADD, 4, R(RAX), v); self.a.alui(OR, 4, R(RAX), 1); self.a.sti(4, reg(14), n); self.go(); return false; }
            Bx(r) => { self.get(RAX, r); self.go(); return false; }
            Swap { byte, rd, rn, rm } => {
                let k = if byte { 0 } else { 2 };
                self.a.ld(4, RSI, reg(rn)); self.late += 1; self.settle();
                let (rdf, wrf) = (self.b.rd[k], self.b.wr[k]);
                self.a.call_to(rdf);
                self.get(RDI, rm); self.a.ld(4, RSI, reg(rn)); self.put(rd, RAX);
                self.a.call_to(wrf);
                let (at, key) = (self.a.here(), self.next());
                self.j.may_leave(at, key);
            }
            GetStatus { rd, saved } => { let k = self.i.at; self.a.sti(4, At(RBX, KEY), k); self.a.movi(RDX, saved as u32); self.far(get_status as usize); self.put(rd, RAX); }
            SetStatus { what, b } => { self.value(RDX, b, false); self.a.movi(R8, what as u32); self.far(set_status as usize); }
            Swi(n) => {
                let (at, next) = (self.i.at | self.t as u32, self.next());
                self.a.sti(4, At(RBX, KEY), next); self.a.movi(RDX, n as u32); self.a.movi(R8, at);
                self.late += self.f.n + self.f.s;
                self.far(crate::bios::call as usize);
                self.out.push(next);
                let e = self.j.exit; self.a.jmp_to(e);
                return false;
            }
            Bad => { let k = self.i.at | self.t as u32; self.a.sti(4, At(RBX, KEY), k); self.late += 1; self.a.movi(RDX, self.next()); self.far(crate::gba::undefined as usize); let e = self.j.exit; self.a.jmp_to(e); return false; }
        }
        true
    }

    fn several(&mut self, w: u32) -> bool {
        let (list, rn) = (w & 0xFFFF, (w >> 16 & 15) as u8);
        let load = w & LOAD != 0;
        let n = list.count_ones() as i32;
        let jumps = load && (list & 0x8000 != 0 || list == 0);
        let slow_only = list == 0 || w & USER != 0 || rn == 15;
        self.late += load as u32;
        self.settle();
        let mut slow = vec![];
        if !slow_only {
            let up = w & UP != 0;
            let first = match (up, w & PRE != 0) { (true, false) => 0, (true, true) => 4, (false, true) => -4 * n, (false, false) => -4 * n + 4 };
            let a = &mut *self.a;
            a.ld(4, RDI, reg(rn));
            a.lea(4, RSI, At(RDI, first));
            a.alui(ADD, 4, R(RDI), if up { 4 * n } else { -4 * n } as u32);
            a.alui(AND, 4, R(RSI), !3);
            // All in one page of plain memory?
            a.lea(4, RCX, At(RSI, 4 * n - 4)); a.alu(XOR, 4, RCX, R(RSI)); a.sh(SHR, 4, R(RCX), 15);
            slow.push(a.jcc(NZ));
            a.mov(4, RCX, RSI); a.sh(SHR, 4, R(RCX), 15);
            a.ld(8, RAX, Ix(R13, RCX, 3, if load { 0 } else { WR })); a.test(8, RAX, RAX);
            slow.push(a.jcc(Z));
            a.alu(ADD, 8, RSI, R(RAX));
            if !load {
                // Is there code below?
                let marks = MARKS as i32;
                if n > 1 { a.ld(8, RAX, At(RSI, marks)); for k in 1..n / 2 { a.alu(OR, 8, RAX, At(RSI, marks + k * 8)); } if n % 2 == 1 { a.ld(4, RDX, At(RSI, marks + n * 4 - 4)); a.alu(OR, 8, RAX, R(RDX)); } } else { a.ld(4, RAX, At(RSI, marks)); }
                a.test(8, RAX, RAX);
                slow.push(a.jcc(NZ));
            }
            a.ld(1, RDX, Ix(R13, RCX, 0, N32)); a.alu(ADD, 8, R12, R(RDX));
            if n > 1 { a.ld(1, RDX, Ix(R13, RCX, 0, S32)); if n > 2 { a.movi(RCX, n as u32 - 1); a.imul(4, RDX, R(RCX)); } a.alu(ADD, 8, R12, R(RDX)); }
            let back = w & BACK != 0;
            if load && back { a.st(4, reg(rn), RDI); }
            let regs: Vec<u8> = (0..16).filter(|r| list >> r & 1 != 0).collect();
            let mut k = 0;
            while k < regs.len() {
                let (r, m) = (regs[k], At(RSI, k as i32 * 4));
                // Two neighbours at once, unless one of them is special.
                let two = k + 1 < regs.len() && regs[k + 1] == r + 1 && r + 1 != 15 && (load || !back || rn != r && rn != r + 1);
                let size = if two { 8 } else { 4 };
                if load { a.ld(size, RAX, m); if r != 15 { a.st(size, reg(r), RAX); } }
                else if r == 15 { a.sti(4, m, self.i.at + 12); }
                // The base is stored as it was if it comes first, otherwise as it will be.
                else if !two && back && r == rn && k > 0 { a.st(4, m, RDI); }
                else { a.ld(size, RAX, reg(r)); a.st(size, m, RAX); }
                k += 1 + two as usize;
            }
            if !load && back { a.st(4, reg(rn), RDI); }
            if jumps { let t = self.t; if t { self.a.alui(OR, 4, R(RAX), 1); } else { self.a.alui(AND, 4, R(RAX), !3); } self.go(); }
        }
        self.away(n as u32 + load as u32);
        let kept = std::mem::take(&mut self.late);
        let done = if !slow_only && !jumps { Some(self.a.jmp()) } else { None };
        for s in slow { self.a.land(s); }
        let (pc, next) = (self.i.at + if self.t { 6 } else { 12 }, self.next());
        self.a.movi(RDX, w); self.a.movi(R8, pc);
        self.far(several as usize);
        if jumps { let e = self.j.exit; self.a.jmp_to(e); return false; }
        if !load {
            self.a.alui(CMP, 8, At(RBX, NEXT), 0);
            let on = self.a.jcc(NZ);
            self.a.sti(4, At(RBX, KEY), next);
            let e = self.j.exit; self.a.jmp_to(e);
            self.a.land(on);
        }
        if let Some(d) = done { self.a.land(d); }
        self.late = kept;
        true
    }
}
