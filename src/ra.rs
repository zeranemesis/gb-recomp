//! RetroAchievements, without the network: the hash of a game, what the server answers, and the conditions of each achievement.
//! The rules follow rcheevos, the official library.

// ---- Hash ----
pub fn md5(d: &[u8]) -> String {
    const TURN: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let sines: [u32; 64] = std::array::from_fn(|i| (((i + 1) as f64).sin().abs() * 4294967296.0) as u32);
    let mut s = [0x6745_2301u32, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476];
    let mut block = |b: &[u8]| {
        let m: [u32; 16] = std::array::from_fn(|k| u32::from_le_bytes([b[k * 4], b[k * 4 + 1], b[k * 4 + 2], b[k * 4 + 3]]));
        let [mut a, mut b, mut c, mut d] = s;
        for i in 0..64 {
            let (f, g) = match i / 16 { 0 => (b & c | !b & d, i), 1 => (d & b | !d & c, (5 * i + 1) % 16), 2 => (b ^ c ^ d, (3 * i + 5) % 16), _ => (c ^ (b | !d), 7 * i % 16) };
            let x = a.wrapping_add(f).wrapping_add(sines[i]).wrapping_add(m[g]).rotate_left(TURN[i / 16][i % 4]);
            (a, d, c, b) = (d, c, b, b.wrapping_add(x));
        }
        for (s, v) in s.iter_mut().zip([a, b, c, d]) { *s = s.wrapping_add(v); }
    };
    let whole = d.chunks_exact(64);
    let mut last = whole.remainder().to_vec();
    whole.for_each(&mut block);
    last.push(0x80);
    while last.len() % 64 != 56 { last.push(0); }
    last.extend((d.len() as u64 * 8).to_le_bytes());
    last.chunks_exact(64).for_each(&mut block);
    s.iter().flat_map(|v| v.to_le_bytes()).map(|b| format!("{b:02x}")).collect()
}

// ---- Answers of the server ----
#[derive(Debug, PartialEq)]
pub enum Json { Null, Bool(bool), Num(f64), Text(String), List(Vec<Json>), Map(Vec<(String, Json)>) }
impl Json {
    pub fn read(t: &str) -> Option<Json> { let mut s = t.trim_start().as_bytes(); value(&mut s, 0) }
    /// `Null` when it is not there.
    pub fn at(&self, name: &str) -> &Json { if let Json::Map(m) = self { m.iter().find(|f| f.0 == name).map_or(&Json::Null, |f| &f.1) } else { &Json::Null } }
    pub fn text(&self) -> &str { if let Json::Text(t) = self { t } else { "" } }
    pub fn num(&self) -> u32 { match self { Json::Num(n) => *n as u32, Json::Text(t) => t.parse().unwrap_or(0), _ => 0 } }
    pub fn list(&self) -> &[Json] { if let Json::List(l) = self { l } else { &[] } }
}
fn blank(s: &mut &[u8]) { *s = s.trim_ascii_start(); }
fn eat(s: &mut &[u8], c: u8) -> Option<()> { blank(s); *s = s.strip_prefix(&[c])?; blank(s); Some(()) }
fn value(s: &mut &[u8], deep: u32) -> Option<Json> {
    if deep > 32 { return None; }
    blank(s);
    for (word, v) in [("null", Json::Null), ("true", Json::Bool(true)), ("false", Json::Bool(false))] { if let Some(r) = s.strip_prefix(word.as_bytes()) { *s = r; return Some(v); } }
    match s.first()? {
        b'"' => string(s).map(Json::Text),
        b'[' => {
            eat(s, b'[')?;
            let mut l = vec![];
            while s.first()? != &b']' { l.push(value(s, deep + 1)?); if eat(s, b',').is_none() { break; } }
            eat(s, b']')?;
            Some(Json::List(l))
        }
        b'{' => {
            eat(s, b'{')?;
            let mut m = vec![];
            while s.first()? != &b'}' { let k = string(s)?; eat(s, b':')?; m.push((k, value(s, deep + 1)?)); if eat(s, b',').is_none() { break; } }
            eat(s, b'}')?;
            Some(Json::Map(m))
        }
        _ => {
            let n = s.iter().take_while(|c| matches!(c, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E')).count();
            let v = std::str::from_utf8(&s[..n]).ok()?.parse().ok()?;
            *s = &s[n..];
            Some(Json::Num(v))
        }
    }
}
fn string(s: &mut &[u8]) -> Option<String> {
    *s = s.strip_prefix(b"\"")?;
    let mut out = vec![];
    loop {
        let (&c, rest) = s.split_first()?;
        *s = rest;
        if c == b'"' { return Some(String::from_utf8_lossy(&out).into_owned()); }
        if c != b'\\' { out.push(c); continue; }
        let (&c, rest) = s.split_first()?;
        *s = rest;
        match c {
            b'n' | b'r' | b't' => out.push(b' '),
            b'b' | b'f' => {}
            b'u' => {
                let mut half = || { let v = u16::from_str_radix(std::str::from_utf8(s.get(..4)?).ok()?, 16).ok()?; *s = &s[4..]; Some(v) };
                let mut v = vec![half()?];
                if (0xD800..0xDC00).contains(&v[0]) && s.starts_with(b"\\u") { *s = &s[2..]; let v2 = u16::from_str_radix(std::str::from_utf8(s.get(..4)?).ok()?, 16).ok()?; *s = &s[4..]; v.push(v2); }
                out.extend(String::from_utf16_lossy(&v).bytes());
            }
            c => out.push(c),
        }
    }
}

// ---- Values ----
#[derive(Clone, Copy, PartialEq, Debug)]
enum Val { Int(u32), Real(f32) }
use Val::{Int, Real};
impl Val {
    fn int(self) -> u32 { match self { Int(v) => v, Real(f) => f as i64 as u32 } }
    fn real(self) -> f32 { match self { Int(v) => v as f32, Real(f) => f } }
    fn like(self, o: Val) -> Val { match o { Int(_) => Int(self.int()), Real(_) => Real(self.real()) } }
}
/// How a condition looks at a value: as it is, a picture ago, before it last changed, as decimal digits, or with its bits inverted.
#[derive(Clone, Copy, PartialEq, Debug)]
enum How { Const(Val), Now, Delta, Prior, Digits, Inverted(u32) }
#[derive(Clone, Copy, Debug)]
struct Operand { how: How, at: usize }
#[derive(Debug)]
enum From {
    Memory { at: u32, size: u8 },
    /// Where another value points.
    Far { to: Operand, more: u32, size: u8 },
    /// `+ - * / % & ^`, or in a chain: `a` adds, `s` takes away, `l` adds the last one, which gives its type.
    Mix { a: Operand, op: u8, b: Operand },
}
#[derive(Debug)]
struct Ref { from: From, now: Val, prior: Val, changed: bool }

fn seen(size: u8, at: u32, mem: &impl Fn(u32) -> u8) -> Val {
    let le = |n: u32| (0..n).rev().fold(0, |v, k| v << 8 | mem(at.wrapping_add(k)) as u32);
    let be = |n: u32| (0..n).fold(0, |v, k| v << 8 | mem(at.wrapping_add(k)) as u32);
    Int(match size {
        b'H' => le(1), b' ' => le(2), b'W' => le(3), b'X' => le(4), b'I' => be(2), b'J' => be(3), b'G' => be(4),
        b'L' => le(1) & 15, b'U' => le(1) >> 4, b'K' => le(1).count_ones(), b'M'..=b'T' => le(1) >> (size - b'M') & 1,
        b'f' => return Real(f32::from_bits(le(4))), _ => return Real(f32::from_bits(be(4))),
    })
}
fn mask(size: u8) -> u32 { match size { b'H' => 0xFF, b' ' | b'I' => 0xFFFF, b'W' | b'J' => 0xFF_FFFF, b'L' | b'U' | b'K' => 15, b'M'..=b'T' => 1, _ => !0 } }
fn mix(a: Val, op: u8, b: Val) -> Val {
    match op {
        b'a' => return mix(a, b'+', b.like(a)),
        b's' => return mix(a, b'-', b.like(a)),
        b'l' => return mix(a, b'+', b).like(b),
        b'&' => return Int(a.int() & b.int()),
        b'^' => return Int(a.int() ^ b.int()),
        _ => {}
    }
    if let (Int(a), Int(b)) = (a, b) {
        return Int(match op { b'+' => a.wrapping_add(b), b'-' => a.wrapping_sub(b), b'*' => a.wrapping_mul(b), b'/' => a.checked_div(b).unwrap_or(0), _ => a.checked_rem(b).unwrap_or(0) });
    }
    let (a, b) = (a.real(), b.real());
    match op { b'+' => Real(a + b), b'-' => Real(a - b), b'*' => Real(a * b), _ if b == 0.0 => Int(0), b'/' => Real(a / b), _ => Real(a % b) }
}
fn get(refs: &[Ref], o: Operand) -> Val {
    if let How::Const(v) = o.how { return v; }
    let r = &refs[o.at];
    match o.how {
        How::Delta if r.changed => r.prior,
        How::Prior => r.prior,
        How::Digits => { let v = r.now.int(); Int((0..8).rev().fold(0u32, |s, k| s.wrapping_mul(10).wrapping_add(v >> (k * 4) & 15))) }
        How::Inverted(m) => Int(!r.now.int() & m),
        _ => r.now,
    }
}

// ---- Conditions ----
/// `flag` as written, or 0; `need`: how many times it must be true; `<=` is `l`, `>=` is `g`, `!=` is `!`.
#[derive(Debug)]
struct Condition { flag: u8, a: Operand, op: u8, b: Operand, need: u32, hits: u32 }
/// Those that pause come first: `pauses` of them.
#[derive(Debug)]
struct Group { list: Vec<Condition>, pauses: usize }

#[derive(PartialEq, Debug, Clone, Copy)]
enum State { Waiting, Active, Done }
/// The conditions of an achievement. The first group and one of the others must be true together.
#[derive(Debug)]
pub struct Trigger {
    refs: Vec<Ref>, groups: Vec<Group>, state: State, has_hits: bool,
    /// How far the player is, and out of how much.
    pub measured: Option<(u32, u32)>,
}

#[derive(Default)]
struct Parser { refs: Vec<Ref>, far: Option<Operand>, chain: Option<Operand>, kept: Option<Operand> }
/// Digits of base `base` at the start of `s`, as a number no larger than 32 bits.
fn number(s: &mut &[u8], base: u32) -> Option<u32> {
    let n = s.iter().take_while(|c| (**c as char).is_digit(base)).count();
    let v = s[..n].iter().fold(0u64, |v, &c| (v * base as u64 + (c as char).to_digit(base).unwrap_or(0) as u64).min(u32::MAX as u64));
    *s = &s[n..];
    (n > 0).then_some(v as u32)
}
impl Parser {
    fn new_ref(&mut self, from: From) -> Operand { self.refs.push(Ref { from, now: Int(0), prior: Int(0), changed: false }); Operand { how: How::Now, at: self.refs.len() - 1 } }
    fn operand(&mut self, s: &mut &[u8]) -> Option<Operand> {
        let fixed = |v| Some(Operand { how: How::Const(v), at: 0 });
        let second = s.get(1).copied().unwrap_or(0);
        match s.first()? {
            b'h' | b'H' => { *s = &s[1..]; return fixed(Int(number(s, 16)?)); }
            b'{' => { *s = s.strip_prefix(b"{recall}")?; return self.kept; }
            b'0'..=b'9' if second | 32 != b'x' => return fixed(Int(number(s, 10)?)),
            c @ (b'v' | b'V' | b'+' | b'-' | b'f' | b'F') if !second.is_ascii_alphabetic() => {
                let real = c | 32 == b'f';
                if c.is_ascii_alphabetic() { *s = &s[1..]; }
                let minus = s.first() == Some(&b'-');
                if minus || s.first() == Some(&b'+') { *s = &s[1..]; }
                let v = number(s, 10)?.min(i32::MAX as u32);
                if real && s.first() == Some(&b'.') {
                    let n = 1 + s[1..].iter().take_while(|c| c.is_ascii_digit()).count();
                    let part: f32 = std::str::from_utf8(&[b"0", &s[..n]].concat()).ok()?.parse().ok()?;
                    *s = &s[n..];
                    let v = v as f32 + part;
                    return fixed(Real(if minus { -v } else { v }));
                }
                return fixed(Int(if minus { v.wrapping_neg() } else { v }));
            }
            _ => {}
        }
        let how = match s[0] | 32 { b'd' => How::Delta, b'p' => How::Prior, b'b' => How::Digits, _ if s[0] == b'~' => How::Inverted(0), _ => How::Now };
        if how != How::Now { *s = &s[1..]; }
        let size = if s.first()? | 32 == b'f' {
            // shortcut: floating numbers of other machines are refused, to be added if a game of these consoles uses them.
            let z = match s.get(1)? | 32 { b'f' => b'f', b'b' => b'b', _ => return None };
            *s = &s[2..];
            z
        } else {
            if s[0] != b'0' || s.get(1)? | 32 != b'x' { return None; }
            *s = &s[2..];
            let c = s.first()?.to_ascii_uppercase();
            if c.is_ascii_hexdigit() { b' ' } else { *s = &s[1..]; if !b" HXMNOPQRSTLUKWGIJ".contains(&c) { return None; } c }
        };
        let at = number(s, 16)?;
        let o = match self.far { Some(to) => self.new_ref(From::Far { to, more: at, size }), None => self.new_ref(From::Memory { at, size }) };
        Some(Operand { how: if how == How::Inverted(0) { How::Inverted(mask(size)) } else { how }, ..o })
    }
    /// The next value of a chain. The past of a sum is the sum of the past ones.
    fn chained(&mut self, a: Operand, op: u8, b: Operand) -> Operand {
        let same = a.how == b.how && matches!(a.how, How::Delta | How::Prior);
        let now = |o: Operand| if same { Operand { how: How::Now, ..o } } else { o };
        let o = self.new_ref(From::Mix { a: now(a), op, b: now(b) });
        if same { Operand { how: a.how, ..o } } else { o }
    }
    /// One condition; none when it only prepares the next one.
    fn condition(&mut self, s: &mut &[u8]) -> Option<Option<Condition>> {
        let flag = if s.get(1) == Some(&b':') { let f = s[0].to_ascii_uppercase(); *s = &s[2..]; f } else { 0 };
        if !b"\0PRABCDNOMQITKZG".contains(&flag) { return None; }
        let prepares = matches!(flag, b'A' | b'B' | b'I' | b'K');
        let a = self.operand(s)?;
        let one = Operand { how: How::Const(Int(1)), at: 0 };
        let (mut op, mut b, mut need) = (0, one, 0);
        if !matches!(s.first(), None | Some(b'_' | b'S' | b's')) {
            let (c, next) = (s[0], s.get(1).copied());
            *s = &s[1..];
            op = match (c, next) { (b'!', Some(b'=')) => b'!', (b'<', Some(b'=')) => b'l', (b'>', Some(b'=')) => b'g', (b'=' | b'<' | b'>' | b'*' | b'/' | b'&' | b'^' | b'%' | b'+' | b'-', _) => c, _ => return None };
            if next == Some(b'=') { *s = &s[1..]; }
            b = self.operand(s)?;
            if let Some(end @ (b'.' | b'(')) = s.first().copied() {
                *s = &s[1..];
                need = number(s, 10)?;
                *s = s.strip_prefix(if end == b'.' { b"." } else { b")" })?;
            }
        }
        let compares = matches!(op, b'=' | b'!' | b'<' | b'>' | b'l' | b'g');
        if !prepares {
            if !compares { return None; }
            let a = match self.chain.take() { Some(c) => self.chained(c, b'l', a), None => a };
            self.far = None;
            return Some(Some(Condition { flag: if flag == b'G' { b'M' } else { flag }, a, op, b, need, hits: 0 }));
        }
        // Old achievements still have a comparison there: it means nothing.
        let v = if op == 0 || compares { a } else { self.new_ref(From::Mix { a, op, b }) };
        match flag {
            b'I' => { self.far = Some(v); return Some(None); }
            b'K' => { let v = match self.chain.take() { Some(c) => self.chained(c, b'l', v), None => v }; self.kept = Some(v); }
            _ => self.chain = Some(match (self.chain, flag) {
                (None, b'A') => v,
                (None, _) => self.new_ref(From::Mix { a: Operand { how: How::Const(Int(0)), at: 0 }, op: b'-', b: v }),
                (Some(c), f) => self.chained(c, if f == b'A' { b'a' } else { b's' }, v),
            }),
        }
        self.far = None;
        Some(None)
    }
}

/// What goes from a condition to the next one of its group, and to the whole.
struct Run { and: bool, or: bool, clear: bool, add: i32, reset: bool, has_hits: bool }
impl Run {
    fn once(&mut self, c: &mut Condition, refs: &[Ref]) -> bool {
        let (a, b) = (get(refs, c.a), get(refs, c.b));
        let order = if let (Int(a), Int(b)) = (a, b) { a.partial_cmp(&b) } else { a.real().partial_cmp(&b.real()) };
        let mut ok = match (order, c.op) { (None, op) => op == b'!', (Some(o), b'=') => o.is_eq(), (Some(o), b'!') => o.is_ne(), (Some(o), b'<') => o.is_lt(), (Some(o), b'l') => o.is_le(), (Some(o), b'>') => o.is_gt(), (Some(o), _) => o.is_ge() };
        if self.clear { c.hits = 0; ok = false; } else {
            ok = ok && self.and || self.or;
            if ok {
                self.has_hits = true;
                if c.need == 0 { c.hits = c.hits.saturating_add(1); } else if c.hits < c.need { c.hits += 1; ok = c.hits == c.need; }
            } else if c.hits > 0 { self.has_hits = true; ok = c.hits == c.need; }
        }
        (self.and, self.or) = (true, false);
        ok
    }
    fn total(&mut self, c: &Condition) -> u32 { if c.need == 0 { self.add = 0; c.hits } else { (c.hits as i32).saturating_add(std::mem::take(&mut self.add)).max(0) as u32 } }
    fn whole(&mut self, c: &mut Condition, refs: &[Ref]) -> bool {
        let mut ok = self.once(c, refs);
        if self.add != 0 && c.need != 0 { ok = self.total(c) >= c.need; }
        self.clear = false;
        ok
    }
    /// Whether the group is true, or paused.
    fn group(&mut self, g: &mut Group, refs: &[Ref], measured: &mut Option<(u32, u32)>) -> (bool, bool) {
        (self.and, self.or, self.clear, self.add) = (true, false, false, 0);
        let mut truth = true;
        for (k, c) in g.list.iter_mut().enumerate() {
            debug_assert!(c.flag != b'P' || k < g.pauses);
            match c.flag {
                b'P' => if self.whole(c, refs) { return (false, true); } else if c.need == 0 { c.hits = 0; },
                b'R' => if self.whole(c, refs) { self.reset = true; return (false, false); },
                b'C' | b'D' => { self.once(c, refs); let n = c.hits as i32; self.add = self.add.saturating_add(if c.flag == b'C' { n } else { -n }); self.clear = false; }
                b'Z' => self.clear = self.once(c, refs),
                b'N' => self.and = self.once(c, refs),
                b'O' => self.or = self.once(c, refs),
                b'M' => {
                    if c.need == 0 { truth &= self.whole(c, refs); *measured = Some((get(refs, c.a).int(), get(refs, c.b).int())); }
                    else { self.once(c, refs); let n = self.total(c); truth &= n >= c.need; self.clear = false; *measured = Some((n, c.need)); }
                }
                _ => truth &= self.whole(c, refs),
            }
        }
        (truth, false)
    }
}

impl Trigger {
    pub fn read(t: &str) -> Option<Trigger> {
        let mut s = t.as_bytes();
        let mut p = Parser::default();
        let mut groups = vec![];
        loop {
            // Conditions that go together, with what they end on: pauses first, then what resets, then the others.
            let (mut chains, mut chain): (Vec<(u8, Vec<Condition>)>, Vec<Condition>) = (vec![], vec![]);
            (p.far, p.chain, p.kept) = (None, None, None);
            // A trigger may start with its second group.
            if !matches!(s.first(), None | Some(b'S' | b's')) {
                loop {
                    if let Some(c) = p.condition(&mut s)? {
                        let rank = match c.flag { b'C' | b'D' | b'Z' | b'N' | b'O' => 3, b'P' => 0, b'R' => 1, _ => 2 };
                        chain.push(c);
                        if rank < 3 { chains.push((rank, std::mem::take(&mut chain))); }
                    }
                    match s.strip_prefix(b"_") { Some(r) => s = r, None => break }
                }
            }
            chains.sort_by_key(|c| c.0);
            let pauses = chains.iter().filter(|c| c.0 == 0).map(|c| c.1.len()).sum();
            groups.push(Group { list: chains.into_iter().flat_map(|c| c.1).collect(), pauses });
            match s.first() { None => break, Some(b'S' | b's') => s = &s[1..], _ => return None }
        }
        if groups.iter().all(|g| g.list.is_empty()) { return None; }
        Some(Trigger { refs: p.refs, groups, state: State::Waiting, has_hits: false, measured: None })
    }
    /// After a jump in time: counts start again, and what is already true does not count.
    pub fn restart(&mut self) { if self.state != State::Done { self.forget(); self.state = State::Waiting; self.has_hits = false; } }
    pub fn stop(&mut self) { self.state = State::Done; }
    fn forget(&mut self) { for c in self.groups.iter_mut().flat_map(|g| &mut g.list) { c.hits = 0; } }
    /// Once for each picture; true the only time it is won.
    pub fn frame(&mut self, mem: &impl Fn(u32) -> u8) -> bool {
        if self.state == State::Done { return false; }
        for k in 0..self.refs.len() {
            let v = match self.refs[k].from {
                From::Memory { at, size } => seen(size, at, mem),
                From::Far { to, more, size } => seen(size, get(&self.refs, to).int().wrapping_add(more), mem),
                From::Mix { a, op, b } => mix(get(&self.refs, a), op, get(&self.refs, b)),
            };
            let r = &mut self.refs[k];
            r.changed = r.now != v;
            if r.changed { r.prior = std::mem::replace(&mut r.now, v); }
        }
        let mut run = Run { and: true, or: false, clear: false, add: 0, reset: false, has_hits: false };
        let mut measured = None;
        let (refs, groups) = (&self.refs, &mut self.groups);
        let (mut won, _) = run.group(&mut groups[0], refs, &mut measured);
        if groups.len() > 1 { let mut any = false; for g in &mut groups[1..] { any |= run.group(g, refs, &mut measured).0; } won &= any; }
        if measured.is_some() { self.measured = measured; }
        if run.reset {
            self.forget();
            if std::mem::take(&mut self.has_hits) { return false; }
        } else if won {
            if self.state == State::Waiting { self.restart(); return false; }
            self.state = State::Done;
            return true;
        }
        self.has_hits = run.has_hits && !run.reset;
        self.state = State::Active;
        false
    }
}

// ---- Achievements of a game ----
/// `badge`: its picture, as `art` looks for it.
pub struct Trophy { pub id: u32, pub title: String, pub text: String, pub points: u32, pub badge: String, pub got: bool, pub trigger: Option<Trigger> }
#[derive(Default)]
pub struct Book { pub game: u32, pub title: String, pub icon: String, pub list: Vec<Trophy> }
/// Above: notices of the server made to look like achievements, such as "unknown emulator".
const NOTICES: u32 = 101_000_000;
impl Book {
    /// From the game data, then the start of the session.
    pub fn read(patch: &Json, session: &Json) -> Book {
        let p = patch.at("PatchData");
        let got: Vec<u32> = ["Unlocks", "HardcoreUnlocks"].iter().flat_map(|n| session.at(n).list()).map(|u| u.at("ID").num()).collect();
        // Flag 3: published.
        let list = p.at("Achievements").list().iter().filter(|a| a.at("Flags").num() == 3 && a.at("ID").num() < NOTICES).map(|a| {
            let id = a.at("ID").num();
            let mut trigger = Trigger::read(a.at("MemAddr").text());
            let got = got.contains(&id);
            if let (true, Some(t)) = (got, &mut trigger) { t.stop(); }
            Trophy { id, title: a.at("Title").text().into(), text: a.at("Description").text().into(), points: a.at("Points").num(), badge: format!("Badge/{}", a.at("BadgeName").text()), got, trigger }
        }).collect();
        let icon = p.at("ImageIcon").text().trim_start_matches('/').trim_end_matches(".png").into();
        Book { game: p.at("ID").num(), title: p.at("Title").text().into(), icon, list }
    }
    pub fn got(&self) -> usize { self.list.iter().filter(|t| t.got).count() }
    /// Those won by this picture.
    pub fn frame(&mut self, mem: impl Fn(u32) -> u8) -> Vec<usize> {
        let won: Vec<usize> = self.list.iter_mut().enumerate().filter_map(|(k, t)| t.trigger.as_mut()?.frame(&mem).then_some(k)).collect();
        for &k in &won { self.list[k].got = true; }
        won
    }
    pub fn restart(&mut self) { for t in self.list.iter_mut().filter_map(|t| t.trigger.as_mut()) { t.restart(); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Plays pictures one after the other: the bytes at 0, 1... of each; which ones win.
    fn play(t: &str, pictures: &[&[u8]]) -> Vec<usize> {
        let mut t = Trigger::read(t).unwrap_or_else(|| panic!("{t}"));
        pictures.iter().enumerate().filter_map(|(k, p)| t.frame(&|at| p.get(at as usize).copied().unwrap_or(0)).then_some(k)).collect()
    }
    #[test]
    fn hashes() {
        assert_eq!(md5(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(md5(&b"1234567890".repeat(8)), "57edf4a22be3c955ac49da2e2107b67a");
    }
    #[test]
    fn answers() {
        let j = Json::read(r#" {"Success":true, "PatchData":{"ID":7,"Title":"Jeu","ImageIcon":"/Images/000001.png","Achievements":[
            {"ID":1,"Title":"Caf\u00e9 \"1\"","Description":"d","Points":5,"BadgeName":"00001","Flags":3,"MemAddr":"0xH0000=1"},
            {"ID":2,"Title":"t","Points":5,"Flags":5,"MemAddr":"0xH0000=1"},{"ID":101000001,"Title":"t","Flags":3,"MemAddr":"1=1"}]},"x":[-1.5e1,null,[]]} "#).unwrap();
        let s = Json::read(r#"{"Unlocks":[{"ID":1,"When":5}]}"#).unwrap();
        let b = Book::read(&j, &s);
        assert_eq!((b.game, b.list.len(), b.got(), b.list[0].title.as_str()), (7, 1, 1, "Café \"1\""));
        assert_eq!((b.title.as_str(), b.icon.as_str(), b.list[0].badge.as_str()), ("Jeu", "Images/000001", "Badge/00001"));
        assert_eq!(j.at("x").list()[0], Json::Num(-15.0));
        for bad in ["", "{", "[1,", "\"\\u12", "{\"a\"}", &"[".repeat(99)] { assert_eq!(Json::read(bad), None, "{bad}"); }
    }
    #[test]
    fn conditions() {
        // Already true when it starts: it must first be false.
        assert_eq!(play("0xH0000=1", &[&[1], &[1], &[0], &[1], &[1]]), [3]);
        // The past, and the bits.
        assert_eq!(play("d0xH0000=1_0xH0000=2", &[&[0], &[1], &[1], &[2]]), [3]);
        assert_eq!(play("p0xH0000=1_0xH0000=2", &[&[0], &[1], &[2]]), [2]);
        assert_eq!(play("0xN0000=1_0xU0000=3_~0xL0000=13", &[&[0], &[0x32]]), [1]);
        assert_eq!(play("0x 0000=h201_b0xH0002=42_0xW0000>=v1", &[&[0], &[1, 2, 0x42]]), [1]);
        assert_eq!(play("0xI0000=513", &[&[0], &[2, 1]]), [1]);
        // Counts, resets, pauses.
        assert_eq!(play("0xH0000=1.3.", &[&[1], &[0], &[1], &[1]]), [3]);
        assert_eq!(play("0xH0000=1(3)_R:0xH0001=1", &[&[1], &[1], &[0, 1], &[1], &[1], &[1]]), [5]);
        assert_eq!(play("0xH0000=1.3._P:0xH0001=1", &[&[1], &[1, 1], &[1], &[1]]), [3]);
        assert_eq!(play("Z:0xH0001=1_0xH0000=1.2.", &[&[1], &[0, 1], &[1], &[1]]), [3]);
        // One and the other, one or the other.
        assert_eq!(play("N:0xH0000=1_0xH0001=1.2.", &[&[1], &[1, 1], &[0, 1], &[1, 1]]), [3]);
        assert_eq!(play("O:0xH0000=1_0xH0001=1.2.", &[&[1], &[0, 1]]), [1]);
        assert_eq!(play("C:0xH0000=1_0xH0001=1.3.", &[&[1], &[1, 1], &[0]]), [1]);
        // Sums, differences, where another value points.
        assert_eq!(play("A:0xH0000_B:0xH0001_0xH0002=5", &[&[0], &[4, 1, 2]]), [1]);
        assert_eq!(play("A:0xH0000*2_0=8", &[&[0], &[4]]), [1]);
        assert_eq!(play("I:0xH0000_0xH0002=9", &[&[0], &[1, 0, 0, 9]]), [1]);
        assert_eq!(play("K:0xH0000&15_0xH0001={recall}", &[&[1], &[0x32, 2]]), [1]);
        // One of the groups with the first.
        assert_eq!(play("0xH0000=1S0xH0001=1S0xH0002=1", &[&[1], &[0, 1], &[1, 0, 1]]), [2]);
        assert_eq!(play("fF0000=f1.5", &[&[0], &[0, 0, 0xC0, 0x3F]]), [1]);
        for bad in ["", "0xH", "0xH0000", "0xH0000=", "X:0xH0000=1", "0xH0000=1.2", "0xH0000=1_", "0xH0000=1é"] { assert!(Trigger::read(bad).is_none(), "{bad}"); }
        let mut t = Trigger::read("M:0xH0000=1.4.").unwrap();
        for _ in 0..3 { t.frame(&|_| 1); }
        assert_eq!(t.measured, Some((3, 4)));
        t.restart();
        assert!(!t.frame(&|_| 1) && t.measured == Some((1, 4)));
    }
}
