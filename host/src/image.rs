//! The disk image: sectors of 512 bytes, laid out as on the SD card. A bare
//! OS-9 disk (.dsk, 256-byte sectors) is served as the card with it would be.
use crate::rbf::{find_disk, Layout, CARD_START, LSN};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};

pub const SECTOR: usize = 512;

pub struct Image {
    file: File,
    keep: bool,
    /// Sectors of a bare disk.
    flat: Option<u32>,
    /// Sectors written while the changes are not kept.
    changed: HashMap<u32, Vec<u8>>,
    pub reads: u64,
    pub writes: u64,
}

impl Image {
    pub fn open(path: &str, keep: bool) -> io::Result<Image> {
        let mut file = OpenOptions::new().read(true).write(keep).open(path)?;
        let flat = match find_disk(&mut file)? {
            Some((Layout::Flat, n)) => Some(n as u32),
            _ => None,
        };
        Ok(Image { file, keep, flat, changed: HashMap::new(), reads: 0, writes: 0 })
    }

    /// Past the end of the file a sector is zeros.
    pub fn read(&mut self, lba: u32) -> io::Result<Vec<u8>> {
        self.reads += 1;
        if let Some(s) = self.changed.get(&lba) {
            return Ok(s.clone());
        }
        if let Some(total) = self.flat {
            let Some(n) = lba.checked_sub(CARD_START).filter(|n| *n < total) else { return Ok(vec![0; SECTOR]) };
            self.file.seek(SeekFrom::Start(u64::from(n) * LSN as u64))?;
            let mut s = vec![0; LSN];
            self.file.read_exact(&mut s)?;
            return Ok([&s[..], &s[..]].concat());
        }
        self.file.seek(SeekFrom::Start(u64::from(lba) * SECTOR as u64))?;
        let mut s = Vec::with_capacity(SECTOR);
        (&self.file).take(SECTOR as u64).read_to_end(&mut s)?;
        s.resize(SECTOR, 0);
        Ok(s)
    }

    pub fn write(&mut self, lba: u32, data: &[u8]) -> io::Result<()> {
        self.writes += 1;
        let bare = self.flat.map(|total| lba.checked_sub(CARD_START).filter(|n| *n < total));
        if let (true, Some(Some(n))) = (self.keep, bare) {
            self.file.seek(SeekFrom::Start(u64::from(n) * LSN as u64))?;
            self.file.write_all(&data[..LSN])
        } else if self.keep && bare.is_none() {
            self.file.seek(SeekFrom::Start(u64::from(lba) * SECTOR as u64))?;
            self.file.write_all(data)
        } else {
            self.changed.insert(lba, data.to_vec());
            Ok(())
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
}
