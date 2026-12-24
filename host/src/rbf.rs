//! OS-9's file system (RBF) inside a disk image: list, read, add, delete.
//! The image is either a card's, with every 256-byte sector twice in a card
//! sector and the disk at $28000 (mc09sd), or the bare sectors (.dsk).
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};

pub const LSN: usize = 256;
/// Card sector where the first disk starts.
pub const CARD_START: u32 = 0x28000;
/// The boot track, "OS" first: what CamelForth's NITROS9 loads.
const BOOT_LSN: usize = 34 * 36;
/// Card sector of FUZIX's boot sector; its root file system is $1000 further.
const FUZIX_BOOT: u64 = 0x30000;
const FUZIX_MAGIC: [u8; 2] = 12742u16.to_be_bytes();
const DIR: u8 = 0x80;
const ENTRY: usize = 32;
const SEGMENTS: usize = 48;
/// Read and write for the owner, read for others.
pub const FILE_ATTR: u8 = 0x0b;
const DIR_ATTR: u8 = 0xbf;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Layout {
    Card,
    Flat,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub fd: u32,
    pub attr: u8,
    pub size: u32,
    /// year, month, day, hour, minute
    pub date: [u8; 5],
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.attr & DIR != 0
    }
    pub fn date_text(&self) -> String {
        let [y, m, d, h, min] = self.date;
        format!("{:04}/{m:02}/{d:02} {h:02}:{min:02}", 1900 + u32::from(y))
    }
}

pub struct Volume {
    pub layout: Layout,
    data: Vec<u8>,
    /// As in the file, to write only what has changed.
    before: Vec<u8>,
}

fn bad(s: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s.into())
}

fn num(b: &[u8]) -> usize {
    b.iter().fold(0, |n, b| n << 8 | usize::from(*b))
}

/// Total sectors, if this is a disk's first sector.
fn header(s: &[u8]) -> Option<usize> {
    let (total, map, cluster, root) = (num(&s[0..3]), num(&s[4..6]), num(&s[6..8]), num(&s[8..11]));
    let ok = total > 3 && cluster.is_power_of_two() && map * 8 * cluster >= total && (map * 8).saturating_sub(65536) < total && root > 1 && root < total;
    ok.then_some(total)
}

fn read_at(f: &mut File, at: u64, n: usize) -> io::Result<Vec<u8>> {
    f.seek(SeekFrom::Start(at))?;
    let mut v = Vec::new();
    f.take(n as u64).read_to_end(&mut v)?;
    Ok(v)
}

/// Where the disk is in the file, and its sectors.
pub fn find_disk(f: &mut File) -> io::Result<Option<(Layout, usize)>> {
    for (layout, at) in [(Layout::Card, u64::from(CARD_START) * 512), (Layout::Flat, 0)] {
        let s = read_at(f, at, LSN)?;
        if let Some(total) = (s.len() == LSN).then(|| header(&s)).flatten() {
            if layout == Layout::Card || f.metadata()?.len() >= (total * LSN) as u64 {
                return Ok(Some((layout, total)));
            }
        }
    }
    Ok(None)
}

/// The same file, also under another name.
pub fn same_file(a: &str, b: &str) -> bool {
    a == b || std::fs::canonicalize(a).is_ok_and(|a| std::fs::canonicalize(b).is_ok_and(|b| a == b))
}

/// What CamelForth starts the image's system with: NITROS9, FUZIX, or
/// nothing. A card with both starts NitrOS-9.
pub fn boot_word(path: &str) -> io::Result<Option<&'static str>> {
    if Volume::open(path).is_ok_and(|v| v.bootable()) {
        return Ok(Some("NITROS9"));
    }
    let mut f = File::open(path)?;
    // the boot sector's signature, and the root file system's second block
    let boot = read_at(&mut f, FUZIX_BOOT * 512 + 510, 2)?;
    let fs = read_at(&mut f, (FUZIX_BOOT + 0x1000 + 1) * 512, 2)?;
    Ok((boot == [0x55, 0xaa] && fs == FUZIX_MAGIC).then_some("FUZIX"))
}

/// A file system of FUZIX (6809) alone, from the file's start.
pub fn is_fuzix_disk(f: &mut File) -> io::Result<bool> {
    Ok(read_at(f, 512, 2)? == FUZIX_MAGIC)
}

pub fn valid_name(name: &str) -> bool {
    let mut c = name.bytes();
    name.len() <= 28 && c.next().is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_') && c.all(|b| b.is_ascii_alphanumeric() || b"._$-".contains(&b))
}

/// A name OS-9 takes, from a file's name on the PC.
pub fn make_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "._$-".contains(c) { c } else { '_' }).collect();
    let s: String = s.trim_start_matches(['.', '-', '$']).chars().take(28).collect();
    if s.is_empty() { "file".into() } else { s }
}

impl Volume {
    pub fn open(path: &str) -> io::Result<Volume> {
        let mut f = File::open(path)?;
        let (layout, total) = find_disk(&mut f)?.ok_or_else(|| bad("no NitrOS-9 disk in this file"))?;
        let mut data = match layout {
            Layout::Flat => read_at(&mut f, 0, total * LSN)?,
            Layout::Card => {
                let raw = read_at(&mut f, u64::from(CARD_START) * 512, total * 512)?;
                raw.chunks(512).flat_map(|s| &s[..s.len().min(LSN)]).copied().collect()
            }
        };
        data.resize(total * LSN, 0);
        Ok(Volume { layout, before: data.clone(), data })
    }

    /// Write the changed sectors to the file.
    pub fn save(&mut self, path: &str) -> io::Result<()> {
        let mut f = OpenOptions::new().write(true).open(path)?;
        for (i, (s, old)) in self.data.chunks(LSN).zip(self.before.chunks(LSN)).enumerate() {
            if s != old {
                match self.layout {
                    Layout::Flat => {
                        f.seek(SeekFrom::Start((i * LSN) as u64))?;
                        f.write_all(s)?;
                    }
                    Layout::Card => {
                        f.seek(SeekFrom::Start((u64::from(CARD_START) + i as u64) * 512))?;
                        f.write_all(&[s, s].concat())?;
                    }
                }
            }
        }
        f.sync_all()?;
        self.before.clone_from(&self.data);
        Ok(())
    }

    pub fn total(&self) -> usize {
        self.data.len() / LSN
    }

    pub fn name(&self) -> String {
        let mut s = String::new();
        for b in &self.data[0x1f..0x3f] {
            if b & 0x7f >= 0x20 {
                s.push(char::from(b & 0x7f));
            }
            if *b == 0 || b & 0x80 != 0 {
                break;
            }
        }
        s
    }

    pub fn bootable(&self) -> bool {
        self.data.get(BOOT_LSN * LSN..).is_some_and(|s| s.starts_with(b"OS")) && num(&self.data[0x15..0x18]) != 0
    }

    pub fn root(&self) -> u32 {
        num(&self.data[8..11]) as u32
    }

    fn sector(&self, n: usize) -> io::Result<&[u8]> {
        self.data.get(n * LSN..(n + 1) * LSN).ok_or_else(|| bad(format!("sector {n} is outside the disk")))
    }

    fn sector_mut(&mut self, n: usize) -> io::Result<&mut [u8]> {
        self.data.get_mut(n * LSN..(n + 1) * LSN).ok_or_else(|| bad(format!("sector {n} is outside the disk")))
    }

    fn segments(&self, fd: u32) -> io::Result<Vec<(usize, usize)>> {
        let s = self.sector(fd as usize)?;
        let v: Vec<_> = s[16..].chunks_exact(5).take(SEGMENTS).map(|g| (num(&g[..3]), num(&g[3..]))).take_while(|g| g.1 != 0).collect();
        if v.iter().any(|g| g.0 + g.1 > self.total()) {
            return Err(bad(format!("file descriptor {fd} is damaged")));
        }
        Ok(v)
    }

    /// The sectors of a file, in order.
    fn sectors(&self, fd: u32) -> io::Result<Vec<usize>> {
        Ok(self.segments(fd)?.iter().flat_map(|g| g.0..g.0 + g.1).collect())
    }

    fn size(&self, fd: u32) -> io::Result<usize> {
        Ok(num(&self.sector(fd as usize)?[9..13]))
    }

    pub fn read(&self, fd: u32) -> io::Result<Vec<u8>> {
        let size = self.size(fd)?;
        let secs = self.sectors(fd)?;
        if size > secs.len() * LSN {
            return Err(bad(format!("file descriptor {fd} is damaged")));
        }
        let mut v = Vec::with_capacity(secs.len() * LSN);
        for s in secs {
            v.extend_from_slice(self.sector(s)?);
        }
        v.truncate(size);
        Ok(v)
    }

    /// (offset in the directory, name, fd)
    fn raw_entries(&self, dir: u32) -> io::Result<Vec<(usize, String, u32)>> {
        let d = self.read(dir)?;
        let mut out = Vec::new();
        for (i, e) in d.chunks_exact(ENTRY).enumerate() {
            if e[0] == 0 {
                continue;
            }
            let end = e[..29].iter().position(|b| b & 0x80 != 0 || *b == 0).map_or(29, |p| p + usize::from(e[p] != 0));
            let name = e[..end].iter().map(|b| char::from(b & 0x7f)).collect();
            out.push((i * ENTRY, name, num(&e[29..]) as u32));
        }
        Ok(out)
    }

    pub fn list(&self, dir: u32) -> io::Result<Vec<Entry>> {
        let mut v = Vec::new();
        for (_, name, fd) in self.raw_entries(dir)? {
            if name == "." || name == ".." {
                continue;
            }
            let s = self.sector(fd as usize)?;
            v.push(Entry { name, fd, attr: s[0], size: num(&s[9..13]) as u32, date: [s[3], s[4], s[5], s[6], s[7]] });
        }
        v.sort_by_key(|e| (!e.is_dir(), e.name.to_ascii_lowercase()));
        Ok(v)
    }

    pub fn find(&self, dir: u32, name: &str) -> io::Result<Option<Entry>> {
        Ok(self.list(dir)?.into_iter().find(|e| e.name.eq_ignore_ascii_case(name)))
    }

    // the allocation map: a bit for a cluster, the first is bit 7

    fn used(&self, n: usize) -> bool {
        self.data[LSN + n / 8] & (0x80 >> (n % 8)) != 0
    }

    fn mark(&mut self, n: usize, used: bool) {
        let bit = 0x80 >> (n % 8);
        let b = &mut self.data[LSN + n / 8];
        *b = if used { *b | bit } else { *b & !bit };
    }

    pub fn free_sectors(&self) -> usize {
        let c = num(&self.data[6..8]);
        (0..self.total() / c).filter(|n| !self.used(*n)).count() * c
    }

    fn check_writable(&self) -> io::Result<()> {
        if num(&self.data[6..8]) != 1 {
            return Err(bad("disks with more than one sector per cluster are read only here"));
        }
        Ok(())
    }

    /// Take `n` sectors: in one piece if there is one, else the largest first.
    fn allocate(&mut self, n: usize) -> io::Result<Vec<(usize, usize)>> {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for s in (0..self.total()).filter(|s| !self.used(*s)) {
            match runs.last_mut() {
                Some(r) if r.0 + r.1 == s && r.1 < 65535 => r.1 += 1,
                _ => runs.push((s, 1)),
            }
        }
        if runs.iter().map(|r| r.1).sum::<usize>() < n {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "the disk is full"));
        }
        let mut got = Vec::new();
        if let Some(r) = runs.iter().find(|r| r.1 >= n) {
            got.push((r.0, n));
        } else {
            runs.sort_by_key(|r| std::cmp::Reverse(r.1));
            let mut left = n;
            for r in runs {
                if left == 0 {
                    break;
                }
                got.push((r.0, r.1.min(left)));
                left -= r.1.min(left);
            }
        }
        if n == 0 {
            got.clear();
        }
        if got.len() > SEGMENTS {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "the free space is in too many pieces"));
        }
        for s in got.iter().flat_map(|g| g.0..g.0 + g.1) {
            self.mark(s, true);
        }
        Ok(got)
    }

    fn put_segments(&mut self, fd: u32, segs: &[(usize, usize)]) -> io::Result<()> {
        let s = self.sector_mut(fd as usize)?;
        s[16..].fill(0);
        for (g, at) in segs.iter().zip(s[16..].chunks_exact_mut(5)) {
            at[..3].copy_from_slice(&(g.0 as u32).to_be_bytes()[1..]);
            at[3..].copy_from_slice(&(g.1 as u16).to_be_bytes());
        }
        Ok(())
    }

    /// Room for one more entry: a deleted one's, or at the end.
    fn free_slot(&mut self, dir: u32) -> io::Result<usize> {
        let d = self.read(dir)?;
        if let Some(i) = d.chunks_exact(ENTRY).position(|e| e[0] == 0) {
            return Ok(i * ENTRY);
        }
        let at = d.len();
        let mut segs = self.segments(dir)?;
        if at + ENTRY > segs.iter().map(|g| g.1).sum::<usize>() * LSN {
            let last = segs.last().map(|g| g.0 + g.1);
            let new = match last {
                Some(n) if n < self.total() && !self.used(n) && segs[segs.len() - 1].1 < 65535 => {
                    self.mark(n, true);
                    segs.last_mut().unwrap().1 += 1;
                    n
                }
                _ if segs.len() < SEGMENTS => {
                    let g = self.allocate(1)?[0];
                    segs.push(g);
                    g.0
                }
                _ => return Err(io::Error::new(io::ErrorKind::StorageFull, "the directory is full")),
            };
            self.sector_mut(new)?.fill(0);
            self.put_segments(dir, &segs)?;
        }
        self.sector_mut(dir as usize)?[9..13].copy_from_slice(&((at + ENTRY) as u32).to_be_bytes());
        Ok(at)
    }

    fn put_entry(&mut self, dir: u32, at: usize, e: &[u8; ENTRY]) -> io::Result<()> {
        let s = *self.sectors(dir)?.get(at / LSN).ok_or_else(|| bad("the directory is damaged"))?;
        self.sector_mut(s)?[at % LSN..at % LSN + ENTRY].copy_from_slice(e);
        Ok(())
    }

    /// All or nothing: a failed change leaves the volume as it was.
    fn change<T>(&mut self, f: impl FnOnce(&mut Self) -> io::Result<T>) -> io::Result<T> {
        self.check_writable()?;
        let old = self.data.clone();
        let r = f(self);
        if r.is_err() {
            self.data = old;
        }
        r
    }

    fn create(&mut self, dir: u32, name: &str, data: &[u8], attr: u8, date: [u8; 5]) -> io::Result<u32> {
        if !valid_name(name) {
            return Err(bad(format!("{name}: not a name for OS-9 (28 letters, digits, . _ $ -)")));
        }
        if self.find(dir, name)?.is_some() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{name} exists already")));
        }
        let at = self.free_slot(dir)?;
        let fd = self.allocate(1)?[0].0;
        let segs = self.allocate(data.len().div_ceil(LSN))?;
        let s = self.sector_mut(fd)?;
        s.fill(0);
        s[0] = attr;
        s[3..8].copy_from_slice(&date);
        s[8] = 1;
        s[9..13].copy_from_slice(&(data.len() as u32).to_be_bytes());
        s[13..16].copy_from_slice(&date[..3]);
        self.put_segments(fd as u32, &segs)?;
        for (n, part) in segs.iter().flat_map(|g| g.0..g.0 + g.1).zip(data.chunks(LSN)) {
            let s = self.sector_mut(n)?;
            s.fill(0);
            s[..part.len()].copy_from_slice(part);
        }
        self.put_entry(dir, at, &entry(name, fd as u32))?;
        Ok(fd as u32)
    }

    pub fn add(&mut self, dir: u32, name: &str, data: &[u8], attr: u8, date: [u8; 5]) -> io::Result<u32> {
        self.change(|v| v.create(dir, name, data, attr & !DIR, date))
    }

    /// Put `data` in place of a file, with the old one's attributes.
    pub fn replace(&mut self, dir: u32, name: &str, data: &[u8], date: [u8; 5]) -> io::Result<u32> {
        self.change(|v| {
            let old = v.find(dir, name)?.ok_or(io::ErrorKind::NotFound)?;
            if old.is_dir() {
                return Err(bad(format!("{name} is a directory")));
            }
            v.remove(dir, &old.name)?;
            v.create(dir, &old.name, data, old.attr, date)
        })
    }

    pub fn make_dir(&mut self, dir: u32, name: &str, date: [u8; 5]) -> io::Result<u32> {
        self.change(|v| {
            let fd = v.create(dir, name, &[0; 2 * ENTRY], DIR_ATTR, date)?;
            v.put_entry(fd, 0, &entry("..", dir))?;
            v.put_entry(fd, ENTRY, &entry(".", fd))?;
            Ok(fd)
        })
    }

    fn remove(&mut self, dir: u32, name: &str) -> io::Result<()> {
        let (at, _, fd) = self.raw_entries(dir)?.into_iter().find(|e| e.1.eq_ignore_ascii_case(name)).ok_or(io::ErrorKind::NotFound)?;
        if fd == num(&self.data[0x18..0x1b]) as u32 && fd != 0 {
            return Err(bad(format!("{name} is needed to boot")));
        }
        if self.sector(fd as usize)?[0] & DIR != 0 && !self.list(fd)?.is_empty() {
            return Err(bad(format!("{name} is not empty")));
        }
        // the boot file is found by its sectors, not by its name
        let boot = num(&self.data[0x15..0x18]);
        let secs = self.sectors(fd)?;
        if boot != 0 && (secs.contains(&boot) || fd as usize == boot) {
            return Err(bad(format!("{name} is needed to boot")));
        }
        let slot = self.sectors(dir)?[at / LSN];
        self.sector_mut(slot)?[at % LSN] = 0;
        let links = &mut self.sector_mut(fd as usize)?[8];
        *links = links.saturating_sub(1);
        if *links == 0 {
            for s in secs {
                self.mark(s, false);
            }
            self.mark(fd as usize, false);
        }
        Ok(())
    }

    pub fn delete(&mut self, dir: u32, name: &str) -> io::Result<()> {
        self.change(|v| v.remove(dir, name))
    }
}

fn entry(name: &str, fd: u32) -> [u8; ENTRY] {
    let mut e = [0; ENTRY];
    e[..name.len()].copy_from_slice(name.as_bytes());
    e[name.len() - 1] |= 0x80;
    e[29..].copy_from_slice(&fd.to_be_bytes()[1..]);
    e
}

/// OS-9 ends lines with CR.
pub fn to_os9_text(d: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(d.len());
    for (i, &b) in d.iter().enumerate() {
        match b {
            b'\n' if i > 0 && d[i - 1] == b'\r' => {}
            b'\n' => v.push(b'\r'),
            _ => v.push(b),
        }
    }
    v
}

pub fn from_os9_text(d: &[u8]) -> Vec<u8> {
    let end: &[u8] = if cfg!(windows) { b"\r\n" } else { b"\n" };
    let mut v = Vec::with_capacity(d.len());
    for &b in d {
        if b == b'\r' { v.extend_from_slice(end) } else { v.push(b) }
    }
    v
}

/// Whether to offer the change of line ends: only text in it.
pub fn looks_like_text(d: &[u8]) -> bool {
    !d.is_empty() && d.iter().all(|b| matches!(b, 0x20..=0x7e | b'\r' | b'\n' | b'\t' | 0x0c))
}

/// A new disk of 4 MB for the user's files.
pub fn new_disk() -> Vec<u8> {
    use chrono::{Datelike, Timelike};
    let mut d = blank(16384, "Data");
    let t = chrono::Local::now();
    d[0x1a..0x1f].copy_from_slice(&[(t.year() - 1900) as u8, t.month() as u8, t.day() as u8, t.hour() as u8, t.minute() as u8]);
    d
}

/// An empty disk of `total` sectors, as OS-9's format makes it.
pub fn blank(total: usize, name: &str) -> Vec<u8> {
    let map = total.div_ceil(8);
    let root = 1 + map.div_ceil(LSN);
    let mut d = vec![0; total * LSN];
    d[..3].copy_from_slice(&(total as u32).to_be_bytes()[1..]);
    d[4..6].copy_from_slice(&(map as u16).to_be_bytes());
    d[7] = 1;
    (d[3], d[0x10], d[0x12]) = (18, 3, 18); // as of a floppy disk
    d[8..11].copy_from_slice(&(root as u32).to_be_bytes()[1..]);
    d[0x0d] = 0xff;
    d[0x0e..0x10].copy_from_slice(&(std::process::id() as u16 ^ total as u16).to_be_bytes());
    d[0x1f..0x1f + name.len()].copy_from_slice(name.as_bytes());
    d[0x1e + name.len()] |= 0x80;
    for s in (0..root + 2).chain(total..map * 8) {
        d[LSN + s / 8] |= 0x80 >> (s % 8);
    }
    let (f, e) = (root * LSN, (root + 1) * LSN);
    d[f] = DIR_ATTR;
    d[f + 8] = 1;
    d[f + 12] = 2 * ENTRY as u8;
    d[f + 18] = root as u8 + 1;
    d[f + 20] = 1;
    d[e..e + ENTRY].copy_from_slice(&entry("..", root as u32));
    d[e + ENTRY..e + 2 * ENTRY].copy_from_slice(&entry(".", root as u32));
    d
}
