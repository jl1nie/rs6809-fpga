//! The line shared by the console, the ICE and the disk (common/dbg_link.v,
//! common/serial_disk.v): console bytes as they are, DLE doubled, and
//! frames DLE code len data.

pub const DLE: u8 = 0x10;
// to the board
pub const C_HELLO: u8 = 0x80;
pub const C_DATA: u8 = 0x81;
pub const C_ACK: u8 = 0x82;
pub const C_BAUD: u8 = 0x83;
pub const C_KEY: u8 = 0x84;
// from the board
pub const B_HELLO: u8 = 0x90;
pub const B_READ: u8 = 0x91;
pub const B_WRITE: u8 = 0x92;
pub const B_BAUD: u8 = 0x93;

/// CRC-16/CCITT, initially FFFF. Over data and its CRC the result is 0.
pub fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0xffff, |mut c: u16, &b| {
        c ^= u16::from(b) << 8;
        for _ in 0..8 {
            c = if c & 0x8000 != 0 { c << 1 ^ 0x1021 } else { c << 1 };
        }
        c
    })
}

pub fn frame(code: u8, data: &[u8]) -> Vec<u8> {
    let mut v = vec![DLE, code, data.len() as u8];
    v.extend_from_slice(data);
    v
}

/// A frame of the disk protocol: with the CRC.
pub fn checked_frame(code: u8, data: &[u8]) -> Vec<u8> {
    let mut d = data.to_vec();
    d.extend_from_slice(&crc16(data).to_be_bytes());
    frame(code, &d)
}

pub fn quoted(text: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(text.len());
    for &b in text {
        v.push(b);
        if b == DLE {
            v.push(b);
        }
    }
    v
}

#[derive(Debug, PartialEq)]
pub enum Item {
    Text(Vec<u8>),
    Frame(u8, Vec<u8>),
}

/// Splits one direction of the line into console bytes and frames.
#[derive(Default)]
pub struct Parser {
    state: State,
}

#[derive(Default)]
enum State {
    #[default]
    Text,
    Dle,
    Len(u8),
    Data(u8, usize, Vec<u8>),
}

impl Parser {
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<Item> {
        let mut out = Vec::new();
        let mut text = Vec::new();
        for &b in chunk {
            self.state = match std::mem::take(&mut self.state) {
                State::Text if b == DLE => State::Dle,
                State::Text => {
                    text.push(b);
                    State::Text
                }
                State::Dle if b == DLE => {
                    text.push(b);
                    State::Text
                }
                State::Dle => State::Len(b),
                State::Len(code) if b == 0 => {
                    flush(&mut text, &mut out);
                    out.push(Item::Frame(code, Vec::new()));
                    State::Text
                }
                State::Len(code) => State::Data(code, b as usize, Vec::with_capacity(b as usize)),
                State::Data(code, need, mut data) => {
                    data.push(b);
                    if data.len() == need {
                        flush(&mut text, &mut out);
                        out.push(Item::Frame(code, data));
                        State::Text
                    } else {
                        State::Data(code, need, data)
                    }
                }
            };
        }
        flush(&mut text, &mut out);
        out
    }
}

fn flush(text: &mut Vec<u8>, out: &mut Vec<Item>) {
    if !text.is_empty() {
        out.push(Item::Text(std::mem::take(text)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc() {
        assert_eq!(crc16(b"123456789"), 0x29b1);
        let f = checked_frame(C_ACK, &[7, 0]);
        assert_eq!(crc16(&f[3..]), 0);
    }

    #[test]
    fn parser_takes_any_split() {
        let mut line = b"ab".to_vec();
        line.extend(quoted(&[DLE, b'c']));
        line.extend(frame(b'k', &[]));
        line.extend(frame(B_READ, &[DLE, 1, DLE]));
        line.push(b'd');
        let mut whole = Parser::default();
        assert_eq!(
            whole.feed(&line),
            vec![
                Item::Text(b"ab\x10c".to_vec()),
                Item::Frame(b'k', vec![]),
                Item::Frame(B_READ, vec![DLE, 1, DLE]),
                Item::Text(b"d".to_vec()),
            ]
        );
        let mut single = Parser::default();
        let (mut text, mut frames) = (Vec::new(), 0);
        for b in line {
            for i in single.feed(&[b]) {
                match i {
                    Item::Text(t) => text.extend(t),
                    Item::Frame(..) => frames += 1,
                }
            }
        }
        assert_eq!((text.as_slice(), frames), (&b"ab\x10cd"[..], 2));
    }
}
