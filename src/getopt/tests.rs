use crate::{Getopt, LongOption, OptionArgument};

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod differential;

fn s(bytes: &[u8]) -> &[i8] {
    bytemuck::cast_slice(bytes)
}

#[test]
fn retained_values_survive_short_clusters_and_new_calls() {
    let mut parser = Getopt::new();
    let mut argv = [
        s(b"test\0"),
        s(b"-12Hhost\0"),
        s(b"-p\0"),
        s(b"\xffport\0"),
        s(b"child\0"),
        s(b"-1\0"),
    ];
    let opts = s(b"+12H:p:\0");
    for c in b"12" {
        assert_eq!(parser.getopt(&mut argv, opts), i32::from(*c));
        assert_eq!(parser.optind, 1);
        assert_eq!(parser.optarg, None);
    }
    assert_eq!(parser.getopt(&mut argv, opts), i32::from(b'H'));
    let host = parser.optarg;
    assert_eq!(parser.optind, 2);
    assert_eq!(parser.getopt(&mut argv, opts), i32::from(b'p'));
    let port = parser.optarg;
    assert_eq!(parser.getopt(&mut argv, opts), -1);
    assert_eq!(parser.optarg, None);
    assert_eq!(host, Some(s(b"host\0")));
    assert_eq!(port, Some(s(b"\xffport\0")));
    assert_eq!(
        &argv[parser.optind as usize..],
        &[s(b"child\0"), s(b"-1\0")]
    );
}

#[test]
fn returns_operands_and_distinguishes_missing_optional_arguments() {
    let mut parser = Getopt::new();
    let mut argv = [
        s(b"test\0"),
        s(b"-\0"),
        s(b"-x\0"),
        s(b"\0"),
        s(b"-xy\0"),
        s(b"--\0"),
        s(b"-x\0"),
    ];
    let opts = s(b"-x::\0");
    for (c, arg) in [
        (1, Some(s(b"-\0"))),
        (i32::from(b'x'), None),
        (1, Some(s(b"\0"))),
        (i32::from(b'x'), Some(s(b"y\0"))),
        (-1, None),
    ] {
        assert_eq!(parser.getopt(&mut argv, opts), c);
        assert_eq!(parser.optarg, arg);
    }
    assert_eq!(parser.optind, 6);
}

#[test]
fn long_flags_and_argument_slices_belong_to_one_step() {
    let mut parser = Getopt::new();
    let mut argv = [
        s(b"test\0"),
        s(b"--str\0"),
        s(b"--size=\0"),
        s(b"--size\0"),
        s(b"--file\0"),
        s(b"--\0"),
        s(b"-s\0"),
    ];
    let table = [
        LongOption {
            name: s(b"strict\0"),
            has_arg: OptionArgument::None,
            flag: Some(1),
            val: 500,
        },
        LongOption {
            name: s(b"size\0"),
            has_arg: OptionArgument::Optional,
            flag: None,
            val: 501,
        },
        LongOption {
            name: s(b"file\0"),
            has_arg: OptionArgument::Required,
            flag: None,
            val: 502,
        },
    ];
    for (result, index, flag, arg) in [
        (0, Some(0), Some((1, 500)), None),
        (501, Some(1), None, Some(s(b"\0"))),
        (501, Some(1), None, None),
        (502, Some(2), None, Some(s(b"--\0"))),
        (i32::from(b's'), None, None, None),
        (-1, None, None, None),
    ] {
        assert_eq!(parser.getopt_long(&mut argv, s(b"s\0"), &table), result);
        assert_eq!(parser.longindex, index);
        assert_eq!(parser.flag, flag);
        assert_eq!(parser.optarg, arg);
    }
}

#[test]
fn empty_argv_does_not_repeat_a_long_option_assignment() {
    let mut parser = Getopt::new();
    let mut argv = [s(b"test\0"), s(b"--flag\0")];
    let table = [LongOption {
        name: s(b"flag\0"),
        has_arg: OptionArgument::None,
        flag: Some(0),
        val: 1,
    }];
    assert_eq!(parser.getopt_long(&mut argv, s(b"\0"), &table), 0);
    assert_eq!(parser.flag, Some((0, 1)));
    parser.optind = 0;
    assert_eq!(parser.getopt_long(&mut [], s(b"\0"), &table), -1);
    assert_eq!(parser.flag, None);
    assert_eq!(parser.longindex, None);
}

#[test]
fn resetting_one_parser_discards_its_cluster_and_rereads_the_ordering_mode() {
    let mut one = Getopt::new();
    let mut two = Getopt::new();
    let mut a = [s(b"a\0"), s(b"-ab\0")];
    let mut b = [s(b"b\0"), s(b"-xy\0")];
    assert_eq!(one.getopt(&mut a, s(b"+ab\0")), i32::from(b'a'));
    assert_eq!(two.getopt(&mut b, s(b"xy\0")), i32::from(b'x'));
    one.optind = 0;
    let mut next = [s(b"a\0"), s(b"arg\0"), s(b"-v\0")];
    assert_eq!(one.getopt(&mut next, s(b"-:v:\0")), 1);
    assert_eq!(one.optarg, Some(s(b"arg\0")));
    assert_eq!(one.getopt(&mut next, s(b"-:v:\0")), i32::from(b':'));
    assert_eq!(one.optopt, i32::from(b'v'));
    assert_eq!(two.getopt(&mut b, s(b"xy\0")), i32::from(b'y'));
    assert_eq!(two.optopt, 0);
}

#[test]
fn restarting_at_one_keeps_ordering_and_restarting_at_zero_reinitializes_it() {
    let mut parser = Getopt::new();
    let mut argv = [s(b"test\0"), s(b"arg\0"), s(b"-v\0")];
    assert_eq!(parser.getopt(&mut argv, s(b"+v\0")), -1);
    parser.optind = 1;
    assert_eq!(parser.getopt(&mut argv, s(b"-v\0")), -1);
    parser.optind = 0;
    assert_eq!(parser.getopt(&mut argv, s(b"-v\0")), 1);
    assert_eq!(parser.optarg, Some(s(b"arg\0")));
    assert_eq!(parser.getopt(&mut argv, s(b"-v\0")), i32::from(b'v'));
    assert_eq!(parser.getopt(&mut argv, s(b"-v\0")), -1);
}

#[test]
fn ignores_storage_after_the_first_nul() {
    let mut parser = Getopt::new();
    let mut argv = [s(b"test\0"), s(b"-a\0x"), s(b"--file\0=name"), s(b"-v\0")];
    let long = [LongOption {
        name: s(b"file\0extra"),
        has_arg: OptionArgument::None,
        flag: None,
        val: 501,
    }];
    let short = s(b":a\0v");
    assert_eq!(parser.getopt_long(&mut argv, short, &long), i32::from(b'a'));
    assert_eq!(parser.getopt_long(&mut argv, short, &long), 501);
    assert_eq!(parser.optarg, None);
    assert_eq!(parser.getopt_long(&mut argv, short, &long), i32::from(b'?'));
    assert_eq!(parser.optopt, i32::from(b'v'));
    assert_eq!(parser.getopt_long(&mut argv, short, &long), -1);
}
