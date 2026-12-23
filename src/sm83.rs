//! The processor of the Game Boy and the Color to x86-64.
//! Time is exact to the instruction: a block that would run past the next event is replaced by its instructions one by one.
use crate::{asm::*, gb::{Gb, HIGH}, jit::{Jit, MARKS}};
use std::mem::offset_of;

/// Key: address, bank from bit 16, then these: processor twice as fast, a single instruction.
pub const DOUBLE: u32 = 1 << 30;
pub const STEP: u32 = 1 << 31;

/// Registers. Z means `z` is zero; the half carry is bit 4 of `h`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Cpu {
    pub cyc: u64, pub next: u64, pub key: u32,
    pub z: u8, pub c: u8, pub h: u8, pub n: u8,
    /// C B E D L H - A.
    pub r: [u8; 8], pub sp: u16,
    /// 2: enabled after the next instruction.
    pub ime: u8, pub halt: u8,
    /// A register that changes with time was read: the loop doing it is no idle one.
    pub timed: u32,
    /// What a key adds to an address, for each 4K.
    pub banks: [u32; 16],
}
const CYC: i32 = offset_of!(Cpu, cyc) as i32; const NEXT: i32 = offset_of!(Cpu, next) as i32; const KEY: i32 = offset_of!(Cpu, key) as i32;
const Z_: i32 = offset_of!(Cpu, z) as i32; const C_: i32 = offset_of!(Cpu, c) as i32; const H_: i32 = offset_of!(Cpu, h) as i32; const N_: i32 = offset_of!(Cpu, n) as i32;
const REGS: i32 = offset_of!(Cpu, r) as i32; const SP_: i32 = offset_of!(Cpu, sp) as i32; const IME: i32 = offset_of!(Cpu, ime) as i32; const HALT: i32 = offset_of!(Cpu, halt) as i32; const BANKS: i32 = offset_of!(Cpu, banks) as i32;
pub const KEY_AT: i32 = KEY; pub const CYC_AT: i32 = CYC;
/// Registers in the order of the instructions: B C D E H L (HL) A.
const fn r8(r: u8) -> Rm { At(RBX, REGS + [1, 0, 3, 2, 5, 4, 6, 7][r as usize]) }
const A: Rm = r8(7); const HL: Rm = At(RBX, REGS + 4);
/// BC DE HL SP.
const fn r16(r: u8) -> Rm { if r == 3 { At(RBX, SP_) } else { At(RBX, REGS + r as i32 * 2) } }

/// One entry for each 256 bytes: a host address less that of the page, or 0 when Rust must answer.
#[repr(C)]
pub struct Map { pub rd: [usize; 256], pub wr: [usize; 256] }

extern "win64" fn read_slow(m: &mut Gb, at: u32) -> u32 { m.read(at) as u32 }
extern "win64" fn write_slow(m: &mut Gb, at: u32, v: u32) { m.write(at, v as u8); }
extern "win64" fn changed(m: &mut Gb, host: usize) { let at = host - m.mem.as_ptr() as usize; m.rewritten(at); }
/// The banks may be others by now.
extern "win64" fn leave_at(m: &mut Gb, at: usize) { let to = m.jit.resume(at) & 0xFFFF; m.cpu.key = to | m.cpu.banks[to as usize >> 12]; }
extern "win64" fn idle(m: &mut Gb, turn: u32) { let c = &mut m.cpu; if c.timed == 0 && c.next > c.cyc { c.cyc += (c.next - c.cyc - 1) / turn as u64 * turn as u64; } c.timed = 0; }
extern "win64" fn stop(m: &mut Gb) { m.stop(); }
extern "win64" fn daa(c: &mut Cpu) {
    let (a, mut add) = (c.r[7], 0);
    if c.h & 16 != 0 || c.n == 0 && a & 15 > 9 { add |= 6; }
    if c.c != 0 || c.n == 0 && a > 0x99 { add |= 0x60; c.c = 1; }
    c.r[7] = if c.n != 0 { a.wrapping_sub(add) } else { a.wrapping_add(add) };
    (c.z, c.h) = (c.r[7], 0);
}

/// Shared routines: address in ESI, which is kept; result in EAX, value written in EDI.
#[derive(Clone, Copy)]
pub struct Bus { rd8: usize, rd16: usize, wr8: usize, wr16: usize, rd_io: usize, wr_io: usize, code: usize, get_f: usize, set_f: usize }
impl Bus {
    pub fn new(j: &mut Jit) -> Bus {
        const WR: i32 = 256 * 8;
        let marks = MARKS as i32;
        let far = |a: &mut Asm, f: usize| { a.st(8, At(RBX, CYC), R12); a.mov(8, RCX, RBP); a.alui(SUB, 8, R(RSP), 40); a.call_far(f); a.alui(ADD, 8, R(RSP), 40); a.ld(8, R12, At(RBX, CYC)); };
        let rd_io = j.shared(|a| { a.mov(4, RDX, RSI); far(a, read_slow as usize); a.ret(); });
        let exit = j.exit;
        let wr_io = j.shared(|a| {
            a.mov(4, RDX, RSI); a.mov(4, R8, RDI); far(a, write_slow as usize);
            a.alui(CMP, 8, At(RBX, NEXT), 0);
            let stop = a.jcc(Z);
            a.ret();
            // The block is left right here: its return address tells where it was.
            a.land(stop);
            a.pop(RDX); a.mov(8, RCX, RBP); a.call_far(leave_at as usize); a.jmp_to(exit);
        });
        // The top of the memory is mixed with registers.
        let high = |a: &mut Asm| { a.lea(4, RCX, At(RSI, -0xFF80)); a.alui(CMP, 4, R(RCX), 0x7F); };
        let rd8 = j.shared(|a| {
            a.mov(4, RCX, RSI); a.sh(SHR, 4, R(RCX), 8);
            a.ld(8, RAX, Ix(R13, RCX, 3, 0)); a.test(8, RAX, RAX);
            let slow = a.jcc(Z);
            a.ld(1, RAX, Ix(RAX, RSI, 0, 0)); a.ret();
            a.land(slow);
            high(a); a.jcc_to(NC, rd_io);
            a.ld(1, RAX, Ix(RBP, RCX, 0, HIGH as i32 + 0x80)); a.ret();
        });
        let rd16 = j.shared(|a| {
            a.alui(CMP, 1, R(RSI), 0xFF);
            let split = a.jcc(Z);
            a.mov(4, RCX, RSI); a.sh(SHR, 4, R(RCX), 8);
            a.ld(8, RAX, Ix(R13, RCX, 3, 0)); a.test(8, RAX, RAX);
            let slow = a.jcc(Z);
            a.ld(2, RAX, Ix(RAX, RSI, 0, 0)); a.ret();
            a.land(split); a.land(slow);
            a.alui(SUB, 8, R(RSP), 24);
            a.call_to(rd8); a.st(4, At(RSP, 0), RAX);
            a.alui(ADD, 4, R(RSI), 1); a.ld(2, RSI, R(RSI));
            a.call_to(rd8); a.sh(SHL, 4, R(RAX), 8); a.alu(OR, 4, RAX, At(RSP, 0));
            a.alui(ADD, 8, R(RSP), 24); a.ret();
        });
        // Host address in RAX: what was written there was code.
        let code = j.shared(|a| {
            a.mov(8, RDX, RAX); far(a, changed as usize);
            a.alui(CMP, 8, At(RBX, NEXT), 0);
            let stop = a.jcc(Z);
            a.ret();
            a.land(stop);
            a.pop(RDX); a.mov(8, RCX, RBP); a.call_far(leave_at as usize); a.jmp_to(exit);
        });
        let wr8 = j.shared(|a| {
            a.mov(4, RCX, RSI); a.sh(SHR, 4, R(RCX), 8);
            a.ld(8, RAX, Ix(R13, RCX, 3, WR)); a.test(8, RAX, RAX);
            let slow = a.jcc(Z);
            a.lea(8, RAX, Ix(RAX, RSI, 0, 0));
            let store = a.here();
            a.st(1, At(RAX, 0), RDI); a.alui(CMP, 1, At(RAX, marks), 0);
            a.jcc_to(NZ, code);
            a.ret();
            a.land(slow);
            high(a); a.jcc_to(NC, wr_io);
            a.lea(8, RAX, Ix(RBP, RCX, 0, HIGH as i32 + 0x80)); a.jmp_to(store);
        });
        // For the stack: nothing there makes a block leave but its own rewriting, seen a little later.
        let wr16 = j.shared(|a| {
            a.alui(CMP, 1, R(RSI), 0xFF);
            let split = a.jcc(Z);
            a.mov(4, RCX, RSI); a.sh(SHR, 4, R(RCX), 8);
            a.ld(8, RAX, Ix(R13, RCX, 3, WR)); a.test(8, RAX, RAX);
            let slow = a.jcc(Z);
            a.alui(CMP, 2, Ix(RAX, RSI, 0, marks), 0);
            let marked = a.jcc(NZ);
            a.st(2, Ix(RAX, RSI, 0, 0), RDI); a.ret();
            a.land(split); a.land(slow); a.land(marked);
            a.push(RSI); a.push(RDI); a.alui(SUB, 8, R(RSP), 8);
            a.lea(4, RDX, At(RSI, 1)); a.ld(2, RDX, R(RDX)); a.mov(4, R8, RDI); a.sh(SHR, 4, R(R8), 8);
            a.st(8, At(RBX, CYC), R12); a.mov(8, RCX, RBP); a.alui(SUB, 8, R(RSP), 32); a.call_far(write_slow as usize); a.alui(ADD, 8, R(RSP), 32);
            a.ld(4, RDX, At(RSP, 16)); a.ld(1, R8, At(RSP, 8));
            a.mov(8, RCX, RBP); a.alui(SUB, 8, R(RSP), 32); a.call_far(write_slow as usize); a.alui(ADD, 8, R(RSP), 32);
            a.ld(8, R12, At(RBX, CYC));
            a.alui(ADD, 8, R(RSP), 8); a.pop(RDI); a.pop(RSI); a.ret();
        });
        let get_f = j.shared(|a| {
            a.movi(RAX, 0); a.alui(CMP, 1, At(RBX, Z_), 0); a.set(Z, R(RAX)); a.sh(SHL, 4, R(RAX), 7);
            a.ld(1, RCX, At(RBX, N_)); a.sh(SHL, 4, R(RCX), 6); a.alu(OR, 4, RAX, R(RCX));
            a.ld(1, RCX, At(RBX, H_)); a.alui(AND, 4, R(RCX), 16); a.lea(4, RAX, Ix(RAX, RCX, 1, 0));
            a.ld(1, RCX, At(RBX, C_)); a.sh(SHL, 4, R(RCX), 4); a.alu(OR, 4, RAX, R(RCX)); a.ret();
        });
        let set_f = j.shared(|a| {
            a.mov(4, RCX, RAX); a.un(2, 4, R(RCX)); a.alui(AND, 4, R(RCX), 0x80); a.st(1, At(RBX, Z_), RCX);
            a.mov(4, RCX, RAX); a.sh(SHR, 4, R(RCX), 6); a.alui(AND, 4, R(RCX), 1); a.st(1, At(RBX, N_), RCX);
            a.mov(4, RCX, RAX); a.sh(SHR, 4, R(RCX), 1); a.alui(AND, 4, R(RCX), 16); a.st(1, At(RBX, H_), RCX);
            a.mov(4, RCX, RAX); a.sh(SHR, 4, R(RCX), 4); a.alui(AND, 4, R(RCX), 1); a.st(1, At(RBX, C_), RCX); a.ret();
        });
        Bus { rd8, rd16, wr8, wr16, rd_io, wr_io, code, get_f, set_f }
    }
}

const FZ: u8 = 1; const FN: u8 = 2; const FH: u8 = 4; const FC: u8 = 8;
#[derive(Clone, Copy)]
struct Ins { at: u16, op: u8, n: u16, len: u8 }
/// Length of an instruction.
fn length(op: u8) -> u8 {
    match op {
        0xCB | 0x06 | 0x0E | 0x16 | 0x1E | 0x26 | 0x2E | 0x36 | 0x3E | 0x18 | 0x20 | 0x28 | 0x30 | 0x38 | 0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE | 0xE0 | 0xF0 | 0xE8 | 0xF8 | 0x10 => 2,
        0x01 | 0x11 | 0x21 | 0x31 | 0x08 | 0xC2 | 0xC3 | 0xC4 | 0xCA | 0xCC | 0xCD | 0xD2 | 0xD4 | 0xDA | 0xDC | 0xEA | 0xFA => 3,
        _ => 1,
    }
}
/// Flags needed, flags always replaced.
fn flags(i: &Ins) -> (u8, u8) {
    match i.op {
        0x20 | 0x28 | 0xC0 | 0xC2 | 0xC4 | 0xC8 | 0xCA | 0xCC => (FZ, 0),
        0x30 | 0x38 | 0xD0 | 0xD2 | 0xD4 | 0xD8 | 0xDA | 0xDC => (FC, 0),
        0x17 | 0x1F => (FC, 15), 0x07 | 0x0F => (0, 15),
        0x27 => (FN | FH | FC, FZ | FH | FC), 0x2F => (0, FN | FH), 0x37 => (0, FN | FH | FC), 0x3F => (FC, FN | FH | FC),
        0x09 | 0x19 | 0x29 | 0x39 => (0, FN | FH | FC),
        0xE8 | 0xF8 | 0xF1 => (0, 15), 0xF5 => (15, 0),
        0x88..=0x8F | 0x98..=0x9F | 0xCE | 0xDE => (FC, 15),
        0x80..=0xBF | 0xC6 | 0xD6 | 0xE6 | 0xEE | 0xF6 | 0xFE => (0, 15),
        0xCB => match i.n { 0x10..=0x1F => (FC, 15), 0..=0x3F => (0, 15), 0x40..=0x7F => (0, FZ | FN | FH), _ => (0, 0) },
        op if op < 0x40 && matches!(op & 7, 4 | 5) => (0, FZ | FN | FH),
        _ => (0, 0),
    }
}
/// Does the block stop here, whatever happens?
fn ends(op: u8) -> bool { matches!(op, 0x18 | 0xC3 | 0xC9 | 0xD9 | 0xE9 | 0xCD | 0x76 | 0x10 | 0xFB | 0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF) || lost(op) }
fn lost(op: u8) -> bool { matches!(op, 0xD3 | 0xDB | 0xDD | 0xE3 | 0xE4 | 0xEB | 0xEC | 0xED | 0xF4 | 0xFC | 0xFD) }
/// Longest time of an instruction, in M cycles.
fn time(i: &Ins) -> u32 {
    match i.op {
        0xCB => if i.n & 7 != 6 { 2 } else if i.n >> 6 == 1 { 3 } else { 4 },
        0x08 => 5, 0xCD | 0xC4 | 0xCC | 0xD4 | 0xDC => 6, 0xC0 | 0xC8 | 0xD0 | 0xD8 => 5,
        0xC9 | 0xD9 | 0xC3 | 0xC2 | 0xCA | 0xD2 | 0xDA | 0xEA | 0xFA | 0xE8 | 0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF | 0xC5 | 0xD5 | 0xE5 | 0xF5 => 4,
        0x01 | 0x11 | 0x21 | 0x31 | 0x18 | 0x20 | 0x28 | 0x30 | 0x38 | 0x34..=0x36 | 0xE0 | 0xF0 | 0xF8 | 0xC1 | 0xD1 | 0xE1 | 0xF1 => 3,
        0xF9 | 0xE2 | 0xF2 | 0x02 | 0x12 | 0x22 | 0x32 | 0x0A | 0x1A | 0x2A | 0x3A | 0x03 | 0x13 | 0x23 | 0x33 | 0x0B | 0x1B | 0x2B | 0x3B | 0x09 | 0x19 | 0x29 | 0x39 => 2,
        0x06 | 0x0E | 0x16 | 0x1E | 0x26 | 0x2E | 0x3E | 0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => 2,
        0x76 => 1, op @ 0x40..=0xBF => if op & 7 == 6 || op & 0xF8 == 0x70 { 2 } else { 1 },
        _ => 1,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Fresh { No, Zero, Both }
struct Tr<'a> { a: &'a mut Asm, j: &'a mut Jit, b: Bus, out: &'a mut Vec<u32>, key: u32, i: Ins, late: u32, m: u32, live: u8, fresh: Fresh }
/// Longest block, in instructions.
const LONG: usize = 32;

/// Writes the block at `key`, and returns the length read. `fixed`: the code can never change.
pub fn translate(b: Bus, j: &mut Jit, a: &mut Asm, key: u32, code: &dyn Fn(u16) -> u8, fixed: bool, out: &mut Vec<u32>) -> u32 {
    let start = key as u16;
    let step = key & STEP != 0;
    // Another bank may follow.
    let edge = if fixed { start | 0x3FFF } else { start | 0xFF } as u32 + 1;
    let decode = |at: u16| { let op = code(at); let len = length(op); let n = match len { 1 => 0, 2 => code(at.wrapping_add(1)) as u16, _ => code(at.wrapping_add(1)) as u16 | (code(at.wrapping_add(2)) as u16) << 8 }; Ins { at, op, n, len } };
    let mut list = Vec::with_capacity(LONG);
    let mut at = start;
    loop {
        let i = decode(at);
        list.push(i);
        at = at.wrapping_add(i.len as u16);
        if step || ends(i.op) || list.len() == LONG || at as u32 >= edge || at < start { break; }
    }
    // Flags the code at `at` may look at.
    let wanted = |mut at: u16| { let (mut open, mut need) = (15, 0); if fixed && !step && (at as u32) < edge && at >= start & 0xC000 { for _ in 0..6 { let i = decode(at); let (n, g) = flags(&i); need |= n & open; open &= !g; if open == 0 || ends(i.op) || matches!(i.op, 0x20 | 0x28 | 0x30 | 0x38 | 0xC0..=0xDC if i.op & 7 < 5 && i.op & 1 == 0) { break; } at = at.wrapping_add(i.len as u16); if at as u32 >= edge { break; } } } open | need };
    let target = |i: &Ins| match i.op { 0x18 | 0x20 | 0x28 | 0x30 | 0x38 => Some(i.at.wrapping_add(2).wrapping_add(i.n as u8 as i8 as u16)), 0xC2 | 0xC3 | 0xC4 | 0xCA | 0xCC | 0xCD | 0xD2 | 0xD4 | 0xDA | 0xDC => Some(i.n), _ => None };
    let mut live = vec![0; list.len() + 1];
    live[list.len()] = if ends(list[list.len() - 1].op) { 0 } else { wanted(at) };
    for k in (0..list.len()).rev() {
        let i = &list[k];
        let (need, give) = flags(i);
        let side = if let Some(t) = target(i) { wanted(t) } else if matches!(i.op, 0xC0 | 0xC8 | 0xD0 | 0xD8) || ends(i.op) { 15 } else { 0 };
        live[k] = live[k + 1] & !give | need | side;
        if side != 0 { live[k + 1] |= side; }
    }
    let m = if key & DOUBLE != 0 { 4 } else { 8 };
    let exit = j.exit;
    let mut x = Tr { a, j, b, out, key, i: list[0], late: 0, m, live: 0, fresh: Fresh::No };
    if step { x.a.alu(CMP, 8, R12, At(RBX, NEXT)); x.a.jcc_to(NC, exit); }
    else { let all: u32 = list.iter().map(time).sum(); x.a.lea(8, RAX, At(R12, (all * m) as i32)); x.a.alu(CMP, 8, RAX, At(RBX, NEXT)); x.a.jcc_to(7, exit); }
    let mut open = true;
    for (k, &i) in list.iter().enumerate() {
        x.i = i;
        x.live = live[k + 1];
        let wait = !step && target(&i) == Some(start) && waits(&list[..=k]);
        open = x.one(if wait { list[..=k].iter().map(time).sum::<u32>() * m } else { 0 });
    }
    if open { x.settle(); x.link(at); }
    at.wrapping_sub(start) as u32
}

/// Only looks at memory through registers that stay the same, and starts from nothing it left.
fn waits(list: &[Ins]) -> bool {
    let mut loaded = false;
    for i in &list[..list.len() - 1] {
        match i.op {
            0xF0 | 0xF2 | 0xFA | 0x0A | 0x1A | 0x7E | 0x3E | 0xAF | 0x78..=0x7D => loaded = true,
            0x00 => {}
            0xCB if i.n >> 6 == 1 && (i.n & 7 != 7 || loaded) => {}
            0xE6 | 0xFE | 0xEE | 0xF6 | 0xA0..=0xA7 | 0xB0..=0xBF if loaded => {}
            0x20 | 0x28 => {}
            _ => return false,
        }
    }
    matches!(list[list.len() - 1].op, 0x18 | 0x20 | 0x28 | 0x30 | 0x38 | 0xC2 | 0xC3 | 0xCA | 0xD2 | 0xDA)
}

impl Tr<'_> {
    fn t(&mut self, n: u32) { self.late += n * self.m; }
    /// Keeps the host flags.
    fn settle(&mut self) { if self.late > 0 { self.a.lea(8, R12, At(R12, self.late as i32)); self.late = 0; } }
    fn link(&mut self, to: u16) {
        let here = self.key as u16;
        let same = to < 0x8000 && here < 0x8000 && (to ^ here) & 0x4000 == 0;
        let up = self.key & DOUBLE;
        if same || to >= 0xFF80 {
            let k = to as u32 | up | if same { self.key & 0x1FF_0000 } else { 0 };
            if to < 0x8000 { self.out.push(k); }
            if self.key & STEP != 0 { self.a.sti(4, At(RBX, KEY), k); let e = self.j.exit; self.a.jmp_to(e); } else { self.j.link(self.a, KEY, k); }
            return;
        }
        // Which bank is there is only known then; from a fixed place, the others are found as they come.
        if to < 0x4000 { self.out.push(to as u32 | up); }
        self.a.ld(4, RAX, At(RBX, BANKS + (to as i32 >> 12) * 4)); self.a.alui(OR, 4, R(RAX), to as u32);
        self.go();
    }
    /// To the address in EAX.
    fn far(&mut self) { self.a.mov(4, RCX, RAX); self.a.sh(SHR, 4, R(RCX), 12); self.a.alu(OR, 4, RAX, Ix(RBX, RCX, 2, BANKS)); self.go(); }
    fn go(&mut self) { if self.key & STEP != 0 { self.a.st(4, At(RBX, KEY), RAX); let e = self.j.exit; self.a.jmp_to(e); } else { let i = self.j.indirect; self.a.jmp_to(i); } }
    fn next(&self) -> u16 { self.i.at.wrapping_add(self.i.len as u16) }
    /// Leaves for good, to go on at the next instruction.
    fn leave(&mut self) { let n = self.next(); let k = n as u32 | self.key & (DOUBLE | 0x1FF_0000); self.a.sti(4, At(RBX, KEY), k); let e = self.j.exit; self.a.jmp_to(e); }

    // Memory: each access ends with its own cycle.
    fn read(&mut self) { self.t(1); self.settle(); let f = self.b.rd8; self.a.call_to(f); }
    fn stored(&mut self) { let (at, k) = (self.a.here(), self.next() as u32 | self.key & (DOUBLE | 0x1FF_0000)); self.j.may_leave(at, k); }
    fn write(&mut self) { self.t(1); self.settle(); let f = self.b.wr8; self.a.call_to(f); self.stored(); }
    /// At an address known now.
    fn read_at(&mut self, at: u16) {
        self.t(1);
        match at {
            0xFF80..=0xFFFE => { self.a.ld(1, RAX, At(RBP, HIGH as i32 + (at & 255) as i32)); }
            0xFF00.. => { self.settle(); self.a.movi(RSI, at as u32); let f = self.b.rd_io; self.a.call_to(f); }
            _ => { self.settle(); self.a.movi(RSI, at as u32); let f = self.b.rd8; self.a.call_to(f); }
        }
    }
    fn write_at(&mut self, at: u16) {
        self.t(1);
        self.settle();
        match at {
            0xFF80..=0xFFFE => {
                let p = HIGH as i32 + (at & 255) as i32;
                self.a.st(1, At(RBP, p), RDI); self.a.alui(CMP, 1, At(RBP, p + MARKS as i32), 0);
                let on = self.a.jcc(Z);
                self.a.lea(8, RAX, At(RBP, p)); let f = self.b.code; self.a.call_to(f); self.stored();
                self.a.land(on);
            }
            _ => { self.a.movi(RSI, at as u32); let f = if at >= 0xFF00 { self.b.wr_io } else { self.b.wr8 }; self.a.call_to(f); self.stored(); }
        }
    }
    /// Pushes EDI.
    fn push(&mut self) { self.t(2); self.settle(); self.a.ld(2, RSI, At(RBX, SP_)); self.a.alui(SUB, 4, R(RSI), 2); self.a.ld(2, RSI, R(RSI)); self.a.st(2, At(RBX, SP_), RSI); let f = self.b.wr16; self.a.call_to(f); }
    fn pop(&mut self) { self.t(2); self.settle(); self.a.ld(2, RSI, At(RBX, SP_)); let f = self.b.rd16; self.a.call_to(f); self.a.alui(ADD, 2, At(RBX, SP_), 2); }

    /// Z, H and C from the host, the result being in AL; H and N as told. Keeps the host flags.
    fn keep(&mut self, carry: bool, n: u32) {
        let l = self.live;
        if l & FZ != 0 { self.a.st(1, At(RBX, Z_), RAX); }
        if carry && l & FC != 0 { self.a.set(C, At(RBX, C_)); }
        if l & FN != 0 { self.a.sti(1, At(RBX, N_), n); }
        if l & FH != 0 { self.a.lahf(); self.a.st_ah(RBX, H_); }
        self.fresh = if carry { Fresh::Both } else { Fresh::Zero };
    }
    fn fixed(&mut self, f: u8, at: i32, v: u32) { if self.live & f != 0 { self.a.sti(1, At(RBX, at), v); } }
    /// A with the operand, already in EDI unless it is a register or a number.
    fn alu(&mut self, op: u8, with: Rm, number: Option<u8>) {
        let host = [ADD, ADC, SUB, SBB, AND, XOR, OR, CMP][op as usize];
        self.a.ld(1, RAX, A);
        if matches!(op, 1 | 3) { self.a.ld(1, RCX, At(RBX, C_)); self.a.un(3, 1, R(RCX)); }
        let host = if op == 7 { SUB } else { host };
        match number { Some(n) => self.a.alui(host, 1, R(RAX), n as u32), None => self.a.alu(host, 1, RAX, with) }
        if op != 7 { self.a.st(1, A, RAX); }
        if (4..7).contains(&op) {
            if self.live & FZ != 0 { self.a.st(1, At(RBX, Z_), RAX); }
            self.fixed(FC, C_, 0); self.fixed(FN, N_, 0); self.fixed(FH, H_, if op == 4 { 16 } else { 0 });
            self.fresh = Fresh::Both;
        } else { self.keep(true, (op > 1) as u32); }
    }
    /// Rotations and shifts of AL.
    fn turn(&mut self, k: u8) {
        if matches!(k, 2 | 3) { self.a.ld(1, RCX, At(RBX, C_)); self.a.un(3, 1, R(RCX)); }
        if k == 6 { self.a.sh(ROL, 1, R(RAX), 4); self.fixed(FC, C_, 0); }
        else { self.a.sh([ROL, ROR, RCL, RCR, SHL, SAR, 0, SHR][k as usize], 1, R(RAX), 1); if self.live & FC != 0 { self.a.set(C, At(RBX, C_)); } }
        self.fixed(FN, N_, 0); self.fixed(FH, H_, 0);
    }
    /// The jump taken when the condition is false.
    fn unless(&mut self, c: u8) -> usize {
        let direct = matches!((self.fresh, c), (Fresh::Both, _) | (Fresh::Zero, 0 | 1));
        if !direct { self.a.alui(CMP, 1, At(RBX, if c < 2 { Z_ } else { C_ }), 0); }
        // NZ, Z, NC, C. From memory: `z` is zero for Z, `c` is zero for NC.
        let cc = match (c, direct) { (0, _) => Z, (1, _) => NZ, (2, true) => C, (3, true) => NC, (2, false) => NZ, _ => Z };
        self.a.jcc(cc)
    }

    /// False when nothing follows. `wait`: length of a loop that only waits, or 0.
    fn one(&mut self, wait: u32) -> bool {
        let Ins { op, n, .. } = self.i;
        let old = std::mem::replace(&mut self.fresh, Fresh::No);
        self.t(1);
        let (x, y) = (op >> 3 & 7, op & 7);
        match op {
            0x00 => self.fresh = old,
            0x01 | 0x11 | 0x21 | 0x31 => { self.t(2); self.a.sti(2, r16(op >> 4), n as u32); }
            0x02 | 0x12 | 0x22 | 0x32 => {
                self.a.ld(2, RSI, r16((op >> 4).min(2))); self.a.ld(1, RDI, A);
                if op >= 0x22 { self.a.alui(if op == 0x22 { ADD } else { SUB }, 2, HL, 1); }
                self.write();
            }
            0x0A | 0x1A | 0x2A | 0x3A => { self.a.ld(2, RSI, r16((op >> 4).min(2))); self.read(); self.a.st(1, A, RAX); if op >= 0x2A { self.a.alui(if op == 0x2A { ADD } else { SUB }, 2, HL, 1); } }
            0x03 | 0x13 | 0x23 | 0x33 | 0x0B | 0x1B | 0x2B | 0x3B => { self.t(1); self.a.alui(if op & 8 == 0 { ADD } else { SUB }, 2, r16(op >> 4), 1); }
            0x34 | 0x35 => { self.a.ld(2, RSI, HL); self.read(); self.a.alui(if y == 4 { ADD } else { SUB }, 1, R(RAX), 1); self.keep(false, (y == 5) as u32); self.a.mov(4, RDI, RAX); self.write(); self.fresh = Fresh::No; }
            _ if op < 0x40 && matches!(y, 4 | 5) => { self.a.ld(1, RAX, r8(x)); self.a.alui(if y == 4 { ADD } else { SUB }, 1, R(RAX), 1); self.a.st(1, r8(x), RAX); self.keep(false, (y == 5) as u32); }
            0x36 => { self.t(1); self.a.ld(2, RSI, HL); self.a.movi(RDI, n as u32); self.write(); }
            _ if op < 0x40 && y == 6 => { self.t(1); self.a.sti(1, r8(x), n as u32); }
            0x07 | 0x0F | 0x17 | 0x1F => { self.a.ld(1, RAX, A); self.turn(x); self.a.st(1, A, RAX); self.fixed(FZ, Z_, 1); }
            0x08 => { self.t(2); self.a.ld(2, RDI, At(RBX, SP_)); self.write_at(n); self.a.ld(1, RDI, At(RBX, SP_ + 1)); self.write_at(n.wrapping_add(1)); }
            0x09 | 0x19 | 0x29 | 0x39 => {
                self.t(1);
                self.a.ld(2, RAX, HL); self.a.ld(2, RDX, r16(op >> 4));
                if self.live & FH != 0 { self.a.mov(4, RDI, RAX); self.a.alu(XOR, 4, RDI, R(RDX)); }
                self.a.alu(ADD, 2, RAX, R(RDX)); self.a.st(2, HL, RAX);
                if self.live & FC != 0 { self.a.set(C, At(RBX, C_)); }
                self.fixed(FN, N_, 0);
                if self.live & FH != 0 { self.a.alu(XOR, 4, RDI, R(RAX)); self.a.sh(SHR, 4, R(RDI), 8); self.a.st(1, At(RBX, H_), RDI); }
            }
            0x10 => { self.settle(); self.leave_key(); self.a.st(8, At(RBX, CYC), R12); self.a.mov(8, RCX, RBP); self.a.call_far(stop as usize); self.a.ld(8, R12, At(RBX, CYC)); let e = self.j.exit; self.a.jmp_to(e); return false; }
            0x18 => { self.t(2); return self.jump(wait); }
            0x20 | 0x28 | 0x30 | 0x38 | 0xC2 | 0xCA | 0xD2 | 0xDA => {
                self.t(if op < 0x40 { 1 } else { 2 });
                self.fresh = old;
                let skip = self.unless(x & 3);
                let kept = (self.late, self.fresh);
                self.t(1);
                self.jump(wait);
                (self.late, self.fresh) = kept;
                self.a.land(skip);
            }
            0x27 => { self.a.mov(8, RCX, RBX); self.a.call_far(daa as usize); }
            0x2F => { self.a.un(2, 1, A); self.fixed(FN, N_, 1); self.fixed(FH, H_, 16); }
            0x37 => { self.fixed(FC, C_, 1); self.fixed(FN, N_, 0); self.fixed(FH, H_, 0); }
            0x3F => { self.a.alui(XOR, 1, At(RBX, C_), 1); self.fixed(FN, N_, 0); self.fixed(FH, H_, 0); }
            0x76 => { self.settle(); self.a.sti(1, At(RBX, HALT), 1); self.a.sti(8, At(RBX, NEXT), 0); self.leave(); return false; }
            0x40..=0x7F => match (x, y) {
                (6, _) => { self.a.ld(2, RSI, HL); self.a.ld(1, RDI, r8(y)); self.write(); }
                (_, 6) => { self.a.ld(2, RSI, HL); self.read(); self.a.st(1, r8(x), RAX); }
                _ => { if x != y { self.a.ld(1, RAX, r8(y)); self.a.st(1, r8(x), RAX); } self.fresh = old; }
            },
            0x80..=0xBF => { let with = if y == 6 { self.a.ld(2, RSI, HL); self.read(); self.a.mov(4, RDI, RAX); R(RDI) } else { r8(y) }; self.alu(x, with, None); }
            0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => { self.t(1); self.alu(x, R(RDI), Some(n as u8)); }
            0xC0 | 0xC8 | 0xD0 | 0xD8 => {
                self.t(1);
                self.fresh = old;
                let skip = self.unless(x & 3);
                let kept = (self.late, self.fresh);
                self.pop(); self.t(1); self.settle(); self.far();
                (self.late, self.fresh) = kept;
                self.a.land(skip);
            }
            0xC9 | 0xD9 => { if op == 0xD9 { self.a.sti(1, At(RBX, IME), 1); } self.pop(); self.t(1); self.settle(); if op == 0xD9 { self.a.sti(8, At(RBX, NEXT), 0); } self.far(); return false; }
            0xC1 | 0xD1 | 0xE1 => { self.pop(); self.a.st(2, r16(x >> 1), RAX); }
            0xF1 => { self.pop(); self.a.mov(4, RDX, RAX); self.a.sh(SHR, 4, R(RDX), 8); self.a.st(1, A, RDX); let f = self.b.set_f; self.a.call_to(f); }
            0xC5 | 0xD5 | 0xE5 => { self.t(1); self.a.ld(2, RDI, r16(x >> 1)); self.push(); }
            0xF5 => { self.t(1); let f = self.b.get_f; self.a.call_to(f); self.a.ld(1, RDI, A); self.a.sh(SHL, 4, R(RDI), 8); self.a.alu(OR, 4, RDI, R(RAX)); self.push(); }
            0xC3 => { self.t(3); return self.jump(wait); }
            0xCD | 0xC4 | 0xCC | 0xD4 | 0xDC => {
                self.t(2);
                self.fresh = old;
                let skip = if op == 0xCD { None } else { Some(self.unless(x & 3)) };
                let kept = (self.late, self.fresh);
                self.t(1);
                let back = self.next();
                self.a.movi(RDI, back as u32); self.push();
                if back < 0x8000 { self.out.push(back as u32 | self.key & (DOUBLE | 0x1FF_0000)); }
                self.link(n);
                let Some(s) = skip else { return false };
                (self.late, self.fresh) = kept;
                self.a.land(s);
            }
            0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF => { self.t(1); let back = self.next(); self.a.movi(RDI, back as u32); self.push(); if back < 0x8000 { self.out.push(back as u32 | self.key & (DOUBLE | 0x1FF_0000)); } self.link(op as u16 & 0x38); return false; }
            0xCB => return self.bits(n as u8),
            0xE0 => { self.t(1); self.a.ld(1, RDI, A); self.write_at(0xFF00 | n); }
            0xF0 => { self.t(1); self.read_at(0xFF00 | n); self.a.st(1, A, RAX); }
            0xE2 => { self.a.ld(1, RSI, r8(1)); self.a.alui(OR, 4, R(RSI), 0xFF00); self.a.ld(1, RDI, A); self.write(); }
            0xF2 => { self.a.ld(1, RSI, r8(1)); self.a.alui(OR, 4, R(RSI), 0xFF00); self.read(); self.a.st(1, A, RAX); }
            0xEA => { self.t(2); self.a.ld(1, RDI, A); self.write_at(n); }
            0xFA => { self.t(2); self.read_at(n); self.a.st(1, A, RAX); }
            0xE8 | 0xF8 => {
                self.t(if op == 0xE8 { 3 } else { 2 });
                self.a.ld(2, RAX, At(RBX, SP_)); self.a.lea(4, RDX, At(RAX, n as u8 as i8 as i32)); self.a.st(2, if op == 0xE8 { At(RBX, SP_) } else { HL }, RDX);
                self.a.alui(ADD, 1, R(RAX), n as u32);
                self.keep(true, 0);
                self.fixed(FZ, Z_, 1);
                self.fresh = Fresh::No;
            }
            0xE9 => { self.settle(); self.a.ld(2, RAX, HL); self.far(); return false; }
            0xF9 => { self.t(1); self.a.ld(2, RAX, HL); self.a.st(2, At(RBX, SP_), RAX); }
            0xF3 => self.a.sti(1, At(RBX, IME), 0),
            0xFB => { self.settle(); self.a.alui(CMP, 1, At(RBX, IME), 1); let on = self.a.jcc(Z); self.a.sti(1, At(RBX, IME), 2); self.a.land(on); self.leave(); return false; }
            // No such instruction: the console stops for good.
            _ => { self.t(100); self.settle(); let k = self.i.at as u32 | self.key & (DOUBLE | 0x1FF_0000); self.a.sti(4, At(RBX, KEY), k); let e = self.j.exit; self.a.jmp_to(e); return false; }
        }
        true
    }
    fn leave_key(&mut self) { let k = self.next() as u32 | self.key & (DOUBLE | 0x1FF_0000); self.a.sti(4, At(RBX, KEY), k); }
    /// Time already counted.
    fn jump(&mut self, wait: u32) -> bool {
        self.settle();
        let to = if self.i.len == 3 { self.i.n } else { self.i.at.wrapping_add(2).wrapping_add(self.i.n as u8 as i8 as u16) };
        if wait > 0 { self.a.st(8, At(RBX, CYC), R12); self.a.mov(8, RCX, RBP); self.a.movi(RDX, wait); self.a.call_far(idle as usize); self.a.ld(8, R12, At(RBX, CYC)); }
        self.link(to);
        false
    }
    fn bits(&mut self, n: u8) -> bool {
        self.t(1);
        let (k, r) = (n >> 3 & 7, n & 7);
        let mem = r == 6;
        if n >= 0x80 && !mem { if n < 0xC0 { self.a.alui(AND, 1, r8(r), !(1u32 << k) & 255); } else { self.a.alui(OR, 1, r8(r), 1 << k); } return true; }
        if mem { self.a.ld(2, RSI, HL); self.read(); } else { self.a.ld(1, RAX, r8(r)); }
        match n >> 6 {
            0 => { self.turn(k); if self.live & FZ != 0 { self.a.st(1, At(RBX, Z_), RAX); } }
            1 => { self.fixed(FN, N_, 0); self.fixed(FH, H_, 16); self.a.alui(AND, 1, R(RAX), 1 << k); if self.live & FZ != 0 { self.a.st(1, At(RBX, Z_), RAX); } self.fresh = Fresh::Zero; return true; }
            2 => self.a.alui(AND, 1, R(RAX), !(1u32 << k) & 255),
            _ => self.a.alui(OR, 1, R(RAX), 1 << k),
        }
        if mem { self.a.mov(4, RDI, RAX); self.write(); } else { self.a.st(1, r8(r), RAX); }
        true
    }
}
