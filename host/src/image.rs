//! The disk image: sectors of 512 bytes, laid out as on the SD card. A bare
//! OS-9 disk (.dsk, 256-byte sectors) is served as the card with it would be.
//! A second disk, a file of its own, appears where the system looks for it:
//! NitrOS-9's /d1, or FUZIX's hda2.
use crate::rbf::{find_disk, is_fuzix_disk, Layout, CARD_START, LSN};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};

pub const SECTOR: usize = 512;
/// Card sector of NitrOS-9's /d1 (Multicomp09's descriptor), and the most
/// sectors it can have: FUZIX's boot sector is next.
const D1_START: u32 = 0x29000;
const D1_MOST: u32 = 0x7000;
/// Card sector of hda2 (FUZIX's boot sector says so), and its size.
const HDA2_START: u32 = 0x41000;
const HDA2_SIZE: u32 = 65535;

/// A file, or a part of it, as sectors `start..start + size` of the card.
struct Disk {
    file: File,
    keep: bool,
    /// Where in the file.
    at: u64,
    start: u32,
    size: u32,
    /// 256-byte sectors, which the card has twice in each of its own.
    bare: bool,
}

impl Disk {
    /// The place in the file, and the bytes there.
    fn find(&self, lba: u32) -> Option<(u64, usize)> {
        let n = lba.checked_sub(self.start).filter(|n| *n < self.size)?;
        let len = if self.bare { LSN } else { SECTOR };
        Some((self.at + u64::from(n) * len as u64, len))
    }
}

pub struct Image {
    /// The second disk, if any, comes first: it covers the other.
    disks: Vec<Disk>,
    /// Sectors written while the changes are not kept, and those written
    /// outside a bare disk.
    changed: HashMap<u32, Vec<u8>>,
    pub reads: u64,
    pub writes: u64,
}

fn open(path: &str, keep: bool) -> io::Result<File> {
    OpenOptions::new().read(true).write(keep).open(path)
}

impl Image {
    pub fn open(path: &str, keep: bool) -> io::Result<Image> {
        let mut file = open(path, keep)?;
        let disk = match find_disk(&mut file)? {
            Some((Layout::Flat, n)) => Disk { file, keep, at: 0, start: CARD_START, size: n as u32, bare: true },
            _ => Disk { file, keep, at: 0, start: 0, size: u32::MAX, bare: false },
        };
        Ok(Image { disks: vec![disk], changed: HashMap::new(), reads: 0, writes: 0 })
    }

    /// Add the second disk, for the system the first one boots.
    pub fn add_second(&mut self, path: &str, keep: bool, fuzix: bool) -> io::Result<()> {
        let bad = |s: &str| Err(io::Error::new(io::ErrorKind::InvalidData, s));
        let mut file = open(path, keep)?;
        let disk = if fuzix {
            if !is_fuzix_disk(&mut file)? {
                return bad("not a disk for FUZIX");
            }
            Disk { file, keep, at: 0, start: HDA2_START, size: HDA2_SIZE, bare: false }
        } else {
            let Some((layout, n)) = find_disk(&mut file)? else { return bad("not a NitrOS-9 disk") };
            if n > D1_MOST as usize {
                return bad("too large for a second disk (7 MB at most)");
            }
            let bare = layout == Layout::Flat;
            let at = if bare { 0 } else { u64::from(CARD_START) * SECTOR as u64 };
            Disk { file, keep, at, start: D1_START, size: n as u32, bare }
        };
        self.disks.insert(0, disk);
        Ok(())
    }

    fn find(&mut self, lba: u32) -> Option<(&mut Disk, u64, usize)> {
        self.disks.iter_mut().find_map(|d| d.find(lba).map(|(at, len)| (d, at, len)))
    }

    /// Past the end of the file a sector is zeros.
    pub fn read(&mut self, lba: u32) -> io::Result<Vec<u8>> {
        self.reads += 1;
        if let Some(s) = self.changed.get(&lba) {
            return Ok(s.clone());
        }
        let Some((d, at, len)) = self.find(lba) else { return Ok(vec![0; SECTOR]) };
        d.file.seek(SeekFrom::Start(at))?;
        let mut s = Vec::with_capacity(SECTOR);
        (&d.file).take(len as u64).read_to_end(&mut s)?;
        s.resize(len, 0);
        if len == LSN {
            s.extend_from_within(..);
        }
        Ok(s)
    }

    pub fn write(&mut self, lba: u32, data: &[u8]) -> io::Result<()> {
        self.writes += 1;
        match self.find(lba) {
            Some((d, at, len)) if d.keep => {
                d.file.seek(SeekFrom::Start(at))?;
                d.file.write_all(&data[..len])
            }
            _ => {
                self.changed.insert(lba, data.to_vec());
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_disk_is_served_as_a_card() {
        let p = std::env::temp_dir().join(format!("tn20k-image-{}", std::process::id()));
        let mut d: Vec<u8> = (0..8 * LSN).map(|i| (i / LSN) as u8).collect();
        d[..11].copy_from_slice(&[0, 0, 8, 0, 0, 1, 0, 1, 0, 0, 2]);
        std::fs::write(&p, &d).unwrap();
        let path = p.to_str().unwrap();
        for keep in [false, true] {
            let mut i = Image::open(path, keep).unwrap();
            assert_eq!(i.read(CARD_START + 5).unwrap(), [5; SECTOR]);
            assert_eq!(i.read(CARD_START + 8).unwrap(), [0; SECTOR]);
            assert_eq!(i.read(5).unwrap(), [0; SECTOR]);
            i.write(CARD_START + 6, &[9; SECTOR]).unwrap();
            i.write(CARD_START + 8, &[9; SECTOR]).unwrap();
            assert_eq!(i.read(CARD_START + 6).unwrap(), [9; SECTOR]);
            if keep {
                d[6 * LSN..7 * LSN].fill(9);
            }
            assert!(std::fs::read(&p).unwrap() == d);
        }
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn the_second_disk_is_where_its_system_looks() {
        let p = |n: &str| std::env::temp_dir().join(format!("tn20k-{n}-{}", std::process::id()));
        let (one, two, card, fz) = (p("one"), p("two"), p("card"), p("fz"));
        let s = |p: &std::path::PathBuf| p.to_str().unwrap().to_string();
        std::fs::write(&one, crate::rbf::blank(2880, "ONE")).unwrap();
        let mut d = crate::rbf::blank(4096, "TWO");
        std::fs::write(&two, &d).unwrap();
        let mut c = vec![0; CARD_START as usize * SECTOR];
        c.extend(d.chunks(LSN).flat_map(|s| [s, s].concat()));
        std::fs::write(&card, &c).unwrap();
        let mut f = vec![7; 4 * SECTOR];
        f[SECTOR..SECTOR + 2].copy_from_slice(&[0x31, 0xc6]);
        std::fs::write(&fz, &f).unwrap();

        for file in [&two, &card] {
            let mut i = Image::open(&s(&one), false).unwrap();
            i.add_second(&s(file), true, false).unwrap();
            assert_eq!(i.read(D1_START).unwrap(), [&d[..LSN], &d[..LSN]].concat());
            assert_eq!(&i.read(CARD_START).unwrap()[0x1f..0x22], b"ON\xc5");
            i.write(D1_START + 9, &[5; SECTOR]).unwrap();
            i.write(CARD_START + 9, &[6; SECTOR]).unwrap();
            assert_eq!((i.read(D1_START + 9).unwrap()[0], i.read(CARD_START + 9).unwrap()[0]), (5, 6));
        }
        d[9 * LSN..10 * LSN].fill(5);
        c[(CARD_START as usize + 9) * SECTOR..][..SECTOR].fill(5);
        assert!(std::fs::read(&two).unwrap() == d && std::fs::read(&card).unwrap() == c);
        assert!(std::fs::read(&one).unwrap() == crate::rbf::blank(2880, "ONE"));

        let mut i = Image::open(&s(&fz), false).unwrap();
        assert!(i.add_second(&s(&two), false, true).is_err());
        assert!(i.add_second(&s(&fz), false, false).is_err());
        i.add_second(&s(&fz), false, true).unwrap();
        assert_eq!(i.read(HDA2_START).unwrap(), [7; SECTOR]);
        assert_eq!(i.read(HDA2_START + 9).unwrap(), [0; SECTOR]);
        [one, two, card, fz].iter().for_each(|f| std::fs::remove_file(f).unwrap());
    }
}
