//! statvfs totals, `du` for root-level dirs, mount-point filtering.

use anyhow::Context;
use indicatif::{ProgressBar, ProgressStyle};
use nix::sys::statvfs::statvfs;
use std::collections::HashMap;
use std::fs;
use std::io::IsTerminal;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct VolumeUsage {
    pub mount: PathBuf,
    pub total: u64,
    pub free: u64,
    /// Named directory wedges (same filesystem only; nested mounts excluded).
    pub dirs: Vec<(String, u64)>,
    /// Used space not covered by named dirs + free (metadata, root files, etc.).
    pub other_used: u64,
}

pub fn measure_volume(mount: &Path) -> anyhow::Result<VolumeUsage> {
    let sv = statvfs(mount).with_context(|| format!("statvfs {:?}", mount))?;
    let fr = sv.fragment_size() as u64;
    let total = sv.blocks() as u64 * fr;
    let free = sv.blocks_available() as u64 * fr;

    let parent_dev = fs::metadata(mount)
        .with_context(|| format!("metadata {:?}", mount))?
        .dev();

    let raw_du = run_du(mount)?;
    let mut dirs: Vec<(String, u64)> = Vec::new();
    for (rel, bytes) in raw_du {
        if rel == "." || rel == ".." {
            continue;
        }
        let child = mount.join(&rel);
        if is_nested_mount(mount, parent_dev, &child)? {
            continue;
        }
        dirs.push((rel, bytes));
    }

    dirs.sort_by(|a, b| b.1.cmp(&a.1));

    let sum_dirs: u64 = dirs.iter().map(|(_, b)| *b).sum();
    let used_reported = total.saturating_sub(free);
    let other_used = used_reported.saturating_sub(sum_dirs);

    Ok(VolumeUsage {
        mount: mount.to_path_buf(),
        total,
        free,
        dirs,
        other_used,
    })
}

fn is_nested_mount(_root: &Path, root_dev: u64, child: &Path) -> anyhow::Result<bool> {
    let meta = match fs::metadata(child) {
        Ok(m) => m,
        Err(_) => return Ok(true),
    };
    if !meta.is_dir() {
        return Ok(true);
    }
    Ok(meta.dev() != root_dev)
}

fn run_du(mount: &Path) -> anyhow::Result<HashMap<String, u64>> {
    let mount_owned = mount.to_path_buf();
    let mount_display = mount_owned.to_string_lossy().to_string();

    let pb = if std::io::stderr().is_terminal() {
        let pb = ProgressBar::new_spinner();
        pb.set_style(
            ProgressStyle::with_template("{spinner:.cyan} {wide_msg}")
                .unwrap()
                .tick_strings(&["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"]),
        );
        pb.enable_steady_tick(Duration::from_millis(80));
        pb.set_message(format!("Measuring {} with du…", mount_owned.display()));
        pb
    } else {
        ProgressBar::hidden()
    };

    let handle = std::thread::spawn(move || {
        let mut cmd = std::process::Command::new("du");
        #[cfg(target_os = "macos")]
        {
            cmd.args(["-d", "1", "-x", "-k"]);
        }
        #[cfg(target_os = "linux")]
        {
            cmd.args(["--max-depth=1", "-x", "-k"]);
        }
        cmd.arg(&mount_owned);
        cmd.output()
            .with_context(|| format!("du {:?}", mount_owned))
    });

    while !handle.is_finished() {
        std::thread::sleep(Duration::from_millis(50));
    }
    pb.finish_and_clear();

    let out = handle
        .join()
        .map_err(|_| anyhow::anyhow!("du thread panicked"))??;

    let stderr_lossy = String::from_utf8_lossy(&out.stderr);
    if !stderr_lossy.trim().is_empty() {
        let n = stderr_lossy.lines().filter(|l| !l.trim().is_empty()).count();
        eprintln!(
            "showdisk: du could not read {} path(s) (often permission denied). \
             Re-run with sudo for complete folder totals.",
            n.max(1)
        );
    }

    let stdout_empty = out.stdout.is_empty();
    if !out.status.success() && stdout_empty {
        anyhow::bail!(
            "du failed for {:?}: {}",
            mount,
            truncate_error_message(&stderr_lossy, 2048)
        );
    }

    if !out.status.success() && !stdout_empty {
        eprintln!(
            "showdisk: du exited with status {} — using partial results.",
            out.status.code().unwrap_or(-1)
        );
    }

    let text = String::from_utf8_lossy(&out.stdout);
    Ok(parse_du_stdout(&mount_display, &text))
}

fn truncate_error_message(s: &str, max: usize) -> String {
    let t = s.trim();
    if t.len() <= max {
        return t.to_string();
    }
    format!(
        "{}… ({} more bytes in du stderr; sudo often fixes this)",
        &t[..max],
        t.len() - max
    )
}

fn parse_du_stdout(mount_display: &str, stdout: &str) -> HashMap<String, u64> {
    let mut map = HashMap::new();
    for line in stdout.lines() {
        let Some((size_s, path_s)) = line.split_once('\t') else {
            continue;
        };
        let size_s = size_s.trim();
        let path_s = path_s.trim();
        let kb: u64 = size_s.parse().unwrap_or(0);
        let bytes = kb.saturating_mul(1024);
        if path_s == mount_display || path_s == "." {
            continue;
        }
        let name = path_s
            .strip_prefix(mount_display)
            .unwrap_or(path_s)
            .trim_start_matches('/')
            .to_string();
        if name.is_empty() {
            continue;
        }
        map.insert(name, bytes);
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_du_bsd_sample() {
        let s = "1024000\t/\n2048000\t/usr\n";
        let m = parse_du_stdout("/", s);
        assert_eq!(m.get("usr"), Some(&(2048000u64 * 1024)));
    }
}
