//! statvfs totals, in-process depth-1 scan (same-fs, inode-aware), mount-point filtering.

use anyhow::Context;
use indicatif::{ProgressBar, ProgressStyle};
use nix::sys::statvfs::statvfs;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::IsTerminal;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use walkdir::WalkDir;

use rayon::prelude::*;
use rayon::ThreadPoolBuilder;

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

    let (_, raw_du) = scan_depth1(mount, parent_dev)?;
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

/// Immediate children of `dir` on the same filesystem only (`du -d 1 -x`), for a relative-use pie.
/// `total` is the size of `dir` itself; `free` is always 0; `other_used` is files/slack directly under `dir`.
pub fn measure_directory(dir: &Path) -> anyhow::Result<VolumeUsage> {
    let dir = fs::canonicalize(dir).with_context(|| format!("canonicalize {:?}", dir))?;
    if !dir.is_dir() {
        anyhow::bail!("not a directory: {:?}", dir);
    }

    let parent_dev = fs::metadata(&dir)
        .with_context(|| format!("metadata {:?}", dir))?
        .dev();

    let (root_bytes, raw_du) = scan_depth1(&dir, parent_dev)?;
    let total = root_bytes;

    let mut dirs: Vec<(String, u64)> = Vec::new();
    for (rel, bytes) in raw_du {
        if rel == "." || rel == ".." {
            continue;
        }
        let child = dir.join(&rel);
        if is_nested_mount(&dir, parent_dev, &child)? {
            continue;
        }
        dirs.push((rel, bytes));
    }
    dirs.sort_by(|a, b| b.1.cmp(&a.1));

    let sum_children: u64 = dirs.iter().map(|(_, b)| *b).sum();
    let other_used = total.saturating_sub(sum_children);

    Ok(VolumeUsage {
        mount: dir,
        total,
        free: 0,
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

/// One pass over `mount`, staying on `root_dev` (like `du -x`), bucketing bytes by top-level name.
/// Uses `st_blocks * 512` (POSIX) and skips additional hard links to the same inode, similar to macOS `du`.
fn scan_depth1(mount: &Path, root_dev: u64) -> anyhow::Result<(u64, HashMap<String, u64>)> {
    let mount_owned = mount.to_path_buf();

    let pb = if std::io::stderr().is_terminal() {
        let pb = ProgressBar::new_spinner();
        pb.set_style(
            ProgressStyle::with_template("{spinner:.cyan} {wide_msg}")
                .unwrap()
                .tick_strings(&["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"]),
        );
        pb.enable_steady_tick(Duration::from_millis(80));
        pb.set_message(format!(
            "Scanning {} (parallel, {} workers, same-fs)…",
            mount_owned.display(),
            parallel_worker_count()
        ));
        pb
    } else {
        ProgressBar::hidden()
    };

    let m = mount_owned.clone();
    let rd = root_dev;
    let handle = std::thread::spawn(move || scan_depth1_inner(&m, rd));

    while !handle.is_finished() {
        std::thread::sleep(Duration::from_millis(50));
    }
    pb.finish_and_clear();

    handle
        .join()
        .map_err(|_| anyhow::anyhow!("scan thread panicked"))?
}

fn parallel_worker_count() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .max(1)
}

fn disk_usage_bytes(meta: &fs::Metadata) -> u64 {
    meta.blocks().saturating_mul(512)
}

/// Count bytes for this inode; returns 0 for a non-directory hard link already seen (macOS `du`-style).
fn inode_bytes_shared(meta: &fs::Metadata, seen_inodes: &Mutex<HashSet<(u64, u64)>>) -> u64 {
    if meta.is_dir() {
        return disk_usage_bytes(meta);
    }
    let key = (meta.dev(), meta.ino());
    let mut g = seen_inodes.lock().unwrap();
    if !g.insert(key) {
        return 0;
    }
    disk_usage_bytes(meta)
}

/// Sum disk usage under `root` (including `root`), staying on `root_dev`; shared inode set for hard links.
fn subtree_disk_usage(
    root: &Path,
    root_dev: u64,
    seen_inodes: &Mutex<HashSet<(u64, u64)>>,
) -> anyhow::Result<u64> {
    let mut total: u64 = 0;
    let walker = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            let Ok(m) = fs::symlink_metadata(e.path()) else {
                return false;
            };
            if m.is_dir() {
                m.dev() == root_dev
            } else {
                true
            }
        });

    for entry in walker.filter_map(|e| e.ok()) {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(path) else {
            continue;
        };
        let bytes = inode_bytes_shared(&meta, seen_inodes);
        total = total.saturating_add(bytes);
    }

    Ok(total)
}

fn scan_depth1_inner(mount: &Path, root_dev: u64) -> anyhow::Result<(u64, HashMap<String, u64>)> {
    let threads = parallel_worker_count();
    let pool = ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .map_err(|e| anyhow::anyhow!("rayon thread pool: {}", e))?;

    let root_meta = fs::symlink_metadata(mount).with_context(|| format!("metadata {:?}", mount))?;
    let mut total = disk_usage_bytes(&root_meta);

    let mut tasks: Vec<(String, PathBuf)> = Vec::new();
    for e in fs::read_dir(mount).with_context(|| format!("read_dir {:?}", mount))? {
        let e = e?;
        let name = e.file_name().to_string_lossy().to_string();
        if name == "." || name == ".." {
            continue;
        }
        let child_path = mount.join(&name);
        let meta = match fs::metadata(&child_path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.is_dir() && is_nested_mount(mount, root_dev, &child_path)? {
            continue;
        }
        tasks.push((name, child_path));
    }

    let seen = Arc::new(Mutex::new(HashSet::new()));

    let results: Vec<anyhow::Result<(String, u64)>> = pool.install(|| {
        tasks
            .into_par_iter()
            .map(|(name, path)| -> anyhow::Result<(String, u64)> {
                let bytes = subtree_disk_usage(&path, root_dev, seen.as_ref())
                    .with_context(|| format!("scan {:?}", path))?;
                Ok((name, bytes))
            })
            .collect()
    });

    let mut buckets = HashMap::new();
    for r in results {
        let (name, bytes) = r?;
        buckets.insert(name, bytes);
        total = total.saturating_add(bytes);
    }

    Ok((total, buckets))
}

#[cfg(test)]
fn path_key(p: &str) -> String {
    let p = p.trim();
    if p == "/" {
        "/".to_string()
    } else {
        p.trim_end_matches('/').to_string()
    }
}

/// Reference parser for tests (historical `du` output).
#[cfg(test)]
fn parse_du_depth1(mount_display: &str, stdout: &str) -> (u64, HashMap<String, u64>) {
    let root_key = path_key(mount_display);
    let mut root_bytes: u64 = 0;
    let mut map = HashMap::new();
    for line in stdout.lines() {
        let Some((size_s, path_s)) = line.split_once('\t') else {
            continue;
        };
        let size_s = size_s.trim();
        let path_s = path_s.trim();
        let kb: u64 = size_s.parse().unwrap_or(0);
        let bytes = kb.saturating_mul(1024);
        if path_key(path_s) == root_key {
            root_bytes = bytes;
            continue;
        }
        if path_s == "." {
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
    (root_bytes, map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_du_bsd_sample() {
        let s = "1024000\t/\n2048000\t/usr\n";
        let m = parse_du_depth1("/", s).1;
        assert_eq!(m.get("usr"), Some(&(2048000u64 * 1024)));
    }

    #[test]
    fn parse_du_depth1_root_and_children() {
        let s = "300000\t/tmp/big\n100000\t/tmp/big/a\n200000\t/tmp/big/b\n";
        let (root, m) = parse_du_depth1("/tmp/big", s);
        assert_eq!(root, 300000u64 * 1024);
        assert_eq!(m.get("a"), Some(&(100000u64 * 1024)));
        assert_eq!(m.get("b"), Some(&(200000u64 * 1024)));
    }
}
