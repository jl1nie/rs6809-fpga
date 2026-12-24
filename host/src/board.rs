//! The board at the other end of the line. One thread owns the port: it
//! answers the disk's requests itself and hands the rest on.
use crate::image::{Image, SECTOR};
use crate::proto::*;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

pub const BASE_BAUD: u32 = 115_200;
const CHUNK: usize = 128;
/// The newest; 1 asks for one sector at a time.
const PROTOCOL: u8 = 2;
/// How long a read waits for bytes, and so how long a key may wait.
const POLL: Duration = Duration::from_millis(5);

pub enum Port {
    Serial(Box<dyn serialport::SerialPort>),
    /// The simulation (sim_mc09 -t PORT).
    Tcp(TcpStream),
}

impl Port {
    pub fn open(name: &str) -> io::Result<Port> {
        if let Some(addr) = name.strip_prefix("tcp:") {
            let s = TcpStream::connect(addr)?;
            s.set_nodelay(true)?;
            s.set_read_timeout(Some(POLL))?;
            Ok(Port::Tcp(s))
        } else {
            Ok(Port::Serial(serialport::new(name, BASE_BAUD).timeout(POLL).open()?))
        }
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let r = match self {
            Port::Serial(p) => p.read(buf),
            Port::Tcp(s) => match s.read(buf) {
                Ok(0) => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the simulation has ended")),
                r => r,
            },
        };
        match r {
            Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => Ok(0),
            r => r,
        }
    }

    fn write(&mut self, mut data: &[u8]) -> io::Result<()> {
        // A serial write may take only a part before its short timeout.
        let end = Instant::now() + Duration::from_secs(5);
        while !data.is_empty() {
            let r = match self {
                Port::Serial(p) => p.write(data),
                Port::Tcp(s) => s.write(data),
            };
            match r {
                Ok(n) => data = &data[n..],
                Err(e) if e.kind() == io::ErrorKind::TimedOut && Instant::now() < end => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn set_baud(&mut self, baud: u32) -> io::Result<()> {
        match self {
            Port::Serial(p) => {
                p.flush()?;
                p.set_baud_rate(baud)?;
                Ok(())
            }
            Port::Tcp(_) => Ok(()), // the simulation follows the board by itself
        }
    }
}

/// A sector coming in for writing.
struct Incoming {
    tag: u8,
    lba: [u8; 4],
    chunks: [Option<Vec<u8>>; 4],
}

pub struct Board {
    port: Port,
    parser: Parser,
    pub image: Option<Image>,
    incoming: Option<Incoming>,
    reply: Option<(u8, Vec<u8>)>,
    /// Clocks per bit at the power-on speed, as the board says.
    base_div: u16,
    /// Console output and, for the ICE, the line without the disk's frames.
    /// The board takes keys in frames: the USB chip may put a false
    /// character before what it sends, which is not to become a key.
    framed: bool,
    ice_in: Parser,
    pub console: Vec<u8>,
    pub ice: Vec<u8>,
}

impl Board {
    pub fn new(port: Port, image: Option<Image>) -> Board {
        Board {
            port,
            parser: Parser::default(),
            image,
            incoming: None,
            reply: None,
            base_div: 0,
            framed: false,
            ice_in: Parser::default(),
            console: Vec::new(),
            ice: Vec::new(),
        }
    }

    pub fn raw(&mut self, data: &[u8]) -> io::Result<()> {
        self.port.write(data)
    }

    pub fn type_text(&mut self, text: &[u8]) -> io::Result<()> {
        if !self.framed {
            return self.raw(&quoted(text));
        }
        let keys: Vec<u8> = text.iter().flat_map(|k| checked_frame(C_KEY, &[*k])).collect();
        self.raw(&keys)
    }

    /// What an ICE sends: commands, and keys for the console.
    pub fn from_ice(&mut self, line: &[u8]) -> io::Result<()> {
        for item in self.ice_in.feed(line) {
            match item {
                Item::Text(t) => self.type_text(&t)?,
                Item::Frame(code, data) => self.raw(&frame(code, &data))?,
            }
        }
        Ok(())
    }

    /// Take what has come, waiting a moment if there is nothing.
    pub fn pump(&mut self) -> io::Result<()> {
        let mut buf = [0; 4096];
        let n = self.port.read(&mut buf)?;
        for item in self.parser.feed(&buf[..n]) {
            match item {
                Item::Text(t) => {
                    self.ice.extend(quoted(&t));
                    self.console.extend(t);
                }
                Item::Frame(code, data) if code < 0x80 => self.ice.extend(frame(code, &data)),
                // damaged: the board asks again
                Item::Frame(_, data) if data.len() < 3 || crc16(&data) != 0 => {}
                Item::Frame(code, data) => self.disk(code, &data[..data.len() - 2])?,
            }
        }
        Ok(())
    }

    fn disk(&mut self, code: u8, d: &[u8]) -> io::Result<()> {
        match (code, &mut self.image) {
            (B_HELLO | B_BAUD, _) => self.reply = Some((code, d.to_vec())),
            (B_READ, Some(image)) if d.len() == 5 || d.len() == 6 => {
                let lba = u32::from_be_bytes([d[1], d[2], d[3], d[4]]);
                let count = d.get(5).map_or(1, |n| (*n).clamp(1, 4));
                let mut out = Vec::with_capacity(usize::from(count) * (SECTOR + 32));
                for n in 0..count {
                    let sector = image.read(lba.wrapping_add(n.into()))?;
                    // OS-9's sectors are the same 256 bytes twice
                    let twice = d.len() == 6 && sector[..SECTOR / 2] == sector[SECTOR / 2..];
                    for (i, part) in sector.chunks(CHUNK).enumerate().take(if twice { 2 } else { 4 }) {
                        let mut data = vec![d[0], u8::from(twice) << 7 | n << 2 | i as u8];
                        data.extend_from_slice(part);
                        out.extend(checked_frame(C_DATA, &data));
                    }
                }
                self.port.write(&out)?;
            }
            (B_WRITE, Some(image)) if d.len() == 6 + CHUNK && d[1] < 4 => {
                let (tag, lba) = (d[0], [d[2], d[3], d[4], d[5]]);
                // a new request ends an older one
                let inc = match &mut self.incoming {
                    Some(i) if i.tag == tag && i.lba == lba => i,
                    other => other.insert(Incoming { tag, lba, chunks: Default::default() }),
                };
                inc.chunks[d[1] as usize] = Some(d[6..].to_vec());
                if inc.chunks.iter().all(Option::is_some) {
                    let sector: Vec<u8> = inc.chunks.iter().flatten().flatten().copied().collect();
                    self.incoming = None;
                    image.write(u32::from_be_bytes(lba), &sector)?;
                    self.port.write(&checked_frame(C_ACK, &[tag, 0]))?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn ask(&mut self, code: u8, data: &[u8], want: u8, ms: u64) -> io::Result<Option<Vec<u8>>> {
        self.reply = None;
        self.port.write(&checked_frame(code, data))?;
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            self.pump()?;
            if let Some((c, d)) = self.reply.take() {
                if c == want {
                    return Ok(Some(d));
                }
            }
        }
        Ok(None)
    }

    fn set_baud(&mut self, baud: u32) -> io::Result<()> {
        self.port.set_baud(baud)?;
        self.parser = Parser::default(); // what came at the wrong speed is noise
        Ok(())
    }

    /// Find the board's speed, go to `baud` and take over the disk.
    /// Returns the speed, or None if the board does not answer.
    pub fn attach(&mut self, baud: u32, reset: bool) -> io::Result<Option<u32>> {
        for attempt in 0..3 {
            if attempt == 2 {
                // ends a frame cut off by a program that was here before
                self.raw(&[0; 260])?;
            }
            for start in [BASE_BAUD, baud] {
                let mut now = start;
                self.set_baud(now)?;
                let Some(hello) = self.ask(C_HELLO, &[5], B_HELLO, 600)? else { continue };
                if hello.len() != 4 || !(1..=PROTOCOL).contains(&hello[0]) {
                    return Err(io::Error::other(format!("the board's disk protocol is {:?}, this program's {PROTOCOL}", hello.first())));
                }
                self.base_div = u16::from_be_bytes([hello[2], hello[3]]);
                self.framed = hello[1] & 2 != 0;
                if now != baud {
                    let div = (f64::from(self.base_div) * f64::from(BASE_BAUD) / f64::from(baud)).round().max(8.0) as u16;
                    if self.ask(C_BAUD, &div.to_be_bytes(), B_BAUD, 600)?.is_some() {
                        self.set_baud(baud)?;
                        std::thread::sleep(Duration::from_millis(20));
                        // the board goes back by itself when this does not get through
                        for _ in 0..3 {
                            if self.ask(C_HELLO, &[5], B_HELLO, 120)?.is_some() {
                                now = baud;
                                break;
                            }
                        }
                        if now != baud {
                            std::thread::sleep(Duration::from_millis(800));
                            self.set_baud(now)?;
                        }
                    }
                    if self.ask(C_HELLO, &[5], B_HELLO, 600)?.is_none() {
                        continue;
                    }
                }
                // What came while the speeds differed is noise, not text. The
                // USB chip hands it on up to 16 ms later.
                let end = Instant::now() + Duration::from_millis(40);
                while Instant::now() < end {
                    self.pump()?;
                }
                self.console.clear();
                // no answer: the speeds differ after all
                if reset && self.ask(C_HELLO, &[7], B_HELLO, 600)?.is_none() {
                    continue;
                }
                return Ok(Some(now));
            }
        }
        Ok(None)
    }

    pub fn reset(&mut self) -> io::Result<bool> {
        Ok(self.ask(C_HELLO, &[7], B_HELLO, 600)?.is_some())
    }

    /// Back to the power-on speed, for other terminal programs.
    pub fn leave(&mut self) -> io::Result<()> {
        if self.base_div != 0 {
            // keys as they are again
            self.ask(C_HELLO, &[1], B_HELLO, 600)?;
            self.framed = false;
            let div = self.base_div.to_be_bytes();
            if self.ask(C_BAUD, &div, B_BAUD, 600)?.is_some() {
                // The machine may go on sending: the USB chip has to follow.
                self.set_baud(BASE_BAUD)?;
            }
        }
        Ok(())
    }
}
