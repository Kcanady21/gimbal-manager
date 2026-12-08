// SPDX-License-Identifier: GPL-3.0-or-later
//! The drives udisks2 sees, as the user (Settings → Drives, M3 DR8), and
//! the few things the page asks of it as the user: unmount a drive opened in
//! Files before it's mounted at start, lock and unlock an encrypted one.
//! Nothing here needs root; udisks asks polkit itself.

use gio::prelude::*;
use gm_core::drives::Part;

const NAME: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const PARTITION_TABLE: &str = "org.freedesktop.UDisks2.PartitionTable";
const LOOP: &str = "org.freedesktop.UDisks2.Loop";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const ENCRYPTED: &str = "org.freedesktop.UDisks2.Encrypted";

async fn system() -> Result<gio::DBusConnection, String> {
    gio::bus_get_future(gio::BusType::System)
        .await
        .map_err(|e| e.to_string())
}

/// A byte string (`ay`) without its trailing NUL.
fn bytes(v: &glib::Variant) -> String {
    let b: Vec<u8> = v.get().unwrap_or_default();
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// An object's interfaces (`a{sa{sv}}`), each with its properties.
struct Ifaces(Vec<(String, glib::Variant)>);

impl Ifaces {
    fn of(v: &glib::Variant) -> Ifaces {
        Ifaces(
            (0..v.n_children())
                .map(|i| {
                    let e = v.child_value(i);
                    (
                        e.child_value(0).str().unwrap_or_default().to_string(),
                        e.child_value(1),
                    )
                })
                .collect(),
        )
    }

    fn get(&self, name: &str) -> Option<glib::VariantDict> {
        self.0
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| glib::VariantDict::new(Some(v)))
    }

    fn has(&self, name: &str) -> bool {
        self.0.iter().any(|(n, _)| n == name)
    }
}

fn prop(props: &glib::VariantDict, name: &str) -> Option<glib::Variant> {
    props.lookup_value(name, None)
}

fn string(props: &glib::VariantDict, name: &str) -> String {
    prop(props, name)
        .and_then(|v| v.str().map(str::to_string))
        .unwrap_or_default()
}

fn object_path(props: &glib::VariantDict, name: &str) -> String {
    prop(props, name)
        .and_then(|v| v.get::<glib::variant::ObjectPath>())
        .map(|p| p.as_str().to_string())
        .filter(|p| p != "/")
        .unwrap_or_default()
}

/// Every block device, in udisks' order of object paths.
pub async fn parts() -> Result<Vec<Part>, String> {
    let bus = system().await?;
    let reply = bus
        .call_future(
            Some(NAME),
            ROOT,
            "org.freedesktop.DBus.ObjectManager",
            "GetManagedObjects",
            None,
            Some(glib::VariantTy::new("(a{oa{sa{sv}}})").expect("type")),
            gio::DBusCallFlags::NONE,
            10_000,
        )
        .await
        .map_err(|e| format!("Couldn't ask udisks about the drives: {e}"))?;
    let objects = reply.child_value(0);
    // Drives first, for their names.
    let mut drives: Vec<(String, String, bool)> = Vec::new();
    for i in 0..objects.n_children() {
        let entry = objects.child_value(i);
        let path = entry.child_value(0).str().unwrap_or_default().to_string();
        let ifaces = Ifaces::of(&entry.child_value(1));
        if let Some(d) = ifaces.get(DRIVE) {
            let name = format!(
                "{} {}",
                string(&d, "Vendor").trim(),
                string(&d, "Model").trim()
            )
            .trim()
            .to_string();
            let removable = prop(&d, "Removable")
                .and_then(|v| v.get::<bool>())
                .unwrap_or(false)
                || prop(&d, "MediaRemovable")
                    .and_then(|v| v.get::<bool>())
                    .unwrap_or(false);
            drives.push((path, name, removable));
        }
    }
    let mut out = Vec::new();
    for i in 0..objects.n_children() {
        let entry = objects.child_value(i);
        let path = entry.child_value(0).str().unwrap_or_default().to_string();
        let ifaces = Ifaces::of(&entry.child_value(1));
        let Some(b) = ifaces.get(BLOCK) else {
            continue;
        };
        let device = prop(&b, "Device").map(|v| bytes(&v)).unwrap_or_default();
        let drive = object_path(&b, "Drive");
        let (drive_name, removable) = drives
            .iter()
            .find(|(p, _, _)| *p == drive)
            .map(|(_, n, r)| (n.clone(), *r))
            .unwrap_or_default();
        let mount_points = ifaces
            .get(FILESYSTEM)
            .and_then(|f| f.lookup_value("MountPoints", None))
            .map(|v| {
                (0..v.n_children())
                    .map(|i| bytes(&v.child_value(i)))
                    .collect()
            })
            .unwrap_or_default();
        let ignore = prop(&b, "HintIgnore")
            .and_then(|v| v.get::<bool>())
            .unwrap_or(false)
            || ifaces.has(LOOP)
            || device.starts_with("/dev/zram")
            || device.starts_with("/dev/loop");
        out.push(Part {
            object: path,
            device,
            uuid: string(&b, "IdUUID"),
            fs_type: string(&b, "IdType"),
            usage: string(&b, "IdUsage"),
            label: string(&b, "IdLabel"),
            size: prop(&b, "Size").and_then(|v| v.get::<u64>()).unwrap_or(0),
            mount_points,
            drive,
            drive_name,
            removable,
            partition_table: ifaces.has(PARTITION_TABLE),
            crypto_backing: object_path(&b, "CryptoBackingDevice"),
            ignore,
        });
    }
    out.sort_by(|a, b| a.object.cmp(&b.object));
    Ok(out)
}

fn no_options() -> glib::Variant {
    glib::VariantDict::new(None).end()
}

async fn call(
    object: &str,
    iface: &str,
    method: &str,
    args: glib::Variant,
) -> Result<glib::Variant, String> {
    let bus = system().await?;
    bus.call_future(
        Some(NAME),
        object,
        iface,
        method,
        Some(&args),
        None,
        gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
        120_000,
    )
    .await
    .map_err(|e| {
        let m = e.message().to_string();
        if m.contains("busy") || m.contains("Busy") {
            "This drive is in use. Close the files and apps using it, then try again.".into()
        } else {
            m
        }
    })
}

/// Unmounts a filesystem opened in Files (`/run/media/…`).
pub async fn unmount(object: &str) -> Result<(), String> {
    call(
        object,
        FILESYSTEM,
        "Unmount",
        glib::Variant::tuple_from_iter([no_options()]),
    )
    .await
    .map(|_| ())
}

/// Locks an unlocked encrypted partition.
pub async fn lock(object: &str) -> Result<(), String> {
    call(
        object,
        ENCRYPTED,
        "Lock",
        glib::Variant::tuple_from_iter([no_options()]),
    )
    .await
    .map(|_| ())
}

/// Unlocks an encrypted partition ("Unlock now", DR9). udisks names it as
/// `/etc/crypttab` does, so the mount at start finds it. The password
/// travels only inside the call.
pub async fn unlock(object: &str, password: &str) -> Result<(), String> {
    call(
        object,
        ENCRYPTED,
        "Unlock",
        glib::Variant::tuple_from_iter([password.to_variant(), no_options()]),
    )
    .await
    .map(|_| ())
    .map_err(|e| {
        if e.contains("passphrase") || e.contains("No key") {
            "That password didn't unlock the drive.".into()
        } else {
            e
        }
    })
}

/// Mounts a filesystem for reading only (M24 ER3: another drive's home
/// folder is looked at, never changed). Returns where it's mounted.
pub async fn mount_read_only(object: &str) -> Result<String, String> {
    let opts = glib::VariantDict::new(None);
    opts.insert_value("options", &"ro".to_variant());
    let reply = call(
        object,
        FILESYSTEM,
        "Mount",
        glib::Variant::tuple_from_iter([opts.end()]),
    )
    .await?;
    Ok(reply
        .try_child_value(0)
        .and_then(|v| v.str().map(str::to_string))
        .unwrap_or_default())
}
