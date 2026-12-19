// SPDX-License-Identifier: GPL-3.0-or-later
//! What an installer wanted, as Gimbal OS packages (M48 B1;
//! gimbal-manager-prompts/M48-what-the-installer-asked-for.md). A script
//! that checks for its tools and stops ("Install glslang: sudo apt install
//! glslang-tools") never runs anything the translator could act on; this
//! turns what it looked for and what it printed into packages to try, in
//! order. Finding out which of them Gimbal OS really has (the nixpkgs
//! lookup, fetching a package's `bin` folders) is the caller's: nothing
//! here touches the system.

use crate::choices::{Choices, Kind};
use crate::nixindex::Index;
use crate::sandbox::{self, Report};
use crate::translate::{self, Verdict};

/// One thing the installer wanted, and where to look for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    /// What it wanted, for the screen: a program (`glslangValidator`) or a
    /// Debian package from a line it printed (`glslang-tools`).
    pub what: String,
    /// For a program: the file a package must have in `bin/` to count.
    pub program: Option<String>,
    /// nixpkgs attributes to check first, in order.
    pub candidates: Vec<String>,
    /// A word to search Gimbal OS's software for when no candidate fits.
    pub search: Option<String>,
}

/// What a want came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The package that has it.
    Found(String),
    /// Gimbal OS has nothing for it yet.
    NotFound,
}

/// The wants of a run that didn't finish, programs first: the ones it
/// looked for or tried and didn't have (`sandbox::wanted_tools`), then the
/// `apt-get install` lines it printed (`Report::asked_lines`), each package
/// once. A printed package Gimbal OS already has (`base`) or one that's a
/// library (nix-ld can't put it on a PATH) isn't a want; a line a recipe
/// covers isn't either (recipes are set up from the review, not for one
/// run).
pub fn wants(report: &Report, index: &Index, choices: &Choices) -> Vec<Want> {
    let mut out: Vec<Want> = Vec::new();
    for tool in sandbox::wanted_tools(report) {
        let mut candidates = Vec::new();
        if let Some(attr) = index.programs.get(&tool) {
            candidates.push(attr.clone());
        }
        if crate::assistant::plain_attr(&tool) && !candidates.contains(&tool) {
            candidates.push(tool.clone());
        }
        out.push(Want {
            what: tool.clone(),
            program: Some(tool.clone()),
            candidates,
            search: Some(tool),
        });
    }
    let t = translate::translate_with(&report.asked_lines, index, choices, None);
    for (line, verdict) in &t.lines {
        match verdict {
            Verdict::Packages { debs, .. } => {
                for deb in debs {
                    let Some(k) = index.deb_packages.get(deb) else {
                        continue;
                    };
                    if k.kind != "program" {
                        continue;
                    }
                    let mut candidates: Vec<String> = k
                        .packages
                        .iter()
                        .map(|p| p.name.clone())
                        .filter(|n| crate::assistant::plain_attr(n))
                        .collect();
                    if crate::assistant::plain_attr(deb) && !candidates.contains(deb) {
                        candidates.push(deb.clone());
                    }
                    push(
                        &mut out,
                        Want {
                            what: deb.clone(),
                            program: None,
                            candidates,
                            search: Some(deb.clone()),
                        },
                    );
                }
            }
            Verdict::Saved(c) => {
                for p in c.picks.iter().filter(|p| p.action == Kind::Package) {
                    push(
                        &mut out,
                        Want {
                            what: p.value.clone(),
                            program: None,
                            candidates: vec![p.value.clone()],
                            search: None,
                        },
                    );
                }
            }
            Verdict::Unknown => {
                // Debian names Gimbal doesn't know yet: try the same name.
                let words: Vec<&str> = line.split_whitespace().collect();
                for name in words.iter().skip(2) {
                    let name = name.to_string();
                    push(
                        &mut out,
                        Want {
                            what: name.clone(),
                            program: None,
                            candidates: if crate::assistant::plain_attr(&name) {
                                vec![name.clone()]
                            } else {
                                vec![]
                            },
                            search: Some(name),
                        },
                    );
                }
            }
            Verdict::Recipe(_) | Verdict::NotNeeded(_) => {}
        }
    }
    out
}

fn push(out: &mut Vec<Want>, w: Want) {
    if !out.iter().any(|o| o.what == w.what) && out.len() < 12 {
        out.push(w);
    }
}

/// The most "Try again with …" rounds offered for one command (M48 B3).
pub const MAX_ROUNDS: u32 = 5;

/// The packages to offer for another round: the ones found, each once,
/// without those the run already had (`added`). Empty when there's
/// nothing new, or after `MAX_ROUNDS`: then no offer.
pub fn offer(found: &[(Want, Outcome)], added: &[String], round: u32) -> Vec<String> {
    if round >= MAX_ROUNDS {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for (_, o) in found {
        if let Outcome::Found(attr) = o
            && !added.contains(attr)
            && !out.contains(attr)
        {
            out.push(attr.clone());
        }
    }
    out
}

/// "glslang and rustup", "a, b and c".
pub fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The offer's sentences (M48 B2), from what each want came to: what it
/// looked for, what Gimbal OS has for it, and what it hasn't.
pub fn offer_words(found: &[(Want, Outcome)], added: &[String]) -> String {
    let looked: Vec<String> = found
        .iter()
        .filter(|(w, _)| w.program.is_some())
        .map(|(w, _)| w.what.clone())
        .collect();
    let asked: Vec<String> = found
        .iter()
        .filter(|(w, _)| w.program.is_none())
        .map(|(w, _)| w.what.clone())
        .collect();
    let mut parts = Vec::new();
    match (looked.is_empty(), asked.is_empty()) {
        (false, true) => parts.push(format!("It looked for {}.", and_list(&looked))),
        (true, false) => parts.push(format!(
            "It asked for {} to be installed.",
            and_list(&asked)
        )),
        (false, false) => parts.push(format!(
            "It looked for {} and asked for {} to be installed.",
            and_list(&looked),
            and_list(&asked)
        )),
        (true, true) => {}
    }
    let mut has: Vec<String> = Vec::new();
    let mut had: Vec<String> = Vec::new();
    let mut hasnt: Vec<String> = Vec::new();
    for (w, o) in found {
        match o {
            Outcome::Found(attr) if added.contains(attr) => {
                if !had.contains(attr) {
                    had.push(attr.clone());
                }
            }
            Outcome::Found(attr) => {
                if !has.contains(attr) {
                    has.push(attr.clone());
                }
            }
            Outcome::NotFound => hasnt.push(w.what.clone()),
        }
    }
    if !has.is_empty() {
        parts.push(format!(
            "Gimbal OS has {}: {}.",
            if found.len() == 1 { "it" } else { "them" },
            and_list(&has)
        ));
    }
    if !had.is_empty() {
        parts.push(format!(
            "This run already had {}, so that wasn't enough.",
            and_list(&had)
        ));
    }
    if !hasnt.is_empty() {
        parts.push(format!("Gimbal can't set up {} yet.", and_list(&hasnt)));
    }
    parts.join(" ")
}

/// The words for a folder in the real home the sandbox doesn't show (M48
/// D1). Only whether it exists was checked, never what's in it.
pub fn home_words(folders: &[String]) -> String {
    match folders {
        [] => String::new(),
        [one] => format!(
            "It looked for {one}, which you have. The sandbox doesn't show installers your own folders, so this one can't finish here."
        ),
        many => format!(
            "It looked for {}, which you have. The sandbox doesn't show installers your own folders, so this one can't finish here.",
            and_list(many)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::{Distro, Ending, Found};

    fn index() -> Index {
        Index::parse(Some(
            r#"{"version":1,
              "programs":{"glslangValidator":"glslang","cargo":"rustup"},
              "debPackages":{
                "glslang-tools":{"kind":"program","provides":["glslang-16.1.0"],"packages":[{"name":"glslang","version":"16.1.0"}]},
                "gcc":{"kind":"program","provides":["gcc-wrapper-15.2.0"],"packages":[{"name":"gcc-wrapper","version":"15.2.0"}]},
                "libfoo1":{"kind":"library","provides":["foo-1.0"]},
                "curl":{"kind":"base","provides":[]}}}"#,
        ))
    }

    fn run(events: &str, output: &str) -> Report {
        sandbox::report(Found {
            ending: Ending::Failed(12),
            distro: Distro::Ubuntu,
            entries: vec![],
            shell_text: vec![],
            events,
            trace: "",
            captures: vec![],
            output,
        })
    }

    #[test]
    fn pengvins_stop_becomes_programs_then_printed_packages() {
        let mut r = run(
            "missing\x1frad\n",
            "Install GCC first: sudo apt install gcc\nInstall glslang: sudo apt install glslang-tools\nsudo apt install libfoo1 curl\n",
        );
        r.not_found = vec!["glslangValidator".into(), "rustup".into(), "cargo".into()];
        let w = wants(&r, &index(), &Choices::default());
        let whats: Vec<&str> = w.iter().map(|w| w.what.as_str()).collect();
        assert_eq!(
            whats,
            [
                "glslangValidator",
                "rustup",
                "cargo",
                "rad",
                "gcc",
                "glslang-tools"
            ]
        );
        // The table first, then the program's own name.
        assert_eq!(w[0].candidates, ["glslang", "glslangValidator"]);
        assert_eq!(w[0].program.as_deref(), Some("glslangValidator"));
        assert_eq!(w[2].candidates, ["rustup", "cargo"]);
        // A printed package: its nixpkgs name, then the Debian name.
        assert_eq!(w[4].candidates, ["gcc-wrapper", "gcc"]);
        assert_eq!(w[5].candidates, ["glslang", "glslang-tools"]);
        assert!(w[5].program.is_none());
    }

    #[test]
    fn a_saved_choice_and_an_unknown_line_are_wants_too() {
        let r = run("", "sudo apt install vendor-thing\n");
        let mut choices = Choices::default();
        choices.upsert(crate::choices::Choice {
            line: "apt-get install vendor-thing".into(),
            picks: vec![crate::choices::Pick::new(Kind::Package, "vendorthing")],
            from: String::new(),
            saved: String::new(),
        });
        let w = wants(&r, &index(), &choices);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].candidates, ["vendorthing"]);
        let w = wants(&r, &index(), &Choices::default());
        assert_eq!(w[0].what, "vendor-thing");
        assert_eq!(w[0].candidates, ["vendor-thing"]);
    }

    #[test]
    fn the_offer_has_only_new_packages_and_stops_after_five_rounds() {
        let want = |s: &str| Want {
            what: s.into(),
            program: Some(s.into()),
            candidates: vec![],
            search: None,
        };
        let found = vec![
            (want("glslangValidator"), Outcome::Found("glslang".into())),
            (want("rustup"), Outcome::Found("rustup".into())),
            (want("cargo"), Outcome::Found("rustup".into())),
            (want("weird"), Outcome::NotFound),
        ];
        assert_eq!(offer(&found, &[], 1), ["glslang", "rustup"]);
        assert_eq!(offer(&found, &["glslang".into()], 2), ["rustup"]);
        assert!(offer(&found, &["glslang".into(), "rustup".into()], 2).is_empty());
        assert!(offer(&found, &[], MAX_ROUNDS).is_empty());
        assert_eq!(
            offer_words(&found, &[]),
            "It looked for glslangValidator, rustup, cargo and weird. Gimbal OS has them: glslang and rustup. Gimbal can't set up weird yet."
        );
        assert_eq!(
            offer_words(&found[..1], &["glslang".into()]),
            "It looked for glslangValidator. This run already had glslang, so that wasn't enough."
        );
    }

    #[test]
    fn home_words_name_the_folders() {
        assert_eq!(home_words(&[]), "");
        assert!(
            home_words(&["~/.radicle".into()])
                .starts_with("It looked for ~/.radicle, which you have.")
        );
    }
}
