//! tn20k-gui - a window for the Tang Nano 20K's 6809 machine: the disk images,
//! the console, and the files inside the images. GPL-3.0-or-later.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod engine;
mod flashui;

use chrono::{Datelike, Timelike};
use eframe::egui::{self, vec2, Color32, Key, RichText};
use engine::{code, Cmd, Engine, Start, State};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tn20k::rbf::{boot_word, is_fuzix_disk, from_os9_text, looks_like_text, make_name, new_disk, to_os9_text, Entry, Volume, FILE_ATTR};

const AMBER: Color32 = Color32::from_rgb(0xff, 0xb0, 0x00);
const BRIGHT: Color32 = Color32::from_rgb(0xff, 0xe0, 0x90);
const SCREEN: [usize; 2] = [720, 400];

/// egui's own fonts have no Japanese, which file names may have; take the system's.
fn fonts(ctx: &egui::Context) {
    let home = std::env::var("HOME").unwrap_or_default();
    let windir = std::env::var("WINDIR").unwrap_or("C:\\Windows".into());
    let paths = [
        format!("{windir}\\Fonts\\YuGothM.ttc"),
        format!("{windir}\\Fonts\\meiryo.ttc"),
        format!("{windir}\\Fonts\\msgothic.ttc"),
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc".into(),
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc".into(),
        format!("{home}/.local/share/fonts/NotoSansCJKjp-Regular.otf"),
        std::env::var("TN20K_FONT").unwrap_or_default(),
    ];
    let font = paths.iter().rev().find_map(|p| std::fs::read(p).ok());
    if let Some(f) = font {
        let mut d = egui::FontDefinitions::default();
        d.font_data.insert("system".into(), egui::FontData::from_owned(f).into());
        for family in d.families.values_mut() {
            family.push("system".into());
        }
        ctx.set_fonts(d);
    }
}

/// The HDMI console's font.
fn font() -> &'static [u8] {
    static FONT: OnceLock<Vec<u8>> = OnceLock::new();
    FONT.get_or_init(|| include_str!("../../common/font8x16.hex").split_whitespace().filter_map(|h| u8::from_str_radix(h, 16).ok()).collect())
}

/// The screen as common/term80x25.v draws it: cells of 9 x 16.
fn draw(s: &vt100::Screen, cursor: bool) -> egui::ColorImage {
    let mut px = vec![Color32::BLACK; SCREEN[0] * SCREEN[1]];
    let at = s.cursor_position();
    for row in 0..25u16 {
        for col in 0..80u16 {
            let Some(cell) = s.cell(row, col) else { continue };
            let c = code(cell.contents().chars().next());
            let color = if cell.bold() { BRIGHT } else { AMBER };
            let flip = cell.inverse() ^ (cursor && !s.hide_cursor() && at == (row, col));
            for y in 0..16 {
                let bits = font().get(usize::from(c) * 16 + y).copied().unwrap_or(0);
                // line drawing characters reach the next cell
                let bits = u16::from(bits) << 1 | u16::from(c >> 5 == 6 && bits & 1 != 0);
                for x in 0..9 {
                    let on = bits & (0x100 >> x) != 0 || cell.underline() && y == 14;
                    if on ^ flip {
                        px[(usize::from(row) * 16 + y) * SCREEN[0] + usize::from(col) * 9 + x] = color;
                    }
                }
            }
        }
    }
    egui::ColorImage::new(SCREEN, px)
}

/// What the window's keyboard sends, and whether it is a pasted text.
fn key_bytes(e: &egui::Event) -> Option<(Vec<u8>, bool)> {
    use egui::Event;
    let s: &[u8] = match e {
        Event::Text(t) => return Some((t.bytes().filter(u8::is_ascii).collect(), false)),
        Event::Paste(t) => return Some((to_os9_text(t.as_bytes()).into_iter().filter(u8::is_ascii).collect(), true)),
        // egui makes these of Ctrl-C and Ctrl-X
        Event::Copy => b"\x03",
        Event::Cut => b"\x18",
        Event::Key { key, pressed: true, modifiers, .. } => match key {
            Key::Enter => b"\r",
            Key::Backspace => b"\x08", // what OS-9 deletes with
            Key::Tab => b"\t",
            Key::Escape => b"\x1b",
            Key::Delete => b"\x7f",
            Key::ArrowUp => b"\x1b[A",
            Key::ArrowDown => b"\x1b[B",
            Key::ArrowRight => b"\x1b[C",
            Key::ArrowLeft => b"\x1b[D",
            Key::Home => b"\x1b[H",
            Key::End => b"\x1b[F",
            Key::Insert => b"\x1b[2~",
            Key::PageUp => b"\x1b[5~",
            Key::PageDown => b"\x1b[6~",
            k if k.name().len() > 1 && k.name().starts_with('F') => {
                let n = k.name()[1..].parse().ok()?;
                return tn20k::link::function_key(n, modifiers.shift, modifiers.alt, modifiers.ctrl).map(|s| (s, false));
            }
            k if modifiers.ctrl && !modifiers.alt => {
                let n = k.name().as_bytes();
                if n.len() != 1 || !n[0].is_ascii_alphabetic() {
                    return None;
                }
                return Some((vec![n[0] & 0x1f], false));
            }
            _ => return None,
        },
        _ => return None,
    };
    Some((s.to_vec(), false))
}

/// The letter or digit of a key pressed with Alt. (Ctrl and Alt together are AltGr.)
fn alt_char(e: &egui::Event) -> Option<u8> {
    match e {
        egui::Event::Key { key, pressed: true, modifiers: m, .. } if m.alt && !m.ctrl => match key.name().as_bytes() {
            [c] if c.is_ascii_alphanumeric() => Some(if m.shift { *c } else { c.to_ascii_lowercase() }),
            _ => None,
        },
        _ => None,
    }
}

/// What the window's keyboard sends for these events. Alt-F is ESC f, and the
/// text "f" that egui reports after the key is not sent again.
fn keys_of(events: &[egui::Event]) -> Vec<(Vec<u8>, bool)> {
    let mut out = vec![];
    let mut i = events.iter().peekable();
    while let Some(e) = i.next() {
        let Some(c) = alt_char(e) else {
            out.extend(key_bytes(e));
            continue;
        };
        if let Some(egui::Event::Text(t)) = i.peek() {
            // another character: the Mac's Option key made it, as @ of Option-L
            if t.is_ascii() && !t.eq_ignore_ascii_case(&char::from(c).to_string()) {
                continue;
            }
            i.next();
        }
        out.push((vec![0x1b, c], false));
    }
    out
}

fn now() -> [u8; 5] {
    let n = chrono::Local::now();
    [(n.year() - 1900).clamp(0, 255) as u8, n.month() as u8, n.day() as u8, n.hour() as u8, n.minute() as u8]
}

/// One of the user's images.
struct Item {
    path: String,
    keep: bool,
    about: String,
    bootable: bool,
    /// For FUZIX, not NitrOS-9.
    fuzix: bool,
    /// Can be another image's second disk.
    data: bool,
    /// The path of its second disk.
    second: Option<String>,
}

impl Item {
    fn new(path: String, keep: bool) -> Item {
        let mut i = Item { path, keep, about: String::new(), bootable: false, fuzix: false, data: false, second: None };
        i.look();
        i
    }

    fn look(&mut self) {
        let volume = Volume::open(&self.path);
        self.data = volume.is_ok();
        self.fuzix = false;
        if volume.is_err() {
            let boots = boot_word(&self.path).is_ok_and(|w| w.is_some());
            let data = std::fs::File::open(&self.path).and_then(|mut f| is_fuzix_disk(&mut f)).unwrap_or(false);
            if boots || data {
                (self.bootable, self.data, self.fuzix) = (boots, data, true);
                self.about = format!("FUZIX  {}", if boots { "boots" } else { "data only" });
                return;
            }
        }
        (self.about, self.bootable) = match volume {
            Ok(v) => (format!("{}  {}", v.name(), if v.bootable() { "boots" } else { "data only" }), v.bootable()),
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => ("not a disk for NitrOS-9 or FUZIX".into(), false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => ("the file is not there: Remove it, or Add it where it is".into(), false),
            Err(e) => (e.to_string(), false),
        };
    }

    fn name(&self) -> String {
        file_name(Path::new(&self.path))
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// The release's images, beside the program: the system and its second disk.
const BUNDLED: [&str; 2] = ["fuzix6809-system.img", "fuzix6809-games.img"];

/// The list as it was saved, `here` being the program's directory. For a file
/// that is gone, one of the same name there is taken, as after a change to a
/// new release; an empty list starts with the release's images. Also the names
/// of the files that were replaced.
fn restore(images: &str, seconds: &str, here: Option<&Path>) -> (Vec<Item>, Vec<String>) {
    let beside = |name: &str| here.map(|d| d.join(name)).filter(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned());
    let place = |p: &str| match Path::new(p).try_exists() {
        Ok(false) => beside(&file_name(Path::new(p))).unwrap_or(p.into()),
        _ => p.into(),
    };
    let (mut items, mut moved) = (Vec::<Item>::new(), Vec::new());
    for (keep, old) in images.lines().filter_map(|l| l.split_once('|')) {
        let path = place(old);
        if path != old {
            moved.push(file_name(Path::new(&path)));
        }
        if !items.iter().any(|i| i.path == path) {
            items.push(Item::new(path, keep == "1"));
        }
    }
    for (p, second) in seconds.lines().filter_map(|l| l.split_once('|')) {
        let (p, second) = (place(p), place(second));
        if items.iter().any(|i| i.path == second) {
            items.iter_mut().filter(|i| i.path == p && i.second.is_none()).for_each(|i| i.second = Some(second.clone()));
        }
    }
    if items.is_empty() {
        items.extend(BUNDLED.iter().filter_map(|n| beside(n)).map(|p| Item::new(p, true)));
        if let [system, games] = &mut items[..] {
            system.second = Some(games.path.clone());
        }
    }
    (items, moved)
}

/// A question over the window.
enum Ask {
    Delete(Vec<String>),
    /// Files from the PC whose names are taken: put them in place?
    Overwrite(Vec<PathBuf>, Vec<String>),
    NewDir(String),
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Screen,
    Files,
}

/// The open directory of the chosen image.
#[derive(Default)]
struct Browser {
    path: String,
    /// The directories from the root down, without the root.
    at: Vec<(String, u32)>,
    root: u32,
    files: Vec<Entry>,
    free: usize,
    chosen: BTreeSet<String>,
    error: Option<String>,
}

impl Browser {
    fn dir(&self) -> u32 {
        self.at.last().map_or(self.root, |d| d.1)
    }

    fn load(&mut self) {
        self.files.clear();
        self.error = None;
        let r = Volume::open(&self.path).and_then(|v| {
            self.root = v.root();
            self.free = v.free_sectors() * 256;
            v.list(self.dir())
        });
        match r {
            Ok(f) => self.files = f,
            Err(_) if !self.at.is_empty() => {
                self.at.clear(); // the directory is gone
                self.load();
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        let names: BTreeSet<_> = self.files.iter().map(|f| f.name.clone()).collect();
        self.chosen.retain(|n| names.contains(n));
    }

    /// A change on a fresh copy of the volume, then into the file.
    fn change(&mut self, f: impl FnOnce(&mut Volume, u32) -> std::io::Result<()>) -> Result<(), String> {
        let dir = self.dir();
        let r = Volume::open(&self.path).and_then(|mut v| {
            f(&mut v, dir)?;
            v.save(&self.path)
        });
        self.load();
        r.map_err(|e| e.to_string())
    }
}

struct Options {
    image: Option<String>,
    disk2: Option<String>,
    start: bool,
    discard: bool,
    files: bool,
    flash: bool,
    port: Option<String>,
    ice_port: u16,
    typed: Option<String>,
    screenshot: Option<PathBuf>,
    after: f32,
}

struct App {
    engine: Engine,
    items: Vec<Item>,
    chosen: Option<usize>,
    tab: Tab,
    browser: Browser,
    port: Option<String>,
    ports: Vec<String>,
    slow: bool,
    set_clock: bool,
    text_ends: bool,
    ask: Option<Ask>,
    flash: Option<flashui::Dialog>,
    board: flashui::Board,
    message: Option<(bool, String)>,
    /// Images changed here since the machine last booted: it must not go on
    /// with what it remembers of them.
    stale: BTreeSet<String>,
    /// The image the machine booted from, and its second disk.
    booted: Option<(String, Option<String>)>,
    texture: Option<egui::TextureHandle>,
    texture_of: (u64, bool),
    shot: Option<(Instant, PathBuf)>,
    typed: Option<(Instant, String)>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, o: Options) -> App {
        fonts(&cc.egui_ctx);
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        cc.egui_ctx.all_styles_mut(|s| {
            s.spacing.button_padding = vec2(10.0, 5.0);
            s.spacing.item_spacing = vec2(8.0, 7.0);
            s.visuals.selection.bg_fill = Color32::from_rgb(0x6b, 0x4a, 0x00);
            s.visuals.selection.stroke.color = BRIGHT;
        });
        let stored = |k: &str| cc.storage.and_then(|s| s.get_string(k));
        let (mut items, moved) = if o.screenshot.is_some() {
            Default::default()
        } else {
            // with an image named, the list stays as it is
            let exe = std::env::current_exe().ok().filter(|_| o.image.is_none());
            restore(&stored("images").unwrap_or_default(), &stored("seconds").unwrap_or_default(), exe.as_deref().and_then(Path::parent))
        };
        let mut chosen = (!items.is_empty()).then_some(0);
        let full = |p: String| std::path::absolute(&p).map_or(p, |a| a.to_string_lossy().into_owned());
        if let Some(p) = o.image.map(full) {
            let second = o.disk2.map(full);
            items.retain(|i| i.path != p && Some(&i.path) != second.as_ref());
            items.push(Item::new(p, !o.discard));
            chosen = Some(items.len() - 1);
            if let Some(s) = second {
                items.last_mut().unwrap().second = Some(s.clone());
                items.push(Item::new(s, !o.discard));
            }
        }
        let ctx = cc.egui_ctx.clone();
        let mut app = App {
            engine: Engine::new(o.ice_port, move || ctx.request_repaint()),
            items,
            chosen,
            tab: if o.files { Tab::Files } else { Tab::Screen },
            browser: Browser::default(),
            port: o.port,
            ports: Vec::new(),
            slow: stored("slow").as_deref() == Some("1"),
            set_clock: stored("clock").as_deref() != Some("0"),
            text_ends: true,
            ask: None,
            flash: o.flash.then(|| flashui::Dialog::new(flashui::Board::default())),
            board: flashui::Board::default(),
            message: (!moved.is_empty()).then(|| (true, format!("Not where it was, so the one beside this program is in the list now: {}", moved.join(", ")))),
            stale: BTreeSet::new(),
            booted: None,
            texture: None,
            texture_of: (u64::MAX, false),
            shot: o.screenshot.map(|p| (Instant::now() + Duration::from_secs_f32(o.after), p)),
            typed: o.typed.map(|s| (Instant::now() + Duration::from_secs_f32(o.after / 2.0), s)),
        };
        app.open_browser();
        if o.start {
            app.start(true);
        }
        app
    }

    fn open_browser(&mut self) {
        let path = self.chosen.map(|i| self.items[i].path.clone()).unwrap_or_default();
        if path != self.browser.path {
            self.browser = Browser { path, ..Browser::default() };
            if !self.browser.path.is_empty() {
                self.browser.load();
            }
        }
    }

    fn say(&mut self, r: Result<String, String>) {
        self.message = Some(match r {
            Ok(s) => (true, s),
            Err(s) => (false, s),
        });
    }

    /// What the machine remembers of the disks still holds.
    fn can_go_on(&self, i: &Item) -> bool {
        let good = |p: &String| !self.stale.contains(p) && self.items.iter().any(|i| i.path == *p && i.keep);
        self.booted.as_ref().is_some_and(|(p, second)| *p == i.path && *second == i.second) && good(&i.path) && i.second.as_ref().is_none_or(good)
    }

    fn start(&mut self, reset: bool) {
        let Some(i) = self.chosen else { return };
        let item = &self.items[i];
        self.message = None;
        if reset {
            self.stale.clear();
            self.booted = Some((item.path.clone(), item.second.clone()));
        }
        self.engine.send(Cmd::Start(Start {
            port: self.port.clone(),
            path: item.path.clone(),
            keep: item.keep,
            second: item.second.clone().map(|p| {
                let keep = self.items.iter().find(|i| i.path == p).is_some_and(|i| i.keep);
                (p, keep)
            }),
            baud: if self.slow { 115_200 } else { 921_600 },
            reset,
            set_clock: self.set_clock,
        }));
        self.tab = Tab::Screen;
    }

    fn add(&mut self, paths: Vec<PathBuf>) {
        for p in paths {
            let p = p.to_string_lossy().into_owned();
            let at = self.items.iter().position(|i| i.path == p).unwrap_or_else(|| {
                self.items.push(Item::new(p, true));
                self.items.len() - 1
            });
            self.chosen = Some(at);
        }
        self.open_browser();
    }

    /// The files the machine uses.
    fn busy(&self) -> Vec<String> {
        let s = self.engine.shared();
        s.path.iter().chain(&s.second).cloned().collect()
    }

    fn new_disk(&mut self) {
        let Some(to) = rfd::FileDialog::new().add_filter("NitrOS-9", &["dsk"]).set_file_name("data.dsk").save_file() else { return };
        self.make_disk(to);
    }

    fn make_disk(&mut self, to: PathBuf) {
        // the dialog asked before an old file is replaced
        let p = to.to_string_lossy().into_owned();
        if self.busy().contains(&p) {
            return self.say(Err("cannot write over the image in use".into()));
        }
        match std::fs::write(&to, new_disk()) {
            Ok(()) => {
                self.stale.insert(p.clone());
                self.items.retain(|i| i.path != p);
                self.browser = Browser::default();
                self.add(vec![to]);
                self.say(Ok("An empty NitrOS-9 disk of 4 MB. Choose it as the second disk of the image you boot: it is /d1 there.".into()));
            }
            Err(e) => self.say(Err(format!("{}: {e}", to.display()))),
        }
    }

    fn copy_image(&mut self) {
        let Some(i) = self.chosen else { return };
        let from = PathBuf::from(&self.items[i].path);
        let stem = from.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        let ext = from.extension().map_or_else(|| "img".into(), |s| s.to_string_lossy().into_owned());
        let mut d = rfd::FileDialog::new().set_file_name(format!("{stem}-copy.{ext}"));
        if let Some(p) = from.parent() {
            d = d.set_directory(p);
        }
        let Some(to) = d.save_file() else { return };
        if self.busy().iter().any(|p| Path::new(p) == to) || to == from {
            return self.say(Err("cannot write over the image in use or the original".into()));
        }
        match std::fs::copy(&from, &to) {
            Ok(_) => {
                self.say(Ok(format!("{}: {}", "copied to", to.display())));
                let p = to.to_string_lossy().into_owned();
                self.stale.insert(p.clone());
                self.items.retain(|i| i.path != p);
                self.browser = Browser::default();
                self.add(vec![to]);
            }
            Err(e) => self.say(Err(format!("{}: {e}", to.display()))),
        }
    }

    // files

    fn export(&mut self) {
        let chosen: Vec<Entry> = self.browser.files.iter().filter(|f| !f.is_dir() && self.browser.chosen.contains(&f.name)).cloned().collect();
        let to = match &chosen[..] {
            [] => return,
            [one] => rfd::FileDialog::new().set_file_name(&one.name).save_file().map(|p| vec![p]),
            many => rfd::FileDialog::new().pick_folder().map(|d| many.iter().map(|f| d.join(&f.name)).collect()),
        };
        let Some(to) = to else { return };
        if chosen.len() > 1 {
            if let Some(p) = to.iter().find(|p| p.exists()) {
                return self.say(Err(format!("{}: {}", "stopped, as the PC has a file of this name", p.display())));
            }
        }
        let text = self.text_ends;
        let r = Volume::open(&self.browser.path).and_then(|v| {
            for (f, p) in chosen.iter().zip(&to) {
                let d = v.read(f.fd)?;
                std::fs::write(p, if text && looks_like_text(&d) { from_os9_text(&d) } else { d })?;
            }
            Ok(())
        });
        self.say(r.map(|()| format!("{} {}", chosen.len(), "file(s) copied to the PC")).map_err(|e| e.to_string()));
    }

    fn import(&mut self, paths: Vec<PathBuf>) {
        let taken: Vec<String> = paths
            .iter()
            .map(|p| make_name(&file_name(p)))
            .filter(|n| self.browser.files.iter().any(|f| f.name.eq_ignore_ascii_case(n)))
            .collect();
        if taken.is_empty() {
            self.import_now(paths);
        } else {
            self.ask = Some(Ask::Overwrite(paths, taken));
        }
    }

    fn import_now(&mut self, paths: Vec<PathBuf>) {
        let text = self.text_ends;
        let n = paths.len();
        // all of them or none
        let r = self.browser.change(|v, dir| {
            for p in &paths {
                let d = std::fs::read(p)?;
                let d = if text && looks_like_text(&d) { to_os9_text(&d) } else { d };
                let name = make_name(&file_name(p));
                if v.find(dir, &name)?.is_some() {
                    v.replace(dir, &name, &d, now())?;
                } else {
                    // OS-9 programs start with 87CD and must be executable
                    let attr = if d.starts_with(&[0x87, 0xcd]) { FILE_ATTR | 0x24 } else { FILE_ATTR };
                    v.add(dir, &name, &d, attr, now())?;
                }
            }
            Ok(())
        });
        self.changed(r, format!("{n} {}", "file(s) copied into the image"));
    }

    fn changed(&mut self, r: Result<(), String>, done: String) {
        if r.is_ok() {
            self.stale.insert(self.browser.path.clone());
        }
        self.say(r.map(|()| done));
        if let Some(i) = self.chosen {
            self.items[i].look();
        }
    }

    fn question(&mut self, ctx: &egui::Context) {
        let Some(mut ask) = self.ask.take() else { return };
        let mut answer = None;
        let r = egui::Modal::new(egui::Id::unique("ask")).show(ctx, |ui| {
            ui.set_width(380.0);
            let yes = match &mut ask {
                Ask::Delete(names) => {
                    ui.heading("Delete from the image?");
                    ui.label(names.join(", "));
                    ui.label("This cannot be undone.");
                    "Delete"
                }
                Ask::Overwrite(_, names) => {
                    ui.heading("Replace?");
                    ui.label(names.join(", "));
                    ui.label("The image has files of these names. This cannot be undone.");
                    "Replace"
                }
                Ask::NewDir(name) => {
                    ui.heading("New directory");
                    ui.text_edit_singleline(name).request_focus();
                    if ui.input(|i| i.key_pressed(Key::Enter)) {
                        answer = Some(true);
                    }
                    "Create"
                }
            };
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(yes).clicked() {
                    answer = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
        match (answer, ask) {
            (Some(true), Ask::Delete(names)) => {
                let n = names.len();
                let r = self.browser.change(|v, dir| names.iter().try_for_each(|n| v.delete(dir, n)));
                self.changed(r, format!("{n} {}", "deleted"));
            }
            (Some(true), Ask::Overwrite(paths, _)) => self.import_now(paths),
            (Some(true), Ask::NewDir(name)) => {
                let r = self.browser.change(|v, dir| v.make_dir(dir, name.trim(), now()).map(drop));
                self.changed(r, format!("{name}: {}", "created"));
            }
            (None, ask) if !r.should_close() => self.ask = Some(ask),
            _ => {}
        }
    }

    // the window's parts

    fn library(&mut self, ui: &mut egui::Ui, state: State, busy: &[String]) {
        ui.add_space(6.0);
        ui.heading("Images");
        let mut choose = None;
        egui::ScrollArea::vertical().max_height((ui.available_height() - 285.0).max(120.0)).show(ui, |ui| {
            if self.items.is_empty() {
                ui.label("Add a NitrOS-9 or FUZIX image (.img / .dsk), or drop the file here.");
            }
            for (i, item) in self.items.iter().enumerate() {
                let running = busy.contains(&item.path);
                let mut job = egui::text::LayoutJob::default();
                let style = ui.style();
                let mark = if running { "> " } else { "" };
                let name_color = if running { AMBER } else { style.visuals.strong_text_color() };
                job.append(&format!("{mark}{}\n", item.name()), 0.0, egui::TextFormat::simple(egui::FontId::proportional(14.0), name_color));
                job.append(&item.about, 0.0, egui::TextFormat::simple(egui::FontId::proportional(11.5), style.visuals.text_color()));
                job.wrap.max_width = ui.available_width() - 20.0;
                let b = egui::Button::selectable(self.chosen == Some(i), job).min_size(vec2(ui.available_width(), 0.0));
                if ui.add(b).on_hover_text(&item.path).clicked() {
                    choose = Some(i);
                }
            }
        });
        if let Some(i) = choose {
            self.chosen = Some(i);
            self.open_browser();
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui.button("Add…").clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("Disk images", &["img", "dsk", "os9"]).add_filter("*", &["*"]).pick_files() {
                    self.add(p);
                }
            }
            if ui.button("New…").on_hover_text("An empty NitrOS-9 disk of 4 MB, for your files").clicked() {
                self.new_disk();
            }
            let Some(i) = self.chosen else { return };
            let used = busy.contains(&self.items[i].path);
            if ui.add_enabled(!used, egui::Button::new("Copy…")).clicked() {
                self.copy_image();
            }
            let r = ui.add_enabled(!used, egui::Button::new("Remove"));
            if r.on_hover_text("The file stays").clicked() {
                let gone = self.items.remove(i).path;
                self.items.iter_mut().filter(|i| i.second.as_ref() == Some(&gone)).for_each(|i| i.second = None);
                self.chosen = (!self.items.is_empty()).then(|| i.min(self.items.len() - 1));
                self.open_browser();
            }
        });
        if let Some(item) = self.chosen.and_then(|i| self.items.get_mut(i)) {
            let used = busy.contains(&item.path);
            ui.add_enabled(!used, egui::Checkbox::new(&mut item.keep, "Keep what the OS writes"))
                .on_hover_text("If not, what the OS writes is lost at the end");
        }
        if let Some(i) = self.chosen.filter(|i| self.items[*i].bootable) {
            let me = &self.items[i];
            let fit: Vec<(String, String)> = self.items.iter().filter(|o| o.path != me.path && o.data && o.fuzix == me.fuzix).map(|o| (o.path.clone(), o.name())).collect();
            let place = if me.fuzix { "/usr/games" } else { "/d1" };
            let used = busy.contains(&me.path);
            let second = &mut self.items[i].second;
            let shown = second.as_ref().map_or("none".into(), |p| file_name(Path::new(p)));
            ui.add_enabled_ui(!used, |ui| {
                ui.horizontal(|ui| {
                    let label = ui.label("Second disk");
                    let r = egui::ComboBox::from_id_salt("second").width(150.0).truncate().selected_text(shown).show_ui(ui, |ui| {
                        ui.selectable_value(second, None, "none");
                        for (p, n) in fit {
                            ui.selectable_value(second, Some(p), n);
                        }
                    });
                    r.response.labelled_by(label.id).on_hover_text(format!("One of the images above; {place} in the OS"));
                });
            });
        }
        ui.separator();
        ui.add_enabled_ui(state == State::Idle, |ui| {
            ui.horizontal(|ui| {
                let label = ui.label("Port");
                let auto = "find the board";
                let r = egui::ComboBox::from_id_salt("port").selected_text(self.port.as_deref().unwrap_or(auto)).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.port, None, auto);
                    for p in &self.ports {
                        ui.selectable_value(&mut self.port, Some(p.clone()), p);
                    }
                });
                if r.response.labelled_by(label.id).clicked() {
                    self.ports = tn20k::link::ports();
                }
            });
            ui.checkbox(&mut self.set_clock, "Answer the questions for the time");
            ui.checkbox(&mut self.slow, "Slow line (115200)");
            if ui.button("Board flash…").on_hover_text("Write the FPGA's design to the board").clicked() {
                self.flash = Some(flashui::Dialog::new(self.board));
            }
        });
        if let Err(e) = &self.engine.shared().ice {
            ui.weak(format!("ICE: {e}"));
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui, state: State) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if state == State::Idle {
                let item = self.chosen.and_then(|i| self.items.get(i));
                let boots = item.is_some_and(|i| i.bootable);
                let again = item.is_some_and(|i| self.can_go_on(i));
                let b = egui::Button::new(RichText::new("Boot").color(Color32::BLACK).strong()).fill(AMBER);
                if ui.add_enabled(boots, b).clicked() {
                    self.start(true);
                }
                if again && ui.button("Go on").on_hover_text("Without a reset, from where it stopped").clicked() {
                    self.start(false);
                }
            } else {
                let on = state == State::Running;
                if ui.add_enabled(on, egui::Button::new("Stop")).clicked() {
                    self.engine.send(Cmd::Stop);
                }
                if ui.add_enabled(on, egui::Button::new("Reset")).clicked() {
                    self.engine.send(Cmd::Reset);
                }
            }
            ui.separator();
            ui.selectable_value(&mut self.tab, Tab::Screen, "Screen");
            if ui.selectable_value(&mut self.tab, Tab::Files, "Files").clicked() && !self.browser.path.is_empty() {
                self.browser.load();
            }
            let s = self.engine.shared();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match state {
                State::Idle => {
                    ui.weak("stopped");
                }
                State::Connecting => {
                    ui.weak("connecting…");
                    ui.spinner();
                }
                State::Running => {
                    ui.weak(format!("{}   {} {}   {} {}", s.line, "read", s.reads, "written", s.writes));
                }
            });
        });
        ui.add_space(4.0);
    }

    fn screen(&mut self, ui: &mut egui::Ui, state: State) {
        let size = ui.available_size();
        let k = (size.x / SCREEN[0] as f32).min(size.y / SCREEN[1] as f32);
        // whole pixels are sharp, when they waste little
        let px = ui.ctx().pixels_per_point();
        let k = if k * px >= 1.0 && (k * px).fract() < 0.25 { (k * px).floor() / px } else { k };
        let (area, r) = ui.allocate_exact_size(size, egui::Sense::click());
        ui.painter().rect_filled(area, 0.0, Color32::BLACK);
        if r.clicked() || ui.memory(|m| m.focused().is_none()) && self.ask.is_none() && self.flash.is_none() {
            r.request_focus();
        }
        let filter = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
        ui.memory_mut(|m| m.set_focus_lock_filter(r.id, filter));
        if r.has_focus() && state == State::Running {
            for (k, slowly) in ui.input(|i| keys_of(&i.events)) {
                self.engine.send(if slowly { Cmd::Type(k) } else { Cmd::Keys(k) });
            }
        }
        let blink = state == State::Running && ui.input(|i| i.time) % 1.0 < 0.5;
        if state == State::Running {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        let s = self.engine.shared();
        if self.texture.is_none() || self.texture_of != (s.drawn, blink) {
            let image = draw(s.term.screen(), blink);
            self.texture_of = (s.drawn, blink);
            match &mut self.texture {
                Some(x) => x.set(image, egui::TextureOptions::LINEAR),
                x => *x = Some(ui.ctx().load_texture("screen", image, egui::TextureOptions::LINEAR)),
            }
        }
        drop(s);
        if let Some(x) = &self.texture {
            let at = egui::Rect::from_center_size(area.center(), vec2(SCREEN[0] as f32, SCREEN[1] as f32) * k);
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(x.id(), at, uv, Color32::WHITE);
        }
    }

    fn files(&mut self, ui: &mut egui::Ui, busy: &[String]) {
        if self.browser.path.is_empty() {
            return;
        }
        let locked = busy.contains(&self.browser.path);
        let mut go = None;
        ui.horizontal(|ui| {
            if ui.link("/").clicked() {
                go = Some(0);
            }
            for (i, (name, _)) in self.browser.at.iter().enumerate() {
                if ui.link(format!("{name} /")).clicked() {
                    go = Some(i + 1);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak(format!("{} {} KB", "free", self.browser.free / 1024));
                if ui.button("Reload").clicked() {
                    go = Some(self.browser.at.len());
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            let some = self.browser.chosen.iter().any(|n| self.browser.files.iter().any(|f| !f.is_dir() && f.name == *n));
            if ui.add_enabled(some, egui::Button::new("Copy to the PC…")).clicked() {
                self.export();
            }
            ui.add_enabled_ui(!locked && self.browser.error.is_none(), |ui| {
                if ui.button("Copy from the PC…").clicked() {
                    if let Some(p) = rfd::FileDialog::new().pick_files() {
                        self.import(p);
                    }
                }
                if ui.button("New directory…").clicked() {
                    self.ask = Some(Ask::NewDir(String::new()));
                }
                if ui.add_enabled(!self.browser.chosen.is_empty(), egui::Button::new("Delete…")).clicked() {
                    self.ask = Some(Ask::Delete(self.browser.chosen.iter().cloned().collect()));
                }
            });
            ui.checkbox(&mut self.text_ends, "Convert line ends of texts");
        });
        if locked {
            ui.colored_label(AMBER, "The machine uses this image: stop it to change files here.");
        }
        ui.separator();
        if let Some(e) = &self.browser.error {
            ui.label(e);
        }
        let mut open = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            egui::Grid::new("files").num_columns(3).striped(true).spacing([28.0, 5.0]).show(ui, |ui| {
                for h in ["Name", "Size", "Date"] {
                    ui.weak(h);
                }
                ui.end_row();
                for f in &self.browser.files {
                    let on = self.browser.chosen.contains(&f.name);
                    let label = if f.is_dir() { format!("{}/", f.name) } else { f.name.clone() };
                    let r = ui.add(egui::Button::selectable(on, RichText::new(format!("{label:<30}")).monospace()).min_size(vec2(260.0, 0.0)));
                    if r.double_clicked() && f.is_dir() {
                        open = Some((f.name.clone(), f.fd));
                    } else if r.clicked() {
                        let many = ui.input(|i| i.modifiers.command);
                        if !many {
                            self.browser.chosen.clear();
                        }
                        if !(many && self.browser.chosen.remove(&f.name)) {
                            self.browser.chosen.insert(f.name.clone());
                        }
                    }
                    ui.label(if f.is_dir() { String::new() } else { f.size.to_string() });
                    ui.weak(f.date_text());
                    ui.end_row();
                }
            });
        });
        if let Some(d) = open {
            self.browser.at.push(d);
            self.browser.chosen.clear();
            self.browser.load();
        } else if let Some(n) = go {
            self.browser.at.truncate(n);
            self.browser.load();
        }
    }

    fn dropped(&mut self, ctx: &egui::Context, busy: &[String]) {
        let paths: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if paths.is_empty() || self.ask.is_some() || self.flash.is_some() {
            return;
        }
        let image = |p: &PathBuf| p.extension().is_some_and(|e| ["img", "dsk", "os9"].iter().any(|x| e.eq_ignore_ascii_case(x)));
        if paths.iter().all(image) {
            self.add(paths);
        } else if self.tab == Tab::Files && !self.browser.path.is_empty() && self.browser.error.is_none() {
            if busy.contains(&self.browser.path) {
                self.say(Err("The machine uses this image: stop it first.".into()));
            } else {
                self.import(paths);
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let busy = self.busy();
        let (state, error) = {
            let mut s = self.engine.shared();
            (s.state, s.error.take())
        };
        if let Some(e) = error {
            self.say(Err(e));
        }
        let busy = &busy[..];
        self.dropped(&ctx, busy);
        egui::Panel::left("library").default_size(270.0).show(ui, |ui| self.library(ui, state, busy));
        egui::Panel::top("controls").show(ui, |ui| self.controls(ui, state));
        if let Some((good, m)) = self.message.clone() {
            egui::Panel::bottom("message").show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("×").clicked() {
                        self.message = None;
                    }
                    let c = if good { ui.visuals().text_color() } else { Color32::from_rgb(0xff, 0x80, 0x70) };
                    ui.add(egui::Label::new(RichText::new(m).color(c)).wrap());
                });
            });
        }
        egui::CentralPanel::default().show(ui, |ui| match self.tab {
            Tab::Screen => self.screen(ui, state),
            Tab::Files => self.files(ui, busy),
        });
        self.question(&ctx);
        if let Some(d) = &mut self.flash {
            // half a design in the flash is of no use: finish first
            if d.busy() && ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            if !d.show(&ctx) {
                self.flash = None;
            }
        }

        if let Some((_, s)) = self.typed.take_if(|t| Instant::now() >= t.0) {
            self.engine.send(Cmd::Type(s.replace("\\r", "\r").into_bytes()));
        }
        if let Some((_, path)) = self.shot.take_if(|s| Instant::now() >= s.0) {
            let done = ctx.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |i| {
                let mut d = format!("P6 {} {} 255\n", i.resolution()[0], i.resolution()[1]).into_bytes();
                d.extend(i.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]));
                let _ = std::fs::write(path, d);
                done.send_viewport_cmd(egui::ViewportCommand::Close);
            })));
        }
        if self.shot.is_some() || self.typed.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let flag = |b: bool| if b { "1" } else { "0" };
        let images: Vec<String> = self.items.iter().map(|i| format!("{}|{}", flag(i.keep), i.path)).collect();
        storage.set_string("images", images.join("\n"));
        let seconds: Vec<String> = self.items.iter().filter_map(|i| Some(format!("{}|{}", i.path, i.second.as_ref()?))).collect();
        storage.set_string("seconds", seconds.join("\n"));
        storage.set_string("slow", flag(self.slow).into());
        storage.set_string("clock", flag(self.set_clock).into());
    }
}

/// tn20k-gui [IMAGE] and, mainly for tests, the options below.
fn options() -> Result<Options, String> {
    let mut o = Options { image: None, disk2: None, start: false, discard: false, files: false, flash: false, port: None, ice_port: 6820, typed: None, screenshot: None, after: 10.0 };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--start" => o.start = true,
            "--discard" => o.discard = true,
            "--files" => o.files = true,
            "--flash" => o.flash = true,
            "--disk2" => o.disk2 = Some(value()?),
            "--port" => o.port = Some(value()?),
            "--ice-port" => o.ice_port = value()?.parse().map_err(|_| "--ice-port: a TCP port")?,
            "--type" => o.typed = Some(value()?),
            "--screenshot" => o.screenshot = Some(value()?.into()), // PPM, then ends
            "--after" => o.after = value()?.parse().map_err(|_| "--after: seconds")?,
            _ if a.starts_with("--") => return Err(format!("unknown argument {a}")),
            _ => o.image = Some(a),
        }
    }
    Ok(o)
}

fn main() -> eframe::Result {
    let o = options().unwrap_or_else(|e| {
        eprintln!("tn20k-gui: {e}");
        std::process::exit(2);
    });
    let native = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1090.0, 640.0]).with_min_inner_size([760.0, 440.0]),
        persist_window: o.screenshot.is_none(),
        ..Default::default()
    };
    eframe::run_native("Tang Nano 20K - 6809", native, Box::new(|cc| Ok(Box::new(App::new(cc, o)))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{kittest::Queryable, Harness};
    use std::io::{Read, Write};
    use std::sync::mpsc::{channel, Receiver};
    use tn20k::proto::{self, *};
    use tn20k::rbf::blank;

    /// Answers like the board does, and hands on what is typed.
    fn fake_board() -> (String, Receiver<u8>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let name = format!("tcp:{}", l.local_addr().unwrap());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let (mut p, mut buf) = (Parser::default(), [0; 1024]);
                while let Ok(n @ 1..) = s.read(&mut buf) {
                    for i in p.feed(&buf[..n]) {
                        let _ = match i {
                            proto::Item::Text(t) => t.iter().try_for_each(|b| tx.send(*b)).map_err(|_| std::io::ErrorKind::Other.into()),
                            proto::Item::Frame(C_HELLO, _) => s.write_all(&checked_frame(B_HELLO, &[1, 0, 1, 25])),
                            proto::Item::Frame(C_BAUD, d) => s.write_all(&checked_frame(B_BAUD, &d[..2])),
                            _ => Ok(()),
                        };
                    }
                }
            }
        });
        (name, rx)
    }

    fn window(image: &Path, port: Option<String>, files: bool) -> Harness<'static, App> {
        let o = Options { image: Some(image.to_str().unwrap().into()), disk2: None, start: !files, discard: false, files, flash: false, port, ice_port: 0, typed: None, screenshot: None, after: 0.0 };
        Harness::builder().with_size([1100.0, 640.0]).build_eframe(|cc| App::new(cc, o))
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tn20k-gui-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn names(p: &Path) -> Vec<String> {
        let v = Volume::open(p.to_str().unwrap()).unwrap();
        v.list(v.root()).unwrap().into_iter().map(|e| e.name).collect()
    }

    fn click(h: &mut Harness<App>, label: &str) {
        h.get_by_label(label).click();
        h.run_steps(3);
    }

    #[test]
    fn alt_and_function_keys() {
        let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let text = |t: &str| egui::Event::Text(t.into());
        let sent = |e: &[egui::Event]| keys_of(e).into_iter().flat_map(|k| k.0).collect::<Vec<u8>>();
        let (none, alt) = (egui::Modifiers::NONE, egui::Modifiers::ALT);
        // the character comes as a text too, or not
        assert_eq!(sent(&[key(Key::F, alt), text("f"), key(Key::X, alt), text("x")]), b"\x1bf\x1bx");
        assert_eq!(sent(&[key(Key::F, alt)]), b"\x1bf");
        assert_eq!(sent(&[key(Key::F, alt | egui::Modifiers::SHIFT), text("F")]), b"\x1bF");
        // the Mac's Option key: \u{192} of Option-F, and @ of Option-L in German
        assert_eq!(sent(&[key(Key::F, alt), text("\u{192}")]), b"\x1bf");
        assert_eq!(sent(&[key(Key::L, alt), text("@")]), b"@");
        // without Alt the text alone counts
        assert_eq!(sent(&[key(Key::F, none), text("f")]), b"f");
        let names = [Key::F1, Key::F2, Key::F3, Key::F4, Key::F5, Key::F6, Key::F7, Key::F8, Key::F9, Key::F10, Key::F11, Key::F12];
        for (k, want) in names.iter().zip(["OP", "OQ", "OR", "OS", "[15~", "[17~", "[18~", "[19~", "[20~", "[21~", "[23~", "[24~"]) {
            assert_eq!(sent(&[key(*k, none)]), format!("\x1b{want}").as_bytes());
        }
        for (k, want) in [(Key::Home, "[H"), (Key::End, "[F"), (Key::Insert, "[2~"), (Key::PageUp, "[5~"), (Key::PageDown, "[6~")] {
            assert_eq!(sent(&[key(k, none)]), format!("\x1b{want}").as_bytes());
        }
        assert!(sent(&[key(Key::F13, none)]).is_empty());
        // with Ctrl, Alt and Shift, as xterm has it
        let (ctrl, shift) = (egui::Modifiers::CTRL, egui::Modifiers::SHIFT);
        for (k, m, want) in [(Key::F9, ctrl, "[20;5~"), (Key::F5, alt, "[15;3~"), (Key::F4, shift, "[1;2S"), (Key::F1, ctrl | alt, "[1;7P")] {
            assert_eq!(sent(&[key(k, m)]), format!("\x1b{want}").as_bytes());
        }
        assert_eq!(sent(&[key(Key::C, ctrl)]), b"\x03");
    }

    #[test]
    fn files_go_in_and_out_of_an_image() {
        let d = temp("files");
        let image = d.join("a.dsk");
        std::fs::write(&image, blank(2880, "TEST")).unwrap();
        let mut h = window(&image, None, true);
        h.run_steps(3);

        click(&mut h, "New directory…");
        h.event(egui::Event::Text("SRC".into()));
        h.run_steps(3);
        click(&mut h, "Create");
        assert_eq!(names(&image), ["SRC"]);

        let f = d.join("my text.b09");
        std::fs::write(&f, "one\r\ntwo\n").unwrap();
        h.state_mut().import(vec![f.clone()]);
        h.run_steps(3);
        assert_eq!(names(&image), ["SRC", "my_text.b09"]);
        let v = Volume::open(image.to_str().unwrap()).unwrap();
        assert_eq!(v.read(v.find(v.root(), "my_text.b09").unwrap().unwrap().fd).unwrap(), b"one\rtwo\r");

        // a name that is taken: only after a yes
        std::fs::write(&f, "new").unwrap();
        for (answer, size) in [("Cancel", 8), ("Replace", 3)] {
            h.state_mut().import(vec![f.clone()]);
            h.run_steps(3);
            click(&mut h, answer);
            let v = Volume::open(image.to_str().unwrap()).unwrap();
            assert_eq!(v.find(v.root(), "my_text.b09").unwrap().unwrap().size, size);
        }

        let row = format!("{:<30}", "my_text.b09");
        click(&mut h, &row);
        click(&mut h, "Delete…");
        click(&mut h, "Cancel");
        assert_eq!(names(&image).len(), 2);
        click(&mut h, "Delete…");
        click(&mut h, "Delete");
        assert_eq!(names(&image), ["SRC"]);
        assert!(h.state().stale.contains(image.to_str().unwrap()));
        drop(h);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_images_beside_the_program_are_found() {
        let d = temp("beside");
        let (old, new) = (d.join("old"), d.join("new"));
        let path = |d: &Path, n: usize| d.join(BUNDLED[n]).to_str().unwrap().to_string();
        let list = |items: &[super::Item]| items.iter().map(|i| (i.path.clone(), i.keep, i.second.clone())).collect::<Vec<_>>();
        for d in [&old, &new] {
            std::fs::create_dir_all(d).unwrap();
            (0..2).for_each(|n| std::fs::write(path(d, n), "x").unwrap());
        }
        let bundled = vec![(path(&new, 0), true, Some(path(&new, 1))), (path(&new, 1), true, None)];
        // the first start
        assert_eq!(list(&restore("", "", Some(&new)).0), bundled);
        assert!(restore("", "", Some(&d)).0.is_empty() && restore("", "", None).0.is_empty());

        // a file that is there stays in the list, whatever is beside the program
        let images = format!("0|{}\n1|{}", path(&old, 0), path(&old, 1));
        let seconds = format!("{}|{}", path(&old, 0), path(&old, 1));
        let (items, moved) = restore(&images, &seconds, Some(&new));
        assert_eq!(list(&items), [(path(&old, 0), false, Some(path(&old, 1))), (path(&old, 1), true, None)]);
        assert!(moved.is_empty());

        // only the games are gone; then both, with the new ones in the list too
        std::fs::remove_file(path(&old, 1)).unwrap();
        let (items, moved) = restore(&images, &seconds, Some(&new));
        assert_eq!(list(&items), [(path(&old, 0), false, Some(path(&new, 1))), (path(&new, 1), true, None)]);
        assert_eq!(moved, [BUNDLED[1]]);
        std::fs::remove_file(path(&old, 0)).unwrap();
        let (items, moved) = restore(&format!("{images}\n1|{}", path(&new, 0)), &seconds, Some(&new));
        assert_eq!(list(&items), [(path(&new, 0), false, Some(path(&new, 1))), (path(&new, 1), true, None)]);
        assert_eq!(moved, BUNDLED);

        // nothing to take instead: the list says so
        let (items, moved) = restore(&images, &seconds, Some(&d));
        assert_eq!(list(&items), [(path(&old, 0), false, Some(path(&old, 1))), (path(&old, 1), true, None)]);
        assert!(moved.is_empty() && items[0].about.starts_with("the file is not there"), "{}", items[0].about);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_new_disk_is_the_second_one() {
        let d = temp("second");
        let (image, data, fuzix) = (d.join("a.dsk"), d.join("data.dsk"), d.join("games.img"));
        let mut boots = blank(2880, "TEST");
        boots[34 * 36 * 256..][..2].copy_from_slice(b"OS");
        boots[0x17] = 1;
        std::fs::write(&image, boots).unwrap();
        let mut f = vec![0; 2048];
        f[512..514].copy_from_slice(&[0x31, 0xc6]);
        std::fs::write(&fuzix, f).unwrap();
        let mut h = window(&image, None, true);
        h.state_mut().add(vec![fuzix.clone()]);
        h.state_mut().make_disk(data.clone());
        assert!(names(&data).is_empty());
        h.state_mut().chosen = Some(0);
        h.run_steps(3);
        assert!(h.state().items[0].bootable);
        h.get_by_label("Second disk").click();
        h.run_steps(3);
        assert!(h.query_by_role_and_label(egui::accesskit::Role::Button, "games.img").is_none(), "offered a disk of the other system");
        h.get_by_role_and_label(egui::accesskit::Role::Button, "data.dsk").click();
        h.run_steps(3);
        assert_eq!(h.state().items[0].second.as_deref(), data.to_str());
        h.state_mut().booted = Some((h.state().items[0].path.clone(), h.state().items[0].second.clone()));
        h.state_mut().stale.clear();
        assert!(h.state().can_go_on(&h.state().items[0]));
        h.state_mut().stale.insert(data.to_str().unwrap().into());
        assert!(!h.state().can_go_on(&h.state().items[0]));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn keys_reach_the_board_and_its_image_is_locked() {
        let d = temp("keys");
        let image = d.join("a.dsk");
        std::fs::write(&image, blank(2880, "TEST")).unwrap();
        let (port, typed) = fake_board();
        let mut h = window(&image, Some(port), false);
        for _ in 0..200 {
            h.run_steps(1);
            if h.state().engine.shared().state == State::Running {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(h.state().engine.shared().state == State::Running);
        h.run_steps(3);
        let key = |key, ctrl| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: if ctrl { egui::Modifiers::CTRL } else { egui::Modifiers::NONE },
        };
        let events = [
            egui::Event::Text("dir".into()),
            key(Key::Enter, false),
            key(Key::Tab, false),
            key(Key::Escape, false),
            key(Key::ArrowUp, false),
            key(Key::S, true),
            key(Key::Q, true),
            key(Key::E, true),
            egui::Event::Copy,
            key(Key::Backspace, false),
            key(Key::F1, false),
            key(Key::F10, false),
            key(Key::Home, false),
            key(Key::PageDown, false),
        ];
        for e in events {
            h.event(e);
            h.run_steps(2);
        }
        let want = b"dir\r\t\x1b\x1b[A\x13\x11\x05\x03\x08\x1bOP\x1b[21~\x1b[H\x1b[6~";
        let got: Vec<u8> = want.iter().map_while(|_| typed.recv_timeout(Duration::from_secs(2)).ok()).collect();
        assert_eq!(got, want);

        click(&mut h, "Files");
        assert!(h.query_by_label_contains("stop it to change files").is_some());
        click(&mut h, "New directory…");
        assert!(h.state().ask.is_none(), "a change was offered while the machine runs");
        click(&mut h, "Stop");
        for _ in 0..100 {
            h.run_steps(1);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(h.query_by_label_contains("stop it to change files").is_none());
        drop(h);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_flash_is_saved_before_it_is_written() {
        static LOG: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
        let d = temp("flash");
        let image = d.join("a.dsk");
        std::fs::write(&image, blank(2880, "TEST")).unwrap();
        let mut h = window(&image, None, true);
        h.state_mut().board = flashui::Board {
            write: |b, p| {
                p("Writing", 0.5);
                LOG.lock().unwrap().push(format!("write {}", b.len()));
                Ok(())
            },
            save: |p| {
                p("Reading", 0.5);
                LOG.lock().unwrap().push("save".into());
                Ok(b"old".to_vec())
            },
        };
        h.run_steps(3);
        click(&mut h, "Board flash…");
        let (bits, old) = (d.join("new.bin"), d.join("old.bin"));
        std::fs::write(&bits, [0xff, 0xff, 0xa5, 0xc3, 0]).unwrap();
        h.state_mut().flash.as_mut().unwrap().file = Some(bits.clone());
        h.run_steps(3);
        click(&mut h, "Write to the board"); // no place for the old contents yet
        assert!(!h.state().flash.as_ref().unwrap().busy());

        let wait = |h: &mut Harness<App>| {
            for _ in 0..200 {
                h.run_steps(1);
                if !h.state().flash.as_ref().unwrap().busy() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            h.run_steps(2);
        };
        h.state_mut().flash.as_mut().unwrap().backup = Some(old.clone());
        h.run_steps(3);
        click(&mut h, "Write to the board");
        wait(&mut h);
        assert!(h.query_by_label_contains("Done.").is_some());
        assert_eq!(*LOG.lock().unwrap(), ["save", "write 5"]);
        assert_eq!(std::fs::read(&old).unwrap(), b"old");

        // a file that is no bitstream: the board is not touched
        std::fs::write(&bits, "hello").unwrap();
        click(&mut h, "Write to the board");
        wait(&mut h);
        assert!(h.query_by_label_contains("no Gowin bitstream").is_some());
        assert_eq!(LOG.lock().unwrap().len(), 2);
        click(&mut h, "Close");
        assert!(h.state().flash.is_none());
        drop(h);
        std::fs::remove_dir_all(d).unwrap();
    }
}
