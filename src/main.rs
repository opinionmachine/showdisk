//! showdisk — per-volume disk usage pie charts as sixel graphics.

use anyhow::Result;
use clap::Parser;
use std::path::PathBuf;

mod chart;
mod sizes;
mod volumes;

#[derive(Parser, Debug)]
#[command(name = "showdisk", about = "Disk usage pie charts (sixel) for internal volumes")]
struct Cli {
    #[arg(short = 's', long, default_value_t = 360)]
    size: u32,

    /// Only chart this mount point (skips discovery).
    #[arg(long)]
    mount: Option<PathBuf>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let mounts = if let Some(ref m) = cli.mount {
        vec![m.clone()]
    } else {
        volumes::list_internal_mounts()?
    };
    if mounts.is_empty() {
        anyhow::bail!("no internal volumes found");
    }
    for m in mounts {
        let usage = match sizes::measure_volume(&m) {
            Ok(u) => u,
            Err(e) => {
                eprintln!("skip {}: {:#}", m.display(), e);
                continue;
            }
        };
        let colors = chart::hsl_slice_colors(usage.dirs.len());
        let slices: Vec<chart::Slice> = usage
            .dirs
            .iter()
            .enumerate()
            .map(|(i, (name, bytes))| chart::Slice {
                label: name.clone(),
                bytes: *bytes,
                color: colors[i],
            })
            .collect();
        let title = format!(
            "{}  (total {})",
            usage.mount.display(),
            chart::format_bytes(usage.total)
        );
        let out = chart::render_chart(
            &title,
            usage.total,
            usage.free,
            slices,
            usage.other_used,
            cli.size,
        )?;
        println!("{}", out);
        println!();
    }
    Ok(())
}
