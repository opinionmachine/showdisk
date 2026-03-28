//! Platform-specific enumeration of internal fixed-disk mount points.

use std::path::PathBuf;

#[cfg(target_os = "macos")]
mod darwin;
#[cfg(target_os = "linux")]
mod linux;

pub fn list_internal_mounts() -> anyhow::Result<Vec<PathBuf>> {
    #[cfg(target_os = "macos")]
    {
        darwin::list_internal_mounts()
    }
    #[cfg(target_os = "linux")]
    {
        linux::list_internal_mounts()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        anyhow::bail!("showdisk only supports macOS and Linux")
    }
}
