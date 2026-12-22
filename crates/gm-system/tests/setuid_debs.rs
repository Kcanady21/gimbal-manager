// SPDX-License-Identifier: GPL-3.0-or-later
//! Small `.deb`s built here and read the way the preview reads them: which
//! setuid files are Electron's sandbox helper, and which are a warning.
//! The "programs" are a few bytes that only start like one; nothing in a
//! package is ever run.

use gm_core::screen::{Input, Known, Label, Level, Screened, check};
use gm_core::setuid::{Table, Verdict};
use sha2::{Digest, Sha256};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

const ELF: &[u8] = b"\x7fELF a stand-in for the sandbox helper\n";

struct Deb {
    root: PathBuf,
    folder: String,
}

fn mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

impl Deb {
    /// An Electron app in `folder` (`opt/App`), its helper at 755.
    fn app(name: &str, folder: &str) -> Deb {
        let root = std::env::temp_dir().join(format!("gm-setuid-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let d = Deb {
            root,
            folder: folder.into(),
        };
        std::fs::create_dir_all(d.root.join("DEBIAN")).unwrap();
        for f in ["icudtl.dat", "chrome_100_percent.pak", "resources/app.asar"] {
            d.file(&format!("{folder}/{f}"), b"x", 0o644);
        }
        d.file(&d.helper(), ELF, 0o755);
        d
    }

    fn helper(&self) -> String {
        format!("{}/chrome-sandbox", self.folder)
    }

    fn file(&self, path: &str, text: &[u8], bits: u32) {
        let p = self.root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        mode(&p, bits);
    }

    fn script(&self, name: &str, text: &str) {
        self.file(
            &format!("DEBIAN/{name}"),
            format!("#!/bin/bash\n{text}\n").as_bytes(),
            0o755,
        );
    }

    fn build(&self) -> PathBuf {
        self.file(
            "DEBIAN/control",
            b"Package: demo\nVersion: 1.0\nArchitecture: amd64\nMaintainer: X <x@example.com>\nDescription: x\n",
            0o644,
        );
        // Whatever the umask was.
        let mut todo = vec![self.root.clone()];
        while let Some(d) = todo.pop() {
            mode(&d, 0o755);
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                if e.file_type().unwrap().is_dir() {
                    todo.push(e.path());
                }
            }
        }
        let deb = self.root.with_extension("deb");
        let out = Command::new("dpkg-deb")
            .args(["-Znone", "--root-owner-group", "--build"])
            .arg(&self.root)
            .arg(&deb)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        deb
    }

    fn screened(&self, table: &Table) -> (Vec<(String, Verdict)>, Screened) {
        let deb = self.build();
        let p = gm_system::inspect_deb_with(&deb, "dpkg-deb", table).unwrap();
        std::fs::remove_file(&deb).unwrap();
        let input = Input::from_deb("demo", None, &p.files, &p.setgid, &p.setuid, &p.script_text);
        let found = p.setuid.into_iter().map(|f| (f.path, f.verdict)).collect();
        (found, check(&input, &Known::default()))
    }
}

impl Drop for Deb {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A table for these tests only: the stand-in as Electron 40.1.0's.
fn table() -> Table {
    let sha: String = Sha256::digest(ELF)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Table::parse(&format!(
        r#"{{"schema":1,"binaries":[{{"sha256":"{sha}","arch":"x64","versions":["40.1.0"]}}]}}"#
    ))
}

fn assert_verified(d: &Deb) {
    let (found, s) = d.screened(&table());
    assert_eq!(
        found,
        [(
            format!("/{}", d.helper()),
            Verdict::Verified(vec!["40.1.0".into()])
        )]
    );
    assert_eq!((s.label, s.reasons.len()), (Label::Unknown, 0), "{s:?}");
    assert_eq!((s.notes.len(), s.notes[0].level), (1, Level::Info));
    assert_eq!(
        s.notes[0].text,
        "Standard Electron sandbox helper (matches Electron 40.1.0)."
    );
}

fn assert_unverified(d: &Deb, table: &Table) {
    let (_, s) = d.screened(table);
    assert_eq!((s.label, s.reasons.len()), (Label::Unknown, 0), "{s:?}");
    assert_eq!((s.notes.len(), s.notes[0].level), (1, Level::Notice));
    assert_eq!(
        s.notes[0].text,
        format!(
            "Looks like Electron's sandbox helper, but the file doesn't match a known Electron release. It starts with root privileges: /{}",
            d.helper()
        )
    );
}

fn warning(path: &str) -> String {
    format!("Installs a program that starts with root privileges no matter who runs it: {path}")
}

fn assert_warning(d: &Deb, path: &str) {
    let (_, s) = d.screened(&table());
    assert_eq!((s.label, s.notes.len()), (Label::Warning, 0), "{s:?}");
    let texts: Vec<&str> = s.reasons.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, [warning(path)]);
}

const CHMOD: &str = "chmod 4755 '/opt/Vibe/chrome-sandbox' || true";

#[test]
fn electron_builders_chmod_is_verified() {
    let d = Deb::app("builder", "opt/Vibe");
    d.script("postinst", CHMOD);
    assert_verified(&d);
}

#[test]
fn electron_builders_namespace_test_is_one_verified_finding() {
    let d = Deb::app("unshare", "opt/Vibe");
    d.script(
        "postinst",
        &format!(
            "if ! {{ [[ -L /proc/self/ns/user ]] && unshare --user true; }}; then\n    # Only without user namespaces:\n    {CHMOD}\nelse\n    chmod 0755 '/opt/Vibe/chrome-sandbox' || true\nfi"
        ),
    );
    assert_verified(&d);
}

#[test]
fn electron_forges_mode_in_the_package_is_verified() {
    let d = Deb::app("forge", "usr/lib/vibe");
    mode(&d.root.join(d.helper()), 0o4755);
    assert_verified(&d);
    // And with a script that says it again.
    d.script("postinst", "chmod 4755 /usr/lib/vibe/chrome-sandbox");
    assert_verified(&d);
}

#[test]
fn a_space_in_the_path_is_fine() {
    let d = Deb::app("space", "opt/My Vibe App");
    d.script(
        "postinst",
        "chmod 4755 '/opt/My Vibe App/chrome-sandbox' || true",
    );
    assert_verified(&d);
}

#[test]
fn an_unknown_file_or_no_table_is_unverified() {
    let d = Deb::app("unknown", "opt/Vibe");
    d.script("postinst", CHMOD);
    assert_unverified(&d, &Table::parse(""));
    d.file(&d.helper(), b"\x7fELF rebuilt by its vendor", 0o755);
    assert_unverified(&d, &table());
}

#[test]
fn the_name_alone_is_a_warning() {
    let d = Deb::app("alone", "opt/Vibe");
    for f in ["icudtl.dat", "chrome_100_percent.pak", "resources/app.asar"] {
        std::fs::remove_file(d.root.join("opt/Vibe").join(f)).unwrap();
    }
    d.script("postinst", CHMOD);
    assert_warning(&d, "/opt/Vibe/chrome-sandbox");
    // Setuid in the package used to be passed over by its name.
    std::fs::remove_file(d.root.join("DEBIAN/postinst")).unwrap();
    mode(&d.root.join(d.helper()), 0o4755);
    assert_warning(&d, "/opt/Vibe/chrome-sandbox");
}

#[test]
fn a_link_or_a_shell_script_is_a_warning() {
    let d = Deb::app("script", "opt/Vibe");
    d.script("postinst", CHMOD);
    d.file(&d.helper(), b"#!/bin/sh\nid\n", 0o755);
    assert_warning(&d, "/opt/Vibe/chrome-sandbox");
    d.file("opt/Vibe/real", ELF, 0o755);
    std::fs::remove_file(d.root.join(d.helper())).unwrap();
    symlink("real", d.root.join(d.helper())).unwrap();
    assert_warning(&d, "/opt/Vibe/chrome-sandbox");
}

#[test]
fn overwriting_it_before_or_after_is_a_warning() {
    let d = Deb::app("overwrite", "opt/Vibe");
    let write = "cp /opt/Vibe/resources/x /opt/Vibe/chrome-sandbox";
    for text in [format!("{write}\n{CHMOD}"), format!("{CHMOD}\n{write}")] {
        d.script("postinst", &text);
        assert_warning(&d, "/opt/Vibe/chrome-sandbox");
    }
}

#[test]
fn a_whole_folder_or_a_variable_is_a_warning() {
    let d = Deb::app("broad", "opt/Vibe");
    d.script("postinst", "chmod -R 4755 /opt/Vibe");
    assert_warning(&d, "/opt/Vibe");
    d.script(
        "postinst",
        "APP=/opt/Vibe\nchmod 4755 \"$APP/chrome-sandbox\"",
    );
    assert_warning(&d, "/opt/Vibe/chrome-sandbox");
}

#[test]
fn a_second_setuid_file_keeps_its_warning() {
    let d = Deb::app("second", "opt/Vibe");
    d.script("postinst", CHMOD);
    d.file("opt/Vibe/updater", ELF, 0o4755);
    let (found, s) = d.screened(&table());
    assert_eq!(found.len(), 2);
    assert_eq!(s.label, Label::Warning);
    assert_eq!(s.reasons.len(), 1);
    assert_eq!(s.reasons[0].text, warning("/opt/Vibe/updater"));
    assert_eq!((s.notes.len(), s.notes[0].level), (1, Level::Info));
}

#[test]
fn a_sudoers_edit_is_found_as_before() {
    let sudo = "echo 'x ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/vibe";
    let d = Deb::app("sudoers", "opt/Vibe");
    d.script("postinst", sudo);
    let (_, alone) = d.screened(&table());
    assert_eq!(alone.label, Label::Warning);
    d.script("postinst", &format!("{CHMOD}\n{sudo}"));
    let (found, both) = d.screened(&table());
    assert!(matches!(found[0].1, Verdict::Verified(_)));
    assert_eq!((alone.label, alone.reasons), (both.label, both.reasons));
    assert_eq!(both.notes[0].level, Level::Info);
}

#[test]
fn a_long_path_and_setgid_are_read() {
    // Past 100 characters tar writes the name in an entry of its own.
    let d = Deb::app(
        "long",
        &format!("opt/{}/{}", "a".repeat(90), "b".repeat(90)),
    );
    mode(&d.root.join(d.helper()), 0o4755);
    assert_verified(&d);
    let d = Deb::app("setgid", "opt/Vibe");
    d.file("usr/bin/mail", ELF, 0o2755);
    let (found, s) = d.screened(&table());
    assert!(found.is_empty());
    assert_eq!(
        s.reasons[0].text,
        "It brings programs that run as their owner (setuid)."
    );
}
