//! Installing the other system from its package, switching between the
//! systems on the phone, and taking the other system away again.

use crate::package::DIRECT_SIZE;
use crate::state::{State, Store};
use crate::{Held, Named, Other, Overview};
use anyhow::{ensure, Result};
use skyward_block::area::{Area, ExtentMap, HEADER};

#[cfg(any(target_os = "android", test))]
mod image;

/// Where the areas' files are, in the data partition.
pub const FOLDER: &str = "/data/skyward/systems";
/// The devices the store and a root are laid out as while they are written.
pub const STORE_DEVICE: &str = "skyward-store";
pub const ROOT_DEVICE: &str = "skyward-root";
/// The gigabyte the pages count sizes in.
const GB: u64 = 1_000_000_000;
/// The sizes a root is offered in, in gigabytes, past what it least takes.
const OFFERED: [u64; 6] = [8, 16, 32, 64, 128, 256];

/// The FIEMAP record for UniXNU. Reject any filesystem rounding that
/// would expose bytes outside the fixed volume.
pub fn direct_extents(root: &Area) -> Result<ExtentMap<'_>> {
    ensure!(root.partition == "userdata", "the direct-boot area must be in userdata");
    ensure!(root.size == HEADER + DIRECT_SIZE, "the direct-boot area must hold exactly {DIRECT_SIZE} bytes after the header");
    root.export_extents()
}

/// How far an install has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Setting room aside in the data partition: the bytes so far, of all.
    Allocating { done: u64, total: u64 },
    /// Writing the root image, then reading it back.
    Writing { done: u64, total: u64 },
    /// Putting the boot set in the store.
    Finishing,
}

/// The room the data partition has for a system's root, of `free` bytes
/// free: less the store where none is made yet, and less a super's worth,
/// which the installed system's updates keep for themselves, as Android
/// keeps it from its dynamic systems.
pub fn room(free: u64, store: u64, super_size: u64) -> u64 {
    free.saturating_sub(store).saturating_sub(super_size).saturating_sub(HEADER)
}

/// The sizes offered for a root that takes at least `least` bytes, with
/// `room` bytes to spare: what it least takes in whole gigabytes, and the
/// usual sizes past that, as far as there is room. Keep the fixed 50 GiB
/// volume exact even though the other choices count decimal GB.
pub fn sizes(least: u64, room: u64) -> Vec<u64> {
    if least == DIRECT_SIZE {
        return (least <= room).then_some(least).into_iter().collect();
    }
    let first = least.div_ceil(GB).max(1);
    std::iter::once(first).chain(OFFERED.into_iter().filter(|&s| s > first)).filter_map(|s| s.checked_mul(GB)).filter(|&s| s <= room).collect()
}

/// What the pages show of the systems, from the state and the installed
/// system's name; `changed` says whether its vendor_boot or dtbo differ
/// from when the other system was installed, and `held` what the boot
/// partitions hold.
pub fn overview(state: &State, installed: Named, changed: bool, held: Held) -> Overview {
    Overview {
        installed,
        other: state.system.as_ref().map(|s| Other { id: s.id.clone(), name: s.name.clone(), version: s.version.clone(), size: s.root.size - HEADER }),
        other_starts: state.occupied.is_some(),
        changed,
        held,
    }
}

impl Store {
    /// A store's bytes for the phone's partitions, where the store is not
    /// made yet; none where it is.
    pub fn needed(state: &State, boot: u64, init_boot: u64) -> u64 {
        match state.store {
            Some(_) => 0,
            None => Store::size_for(boot, init_boot),
        }
    }
}

#[cfg(target_os = "android")]
pub use sys::*;

#[cfg(target_os = "android")]
mod sys {
    use super::*;
    use super::image::Partitions;
    use crate::package::Contents;
    use crate::state::{System, Who, PATH};
    use crate::store;
    use crate::switch::{self, Places};
    use anyhow::Context;
    use skyward_block::{area, dm, BY_NAME};
    use skyward_vab::Slot;
    use std::fs;
    use std::io::{Read, Seek};
    use std::path::{Path, PathBuf};
    use zip::ZipArchive;

    fn by_name() -> &'static Path {
        Path::new(BY_NAME)
    }

    /// Where the data partition is mounted.
    const DATA: &str = "/data";

    fn data() -> &'static Path {
        Path::new(DATA)
    }

    /// The bytes free in the data partition's filesystem.
    pub fn free() -> Result<u64> {
        Ok(skyward_block::mount::space(data()).context("look at the room in the data partition")?.available)
    }

    /// The room for a root, in the data partition as it is now.
    pub fn room_now(slot: Slot) -> Result<u64> {
        let partitions = Partitions::probe(by_name(), slot, |p| skyward_block::size_bytes(p))?;
        available(&state()?, &partitions)
    }

    fn available(state: &State, partitions: &Partitions) -> Result<u64> {
        let needed = Store::needed(state, partitions.boot, partitions.init_boot);
        Ok(room(free()?, needed, skyward_block::size_bytes(by_name().join("super"))?))
    }

    /// Lay the store out as a device, once it is found where it was, run
    /// `work` on it, and take the device away again.
    fn with_store<T>(state: &State, work: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
        let store = state.store.as_ref().context("no store holds the boot sets")?;
        store.area.check_header()?;
        if dm::status(STORE_DEVICE)?.is_some() {
            dm::remove(STORE_DEVICE)?;
        }
        let node = store.area.map(STORE_DEVICE)?;
        let done = work(&node);
        let gone = dm::remove(STORE_DEVICE);
        let done = done?;
        gone?;
        Ok(done)
    }

    const METADATA: &str = "/metadata";

    /// Mount /metadata, where the state is kept, read-only where it is not
    /// mounted yet, as the recovery keeps it.
    pub fn metadata() -> Result<()> {
        let at = Path::new(METADATA);
        if !skyward_block::mount::is_mount_point(at)? {
            skyward_block::mount::mount_ro(&by_name().join("metadata"), at)?;
        }
        Ok(())
    }

    /// Run `work` with /metadata writable, and leave it read-only after.
    fn writable<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
        metadata()?;
        let at = Path::new(METADATA);
        skyward_block::mount::remount_writable(at, true)?;
        let done = work();
        let back = skyward_block::mount::remount_writable(at, false);
        let done = done?;
        back?;
        Ok(done)
    }

    /// The state as kept now.
    pub fn state() -> Result<State> {
        metadata()?;
        State::load(Path::new(PATH))
    }

    /// The program the other system starts with: this recovery's own.
    fn program() -> PathBuf {
        Path::new("/").join(skyward_config::ramdisk::SYSTEM_INIT)
    }

    /// Have the bootloader start `to`, writing its boot set into the boot
    /// partitions; see [`switch::switch`]. Switching to the other system
    /// waits for any update to be merged, and first checks that the other
    /// system's root is still where it was put.
    pub fn switch_to(next: Slot, to: Who) -> Result<()> {
        let state = state()?;
        if to == Who::Other {
            let update = skyward_vab::snapshot_state()?;
            ensure!(update == skyward_vab::SnapshotState::None, "an update is in flight ({update:?}), and the installed system has to start once more to merge it");
            state.system.as_ref().context("no other system is installed")?.root.check_header()?;
        }
        let (path, program) = (Path::new(PATH), program());
        writable(|| with_store(&state, |device| switch::switch(&Places { state: path, by_name: by_name(), store: device, program: &program }, next, to)))
    }

    /// Finish a switch cut off before, where one was; says whether there
    /// was one.
    pub fn resume() -> Result<bool> {
        let state = state()?;
        if state.switching.is_none() {
            return Ok(false);
        }
        let (path, program) = (Path::new(PATH), program());
        writable(|| with_store(&state, |device| switch::resume(&Places { state: path, by_name: by_name(), store: device, program: &program })))
    }

    /// What the boot partitions hold, set against the state as kept now;
    /// `starts` is the slot the bootloader starts.
    pub fn held(state: &State, starts: Slot) -> Result<Held> {
        switch::held(state, by_name(), starts)
    }

    /// Put the installed system's boot set back where the other system's
    /// is, as everything that writes or erases the installed system first
    /// does; says whether it had to. Where something else was written into
    /// those partitions since, nobody asked for it to be written over, and
    /// nothing is: the one who switches to the installed system on the
    /// systems page, told of it there, asks for that.
    pub fn ensure_installed() -> Result<bool> {
        resume()?;
        let state = state()?;
        let Some(slot) = state.occupied.as_deref().map(|s| Slot::from_suffix(s).with_context(|| format!("the other system is in slot {s:?}"))).transpose()? else {
            return Ok(false);
        };
        ensure!(
            held(&state, slot)? != Held::Rewritten,
            "the boot partitions of slot {} no longer hold the second system's boot set as Skyward wrote it, and the main system's is not written over what is there unasked: switch to the main system in Dual boot first",
            slot.suffix()
        );
        switch_to(slot, Who::Installed)?;
        Ok(true)
    }

    /// Whether the installed system's vendor_boot or dtbo in `slot` differ
    /// from when the other system was installed.
    pub fn changed(state: &State, slot: Slot) -> Result<bool> {
        let Some(system) = &state.system else { return Ok(false) };
        let sum = |name| image::sum_of(&store::partition(by_name(), name, slot), system.direct_boot());
        Ok(sum("vendor_boot")? != system.vendor_boot || sum("dtbo")? != system.dtbo)
    }

    /// Install the system in the package `zip`, whose contents are
    /// `contents`, with a root of `size` bytes: its root written into a
    /// new area of the data partition, which has to be open, and its boot
    /// set, with `program` to start it, put in the store, made where there
    /// is none yet. `slot` is the slot the phone runs from, whose
    /// init_boot image, where present, lends Linux its header.
    pub fn install<R: Read + Seek>(zip: &mut ZipArchive<R>, contents: &Contents, size: u64, program: &[u8], slot: Slot, progress: &mut dyn FnMut(Step)) -> Result<()> {
        writable(|| install_now(zip, contents, size, program, slot, progress))
    }

    fn install_now<R: Read + Seek>(zip: &mut ZipArchive<R>, contents: &Contents, size: u64, program: &[u8], slot: Slot, progress: &mut dyn FnMut(Step)) -> Result<()> {
        let path = Path::new(PATH);
        let mut state = State::load(path)?;
        ensure!(state.switching.is_none(), "a switch begun before is not done yet");
        ensure!(state.system.is_none(), "another system is installed already");
        let partitions = Partitions::probe(by_name(), slot, |p| skyward_block::size_bytes(p))?;
        partitions.check_install(contents, size, state.store.as_ref())?;
        let room = available(&state, &partitions)?;
        ensure!(size <= room, "the data partition has room for {room} bytes, less than {size}");
        let folder = Path::new(FOLDER);
        fs::create_dir_all(folder).with_context(|| format!("make {}", folder.display()))?;
        if state.store.is_none() {
            let (boot, init_boot) = (partitions.boot, partitions.init_boot);
            let area = area::create(&folder.join("store"), Store::size_for(boot, init_boot), &mut |done, total| progress(Step::Allocating { done, total }))?;
            state.store = Some(Store { area, boot, init_boot });
            state.save(path)?;
        }
        let file = folder.join(format!("{}.img", contents.manifest.id));
        let root = area::create(&file, size + HEADER, &mut |done, total| progress(Step::Allocating { done, total }))?;
        let made = (|| -> Result<System> {
            if contents.manifest.direct_boot() {
                direct_extents(&root)?;
                root.verify()?;
            }
            write_root(zip, &root, contents.root, progress)?;
            progress(Step::Finishing);
            with_store(&state, |device| {
                let store = state.store.as_ref().expect("made above");
                partitions.put(zip, contents, &root, program, store, device)
            })
        })();
        match made {
            Ok(system) => {
                state.system = Some(system);
                state.save(path)
            }
            Err(e) => match root.remove() {
                Ok(()) => Err(e),
                Err(r) => Err(e.context(format!("taking the root away afterwards failed too: {r:#}"))),
            },
        }
    }

    /// Write the root image from the package into the root area, after its
    /// header, then read it back.
    fn write_root<R: Read + Seek>(zip: &mut ZipArchive<R>, root: &Area, len: u64, progress: &mut dyn FnMut(Step)) -> Result<()> {
        ensure!(len <= root.size - HEADER, "the root image takes {len} bytes, more than its area's {}", root.size - HEADER);
        if dm::status(ROOT_DEVICE)?.is_some() {
            dm::remove(ROOT_DEVICE)?;
        }
        let device = skyward_block::devnum(by_name().join(&root.partition))?;
        let targets = root.targets(HEADER, root.size - HEADER, device)?;
        match dm::create(ROOT_DEVICE, &targets, false) {
            Ok(node) => {
                let written = image::write_root(zip, &node, len, progress);
                let gone = dm::remove(ROOT_DEVICE);
                written?;
                gone
            }
            Err(_) => {
                let dev = root.open_partition(true)?;
                image::write_root_direct(zip, root, &dev, len, progress)
            }
        }
    }

    /// Take the other system away: its boot set out of the partitions
    /// where it is there, its root and the store out of the data partition,
    /// which has to be open, and the state with them.
    pub fn remove() -> Result<()> {
        ensure!(skyward_block::mount::is_mount_point(data())?, "the data partition is not open");
        ensure_installed()?;
        writable(|| {
            let path = Path::new(PATH);
            let mut state = State::load(path)?;
            if let Some(system) = &state.system {
                system.root.remove()?;
                state.system = None;
                state.save(path)?;
            }
            if let Some(store) = &state.store {
                store.area.remove()?;
                state = State::default();
                state.save(path)?;
            }
            let folder = PathBuf::from(FOLDER);
            if folder.exists() && fs::read_dir(&folder)?.next().is_none() {
                fs::remove_dir(&folder).with_context(|| format!("delete {}", folder.display()))?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod direct_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_room_for_a_root_keeps_a_supers_worth_for_updates() {
        assert_eq!(room(59 * GB, 600 << 20, 9 * GB), 59 * GB - (600 << 20) - 9 * GB - HEADER);
        assert_eq!(room(GB, 0, 9 * GB), 0, "none to spare");
    }

    #[test]
    fn the_sizes_offered_start_at_what_the_root_takes_and_stay_within_room() {
        assert_eq!(sizes(3 << 30, 50 * GB), [4 * GB, 8 * GB, 16 * GB, 32 * GB], "3 GiB is past 3 GB");
        assert_eq!(sizes(100 << 20, 9 * GB), [GB, 8 * GB]);
        assert_eq!(sizes(20 * GB, 300 * GB), [20 * GB, 32 * GB, 64 * GB, 128 * GB, 256 * GB]);
        assert!(sizes(20 * GB, 10 * GB).is_empty(), "no room for it at all");
    }

    #[test]
    fn fifty_gb_and_the_fixed_fifty_gib_fit_exactly_or_not_at_all() {
        let store = Store::needed(&State::default(), 64 << 20, 0);
        assert_eq!(store, HEADER + 3 * (64 << 20));
        let free = store + 9 * GB + HEADER + DIRECT_SIZE;
        assert_eq!(room(free, store, 9 * GB), 42_949_672_960);
        for size in [40 * GB, DIRECT_SIZE] {
            assert!(sizes(size, size - 1).is_empty());
            assert_eq!(sizes(size, size), [size]);
        }
        assert_eq!(sizes(DIRECT_SIZE, 300 * GB), [DIRECT_SIZE]);
        assert!(sizes(DIRECT_SIZE, room(free - 1, store, 9 * GB)).is_empty());
        assert!(sizes(u64::MAX, u64::MAX).is_empty());
    }
}
