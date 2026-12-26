//! A device in MTP mode: a FUSE mount with jmtpfs, read only.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use crate::mounts;
use crate::Result;

/// The setuid fusermount of NixOS; else the one in PATH.
const FUSERMOUNT: &str = "/run/wrappers/bin/fusermount";

/// The watch answers MTP some seconds after the connection.
const ATTEMPTS: u32 = 6;
const PAUSE: Duration = Duration::from_secs(2);

/// A mount of this program. Dropped, it unmounts.
pub struct MtpMount {
    path: PathBuf,
    mounted: bool,
}

/// Mounts the device `busnum,devnum` at `mount`.
pub fn mount(busnum: u32, devnum: u32, mount: &Path) -> Result<MtpMount> {
    let mut last = String::new();
    for attempt in 1..=ATTEMPTS {
        let output = Command::new("jmtpfs")
            .arg("-o")
            .arg("ro")
            .arg(format!("-device={busnum},{devnum}"))
            .arg(mount)
            .output()
            .map_err(|e| format!("jmtpfs: {e}"))?;
        if output.status.success() && mounts::is_mount_point(mount)? {
            return Ok(MtpMount {
                path: mount.to_path_buf(),
                mounted: true,
            });
        }
        last = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
        .trim()
        .to_string();
        if attempt < ATTEMPTS {
            thread::sleep(PAUSE);
        }
    }
    Err(format!("jmtpfs could not open the device {busnum},{devnum}: {last}").into())
}

impl MtpMount {
    pub fn unmount(mut self) -> Result<()> {
        self.mounted = false;
        unmount(&self.path)
    }
}

impl Drop for MtpMount {
    fn drop(&mut self) {
        if self.mounted {
            if let Err(error) = unmount(&self.path) {
                log!("{error}");
            }
        }
    }
}

pub fn unmount(mount: &Path) -> Result<()> {
    let program = if Path::new(FUSERMOUNT).exists() {
        FUSERMOUNT
    } else {
        "fusermount"
    };
    let output = Command::new(program)
        .arg("-u")
        .arg(mount)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{program} -u {}: {}",
            mount.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into())
    }
}
