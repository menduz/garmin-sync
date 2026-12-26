//! garmin-sync: pulls the files of a Garmin watch on USB into a directory.
//!
//!     garmin-sync [DEST]
//!     garmin-sync --from DIR [DEST]
//!     garmin-sync --process [DEST]
//!
//! DEST (default ~/Documents/garmin) is a mirror of the storage of the
//! watch: a file that is in DEST is not copied again, a file that the watch
//! changed is copied again, and a file that the watch deleted stays. Then the
//! files with the same content under two names become one file with two
//! names (hard links). Then the FIT files of DEST go into the database
//! DEST/garmin.sqlite: the activities (one row for each session), the
//! samples (one row for each moment of a device) and every other message
//! (sleep, stress, heart rate, ...), each once. Nothing is
//! written to the watch. One notification shows the progress, then the
//! result.

/// A line in the log (stderr: the journal of the user service).
macro_rules! log {
    ($($arg:tt)*) => { eprintln!("garmin-sync: {}", format_args!($($arg)*)) };
}

mod db;
mod dedup;
mod fit;
#[cfg(test)]
mod fit_writer;
mod mirror;
mod mounts;
mod mtp;
mod notify;
mod process;
mod sysfs;
#[cfg(test)]
mod testutil;
mod udisks;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use db::Db;
use mirror::{LocalSource, Outcome, Source, Stats};
use notify::Notifier;
use process::Report;
use sysfs::UsbDevice;

pub type Error = Box<dyn std::error::Error>;
pub type Result<T> = std::result::Result<T, Error>;

const USAGE: &str = "usage: garmin-sync [DEST]\n       garmin-sync --from DIR [DEST]\n       garmin-sync --process [DEST]";

struct Args {
    /// A storage that is already mounted: no device is searched.
    from: Option<PathBuf>,
    /// Only the processing of the files that are in DEST.
    process_only: bool,
    dest: PathBuf,
}

fn parse_args(args: impl Iterator<Item = String>) -> std::result::Result<Args, String> {
    let mut args = args;
    let mut from = None;
    let mut process_only = false;
    let mut positional = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--from" => {
                let dir = args.next().ok_or_else(|| USAGE.to_string())?;
                from = Some(PathBuf::from(dir));
            }
            "--process" => process_only = true,
            "-h" | "--help" => return Err(USAGE.to_string()),
            _ if arg.starts_with('-') => return Err(format!("unknown option {arg}\n{USAGE}")),
            _ => positional.push(arg),
        }
    }
    if positional.len() > 1 || (from.is_some() && process_only) {
        return Err(USAGE.to_string());
    }
    let dest = match positional.pop() {
        Some(dest) => PathBuf::from(dest),
        None => {
            let home = std::env::var_os("HOME").ok_or_else(|| "HOME is not set".to_string())?;
            PathBuf::from(home).join("Documents/garmin")
        }
    };
    Ok(Args {
        from,
        process_only,
        dest,
    })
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

    if args.process_only {
        let title = "Garmin: the archive";
        let report = process_archive(&args.dest, title, notifier)?;
        let summary = processing_summary(&report);
        log!("{summary}, in {}", args.dest.display());
        notifier.show(
            title,
            &format!("{summary}\n{}", args.dest.display()),
            8_000,
            None,
        );
        return Ok(());
    }

    let started = Instant::now();
    let mut stats = Stats::default();
    let mut products: Vec<String> = Vec::new();

    if let Some(from) = &args.from {
        let label = from.display().to_string();
        let title = format!("Garmin: {label}");
        products.push(label);
        let mut source = LocalSource::new(from);
        log!(
            "copy of {} into {}",
            source.root().display(),
            args.dest.display()
        );
        sync(&mut source, &args.dest, &title, notifier, &mut stats)?;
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
    let dedup_started = Instant::now();
    let linked = dedup::dedup(&args.dest)?;
    log!("duplicates: {linked} linked, in {}", seconds(dedup_started));
    let mut copied = format!(
        "{} new, {} updated, {} duplicates linked",
        stats.new, stats.updated, linked
    );
    if stats.compared > 0 {
        copied.push_str(&format!(", {} compared", stats.compared));
    }
    let report = process_archive(&args.dest, &title, notifier)?;
    let processed = processing_summary(&report);
    log!(
        "{products}: {copied}; {processed}, in {}, {} in all",
        args.dest.display(),
        seconds(started)
    );
    notifier.show(
        &title,
        &format!("{copied}\n{processed}\n{}", args.dest.display()),
        8_000,
        None,
    );
    Ok(())
}

/// Copies the storage `source` into `dest`, with the progress in the
/// notification; logs the times of the list and of the copy.
fn sync(
    source: &mut dyn Source,
    dest: &Path,
    title: &str,
    notifier: &mut Notifier,
    stats: &mut Stats,
) -> Result<()> {
    let started = Instant::now();
    let mut reporter = Reporter {
        notifier,
        title,
        listed_at: None,
    };
    let result = mirror::mirror(source, dest, &mut reporter)?;
    let listed_at = reporter.listed_at.unwrap_or(started);
    log!(
        "{} files listed in {}; {} new, {} updated, {} compared, {} unchanged, in {}",
        result.files,
        seconds_between(started, listed_at),
        result.new,
        result.updated,
        result.compared,
        result.unchanged - result.compared,
        seconds(listed_at)
    );
    *stats += result;
    Ok(())
}

fn seconds(since: Instant) -> String {
    format!("{:.1} s", since.elapsed().as_secs_f64())
}

fn seconds_between(from: Instant, to: Instant) -> String {
    format!("{:.1} s", to.saturating_duration_since(from).as_secs_f64())
}

/// The progress of the copy and of the processing: the notification and
/// the log.
struct Reporter<'a> {
    notifier: &'a mut Notifier,
    title: &'a str,
    /// When the list of the files was complete.
    listed_at: Option<Instant>,
}

impl mirror::Progress for Reporter<'_> {
    fn listed(&mut self, files: usize) {
        self.listed_at = Some(Instant::now());
        let body = format!("Reading the list of files: {files}");
        self.notifier.progress(self.title, &body, None);
    }

    fn synced(&mut self, done: usize, total: usize, rel: &Path, outcome: Outcome, stats: &Stats) {
        match outcome {
            Outcome::New => log!("new: {}", rel.display()),
            Outcome::Updated => log!("updated: {}", rel.display()),
            Outcome::TimeSet => log!("same content, the time of the device: {}", rel.display()),
            Outcome::Unchanged => {}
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

impl process::Progress for Reporter<'_> {
    fn processed(&mut self, done: usize, total: usize, rel: &Path, report: &Report) {
        let percent = (done * 100 / total.max(1)) as u8;
        let body = format!(
            "{done}/{total} FIT files: {} activities, {} samples new\n{}",
            report.stored.activities_new,
            report.stored.samples_new,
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

    let mut source = LocalSource::new(&mount);
    log!(
        "copy of {} into {}",
        source.root().display(),
        dest.display()
    );
    let result = sync(&mut source, dest, title, notifier, stats);
    if let Some(handle) = ours {
        if let Err(error) = handle.unmount() {
            log!("unmount of {}: {error}", node.display());
        }
    }
    result
}

/// The device is in MTP mode: libmtp lists its folders and downloads the
/// files that are new or changed.
fn sync_mtp(
    device: &UsbDevice,
    dest: &Path,
    title: &str,
    notifier: &mut Notifier,
    stats: &mut Stats,
) -> Result<()> {
    notifier.show(title, "Connecting (MTP)", 0, None);
    let started = Instant::now();
    let mut source = mtp::MtpSource::open(device.busnum, device.devnum)?;
    log!("MTP open in {}", seconds(started));
    notifier.show(title, "Reading the list of files", 0, None);
    log!(
        "copy of the storage of {} into {}",
        device.product,
        dest.display()
    );
    sync(&mut source, dest, title, notifier, stats)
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

/// The FIT files of the archive into its database.
fn process_archive(archive: &Path, title: &str, notifier: &mut Notifier) -> Result<Report> {
    let started = Instant::now();
    let database = archive.join(process::DATABASE);
    let mut db = Db::open(&database).map_err(|e| format!("{}: {e}", database.display()))?;
    notifier.show(title, "Reading the FIT files", 0, None);
    let mut reporter = Reporter {
        notifier,
        title,
        listed_at: None,
    };
    let report = process::process(archive, &mut db, &mut reporter)?;
    let totals = db.totals()?;
    log!(
        "the database has {} files, {} activities, {} samples, {} messages; processed in {}",
        totals.files,
        totals.activities,
        totals.samples,
        totals.messages,
        seconds(started)
    );
    Ok(report)
}

fn processing_summary(report: &Report) -> String {
    let mut summary = format!(
        "{} files decoded: {} activities ({} updated), {} samples, {} messages new",
        report.decoded,
        report.stored.activities_new,
        report.stored.activities_updated,
        report.stored.samples_new,
        report.stored.messages_new
    );
    if report.failed > 0 {
        summary.push_str(&format!(", {} files failed", report.failed));
    }
    summary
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
        assert!(!args.process_only);

        let args = parse(&["--from", "/mnt/w", "/x"]).unwrap();
        assert_eq!(args.from, Some(PathBuf::from("/mnt/w")));
        assert_eq!(args.dest, PathBuf::from("/x"));

        let args = parse(&["--process", "/x"]).unwrap();
        assert!(args.process_only);
        assert_eq!(args.dest, PathBuf::from("/x"));
        assert!(parse(&["--process", "--from", "/m"]).is_err());
        assert!(parse(&["a", "b"]).is_err());
        assert!(parse(&["--from"]).is_err());
        assert!(parse(&["--what"]).is_err());
    }
}
