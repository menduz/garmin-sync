//! The mirror: the copy of the files of the storage of the device into the
//! destination, by path. The storage is a `Source`: a directory (a USB disk
//! that is mounted, or --from) or a device on MTP.

use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::Result;

/// FAT keeps the time of a file in steps of 2 s.
pub const MODIFY_WINDOW: Duration = Duration::from_secs(2);

/// The result of the copy of one file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    New,
    Updated,
    Unchanged,
    /// The same content under an other time: only the time of the copy
    /// changes.
    TimeSet,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub files: u64,
    pub new: u64,
    pub updated: u64,
    pub unchanged: u64,
    /// Files read from the device for a comparison that found the same
    /// content (TimeSet). They are in `unchanged` too.
    pub compared: u64,
}

impl Stats {
    fn add(&mut self, outcome: Outcome) {
        self.files += 1;
        match outcome {
            Outcome::New => self.new += 1,
            Outcome::Updated => self.updated += 1,
            Outcome::Unchanged => self.unchanged += 1,
            Outcome::TimeSet => {
                self.unchanged += 1;
                self.compared += 1;
            }
        }
    }
}

impl std::ops::AddAssign for Stats {
    fn add_assign(&mut self, other: Stats) {
        self.files += other.files;
        self.new += other.new;
        self.updated += other.updated;
        self.unchanged += other.unchanged;
        self.compared += other.compared;
    }
}

/// The progress of a copy.
pub trait Progress {
    /// The list of the files of the device grows: `files` so far. The last
    /// call has the whole list.
    fn listed(&mut self, files: usize);
    /// A file is done: `done` of `total`.
    fn synced(&mut self, done: usize, total: usize, rel: &Path, outcome: Outcome, stats: &Stats);
}

/// A file of the device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub rel: PathBuf,
    pub size: u64,
    pub mtime: SystemTime,
    /// The id of the object on the device (MTP); 0 for a directory.
    pub id: u32,
}

/// The storage of a device.
pub trait Source {
    /// The files of the storage, sorted by path.
    fn list(&mut self, progress: &mut dyn Progress) -> Result<Vec<Entry>>;
    /// Writes the content of `entry` to the file `to` (made or truncated).
    fn fetch(&mut self, entry: &Entry, to: &Path) -> Result<()>;
}

/// A storage that is a directory: a USB disk that is mounted, or --from.
pub struct LocalSource {
    root: PathBuf,
}

impl LocalSource {
    /// The storage at `mount`: the directory with GARMIN (`storage_root`).
    pub fn new(mount: &Path) -> LocalSource {
        LocalSource {
            root: storage_root(mount),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl Source for LocalSource {
    fn list(&mut self, progress: &mut dyn Progress) -> Result<Vec<Entry>> {
        Ok(list_files(&self.root, progress)?)
    }

    fn fetch(&mut self, entry: &Entry, to: &Path) -> Result<()> {
        let src = self.root.join(&entry.rel);
        let mut from = File::open(&src).map_err(|e| annotate(&src, e))?;
        let mut file = File::create(to).map_err(|e| annotate(to, e))?;
        io::copy(&mut from, &mut file).map_err(|e| annotate(&src, e))?;
        Ok(())
    }
}

/// The names that other systems write on a removable disk: not data of the
/// device.
pub fn excluded(name: &str) -> bool {
    matches!(
        name,
        "System Volume Information" | ".Spotlight-V100" | ".fseventsd" | ".DS_Store"
    ) || name.starts_with(".Trash")
        || name.starts_with("._")
}

/// The directory of the storage that has `GARMIN`: the mount itself, or one
/// of its directories (a mount of the device shows each storage as a
/// directory). Without `GARMIN`, the mount.
pub fn storage_root(mount: &Path) -> PathBuf {
    if has_garmin_dir(mount) {
        return mount.to_path_buf();
    }
    if let Ok(entries) = fs::read_dir(mount) {
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        dirs.sort();
        if let Some(dir) = dirs.into_iter().find(|dir| has_garmin_dir(dir)) {
            return dir;
        }
    }
    mount.to_path_buf()
}

fn has_garmin_dir(dir: &Path) -> bool {
    fs::read_dir(dir)
        .map(|entries| {
            entries.flatten().any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("GARMIN")
                    && entry.path().is_dir()
            })
        })
        .unwrap_or(false)
}

/// The files of `root`, sorted by path. Symbolic links and special files are
/// not in the list.
pub fn list_files(root: &Path, progress: &mut dyn Progress) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    walk(root, Path::new(""), &mut entries, progress)?;
    entries.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(entries)
}

fn walk(
    dir: &Path,
    rel: &Path,
    out: &mut Vec<Entry>,
    progress: &mut dyn Progress,
) -> io::Result<()> {
    for entry in fs::read_dir(dir).map_err(|e| annotate(dir, e))? {
        let entry = entry.map_err(|e| annotate(dir, e))?;
        let name = entry.file_name();
        if excluded(&name.to_string_lossy()) {
            continue;
        }
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|e| annotate(&path, e))?;
        let rel = rel.join(&name);
        if meta.is_dir() {
            walk(&path, &rel, out, progress)?;
        } else if meta.is_file() {
            out.push(Entry {
                rel,
                size: meta.len(),
                mtime: meta.modified().map_err(|e| annotate(&path, e))?,
                id: 0,
            });
            if out.len().is_multiple_of(50) {
                progress.listed(out.len());
            }
        }
    }
    Ok(())
}

fn annotate(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

/// Copies the files of `source` into `dest`. Gives the counts.
pub fn mirror(source: &mut dyn Source, dest: &Path, progress: &mut dyn Progress) -> Result<Stats> {
    let entries = source.list(progress)?;
    progress.listed(entries.len());
    let total = entries.len();
    let mut stats = Stats::default();
    for (i, entry) in entries.iter().enumerate() {
        let outcome = sync_entry(source, entry, dest)?;
        stats.add(outcome);
        progress.synced(i + 1, total, &entry.rel, outcome, &stats);
    }
    Ok(stats)
}

/// One file. The copy is up to date when it has the size and the time of the
/// file (a window of 2 s: FAT): the device is not read. With the size and an
/// other time, the content decides: the file comes from the device into a
/// temporary file beside the copy; the same content gives the copy the time
/// of the file, so the next run is quick, and a duplicate that dedup linked
/// to a file with an other time stays one file. An other content, or an
/// other size, replaces the copy.
pub fn sync_entry(source: &mut dyn Source, entry: &Entry, dest: &Path) -> Result<Outcome> {
    let dst = dest.join(&entry.rel);
    match fs::metadata(&dst) {
        Ok(meta) if meta.is_file() => {
            let same_size = meta.len() == entry.size;
            if same_size {
                let mtime = meta.modified().map_err(|e| annotate(&dst, e))?;
                if same_time(mtime, entry.mtime) {
                    return Ok(Outcome::Unchanged);
                }
            }
            let tmp = fetch_to_part(source, entry, &dst)?;
            if same_size && same_content(&tmp, &dst)? {
                fs::remove_file(&tmp).map_err(|e| annotate(&tmp, e))?;
                set_mtime(&dst, entry.mtime)?;
                return Ok(Outcome::TimeSet);
            }
            fs::rename(&tmp, &dst).map_err(|e| annotate(&dst, e))?;
            Ok(Outcome::Updated)
        }
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{}: not a regular file", dst.display()),
        )
        .into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let tmp = fetch_to_part(source, entry, &dst)?;
            fs::rename(&tmp, &dst).map_err(|e| annotate(&dst, e))?;
            Ok(Outcome::New)
        }
        Err(error) => Err(annotate(&dst, error).into()),
    }
}

/// The file `entry` of the device into the temporary file beside `dst`,
/// with the time of the file and the mode 644. The destination is the old
/// file or the new one, never a part of it. A failure leaves no temporary
/// file.
fn fetch_to_part(source: &mut dyn Source, entry: &Entry, dst: &Path) -> Result<PathBuf> {
    let dir = dst.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(|e| annotate(dir, e))?;
    let tmp = part_file(dst);
    let result = (|| -> Result<()> {
        source.fetch(entry, &tmp)?;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644))
            .map_err(|e| annotate(&tmp, e))?;
        set_mtime(&tmp, entry.mtime)?;
        Ok(())
    })();
    match result {
        Ok(()) => Ok(tmp),
        Err(error) => {
            let _ = fs::remove_file(&tmp);
            Err(error)
        }
    }
}

fn same_time(a: SystemTime, b: SystemTime) -> bool {
    let difference = match a.duration_since(b) {
        Ok(d) => d,
        Err(e) => e.duration(),
    };
    difference <= MODIFY_WINDOW
}

fn same_content(a: &Path, b: &Path) -> io::Result<bool> {
    let mut file_a = File::open(a).map_err(|e| annotate(a, e))?;
    let mut file_b = File::open(b).map_err(|e| annotate(b, e))?;
    let mut buf_a = vec![0u8; 64 * 1024];
    let mut buf_b = vec![0u8; 64 * 1024];
    loop {
        let n_a = read_full(&mut file_a, &mut buf_a).map_err(|e| annotate(a, e))?;
        let n_b = read_full(&mut file_b, &mut buf_b).map_err(|e| annotate(b, e))?;
        if n_a != n_b || buf_a[..n_a] != buf_b[..n_b] {
            return Ok(false);
        }
        if n_a == 0 {
            return Ok(true);
        }
    }
}

/// Fills `buf` unless the end of the file comes first.
fn read_full(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = reader.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

/// The temporary file of a copy of `dst`, in its directory.
pub fn part_file(dst: &Path) -> PathBuf {
    let dir = dst.parent().unwrap_or(Path::new("."));
    let name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    dir.join(format!(".{name}.garmin-sync.part"))
}

fn set_mtime(path: &Path, mtime: SystemTime) -> io::Result<()> {
    File::open(path)
        .and_then(|file| file.set_modified(mtime))
        .map_err(|e| annotate(path, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, TempDir};

    struct Quiet;

    impl Progress for Quiet {
        fn listed(&mut self, _: usize) {}
        fn synced(&mut self, _: usize, _: usize, _: &Path, _: Outcome, _: &Stats) {}
    }

    /// A watch as a mount shows it: the storage "Primary" with GARMIN, and
    /// some junk of other systems.
    fn watch(t: &TempDir) -> PathBuf {
        let root = t.join("mtp/Primary");
        testutil::write(
            &root.join("GARMIN/Activity/2026-12-24-07-00-00.fit"),
            b"activity one",
            1_000,
        );
        testutil::write(
            &root.join("GARMIN/Activity/2026-12-25-07-00-00.fit"),
            b"activity two",
            2_000,
        );
        testutil::write(&root.join("GARMIN/Monitor/M1.FIT"), b"monitor day", 3_000);
        testutil::write(&root.join("System Volume Information/x"), b"junk", 100);
        testutil::write(&root.join("GARMIN/._junk"), b"junk", 100);
        testutil::write(&root.join(".Trash-1000/files/old.fit"), b"junk", 100);
        root
    }

    fn counts(files: u64, new: u64, updated: u64, unchanged: u64) -> Stats {
        Stats {
            files,
            new,
            updated,
            unchanged,
            compared: 0,
        }
    }

    fn source(root: &Path) -> LocalSource {
        LocalSource::new(root)
    }

    #[test]
    fn storage_root_is_the_directory_with_garmin() {
        let t = TempDir::new("root");
        let root = watch(&t);
        // One level down (a mount of MTP), the mount itself (a disk), and no
        // GARMIN.
        assert_eq!(storage_root(&t.join("mtp")), root);
        assert_eq!(source(&t.join("mtp")).root(), root);
        assert_eq!(storage_root(&root), root);
        fs::create_dir_all(t.join("empty")).unwrap();
        assert_eq!(storage_root(&t.join("empty")), t.join("empty"));
    }

    #[test]
    fn the_list_has_the_files_without_the_junk_sorted() {
        let t = TempDir::new("list");
        let root = watch(&t);
        let entries = source(&root).list(&mut Quiet).unwrap();
        let rels: Vec<&Path> = entries.iter().map(|e| e.rel.as_path()).collect();
        assert_eq!(
            rels,
            [
                Path::new("GARMIN/Activity/2026-12-24-07-00-00.fit"),
                Path::new("GARMIN/Activity/2026-12-25-07-00-00.fit"),
                Path::new("GARMIN/Monitor/M1.FIT"),
            ]
        );
        assert_eq!(entries[2].size, 11);
        assert_eq!(entries[2].mtime, testutil::time(3_000));
    }

    #[test]
    fn a_mirror_copies_new_files_once() {
        let t = TempDir::new("mirror");
        let root = watch(&t);
        let dest = t.join("dest");
        assert_eq!(
            mirror(&mut source(&root), &dest, &mut Quiet).unwrap(),
            counts(3, 3, 0, 0)
        );
        assert_eq!(
            fs::read(dest.join("GARMIN/Activity/2026-12-24-07-00-00.fit")).unwrap(),
            b"activity one"
        );
        assert_eq!(
            testutil::mtime(&dest.join("GARMIN/Monitor/M1.FIT")),
            testutil::time(3_000)
        );
        assert_eq!(
            fs::metadata(dest.join("GARMIN/Monitor/M1.FIT"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
        assert!(!dest.join("System Volume Information").exists());
        assert!(!dest.join("GARMIN/._junk").exists());
        assert!(!dest.join(".Trash-1000").exists());
        assert!(!part_file(&dest.join("GARMIN/Monitor/M1.FIT")).exists());
        // The second run has nothing to copy.
        assert_eq!(
            mirror(&mut source(&root), &dest, &mut Quiet).unwrap(),
            counts(3, 0, 0, 3)
        );
    }

    #[test]
    fn a_changed_file_is_copied_again() {
        let t = TempDir::new("changed");
        let root = watch(&t);
        let dest = t.join("dest");
        mirror(&mut source(&root), &dest, &mut Quiet).unwrap();

        // The monitoring file of the day grows; a new settings file.
        testutil::write(
            &root.join("GARMIN/Monitor/M1.FIT"),
            b"monitor day, more records",
            3_600,
        );
        testutil::write(&root.join("GARMIN/Settings.fit"), b"settings A!", 5_000);
        assert_eq!(
            mirror(&mut source(&root), &dest, &mut Quiet).unwrap(),
            counts(4, 1, 1, 2)
        );
        assert_eq!(
            fs::read(dest.join("GARMIN/Monitor/M1.FIT")).unwrap(),
            b"monitor day, more records"
        );

        // The same size, an other content, an other time.
        testutil::write(&root.join("GARMIN/Settings.fit"), b"settings B!", 5_010);
        assert_eq!(
            mirror(&mut source(&root), &dest, &mut Quiet).unwrap(),
            counts(4, 0, 1, 3)
        );
        assert_eq!(
            fs::read(dest.join("GARMIN/Settings.fit")).unwrap(),
            b"settings B!"
        );
        assert_eq!(
            testutil::mtime(&dest.join("GARMIN/Settings.fit")),
            testutil::time(5_010)
        );

        // A time inside the window of FAT: the file is up to date.
        testutil::set_time(&root.join("GARMIN/Settings.fit"), 5_011);
        assert_eq!(
            mirror(&mut source(&root), &dest, &mut Quiet).unwrap(),
            counts(4, 0, 0, 4)
        );
    }

    #[test]
    fn the_same_content_under_an_other_time_gets_the_time_and_keeps_its_links() {
        let t = TempDir::new("time");
        let root = watch(&t);
        let dest = t.join("dest");
        mirror(&mut source(&root), &dest, &mut Quiet).unwrap();

        // The device has a copy of an activity under an other name, 2 h
        // later. The copy came in a run before, and dedup linked it to the
        // original: one file, with the time of the original.
        let original = root.join("GARMIN/Activity/2026-12-24-07-00-00.fit");
        let copy = root.join("GARMIN/Activity/COPY0001.FIT");
        fs::copy(&original, &copy).unwrap();
        testutil::set_time(&copy, 1_000 + 7_200);
        fs::hard_link(
            dest.join("GARMIN/Activity/2026-12-24-07-00-00.fit"),
            dest.join("GARMIN/Activity/COPY0001.FIT"),
        )
        .unwrap();

        let entry = Entry {
            rel: PathBuf::from("GARMIN/Activity/COPY0001.FIT"),
            size: 12,
            mtime: testutil::time(8_200),
            id: 0,
        };
        let outcome = sync_entry(&mut source(&root), &entry, &dest).unwrap();
        assert_eq!(outcome, Outcome::TimeSet);
        assert_eq!(
            testutil::nlink(&dest.join("GARMIN/Activity/COPY0001.FIT")),
            2
        );
        assert_eq!(
            testutil::mtime(&dest.join("GARMIN/Activity/COPY0001.FIT")),
            testutil::time(8_200)
        );
        assert!(!part_file(&dest.join("GARMIN/Activity/COPY0001.FIT")).exists());
        // A whole run copies nothing: the original now has the time of the
        // copy (one file), so it is the one compared, and gets its time back.
        testutil::set_time(&copy, 1_000);
        let stats = mirror(&mut source(&root), &dest, &mut Quiet).unwrap();
        assert_eq!(
            (stats.compared, stats.unchanged, stats.updated, stats.new),
            (1, 4, 0, 0)
        );
        assert_eq!(
            testutil::mtime(&dest.join("GARMIN/Activity/COPY0001.FIT")),
            testutil::time(1_000)
        );
        assert_eq!(
            testutil::nlink(&dest.join("GARMIN/Activity/COPY0001.FIT")),
            2
        );
        // A compared file counts.
        testutil::set_time(&copy, 1_000 + 7_200);
        let stats = mirror(&mut source(&root), &dest, &mut Quiet).unwrap();
        assert_eq!((stats.compared, stats.unchanged, stats.updated), (1, 4, 0));
    }

    #[test]
    fn a_failed_copy_leaves_no_part_file() {
        let t = TempDir::new("failed");
        let dest = t.join("dest");
        let entry = Entry {
            rel: PathBuf::from("missing.fit"),
            size: 1,
            mtime: testutil::time(1),
            id: 0,
        };
        let error = sync_entry(&mut source(t.path()), &entry, &dest).unwrap_err();
        assert!(error.to_string().contains("missing.fit"), "{error}");
        assert!(!dest.join("missing.fit").exists());
        assert!(!part_file(&dest.join("missing.fit")).exists());
    }
}
