//! The file system code against a model, with ToolShed's `os9 dcheck` as a
//! second opinion: OS9_TOOL=.../os9 RBF_IMAGES=a.img:b.dsk cargo test
use std::collections::BTreeMap;
use std::process::Command;
use tn20k::rbf::*;

const DATE: [u8; 5] = [126, 12, 24, 22, 0];

/// An empty disk on a card.
fn card(total: usize) -> Vec<u8> {
    let mut v = vec![0; CARD_START as usize * 512];
    blank(total, "TEST").chunks(LSN).for_each(|s| v.extend([s, s].concat()));
    v
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn all(v: &Volume, dir: u32, path: &str, out: &mut BTreeMap<String, Vec<u8>>) {
    for e in v.list(dir).unwrap() {
        let p = format!("{path}/{}", e.name);
        if e.is_dir() {
            all(v, e.fd, &p, out);
        } else {
            out.insert(p, v.read(e.fd).unwrap());
        }
    }
}

fn dcheck(path: &str) {
    let Ok(tool) = std::env::var("OS9_TOOL") else { return };
    let v = Volume::open(path).unwrap();
    let flat = format!("{path}.flat");
    let raw = std::fs::read(path).unwrap();
    let d: Vec<u8> = match v.layout {
        Layout::Flat => raw,
        Layout::Card => raw[CARD_START as usize * 512..]
            .chunks(512)
            .flat_map(|s| {
                assert_eq!(s[..LSN], s[LSN..], "the halves of a card sector differ");
                &s[..LSN]
            })
            .copied()
            .collect(),
    };
    std::fs::write(&flat, d).unwrap();
    let o = Command::new(tool).args(["dcheck", &flat]).output().unwrap();
    let t = String::from_utf8_lossy(&o.stdout).into_owned();
    let count = |s: &str| t.lines().find(|l| l.contains(s) && l.starts_with(|c: char| c.is_ascii_digit())).and_then(|l| l.split(' ').next()?.parse::<usize>().ok()).unwrap_or_else(|| panic!("{t}"));
    let boot = if v.bootable() { 18 } else { 0 }; // the boot track is no file
    assert!(t.contains("file structure is intact"), "{t}");
    assert_eq!((count("previously allocated"), count("in file structure but not"), count("in allocation map but not")), (0, 0, boot), "{t}");
}

/// Random changes; after each save the file is read again and compared.
fn exercise(path: &str, seed: u64) {
    let mut rng = Rng(seed);
    let mut v = Volume::open(path).unwrap();
    let mut model = BTreeMap::new();
    all(&v, v.root(), "", &mut model);
    let sub = v.make_dir(v.root(), "TESTDIR", DATE).unwrap();
    let mut full = 0;
    for step in 0..600 {
        let (dir, at) = if rng.below(3) == 0 { (v.root(), "") } else { (sub, "/TESTDIR") };
        let name = format!("t{}", rng.below(150));
        let key = format!("{at}/{name}");
        let n = [0, 1, 255, 256, 257, 700, 5000, 60000][rng.below(8)];
        let body: Vec<u8> = (0..n).map(|_| rng.below(256) as u8).collect();
        let free = v.free_sectors();
        let have = model.contains_key(&key);
        let r = match (have, rng.below(3)) {
            (true, 0) => v.delete(dir, &name).map(|()| drop(model.remove(&key))),
            (true, _) => v.replace(dir, &name.to_uppercase(), &body, DATE).map(|_| drop(model.insert(key, body))),
            (false, _) => v.add(dir, &name, &body, FILE_ATTR, DATE).map(|_| drop(model.insert(key, body))),
        };
        if let Err(e) = r {
            assert_eq!(e.kind(), std::io::ErrorKind::StorageFull, "{e}");
            assert_eq!(free, v.free_sectors(), "a failed change changed something");
            full += 1;
        }
        if step % 100 == 99 {
            v.save(path).unwrap();
            v = Volume::open(path).unwrap();
            let mut got = BTreeMap::new();
            all(&v, v.root(), "", &mut got);
            assert!(got == model, "step {step}");
            dcheck(path);
        }
    }
    assert!(full > 0, "the disk was never full");
    assert!(v.delete(v.root(), "TESTDIR").is_err(), "deleted a directory with files");
    for e in v.list(sub).unwrap() {
        v.delete(sub, &e.name).unwrap();
    }
    v.delete(v.root(), "testdir").unwrap();
    v.save(path).unwrap();
    dcheck(path);
}

fn temp(name: &str) -> String {
    std::env::temp_dir().join(format!("tn20k-{}-{name}", std::process::id())).to_str().unwrap().into()
}

fn on(name: &str, image: Vec<u8>, seed: u64) {
    let p = temp(name);
    std::fs::write(&p, image).unwrap();
    exercise(&p, seed);
    let _ = std::fs::remove_file(format!("{p}.flat"));
    std::fs::remove_file(p).unwrap();
}

#[test]
fn flat_disk() {
    (1..5).for_each(|s| on(&format!("flat{s}"), blank(2880, "TEST"), s));
}

#[test]
fn card_image() {
    on("card", card(2880), 9);
}

#[test]
fn real_images() {
    for (i, p) in std::env::var("RBF_IMAGES").unwrap_or_default().split(':').filter(|p| !p.is_empty()).enumerate() {
        let v = Volume::open(p).unwrap();
        assert!(v.bootable(), "{p}");
        println!("{p}: {} {:?} {} free", v.name(), v.layout, v.free_sectors());
        let mut v = v;
        assert!(v.delete(v.root(), "OS9Boot").is_err(), "deleted the boot file");
        on(&format!("real{i}"), std::fs::read(p).unwrap(), 20 + i as u64);
    }
}

#[test]
fn names_and_text() {
    assert_eq!(make_name("my file.b09"), "my_file.b09");
    assert_eq!(make_name(".x"), "x");
    assert!(valid_name(&make_name("マンデル.txt")));
    assert!(!valid_name("a/b") && !valid_name("") && !valid_name(&"a".repeat(29)));
    assert_eq!(to_os9_text(b"a\r\nb\nc\rd"), b"a\rb\rc\rd");
    assert!(!looks_like_text(&[0x87, 0xcd]));
}

#[test]
fn what_an_image_boots() {
    let p = std::env::temp_dir().join(format!("rbf-boot-{}", std::process::id()));
    let word = |d: &[u8]| {
        std::fs::write(&p, d).unwrap();
        let w = boot_word(p.to_str().unwrap()).unwrap();
        std::fs::remove_file(&p).unwrap();
        w
    };
    assert_eq!(word(&card(2880)), None);
    let mut d = vec![0; 0x31002 * 512];
    d[0x30000 * 512 + 510..][..2].copy_from_slice(&[0x55, 0xaa]);
    assert_eq!(word(&d), None, "no file system");
    d[0x31001 * 512..][..2].copy_from_slice(&[0x31, 0xc6]);
    assert_eq!(word(&d), Some("FUZIX"));
}
