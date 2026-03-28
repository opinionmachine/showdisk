//! Linux: `lsblk -J` to find block-backed mounts; drop USB, optical, loop, pseudo.

use anyhow::Context;
use serde::Deserialize;
use std::path::PathBuf;
use std::process::Command;

#[derive(Debug, Deserialize)]
struct LsblkRoot {
    blockdevices: Vec<BlockDev>,
}

#[derive(Debug, Deserialize)]
struct BlockDev {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    mountpoint: Option<String>,
    #[serde(default)]
    rm: bool,
    tran: Option<String>,
    #[serde(default)]
    children: Vec<BlockDev>,
}

pub fn list_internal_mounts() -> anyhow::Result<Vec<PathBuf>> {
    let output = Command::new("/usr/bin/lsblk")
        .args([
            "-J",
            "-b",
            "-o",
            "NAME,TYPE,SIZE,MOUNTPOINT,RM,TRAN,RO",
        ])
        .output()
        .context("lsblk")?;
    if !output.status.success() {
        anyhow::bail!(
            "lsblk failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let root: LsblkRoot = serde_json::from_slice(&output.stdout).context("lsblk json")?;
    let mut mounts = Vec::new();
    for dev in root.blockdevices {
        walk(&dev, &mut mounts);
    }
    mounts.sort();
    mounts.dedup();
    Ok(mounts)
}

fn walk(dev: &BlockDev, out: &mut Vec<PathBuf>) {
    if let Some(ref mp) = dev.mountpoint {
        if want(dev) {
            out.push(PathBuf::from(mp));
        }
    }
    for ch in &dev.children {
        walk(ch, out);
    }
}

fn want(dev: &BlockDev) -> bool {
    let k = dev.kind.as_str();
    if matches!(k, "rom") {
        return false;
    }
    if k == "loop" {
        return false;
    }
    if dev.rm {
        return false;
    }
    if matches!(dev.tran.as_deref(), Some("usb")) {
        return false;
    }
    dev.mountpoint.is_some()
}
