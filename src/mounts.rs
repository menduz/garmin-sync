//! The mounts of the system, from /proc/self/mountinfo.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

const MOUNTINFO: &str = "/proc/self/mountinfo";

/// The mount point of the block device `source` (/dev/sdb1), if mounted.
pub fn mount_point_of(source: &Path) -> io::Result<Option<PathBuf>> {
    Ok(find_source(&fs::read_to_string(MOUNTINFO)?, source))
}

/// Whether something is mounted at `path`.
pub fn is_mount_point(path: &Path) -> io::Result<bool> {
    Ok(has_mount_point(&fs::read_to_string(MOUNTINFO)?, path))
}

pub fn find_source(mountinfo: &str, source: &Path) -> Option<PathBuf> {
    mounts(mountinfo)
        .find(|mount| mount.source == source)
        .map(|mount| mount.point)
}

pub fn has_mount_point(mountinfo: &str, path: &Path) -> bool {
    mounts(mountinfo).any(|mount| mount.point == path)
}

struct Mount {
    point: PathBuf,
    source: PathBuf,
}

fn mounts(mountinfo: &str) -> impl Iterator<Item = Mount> + '_ {
    mountinfo.lines().filter_map(parse_line)
}

/// A line: `36 35 98:0 /mnt1 /mnt2 rw,noatime master:1 - ext3 /dev/root rw`.
/// The mount point is the fifth field, the source the second after "-".
fn parse_line(line: &str) -> Option<Mount> {
    let fields: Vec<&str> = line.split(' ').collect();
    let point = fields.get(4)?;
    let separator = fields.iter().position(|field| *field == "-")?;
    let source = fields.get(separator + 2)?;
    Some(Mount {
        point: unescape(point),
        source: unescape(source),
    })
}

/// A space, a tab, a newline and a backslash are octal escapes: `\040`.
fn unescape(field: &str) -> PathBuf {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 4 <= bytes.len() {
            if let Some(value) = octal(&bytes[i + 1..i + 4]) {
                out.push(value);
                i += 4;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    PathBuf::from(OsString::from_vec(out))
}

fn octal(digits: &[u8]) -> Option<u8> {
    let mut value: u32 = 0;
    for digit in digits {
        if !(b'0'..=b'7').contains(digit) {
            return None;
        }
        value = value * 8 + u32::from(digit - b'0');
    }
    u8::try_from(value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
36 35 98:0 /mnt1 /mnt2 rw,noatime master:1 - ext3 /dev/root rw,errors=continue
120 36 8:17 / /run/media/usr/GARMIN\\040DISK rw,nosuid,nodev,relatime shared:70 - vfat /dev/sdb1 rw,uid=1000
121 36 0:55 / /run/user/1000/garmin-sync/mtp ro,nosuid,nodev,relatime shared:71 - fuse.jmtpfs jmtpfs ro,user_id=1000
";

    #[test]
    fn the_mount_point_of_a_source() {
        assert_eq!(
            find_source(SAMPLE, Path::new("/dev/sdb1")),
            Some(PathBuf::from("/run/media/usr/GARMIN DISK"))
        );
        assert_eq!(find_source(SAMPLE, Path::new("/dev/sdc1")), None);
    }

    #[test]
    fn a_mount_point() {
        assert!(has_mount_point(
            SAMPLE,
            Path::new("/run/user/1000/garmin-sync/mtp")
        ));
        assert!(!has_mount_point(
            SAMPLE,
            Path::new("/run/user/1000/garmin-sync")
        ));
    }

    #[test]
    fn escapes() {
        assert_eq!(unescape("a\\040b\\134c\\011"), PathBuf::from("a b\\c\t"));
        assert_eq!(unescape("a\\04"), PathBuf::from("a\\04"));
        assert_eq!(unescape("a\\9zz"), PathBuf::from("a\\9zz"));
    }
}
