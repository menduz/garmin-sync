//! The mount of a USB disk through udisks2, on the system bus: as
//! `udisksctl mount`, for this user.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, Value};

use crate::Result;

const SERVICE: &str = "org.freedesktop.UDisks2";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";

/// A mount of this program. Dropped, it unmounts.
pub struct UdisksMount {
    proxy: Proxy<'static>,
    node: PathBuf,
    mounted: bool,
}

/// Mounts the file system of the block device `node` (/dev/sdb1). Gives the
/// mount point.
pub fn mount(node: &Path) -> Result<(PathBuf, UdisksMount)> {
    let name = node
        .file_name()
        .ok_or_else(|| format!("{}: no name", node.display()))?
        .to_string_lossy()
        .into_owned();
    let path = ObjectPath::try_from(format!("/org/freedesktop/UDisks2/block_devices/{name}"))?;
    let connection = Connection::system()?;
    let proxy = Proxy::new(&connection, SERVICE, path, FILESYSTEM)?;
    let point: String = proxy
        .call("Mount", &options())
        .map_err(|e| format!("udisks: mount of {}: {e}", node.display()))?;
    Ok((
        PathBuf::from(point),
        UdisksMount {
            proxy,
            node: node.to_path_buf(),
            mounted: true,
        },
    ))
}

fn options() -> HashMap<&'static str, Value<'static>> {
    HashMap::new()
}

impl UdisksMount {
    pub fn unmount(mut self) -> Result<()> {
        self.mounted = false;
        self.call_unmount()
    }

    fn call_unmount(&self) -> Result<()> {
        self.proxy
            .call::<_, _, ()>("Unmount", &options())
            .map_err(|e| format!("udisks: unmount of {}: {e}", self.node.display()))?;
        Ok(())
    }
}

impl Drop for UdisksMount {
    fn drop(&mut self) {
        if self.mounted {
            if let Err(error) = self.call_unmount() {
                log!("{error}");
            }
        }
    }
}
