//! Files with the same content under two names become one file with two
//! names (hard links).

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sha2::{Digest, Sha256};

/// A file of the destination.
struct Found {
    path: PathBuf,
    mtime: SystemTime,
    /// The device and the inode: two names of one file have the same.
    inode: (u64, u64),
}

/// The names of one file (one inode) and its time.
struct Node {
    paths: Vec<PathBuf>,
    mtime: SystemTime,
}

/// Replaces each duplicate in `dir` with a hard link to the oldest file with
/// that content (among the oldest, the first path). Gives the number of
/// replaced names. The names of one file count as one file. Empty files are
/// not duplicates.
pub fn dedup(dir: &Path) -> io::Result<u64> {
    let mut by_size: HashMap<u64, Vec<Found>> = HashMap::new();
    collect(dir, &mut by_size)?;
    let mut sizes: Vec<(u64, Vec<Found>)> = by_size
        .into_iter()
        .filter(|(_, files)| files.len() > 1)
        .collect();
    sizes.sort_by_key(|(size, _)| *size);

    let mut linked = 0;
    for (_, mut files) in sizes {
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let nodes = nodes(files);
        if nodes.len() < 2 {
            continue;
        }
        let mut by_hash: HashMap<[u8; 32], Vec<Node>> = HashMap::new();
        for node in nodes {
            by_hash.entry(hash(&node.paths[0])?).or_default().push(node);
        }
        let mut groups: Vec<Vec<Node>> = by_hash.into_values().filter(|g| g.len() > 1).collect();
        groups.sort_by(|a, b| a[0].paths[0].cmp(&b[0].paths[0]));
        for mut group in groups {
            group.sort_by(|a, b| (a.mtime, &a.paths[0]).cmp(&(b.mtime, &b.paths[0])));
            let original = group[0].paths[0].clone();
            for node in &group[1..] {
                for duplicate in &node.paths {
                    link(&original, duplicate)?;
                    linked += 1;
                }
            }
        }
    }
    Ok(linked)
}

/// The files of one size, grouped by inode, in the order of their first path.
fn nodes(files: Vec<Found>) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    let mut index: HashMap<(u64, u64), usize> = HashMap::new();
    for file in files {
        match index.get(&file.inode) {
            Some(&i) => nodes[i].paths.push(file.path),
            None => {
                index.insert(file.inode, nodes.len());
                nodes.push(Node {
                    paths: vec![file.path],
                    mtime: file.mtime,
                });
            }
        }
    }
    nodes
}

fn collect(dir: &Path, out: &mut HashMap<u64, Vec<Found>>) -> io::Result<()> {
    for entry in fs::read_dir(dir).map_err(|e| annotate(dir, e))? {
        let entry = entry.map_err(|e| annotate(dir, e))?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|e| annotate(&path, e))?;
        if meta.is_dir() {
            collect(&path, out)?;
        } else if meta.is_file() && meta.len() > 0 && !is_temporary(&path) {
            out.entry(meta.len()).or_default().push(Found {
                mtime: meta.modified().map_err(|e| annotate(&path, e))?,
                inode: (meta.dev(), meta.ino()),
                path,
            });
        }
    }
    Ok(())
}

/// A temporary file of garmin-sync (a copy or a link that was interrupted).
fn is_temporary(path: &Path) -> bool {
    path.file_name()
        .map(|name| {
            let name = name.to_string_lossy();
            name.starts_with('.') && name.contains(".garmin-sync.")
        })
        .unwrap_or(false)
}

fn hash(path: &Path) -> io::Result<[u8; 32]> {
    let mut file = File::open(path).map_err(|e| annotate(path, e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| annotate(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

/// Makes `duplicate` a name of `original`: a link beside it, then a rename
/// over it, so the name always has a complete file.
fn link(original: &Path, duplicate: &Path) -> io::Result<()> {
    let dir = duplicate.parent().unwrap_or(Path::new("."));
    let name = duplicate
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{name}.garmin-sync.link"));
    fs::hard_link(original, &tmp).map_err(|e| annotate(&tmp, e))?;
    fs::rename(&tmp, duplicate).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        annotate(duplicate, e)
    })
}

fn annotate(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, TempDir};

    #[test]
    fn duplicates_become_names_of_the_oldest_file() {
        let t = TempDir::new("dedup");
        testutil::write(&t.join("a/x.fit"), b"same", 2_000);
        testutil::write(&t.join("b/y.fit"), b"same", 1_000);
        testutil::write(&t.join("b/w.fit"), b"same", 3_000);
        testutil::write(&t.join("c/z.fit"), b"other", 1_000);
        testutil::write(&t.join("c/e1"), b"", 1_000);
        testutil::write(&t.join("c/e2"), b"", 1_000);

        assert_eq!(dedup(t.path()).unwrap(), 2);
        assert_eq!(testutil::nlink(&t.join("b/y.fit")), 3);
        assert_eq!(testutil::nlink(&t.join("a/x.fit")), 3);
        assert_eq!(fs::read(t.join("a/x.fit")).unwrap(), b"same");
        assert_eq!(testutil::mtime(&t.join("a/x.fit")), testutil::time(1_000));
        assert_eq!(testutil::nlink(&t.join("c/z.fit")), 1);
        assert_eq!(testutil::nlink(&t.join("c/e1")), 1);
        assert!(!t.join("a/.x.fit.garmin-sync.link").exists());

        // Again: the names of one file are not duplicates.
        assert_eq!(dedup(t.path()).unwrap(), 0);
    }

    #[test]
    fn the_same_size_with_an_other_content_stays() {
        let t = TempDir::new("size");
        testutil::write(&t.join("a.fit"), b"aaaa", 1_000);
        testutil::write(&t.join("b.fit"), b"bbbb", 1_000);
        assert_eq!(dedup(t.path()).unwrap(), 0);
        assert_eq!(testutil::nlink(&t.join("a.fit")), 1);
    }

    #[test]
    fn two_groups_of_one_size() {
        let t = TempDir::new("groups");
        testutil::write(&t.join("a1"), b"aaaa", 1_000);
        testutil::write(&t.join("a2"), b"aaaa", 2_000);
        testutil::write(&t.join("b1"), b"bbbb", 2_000);
        testutil::write(&t.join("b2"), b"bbbb", 1_000);
        assert_eq!(dedup(t.path()).unwrap(), 2);
        assert_eq!(fs::read(t.join("a2")).unwrap(), b"aaaa");
        assert_eq!(fs::read(t.join("b1")).unwrap(), b"bbbb");
        assert_eq!(testutil::mtime(&t.join("b1")), testutil::time(1_000));
    }
}
