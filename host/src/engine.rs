//! The window's worker: owns the serial port and the image while the machine
//! runs, so that the disk is served whatever the window does.
use std::io::{self, Write};
use std::net::TcpStream;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;
use tn20k::board::{Board, Port};
use tn20k::image::Image;
use tn20k::link::{find_port, ice_door, Clock, Input, Typist};
use tn20k::rbf::boot_word;

pub enum Cmd {
    Start(Start),
    Stop,
    Reset,
    Keys(Vec<u8>),
    /// Typed slowly, as the guest has no way to say wait.
    Type(Vec<u8>),
    Quit,
}

pub struct Start {
    /// None: look for the board.
    pub port: Option<String>,
    pub path: String,
    pub keep: bool,
    /// The second disk, and whether to keep what is written.
    pub second: Option<(String, bool)>,
    pub baud: u32,
    /// false: go on with a machine that waits for its disk.
    pub reset: bool,
    pub set_clock: bool,
}

#[derive(Clone, Copy, PartialEq, Default)]
pub enum State {
    #[default]
    Idle,
    Connecting,
    Running,
}

pub struct Shared {
    pub term: vt100::Parser,
    /// Counts the changes of the screen.
    pub drawn: u64,
    pub state: State,
    /// The image in use, also while connecting.
    pub path: Option<String>,
    pub second: Option<String>,
    pub line: String,
    pub reads: u64,
    pub writes: u64,
    pub error: Option<String>,
    pub ice: Result<u16, String>,
}

fn new_term() -> vt100::Parser {
    vt100::Parser::new(25.try_into().unwrap(), 80.try_into().unwrap(), 0)
}

pub struct Engine {
    tx: Sender<Cmd>,
    shared: Arc<Mutex<Shared>>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn new(ice_port: u16, repaint: impl Fn() + Send + 'static) -> Engine {
        let (ice_tx, ice_rx) = channel();
        let ice = ice_door(ice_port, ice_tx).map_err(|e| e.to_string());
        let shared = Arc::new(Mutex::new(Shared {
            term: new_term(),
            drawn: 0,
            state: State::Idle,
            path: None,
            second: None,
            line: String::new(),
            reads: 0,
            writes: 0,
            error: None,
            ice,
        }));
        let (tx, rx) = channel();
        let w = Worker { rx, ice_rx, shared: shared.clone(), repaint: Box::new(repaint) };
        let thread = Some(std::thread::spawn(move || w.run()));
        Engine { tx, shared, thread }
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    pub fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for Engine {
    /// Waits until the board is back at its power-on speed.
    fn drop(&mut self) {
        self.send(Cmd::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Worker {
    rx: Receiver<Cmd>,
    ice_rx: Receiver<Input>,
    shared: Arc<Mutex<Shared>>,
    repaint: Box<dyn Fn() + Send>,
}

impl Worker {
    fn set(&self, f: impl FnOnce(&mut Shared)) {
        f(&mut self.shared.lock().unwrap_or_else(|e| e.into_inner()));
        (self.repaint)();
    }

    fn run(self) {
        while let Ok(cmd) = self.rx.recv() {
            let start = match cmd {
                Cmd::Start(s) => s,
                Cmd::Quit => return,
                _ => continue,
            };
            self.set(|s| {
                s.state = State::Connecting;
                s.path = Some(start.path.clone());
                s.second = start.second.as_ref().map(|s| s.0.clone());
                s.error = None;
                (s.reads, s.writes) = (0, 0);
                s.line.clear();
            });
            let end = self.session(&start);
            let quit = matches!(end, Ok(true));
            self.set(|s| {
                s.state = State::Idle;
                s.path = None;
                s.second = None;
                s.error = end.err();
            });
            if quit {
                return;
            }
        }
    }

    /// Ok(true): the program ends.
    fn session(&self, o: &Start) -> Result<bool, String> {
        let word = boot_word(&o.path).ok().flatten().unwrap_or("NITROS9");
        let mut image = Image::open(&o.path, o.keep).map_err(|e| format!("{}: {e}", o.path))?;
        if let Some((p, keep)) = &o.second {
            image.add_second(p, *keep, word == "FUZIX").map_err(|e| format!("{p}: {e}"))?;
        }
        let name = o.port.clone().map_or_else(find_port, Ok)?;
        let on_line = |e: io::Error| format!("{name}: {e}");
        let mut board = Board::new(Port::open(&name).map_err(on_line)?, Some(image));
        let baud = board.attach(o.baud, o.reset).map_err(on_line)?.ok_or(format!("{name}: the board does not answer (is the 6809 machine's bitstream loaded?)"))?;
        self.set(|s| {
            s.state = State::Running;
            s.line = format!("{name}, {baud} baud");
            if o.reset {
                s.term = new_term();
                s.drawn += 1;
            }
        });
        let end = self.serve(&mut board, o, word).map_err(on_line);
        // also after a failure, for the next program
        let _ = board.leave();
        end
    }

    fn serve(&self, board: &mut Board, o: &Start, word: &str) -> io::Result<bool> {
        let mut typist = Typist::new(word, Default::default(), None);
        let mut clock = Clock::default();
        let mut client: Option<TcpStream> = None;
        let mut counts = (0, 0);
        loop {
            board.pump()?;
            let text = std::mem::take(&mut board.console);
            typist.watch(&text);
            if let Some(now) = clock.watch(&text).filter(|_| o.set_clock) {
                typist.line(now.as_bytes());
            }
            let now = board.image.as_ref().map_or((0, 0), |i| (i.reads, i.writes));
            if !text.is_empty() || now != counts {
                counts = now;
                self.set(|s| {
                    s.term.process(for_term(&text).as_bytes());
                    s.drawn += u64::from(!text.is_empty());
                    (s.reads, s.writes) = now;
                });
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
            while let Ok(i) = self.ice_rx.try_recv() {
                match i {
                    Input::Ice(line) => board.from_ice(&line)?,
                    Input::IceClient(c) => client = Some(c),
                    Input::Keys(_) | Input::Quit => {}
                }
            }
            loop {
                match self.rx.try_recv() {
                    Ok(Cmd::Keys(k)) if typist.keys.is_empty() => board.type_text(&k)?,
                    Ok(Cmd::Keys(k) | Cmd::Type(k)) => typist.keys.extend(k),
                    Ok(Cmd::Reset) => {
                        typist.keys.clear();
                        if !board.reset()? {
                            return Err(io::Error::other("the board does not answer"));
                        }
                    }
                    Ok(Cmd::Stop) => return Ok(false),
                    Ok(Cmd::Quit) | Err(TryRecvError::Disconnected) => return Ok(true),
                    Ok(Cmd::Start(_)) => {}
                    Err(TryRecvError::Empty) => break,
                }
            }
            if text.is_empty() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

/// Characters above 7F keep their code, in the private use area.
fn for_term(text: &[u8]) -> String {
    let mut s = String::with_capacity(text.len());
    for &b in text {
        match b {
            0x0c => s.push_str("\x1b[2J\x1b[H"), // clears, as on the HDMI console
            0x0e | 0x0f => {}
            0x80.. => s.push(char::from_u32(0xe000 + u32::from(b)).unwrap()),
            _ => s.push(char::from(b)),
        }
    }
    s
}

/// The code in the font of a character on the screen.
pub fn code(c: Option<char>) -> u8 {
    match c.map_or(0x20, u32::from) {
        c @ 0..=0x7f => c as u8,
        c @ 0xe080..=0xe0ff => (c - 0xe000) as u8,
        _ => b'?',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upper_half_goes_through_the_terminal() {
        let mut t = new_term();
        t.process(for_term(b"x\x0cA\xdb").as_bytes());
        let at = |x| code(t.screen().cell(0, x).unwrap().contents().chars().next());
        assert_eq!((at(0), at(1), at(2)), (b'A', 0xdb, b' '));
    }
}
