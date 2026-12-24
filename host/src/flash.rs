//! The Tang Nano 20K's configuration flash, over JTAG: write a bitstream that
//! starts at power-on, save what is there, write it back.
//!
//! Windows: through FTDI's own driver (ftd2xx.dll), which the serial port
//! uses too, so nothing is to be installed. Elsewhere: openFPGALoader.
//! The FPGA passes SPI on to the flash after instruction 16; the way there is
//! openFPGALoader's (gowin.cpp, Apache-2.0). GPL-3.0-or-later.
#![cfg_attr(not(windows), allow(dead_code))]
use std::io;

/// The configuration flash: 64 Mbit.
pub const SIZE: usize = 8 << 20;
pub const IDCODE: u32 = 0x0000081b;
const BLOCK: usize = 65536;
const PAGE: usize = 256;

/// What is being done, and how much of it (0 to 1).
pub type Progress<'a> = &'a mut dyn FnMut(&str, f32);

fn fail<T>(m: impl Into<String>) -> io::Result<T> {
    Err(io::Error::other(m.into()))
}

/// The bytes for the flash from a file: a Gowin bitstream (.fs, text), or a
/// saved flash (as it is).
pub fn image(file: &[u8]) -> io::Result<Vec<u8>> {
    if !file.starts_with(b"//") {
        // a bitstream has its preamble near the start, also in a saved flash
        if file.is_empty() || file.len() > SIZE {
            return fail("not a bitstream (.fs) and not a saved flash");
        }
        if !file[..file.len().min(4096)].windows(2).any(|w| w == [0xa5, 0xc3]) {
            return fail("no Gowin bitstream in this file");
        }
        return Ok(file.to_vec());
    }
    let mut out = Vec::with_capacity(file.len() / 8);
    let (mut id, mut data, mut footer) = (None, false, false);
    for line in file.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() || line.starts_with(b"//") {
            continue;
        }
        if line.len() % 8 != 0 || !line.iter().all(|c| matches!(c, b'0' | b'1')) {
            return fail("damaged bitstream file");
        }
        let start = out.len();
        out.extend(line.chunks(8).map(|c| c.iter().fold(0, |v, b| v << 1 | (b - b'0'))));
        let l = &out[start..];
        if !data {
            match l[0] {
                0x06 if l.len() == 8 => id = Some(u32::from_be_bytes([l[4], l[5], l[6], l[7]])),
                0x3b => data = true,
                _ => {}
            }
        } else {
            footer |= l[0] == 0x0a && l.len() == 8;
        }
    }
    match id {
        Some(IDCODE) if data && footer && out.len() <= SIZE => Ok(out),
        Some(IDCODE) => fail("the bitstream file is cut short"),
        Some(id) => fail(format!("a bitstream for another FPGA (ID {id:08x})")),
        None => fail("no FPGA ID in the bitstream file"),
    }
}

/// The line to the FTDI chip's MPSSE.
trait Wire {
    fn write(&mut self, data: &[u8]) -> io::Result<()>;
    fn read(&mut self, n: usize) -> io::Result<Vec<u8>>;
}

/// JTAG, always left in Run-Test/Idle; commands are collected until something is read.
struct Jtag<W: Wire> {
    wire: W,
    out: Vec<u8>,
}

const STATUS_ERASED: u32 = 1 << 5;
const STATUS_DONE: u32 = 1 << 13;
const CLOCK: usize = 6_000_000;

impl<W: Wire> Jtag<W> {
    fn new(wire: W) -> io::Result<Self> {
        let mut j = Jtag { wire, out: Vec::new() };
        // pins: TCK, TDI, TMS out; 12 MHz / 2; no loopback; Reset, then Idle
        j.out.extend([0x80, 0x08, 0x0b, 0x86, 0, 0, 0x85]);
        j.tms(0b011_1111, 7);
        j.flush()?;
        Ok(j)
    }

    fn tms(&mut self, bits: u8, n: u8) {
        self.out.extend([0x4b, n - 1, bits]);
    }

    fn flush(&mut self) -> io::Result<()> {
        self.wire.write(&std::mem::take(&mut self.out))
    }

    /// Whole bytes, low bit first, from a Shift state to Idle.
    fn shift(&mut self, tx: &[u8], read: bool) -> io::Result<Vec<u8>> {
        let (last, body) = tx.split_last().expect("never empty");
        let r = if read { 0x20 } else { 0 };
        for part in body.chunks(65536) {
            let n = part.len() - 1;
            self.out.extend([0x19 | r, n as u8, (n >> 8) as u8]);
            self.out.extend(part);
        }
        self.out.extend([0x1b | r, 6, last & 0x7f]);
        self.out.extend([0x4b | r, 0, 1 | last & 0x80]); // the last bit goes with TMS
        self.tms(0b01, 2);
        if !read {
            return if self.out.len() > 60000 { self.flush().map(|()| Vec::new()) } else { Ok(Vec::new()) };
        }
        self.out.push(0x87);
        self.flush()?;
        let mut rx = self.wire.read(tx.len() + 1)?;
        let top = rx.pop().unwrap() & 0x80;
        let end = rx.last_mut().unwrap();
        *end = *end >> 1 | top;
        Ok(rx)
    }

    fn idle(&mut self, clocks: usize) {
        for part in vec![0; clocks.div_ceil(8)].chunks(65536) {
            let n = part.len() - 1;
            self.out.extend([0x19, n as u8, (n >> 8) as u8]);
            self.out.extend(part);
        }
    }

    fn command(&mut self, c: u8) -> io::Result<()> {
        self.tms(0b0011, 4);
        self.shift(&[c], false)?;
        self.idle(8);
        Ok(())
    }

    fn register(&mut self, c: u8) -> io::Result<u32> {
        self.command(c)?;
        self.tms(0b001, 3);
        let r = self.shift(&[0xff; 4], true)?;
        Ok(u32::from_le_bytes(r.try_into().unwrap()))
    }

    /// Clears the FPGA, as its design may use the flash's pins.
    fn stop_fpga(&mut self) -> io::Result<()> {
        if self.register(0x41)? & 1 != 0 {
            // after a bad start from the flash (openFPGALoader's gw2a_force_state)
            for c in [0x3a, 0, 0x11, 0x3a, 0, 0x11, 0x15, 0x3c, 0x02, 0x3a, 0x02, 0x11, 0x02, 0x11] {
                self.command(c)?;
            }
        }
        for c in [0x15, 0x05, 0x02] {
            self.command(c)?;
        }
        let mut erased = false;
        for _ in 0..200 {
            erased = self.register(0x41)? & STATUS_ERASED != 0;
            if erased {
                break;
            }
        }
        for c in [0x09, 0x02, 0x3a, 0x02] {
            self.command(c)?;
        }
        if !erased || self.register(0x41)? & STATUS_DONE != 0 {
            return fail("the FPGA does not stop");
        }
        Ok(())
    }

    /// One SPI transfer to the flash; `n` bytes come back after `tx`.
    fn spi(&mut self, tx: &[u8], n: usize) -> io::Result<Vec<u8>> {
        self.command(0x16)?;
        self.tms(0b010101, 6); // to Shift-DR by way of Pause-DR
        let mut out: Vec<u8> = tx.iter().map(|b| b.reverse_bits()).collect();
        if n == 0 {
            return self.shift(&out, false);
        }
        // what comes back is one bit late
        out.resize(tx.len() + n + 1, 0);
        let rx = self.shift(&out, true)?;
        Ok(rx[tx.len()..].windows(2).map(|w| (w[0] >> 1 | w[1] << 7).reverse_bits()).collect())
    }
}

struct Flash<W: Wire>(Jtag<W>);

impl<W: Wire> Flash<W> {
    /// Checks for the right FPGA, and stops it.
    fn new(wire: W) -> io::Result<Self> {
        let mut j = Jtag::new(wire)?;
        let id = j.register(0x11)?;
        if id != IDCODE {
            return fail(format!("no Tang Nano 20K's FPGA on JTAG (ID {id:08x}, not {IDCODE:08x})"));
        }
        j.stop_fpga()?;
        let mut f = Flash(j);
        f.0.spi(&[0xab], 0)?; // wakes it up
        f.0.idle(CLOCK / 10000);
        let id = f.0.spi(&[0x9f], 3)?;
        if id[2] != 0x17 {
            f.start_fpga()?;
            return fail(format!("the flash does not answer as 64 Mbit (ID {id:02x?})"));
        }
        Ok(f)
    }

    /// The FPGA takes its design from the flash.
    fn start_fpga(&mut self) -> io::Result<()> {
        self.0.command(0x3c)?;
        self.0.command(0x02)?;
        self.0.flush()
    }

    fn ready(&mut self, tries: usize) -> io::Result<()> {
        for _ in 0..tries {
            if self.0.spi(&[0x05], 1)?[0] & 1 == 0 {
                return Ok(());
            }
        }
        fail("the flash stays busy")
    }

    fn read(&mut self, len: usize, what: &str, p: Progress) -> io::Result<Vec<u8>> {
        let mut v = Vec::with_capacity(len);
        while v.len() < len {
            p(what, v.len() as f32 / len as f32);
            let n = (len - v.len()).min(32768);
            let a = (v.len() as u32).to_be_bytes();
            v.extend(self.0.spi(&[0x03, a[1], a[2], a[3]], n)?);
        }
        Ok(v)
    }

    fn write(&mut self, data: &[u8], p: Progress) -> io::Result<()> {
        if self.0.spi(&[0x05], 1)?[0] & 0x7c != 0 {
            return fail("the flash is write-protected");
        }
        // whole blocks, so that nothing of an older design is left behind
        let blocks = data.len().div_ceil(BLOCK);
        for b in 0..blocks {
            p("Erasing", b as f32 / blocks as f32);
            self.0.spi(&[0x06], 0)?;
            self.0.spi(&[0xd8, b as u8, 0, 0], 0)?;
            self.ready(4000)?;
        }
        let mut have = vec![0xff; data.len()];
        for _ in 0..3 {
            let pages = data.len().div_ceil(PAGE);
            for (i, (d, h)) in data.chunks(PAGE).zip(have.chunks(PAGE)).enumerate() {
                if d == h {
                    continue;
                }
                p("Writing", i as f32 / pages as f32);
                let a = ((i * PAGE) as u32).to_be_bytes();
                self.0.spi(&[0x06], 0)?;
                self.0.spi(&[&[0x02, a[1], a[2], a[3]], d].concat(), 0)?;
                self.0.idle(CLOCK / 1000 * 3); // a page's longest time
            }
            self.ready(100)?;
            have = self.read(data.len(), "Checking", p)?;
            if have == data {
                return Ok(());
            }
        }
        fail("the flash does not keep what is written; the board may not start by itself until it is written again")
    }
}

fn write_wire(wire: impl Wire, data: &[u8], p: Progress) -> io::Result<()> {
    p("Connecting", 0.0);
    let mut f = Flash::new(wire)?;
    let end = f.write(data, p);
    end.and(f.start_fpga())
}

fn read_wire(wire: impl Wire, p: Progress) -> io::Result<Vec<u8>> {
    p("Connecting", 0.0);
    let mut f = Flash::new(wire)?;
    let v = f.read(SIZE, "Reading", p);
    f.start_fpga()?;
    v
}

/// Writes `file` (see `image`), checks it, and starts the FPGA from it.
#[cfg(windows)]
pub fn write(file: &[u8], p: Progress) -> io::Result<()> {
    let data = image(file)?;
    write_wire(d2xx::Ftdi::open()?, &data, p)
}

/// All of the flash, to write back later.
#[cfg(windows)]
pub fn save(p: Progress) -> io::Result<Vec<u8>> {
    read_wire(d2xx::Ftdi::open()?, p)
}

#[cfg(not(windows))]
fn loader(args: &[&str]) -> io::Result<()> {
    let o = std::process::Command::new("openFPGALoader").args(["-b", "tangnano20k"]).args(args).output();
    match o {
        Err(e) if e.kind() == io::ErrorKind::NotFound => fail("needs openFPGALoader on the PATH"),
        Err(e) => Err(e),
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => {
            let all = [o.stdout, o.stderr].concat();
            let text = String::from_utf8_lossy(&all);
            fail(format!("openFPGALoader: {}", text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("failed")))
        }
    }
}

#[cfg(not(windows))]
fn temporary() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("tn20k-flash-{}.bin", std::process::id()))
}

#[cfg(not(windows))]
pub fn write(file: &[u8], p: Progress) -> io::Result<()> {
    let data = image(file)?;
    p("Writing with openFPGALoader", 0.0);
    let t = temporary();
    std::fs::write(&t, data)?;
    let end = loader(&["-f", "--verify", "--file-type", "bin", &t.to_string_lossy()]);
    let _ = std::fs::remove_file(&t);
    end
}

#[cfg(not(windows))]
pub fn save(p: Progress) -> io::Result<Vec<u8>> {
    p("Reading with openFPGALoader", 0.0);
    let t = temporary();
    let end = loader(&["--dump-flash", "--file-size", &SIZE.to_string(), &t.to_string_lossy()]).and_then(|()| std::fs::read(&t));
    let _ = std::fs::remove_file(&t);
    end
}

#[cfg(windows)]
mod d2xx {
    use super::{fail, Wire};
    use libloading::{Library, Symbol};
    use std::ffi::c_void;
    use std::io;
    use std::ptr::null_mut;
    use std::time::{Duration, Instant};

    type Handle = *mut c_void;

    pub struct Ftdi {
        dll: Library,
        h: Handle,
    }

    macro_rules! ft {
        ($dll:expr, $name:literal, ($($t:ty),*), $($a:expr),*) => {{
            // SAFETY: the prototypes are those of FTDI's ftd2xx.h
            let status = unsafe {
                let f: Symbol<unsafe extern "system" fn($($t),*) -> u32> = $dll.get($name).map_err(io::Error::other)?;
                f($($a),*)
            };
            if status == 0 { Ok(()) } else { fail(format!("{}: FTDI error {status}", $name.escape_ascii())) }
        }};
    }

    impl Ftdi {
        /// Channel A of the one Tang Nano 20K.
        pub fn open() -> io::Result<Ftdi> {
            // SAFETY: FTDI's driver library, from the system's directory only
            let dll: Library = unsafe { libloading::os::windows::Library::load_with_flags("ftd2xx.dll", libloading::os::windows::LOAD_LIBRARY_SEARCH_SYSTEM32) }
                .map_err(|_| io::Error::other("FTDI's driver is missing. Windows Update installs it when the board is connected; or get it from https://ftdichip.com/drivers/"))?
                .into();
            let mut n = 0u32;
            ft!(dll, b"FT_CreateDeviceInfoList", (*mut u32), &mut n)?;
            let mut found = Vec::new();
            for i in 0..n {
                let (mut flags, mut kind, mut id, mut loc, mut h) = (0u32, 0u32, 0u32, 0u32, null_mut());
                let (mut serial, mut name) = ([0u8; 16], [0u8; 64]);
                ft!(dll, b"FT_GetDeviceInfoDetail", (u32, *mut u32, *mut u32, *mut u32, *mut u32, *mut u8, *mut u8, *mut Handle),
                    i, &mut flags, &mut kind, &mut id, &mut loc, serial.as_mut_ptr(), name.as_mut_ptr(), &mut h)?;
                let len = serial.iter().position(|c| *c == 0).unwrap_or(15);
                if flags & 1 != 0 && id == 0 {
                    return fail("the board's JTAG is in use by another program (Gowin Programmer?)");
                }
                if id == 0x0403_6010 && serial[..len].ends_with(b"A") {
                    found.push(serial);
                }
            }
            let mut serial = match found[..] {
                [s] => s,
                [] => return fail("no Tang Nano 20K found"),
                _ => return fail("more than one board; connect only the Tang Nano 20K to be written"),
            };
            let mut h = null_mut();
            ft!(dll, b"FT_OpenEx", (*mut u8, u32, *mut Handle), serial.as_mut_ptr(), 1, &mut h)
                .map_err(|_| io::Error::other("the board's JTAG is in use by another program"))?;
            let mut f = Ftdi { dll, h };
            ft!(f.dll, b"FT_ResetDevice", (Handle), h)?;
            ft!(f.dll, b"FT_SetUSBParameters", (Handle, u32, u32), h, 65536, 65536)?;
            ft!(f.dll, b"FT_SetTimeouts", (Handle, u32, u32), h, 1000, 5000)?;
            ft!(f.dll, b"FT_SetLatencyTimer", (Handle, u8), h, 1)?;
            f.mode(0)?;
            f.mode(2)?; // MPSSE
            ft!(f.dll, b"FT_Purge", (Handle, u32), h, 3)?;
            Ok(f)
        }

        fn mode(&mut self, m: u8) -> io::Result<()> {
            ft!(self.dll, b"FT_SetBitMode", (Handle, u8, u8), self.h, 0x0b, m)
        }
    }

    impl Wire for Ftdi {
        fn write(&mut self, data: &[u8]) -> io::Result<()> {
            for part in data.chunks(16384) {
                let mut n = 0u32;
                ft!(self.dll, b"FT_Write", (Handle, *const u8, u32, *mut u32), self.h, part.as_ptr(), part.len() as u32, &mut n)?;
                if n as usize != part.len() {
                    return fail("the board stopped taking data");
                }
            }
            Ok(())
        }

        fn read(&mut self, n: usize) -> io::Result<Vec<u8>> {
            let (mut v, end) = (vec![0; n], Instant::now() + Duration::from_secs(5));
            let mut have = 0;
            while have < n {
                let mut got = 0u32;
                ft!(self.dll, b"FT_Read", (Handle, *mut u8, u32, *mut u32), self.h, v[have..].as_mut_ptr(), (n - have) as u32, &mut got)?;
                have += got as usize;
                if have < n && Instant::now() > end {
                    return fail("the board does not answer on JTAG");
                }
            }
            Ok(v)
        }
    }

    impl Drop for Ftdi {
        fn drop(&mut self) {
            let _ = self.mode(0);
            let _: io::Result<()> = (|| ft!(self.dll, b"FT_Close", (Handle), self.h))();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// The MPSSE, the FPGA's TAP and the flash behind it, bit by bit.
    struct Chip {
        id: u32,
        tap: usize,
        ir: u8,
        shift: u64,
        dr_in: Vec<bool>,
        late: bool,
        answer: Vec<bool>,
        erased: bool,
        flash: Vec<u8>,
        enabled: bool,
        /// This many page writes get lost.
        lose: usize,
        reply: Vec<u8>,
    }

    // Reset 0, Idle 1, DR: Select 2 Capture 3 Shift 4 Exit1 5 Pause 6 Exit2 7 Update 8, IR: 9 to 15
    const NEXT: [[usize; 2]; 16] = [
        [1, 0], [1, 2], [3, 9], [4, 5], [4, 5], [6, 8], [6, 7], [4, 8], [1, 2],
        [10, 0], [11, 12], [11, 12], [13, 15], [13, 14], [11, 15], [1, 2],
    ];

    impl Chip {
        fn new() -> Chip {
            Chip { id: IDCODE, tap: 0, ir: 0, shift: 0, dr_in: vec![], late: false, answer: vec![], erased: false, flash: vec![0x5a; SIZE], enabled: false, lose: 0, reply: vec![] }
        }

        fn clock(&mut self, tms: bool, tdi: bool) -> bool {
            let mut tdo = false;
            match self.tap {
                3 => {
                    self.shift = match self.ir {
                        0x11 => self.id.into(),
                        0x41 => u64::from(self.erased) << 5 | u64::from(!self.erased) << 13,
                        _ => 0,
                    };
                    self.dr_in.clear();
                    self.answer.clear();
                    self.late = false;
                }
                4 if self.ir == 0x16 => {
                    // the flash's bit is seen one clock later
                    tdo = std::mem::replace(&mut self.late, self.answer.get(self.dr_in.len()).copied().unwrap_or(false));
                    self.dr_in.push(tdi);
                    if self.dr_in.len() % 8 == 0 {
                        self.spi_byte();
                    }
                }
                4 => {
                    tdo = self.shift & 1 != 0;
                    self.shift = self.shift >> 1 | u64::from(tdi) << 31;
                }
                8 if self.ir == 0x16 => self.spi_end(),
                11 => self.shift = self.shift >> 1 & 0x7f | u64::from(tdi) << 7,
                _ => {}
            }
            self.tap = NEXT[self.tap][usize::from(tms)];
            if self.tap == 15 {
                self.ir = self.shift as u8;
                match self.ir {
                    0x05 => self.erased = true,
                    0x3c => self.erased = false,
                    _ => {}
                }
            }
            tdo
        }

        fn sent(&self) -> Vec<u8> {
            self.dr_in.chunks_exact(8).map(|c| c.iter().fold(0, |v, b| v << 1 | u8::from(*b))).collect()
        }

        fn say(&mut self, b: u8) {
            self.answer.resize(self.dr_in.len(), false);
            self.answer.extend((0..8).rev().map(|i| b >> i & 1 != 0));
        }

        fn spi_byte(&mut self) {
            assert!(self.erased, "the flash is used while the FPGA runs");
            let n = self.dr_in.len() / 8;
            if n <= 4 || self.dr_in[0] {
                let s = self.sent();
                match (s[0], n) {
                    (0x9f, 1..=3) => self.say([0xef, 0x40, 0x17][n - 1]),
                    (0x05, _) => self.say(0),
                    (0x03, 4) => self.say(self.flash[u32::from_be_bytes([0, s[1], s[2], s[3]]) as usize]),
                    _ => {}
                }
                self.shift = u64::from(s[0]);
                if n == 4 && s[0] == 3 {
                    self.shift |= u64::from(u32::from_be_bytes([0, s[1], s[2], s[3]])) << 8;
                }
            } else if self.shift & 0xff == 3 {
                let a = (self.shift >> 8) as usize + n - 4;
                self.say(self.flash.get(a).copied().unwrap_or(0));
            }
        }

        fn spi_end(&mut self) {
            let s = self.sent();
            let at = |s: &[u8]| u32::from_be_bytes([0, s[1], s[2], s[3]]) as usize;
            match s[0] {
                0x06 => self.enabled = true,
                0xd8 if std::mem::take(&mut self.enabled) => {
                    let a = at(&s) & !(BLOCK - 1);
                    self.flash[a..a + BLOCK].fill(0xff);
                }
                0x02 if std::mem::take(&mut self.enabled) => {
                    if self.lose > 0 {
                        self.lose -= 1;
                        return;
                    }
                    let a = at(&s);
                    for (i, b) in s[4..].iter().enumerate() {
                        self.flash[(a & !255) + (a + i & 255)] &= b;
                    }
                }
                _ => {}
            }
        }
    }

    #[derive(Clone)]
    struct Fake(Rc<RefCell<Chip>>);

    impl Wire for Fake {
        fn write(&mut self, d: &[u8]) -> io::Result<()> {
            let (mut c, mut i) = (self.0.borrow_mut(), 0);
            while i < d.len() {
                let op = d[i];
                match op {
                    0x80 | 0x86 => i += 3,
                    0x85 | 0x87 => i += 1,
                    0x19 | 0x39 => {
                        let n = usize::from(d[i + 1]) + usize::from(d[i + 2]) * 256 + 1;
                        for b in &d[i + 3..i + 3 + n] {
                            let r = (0..8).fold(0, |r, k| r | u8::from(c.clock(false, b >> k & 1 != 0)) << k);
                            if op & 0x20 != 0 {
                                c.reply.push(r);
                            }
                        }
                        i += 3 + n;
                    }
                    0x1b | 0x3b | 0x4b | 0x6b => {
                        let (mode, b) = (op & 0x40 != 0, d[i + 2]);
                        let mut r = 0;
                        for k in 0..=d[i + 1] {
                            let bit = b >> k & 1 != 0;
                            r = r >> 1 | u8::from(c.clock(mode && bit, if mode { b & 0x80 != 0 } else { bit })) << 7;
                        }
                        if op & 0x20 != 0 {
                            c.reply.push(r);
                        }
                        i += 3;
                    }
                    _ => panic!("MPSSE command {op:02x}"),
                }
            }
            Ok(())
        }

        fn read(&mut self, n: usize) -> io::Result<Vec<u8>> {
            let mut c = self.0.borrow_mut();
            assert_eq!(c.reply.len(), n);
            Ok(std::mem::take(&mut c.reply))
        }
    }

    fn data(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + i / 256 * 3) as u8).collect()
    }

    #[test]
    fn writes_and_starts_the_fpga() {
        let c = Rc::new(RefCell::new(Chip::new()));
        c.borrow_mut().lose = 5; // written again after the check
        let d = data(70001);
        write_wire(Fake(c.clone()), &d, &mut |_, _| {}).unwrap();
        let c = c.borrow();
        assert!(c.flash[..d.len()] == d && c.flash[d.len()..2 * BLOCK].iter().all(|b| *b == 0xff));
        assert!(c.flash[2 * BLOCK..].iter().all(|b| *b == 0x5a) && !c.erased);
    }

    #[test]
    fn reports_a_flash_that_does_not_keep() {
        let c = Rc::new(RefCell::new(Chip::new()));
        c.borrow_mut().lose = usize::MAX;
        assert!(write_wire(Fake(c), &data(300), &mut |_, _| {}).is_err());
    }

    #[test]
    fn leaves_another_chip_alone() {
        let c = Rc::new(RefCell::new(Chip::new()));
        c.borrow_mut().id = 0x1100481b;
        assert!(write_wire(Fake(c.clone()), &data(300), &mut |_, _| {}).is_err());
        assert!(c.borrow().flash.iter().all(|b| *b == 0x5a) && !c.borrow().erased);
    }

    #[test]
    fn reads() {
        let c = Rc::new(RefCell::new(Chip::new()));
        c.borrow_mut().flash[..100000].copy_from_slice(&data(100000));
        let mut f = Flash::new(Fake(c.clone())).unwrap();
        assert!(f.read(100000, "", &mut |_, _| {}).unwrap() == data(100000));
    }

    #[test]
    fn takes_only_whole_bitstreams_for_this_fpga() {
        let bits = |v: &[u8]| v.iter().map(|b| format!("{b:08b}")).collect::<String>() + "\r\n";
        let file = |id: u8| {
            "//Copyright\r\n".to_string() + &bits(&[0xff; 4]) + &bits(&[0xa5, 0xc3]) + &bits(&[6, 0, 0, 0, 0, 0, 8, id])
                + &bits(&[0x3b, 0x80, 0, 1]) + &bits(&[1, 2, 3]) + &bits(&[0x0a, 0, 0, 0, 0, 0, 1, 2]) + &bits(&[8, 0, 0, 0])
        };
        let good = file(0x1b);
        let v = image(good.as_bytes()).unwrap();
        assert!(v.len() == 4 + 2 + 8 + 4 + 3 + 8 + 4 && v[4..6] == [0xa5, 0xc3]);
        assert!(image(&v).unwrap() == v);
        assert!(image(file(0x2b).as_bytes()).is_err());
        assert!(image(&good.as_bytes()[..good.len() - 80]).is_err());
        assert!(image(b"").is_err() && image(&[0; 100]).is_err());
    }
}
