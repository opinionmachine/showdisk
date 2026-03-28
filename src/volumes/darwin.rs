//! macOS: use `mount` + `diskutil info -plist` to keep internal fixed volumes only.

use anyhow::Context;
use plist::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

const MOUNT: &str = "/sbin/mount";
const DISKUTIL: &str = "/usr/sbin/diskutil";

/// Small APFS helper volumes (not user data) — skip noisy charts.
const SKIP_BASENAMES: &[&str] = &[
    "VM",
    "Preboot",
    "Update",
    "xarts",
    "iSCPreboot",
    "Hardware",
    "iSCRecovery",
    "recovery",
    "misc",
];

pub fn list_internal_mounts() -> anyhow::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for mount in parse_mount_table()? {
        if skip_by_path(&mount) {
            continue;
        }
        if is_internal_fixed_volume(&mount)? {
            out.push(mount);
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

fn skip_by_path(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if path.starts_with("/System/Volumes/") && SKIP_BASENAMES.contains(&name) {
        return true;
    }
    false
}

fn parse_mount_table() -> anyhow::Result<Vec<PathBuf>> {
    let output = Command::new(MOUNT)
        .output()
        .context("mount")?;
    if !output.status.success() {
        anyhow::bail!("mount failed: {}", String::from_utf8_lossy(&output.stderr));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut mounts = Vec::new();
    for line in text.lines() {
        let Some(on) = line.find(" on ") else {
            continue;
        };
        let rest = &line[on + 4..];
        let Some(paren) = rest.find(" (") else {
            continue;
        };
        let device = line[..on].trim();
        if !device.starts_with("/dev/") {
            continue;
        }
        if device.contains("map ") || device.contains("devfs") {
            continue;
        }
        let path = rest[..paren].trim();
        if path.is_empty() {
            continue;
        }
        mounts.push(PathBuf::from(path));
    }
    Ok(mounts)
}

fn is_internal_fixed_volume(mount: &Path) -> anyhow::Result<bool> {
    let output = Command::new(DISKUTIL)
        .args(["info", "-plist"])
        .arg(mount)
        .output()
        .context("diskutil info")?;
    if !output.status.success() {
        return Ok(false);
    }
    let v: Value = plist::from_bytes(&output.stdout).context("diskutil plist")?;
    let dict = match v.as_dictionary() {
        Some(d) => d,
        None => return Ok(false),
    };

    if dict.get("DiskImage").and_then(Value::as_boolean) == Some(true) {
        return Ok(false);
    }
    if dict.get("RemovableMedia").and_then(Value::as_boolean) == Some(true) {
        return Ok(false);
    }
    if dict.get("Internal").and_then(Value::as_boolean) == Some(false) {
        return Ok(false);
    }
    if dict.get("Ejectable").and_then(Value::as_boolean) == Some(true) {
        return Ok(false);
    }
    if dict.get("OpticalMediaType").is_some() {
        return Ok(false);
    }
    if dict.get("VirtualOrPhysical").and_then(|v| v.as_string()) == Some("Virtual") {
        return Ok(false);
    }
    if protocol_is_usb(dict) {
        return Ok(false);
    }
    if dict.get("Content").and_then(|v| v.as_string()) == Some("CD-ROM") {
        return Ok(false);
    }

    Ok(true)
}

fn protocol_is_usb(dict: &plist::Dictionary) -> bool {
    for key in ["BusProtocol", "Protocol", "DeviceProtocol"] {
        if let Some(Value::String(s)) = dict.get(key) {
            if s.to_ascii_uppercase().contains("USB") {
                return true;
            }
        }
    }
    false
}
