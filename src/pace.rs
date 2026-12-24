//! The beat of the screen: each picture stays for the same number of refreshes, when the screen allows it.
use std::{ffi::c_void, mem::size_of, ptr::null, sync::{Arc, Condvar, Mutex}, time::{Duration, Instant}};

type Ptr = *const c_void;
/// Pictures a second of the three consoles.
const RATE: f64 = 16_777_216.0 / 280_896.0;
/// Refreshes measured together: two seconds of a usual screen.
const SPAN: u32 = 120;

/// Refreshes for each picture, if the game then runs within 2 % of its speed: 60, 120 or 240 Hz do, 75 or 144 do not.
fn each(rate: f64) -> Option<u32> {
    let n = (rate / RATE).round();
    (n >= 1.0 && (rate / n / RATE - 1.0).abs() < 0.02).then_some(n as u32)
}
#[derive(Default)]
struct Beat { count: u64, from: Option<Instant>, n: u32, each: Option<u32> }
impl Beat {
    fn hit(&mut self, now: Instant) {
        self.count += 1;
        self.n += 1;
        let from = *self.from.get_or_insert_with(|| { self.n = 0; now });
        if self.n == SPAN { self.each = each(SPAN as f64 / (now - from).as_secs_f64()); (self.from, self.n) = (Some(now), 0); }
    }
    fn lost(&mut self) { (self.from, self.each) = (None, None); }
}

#[repr(C)]
struct Named { size: u32, full: [i32; 4], work: [i32; 4], flags: u32, name: [u16; 32] }
#[repr(C)]
struct FromDc { dc: Ptr, adapter: u32, luid: [u32; 2], source: u32 }
#[link(name = "user32")]
extern "system" { fn MonitorFromWindow(h: Ptr, flags: u32) -> Ptr; fn GetMonitorInfoW(m: Ptr, i: *mut Named) -> i32; }
#[link(name = "gdi32")]
extern "system" { fn CreateDCW(driver: *const u16, device: *const u16, port: Ptr, mode: Ptr) -> Ptr; fn DeleteDC(dc: Ptr) -> i32; }
#[link(name = "kernel32")]
extern "system" { fn LoadLibraryA(name: *const u8) -> Ptr; fn GetProcAddress(m: Ptr, name: *const u8) -> Ptr; }
type Call<T> = unsafe extern "system" fn(*mut T) -> i32;
/// What Windows offers to wait for the screen itself.
#[derive(Clone, Copy)]
struct Calls { open: Call<FromDc>, wait: Call<[u32; 3]>, close: Call<u32> }
impl Calls {
    unsafe fn find() -> Option<Calls> {
        let m = LoadLibraryA(c"gdi32.dll".as_ptr().cast());
        if m.is_null() { return None; }
        let get = |n: &std::ffi::CStr| { let f = GetProcAddress(m, n.as_ptr().cast()); (!f.is_null()).then_some(f) };
        Some(Calls { open: std::mem::transmute::<Ptr, Call<FromDc>>(get(c"D3DKMTOpenAdapterFromHdc")?), wait: std::mem::transmute::<Ptr, Call<[u32; 3]>>(get(c"D3DKMTWaitForVerticalBlankEvent")?), close: std::mem::transmute::<Ptr, Call<u32>>(get(c"D3DKMTCloseAdapter")?) })
    }
    /// The card and the output of a screen.
    unsafe fn screen(&self, monitor: Ptr) -> Option<[u32; 3]> {
        let mut i = Named { size: size_of::<Named>() as u32, full: [0; 4], work: [0; 4], flags: 0, name: [0; 32] };
        if GetMonitorInfoW(monitor, &mut i) == 0 { return None; }
        let dc = CreateDCW(null(), i.name.as_ptr(), null(), null());
        if dc.is_null() { return None; }
        let mut f = FromDc { dc, adapter: 0, luid: [0; 2], source: 0 };
        let r = (self.open)(&mut f);
        DeleteDC(dc);
        (r == 0).then_some([f.adapter, 0, f.source])
    }
}

/// Follows the screen where the window is, from a thread of its own: a screen turned off never stops the game.
pub struct Pace { beat: Arc<(Mutex<Beat>, Condvar)>, last: u64 }
impl Pace {
    pub fn start(window: Ptr) -> Pace {
        let beat: Arc<(Mutex<Beat>, Condvar)> = Default::default();
        let (theirs, window) = (Arc::downgrade(&beat), window as usize);
        std::thread::spawn(move || unsafe {
            let Some(calls) = Calls::find() else { return };
            while theirs.strong_count() > 0 {
                let monitor = MonitorFromWindow(window as Ptr, 2);
                let Some(mut screen) = calls.screen(monitor) else { std::thread::sleep(Duration::from_secs(2)); continue };
                let mut n = 0u32;
                loop {
                    let t = Instant::now();
                    let ok = (calls.wait)(&mut screen) == 0;
                    let Some(b) = theirs.upgrade() else { break };
                    let now = Instant::now();
                    // No screen is that fast: it did not wait.
                    let ok = ok && now - t > Duration::from_micros(200);
                    if let Ok(mut b) = b.0.lock() { if ok { b.hit(now); } else { b.lost(); } }
                    b.1.notify_all();
                    n += 1;
                    if !ok { std::thread::sleep(Duration::from_millis(500)); break; }
                    if n % SPAN == 0 && MonitorFromWindow(window as Ptr, 2) != monitor { if let Ok(mut b) = b.0.lock() { b.lost(); } break; }
                }
                let mut card = screen[0];
                (calls.close)(&mut card);
            }
        });
        Pace { beat, last: 0 }
    }
    /// Until the next picture is due; false if this screen cannot say.
    pub fn wait(&mut self) -> bool {
        let Ok(b) = self.beat.0.lock() else { return false };
        let Some(each) = b.each else { return false };
        // After a late picture, the count starts again from now.
        let due = if b.count > self.last + each as u64 { b.count + 1 } else { self.last + each as u64 };
        let Ok((b, late)) = self.beat.1.wait_timeout_while(b, Duration::from_millis(50), |b| b.count < due && b.each.is_some()) else { return false };
        self.last = due.min(b.count);
        !late.timed_out() && b.each.is_some()
    }
}

#[test]
fn screens_are_told_apart() {
    for (rate, n) in [(60.0, Some(1)), (59.94, Some(1)), (59.0, Some(1)), (119.88, Some(2)), (240.0, Some(4)), (50.0, None), (75.0, None), (100.0, None), (144.0, None), (165.0, None), (30.0, None), (f64::INFINITY, None)] { assert_eq!(each(rate), n, "{rate}"); }
    let (mut b, t) = (Beat::default(), Instant::now());
    for k in 0..=SPAN { assert_eq!(b.each, None); b.hit(t + Duration::from_micros(16_667) * k); }
    assert_eq!(b.each, Some(1));
    b.lost();
    assert_eq!(b.each, None);
}
#[test]
fn a_picture_waits_for_its_turn() {
    let mut p = Pace { beat: Default::default(), last: 0 };
    assert!(!p.wait());
    p.beat.0.lock().unwrap().each = Some(2);
    let theirs = p.beat.clone();
    std::thread::spawn(move || for _ in 0..40 { std::thread::sleep(Duration::from_millis(5)); theirs.0.lock().unwrap().count += 1; theirs.1.notify_all(); });
    for k in 1..=10 { assert!(p.wait()); assert!(p.last >= 2 * k); }
    // The screen went away: not for long.
    p.last = 1000;
    assert!(!p.wait());
}
