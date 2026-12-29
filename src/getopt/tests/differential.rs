//! Compare each step, including the identities of permuted slots and optarg.

use std::process::Command;
use std::ptr;

use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestRunner};

use super::{Getopt, LongOption, OptionArgument, s};

unsafe extern "C" {
    static mut optarg: *mut libc::c_char;
    static mut optind: libc::c_int;
    static mut optopt: libc::c_int;
    static mut opterr: libc::c_int;
}

fn table() -> [LongOption<'static>; 8] {
    use OptionArgument::{None as NoArg, Optional, Required};
    [
        (s(b"all\0"), NoArg, None, 97),
        (s(b"alpha\0"), NoArg, None, 97),
        (s(b"alpine\0"), NoArg, None, 97),
        (s(b"always\0"), Optional, None, 97),
        (s(b"output\0"), Required, None, 301),
        (s(b"out\0"), Optional, None, 302),
        (s(b"enable\0"), NoArg, Some(1), 1),
        (s(b"end\0"), NoArg, Some(0), 1),
    ]
    .map(|(name, has_arg, flag, val)| LongOption {
        name,
        has_arg,
        flag,
        val,
    })
}

fn c_ptr(s: &[i8]) -> *mut libc::c_char {
    s.as_ptr().cast_mut().cast()
}

fn compare(args: &[&[u8]], short: &[u8], long: bool, print_rust: Option<bool>) {
    let mut argv: Vec<_> = std::iter::once(s(b"prog\0"))
        .chain(args.iter().map(|a| s(a)))
        .collect();
    let argc = argv.len() as i32;
    let mut c_argv: Vec<_> = argv
        .iter()
        .map(|a| c_ptr(a))
        .chain([ptr::null_mut()])
        .collect();
    let mut c_flags = [-1; 2];
    let mut flags = c_flags;
    let slots = c_flags.as_mut_ptr();
    let options = table();
    let mut c_table: Vec<_> = options
        .iter()
        .map(|opt| libc::option {
            name: c_ptr(opt.name),
            has_arg: match opt.has_arg {
                OptionArgument::None => 0,
                OptionArgument::Required => 1,
                OptionArgument::Optional => 2,
            },
            flag: opt.flag.map_or(ptr::null_mut(), |i| slots.wrapping_add(i)),
            val: opt.val,
        })
        .collect();
    c_table.push(libc::option {
        name: ptr::null(),
        has_arg: 0,
        flag: ptr::null_mut(),
        val: 0,
    });

    let mut parser = Getopt::new();
    parser.opterr = i32::from(print_rust == Some(true));
    // glibc retains optopt even across optind = 0. An unknown long option
    // restores its initial internal value of zero before each independent case.
    let mut reset = [
        c_ptr(s(b"prog\0")),
        c_ptr(s(b"--unknown\0")),
        ptr::null_mut(),
    ];
    // SAFETY: The single test in this isolated process owns all getopt state.
    // argv and its slots live through each call. libc can reorder the slots,
    // but only reads the NUL-terminated strings. The table ends in a sentinel
    // and all flag pointers reference slots in the live c_flags array.
    unsafe {
        opterr = 0;
        optind = 0;
        libc::getopt_long(
            2,
            reset.as_mut_ptr(),
            c"".as_ptr(),
            c_table.as_ptr(),
            ptr::null_mut(),
        );
        optind = 0;
        opterr = i32::from(print_rust == Some(false));
    }

    let limit = 1 + args.iter().map(|a| a.len()).sum::<usize>();
    for _ in 0..limit {
        let mut index = -1;
        // SAFETY: As above. short is NUL-terminated and index is writable.
        // Copy the globals before any subsequent libc call.
        let (code, position, value, bad) = unsafe {
            let code = if long {
                libc::getopt_long(
                    argc,
                    c_argv.as_mut_ptr(),
                    short.as_ptr().cast(),
                    c_table.as_ptr(),
                    &mut index,
                )
            } else {
                libc::getopt(argc, c_argv.as_mut_ptr(), short.as_ptr().cast())
            };
            (code, optind, optarg, optopt)
        };
        let result = if long {
            parser.getopt_long(&mut argv, s(short), &options)
        } else {
            parser.getopt(&mut argv, s(short))
        };
        if let Some((slot, value)) = parser.flag {
            flags[slot] = value;
        }
        assert_eq!(
            (
                result,
                parser.optind,
                parser.optarg.map_or(ptr::null_mut(), c_ptr),
                parser.optopt,
                parser.longindex.unwrap_or(-1),
                flags
            ),
            (code, position, value, bad, index, c_flags),
            "argv={args:?}, shortopts={short:?}, long={long}",
        );
        for (actual, expected) in argv.iter().zip(&c_argv) {
            assert_eq!(c_ptr(actual), *expected, "permutation of {args:?}");
        }
        if code == -1 {
            return;
        }
    }
    panic!("parser did not finish {args:?}");
}

fn fixed_cases(print_rust: bool) {
    let cases: &[&[&[u8]]] = &[
        &[],
        &[b"-123\0", b"in\0", b"-a\0", b"out\0", b"-H\0", b"value\0"],
        &[
            b"-\0", b"-a\0", b"\0", b"xx\0", b"-12\0", b"yy\0", b"--\0", b"-H\0",
        ],
        &[b"-aHhost\0", b"-p\0", b"operand\0", b"-pfoo\0", b"-H\0"],
        &[b"-Q:;\0", b"-H\0", b"--\0", b"-h\0"],
        &[
            b"--all\0",
            b"--alp\0",
            b"--al\0",
            b"--al=X\0",
            b"--en\0",
            b"--=x\0",
        ],
        &[b"--out\0", b"--out=\0", b"--outp=abc\0", b"--outp\0"],
        &[
            b"--enable\0",
            b"--enable=X\0",
            b"--end\0",
            b"--foo\0",
            b"--output\0",
        ],
        &[
            b"-W\0",
            b"outp\0",
            b"\xff\0",
            b"-Wenable\0",
            b"-Wout=\0",
            b"-W\0",
        ],
        &[b"-Wall=X\0", b"-Wmissing\0", b"-Wal\0", b"-Woutp\0"],
    ];
    for args in cases {
        for short in [
            b"a123H:p::W;\0".as_slice(),
            b"+:a123H:p::W;\0",
            b"-a123H:p::W;\0",
        ] {
            for long in [false, true] {
                compare(args, short, long, Some(print_rust));
            }
        }
    }
    compare(&[b"--foo\xff\0"], b"\0", true, Some(print_rust));
}

fn generated_cases() {
    let args = prop::collection::vec(
        prop_oneof![
            prop::sample::select(vec![
                "--", "-", "", "-a", "-aH", "-H", "-p", "-pabc", "--en", "-W", "-Wout", "-12",
                "--always", "--all=x", "--out", "--outp", "--out=x", "--enable", "--end",
            ])
            .prop_map(str::to_owned),
            "-{0,2}[aHpW12=;:]{0,8}",
            "[a-z]{0,5}",
        ]
        .prop_map(|arg| {
            let mut bytes = arg.into_bytes();
            bytes.push(0);
            bytes
        }),
        0..16,
    );
    let spec = prop::sample::select(vec![
        b"a12H:p::W;\0".as_slice(),
        b"+:a12H:p::W;\0",
        b"-a12H:p::W;\0",
        b":a12H:p::W;\0",
        b"\0",
    ]);
    let mut runner = TestRunner::new(Config {
        cases: 2048,
        failure_persistence: None,
        rng_seed: RngSeed::Fixed(0x0047_4554_4f50_5453),
        ..Config::default()
    });
    runner
        .run(&(args, spec, any::<bool>()), |(args, short, long)| {
            compare(
                &args.iter().map(Vec::as_slice).collect::<Vec<_>>(),
                short,
                long,
                None,
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn matches_glibc() {
    // Run the oracle alone with a controlled environment and capture each
    // implementation's diagnostics without redirecting other tests' stderr.
    const MODE: &str = "PROCTOR_LIBC_GETOPT_TEST";
    if let Ok(mode) = std::env::var(MODE) {
        fixed_cases(mode == "rust");
        if mode == "rust" {
            generated_cases();
        }
        return;
    }
    for posix in [false, true] {
        let run = |mode: &str| {
            let mut child = Command::new(std::env::current_exe().unwrap());
            child
                .args([
                    "--exact",
                    "getopt::tests::differential::matches_glibc",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(MODE, mode)
                .env("LC_ALL", "C");
            if posix {
                child.env("POSIXLY_CORRECT", "");
            } else {
                child.env_remove("POSIXLY_CORRECT");
            }
            let output = child.output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            output.stderr
        };
        let expected = run("libc");
        assert!(!expected.is_empty());
        assert_eq!(run("rust"), expected);
    }
}
