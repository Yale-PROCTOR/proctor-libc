use super::{CharacterMode, MbState, selected_name};

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod differential;

#[test]
fn distinguishes_utf8_locale_profiles() {
    use CharacterMode::*;

    for name in ["", "C", "POSIX", "C.utf8", "en_US", "fr_FR.ISO-8859-1"] {
        assert_eq!(CharacterMode::from_name(name), C);
    }
    assert_eq!(CharacterMode::from_name("C.UTF-8"), CUtf8);
    for name in ["en_US.utf8", "en_US.UTF-8", "de_DE.utf-8@euro"] {
        assert_eq!(CharacterMode::from_name(name), Utf8);
    }
}

#[test]
fn locale_selection_skips_empty_values_and_respects_category() {
    let env = [
        ("LC_ALL", ""),
        ("LC_CTYPE", "C.UTF-8"),
        ("LC_MESSAGES", "en_US.utf8"),
        ("LANG", "C"),
    ];
    let lookup = |key: &str| env.iter().find(|(k, _)| key == *k).map(|(_, v)| v.into());
    assert_eq!(selected_name("LC_CTYPE", lookup), "C.UTF-8");
    assert_eq!(selected_name("LC_MESSAGES", lookup), "en_US.utf8");
    assert_eq!(
        selected_name("LC_CTYPE", |key| match key {
            "LC_ALL" => Some("POSIX".into()),
            _ => lookup(key),
        }),
        "POSIX"
    );
    assert_eq!(
        selected_name("LC_MESSAGES", |key| {
            (key == "LANG").then(|| "en_US.UTF-8".into())
        }),
        "en_US.UTF-8"
    );
    assert_eq!(selected_name("LC_CTYPE", |_| None), "");
}

#[test]
fn distinguishes_blank_and_printable_characters() {
    use CharacterMode::*;

    for mode in [C, CUtf8, Utf8] {
        assert_eq!(mode.iswblank(9), 1);
        assert_eq!(mode.iswprint(9), 0);
        assert_eq!(mode.iswblank(32), 1);
        assert_eq!(mode.iswprint(32), 1);
        assert_eq!(mode.iswprint(u32::MAX), 0);
    }
    for mode in [CUtf8, Utf8] {
        assert_eq!(mode.iswblank(0xa0), 0);
        assert_eq!(mode.iswprint(0xa0), 1);
        assert_eq!(mode.iswblank(0x3000), i32::from(mode == Utf8));
        for wc in [0x85, 0x378, 0x2028, 0x2029, 0xfdd0, 0xfffe, 0x1ffff] {
            assert_eq!(mode.iswprint(wc), 0);
        }
    }
    // Private-use and zero-width characters are printable. Emoji introduced
    // in Unicode 12.0 are printable in only the regional profile.
    for wc in [0xe000, 0x200b, 0x301, 0x1f600] {
        assert_eq!(CUtf8.iswprint(wc), 1);
        assert_eq!(Utf8.iswprint(wc), 1);
    }
    assert_eq!(CUtf8.iswprint(0x1f9a6), 0);
    assert_eq!(Utf8.iswprint(0x1f9a6), 1);
}

#[test]
fn partial_character_consumes_only_new_bytes() {
    let mode = CharacterMode::Utf8;
    let mut state = MbState::default();
    let mut wc = 42;
    let text = bytemuck::cast_slice("🦀abc".as_bytes());
    for part in [&text[..1], &[], &text[1..3]] {
        assert_eq!(
            mode.mbrtoc32(Some(&mut wc), part, &mut state),
            usize::MAX - 1
        );
        assert_eq!(wc, 42);
        assert_eq!(state.mbsinit(), 0);
    }
    assert_eq!(mode.mbrtoc32(Some(&mut wc), &text[3..], &mut state), 1);
    assert_eq!(wc, u32::from('🦀'));
    assert_eq!(state.mbsinit(), 1);
    assert_eq!(mode.mbrtoc32(None, text, &mut state), 4);
    assert_eq!(mode.mbrtoc32(Some(&mut wc), &[0, 1], &mut state), 0);
    assert_eq!(wc, 0);
}

#[test]
fn distinguishes_invalid_and_incomplete_input() {
    let mode = CharacterMode::CUtf8;
    let mut state = MbState::default();
    let mut wc = 42;
    assert_eq!(
        mode.mbrtoc32(Some(&mut wc), &[], &mut state),
        usize::MAX - 1
    );
    assert_eq!(state.mbsinit(), 1);
    for bytes in [
        &[0xc0_u8, 0x80][..],
        &[0xe2, 0x41],
        &[0xed, 0xa0, 0x80],
        &[0xf0, 0x80, 0x80, 0x80],
    ] {
        let mut state = MbState::default();
        assert_eq!(
            mode.mbrtoc32(Some(&mut wc), bytemuck::cast_slice(bytes), &mut state),
            usize::MAX
        );
        assert_eq!(wc, 42);
    }
}
