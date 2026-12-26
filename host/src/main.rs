//! tn20k - the PC's side of the Tang Nano 20K's USB serial port: console,
//! disk and a door for the ICE, all at once. See HELP.
//! GPL-3.0-or-later.
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::collections::VecDeque;
use std::io::{self, Write};
use std::net::TcpStream;
use std::process::ExitCode;
use std::sync::mpsc::{channel, Receiver, Sender};
use tn20k::board::{Board, Port, BASE_BAUD};
use tn20k::image::Image;
use tn20k::link::{find_port, function_key, ice_door, load_script, Clock, Input, Typist};
use tn20k::rbf::{boot_word, new_disk, same_file};

const HELP: &str = "\
tn20k - console, disk and ICE door over the Tang Nano 20K's USB serial port

  tn20k --disk multicomp09-level2.img     boot NitrOS-9 from the image
  tn20k --disk fuzix6809-sd.img           the same with FUZIX
  tn20k                                   only a terminal (disk: the SD card)
  tn20k --list                            the serial ports

The board reads and writes the image in place of the SD card, so no card is
needed; the image is laid out as the card, sector 0 first. With --disk the
machine is reset, and NITROS9 or FUZIX, as the image has it, is typed at every
CamelForth prompt (also after the S2 button).

rs6809's ICE can be used at the same time:
  rs6809 --fpga tcp:127.0.0.1:6820 --ice

  -p, --port PORT    COM7, /dev/ttyUSB1, or tcp:HOST:PORT (the simulation);
                     default: look for the board
  -d, --disk IMAGE   the disk
      --disk2 FILE   a second disk: /d1 in NitrOS-9, /dev/hda2 in FUZIX
      --new-disk F   make F, an empty NitrOS-9 disk of 4 MB, and end
      --discard      do not write to the images: changes are lost at the end
  -b, --baud N       line speed with --disk (default 921600)
      --boot TEXT    typed at the CamelForth prompt (default: NITROS9 or
                     FUZIX, as the image has it; \"\": nothing)
      --no-reset     do not reset the machine at the start
      --no-clock     do not answer the questions for the time at a boot
      --ice-port N   TCP port for the ICE (default 6820; 0: none)
      --script FILE  type from a file: lines \"wait for<TAB>send\"; no keyboard
      --until TEXT   after the script, end when the console shows TEXT
      --list         list the serial ports
  -h, --help

The board's flash, from which the FPGA starts at power-on:
      --save-flash FILE    copy all of it to a file (8 MB)
      --write-flash FILE   replace it: a bitstream (.fs) or a saved copy

Ctrl-] quits. The machine then waits at its next disk access until the
program runs again (--no-reset to go on), or until S1 on the board gives the
disk back to the SD card.
";

#[derive(Default)]
struct Options {
    port: Option<String>,
    disk: Option<String>,
    disk2: Option<String>,
    new_disk: Option<String>,
    discard: bool,
    baud: Option<u32>,
    boot: Option<String>,
    no_reset: bool,
    no_clock: bool,
    ice_port: Option<u16>,
    script: Option<String>,
    until: Option<String>,
    list: bool,
    save_flash: Option<String>,
    write_flash: Option<String>,
}

fn options() -> Result<Options, String> {
    let mut o = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "-p" | "--port" => o.port = Some(value()?),
            "-d" | "--disk" => o.disk = Some(value()?),
            "--disk2" => o.disk2 = Some(value()?),
            "--new-disk" => o.new_disk = Some(value()?),
            "--discard" => o.discard = true,
            "-b" | "--baud" => o.baud = Some(value()?.parse().ok().filter(|b| *b >= 1200).ok_or("--baud: a number from 1200")?),
            "--boot" => o.boot = Some(value()?),
            "--no-reset" => o.no_reset = true,
            "--no-clock" => o.no_clock = true,
            "--ice-port" => o.ice_port = Some(value()?.parse().map_err(|_| "--ice-port: a TCP port")?),
            "--script" => o.script = Some(value()?),
            "--until" => o.until = Some(value()?),
            "--save-flash" => o.save_flash = Some(value()?),
            "--write-flash" => o.write_flash = Some(value()?),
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

fn key_bytes(k: KeyEvent) -> Option<Input> {
    if k.kind == KeyEventKind::Release {
        return None;
    }
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL) && !k.modifiers.contains(KeyModifiers::ALT);
    let s: &[u8] = match k.code {
        // Unix terminals report Ctrl-] as Ctrl-5
        KeyCode::Char(']' | '5') if ctrl => return Some(Input::Quit),
        KeyCode::Char(c) if ctrl && c.is_ascii() => return Some(Input::Keys(vec![c as u8 & 0x1f])),
        // with Ctrl too it is AltGr, and the character is complete
        KeyCode::Char(c) if c.is_ascii() && k.modifiers.contains(KeyModifiers::ALT) && !k.modifiers.contains(KeyModifiers::CONTROL) => {
            return Some(Input::Keys(vec![0x1b, c as u8]))
        }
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
        KeyCode::Home => b"\x1b[H",
        KeyCode::End => b"\x1b[F",
        KeyCode::Insert => b"\x1b[2~",
        KeyCode::PageUp => b"\x1b[5~",
        KeyCode::PageDown => b"\x1b[6~",
        KeyCode::F(n) => {
            let m = |m| k.modifiers.contains(m);
            return function_key(n, m(KeyModifiers::SHIFT), m(KeyModifiers::ALT), m(KeyModifiers::CONTROL)).map(Input::Keys);
        }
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

fn session(board: &mut Board, rx: &Receiver<Input>, typist: &mut Typist, mut clock: Option<Clock>) -> io::Result<()> {
    let mut client: Option<TcpStream> = None;
    loop {
        board.pump()?;
        let text = std::mem::take(&mut board.console);
        if !text.is_empty() {
            show(&text)?;
        }
        typist.watch(&text);
        if let Some(now) = clock.as_mut().and_then(|c| c.watch(&text)) {
            typist.line(now.as_bytes());
        }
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
                Input::Ice(line) => board.from_ice(&line)?,
                Input::IceClient(c) => client = Some(c),
                Input::Quit => return Ok(()),
            }
        }
        if typist.done {
            return Ok(());
        }
    }
}

fn flash(o: Options) -> Result<(), String> {
    let mut last = String::new();
    let mut show = |what: &str, part: f32| {
        let line = format!("{what} {:.0}%", part * 100.0);
        if line != last {
            eprint!("\r{line:30}");
            last = line;
        }
    };
    if let Some(f) = &o.save_flash {
        // before the board is touched: never over a file that is there
        let mut out = std::fs::File::create_new(f).map_err(|e| format!("{f}: {e}"))?;
        let end = tn20k::flash::save(&mut show).and_then(|d| out.write_all(&d));
        if end.is_err() {
            let _ = std::fs::remove_file(f);
        }
        end.map_err(|e| e.to_string())?;
        eprintln!("\r{:30}\n[flash saved to {f}]", "");
    }
    if let Some(f) = &o.write_flash {
        let data = std::fs::read(f).map_err(|e| format!("{f}: {e}"))?;
        tn20k::flash::write(&data, &mut show).map_err(|e| format!("{f}: {e}"))?;
        eprintln!("\r{:30}\n[{f} is in the flash; the FPGA started from it]", "");
    }
    Ok(())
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
    if o.save_flash.is_some() || o.write_flash.is_some() {
        return flash(o);
    }
    if let Some(f) = &o.new_disk {
        std::fs::File::create_new(f).and_then(|mut n| n.write_all(&new_disk())).map_err(|e| format!("{f}: {e}"))?;
        return Ok(());
    }
    let word = o.disk.as_ref().map_or("", |d| boot_word(d).ok().flatten().unwrap_or("NITROS9"));
    let image = match (&o.disk, &o.disk2) {
        (Some(d), two) => {
            let mut i = Image::open(d, !o.discard).map_err(|e| format!("{d}: {e}"))?;
            if let Some(t) = two {
                if same_file(d, t) {
                    return Err("--disk2: the same file as --disk".into());
                }
                i.add_second(t, !o.discard, word == "FUZIX").map_err(|e| format!("{t}: {e}"))?;
            }
            Some(i)
        }
        (None, Some(_)) => return Err("--disk2 needs --disk".into()),
        (None, None) => None,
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
        note += &format!(", {speed} baud, disk {d}{}{}", o.disk2.as_ref().map_or(String::new(), |t| format!(" and {t}")), if o.discard { " (changes are not kept)" } else { "" });
    }
    eprintln!("[{note}; Ctrl-] quits]");

    let boot = o.boot.unwrap_or(word.into());
    // a script may have its own answer
    let own = script.iter().any(|s| Clock::is_for(&s.0));
    let clock = (o.disk.is_some() && !o.no_clock && !own).then(Clock::default);
    let mut typist = Typist::new(&boot, script, o.until);
    let raw = if o.script.is_none() {
        crossterm::terminal::enable_raw_mode().map_err(|e| format!("keyboard: {e}"))?;
        keyboard(tx);
        Some(RawMode)
    } else {
        None
    };
    let end = session(&mut board, &rx, &mut typist, clock).and_then(|()| board.leave());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_as_xterm_sends_them() {
        let bytes = |code, m| match key_bytes(KeyEvent::new(code, m)) {
            Some(Input::Keys(k)) => k,
            _ => panic!("{code:?} sends nothing"),
        };
        let none = KeyModifiers::NONE;
        assert_eq!(bytes(KeyCode::F(1), none), b"\x1bOP");
        assert_eq!(bytes(KeyCode::F(4), none), b"\x1bOS");
        assert_eq!(bytes(KeyCode::F(5), none), b"\x1b[15~");
        assert_eq!(bytes(KeyCode::F(10), none), b"\x1b[21~");
        assert_eq!(bytes(KeyCode::F(12), none), b"\x1b[24~");
        assert_eq!(bytes(KeyCode::F(9), KeyModifiers::CONTROL), b"\x1b[20;5~");
        assert_eq!(bytes(KeyCode::F(5), KeyModifiers::ALT), b"\x1b[15;3~");
        assert!(key_bytes(KeyEvent::new(KeyCode::F(13), none)).is_none());
        assert_eq!(bytes(KeyCode::Home, none), b"\x1b[H");
        assert_eq!(bytes(KeyCode::End, none), b"\x1b[F");
        assert_eq!(bytes(KeyCode::Insert, none), b"\x1b[2~");
        assert_eq!(bytes(KeyCode::PageUp, none), b"\x1b[5~");
        assert_eq!(bytes(KeyCode::PageDown, none), b"\x1b[6~");
        assert_eq!(bytes(KeyCode::Char('f'), KeyModifiers::ALT), b"\x1bf");
        assert_eq!(bytes(KeyCode::Char('f'), KeyModifiers::CONTROL), b"\x06");
        // AltGr on Windows
        assert_eq!(bytes(KeyCode::Char('@'), KeyModifiers::ALT | KeyModifiers::CONTROL), b"@");
    }
}
