//! The two languages of the program. Each text is written twice where it is shown: French, then English.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static ENGLISH: AtomicBool = AtomicBool::new(false);
#[cfg(not(test))]
pub fn english() -> bool { ENGLISH.load(Relaxed) }
pub fn set(english: bool) { ENGLISH.store(english, Relaxed); #[cfg(test)] MINE.set(english); }
// Tests run side by side: each has its own language.
#[cfg(test)]
thread_local! { static MINE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
#[cfg(test)]
pub fn english() -> bool { MINE.get() }

/// English, unless Windows itself speaks French.
#[cfg(not(test))]
pub fn usual() -> bool {
    #[link(name = "kernel32")]
    extern "system" { fn GetUserDefaultUILanguage() -> u16; }
    // The low bits are the language, the others the country.
    unsafe { GetUserDefaultUILanguage() & 0x3FF != 0x0C }
}
#[cfg(test)]
pub fn usual() -> bool { false }

pub fn tr(french: &'static str, english: &'static str) -> &'static str { if self::english() { english } else { french } }
/// `format!`, in the language of the player.
macro_rules! trf { ($french:literal, $english:literal $($rest:tt)*) => { if crate::lang::english() { format!($english $($rest)*) } else { format!($french $($rest)*) } } }
pub(crate) use trf;
