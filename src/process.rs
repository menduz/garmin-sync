//! The processing of the archive: each FIT file goes once into the
//! database. A file with the size and the time of its row is done. A file
//! with the content of a file that was decoded (an other name of it) gets a
//! row and no decoding. The others are decoded and stored.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::db::{Db, Stored};
use crate::fit;

/// The name of the database, in the archive.
pub const DATABASE: &str = "garmin.sqlite";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    /// The FIT files of the archive.
    pub files: u64,
    pub decoded: u64,
    /// Done before, or an other name of a decoded file.
    pub skipped: u64,
    /// Files that fitparser refused in this run.
    pub failed: u64,
    pub stored: Stored,
}

pub trait Progress {
    /// A file is done: `done` of `total`.
    fn processed(&mut self, done: usize, total: usize, rel: &Path, report: &Report);
}

pub fn process(
    archive: &Path,
    db: &mut Db,
    progress: &mut dyn Progress,
) -> Result<Report, crate::Error> {
    let files = fit_files(archive)?;
    let total = files.len();
    let mut report = Report::default();
    for (i, rel) in files.iter().enumerate() {
        let path = archive.join(rel);
        let name = rel.to_string_lossy();
        let meta = fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let size = meta.len();
        let mtime = unix_seconds(
            meta.modified()
                .map_err(|e| format!("{}: {e}", path.display()))?,
        );
        report.files += 1;

        let known = db.file(&name)?;
        if known
            .as_ref()
            .is_some_and(|row| row.size == size && row.mtime == mtime)
        {
            report.skipped += 1;
            progress.processed(i + 1, total, rel, &report);
            continue;
        }
        let sha256 = sha256(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let same_content = known
            .as_ref()
            .is_some_and(|row| row.sha256 == sha256 && row.error.is_none());
        if same_content || db.content_parsed(&sha256)? {
            db.record_file(&name, size, mtime, &sha256, None, None)?;
            report.skipped += 1;
        } else {
            match fit::parse_file(&path) {
                Ok(parsed) => {
                    let file =
                        db.record_file(&name, size, mtime, &sha256, Some(&parsed.file_id), None)?;
                    let serial = parsed.file_id.serial.map(i64::from).unwrap_or(0);
                    report.stored += db.store(file, serial, &parsed)?;
                    report.decoded += 1;
                }
                Err(error) => {
                    log!("{name}: {error}");
                    db.record_file(&name, size, mtime, &sha256, None, Some(&error))?;
                    report.failed += 1;
                }
            }
        }
        progress.processed(i + 1, total, rel, &report);
    }
    Ok(report)
}

/// The FIT files of the archive (the extension .fit, in any case), relative
/// to it, sorted. Hidden names (the temporary files of the copy) are not
/// in the list.
pub fn fit_files(archive: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    walk(archive, Path::new(""), &mut files)?;
    files.sort();
    Ok(files)
}

fn walk(dir: &Path, rel: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if text.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            walk(&path, &rel.join(&name), out)?;
        } else if meta.is_file() && text.to_ascii_lowercase().ends_with(".fit") {
            out.push(rel.join(&name));
        }
    }
    Ok(())
}

fn sha256(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn unix_seconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit_writer::{self, FIT_EPOCH};
    use crate::testutil::{self, TempDir};

    struct Quiet;

    impl Progress for Quiet {
        fn processed(&mut self, _: usize, _: usize, _: &Path, _: &Report) {}
    }

    fn write(path: &Path, bytes: &[u8], seconds: u64) {
        testutil::write(path, bytes, seconds);
    }

    #[test]
    fn each_file_once_and_the_data_of_a_moment_once() {
        let t = TempDir::new("process");
        let archive = t.join("archive");
        let start = FIT_EPOCH + 1_000_000_000;
        let run = fit_writer::activity(7_001, start, 5, 150);
        write(
            &archive.join("GARMIN/Activity/2021-09-09-01-46-40.fit"),
            &run,
            1_000,
        );
        // The same run, saved again by the watch under an other name, one
        // second longer.
        let longer = fit_writer::activity(7_001, start, 6, 150);
        write(&archive.join("GARMIN/Activity/AGAIN.FIT"), &longer, 2_000);
        // An other activity of an other day; and one that is the first file
        // again with an other name (a hard link after dedup, or a copy).
        let other = fit_writer::activity(7_001, start + 86_400, 3, 140);
        write(
            &archive.join("GARMIN/Activity/2021-09-10-01-46-40.fit"),
            &other,
            3_000,
        );
        write(&archive.join("GARMIN/Activity/COPY.fit"), &run, 1_000);
        // Not FIT, and not a .fit file.
        write(
            &archive.join("GARMIN/Activity/broken.fit"),
            b"not a FIT file",
            4_000,
        );
        write(&archive.join("GARMIN/GarminDevice.xml"), b"<xml/>", 4_000);
        write(&archive.join("GARMIN/.hidden.fit"), &run, 4_000);

        let mut db = Db::in_memory().unwrap();
        let report = process(&archive, &mut db, &mut Quiet).unwrap();
        assert_eq!(report.files, 5);
        assert_eq!(report.decoded, 3);
        assert_eq!(report.skipped, 1);
        assert_eq!(report.failed, 1);
        assert_eq!(report.stored.activities_new, 2);
        assert_eq!(report.stored.activities_updated, 1);
        assert_eq!(report.stored.samples_new, 5 + 1 + 3);
        // The messages: the file_id of the two days (the two files of the
        // first run have the same), and the three sessions.
        assert_eq!(report.stored.messages_new, 2 + 3);
        let totals = db.totals().unwrap();
        assert_eq!(
            (
                totals.files,
                totals.activities,
                totals.samples,
                totals.messages
            ),
            (5, 2, 9, 5)
        );
        assert_eq!(
            db.query_i64("SELECT count(*) FROM files WHERE error IS NOT NULL"),
            1
        );
        assert_eq!(
            db.query_i64("SELECT count(*) FROM files WHERE file_type = 'activity'"),
            3
        );

        // Again: nothing to do.
        let report = process(&archive, &mut db, &mut Quiet).unwrap();
        assert_eq!(report.decoded, 0);
        assert_eq!(report.skipped, 5);
        assert_eq!(report.failed, 0);
        assert_eq!(report.stored, Stored::default());

        // A file that grew (the watch saved it again): decoded again.
        let grown = fit_writer::activity(7_001, start + 86_400, 4, 140);
        write(
            &archive.join("GARMIN/Activity/2021-09-10-01-46-40.fit"),
            &grown,
            5_000,
        );
        let report = process(&archive, &mut db, &mut Quiet).unwrap();
        assert_eq!(report.decoded, 1);
        assert_eq!(report.stored.activities_updated, 1);
        assert_eq!(report.stored.samples_new, 1);
        assert_eq!(report.stored.messages_new, 1);
        assert_eq!(db.totals().unwrap().samples, 10);
    }

    #[test]
    fn the_fit_files_of_an_archive() {
        let t = TempDir::new("list");
        write(&t.join("GARMIN/Activity/b.fit"), b"", 1);
        write(&t.join("GARMIN/Activity/A.FIT"), b"", 1);
        write(&t.join("GARMIN/Monitor/M.FIT"), b"", 1);
        write(&t.join("GARMIN/Settings.fit.bak"), b"", 1);
        write(&t.join("GARMIN/.x.fit.garmin-sync.part"), b"", 1);
        let files = fit_files(t.path()).unwrap();
        assert_eq!(
            files,
            [
                PathBuf::from("GARMIN/Activity/A.FIT"),
                PathBuf::from("GARMIN/Activity/b.fit"),
                PathBuf::from("GARMIN/Monitor/M.FIT"),
            ]
        );
    }
}
