//! PNG and JPEG pictures, read by Windows itself (GDI+).
use std::{ffi::c_void, ptr::null, sync::OnceLock};

type Ptr = *const c_void;
#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const Startup, out: Ptr) -> i32;
    fn GdipCreateBitmapFromStream(s: Ptr, b: *mut Ptr) -> i32;
    fn GdipGetImageWidth(b: Ptr, n: *mut u32) -> i32;
    fn GdipGetImageHeight(b: Ptr, n: *mut u32) -> i32;
    fn GdipBitmapLockBits(b: Ptr, part: *const [i32; 4], how: u32, format: i32, out: *mut Bits) -> i32;
    fn GdipBitmapUnlockBits(b: Ptr, d: *mut Bits) -> i32;
    fn GdipDisposeImage(b: Ptr) -> i32;
}
#[link(name = "shlwapi")]
extern "system" { fn SHCreateMemStream(d: *const u8, n: u32) -> Ptr; }
#[repr(C)]
struct Startup { version: u32, debug: Ptr, quiet: i32, codecs: i32 }
#[repr(C)]
struct Bits { w: u32, h: u32, stride: i32, format: i32, dots: *const u8, reserved: usize }
/// 32 bits, already mixed with black where the picture is clear.
const FORMAT: i32 = 0xE200B;

/// Width, then colours. Anything odd gives `None`.
pub fn read(d: &[u8]) -> Option<(usize, Vec<u32>)> {
    static READY: OnceLock<bool> = OnceLock::new();
    unsafe {
        if !*READY.get_or_init(|| GdiplusStartup(&mut 0, &Startup { version: 1, debug: null(), quiet: 0, codecs: 0 }, null()) == 0) { return None; }
        let stream = SHCreateMemStream(d.as_ptr(), d.len() as u32);
        if stream.is_null() { return None; }
        let mut b = null();
        let mut out = None;
        if GdipCreateBitmapFromStream(stream, &mut b) == 0 {
            let (mut w, mut h) = (0, 0);
            GdipGetImageWidth(b, &mut w);
            GdipGetImageHeight(b, &mut h);
            let mut l = Bits { w: 0, h: 0, stride: 0, format: 0, dots: null(), reserved: 0 };
            if (1..=4096).contains(&w) && (1..=4096).contains(&h) && GdipBitmapLockBits(b, &[0, 0, w as i32, h as i32], 1, FORMAT, &mut l) == 0 {
                let row = |y: u32| std::slice::from_raw_parts(l.dots.offset(y as isize * l.stride as isize).cast::<u32>(), w as usize);
                out = Some((w as usize, (0..h).flat_map(|y| row(y).iter().map(|c| c & 0xFF_FFFF)).collect()));
                GdipBitmapUnlockBits(b, &mut l);
            }
            GdipDisposeImage(b);
        }
        // IUnknown::Release, third of its functions.
        let release: extern "system" fn(Ptr) -> u32 = std::mem::transmute(*(*stream.cast::<*const Ptr>()).add(2));
        release(stream);
        out
    }
}

#[test]
fn pictures_are_read() {
    // Two dots, red then half clear green, not packed.
    let sum = |d: &[u8]| !d.iter().fold(!0u32, |c, &b| (0..8).fold(c ^ b as u32, |c, _| c >> 1 ^ if c & 1 != 0 { 0xEDB8_8320 } else { 0 }));
    let raw = [0, 255, 0, 0, 255, 0, 255, 0, 128];
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), &v| { let a = (a + v as u32) % 65521; (a, (b + a) % 65521) });
    let z = [&[0x78, 1, 1, 9, 0, 0xF6, 0xFF][..], &raw, &(b << 16 | a).to_be_bytes()].concat();
    let mut d = b"\x89PNG\r\n\x1a\n".to_vec();
    for (name, body) in [(&b"IHDR"[..], vec![0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0]), (b"IDAT", z), (b"IEND", vec![])] { d.extend((body.len() as u32).to_be_bytes()); let c = [name, &body].concat(); d.extend(&c); d.extend(sum(&c).to_be_bytes()); }
    assert_eq!(read(&d), Some((2, vec![0xFF0000, 0x008000])));
    assert_eq!(read(b"<html>"), None);
}
