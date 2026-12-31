//! Compare each call, including partial characters, with glibc.

use std::ffi::{CStr, c_char, c_int};
use std::ptr;

use crate::{CharacterMode, MbState};
use libc::mbstate_t;

unsafe extern "C" {
    fn __ctype_get_mb_cur_max() -> usize;
    fn mbrtoc32(out: *mut u32, s: *const c_char, n: usize, ps: *mut mbstate_t) -> usize;
    fn mbsinit(ps: *const mbstate_t) -> c_int;
    fn iswblank(wc: u32) -> c_int;
    fn iswprint(wc: u32) -> c_int;
}

// Never change the process locale, even while running the native oracle.
struct ThreadLocale {
    current: libc::locale_t,
    previous: libc::locale_t,
}

impl Drop for ThreadLocale {
    fn drop(&mut self) {
        // SAFETY: Restore this thread's still-live locale before freeing our own.
        unsafe {
            libc::uselocale(self.previous);
            libc::freelocale(self.current);
        }
    }
}

fn for_each_locale(check: impl Fn(CharacterMode)) {
    for (name, mode) in [
        (c"C", CharacterMode::C),
        (c"C.UTF-8", CharacterMode::CUtf8),
        (c"en_US.UTF-8", CharacterMode::Utf8),
    ] {
        // SAFETY: A null base requests a new locale from a terminated name.
        let current =
            unsafe { libc::newlocale(libc::LC_CTYPE_MASK, name.as_ptr(), ptr::null_mut()) };
        if current.is_null() {
            // The C locale is required. Additional locale data is optional.
            assert_ne!(name, c"C");
            continue;
        }
        // SAFETY: current is live and remains installed only inside this scope.
        let previous = unsafe { libc::uselocale(current) };
        assert!(!previous.is_null());
        let _guard = ThreadLocale { current, previous };
        assert_eq!(CharacterMode::from_name(name.to_str().unwrap()), mode);
        check(mode);
    }
}

#[test]
fn character_mode_queries_match_libc() {
    for_each_locale(|mode| {
        // SAFETY: The thread's locale is installed and the CODESET string is
        // read before any further locale changes.
        unsafe {
            assert_eq!(mode.mb_cur_max(), __ctype_get_mb_cur_max());
            let codeset = CStr::from_ptr(libc::nl_langinfo(libc::CODESET));
            assert_eq!(
                bytemuck::cast_slice::<_, u8>(mode.codeset()),
                codeset.to_bytes_with_nul()
            );
        }
    });
}

fn compare(mode: CharacterMode, chunks: &[&[u8]], store: bool) {
    let mut state = MbState::default();
    // SAFETY: A zeroed mbstate_t is the initial conversion state.
    let mut native: mbstate_t = unsafe { std::mem::zeroed() };
    for &bytes in chunks {
        let mut expected = u32::MAX;
        let mut actual = u32::MAX;
        let out = if store {
            &raw mut expected
        } else {
            ptr::null_mut()
        };
        let s = if bytes.is_empty() {
            c"".as_ptr()
        } else {
            bytes.as_ptr().cast()
        };
        // SAFETY: s covers n bytes, out is writable or null, and state is
        // reused only in the same locale and never after a decoding error.
        let n = unsafe { mbrtoc32(out, s, bytes.len(), &mut native) };
        let result = mode.mbrtoc32(
            store.then_some(&mut actual),
            bytemuck::cast_slice(bytes),
            &mut state,
        );
        assert_eq!(result, n, "{mode:?} {chunks:x?} at {bytes:x?}");
        if n == usize::MAX {
            break;
        }
        if store && n <= bytes.len() {
            assert_eq!(actual, expected, "{mode:?} {chunks:x?}");
        }
        // SAFETY: The preceding conversion succeeded or awaits further bytes.
        assert_eq!(
            state.mbsinit() != 0,
            unsafe { mbsinit(&native) != 0 },
            "{mode:?} {chunks:x?}"
        );
    }
}

#[test]
fn single_bytes_and_all_two_byte_prefixes_match_libc() {
    for_each_locale(|mode| {
        for first in 0..=u8::MAX {
            compare(mode, &[&[first]], true);
            for second in 0..=u8::MAX {
                compare(mode, &[&[first, second]], true);
                compare(mode, &[&[first], &[second]], true);
            }
        }
    });
}

#[test]
fn split_input_and_reused_state_match_libc() {
    let sequences: &[&[u8]] = &[
        b"\0next",
        b"a\0",
        b"\xc2\x80",
        b"\xdf\xbf",
        b"\xe0\xa0\x80",
        b"\xed\x9f\xbf",
        b"\xee\x80\x80",
        b"\xef\xbf\xbf",
        b"\xf0\x90\x80\x80",
        b"\xf4\x8f\xbf\xbf",
        // glibc also decodes extended sequences through 31 bits.
        b"\xf4\x90\x80\x80",
        b"\xf7\xbf\xbf\xbf",
        b"\xf8\x88\x80\x80\x80",
        b"\xfc\x84\x80\x80\x80\x80",
        b"\xfd\xbf\xbf\xbf\xbf\xbf",
        // Truncation, bad continuations, surrogates and overlong encodings.
        b"\xf0\x9f\x98",
        b"\xe2\x82\0",
        b"\xe2A",
        b"\xed\xa0\x80",
        b"\xed\xbf\xbf",
        b"\xc0\x80",
        b"\xe0\x9f\xbf",
        b"\xf0\x8f\xbf\xbf",
        b"\xf8\x87\xbf\xbf\xbf",
        b"\xfc\x83\xbf\xbf\xbf\xbf",
    ];
    for_each_locale(|mode| {
        for store in [true, false] {
            compare(
                mode,
                &[b"", b"A", b"\0", b"\xc3", b"\xa9", b"Z", b"\0"],
                store,
            );
            for &input in sequences {
                for i in 0..=input.len() {
                    compare(mode, &[&input[..i], b"", &input[i..]], store);
                }
                compare(mode, &input.chunks(1).collect::<Vec<_>>(), store);
            }
        }
    });
}

#[test]
fn wide_classification_matches_libc() {
    for_each_locale(|mode| {
        // Some newer C.UTF-8 locales use the regional wide-blank table.
        // SAFETY: U+3000 is representable in either UTF-8 locale.
        let blanks = if mode == CharacterMode::CUtf8 && unsafe { iswblank(0x3000) != 0 } {
            CharacterMode::Utf8
        } else {
            mode
        };
        let check = |wc| {
            // SAFETY: wc is representable in the installed locale or WEOF.
            unsafe {
                assert_eq!(
                    blanks.iswblank(wc) != 0,
                    iswblank(wc) != 0,
                    "{mode:?} {wc:#x}"
                );
                assert_eq!(
                    mode.iswprint(wc) != 0,
                    iswprint(wc) != 0,
                    "{mode:?} {wc:#x}"
                );
            }
        };
        (0..=127).chain([u32::MAX]).for_each(check);
        if mode != CharacterMode::C {
            (128..=255)
                .chain(0x2000..=0x200b)
                .chain([
                    0x0301, 0x1680, 0x2028, 0x2029, 0x202f, 0x205f, 0x2060, 0x3000, 0x4e2d, 0xe000,
                    0xfeff, 0xfffd, 0x1f600,
                ])
                .for_each(check);
        }
    });
}
