//! The disk image: sectors of 512 bytes, laid out as on the SD card.
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};

pub const SECTOR: usize = 512;

pub struct Image {
    file: File,
    keep: bool,
    /// Sectors written while the changes are not kept.
    changed: HashMap<u32, Vec<u8>>,
    pub reads: u64,
    pub writes: u64,
}

impl Image {
    pub fn open(path: &str, keep: bool) -> io::Result<Image> {
        let file = OpenOptions::new().read(true).write(keep).open(path)?;
        Ok(Image { file, keep, changed: HashMap::new(), reads: 0, writes: 0 })
    }

    /// Past the end of the file a sector is zeros.
    pub fn read(&mut self, lba: u32) -> io::Result<Vec<u8>> {
        self.reads += 1;
        if let Some(s) = self.changed.get(&lba) {
            return Ok(s.clone());
        }
        self.file.seek(SeekFrom::Start(u64::from(lba) * SECTOR as u64))?;
        let mut s = Vec::with_capacity(SECTOR);
        (&self.file).take(SECTOR as u64).read_to_end(&mut s)?;
        s.resize(SECTOR, 0);
        Ok(s)
    }

    pub fn write(&mut self, lba: u32, data: &[u8]) -> io::Result<()> {
        self.writes += 1;
        if self.keep {
            self.file.seek(SeekFrom::Start(u64::from(lba) * SECTOR as u64))?;
            self.file.write_all(data)
        } else {
            self.changed.insert(lba, data.to_vec());
            Ok(())
        }
    }
}
