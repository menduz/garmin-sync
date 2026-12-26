//! garmin-sync: pulls the files of a Garmin watch on USB into a directory.
//!
//!     garmin-sync [DEST]
//!     garmin-sync --from DIR [DEST]
//!
//! DEST (default ~/Documents/garmin) is a mirror of the storage of the
//! watch: a file that is in DEST is not copied again, a file that the watch
//! changed is copied again, and a file that the watch deleted stays. Then the
//! files with the same content under two names become one file with two
//! names (hard links). Nothing is written to the watch. One notification
//! shows the progress, then the result.

/// A line in the log (stderr: the journal of the user service).
macro_rules! log {
    ($($arg:tt)*) => { eprintln!("garmin-sync: {}", format_args!($($arg)*)) };
}

mod dedup;
mod mirror;
mod mounts;
mod mtp;
mod notify;
mod sysfs;
#[cfg(test)]
mod testutil;
mod udisks;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mirror::{Outcome, Progress, Stats};
use notify::Notifier;
use sysfs::UsbDevice;

pub type Error = Box<dyn std::error::Error>;
pub type Result<T> = std::result::Result<T, Error>;

const USAGE: &str = "usage: garmin-sync [DEST]\n       garmin-sync --from DIR [DEST]";

struct Args {
    /// A storage that is already mounted: no device is searched.
    from: Option<PathBuf>,
    dest: PathBuf,
}

fn parse_args(args: impl Iterator<Item = String>) -> std::result::Result<Args, String> {
    let mut args = args;
    let mut from = None;
    let mut positional = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--from" => {
                let dir = args.next().ok_or_else(|| USAGE.to_string())?;
                from = Some(PathBuf::from(dir));
            }
            "-h" | "--help" => return Err(USAGE.to_string()),
            _ if arg.starts_with('-') => return Err(format!("unknown option {arg}\n{USAGE}")),
            _ => positional.push(arg),
        }
    }
    if positional.len() > 1 {
        return Err(USAGE.to_string());
    }
    let dest = match positional.pop() {
        Some(dest) => PathBuf::from(dest),
        None => {
            let home = std::env::var_os("HOME").ok_or_else(|| "HOME is not set".to_string())?;
            PathBuf::from(home).join("Documents/garmin")
        }
    };
    Ok(Args { from, dest })
}

fn main() {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    let mut notifier = Notifier::new();
    if let Err(error) = run(&args, &mut notifier) {
        log!("{error}");
        notifier.show("Garmin: the copy failed", &error.to_string(), 15_000, None);
        std::process::exit(1);
    }
}

fn run(args: &Args, notifier: &mut Notifier) -> Result<()> {
    fs::create_dir_all(&args.dest).map_err(|e| format!("{}: {e}", args.dest.display()))?;
    let mut stats = Stats::default();
    let mut products: Vec<String> = Vec::new();

    if let Some(from) = &args.from {
        let label = from.display().to_string();
        let title = format!("Garmin: {label}");
        products.push(label);
        sync_storage(from, &args.dest, &title, notifier, &mut stats)?;
    } else {
        let devices = sysfs::garmin_devices(Path::new(sysfs::USB_DEVICES))?;
        if devices.is_empty() {
            log!("no Garmin device on USB");
            return Ok(());
        }
        for device in &devices {
            let title = format!("Garmin: {}", device.product);
            products.push(device.product.clone());
            if device.mass_storage {
                log!("{} on {}, a USB disk", device.product, device.name);
                sync_disk(device, &args.dest, &title, notifier, &mut stats)?;
            } else {
                log!("{} on {}, MTP", device.product, device.name);
                sync_mtp(device, &args.dest, &title, notifier, &mut stats)?;
            }
        }
    }

    let products = products.join(", ");
    let title = format!("Garmin: {products}");
    notifier.show(&title, "Looking for duplicates", 0, None);
    let linked = dedup::dedup(&args.dest)?;
    let summary = format!(
        "{} new, {} updated, {} duplicates linked",
        stats.new, stats.updated, linked
    );
    log!("{products}: {summary}, in {}", args.dest.display());
    notifier.show(
        &title,
        &format!("{summary}\n{}", args.dest.display()),
        8_000,
        None,
    );
    Ok(())
}

/// The storage of a device is mounted at `mount`: copies it into `dest`.
fn sync_storage(
    mount: &Path,
    dest: &Path,
    title: &str,
    notifier: &mut Notifier,
    stats: &mut Stats,
) -> Result<()> {
    let root = mirror::storage_root(mount);
    log!("copy of {} into {}", root.display(), dest.display());
    let mut reporter = Reporter { notifier, title };
    *stats += mirror::mirror(&root, dest, &mut reporter)?;
    Ok(())
}

/// The progress of the copy: the notification and the log.
struct Reporter<'a> {
    notifier: &'a mut Notifier,
    title: &'a str,
}

impl Progress for Reporter<'_> {
    fn listed(&mut self, files: usize) {
        let body = format!("Reading the list of files: {files}");
        self.notifier.progress(self.title, &body, None);
    }

    fn synced(&mut self, done: usize, total: usize, rel: &Path, outcome: Outcome, stats: &Stats) {
        match outcome {
            Outcome::New => log!("new: {}", rel.display()),
            Outcome::Updated => log!("updated: {}", rel.display()),
            Outcome::Unchanged | Outcome::TimeSet => {}
        }
        let percent = (done * 100 / total.max(1)) as u8;
        let body = format!(
            "{done}/{total} files: {} new, {} updated\n{}",
            stats.new,
            stats.updated,
            rel.display()
        );
        self.notifier.progress(self.title, &body, Some(percent));
    }
}

/// The device is a USB disk. Waits for the disk, then for the mount of the
/// session (udiskie); else mounts it through udisks and unmounts it after
/// the copy.
fn sync_disk(
    device: &UsbDevice,
    dest: &Path,
    title: &str,
    notifier: &mut Notifier,
    stats: &mut Stats,
) -> Result<()> {
    notifier.show(title, "Waiting for the disk", 0, None);
    // usb-storage finds the disk one or two seconds after the connection.
    let node = wait_for(Duration::from_secs(20), || {
        sysfs::block_device(device).filter(|node| node.exists())
    })
    .ok_or_else(|| format!("the disk of {} did not appear", device.name))?;

    notifier.show(title, "Waiting for the mount", 0, None);
    let mut mount = wait_for(Duration::from_secs(5), || {
        mounts::mount_point_of(&node).ok().flatten()
    });
    let mut ours = None;
    if mount.is_none() {
        match udisks::mount(&node) {
            Ok((point, handle)) => {
                log!("mounted {} at {}", node.display(), point.display());
                mount = Some(point);
                ours = Some(handle);
            }
            // The session mounted it between the two steps, or an error.
            Err(error) => match mounts::mount_point_of(&node)? {
                Some(point) => mount = Some(point),
                None => return Err(error),
            },
        }
    }
    let mount = mount.expect("a mount point, found or made");

    let result = sync_storage(&mount, dest, title, notifier, stats);
    if let Some(handle) = ours {
        if let Err(error) = handle.unmount() {
            log!("unmount of {}: {error}", node.display());
        }
    }
    result
}

/// The device is in MTP mode: a FUSE mount with jmtpfs in the runtime
/// directory of the user, read only, for the time of the copy.
fn sync_mtp(
    device: &UsbDevice,
    dest: &Path,
    title: &str,
    notifier: &mut Notifier,
    stats: &mut Stats,
) -> Result<()> {
    let mount = runtime_dir().join("garmin-sync/mtp");
    fs::create_dir_all(&mount).map_err(|e| format!("{}: {e}", mount.display()))?;
    // A mount of a run that was killed.
    if mounts::is_mount_point(&mount)? {
        mtp::unmount(&mount)?;
    }
    notifier.show(title, "Connecting (MTP)", 0, None);
    let handle = mtp::mount(device.busnum, device.devnum, &mount)?;
    let result = sync_storage(&mount, dest, title, notifier, stats);
    if let Err(error) = handle.unmount() {
        log!("{error}");
    }
    result
}

/// Calls `probe` every 500 ms until it gives a value, for `timeout` at most.
fn wait_for<T>(timeout: Duration, mut probe: impl FnMut() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(value) = probe() {
            return Some(value);
        }
        if start.elapsed() >= timeout {
            return None;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> std::result::Result<Args, String> {
        parse_args(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn the_destination_and_from() {
        let args = parse(&["/x/garmin"]).unwrap();
        assert_eq!(args.dest, PathBuf::from("/x/garmin"));
        assert_eq!(args.from, None);

        let args = parse(&["--from", "/mnt/w", "/x"]).unwrap();
        assert_eq!(args.from, Some(PathBuf::from("/mnt/w")));
        assert_eq!(args.dest, PathBuf::from("/x"));

        assert!(parse(&["a", "b"]).is_err());
        assert!(parse(&["--from"]).is_err());
        assert!(parse(&["--what"]).is_err());
    }
}
