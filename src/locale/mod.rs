//! Explicit character modes and multibyte conversion state.
//!
//! The profiles follow glibc 2.31 on Ubuntu 20.04. Other systems can use
//! different locale aliases, Unicode versions and blank character classes.

use regex_syntax::hir::{Class, ClassUnicode, HirKind};
use std::ffi::OsString;
use std::sync::LazyLock;

#[cfg(test)]
mod tests;

/// Character handling for the C locale and two UTF-8 locale profiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CharacterMode {
    /// C or POSIX, with single-byte ASCII characters.
    #[default]
    C,
    /// C.UTF-8, with ASCII blanks and Unicode 9.0 printable characters.
    CUtf8,
    /// Regional UTF-8, with wide blanks and Unicode 12.1 printable characters.
    Utf8,
}

/// Conversion state for one multibyte input stream, initially empty.
#[derive(Clone, Copy, Debug, Default)]
pub struct MbState {
    value: u32,
    width: u8,
    remaining: u8,
}

impl MbState {
    /// Returns 1 in the initial conversion state and 0 during a partial character.
    pub fn mbsinit(&self) -> i32 {
        i32::from(self.remaining == 0)
    }
}

fn selected_name(category: &str, mut lookup: impl FnMut(&str) -> Option<OsString>) -> String {
    ["LC_ALL", category, "LANG"]
        .into_iter()
        .find_map(|key| lookup(key).filter(|s| !s.is_empty()))
        .and_then(|s| s.into_string().ok())
        .unwrap_or_default()
}

/// Returns the NUL-terminated locale name selected for a category such as `LC_MESSAGES`.
///
/// Uses the environment, assumes regional UTF-8 locales are installed, and
/// reports `C` for POSIX or unsupported encodings.
pub fn locale_name(category: &str) -> Vec<i8> {
    let name = selected_name(category, |key| std::env::var_os(key));
    if CharacterMode::from_name(&name) == CharacterMode::C {
        return vec![b'C' as i8, 0];
    }
    name.bytes().map(|b| b as i8).chain([0]).collect()
}

impl CharacterMode {
    /// Selects a mode by locale spelling, without checking installed locales.
    ///
    /// Accepts `C.UTF-8` and regional names with a UTF-8 or UTF8 codeset.
    /// Other names use the C profile.
    pub fn from_name(name: &str) -> Self {
        let name = name.split('@').next().unwrap();
        if name == "C.UTF-8" {
            return Self::CUtf8;
        }
        if let Some((language, codeset)) = name.split_once('.') {
            if !matches!(language, "" | "C" | "POSIX")
                && (codeset.eq_ignore_ascii_case("utf-8") || codeset.eq_ignore_ascii_case("utf8"))
            {
                return Self::Utf8;
            }
        }
        Self::C
    }

    /// Selects the character profile from `LC_ALL`, `LC_CTYPE` or `LANG`, in that order.
    ///
    /// Assumes regional UTF-8 locales are installed. Other encodings default to C.
    pub fn from_env() -> Self {
        Self::from_name(&selected_name("LC_CTYPE", |key| std::env::var_os(key)))
    }

    /// Returns the NUL-terminated codeset name for `nl_langinfo(CODESET)`.
    pub fn codeset(self) -> &'static [i8] {
        match self {
            Self::C => bytemuck::cast_slice(b"ANSI_X3.4-1968\0"),
            _ => bytemuck::cast_slice(b"UTF-8\0"),
        }
    }

    /// Returns the maximum number of bytes in one multibyte character.
    pub fn mb_cur_max(self) -> usize {
        match self {
            Self::C => 1,
            _ => 6,
        }
    }

    /// Tests whether a wide character is blank, returning 1 or 0.
    pub fn iswblank(self, wc: u32) -> i32 {
        i32::from(
            matches!(wc, 9 | 32)
                || (self == Self::Utf8
                    && matches!(wc, 0x1680 | 0x2000..=0x2006 | 0x2008..=0x200a | 0x205f | 0x3000)),
        )
    }

    /// Tests whether a wide character is printable, returning 1 or 0.
    pub fn iswprint(self, wc: u32) -> i32 {
        if wc < 0x80 || self == Self::C {
            return i32::from((0x20..=0x7e).contains(&wc));
        }
        // Unicode Age includes control characters, line and paragraph separators,
        // and reserved noncharacters at the end of each plane and in the BMP.
        if matches!(wc, 0x80..=0x9f | 0x2028 | 0x2029 | 0xfdd0..=0xfdef) || wc & 0xffff >= 0xfffe {
            return 0;
        }
        static C_UTF8: LazyLock<ClassUnicode> = LazyLock::new(|| assigned(r"\p{Age:9.0}"));
        static UTF8: LazyLock<ClassUnicode> = LazyLock::new(|| assigned(r"\p{Age:12.1}"));
        let ranges = if self == Self::CUtf8 {
            C_UTF8.ranges()
        } else {
            UTF8.ranges()
        };
        let idx = ranges.partition_point(|r| u32::from(r.end()) < wc);
        i32::from(ranges.get(idx).is_some_and(|r| u32::from(r.start()) <= wc))
    }

    /// Decodes one character, writing its value to `out` on success.
    ///
    /// Returns the number of bytes consumed from this slice, 0 for NUL,
    /// `usize::MAX` for malformed input or `usize::MAX - 1` for incomplete
    /// input. Supply only new bytes when resuming an incomplete character.
    /// UTF-8 profiles accept glibc's extended range through 0x7fff_ffff.
    pub fn mbrtoc32(self, out: Option<&mut u32>, input: &[i8], state: &mut MbState) -> usize {
        let mut next = std::mem::take(state);
        let mut used = 0;
        if next.remaining == 0 {
            let Some(&first) = input.first() else {
                return usize::MAX - 1;
            };
            let first = first as u8;
            if first.is_ascii() {
                if let Some(out) = out {
                    *out = u32::from(first);
                }
                return usize::from(first != 0);
            }
            if self == Self::C || !(0xc2..=0xfd).contains(&first) {
                return usize::MAX;
            }
            next.width = first.leading_ones() as u8;
            next.value = u32::from(first & (0x7f >> next.width));
            next.remaining = next.width - 1;
            used = 1;
        }
        while next.remaining != 0 {
            let Some(&byte) = input.get(used) else {
                *state = next;
                return usize::MAX - 1;
            };
            if byte as u8 & 0xc0 != 0x80 {
                return usize::MAX;
            }
            next.value = (next.value << 6) | u32::from(byte as u8 & 0x3f);
            next.remaining -= 1;
            used += 1;
        }
        // glibc checks for overlong encodings and surrogates only after the last byte.
        const MIN_VALUE: [u32; 7] = [0, 0, 0x80, 0x800, 0x10000, 0x200000, 0x4000000];
        if next.value < MIN_VALUE[usize::from(next.width)]
            || (0xd800..=0xdfff).contains(&next.value)
        {
            return usize::MAX;
        }
        if let Some(out) = out {
            *out = next.value;
        }
        used
    }
}

// The Unicode Age class contains all scalars assigned by a given version.
fn assigned(pattern: &str) -> ClassUnicode {
    let HirKind::Class(Class::Unicode(class)) = regex_syntax::parse(pattern).unwrap().into_kind()
    else {
        unreachable!()
    };
    class
}
