// SPDX-License-Identifier: GPL-3.0-or-later
//! What the screener says about `.deb` files, from a terminal: reads them,
//! never installs or runs anything.
//!
//!     cargo run --example gm-screen-deb -- FILE.deb…

use gm_core::screen::{Input, Known, check};
use gm_core::setuid::Verdict;
use std::path::PathBuf;

fn main() {
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let (mut helpers, mut matched) = (0, 0);
    let jobs: Vec<_> = files
        .into_iter()
        .map(|f| std::thread::spawn(move || (gm_system::inspect_deb(&f, "dpkg-deb"), f)))
        .collect();
    for j in jobs {
        let (read, file) = j.join().expect("reading a .deb");
        println!("{}", file.file_name().unwrap_or_default().to_string_lossy());
        let p = match read {
            Ok(p) => p,
            Err(e) => {
                println!("  {e}");
                continue;
            }
        };
        for f in &p.setuid {
            helpers += usize::from(f.verdict != Verdict::Other);
            matched += usize::from(matches!(f.verdict, Verdict::Verified(_)));
            println!("  setuid: {:?} {}", f.verdict, f.path);
            for e in &f.evidence {
                println!("      {e}");
            }
        }
        let input = Input::from_deb(
            &p.control.package,
            None,
            &p.files,
            &p.setgid,
            &p.setuid,
            &p.script_text,
        );
        for l in gm_core::terminal::screened_lines(&check(&input, &Known::default())) {
            println!("  {l}");
        }
    }
    println!("{matched} of {helpers} sandbox helpers match a known Electron release");
}
