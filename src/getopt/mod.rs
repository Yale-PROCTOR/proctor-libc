//! Safe equivalents of GNU option parsing in `getopt.h`.

use std::io::{self, Write};
use std::ops::Range;

#[cfg(test)]
mod tests;

/// Argument policy of a long option.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionArgument {
    None,
    Required,
    Optional,
}

/// An entry in a long option table.
#[derive(Clone, Copy, Debug)]
pub struct LongOption<'a> {
    pub name: &'a [i8],
    pub has_arg: OptionArgument,
    /// Index identifying the destination of a flag assignment, if any.
    pub flag: Option<usize>,
    pub val: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ordering {
    Permute,
    StopAtOperand,
    ReturnOperands,
}

/// State for one argument scan. Set `optind` to zero to restart.
///
/// Pass `argv` starting with the program name. Parsing can reorder its
/// slots, but saved `optarg` values borrow the original bytes.
#[derive(Debug)]
pub struct Getopt<'a> {
    pub optind: i32,
    pub optarg: Option<&'a [i8]>,
    pub opterr: i32,
    pub optopt: i32,
    /// Table index selected by the current call, if it matched a long option.
    pub longindex: Option<i32>,
    /// Flag assignment `(destination, value)` for the caller to apply on this step.
    pub flag: Option<(usize, i32)>,
    order: Option<Ordering>,
    // Operands skipped before the current group of options.
    operands: Range<usize>,
    // Remaining bytes of a group of short options, including the terminator.
    cluster: &'a [i8],
}

impl Default for Getopt<'_> {
    fn default() -> Self {
        Self {
            optind: 1,
            optarg: None,
            opterr: 1,
            optopt: i32::from(b'?'),
            longindex: None,
            flag: None,
            order: None,
            operands: 1..1,
            cluster: &[],
        }
    }
}

impl<'a> Getopt<'a> {
    /// Creates an independent option parser.
    pub fn new() -> Self {
        Self::default()
    }

    /// Parses the next short option in `argv`.
    pub fn getopt(&mut self, argv: &mut [&'a [i8]], shortopts: &[i8]) -> i32 {
        self.next(argv, shortopts, None)
    }

    /// Parses the next short or long option in `argv`.
    ///
    /// Supply the table without a sentinel. A flag option returns zero and
    /// records the assignment in [`Self::flag`].
    pub fn getopt_long(
        &mut self,
        argv: &mut [&'a [i8]],
        shortopts: &[i8],
        longopts: &[LongOption<'_>],
    ) -> i32 {
        self.next(argv, shortopts, Some(longopts))
    }

    // Move each newly parsed group in front of the skipped operands. Doing
    // this at the next argument boundary keeps optind observable mid-group.
    fn permute(&mut self, argv: &mut [&[i8]]) {
        let end = self.optind as usize;
        let count = self.operands.len();
        argv[self.operands.start..end].rotate_left(count);
        self.operands = end - count..end;
    }

    fn next(
        &mut self,
        argv: &mut [&'a [i8]],
        shortopts: &[i8],
        longopts: Option<&[LongOption<'_>]>,
    ) -> i32 {
        self.longindex = None;
        self.flag = None;
        if self.order.is_none() {
            self.optopt = 0;
        }
        if argv.is_empty() {
            return -1;
        }
        self.optarg = None;
        let (mode, short) = match bytes(shortopts) {
            [b'+', rest @ ..] => (Some(Ordering::StopAtOperand), rest),
            [b'-', rest @ ..] => (Some(Ordering::ReturnOperands), rest),
            rest => (None, rest),
        };
        if self.optind == 0 || self.order.is_none() {
            self.optind = self.optind.max(1);
            self.operands = self.optind as usize..self.optind as usize;
            self.cluster = &[];
            self.order = Some(mode.unwrap_or_else(|| {
                if std::env::var_os("POSIXLY_CORRECT").is_some() {
                    Ordering::StopAtOperand
                } else {
                    Ordering::Permute
                }
            }));
        }
        let colon = short.starts_with(b":");
        let errors = Diagnostics {
            program: (self.opterr != 0 && !colon).then_some(argv[0]),
            missing: i32::from(if colon { b':' } else { b'?' }),
        };

        if self.cluster.is_empty() {
            // The caller may have moved optind back between calls.
            let index = self.optind as usize;
            self.operands.start = self.operands.start.min(index);
            self.operands.end = self.operands.end.min(index);
            if self.order == Some(Ordering::Permute) {
                self.permute(argv);
                while argv.get(self.optind as usize).is_some_and(|s| operand(s)) {
                    self.optind += 1;
                }
                self.operands.end = self.optind as usize;
            }
            let Some(&arg) = argv.get(self.optind as usize) else {
                if !self.operands.is_empty() {
                    self.optind = self.operands.start as i32;
                }
                return -1;
            };
            if arg.starts_with(bytemuck::cast_slice(b"--\0")) {
                self.optind += 1;
                self.permute(argv);
                self.operands.end = argv.len();
                self.optind = self.operands.start as i32;
                return -1;
            }
            if operand(arg) {
                if self.order == Some(Ordering::StopAtOperand) {
                    return -1;
                }
                self.optarg = Some(arg);
                self.optind += 1;
                return 1;
            }
            if let Some(table) = longopts {
                if arg[1] == b'-' as i8 {
                    self.optind += 1;
                    return self.long(argv, table, &arg[2..], b"--", errors);
                }
            }
            self.cluster = &arg[1..];
        }
        self.short(argv, short, longopts, errors)
    }

    fn short(
        &mut self,
        argv: &[&'a [i8]],
        short: &[u8],
        longopts: Option<&[LongOption<'_>]>,
        errors: Diagnostics<'_>,
    ) -> i32 {
        let option = self.cluster[0];
        self.cluster = &self.cluster[1..];
        if self.cluster[0] == 0 {
            self.cluster = &[];
            self.optind += 1;
        }
        let c = option as u8;
        let Some(index) = short
            .iter()
            .position(|&b| b == c && !matches!(b, b':' | b';'))
        else {
            errors.report(&[b"invalid option -- '", &[c], b"'"]);
            self.optopt = option.into();
            return i32::from(b'?');
        };
        let suffix = &short[index + 1..];
        let extension = longopts.filter(|_| c == b'W' && suffix.starts_with(b";"));
        if suffix.starts_with(b":") || extension.is_some() {
            let arg = if !self.cluster.is_empty() {
                self.optind += 1;
                std::mem::take(&mut self.cluster)
            } else if suffix.starts_with(b"::") {
                return option.into();
            } else if let Some(&next) = argv.get(self.optind as usize) {
                self.optind += 1;
                next
            } else {
                errors.report(&[b"option requires an argument -- '", &[c], b"'"]);
                self.optopt = option.into();
                return errors.missing;
            };
            if let Some(table) = extension {
                return self.long(argv, table, arg, b"-W ", errors);
            }
            self.optarg = Some(arg);
        }
        option.into()
    }

    fn long(
        &mut self,
        argv: &[&'a [i8]],
        table: &[LongOption<'_>],
        arg: &'a [i8],
        prefix: &[u8],
        errors: Diagnostics<'_>,
    ) -> i32 {
        let text = bytes(arg);
        let name = text.split(|&c| c == b'=').next().unwrap();
        let Some(index) = errors.resolve(table, prefix, text, name) else {
            self.optopt = 0;
            return i32::from(b'?');
        };
        let option = &table[index];
        if text.len() > name.len() {
            if option.has_arg == OptionArgument::None {
                errors.report(&[
                    b"option '",
                    prefix,
                    bytes(option.name),
                    b"' doesn't allow an argument",
                ]);
                self.optopt = option.val;
                return i32::from(b'?');
            }
            self.optarg = Some(&arg[name.len() + 1..]);
        } else if option.has_arg == OptionArgument::Required {
            let Some(&next) = argv.get(self.optind as usize) else {
                errors.report(&[
                    b"option '",
                    prefix,
                    bytes(option.name),
                    b"' requires an argument",
                ]);
                self.optopt = option.val;
                return errors.missing;
            };
            self.optarg = Some(next);
            self.optind += 1;
        }
        self.longindex = Some(index as i32);
        if let Some(flag) = option.flag {
            self.flag = Some((flag, option.val));
            0
        } else {
            option.val
        }
    }
}

fn bytes(s: &[i8]) -> &[u8] {
    bytemuck::cast_slice(&s[..crate::strlen(s)])
}

fn operand(arg: &[i8]) -> bool {
    arg[0] != b'-' as i8 || arg[1] == 0
}

struct Diagnostics<'a> {
    program: Option<&'a [i8]>,
    missing: i32,
}

impl Diagnostics<'_> {
    fn report(&self, parts: &[&[u8]]) {
        if let Some(program) = self.program {
            let mut stderr = io::stderr().lock();
            let _ = stderr.write_all(bytes(program));
            let _ = stderr.write_all(b": ");
            for part in parts {
                let _ = stderr.write_all(part);
            }
            let _ = stderr.write_all(b"\n");
        }
    }

    fn resolve(
        &self,
        table: &[LongOption<'_>],
        prefix: &[u8],
        text: &[u8],
        name: &[u8],
    ) -> Option<usize> {
        if let Some(index) = table.iter().position(|opt| bytes(opt.name) == name) {
            return Some(index);
        }
        let mut matches = table
            .iter()
            .enumerate()
            .filter(|(_, opt)| bytes(opt.name).starts_with(name));
        let Some((index, first)) = matches.next() else {
            self.report(&[b"unrecognized option '", prefix, text, b"'"]);
            return None;
        };
        // Abbreviations selecting multiple aliases of one action are valid.
        let mut different = matches
            .filter(|(_, opt)| {
                (opt.has_arg, opt.flag, opt.val) != (first.has_arg, first.flag, first.val)
            })
            .peekable();
        if different.peek().is_none() {
            return Some(index);
        }
        if self.program.is_some() {
            let mut names = Vec::new();
            for (_, opt) in std::iter::once((index, first)).chain(different) {
                names.extend_from_slice(b" '");
                names.extend_from_slice(prefix);
                names.extend_from_slice(bytes(opt.name));
                names.push(b'\'');
            }
            self.report(&[
                b"option '",
                prefix,
                text,
                b"' is ambiguous; possibilities:",
                &names,
            ]);
        }
        None
    }
}
