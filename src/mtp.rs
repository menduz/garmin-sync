//! A device in MTP mode, through libmtp: one request for the list of each
//! folder (the name, the size and the time of each file), and a download
//! for each file that is new or changed. Nothing is written to the device.
//!
//! A mount with jmtpfs was the first version: its `stat` of a file asks the
//! device for the metadata of that one file (cached 5 s), so a list of 500
//! files was 500 requests at each connection.

use std::path::Path;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use libmtp_rs::device::raw::detect_raw_devices;
use libmtp_rs::device::MtpDevice;
use libmtp_rs::object::filetypes::Filetype;
use libmtp_rs::object::AsObjectId;
use libmtp_rs::storage::{Parent, Storage};
use libmtp_rs::util::CallbackReturn;

use crate::mirror::{excluded, Entry, Progress, Source};
use crate::Result;

/// The watch answers MTP some seconds after the connection.
const ATTEMPTS: u32 = 6;
const PAUSE: Duration = Duration::from_secs(2);

pub struct MtpSource {
    device: MtpDevice,
    /// The storage with the directory GARMIN at its root, else the first.
    storage: u32,
}

impl MtpSource {
    /// Opens the device `busnum,devnum` (the numbers of USB).
    pub fn open(busnum: u32, devnum: u32) -> Result<MtpSource> {
        let mut last = String::new();
        for attempt in 1..=ATTEMPTS {
            match detect_raw_devices() {
                Ok(devices) => {
                    let found = devices.iter().find(|device| {
                        device.bus_number() == busnum && u32::from(device.dev_number()) == devnum
                    });
                    match found {
                        Some(raw) => match raw.open_uncached() {
                            Some(device) => return MtpSource::new(device),
                            None => last = "libmtp could not open the device".to_string(),
                        },
                        None => {
                            last = format!(
                                "libmtp sees {} MTP devices, not the device {busnum},{devnum}",
                                devices.len()
                            )
                        }
                    }
                }
                Err(error) => last = error.to_string(),
            }
            if attempt < ATTEMPTS {
                thread::sleep(PAUSE);
            }
        }
        Err(format!("MTP: {last}").into())
    }

    fn new(device: MtpDevice) -> Result<MtpSource> {
        let model = device
            .model_name()
            .unwrap_or_else(|_| "a device".to_string());
        let storage = {
            let pool = device.storage_pool();
            let mut first = None;
            let mut with_garmin = None;
            for (id, storage) in pool.iter() {
                first.get_or_insert(id);
                let has_garmin = storage.files_and_folders(Parent::Root).iter().any(|file| {
                    matches!(file.ftype(), Filetype::Folder)
                        && file.name().eq_ignore_ascii_case("GARMIN")
                });
                if has_garmin {
                    with_garmin = Some((id, storage.description().unwrap_or("").to_string()));
                    break;
                }
            }
            match with_garmin {
                Some((id, description)) => {
                    log!("{model} on MTP: the storage {description:?} has GARMIN");
                    id
                }
                None => {
                    log!("{model} on MTP: no storage has GARMIN, the first storage is copied");
                    first.ok_or("MTP: the device has no storage")?
                }
            }
        };
        Ok(MtpSource { device, storage })
    }
}

impl Source for MtpSource {
    fn list(&mut self, progress: &mut dyn Progress) -> Result<Vec<Entry>> {
        let pool = self.device.storage_pool();
        let storage = pool
            .by_id(self.storage)
            .ok_or("MTP: the storage went away")?;
        let mut out = Vec::new();
        walk(storage, Parent::Root, Path::new(""), &mut out, progress);
        out.sort_by(|a, b| a.rel.cmp(&b.rel));
        Ok(out)
    }

    fn fetch(&mut self, entry: &Entry, to: &Path) -> Result<()> {
        let pool = self.device.storage_pool();
        let storage = pool
            .by_id(self.storage)
            .ok_or("MTP: the storage went away")?;
        storage
            .get_file_to_path_with_callback(entry.id, to, |_, _| CallbackReturn::Continue)
            .map_err(|e| format!("MTP: download of {}: {e}", entry.rel.display()))?;
        Ok(())
    }
}

/// The files below `parent`: one request for each folder.
fn walk(
    storage: &Storage,
    parent: Parent,
    rel: &Path,
    out: &mut Vec<Entry>,
    progress: &mut dyn Progress,
) {
    for file in storage.files_and_folders(parent) {
        let name = file.name();
        if excluded(name) {
            continue;
        }
        let rel = rel.join(name);
        if matches!(file.ftype(), Filetype::Folder) {
            walk(storage, Parent::Folder(file.as_id()), &rel, out, progress);
        } else {
            out.push(Entry {
                rel,
                size: file.size(),
                mtime: time(file.modification_date().timestamp()),
                id: file.as_id(),
            });
            if out.len().is_multiple_of(50) {
                progress.listed(out.len());
            }
        }
    }
}

/// A time of the device: 0 when the device gives none.
fn time(unix: i64) -> SystemTime {
    match u64::try_from(unix) {
        Ok(seconds) => UNIX_EPOCH + Duration::from_secs(seconds),
        Err(_) => UNIX_EPOCH,
    }
}
