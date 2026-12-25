use std::fmt::Alignment;
use std::io::{self, ErrorKind, Write};

use super::super::Argument;
use super::{Base, Field, FormatSpec, Output, string_bytes};

struct Stream<'a, W: ?Sized> {
    writer: &'a mut W,
    count: i32,
}

impl<W: Write + ?Sized> Output for Stream<'_, W> {
    type Error = io::Error;

    fn field(&mut self, field: Field<'_>) -> io::Result<()> {
        let size = i32::try_from(field.len()).map_err(|_| ErrorKind::InvalidData)?;
        self.count = self.count.checked_add(size).ok_or(ErrorKind::InvalidData)?;
        field.write(|mut bytes| {
            while !bytes.is_empty() {
                match self.writer.write(bytes)? {
                    0 => return Err(ErrorKind::WriteZero.into()),
                    written => bytes = &bytes[written..],
                }
            }
            Ok(())
        })
    }
}

pub(in crate::stdio) fn write<W: Write + ?Sized>(
    writer: &mut W,
    format: &[i8],
    args: &[Argument<'_>],
) -> io::Result<i32> {
    let mut output = Stream { writer, count: 0 };
    let mut remaining = string_bytes(format, None).ok_or(ErrorKind::InvalidInput)?;
    let mut args = Arguments {
        values: args,
        next: 0,
        indexed: false,
    };

    while !remaining.is_empty() {
        let len = remaining
            .iter()
            .position(|&b| b == b'%')
            .unwrap_or(remaining.len());
        if len != 0 {
            FormatSpec::default().bytes(&mut output, &remaining[..len])?;
            remaining = &remaining[len..];
            continue;
        }
        remaining = &remaining[1..];
        if let Some(rest) = remaining.strip_prefix(b"%") {
            FormatSpec::default().bytes(&mut output, b"%")?;
            remaining = rest;
            continue;
        }
        let index = position(&mut remaining);
        let spec = parse_spec(&mut remaining, &mut args)?;
        let len = match remaining {
            [b'h', b'h', ..] | [b'l', b'l', ..] => 2,
            [b'h' | b'l' | b'j' | b'z' | b't' | b'L', ..] => 1,
            _ => 0,
        };
        let (length, rest) = remaining.split_at(len);
        let (&conversion, rest) = rest.split_first().ok_or(ErrorKind::InvalidInput)?;
        remaining = rest;
        spec.convert(&mut output, length, conversion, &mut args, index)?;
    }
    Ok(output.count)
}

struct Arguments<'a> {
    values: &'a [Argument<'a>],
    next: usize,
    indexed: bool,
}

impl<'a> Arguments<'a> {
    fn get(&mut self, position: Option<usize>) -> io::Result<Argument<'a>> {
        let index = match position {
            Some(n) if self.next == 0 && n > 0 => {
                self.indexed = true;
                n - 1
            }
            None if !self.indexed => {
                self.next += 1;
                self.next - 1
            }
            _ => return Err(ErrorKind::InvalidInput.into()),
        };
        self.values
            .get(index)
            .copied()
            .ok_or(ErrorKind::InvalidInput.into())
    }
}

impl Argument<'_> {
    fn integer(self) -> io::Result<i128> {
        match self {
            Self::Int(n) => Ok(n.into()),
            Self::UInt(n) => Ok(n.into()),
            Self::Long(n) => Ok(n.into()),
            Self::ULong(n) => Ok(n.into()),
            _ => Err(ErrorKind::InvalidInput.into()),
        }
    }
}

fn decimal(input: &mut &[u8]) -> Option<usize> {
    let mut n = 0_usize;
    let start = input.len();
    while let [digit @ b'0'..=b'9', tail @ ..] = *input {
        n = n.saturating_mul(10).saturating_add((digit - b'0') as usize);
        *input = tail;
    }
    (input.len() != start).then_some(n)
}

fn position(input: &mut &[u8]) -> Option<usize> {
    let mut rest = *input;
    let n = decimal(&mut rest)?;
    *input = rest.strip_prefix(b"$")?;
    Some(n)
}

fn amount(input: &mut &[u8], args: &mut Arguments<'_>) -> io::Result<i32> {
    if let Some(rest) = input.strip_prefix(b"*") {
        *input = rest;
        Ok(args.get(position(input))?.integer()? as i32)
    } else {
        i32::try_from(decimal(input).unwrap_or(0)).map_err(|_| ErrorKind::InvalidData.into())
    }
}

fn parse_spec(input: &mut &[u8], args: &mut Arguments<'_>) -> io::Result<FormatSpec> {
    let mut spec = FormatSpec::default();
    while let [flag, rest @ ..] = *input {
        match flag {
            b'-' => spec.alignment = Some(Alignment::Left),
            b'0' => spec.zero = true,
            b' ' => spec.space = true,
            b'+' => spec.plus = true,
            b'#' => spec.alternate = true,
            b'\'' => return Err(ErrorKind::Unsupported.into()),
            _ => break,
        }
        *input = rest;
    }
    let width = amount(input, args)?;
    if width < 0 {
        spec.alignment = Some(Alignment::Left);
    }
    spec.width = width.unsigned_abs() as usize;
    if let Some(rest) = input.strip_prefix(b".") {
        *input = rest;
        spec.precision = usize::try_from(amount(input, args)?).ok();
    }
    Ok(spec)
}

impl FormatSpec {
    fn convert<W: Write + ?Sized>(
        mut self,
        out: &mut Stream<'_, W>,
        length: &[u8],
        conversion: u8,
        args: &mut Arguments<'_>,
        index: Option<usize>,
    ) -> io::Result<()> {
        match conversion {
            b'd' | b'i' | b'o' | b'u' | b'x' | b'X' => {
                let n = args.get(index)?.integer()?;
                let signed = matches!(conversion, b'd' | b'i');
                let n = match (signed, length) {
                    (true, b"hh") => n as i8 as i128,
                    (false, b"hh") => n as u8 as i128,
                    (true, b"h") => n as i16 as i128,
                    (false, b"h") => n as u16 as i128,
                    (true, b"") => n as i32 as i128,
                    (false, b"") => n as u32 as i128,
                    (true, b"l" | b"ll" | b"j") => n as i64 as i128,
                    (false, b"l" | b"ll" | b"j") => n as u64 as i128,
                    (true, b"z" | b"t") => n as isize as i128,
                    (false, b"z" | b"t") => n as usize as i128,
                    _ => return Err(ErrorKind::InvalidInput.into()),
                };
                self.plus &= signed;
                self.space &= signed;
                let base = match conversion {
                    b'o' => Base::Octal,
                    b'x' => Base::LowerHex,
                    b'X' => Base::UpperHex,
                    _ => Base::Decimal,
                };
                self.integer(out, n.unsigned_abs(), n.is_negative(), base)
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' => {
                match (length, args.get(index)?) {
                    (b"" | b"l", Argument::Double(n)) => self.float(out, n, conversion),
                    (b"L", Argument::LongDouble(n)) => self.float(out, n, conversion),
                    _ => Err(ErrorKind::InvalidInput.into()),
                }
            }
            b'c' | b's' if length == b"l" => Err(ErrorKind::Unsupported.into()),
            b'p' | b'c' | b's' if !length.is_empty() => Err(ErrorKind::InvalidInput.into()),
            b'p' => {
                let Argument::Pointer(address) = args.get(index)? else {
                    return Err(ErrorKind::InvalidInput.into());
                };
                if address == 0 {
                    self.bytes(out, b"(nil)")
                } else {
                    self.alternate = true;
                    self.integer(out, address as u128, false, Base::LowerHex)
                }
            }
            b's' => {
                let Argument::String(value) = args.get(index)? else {
                    return Err(ErrorKind::InvalidInput.into());
                };
                let body = string_bytes(value, self.precision).ok_or(ErrorKind::InvalidInput)?;
                self.bytes(out, body)
            }
            b'c' => self.bytes(out, &[args.get(index)?.integer()? as u8]),
            b'h' | b'l' | b'j' | b'z' | b't' | b'L' => Err(ErrorKind::InvalidInput.into()),
            b'a'..=b'z' | b'A'..=b'Z' => Err(ErrorKind::Unsupported.into()),
            _ => Err(ErrorKind::InvalidInput.into()),
        }
    }
}
