// SPDX-License-Identifier: GPL-3.0-or-later
//! `gm-drives`: what Settings → Drives would list (M3), read from udisks2
//! as the user. Read-only; not shipped.
//!
//! gm-drives          the page's groups
//! gm-drives --all    every block device udisks reports

use std::process::ExitCode;

use gm_core::drives;

fn main() -> ExitCode {
    let all_flag = std::env::args().any(|a| a == "--all");
    let ctx = glib::MainContext::new();
    let parts = ctx
        .with_thread_default(|| ctx.block_on(gm_system::udisks::parts()))
        .unwrap_or_else(|_| Err("couldn't start".into()));
    let parts = match parts {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    if all_flag {
        for p in &parts {
            println!(
                "{} {} {} {:?} usage={} uuid={} label={:?} mounts={:?} drive={:?} removable={} table={} backing={} ignore={} system={}",
                p.object,
                p.device,
                p.fs_type,
                drives::size_label(p.size),
                p.usage,
                p.uuid,
                p.label,
                p.mount_points,
                p.drive_name,
                p.removable,
                p.partition_table,
                p.crypto_backing,
                p.ignore,
                drives::is_system(p, &parts)
            );
        }
        return ExitCode::SUCCESS;
    }
    for (disk, list) in drives::listed(&parts) {
        println!("{disk}");
        for p in list {
            println!(
                "  {} ({}, {}) {:?} {:?}",
                drives::title(&p),
                drives::size_label(p.size),
                drives::fs_words(&p.fs_type),
                drives::kind(&p),
                p.mount_points
            );
        }
    }
    ExitCode::SUCCESS
}
