//! The Garmin devices on USB, from sysfs.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const USB_DEVICES: &str = "/sys/bus/usb/devices";

/// The USB vendor ID of Garmin.
pub const GARMIN: &str = "091e";

/// The interface class of mass storage: the device is a USB disk. MTP is
/// class 06 (still image) or vendor specific.
const MASS_STORAGE: &str = "08";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsbDevice {
    /// The directory of the device in sysfs.
    pub path: PathBuf,
    /// Its name in sysfs: the bus and the port, "1-3".
    pub name: String,
    pub product: String,
    pub busnum: u32,
    pub devnum: u32,
    pub mass_storage: bool,
}

/// The Garmin devices in `devices` (/sys/bus/usb/devices), in the order of
/// their names.
pub fn garmin_devices(devices: &Path) -> io::Result<Vec<UsbDevice>> {
    let mut found = Vec::new();
    for path in sorted_children(devices)? {
        if read(&path.join("idVendor")).as_deref() != Some(GARMIN) {
            continue;
        }
        let name = file_name(&path);
        let busnum = number(&path, "busnum")?;
        let devnum = number(&path, "devnum")?;
        let product = read(&path.join("product")).unwrap_or_else(|| "Garmin".to_string());
        let mass_storage = interfaces(&path, &name)?.iter().any(|interface| {
            read(&interface.join("bInterfaceClass")).as_deref() == Some(MASS_STORAGE)
        });
        found.push(UsbDevice {
            path,
            name,
            product,
            busnum,
            devnum,
            mass_storage,
        });
    }
    Ok(found)
}

fn number(device: &Path, file: &str) -> io::Result<u32> {
    read(&device.join(file))
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: no {file}", device.display()),
            )
        })
}

/// The interfaces of a device: its children "<name>:<configuration>.<n>".
fn interfaces(device: &Path, name: &str) -> io::Result<Vec<PathBuf>> {
    let prefix = format!("{name}:");
    Ok(sorted_children(device)?
        .into_iter()
        .filter(|path| file_name(path).starts_with(&prefix))
        .collect())
}

/// The disk of a device in mass storage mode: its first partition, or the
/// disk when it has no partition table. None while usb-storage has not
/// found the disk. The path in sysfs:
/// `<interface>/host*/target*/<lun>/block/<disk>/<partition>`.
pub fn block_device(device: &UsbDevice) -> Option<PathBuf> {
    let disk = interfaces(&device.path, &device.name)
        .ok()?
        .into_iter()
        .flat_map(|interface| children_with_prefix(&interface, "host"))
        .flat_map(|host| children_with_prefix(&host, "target"))
        .flat_map(|target| sorted_children(&target).unwrap_or_default())
        .flat_map(|lun| sorted_children(&lun.join("block")).unwrap_or_default())
        .next()?;
    let disk_name = file_name(&disk);
    let partitions = children_with_prefix(&disk, &disk_name);
    let node = partitions
        .first()
        .map(|p| file_name(p))
        .unwrap_or(disk_name);
    Some(Path::new("/dev").join(node))
}

fn children_with_prefix(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    sorted_children(dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|path| file_name(path).starts_with(prefix))
        .collect()
}

fn sorted_children(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut children: Vec<PathBuf> = fs::read_dir(dir)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<_>>()?;
    children.sort();
    Ok(children)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The text of an attribute, without the newline. None without the file.
fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn attribute(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("{text}\n")).unwrap();
    }

    fn device(
        root: &Path,
        name: &str,
        vendor: &str,
        product: &str,
        bus: u32,
        dev: u32,
        class: &str,
    ) -> PathBuf {
        let path = root.join(name);
        attribute(&path.join("idVendor"), vendor);
        attribute(&path.join("product"), product);
        attribute(&path.join("busnum"), &bus.to_string());
        attribute(&path.join("devnum"), &dev.to_string());
        attribute(&path.join(format!("{name}:1.0/bInterfaceClass")), class);
        path
    }

    #[test]
    fn finds_the_garmin_devices_and_their_mode() {
        let t = TempDir::new("sysfs");
        device(t.path(), "1-3", "091e", "fenix 7", 1, 5, "06");
        device(t.path(), "1-4", "046d", "USB Receiver", 1, 6, "03");
        let disk = device(t.path(), "2-1", "091e", "fenix 5", 2, 7, "08");
        fs::create_dir_all(disk.join("2-1:1.0/host4/target4:0:0/4:0:0:0/block/sdb/sdb1")).unwrap();
        attribute(
            &disk.join("2-1:1.0/host4/target4:0:0/4:0:0:0/block/sdb/size"),
            "1024",
        );
        // A device with no interface yet, and the directory usb1 of a bus.
        attribute(&t.join("usb1/idVendor"), "1d6b");

        let found = garmin_devices(t.path()).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "1-3");
        assert_eq!(found[0].product, "fenix 7");
        assert_eq!((found[0].busnum, found[0].devnum), (1, 5));
        assert!(!found[0].mass_storage);
        assert_eq!(found[1].name, "2-1");
        assert!(found[1].mass_storage);

        assert_eq!(block_device(&found[1]), Some(PathBuf::from("/dev/sdb1")));
        assert_eq!(block_device(&found[0]), None);
    }

    #[test]
    fn a_disk_without_a_partition_table() {
        let t = TempDir::new("superfloppy");
        let disk = device(t.path(), "3-2", "091e", "fenix 3", 3, 2, "08");
        fs::create_dir_all(disk.join("3-2:1.0/host5/target5:0:0/5:0:0:0/block/sdc")).unwrap();
        let found = garmin_devices(t.path()).unwrap();
        assert_eq!(block_device(&found[0]), Some(PathBuf::from("/dev/sdc")));
    }

    #[test]
    fn a_disk_that_has_not_appeared() {
        let t = TempDir::new("nodisk");
        let disk = device(t.path(), "3-2", "091e", "fenix 3", 3, 2, "08");
        fs::create_dir_all(disk.join("3-2:1.0/host5")).unwrap();
        let found = garmin_devices(t.path()).unwrap();
        assert_eq!(block_device(&found[0]), None);
    }

    #[test]
    fn a_device_without_a_product() {
        let t = TempDir::new("noproduct");
        let path = t.join("1-1");
        attribute(&path.join("idVendor"), "091e");
        attribute(&path.join("busnum"), "1");
        attribute(&path.join("devnum"), "9");
        let found = garmin_devices(t.path()).unwrap();
        assert_eq!(found[0].product, "Garmin");
        assert!(!found[0].mass_storage);
    }
}
