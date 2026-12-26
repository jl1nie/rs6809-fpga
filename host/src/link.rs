//! What the console program and the window share besides the board itself:
//! finding the port, the ICE's door, and typing for the user.
use crate::proto::{frame, quoted, Item, Parser};
use std::collections::VecDeque;
use std::io::{self, Read};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

pub enum Input {
    Keys(Vec<u8>),
    /// Whole items from the ICE, ready for the line.
    Ice(Vec<u8>),
    IceClient(TcpStream),
    Quit,
}

/// The board's BL616 (0403:6010) has two ports: A is JTAG, B the UART. Windows
/// ends the serial number with the letter and numbers the ports in any order;
/// elsewhere the UART is the second.
pub fn find_port() -> Result<String, String> {
    let mut found: Vec<_> = serialport::available_ports()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter_map(|p| match p.port_type {
            // macOS shows each port twice; opening /dev/tty.* would wait for a carrier
            serialport::SerialPortType::UsbPort(u) if (u.vid, u.pid) == (0x0403, 0x6010) && !p.port_name.starts_with("/dev/tty.") => {
                let number: u64 = p.port_name.chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0);
                let uart = u.serial_number.is_some_and(|s| s.ends_with('B'));
                Some((uart, number, p.port_name))
            }
            _ => None,
        })
        .collect();
    found.sort();
    found.pop().map(|p| p.2).ok_or("no Tang Nano 20K found; name its port with --port (--list shows them)".into())
}

/// TCP door for rs6809 --fpga tcp:... Its bytes are cut into whole frames,
/// as the disk's go in between.
pub fn ice_door(port: u16, tx: Sender<Input>) -> io::Result<u16> {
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
pub struct Typist {
    boot: Vec<u8>,
    pub script: VecDeque<(Vec<u8>, Vec<u8>)>,
    until: Option<Vec<u8>>,
    seen: Vec<u8>,
    pub keys: VecDeque<u8>,
    next: Instant,
    pub done: bool,
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

impl Typist {
    pub fn new(boot: &str, script: VecDeque<(Vec<u8>, Vec<u8>)>, until: Option<String>) -> Typist {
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

    pub fn line(&mut self, text: &[u8]) {
        self.keys.extend(text);
        self.keys.push_back(b'\r');
    }

    pub fn watch(&mut self, text: &[u8]) {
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
    pub fn key(&mut self) -> Option<u8> {
        if Instant::now() < self.next {
            return None;
        }
        let k = self.keys.pop_front()?;
        self.next = Instant::now() + Duration::from_millis(30);
        Some(k)
    }
}

pub fn load_script(path: &str) -> io::Result<VecDeque<(Vec<u8>, Vec<u8>)>> {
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

/// The names of the serial ports.
pub fn ports() -> Vec<String> {
    serialport::available_ports().map(|v| v.into_iter().map(|p| p.port_name).collect()).unwrap_or_default()
}

/// The questions for the time, and the answers: NitrOS-9 has one, FUZIX two.
const ASK: [(&[u8], &str); 3] = [(b"Time ?", "%Y/%m/%d %H:%M:%S"), (b"Enter new date:", "%Y-%m-%d"), (b"Enter new time:", "%H:%M:%S")];

/// Answers the guest's questions for the time once after each boot.
#[derive(Default)]
pub struct Clock {
    asked: Vec<usize>,
    armed: bool,
    seen: Vec<u8>,
}

impl Clock {
    /// Whether a script waits for one of the questions, and so answers itself.
    pub fn is_for(wait: &[u8]) -> bool {
        !wait.is_empty() && ASK.iter().any(|(q, _)| find(wait, q).is_some() || find(q, wait).is_some())
    }

    /// The answer, when a question has come.
    pub fn watch(&mut self, text: &[u8]) -> Option<String> {
        self.asked(text).map(|i| chrono::Local::now().format(ASK[i].1).to_string())
    }

    fn asked(&mut self, text: &[u8]) -> Option<usize> {
        self.seen.extend_from_slice(text);
        if let Some(i) = find(&self.seen, b"CamelForth") {
            (self.armed, self.asked) = (true, Vec::new());
            self.seen.drain(..i + 10);
        }
        let ask = (0..ASK.len()).find(|i| find(&self.seen, ASK[*i].0).is_some());
        if ask.is_some() {
            self.seen.clear();
        }
        let n = self.seen.len().saturating_sub(16);
        self.seen.drain(..n);
        let i = ask.filter(|i| self.armed && !self.asked.contains(i))?;
        self.asked.push(i);
        Some(i)
    }
}

/// What xterm sends for F1 to F12, alone or with Shift, Alt and Ctrl.
pub fn function_key(n: u8, shift: bool, alt: bool, ctrl: bool) -> Option<Vec<u8>> {
    const CODES: [u8; 8] = [15, 17, 18, 19, 20, 21, 23, 24];
    let with = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    let s = match n {
        1..=4 => {
            let c = char::from(b'O' + n);
            if with == 1 { format!("\x1bO{c}") } else { format!("\x1b[1;{with}{c}") }
        }
        5..=12 => {
            let c = CODES[usize::from(n - 5)];
            if with == 1 { format!("\x1b[{c}~") } else { format!("\x1b[{c};{with}~") }
        }
        _ => return None,
    };
    Some(s.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_is_set_once_after_a_boot() {
        let mut c = Clock::default();
        assert_eq!(c.asked(b"Time ?"), None);
        assert_eq!((c.asked(b"6809 Camel"), c.asked(b"Forth v1.1\r\n ... Ti")), (None, None));
        assert_eq!(c.asked(b"me ? "), Some(0));
        assert_eq!(c.asked(b"Time ? "), None);
        c.asked(b"CamelForth");
        assert_eq!((c.asked(b"\r\nEnter new da"), c.asked(b"te: ")), (None, Some(1)));
        assert_eq!((c.asked(b"x\r\nEnter new time: "), c.asked(b"Enter new time: ")), (Some(2), None));
        assert!(Clock::is_for(b"new date:") && Clock::is_for(b"Time ?") && !Clock::is_for(b"OS9:"));
    }
}
