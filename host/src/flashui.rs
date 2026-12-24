//! The window's dialog for the board's flash.
use eframe::egui::{self, vec2, Color32, RichText};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tn20k::flash::{self, Progress};

/// The bitstream that comes with the program, next to it.
const OURS: &str = "rs6809fpga_6809.fs";

/// What touches the board; tests put their own in its place.
#[derive(Clone, Copy)]
pub struct Board {
    pub write: fn(&[u8], Progress) -> std::io::Result<()>,
    pub save: fn(Progress) -> std::io::Result<Vec<u8>>,
}

impl Default for Board {
    fn default() -> Board {
        Board { write: flash::write, save: flash::save }
    }
}

#[derive(Default)]
struct Work {
    what: String,
    part: f32,
    end: Option<Result<String, String>>,
}

pub struct Dialog {
    board: Board,
    pub file: Option<PathBuf>,
    /// Where the flash's present contents go first.
    pub backup: Option<PathBuf>,
    pub want_backup: bool,
    work: Option<Arc<Mutex<Work>>>,
    end: Option<Result<String, String>>,
}

fn name(p: &std::path::Path) -> String {
    p.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// A backup goes to a new name first, so that a failure never costs an older file.
fn keep(to: &PathBuf, data: &[u8]) -> Result<(), String> {
    let mut part = to.clone().into_os_string();
    part.push(".part");
    std::fs::write(&part, data).and_then(|()| std::fs::rename(&part, to)).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("{}: {e}", to.display())
    })
}

impl Dialog {
    pub fn new(board: Board) -> Dialog {
        let ours = std::env::current_exe().ok().map(|p| p.with_file_name(OURS)).filter(|p| p.exists());
        Dialog { board, file: ours, backup: None, want_backup: true, work: None, end: None }
    }

    pub fn busy(&self) -> bool {
        self.work.is_some()
    }

    /// Saves the flash to `backup`, if given, and then writes `file`, if given.
    pub fn run(&mut self, ctx: &egui::Context, backup: Option<PathBuf>, file: Option<PathBuf>) {
        let (board, ctx) = (self.board, ctx.clone());
        let work = Arc::new(Mutex::new(Work::default()));
        self.end = None;
        self.work = Some(work.clone());
        std::thread::spawn(move || {
            let lock = || work.lock().unwrap_or_else(|e| e.into_inner());
            let mut show = |what: &str, part: f32| {
                let mut w = lock();
                (w.what, w.part) = (what.into(), part);
                ctx.request_repaint();
            };
            let mut all = || {
                // a file that is no good is found before the board is touched
                let data = match &file {
                    Some(f) => {
                        let d = std::fs::read(f).and_then(|d| flash::image(&d).map(|_| d));
                        Some(d.map_err(|e| format!("{}: {e}", f.display()))?)
                    }
                    None => None,
                };
                if let Some(to) = &backup {
                    keep(to, &(board.save)(&mut show).map_err(|e| e.to_string())?)?;
                }
                if let Some(d) = data {
                    (board.write)(&d, &mut show).map_err(|e| e.to_string())?;
                    return Ok("Done. The board now starts this design at power-on.".into());
                }
                Ok(format!("Saved to {}", backup.as_ref().map_or_else(String::new, |b| b.display().to_string())))
            };
            // a panic must not leave the window waiting
            let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut all)).unwrap_or_else(|_| Err("the program failed; try again".into()));
            lock().end = Some(end);
            ctx.request_repaint();
        });
    }

    fn choose_backup(&mut self) {
        let d = rfd::FileDialog::new().add_filter("Saved flash", &["bin"]).set_file_name("tang-nano-20k-flash.bin");
        if let Some(p) = d.save_file() {
            self.backup = Some(p);
        }
    }

    /// false: closed.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        if let Some(w) = &self.work {
            let end = w.lock().unwrap_or_else(|e| e.into_inner()).end.take();
            if end.is_some() {
                self.end = end;
                self.work = None;
            }
        }
        let mut open = true;
        let mut go = None;
        let r = egui::Modal::new(egui::Id::unique("flash")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading("Board flash");
            ui.label("The FPGA starts from its flash at power-on. Write the 6809 machine there once, and the board needs no other tool.");
            ui.add_space(6.0);
            if let Some(w) = &self.work {
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                ui.label(if w.what.is_empty() { "Connecting" } else { &w.what });
                ui.add(egui::ProgressBar::new(w.part).show_percentage());
                ui.colored_label(crate::AMBER, "Do not unplug the board.");
                return;
            }
            ui.horizontal(|ui| {
                ui.label("Bitstream:");
                ui.strong(self.file.as_deref().map_or("none".into(), name));
                if ui.button("Choose…").clicked() {
                    let d = rfd::FileDialog::new().add_filter("Bitstream or saved flash", &["fs", "bin"]);
                    if let Some(p) = d.pick_file() {
                        self.file = Some(p);
                        self.end = None;
                    }
                }
            });
            ui.checkbox(&mut self.want_backup, "First save what is in the flash now");
            if self.want_backup {
                ui.horizontal(|ui| {
                    ui.label("Save to:");
                    ui.strong(self.backup.as_deref().map_or("not chosen yet".into(), name));
                    if ui.button("Choose place…").clicked() {
                        self.choose_backup();
                    }
                });
                ui.weak("Choose the saved file as the bitstream to put it back.");
            } else {
                ui.colored_label(crate::AMBER, "What is in the flash now, such as the maker's design, will be lost.");
            }
            match &self.end {
                Some(Ok(s)) => _ = ui.label(RichText::new(s).strong()),
                Some(Err(s)) => _ = ui.colored_label(Color32::from_rgb(0xff, 0x80, 0x70), s),
                None => {}
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ready = !self.want_backup || self.backup.is_some();
                let b = egui::Button::new(RichText::new("Write to the board").color(Color32::BLACK).strong()).fill(crate::AMBER).min_size(vec2(0.0, 0.0));
                if ui.add_enabled(ready && self.file.is_some(), b).clicked() {
                    go = Some((self.backup.clone().filter(|_| self.want_backup), self.file.clone()));
                }
                if ui.add_enabled(self.want_backup && self.backup.is_some(), egui::Button::new("Only save")).clicked() {
                    go = Some((self.backup.clone(), None));
                }
                if ui.button("Close").clicked() {
                    open = false;
                }
            });
        });
        if let Some((backup, file)) = go {
            self.run(ctx, backup, file);
        }
        open && (self.busy() || !r.should_close())
    }
}
