//! RetroAchievements over the network, on a thread of its own: the game never waits for the server.
//! Only the "softcore" mode is claimed: saved states and going back in time are allowed there.
use crate::{console::Console, png, ra::{md5, Book, Json}, ui::{Badges, Config, Toast, Waiting}, zip::Entry};
use std::{collections::VecDeque, ffi::c_void, ptr::null, sync::mpsc::{channel, Receiver, Sender}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

const HOST: &str = "retroachievements.org";
const MODS: &str = "gamebanana.com";
const IMAGES: &str = "media.retroachievements.org";
/// Who asks, honestly: the server refuses or limits programs it does not know.
const AGENT: &str = concat!("gb-recomp/", env!("CARGO_PKG_VERSION"));

type Ptr = *const c_void;
#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(agent: *const u16, access: u32, proxy: Ptr, bypass: Ptr, flags: u32) -> Ptr;
    fn WinHttpSetTimeouts(h: Ptr, find: i32, connect: i32, send: i32, receive: i32) -> i32;
    fn WinHttpConnect(s: Ptr, host: *const u16, port: u16, zero: u32) -> Ptr;
    fn WinHttpOpenRequest(c: Ptr, verb: *const u16, path: *const u16, version: Ptr, from: Ptr, types: Ptr, flags: u32) -> Ptr;
    fn WinHttpSendRequest(r: Ptr, headers: *const u16, len: u32, body: *const u8, n: u32, total: u32, context: usize) -> i32;
    fn WinHttpReceiveResponse(r: Ptr, zero: Ptr) -> i32;
    fn WinHttpReadData(r: Ptr, to: *mut u8, n: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(h: Ptr) -> i32;
}
struct Handle(Ptr);
impl Drop for Handle { fn drop(&mut self) { if !self.0.is_null() { unsafe { WinHttpCloseHandle(self.0); } } } }
/// What a server answers, always over TLS: posts `body`, or only reads.
fn ask(host: &str, path: &str, body: Option<&str>) -> Option<Vec<u8>> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let some = |h: Ptr| (!h.is_null()).then_some(Handle(h));
    let (agent, host, path, verb) = (wide(AGENT), wide(host), wide(path), wide(if body.is_some() { "POST" } else { "GET" }));
    let headers = wide("Content-Type: application/x-www-form-urlencoded");
    let body = body.unwrap_or("").as_bytes();
    unsafe {
        // Proxy found by Windows; port and flag of HTTPS.
        let s = some(WinHttpOpen(agent.as_ptr(), 4, null(), null(), 0))?;
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 10_000, 20_000);
        let c = some(WinHttpConnect(s.0, host.as_ptr(), 443, 0))?;
        let r = some(WinHttpOpenRequest(c.0, verb.as_ptr(), path.as_ptr(), null(), null(), null(), 0x0080_0000))?;
        if WinHttpSendRequest(r.0, headers.as_ptr(), u32::MAX, body.as_ptr(), body.len() as u32, body.len() as u32, 0) == 0 || WinHttpReceiveResponse(r.0, null()) == 0 { return None; }
        let (mut all, mut part) = (vec![], [0; 16384]);
        loop {
            let mut n = 0;
            if WinHttpReadData(r.0, part.as_mut_ptr(), part.len() as u32, &mut n) == 0 || all.len() > 32 << 20 { return None; }
            if n == 0 { return Some(all); }
            all.extend_from_slice(&part[..n as usize]);
        }
    }
}
/// A page of GameBanana.
pub fn mods(path: &str) -> Option<Vec<u8>> { ask(MODS, path, None) }
/// A request to the server; what it refuses says why.
fn request(fields: &[(&str, &str)]) -> Result<Json, String> {
    let code = |t: &str| t.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    let body = fields.iter().map(|(k, v)| format!("{k}={}", code(v))).collect::<Vec<_>>().join("&");
    let answer = ask(HOST, "/dorequest.php", Some(&body)).ok_or("SERVEUR INJOIGNABLE")?;
    let j = Json::read(&String::from_utf8_lossy(&answer)).ok_or("REPONSE ILLISIBLE")?;
    if j.at("Success") == &Json::Bool(true) { return Ok(j); }
    Err(match j.at("Error").text() { "" => "REFUSE PAR LE SERVEUR".into(), e => e.into() })
}

enum Job {
    Login(String, String),
    /// `turn` tells the answer of this game from the one before.
    Open { turn: u32, user: String, token: String, game: Entry },
    Award(Waiting, String),
    Badge(String),
    Ping { user: String, token: String, game: u32, hash: String },
}
enum News { Login(Result<(String, String), String>), Open(u32, Result<(Book, String), String>), Awarded(Waiting), Badge(String, Option<(usize, Vec<u32>)>) }

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }
fn open(user: &str, token: &str, game: &Entry) -> Result<(Book, String), String> {
    let hash = md5(&game.read()?);
    let game = request(&[("r", "gameid"), ("m", &hash)])?.at("GameID").num();
    if game == 0 { return Err("JEU SANS SUCCES CONNUS".into()); }
    let game = game.to_string();
    let who = [("u", user), ("t", token), ("g", &game)];
    let patch = request(&[&[("r", "patch")][..], &who].concat())?;
    let session = request(&[&[("r", "startsession")][..], &who, &[("h", "0"), ("m", &hash)]].concat())?;
    Ok((Book::read(&patch, &session), hash))
}
fn work(jobs: Receiver<Job>, news: Sender<News>) {
    for job in jobs {
        let n = match job {
            Job::Login(user, pass) => News::Login(request(&[("r", "login2"), ("u", &user), ("p", &pass)]).map(|j| (if j.at("User").text().is_empty() { user } else { j.at("User").text().into() }, j.at("Token").text().into()))),
            Job::Open { turn, user, token, game } => News::Open(turn, open(&user, &token, &game)),
            Job::Award(w, token) => {
                let (id, late) = (w.id.to_string(), now().saturating_sub(w.when).to_string());
                let mut f = vec![("r", "awardachievement"), ("u", &w.user), ("t", &token), ("a", &id), ("h", "0"), ("m", &w.hash)];
                let mut proof = format!("{id}{}0", w.user);
                if late != "0" { f.push(("o", &late)); proof += &format!("{id}{late}"); }
                let proof = md5(proof.as_bytes());
                f.push(("v", &proof));
                // Kept for later unless the server has it.
                match request(&f) { Err(e) if !e.starts_with("User already has") => continue, _ => News::Awarded(w) }
            }
            Job::Badge(name) => { let p = ask(IMAGES, &format!("/Badge/{name}.png"), None).and_then(|d| png::read(&d)).map(|(w, _, d)| (w, d)); News::Badge(name, p) }
            Job::Ping { user, token, game, hash } => { let _ = request(&[("r", "ping"), ("u", &user), ("t", &token), ("g", &game.to_string()), ("h", "0"), ("x", &hash)]); continue; }
        };
        if news.send(n).is_err() { return; }
    }
}

pub struct Ra { to: Sender<Job>, from: Receiver<News>, turn: u32, hash: String, pub book: Book, pub badges: Badges, pub toasts: VecDeque<Toast>, beat: Instant }
impl Ra {
    pub fn start() -> Ra {
        let ((to, jobs), (news, from)) = (channel(), channel());
        std::thread::spawn(move || work(jobs, news));
        Ra { to, from, turn: 0, hash: String::new(), book: Book::default(), badges: Badges::new(), toasts: VecDeque::new(), beat: Instant::now() }
    }
    fn send(&self, j: Job) { let _ = self.to.send(j); }
    /// A game starts.
    pub fn open(&mut self, cfg: &Config, game: &Entry) {
        self.close();
        if !cfg.token.is_empty() { self.send(Job::Open { turn: self.turn, user: cfg.user.clone(), token: cfg.token.clone(), game: game.clone() }); self.retry(cfg); }
    }
    pub fn close(&mut self) { self.turn += 1; self.book = Book::default(); self.toasts.clear(); }
    fn retry(&mut self, cfg: &Config) { self.beat = Instant::now(); for w in cfg.waiting.iter().filter(|w| w.user == cfg.user) { self.send(Job::Award(w.clone(), cfg.token.clone())); } }
    /// The picture of an achievement is needed.
    pub fn badge(&mut self, name: &str) {
        if self.badges.contains_key(name) || name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric()) { return; }
        self.badges.insert(name.into(), None);
        self.send(Job::Badge(name.into()));
    }
    /// Once for each picture shown: what the player asks, and what came back. Something to say, now and then.
    /// `game`: the one being played, for a player who connects in the middle of it.
    pub fn poll(&mut self, cfg: &mut Config, game: Option<&Entry>) -> Option<String> {
        if let Some((user, pass)) = cfg.ask.take() { self.send(Job::Login(user, pass)); }
        if cfg.token.is_empty() && self.book.game != 0 { self.close(); }
        // Every two minutes: still playing, and what the server missed.
        if self.book.game != 0 && self.beat.elapsed() > Duration::from_secs(120) {
            self.send(Job::Ping { user: cfg.user.clone(), token: cfg.token.clone(), game: self.book.game, hash: self.hash.clone() });
            self.retry(cfg);
        }
        let mut say = None;
        while let Ok(n) = self.from.try_recv() {
            match n {
                News::Login(Ok((user, token))) => { (cfg.user, cfg.token, cfg.said) = (user, token, "CONNECTE".into()); if let Some(g) = game { self.open(cfg, g); } }
                News::Login(Err(why)) => cfg.said = why,
                News::Open(turn, r) if turn == self.turn => match r {
                    Ok((book, hash)) => { say = Some(format!("RETROACHIEVEMENTS: {} SUCCES SUR {}", book.got(), book.list.len())); (self.book, self.hash) = (book, hash); }
                    Err(why) => say = Some(format!("RETROACHIEVEMENTS: {why}")),
                },
                News::Open(..) => {}
                News::Awarded(w) => cfg.waiting.retain(|o| *o != w),
                News::Badge(name, p) => { self.badges.insert(name, p); }
            }
        }
        say
    }
    /// After each picture of the game; true if an achievement was won.
    pub fn frame(&mut self, c: &Console, cfg: &mut Config) -> bool {
        // The registers of the GBA are not part of what achievements look at.
        let won = self.book.frame(|at| if at < 0x0400_0000 { c.seen(at) } else { 0 });
        for &k in &won {
            let t = &self.book.list[k];
            let (title, text, badge, id) = (t.title.clone(), t.text.clone(), t.badge.clone(), t.id);
            self.badge(&badge);
            self.toasts.push_back(Toast::new(title, text, badge));
            let w = Waiting { user: cfg.user.clone(), id, hash: self.hash.clone(), when: now() };
            cfg.waiting.push(w.clone());
            self.send(Job::Award(w, cfg.token.clone()));
        }
        !won.is_empty()
    }
}
