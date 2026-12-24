//! tn20k - the PC's side of the Tang Nano 20K's USB serial port: console,
//! disk and a door for the ICE, all at once. See HELP.
//! GPL-3.0-or-later.
mod board;
mod image;
mod proto;

use board::{Board, Port, BASE_BAUD};
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use image::Image;
use proto::{frame, quoted, Item, Parser};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::ExitCode;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

const HELP: &str = "\
tn20k - console, disk and ICE door over the Tang Nano 20K's USB serial port

  tn20k --disk multicomp09-level2.img     boot NitrOS-9 from the image
  tn20k                                   only a terminal (disk: the SD card)
  tn20k --list                            the serial ports

The board reads and writes the image in place of the SD card, so no card is
needed; the image is laid out as the card, sector 0 first. With --disk the
machine is reset, and NITROS9 is typed at every CamelForth prompt (also after
the S2 button).

rs6809's ICE can be used at the same time:
  rs6809 --fpga tcp:127.0.0.1:6820 --ice

  -p, --port PORT    COM7, /dev/ttyUSB1, or tcp:HOST:PORT (the simulation);
                     default: look for the board
  -d, --disk IMAGE   the disk
      --discard      do not write to the image: changes are lost at the end
  -b, --baud N       line speed with --disk (default 921600)
      --boot TEXT    typed at the CamelForth prompt (default NITROS9; \"\": nothing)
      --no-reset     do not reset the machine at the start
      --ice-port N   TCP port for the ICE (default 6820; 0: none)
      --script FILE  type from a file: lines \"wait for<TAB>send\"; no keyboard
      --until TEXT   after the script, end when the console shows TEXT
      --list         list the serial ports
  -h, --help

Ctrl-] quits. The machine then waits at its next disk access until the
program runs again (--no-reset to go on), or until S1 on the board gives the
disk back to the SD card.
";

#[derive(Default)]
struct Options {
    port: Option<String>,
    disk: Option<String>,
    discard: bool,
    baud: Option<u32>,
    boot: Option<String>,
    no_reset: bool,
    ice_port: Option<u16>,
    script: Option<String>,
    until: Option<String>,
    list: bool,
}

fn options() -> Result<Options, String> {
    let mut o = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "-p" | "--port" => o.port = Some(value()?),
            "-d" | "--disk" => o.disk = Some(value()?),
            "--discard" => o.discard = true,
            "-b" | "--baud" => o.baud = Some(value()?.parse().ok().filter(|b| *b >= 1200).ok_or("--baud: a number from 1200")?),
            "--boot" => o.boot = Some(value()?),
            "--no-reset" => o.no_reset = true,
            "--ice-port" => o.ice_port = Some(value()?.parse().map_err(|_| "--ice-port: a TCP port")?),
            "--script" => o.script = Some(value()?),
            "--until" => o.until = Some(value()?),
            "--list" => o.list = true,
            "-h" | "--help" => {
                print!("{HELP}");
                std::process::exit(0);
            }
            _ => return Err(format!("unknown argument {a} (--help)")),
        }
    }
    Ok(o)
}

enum Input {
    Keys(Vec<u8>),
    /// Whole items from the ICE, ready for the line.
    Ice(Vec<u8>),
    IceClient(TcpStream),
    Quit,
}

/// The board's BL616 (0403:6010) has two ports: A is JTAG, B the UART. Windows
/// ends the serial number with the letter and numbers the ports in any order;
/// elsewhere the UART is the second.
fn find_port() -> Result<String, String> {
    let mut found: Vec<_> = serialport::available_ports()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter_map(|p| match p.port_type {
            serialport::SerialPortType::UsbPort(u) if (u.vid, u.pid) == (0x0403, 0x6010) => {
                let number: u32 = p.port_name.chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0);
                let uart = u.serial_number.is_some_and(|s| s.ends_with('B'));
                Some((uart, number, p.port_name))
            }
            _ => None,
        })
        .collect();
    found.sort();
    found.pop().map(|p| p.2).ok_or("no Tang Nano 20K found; name its port with --port (--list shows them)".into())
}

fn key_bytes(k: KeyEvent) -> Option<Input> {
    if k.kind == KeyEventKind::Release {
        return None;
    }
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL) && !k.modifiers.contains(KeyModifiers::ALT);
    let s: &[u8] = match k.code {
        // Unix terminals report Ctrl-] as Ctrl-5
        KeyCode::Char(']' | '5') if ctrl => return Some(Input::Quit),
        KeyCode::Char(c) if ctrl && c.is_ascii() => return Some(Input::Keys(vec![c as u8 & 0x1f])),
        KeyCode::Char(c) if c.is_ascii() => return Some(Input::Keys(vec![c as u8])),
        KeyCode::Enter => b"\r",
        KeyCode::Backspace => b"\x08", // what OS-9 deletes with
        KeyCode::Tab => b"\t",
        KeyCode::Esc => b"\x1b",
        KeyCode::Delete => b"\x7f",
        KeyCode::Up => b"\x1b[A",
        KeyCode::Down => b"\x1b[B",
        KeyCode::Right => b"\x1b[C",
        KeyCode::Left => b"\x1b[D",
        _ => return None,
    };
    Some(Input::Keys(s.to_vec()))
}

fn keyboard(tx: Sender<Input>) {
    std::thread::spawn(move || loop {
        let input = match crossterm::event::read() {
            Ok(Event::Key(k)) => key_bytes(k),
            Ok(Event::Paste(t)) => Some(Input::Keys(t.replace('\n', "\r").into_bytes())),
            Ok(_) => None,
            Err(_) => Some(Input::Quit),
        };
        if let Some(i) = input {
            if tx.send(i).is_err() {
                return;
            }
        }
    });
}

/// TCP door for rs6809 --fpga tcp:... Its bytes are cut into whole frames,
/// as the disk's go in between.
fn ice_door(port: u16, tx: Sender<Input>) -> io::Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let port = listener.local_addr()?.port();
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let _ = client.set_nodelay(true);
            let _ = client.set_write_timeout(Some(Duration::from_secs(2)));
            let Ok(out) = client.try_clone() else { continue };
            if tx.send(Input::IceClient(out)).is_err() {
                return;
            }
            let (mut client, mut parser, mut buf) = (client, Parser::default(), [0; 4096]);
            while let Ok(n @ 1..) = client.read(&mut buf) {
                let mut line = Vec::new();
                for item in parser.feed(&buf[..n]) {
                    match item {
                        Item::Text(t) => line.extend(quoted(&t)),
                        Item::Frame(code, d) if code < 0x80 => line.extend(frame(code, &d)),
                        Item::Frame(..) => {}
                    }
                }
                if tx.send(Input::Ice(line)).is_err() {
                    return;
                }
            }
        }
    });
    Ok(port)
}

/// Types the boot command at every CamelForth prompt, and what a script says.
struct Typist {
    boot: Vec<u8>,
    script: VecDeque<(Vec<u8>, Vec<u8>)>,
    until: Option<Vec<u8>>,
    seen: Vec<u8>,
    keys: VecDeque<u8>,
    next: Instant,
    done: bool,
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

impl Typist {
    fn new(boot: &str, script: VecDeque<(Vec<u8>, Vec<u8>)>, until: Option<String>) -> Typist {
        Typist {
            boot: boot.as_bytes().to_vec(),
            script,
            until: until.map(String::into_bytes),
            seen: Vec::new(),
            keys: VecDeque::new(),
            next: Instant::now(),
            done: false,
        }
    }

    fn line(&mut self, text: &[u8]) {
        self.keys.extend(text);
        self.keys.push_back(b'\r');
    }

    fn watch(&mut self, text: &[u8]) {
        const BANNER: &[u8] = b"CamelForth";
        self.seen.extend_from_slice(text);
        if self.seen.len() > 16384 {
            self.seen.drain(..8192);
        }
        if let Some(i) = find(&self.seen, BANNER).filter(|_| !self.boot.is_empty()) {
            self.seen.drain(..i + BANNER.len());
            self.line(&self.boot.clone());
        } else if self.script.front().is_some_and(|s| find(&self.seen, &s.0).is_some()) {
            self.seen.clear();
            let send = self.script.pop_front().unwrap().1;
            self.line(&send);
        }
        if let (true, Some(u)) = (self.script.is_empty(), &self.until) {
            self.done |= find(&self.seen, u).is_some();
        }
    }

    /// The next key, no faster than the guest takes them.
    fn key(&mut self) -> Option<u8> {
        if Instant::now() < self.next {
            return None;
        }
        let k = self.keys.pop_front()?;
        self.next = Instant::now() + Duration::from_millis(30);
        Some(k)
    }
}

fn load_script(path: &str) -> io::Result<VecDeque<(Vec<u8>, Vec<u8>)>> {
    let text = std::fs::read(path)?;
    Ok(text
        .split(|b| *b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
        .filter(|l| !l.is_empty() && l[0] != b'#')
        .map(|l| if l.starts_with(b"\\#") { &l[1..] } else { l })
        .map(|l| match l.iter().position(|b| *b == b'\t') {
            Some(i) => (l[..i].to_vec(), l[i + 1..].to_vec()),
            None => (l.to_vec(), Vec::new()),
        })
        .collect())
}

fn show(text: &[u8]) -> io::Result<()> {
    let mut v = Vec::with_capacity(text.len());
    for &b in text {
        match b {
            0x0c => v.extend_from_slice(b"\x1b[2J\x1b[H"), // clears, as on the HDMI console
            0x0e | 0x0f => {}                              // would change the character set
            0x80.. => v.push(b'?'),
            _ => v.push(b),
        }
    }
    let mut out = io::stdout().lock();
    out.write_all(&v)?;
    out.flush()
}

/// The terminal's normal mode comes back however the program ends.
struct RawMode;
impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

fn session(board: &mut Board, rx: &Receiver<Input>, typist: &mut Typist) -> io::Result<()> {
    let mut client: Option<TcpStream> = None;
    loop {
        board.pump()?;
        let text = std::mem::take(&mut board.console);
        if !text.is_empty() {
            show(&text)?;
        }
        typist.watch(&text);
        let raw = std::mem::take(&mut board.ice);
        if let Some(c) = &mut client {
            if !raw.is_empty() && c.write_all(&raw).is_err() {
                client = None;
            }
        }
        if let Some(k) = typist.key() {
            board.type_text(&[k])?;
        }
        while let Ok(i) = rx.try_recv() {
            match i {
                Input::Keys(k) => board.type_text(&k)?,
                Input::Ice(line) => board.raw(&line)?,
                Input::IceClient(c) => client = Some(c),
                Input::Quit => return Ok(()),
            }
        }
        if typist.done {
            return Ok(());
        }
    }
}

fn run() -> Result<(), String> {
    let o = options()?;
    if o.list {
        for p in serialport::available_ports().map_err(|e| e.to_string())? {
            match p.port_type {
                serialport::SerialPortType::UsbPort(u) => {
                    println!("{}  {:04x}:{:04x} {}", p.port_name, u.vid, u.pid, u.product.unwrap_or_default())
                }
                _ => println!("{}", p.port_name),
            }
        }
        return Ok(());
    }
    let image = match &o.disk {
        Some(d) => Some(Image::open(d, !o.discard).map_err(|e| format!("{d}: {e}"))?),
        None => None,
    };
    let script = match &o.script {
        Some(s) => load_script(s).map_err(|e| format!("{s}: {e}"))?,
        None => VecDeque::new(),
    };
    let name = o.port.map_or_else(find_port, Ok)?;
    let on_line = |e: io::Error| format!("{name}: {e}");
    let mut board = Board::new(Port::open(&name).map_err(on_line)?, image);
    let mut note = name.clone();

    let (tx, rx) = channel();
    let ice_port = o.ice_port.unwrap_or(6820);
    if ice_port != 0 {
        match ice_door(ice_port, tx.clone()) {
            Ok(p) => note += &format!(", ICE on tcp:127.0.0.1:{p}"),
            Err(e) => eprintln!("[no ICE port {ice_port}: {e}]"),
        }
    }
    if let Some(d) = &o.disk {
        let speed = board
            .attach(o.baud.unwrap_or(8 * BASE_BAUD), !o.no_reset)
            .map_err(on_line)?
            .ok_or(format!("{name}: the board does not answer (the 6809 machine's bitstream? the right port?)"))?;
        note += &format!(", {speed} baud, disk {d}{}", if o.discard { " (changes are not kept)" } else { "" });
    }
    eprintln!("[{note}; Ctrl-] quits]");

    let boot = o.boot.unwrap_or(if o.disk.is_some() { "NITROS9".into() } else { String::new() });
    let mut typist = Typist::new(&boot, script, o.until);
    let raw = if o.script.is_none() {
        crossterm::terminal::enable_raw_mode().map_err(|e| format!("keyboard: {e}"))?;
        keyboard(tx);
        Some(RawMode)
    } else {
        None
    };
    let end = session(&mut board, &rx, &mut typist).and_then(|()| board.leave());
    drop(raw);
    if let Some(i) = &board.image {
        eprintln!("\n[{} sectors read, {} written]", i.reads, i.writes);
    }
    end.map_err(on_line)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tn20k: {e}");
            ExitCode::FAILURE
        }
    }
}
