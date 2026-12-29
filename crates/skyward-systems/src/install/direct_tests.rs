use super::image::{self, Partitions};
use super::*;
use crate::package::tests::{zip, MANIFEST_TEXT, RAW_TEXT};
use crate::package::{self, BOOT, MANIFEST, ROOT};
use crate::state::tests::area;
use crate::state::{Switching, Who};
use crate::switch::{held, resume, switch, Places};
use skyward_vab::Slot;
use std::fs;
use std::io::Cursor;
use std::path::Path;
use zip::ZipArchive;

const BOOT_BYTES: usize = 8192;

fn probe(dir: &Path) -> Result<Partitions<'_>> {
    Partitions::probe(dir, Slot::A, |path| Ok(fs::metadata(path)?.len()))
}

fn archive(manifest: &[u8]) -> ZipArchive<Cursor<Vec<u8>>> {
    let bytes = zip(&[(MANIFEST, manifest), (BOOT, &[0x5a; 5000]), (ROOT, b"volume")]);
    ZipArchive::new(Cursor::new(bytes)).unwrap()
}

fn other_boot() -> Vec<u8> {
    [vec![0x5a; 5000], vec![0; BOOT_BYTES - 5000]].concat()
}

/// The host supplies plain files in place of the mapped devices. Only
/// the FIEMAP metadata needs to describe all 50 GiB.
fn installed(work: impl FnOnce(&Places)) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let places = Places { state: &path.join("systems.toml"), by_name: path, store: &path.join("store"), program: &path.join("missing-system-init") };
    fs::write(path.join("boot_a"), [0xa1; BOOT_BYTES]).unwrap();
    let parts = probe(path).unwrap();
    assert_eq!((parts.boot, parts.init_boot), (8192, 0));
    let mut zip = archive(RAW_TEXT);
    let contents = package::read(&mut zip).unwrap();
    parts.check_install(&contents, DIRECT_SIZE, None).unwrap();
    let store = Store { area: area("store", Store::size_for(parts.boot, parts.init_boot)), boot: parts.boot, init_boot: parts.init_boot };
    let mut bytes = store.area.header().unwrap();
    bytes.resize(store.area.size as usize, 0);
    fs::write(places.store, &bytes).unwrap();

    let mut root = area("/data/skyward/systems/unixnu.img", DIRECT_SIZE + HEADER);
    root.extents = vec![(8 << 20, HEADER), (32 << 20, DIRECT_SIZE)];
    let map = direct_extents(&root).unwrap();
    let record = toml::to_string(&map).unwrap();
    assert_eq!(record, toml::to_string(&root.export_extents().unwrap()).unwrap());
    assert!(!record.contains("/data/"));
    let node = path.join("mapped-root");
    fs::write(&node, []).unwrap();
    image::write_root(&mut zip, &node, contents.root, &mut |_| {}).unwrap();
    assert_eq!(fs::read(node).unwrap(), b"volume");
    let system = parts.put(&mut zip, &contents, &root, &[], &store, places.store).unwrap();
    assert!(system.direct_boot());
    assert_eq!((system.set.entry, system.set.init_boot.as_str(), system.own_ramdisk), (2, "", None));
    assert!(system.vendor_boot.is_empty() && system.dtbo.is_empty());
    let offset = HEADER as usize + 2 * BOOT_BYTES;
    bytes[offset..].copy_from_slice(&other_boot());
    assert_eq!(fs::read(places.store).unwrap(), bytes, "only entry 2 was written");
    assert_eq!(fs::read(path.join("boot_a")).unwrap(), [0xa1; BOOT_BYTES]);
    State { store: Some(store), system: Some(system), ..State::default() }.save(places.state).unwrap();
    work(&places);
    for absent in ["init_boot_a", "boot_b", "init_boot_b", "missing-system-init"] {
        assert!(!path.join(absent).exists());
    }
}

#[test]
fn direct_boot_round_trips_and_alternates_the_two_primary_saves() {
    installed(|p| {
        let boot = p.by_name.join("boot_a");
        let load = || State::load(p.state).unwrap();
        assert!(switch(p, Slot::B, Who::Other).is_err());
        assert!(load().switching.is_none());
        for (entry, stock) in [(0, 0xa1), (1, 0xa3)] {
            fs::write(&boot, [stock; BOOT_BYTES]).unwrap();
            switch(p, Slot::A, Who::Other).unwrap();
            assert_eq!(fs::read(&boot).unwrap(), other_boot());
            let s = load();
            assert_eq!(s.occupied.as_deref(), Some("_a"));
            let saved = s.saved.unwrap();
            assert_eq!((saved.entry, saved.init_boot.as_str()), (entry, ""));
            assert!(s.written.unwrap().init_boot.is_empty());
            assert_eq!(held(&load(), p.by_name, Slot::A).unwrap(), Held::Recorded);
            fs::write(&boot, [0xf1; BOOT_BYTES]).unwrap();
            assert_eq!(held(&load(), p.by_name, Slot::A).unwrap(), Held::Rewritten);
            fs::write(&boot, other_boot()).unwrap();
            switch(p, Slot::B, Who::Installed).unwrap();
            assert_eq!(fs::read(&boot).unwrap(), [stock; BOOT_BYTES]);
            assert_eq!((load().occupied, load().switching, load().written), (None, None, None));
        }
        let bytes = fs::read(p.store).unwrap();
        let entries = &bytes[HEADER as usize..];
        assert_eq!(&entries[..BOOT_BYTES], &[0xa1; BOOT_BYTES]);
        assert_eq!(&entries[BOOT_BYTES..2 * BOOT_BYTES], &[0xa3; BOOT_BYTES]);
        assert_eq!(&entries[2 * BOOT_BYTES..], other_boot());
    });
}

#[test]
fn direct_resume_saves_once_and_recovers_both_partial_writes() {
    installed(|p| {
        let boot = p.by_name.join("boot_a");
        let mut s = State::load(p.state).unwrap();
        s.switching = Some(Switching { to: Who::Other, slot: "_a".into(), saved: false });
        s.save(p.state).unwrap();
        assert!(resume(p).unwrap());
        assert_eq!(fs::read(&boot).unwrap(), other_boot());
        let mut occupied = State::load(p.state).unwrap();
        s.saved = occupied.saved.clone();
        s.switching.as_mut().unwrap().saved = true;
        s.save(p.state).unwrap();
        fs::write(&boot, [vec![0x5a; 4096], vec![0xa1; 4096]].concat()).unwrap();
        assert!(resume(p).unwrap());
        assert_eq!(fs::read(&boot).unwrap(), other_boot());
        assert_eq!(State::load(p.state).unwrap(), occupied, "the partial image never replaced the backup");
        occupied.switching = Some(Switching { to: Who::Installed, slot: "_a".into(), saved: false });
        occupied.save(p.state).unwrap();
        fs::write(&boot, [vec![0xa1; 4096], vec![0x5a; 4096]].concat()).unwrap();
        assert!(resume(p).unwrap());
        assert_eq!(fs::read(&boot).unwrap(), [0xa1; BOOT_BYTES]);
        assert!(!resume(p).unwrap());
    });
}

#[test]
fn an_invalid_direct_entry_cannot_begin_a_switch_or_overwrite_stock() {
    installed(|p| {
        let before = State::load(p.state).unwrap();
        let mut bytes = fs::read(p.store).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(p.store, &bytes).unwrap();
        assert!(switch(p, Slot::A, Who::Other).is_err());
        assert_eq!(State::load(p.state).unwrap(), before);
        assert_eq!(fs::read(p.store).unwrap(), bytes);
        assert_eq!(fs::read(p.by_name.join("boot_a")).unwrap(), [0xa1; BOOT_BYTES]);
    });
}

#[test]
fn a_missing_init_boot_never_enables_direct_boot_implicitly() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("boot_a"), [0xa1; BOOT_BYTES]).unwrap();
    let parts = probe(path).unwrap();
    let linux = package::read(&mut archive(MANIFEST_TEXT)).unwrap();
    let raw = package::read(&mut archive(RAW_TEXT)).unwrap();
    assert!(parts.check_install(&linux, DIRECT_SIZE, None).is_err());
    for size in [40 * GB, DIRECT_SIZE - 1, DIRECT_SIZE + 1] {
        assert!(parts.check_install(&raw, size, None).is_err());
    }
    let init = path.join("init_boot_a");
    std::os::unix::fs::symlink("missing", &init).unwrap();
    assert!(probe(path).is_err(), "a broken link must not look like a missing partition");
    fs::remove_file(&init).unwrap();
    fs::write(&init, [0xa2; 16384]).unwrap();
    let parts = probe(path).unwrap();
    assert!(parts.check_install(&raw, DIRECT_SIZE, None).is_err());
    parts.check_install(&linux, GB, None).unwrap();
}

#[test]
fn the_direct_export_is_limited_to_the_exact_userdata_volume() {
    let mut root = area("unixnu.img", HEADER + DIRECT_SIZE);
    assert_eq!(direct_extents(&root).unwrap().size, 42_949_677_056);
    assert_eq!(root.translate_logical_range(DIRECT_SIZE - 1, 1).unwrap(), [((1 << 20) + root.size - 1, 1)]);
    assert!(root.translate_logical_range(DIRECT_SIZE - 1, 2).is_err());
    assert!(direct_extents(&area("unixnu.img", root.size + HEADER)).is_err());
    assert!(direct_extents(&area("unixnu.img", root.size - HEADER)).is_err());
    root.partition = "boot_a".into();
    assert!(direct_extents(&root).is_err());
}
