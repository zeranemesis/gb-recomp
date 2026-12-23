//! The few x86-64 instructions the recompilers need.
pub const RAX: u8 = 0; pub const RCX: u8 = 1; pub const RDX: u8 = 2; pub const RBX: u8 = 3; pub const RSP: u8 = 4; pub const RBP: u8 = 5; pub const RSI: u8 = 6; pub const RDI: u8 = 7;
pub const R8: u8 = 8; pub const R9: u8 = 9; pub const R10: u8 = 10; pub const R12: u8 = 12; pub const R13: u8 = 13; pub const R14: u8 = 14; pub const R15: u8 = 15;

/// Register, `[base + disp]`, or `[base + index << scale + disp]`.
#[derive(Clone, Copy)]
pub enum Rm { R(u8), At(u8, i32), Ix(u8, u8, u8, i32) }
pub use Rm::*;

pub const ADD: u8 = 0; pub const OR: u8 = 1; pub const ADC: u8 = 2; pub const SBB: u8 = 3; pub const AND: u8 = 4; pub const SUB: u8 = 5; pub const XOR: u8 = 6; pub const CMP: u8 = 7;
pub const ROL: u8 = 0; pub const ROR: u8 = 1; pub const RCL: u8 = 2; pub const RCR: u8 = 3; pub const SHL: u8 = 4; pub const SHR: u8 = 5; pub const SAR: u8 = 7;
/// Conditions: overflow, carry, zero, below or equal, sign, less, less or equal. The odd number after each is its opposite.
pub const O: u8 = 0; pub const C: u8 = 2; pub const NC: u8 = 3; pub const Z: u8 = 4; pub const NZ: u8 = 5;

pub struct Asm {
    pub buf: Vec<u8>,
    /// Where `buf` will run.
    pub base: usize,
}

impl Asm {
    pub fn new(base: usize) -> Asm { Asm { buf: Vec::with_capacity(2048), base } }
    pub fn here(&self) -> usize { self.base + self.buf.len() }
    fn b(&mut self, v: u8) { self.buf.push(v); }
    pub fn d(&mut self, v: u32) { self.buf.extend(v.to_le_bytes()); }

    /// Operand size `w` in bytes. `bytes`: a byte register is involved, whose number may need a prefix.
    fn op(&mut self, w: u8, code: &[u8], reg: u8, rm: Rm, bytes: bool) {
        if w == 2 { self.b(0x66); }
        let (x, b) = match rm { R(r) => (0, r), At(b, _) => (0, b), Ix(b, i, ..) => (i, b) };
        let rex = ((w == 8) as u8) << 3 | (reg >> 3) << 2 | (x >> 3) << 1 | b >> 3;
        if rex != 0 || bytes && (reg > 3 || matches!(rm, R(4..))) { self.b(0x40 | rex); }
        self.buf.extend(code);
        let reg = (reg & 7) << 3;
        match rm {
            R(r) => self.b(0xC0 | reg | r & 7),
            At(b, disp) => { self.b(size(b, disp) | reg | b & 7); if b & 7 == 4 { self.b(0x24); } self.disp(b, disp); }
            Ix(b, i, s, disp) => { self.b(size(b, disp) | reg | 4); self.b(s << 6 | (i & 7) << 3 | b & 7); self.disp(b, disp); }
        }
    }
    fn disp(&mut self, b: u8, d: i32) { match size(b, d) { 0 => {} 0x40 => self.b(d as u8), _ => self.d(d as u32) } }

    pub fn mov(&mut self, w: u8, to: u8, from: u8) { self.op(w.max(4), &[0x8B], to, R(from), false); }
    pub fn movi(&mut self, to: u8, v: u32) {
        if v == 0 { return self.alu(XOR, 4, to, R(to)); }
        if to > 7 { self.b(0x41); }
        self.b(0xB8 | to & 7);
        self.d(v);
    }
    pub fn mov64(&mut self, to: u8, v: usize) { self.b(0x48 | to >> 3); self.b(0xB8 | to & 7); self.buf.extend((v as u64).to_le_bytes()); }
    /// Loads `w` bytes, the rest is cleared.
    pub fn ld(&mut self, w: u8, to: u8, from: Rm) { match w { 1 => self.op(4, &[0x0F, 0xB6], to, from, matches!(from, R(_))), 2 => self.op(4, &[0x0F, 0xB7], to, from, false), _ => self.op(w, &[0x8B], to, from, false) } }
    /// Loads `w` bytes, the sign fills 32 bits.
    pub fn lds(&mut self, w: u8, to: u8, from: Rm) { self.op(4, &[0x0F, if w == 1 { 0xBE } else { 0xBF }], to, from, w == 1 && matches!(from, R(_))); }
    /// 32 bits with a sign become 64.
    pub fn movsxd(&mut self, to: u8, from: u8) { self.op(8, &[0x63], to, R(from), false); }
    pub fn st(&mut self, w: u8, to: Rm, from: u8) { self.op(w, &[0x88 | (w > 1) as u8], from, to, w == 1); }
    pub fn sti(&mut self, w: u8, to: Rm, v: u32) { self.op(w, &[0xC6 | (w > 1) as u8], 0, to, w == 1); self.imm(w, v); }
    fn imm(&mut self, w: u8, v: u32) { match w { 1 => self.b(v as u8), 2 => self.buf.extend((v as u16).to_le_bytes()), _ => self.d(v) } }
    pub fn lea(&mut self, w: u8, to: u8, from: Rm) { self.op(w, &[0x8D], to, from, false); }
    pub fn alu(&mut self, op: u8, w: u8, to: u8, from: Rm) { self.op(w, &[op << 3 | 2 | (w > 1) as u8], to, from, w == 1); }
    pub fn alum(&mut self, op: u8, w: u8, to: Rm, from: u8) { self.op(w, &[op << 3 | (w > 1) as u8], from, to, w == 1); }
    pub fn alui(&mut self, op: u8, w: u8, to: Rm, v: u32) {
        if w == 1 { self.op(1, &[0x80], op, to, matches!(to, R(4..))); self.b(v as u8); }
        else if v as i32 >= -128 && (v as i32) < 128 { self.op(w, &[0x83], op, to, false); self.b(v as u8); }
        else { self.op(w, &[0x81], op, to, false); self.imm(w, v); }
    }
    pub fn test(&mut self, w: u8, a: u8, b: u8) { self.op(w, &[0x84 | (w > 1) as u8], b, R(a), w == 1); }
    pub fn testi(&mut self, w: u8, a: Rm, v: u32) { self.op(w, &[0xF6 | (w > 1) as u8], 0, a, w == 1); self.imm(w, v); }
    pub fn sh(&mut self, op: u8, w: u8, to: Rm, n: u8) { self.op(w, &[0xC0 | (w > 1) as u8], op, to, w == 1); self.b(n); }
    /// Shifts by CL.
    pub fn shc(&mut self, op: u8, w: u8, to: Rm) { self.op(w, &[0xD2 | (w > 1) as u8], op, to, w == 1); }
    /// 2 = not, 3 = neg.
    pub fn un(&mut self, op: u8, w: u8, to: Rm) { self.op(w, &[0xF6 | (w > 1) as u8], op, to, w == 1); }
    pub fn imul(&mut self, w: u8, to: u8, from: Rm) { self.op(w, &[0x0F, 0xAF], to, from, false); }
    /// Sets bit `n` of a register; the carry tells what it was.
    pub fn bts(&mut self, to: u8, n: u8) { self.op(4, &[0x0F, 0xAB], n, R(to), false); }
    pub fn set(&mut self, cc: u8, to: Rm) { self.op(1, &[0x0F, 0x90 | cc], 0, to, true); }
    /// Moves if the condition holds.
    pub fn cmov(&mut self, cc: u8, w: u8, to: u8, from: Rm) { self.op(w, &[0x0F, 0x40 | cc], to, from, false); }
    /// AH = sign, zero, 0, half carry, 0, parity, 1, carry.
    pub fn lahf(&mut self) { self.b(0x9F); }
    /// Stores AH; no other operation here can name it.
    pub fn st_ah(&mut self, b: u8, d: i32) { self.b(0x88); self.b(0x80 | 4 << 3 | b); self.d(d as u32); }
    pub fn push(&mut self, r: u8) { if r > 7 { self.b(0x41); } self.b(0x50 | r & 7); }
    pub fn pop(&mut self, r: u8) { if r > 7 { self.b(0x41); } self.b(0x58 | r & 7); }
    pub fn ret(&mut self) { self.b(0xC3); }

    /// Jumps forward: give the result to `land`.
    #[must_use]
    pub fn jcc(&mut self, cc: u8) -> usize { self.b(0x0F); self.b(0x80 | cc); self.d(0); self.buf.len() }
    #[must_use]
    pub fn jmp(&mut self) -> usize { self.b(0xE9); self.d(0); self.buf.len() }
    pub fn land(&mut self, from: usize) { let d = (self.buf.len() - from) as u32; self.buf[from - 4..from].copy_from_slice(&d.to_le_bytes()); }
    fn rel(&mut self, to: usize) { let d = to.wrapping_sub(self.here() + 4); self.d(d as u32); }
    pub fn jcc_to(&mut self, cc: u8, to: usize) { self.b(0x0F); self.b(0x80 | cc); self.rel(to); }
    pub fn jmp_to(&mut self, to: usize) { self.b(0xE9); self.rel(to); }
    pub fn call_to(&mut self, to: usize) { self.b(0xE8); self.rel(to); }
    pub fn jmp_m(&mut self, to: Rm) { self.op(4, &[0xFF], 4, to, false); }
    /// Calls Rust: the stack is aligned, and the callee gets its 32 bytes of room.
    pub fn call_far(&mut self, f: usize) { self.mov64(RAX, f); self.op(4, &[0xFF], 2, R(RAX), false); }
}

/// ModRM mode of a displacement.
fn size(b: u8, d: i32) -> u8 { if d == 0 && b & 7 != 5 { 0 } else if (-128..128).contains(&d) { 0x40 } else { 0x80 } }

#[test]
fn encodings() {
    let mut a = Asm::new(0);
    a.ld(1, RAX, At(RBX, 4)); a.st(2, Ix(R13, RCX, 3, 0x4000), RDI); a.alu(ADC, 1, RDX, R(RSI)); a.alui(CMP, 8, At(R12, 0), 300); a.set(C, At(RBX, 1)); a.mov(8, R12, RAX);
    assert_eq!(a.buf, [0x0F, 0xB6, 0x43, 4, 0x66, 0x41, 0x89, 0xBC, 0xCD, 0, 0x40, 0, 0, 0x40, 0x12, 0xD6, 0x49, 0x81, 0x3C, 0x24, 0x2C, 1, 0, 0, 0x0F, 0x92, 0x43, 1, 0x4C, 0x8B, 0xE0]);
}
