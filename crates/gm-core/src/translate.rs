// SPDX-License-Identifier: GPL-3.0-or-later
//! The translation layer's fixed part (gimbal-manager-prompts/
//! SCOPE-APPS.md, P6c1 and P6c2): each line a sandbox run recorded as
//! needing the system changed (`sandbox::Report::system_lines`) is covered
//! by a verified recipe, becomes NixOS packages (an `apt-get install` whose
//! every package gimbal-nix can translate), isn't needed on Gimbal OS at
//! all, or is left for later ("Gimbal can't set this up yet"). Nothing is
//! guessed. Only Debian paths are translated (A13).

use crate::choices::{Choice, Choices};
use crate::nixindex::{Index, Recipe};

/// What becomes of one recorded line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// A verified recipe takes care of it (the recipe's id).
    Recipe(String),
    /// An `apt-get install` whose packages are all known: recipes for some,
    /// Debian names Gimbal translates (`Index::deb_packages`) for the rest.
    Packages {
        recipes: Vec<String>,
        debs: Vec<String>,
    },
    /// Gimbal OS doesn't need it; the reason, in plain words.
    NotNeeded(&'static str),
    /// Nothing of Gimbal's covers it, but the user settled the same line
    /// before (P6c3c): their saved choice.
    Saved(Choice),
    /// Nothing covers it yet.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Translation {
    pub lines: Vec<(String, Verdict)>,
}

impl Translation {
    /// The recipes the lines call for, in the order first needed.
    pub fn recipes(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (_, v) in &self.lines {
            let ids: &[String] = match v {
                Verdict::Recipe(id) => std::slice::from_ref(id),
                Verdict::Packages { recipes, .. } => recipes,
                _ => &[],
            };
            for id in ids {
                if !out.contains(id) {
                    out.push(id.clone());
                }
            }
        }
        out
    }

    /// The lines one recipe covers (wholly or in part).
    pub fn covered_by(&self, id: &str) -> Vec<&str> {
        self.lines
            .iter()
            .filter(|(_, v)| match v {
                Verdict::Recipe(r) => r == id,
                Verdict::Packages { recipes, .. } => recipes.iter().any(|r| r == id),
                _ => false,
            })
            .map(|(l, _)| l.as_str())
            .collect()
    }

    /// The Debian packages to translate, in order, without repeats.
    pub fn debs(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (_, v) in &self.lines {
            if let Verdict::Packages { debs, .. } = v {
                for d in debs {
                    if !out.contains(d) {
                        out.push(d.clone());
                    }
                }
            }
        }
        out
    }

    /// The lines the translated packages replace.
    pub fn package_lines(&self) -> Vec<&str> {
        self.lines
            .iter()
            .filter(|(_, v)| matches!(v, Verdict::Packages { debs, .. } if !debs.is_empty()))
            .map(|(l, _)| l.as_str())
            .collect()
    }

    pub fn not_needed(&self) -> Vec<(&str, &'static str)> {
        self.lines
            .iter()
            .filter_map(|(l, v)| match v {
                Verdict::NotNeeded(why) => Some((l.as_str(), *why)),
                _ => None,
            })
            .collect()
    }

    /// The lines a saved choice settles, with it.
    pub fn saved(&self) -> Vec<(&str, &Choice)> {
        self.lines
            .iter()
            .filter_map(|(l, v)| match v {
                Verdict::Saved(c) => Some((l.as_str(), c)),
                _ => None,
            })
            .collect()
    }

    pub fn unknown(&self) -> Vec<&str> {
        self.lines
            .iter()
            .filter(|(_, v)| *v == Verdict::Unknown)
            .map(|(l, _)| l.as_str())
            .collect()
    }
}

/// Packages every Gimbal OS already has, or that only exist to set up a
/// package manager's repositories.
const BASE_PACKAGES: &[&str] = &[
    "ca-certificates",
    "curl",
    "wget",
    "gnupg",
    "gnupg2",
    "gpg",
    "lsb-release",
    "apt-transport-https",
    "software-properties-common",
    "tar",
    "gzip",
    "xz-utils",
    "coreutils",
    "sudo",
];

const PACKAGE_TOOLS: &[&str] = &["apt", "apt-get", "aptitude"];

/// Words of a recorded line, ready to match: quotes dropped, `sudo` and
/// `sh -c` unwrapped, redirections and `VAR=value` settings left out.
fn words(line: &str) -> Vec<String> {
    let cleaned: String = line.chars().filter(|c| !matches!(c, '\'' | '"')).collect();
    cleaned
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|'))
        .filter(|w| !w.is_empty())
        .filter(|w| !w.starts_with('>') && !w.starts_with("2>") && !w.starts_with("&>"))
        .filter(|w| {
            // VAR=value before a command (DEBIAN_FRONTEND=noninteractive).
            !(w.contains('=')
                && w.split('=').next().is_some_and(|k| {
                    !k.is_empty() && k.chars().all(|c| c.is_ascii_uppercase() || c == '_')
                }))
        })
        .map(str::to_string)
        .collect()
}

fn base(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// The packages a package-install line asks for, or `None` when it isn't
/// one.
fn installed_packages(words: &[String]) -> Option<Vec<String>> {
    let tool = words
        .iter()
        .position(|w| PACKAGE_TOOLS.contains(&base(w)))?;
    let rest = &words[tool + 1..];
    let install = rest.iter().position(|w| w == "install")?;
    Some(
        rest[install + 1..]
            .iter()
            .filter(|w| !w.starts_with('-'))
            // `pkg=1.2.3` pins and `pkg:amd64` both name the package.
            .map(|w| w.split(['=', ':']).next().unwrap_or(w).to_string())
            .filter(|w| !w.is_empty())
            .collect(),
    )
}

fn has_tool(words: &[String], tools: &[&str]) -> bool {
    words.iter().any(|w| tools.contains(&base(w)))
}

/// Whether a line contains every word of a `covers` entry, each as part of
/// one of its words (`systemctl docker` matches `systemctl enable --now
/// docker.service`).
fn covers(entry: &str, words: &[String]) -> bool {
    entry
        .split_whitespace()
        .all(|needle| words.iter().any(|w| w.contains(needle)))
}

fn judge(line: &str, index: &Index, own: Option<&str>) -> Verdict {
    let w = words(line);
    let recipes: Vec<(&String, &Recipe)> = index.recipes.iter().collect();

    if let Some(packages) = installed_packages(&w) {
        // Each package: base, a recipe's, or a Debian name Gimbal
        // translates. One package nothing knows leaves the whole line for
        // later: half an install could break the app.
        let mut line_recipes: Vec<String> = Vec::new();
        let mut debs: Vec<String> = Vec::new();
        for p in &packages {
            let known = index.deb_packages.get(p.as_str());
            if BASE_PACKAGES.contains(&p.as_str()) || known.is_some_and(|k| k.kind == "base") {
                continue;
            }
            if let Some((id, _)) = recipes
                .iter()
                .find(|(_, r)| r.packages.iter().any(|rp| rp == p))
            {
                if !line_recipes.contains(id) {
                    line_recipes.push((*id).clone());
                }
            } else if known.is_some() {
                debs.push(p.clone());
            } else {
                // Unknown, or a local .deb file (the .deb importer's job).
                return Verdict::Unknown;
            }
        }
        return match (line_recipes.len(), debs.is_empty()) {
            (0, true) => Verdict::NotNeeded("base tools Gimbal OS already has"),
            (1, true) => Verdict::Recipe(line_recipes.remove(0)),
            _ => Verdict::Packages {
                recipes: line_recipes,
                debs,
            },
        };
    }
    for (id, r) in &recipes {
        if r.covers.iter().any(|c| covers(c, &w)) {
            return Verdict::Recipe((*id).clone());
        }
    }
    // The recipe's own script: its general lines too (P6d, C3).
    if let Some((id, r)) = own.and_then(|id| index.recipes.get_key_value(id))
        && r.own_covers.iter().any(|c| covers(c, &w))
    {
        return Verdict::Recipe(id.clone());
    }
    // Package-manager housekeeping and repository setup.
    if has_tool(&w, PACKAGE_TOOLS)
        && w.iter().any(|x| {
            matches!(
                x.as_str(),
                "update" | "makecache" | "upgrade" | "check-update"
            )
        })
    {
        return Verdict::NotNeeded("package-list refresh: Gimbal OS doesn't use apt");
    }
    let repo_words = ["/etc/apt/", "/usr/share/keyrings", "sources.list"];
    if has_tool(&w, &["apt-key", "add-apt-repository"])
        || w.iter().any(|x| repo_words.iter().any(|r| x.contains(r)))
    {
        return Verdict::NotNeeded("package repository setup: Gimbal OS doesn't use apt");
    }
    // `sudo -v`, `sudo true`: checking that sudo works.
    let after_sudo: Vec<&String> = w
        .iter()
        .skip_while(|x| matches!(base(x), "sudo" | "doas" | "pkexec"))
        .filter(|x| !x.starts_with('-'))
        .collect();
    if after_sudo.is_empty()
        || after_sudo
            .iter()
            .all(|x| matches!(x.as_str(), "true" | ":"))
    {
        return Verdict::NotNeeded("a check that sudo works");
    }
    Verdict::Unknown
}

pub fn translate(lines: &[String], index: &Index) -> Translation {
    translate_with(lines, index, &Choices::default(), None)
}

/// Like `translate`, with the user's saved choices (P6c3c) for lines
/// nothing of Gimbal's covers (Gimbal's own recipes and packages always
/// win, C3), and the recipe whose own script this is (`own`, the command's
/// `Index::recipe_for_command`), whose `ownCovers` then count (P6d).
pub fn translate_with(
    lines: &[String],
    index: &Index,
    choices: &Choices,
    own: Option<&str>,
) -> Translation {
    Translation {
        lines: lines
            .iter()
            .map(|l| {
                let v = match judge(l, index, own) {
                    Verdict::Unknown => choices
                        .find(l)
                        .map_or(Verdict::Unknown, |c| Verdict::Saved(c.clone())),
                    v => v,
                };
                (l.clone(), v)
            })
            .collect(),
    }
}

/// A run's report and its lines' verdicts as data, for `gm-sandbox --json`
/// and the install-script test set (P6c4, T8). Each line carries its
/// `line_key`, so a comparison doesn't trip on `sudo -E` or `-qq`.
pub fn report_json(report: &crate::sandbox::Report, t: &Translation) -> serde_json::Value {
    use crate::sandbox::{Distro, Ending};
    use serde_json::json;
    let (ending, code) = match report.ending {
        Ending::Finished => ("finished", 0),
        Ending::Failed(c) => ("failed", c),
        Ending::TimedOut => ("timed-out", -1),
        Ending::Stopped => ("stopped", -1),
    };
    let lines: Vec<serde_json::Value> = t
        .lines
        .iter()
        .map(|(line, v)| {
            let verdict = match v {
                Verdict::Recipe(id) => json!({ "kind": "recipe", "recipes": [id] }),
                Verdict::Packages { recipes, debs } => {
                    json!({ "kind": "packages", "recipes": recipes, "debs": debs })
                }
                Verdict::NotNeeded(why) => json!({ "kind": "not-needed", "why": why }),
                Verdict::Saved(c) => json!({ "kind": "saved", "picks": c.picks }),
                Verdict::Unknown => json!({ "kind": "unknown" }),
            };
            json!({ "line": line, "key": line_key(line), "verdict": verdict })
        })
        .collect();
    json!({
        "ending": ending,
        "code": code,
        "distro": match report.distro {
            Distro::ThisSystem => "this-system",
            Distro::Ubuntu => "ubuntu",
        },
        "downloads": report.downloads.iter().map(|d| json!({ "url": d.url, "to": d.to })).collect::<Vec<_>>(),
        "commands": report.commands.iter().map(|c| json!({ "name": c.name, "path": c.path })).collect::<Vec<_>>(),
        "menuEntries": report.menu_entries,
        "shell": report.shell.iter().map(|s| json!({ "file": s.file, "lines": s.lines })).collect::<Vec<_>>(),
        "lookedFor": report.looked_for,
        "missing": report.missing,
        "notFound": report.not_found,
        "askedLines": report.asked_lines,
        "askedOtherLinux": report.asked_other_linux,
        "stoppedWith": report.stopped_with,
        "homeNeeded": report.home_needed,
        "outside": report.outside,
        "answers": report.answers.iter().map(|a| json!({ "question": a.question, "answer": a.shown() })).collect::<Vec<_>>(),
        "lines": lines,
    })
}

/// A line's words for matching a saved choice (P6c3c, C2): quotes,
/// redirections, `VAR=value`, `sudo` (with its options) and `sh -c`
/// wrappers dropped. A package install becomes `install` and its packages,
/// sorted, so its tool (`apt` or `apt-get`), options and package order
/// don't matter; any other line keeps the rest of its words as they are.
pub fn line_key(line: &str) -> String {
    let w = words(line);
    if let Some(mut packages) = installed_packages(&w) {
        packages.sort();
        packages.dedup();
        return format!("install {}", packages.join(" "));
    }
    let mut rest: &[String] = &w;
    loop {
        match rest.first().map(|x| base(x)) {
            Some("sudo" | "doas" | "pkexec") => {
                rest = &rest[1..];
                while rest.first().is_some_and(|x| x.starts_with('-')) {
                    rest = &rest[1..];
                }
            }
            Some("sh" | "bash" | "dash") if rest.get(1).is_some_and(|x| x == "-c") => {
                rest = &rest[2..];
            }
            _ => break,
        }
    }
    rest.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> Index {
        Index::parse(Some(
            r#"{"version":1,"recipes":{
              "docker":{"name":"Docker","links":["get.docker.com"],
                "packages":["docker-ce","docker-ce-cli","containerd.io","docker-compose-plugin",
                  "docker-ce-rootless-extras","docker-buildx-plugin","docker-model-plugin"],
                "covers":["usermod docker","systemctl docker","download.docker.com","docker.list","docker.asc"],
                "distro":"ubuntu"},
              "tailscale":{"name":"Tailscale","links":["tailscale.com/install.sh"],
                "packages":["tailscale"],"covers":["systemctl tailscaled","pkgs.tailscale.com"]}},
              "debPackages":{
                "git":{"kind":"program","provides":["git-2.51.0"]},
                "jq":{"kind":"program","provides":["jq-1.8.1"]},
                "libfuse3-4":{"kind":"library","provides":["fuse-3.18.2"]},
                "libc6":{"kind":"base","provides":[]}}}"#,
        ))
    }

    /// The 8 lines Docker's script recorded in the build VM, shown Ubuntu.
    const DOCKER: &[&str] = &[
        "sudo -E sh -c 'apt-get -qq update >/dev/null'",
        "sudo -E sh -c 'DEBIAN_FRONTEND=noninteractive apt-get -y -qq install ca-certificates curl >/dev/null'",
        "sudo -E sh -c 'install -m 0755 -d /etc/apt/keyrings'",
        "sudo -E sh -c 'curl -fsSL \"https://download.docker.com/linux/ubuntu/gpg\" -o /etc/apt/keyrings/docker.asc'",
        "sudo -E sh -c 'chmod a+r /etc/apt/keyrings/docker.asc'",
        "sudo -E sh -c 'echo \"deb [arch=amd64 signed-by=/etc/apt/keyrings/docker.asc] https://download.docker.com/linux/ubuntu noble stable\" > /etc/apt/sources.list.d/docker.list'",
        "sudo -E sh -c 'DEBIAN_FRONTEND=noninteractive apt-get -y -qq install docker-ce docker-ce-cli containerd.io docker-compose-plugin docker-ce-rootless-extras docker-buildx-plugin docker-model-plugin >/dev/null'",
        "sudo -E sh -c 'systemctl enable --now docker.service 2>/dev/null'",
    ];

    #[test]
    fn dockers_script_is_all_docker_or_not_needed() {
        let lines: Vec<String> = DOCKER.iter().map(|s| s.to_string()).collect();
        let t = translate(&lines, &index());
        let verdicts: Vec<&Verdict> = t.lines.iter().map(|(_, v)| v).collect();
        let docker = Verdict::Recipe("docker".into());
        assert!(
            matches!(verdicts[0], Verdict::NotNeeded(_)),
            "apt-get update"
        );
        assert!(
            matches!(verdicts[1], Verdict::NotNeeded(_)),
            "base packages"
        );
        assert!(
            matches!(verdicts[2], Verdict::NotNeeded(_)),
            "the keyrings folder"
        );
        for i in 3..8 {
            assert_eq!(verdicts[i], &docker, "line {i}: {}", DOCKER[i]);
        }
        assert_eq!(t.recipes(), ["docker"]);
        assert_eq!(t.covered_by("docker").len(), 5);
        assert!(t.unknown().is_empty());
    }

    #[test]
    fn a_package_line_counts_only_when_every_package_is_known() {
        let line = |s: &str| vec![s.to_string()];
        let i = index();
        assert_eq!(
            translate(&line("sudo apt-get install -y docker-ce nginx"), &i).lines[0].1,
            Verdict::Unknown
        );
        assert_eq!(
            translate(&line("sudo apt install -y tailscale"), &i).lines[0].1,
            Verdict::Recipe("tailscale".into())
        );
        assert_eq!(
            translate(
                &line("sudo apt-get install -y docker-ce=5:28.0.0-1~ubuntu"),
                &i
            )
            .lines[0]
                .1,
            Verdict::Recipe("docker".into())
        );
        assert_eq!(
            translate(&line("sudo usermod -aG docker kyle"), &i).lines[0].1,
            Verdict::Recipe("docker".into())
        );
        assert!(matches!(
            translate(&line("sudo apt-key add -"), &i).lines[0].1,
            Verdict::NotNeeded(_)
        ));
        assert!(matches!(
            translate(&line("sudo -v"), &i).lines[0].1,
            Verdict::NotNeeded(_)
        ));
        assert_eq!(
            translate(&line("sudo mv foo /usr/local/bin/foo"), &i).lines[0].1,
            Verdict::Unknown
        );
        assert_eq!(
            translate(&line("sudo ln -s /opt/x /usr/bin/x"), &i).lines[0].1,
            Verdict::Unknown
        );
    }

    #[test]
    fn apt_lines_become_nixos_packages_when_every_package_is_known() {
        let i = index();
        let line = |s: &str| vec![s.to_string()];
        let t = translate(
            &line("sudo apt-get install -y git jq libfuse3-4 curl libc6"),
            &i,
        );
        assert_eq!(
            t.lines[0].1,
            Verdict::Packages {
                recipes: vec![],
                debs: vec!["git".into(), "jq".into(), "libfuse3-4".into()]
            }
        );
        assert_eq!(t.debs(), ["git", "jq", "libfuse3-4"]);
        assert_eq!(t.package_lines().len(), 1);
        // Mixed with a recipe's packages: both.
        let t = translate(&line("sudo apt-get install -y docker-ce git"), &i);
        assert_eq!(
            t.lines[0].1,
            Verdict::Packages {
                recipes: vec!["docker".into()],
                debs: vec!["git".into()]
            }
        );
        assert_eq!(t.recipes(), ["docker"]);
        assert_eq!(t.covered_by("docker").len(), 1);
        // One unknown package: the whole line waits.
        assert_eq!(
            translate(&line("sudo apt-get install -y git some-vendor-thing"), &i).lines[0].1,
            Verdict::Unknown
        );
        // A local .deb is the importer's job.
        assert_eq!(
            translate(&line("sudo apt-get install -y ./vendor.deb"), &i).lines[0].1,
            Verdict::Unknown
        );
        // dnf isn't translated (Debian only).
        assert_eq!(
            translate(&line("sudo dnf install -y git"), &i).lines[0].1,
            Verdict::Unknown
        );
    }

    #[test]
    fn own_covers_count_only_in_the_recipes_own_script() {
        let i = Index::parse(Some(
            r#"{"version":1,"recipes":{
              "ollama":{"name":"Ollama","links":["ollama.com/install.sh"],
                "covers":["useradd ollama","systemctl ollama"],
                "ownCovers":["install -d /bin","tar -C /","systemctl daemon-reload"]}}}"#,
        ));
        let lines: Vec<String> = [
            "sudo install -o0 -g0 -m755 -d /bin",
            "sudo tar -xf - -C /",
            "sudo systemctl daemon-reload",
            "sudo useradd -r -s /bin/false -U -m -d /usr/share/ollama ollama",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let own = i
            .recipe_for_command("curl -fsSL https://ollama.com/install.sh | sh")
            .map(|(id, _)| id);
        assert_eq!(own, Some("ollama"));
        let t = translate_with(&lines, &i, &Choices::default(), own);
        assert_eq!(t.unknown().len(), 0);
        assert_eq!(t.recipes(), ["ollama"]);
        // Another script: only the ordinary covers.
        let t = translate(&lines, &i);
        assert_eq!(t.unknown().len(), 3);
        assert_eq!(t.lines[3].1, Verdict::Recipe("ollama".into()));
    }

    #[test]
    fn a_saved_choice_settles_only_what_gimbal_doesnt() {
        use crate::choices::{Choice, Choices, Kind, Pick};
        let i = index();
        let mut c = Choices::default();
        for (line, pick) in [
            (
                "apt-get install some-vendor-thing",
                Pick::new(Kind::Package, "vendor"),
            ),
            // Gimbal's own recipe covers this line; the saved one never wins.
            (
                "apt-get install tailscale",
                Pick::new(Kind::Package, "other"),
            ),
        ] {
            c.upsert(Choice {
                line: line.into(),
                picks: vec![pick],
                from: String::new(),
                saved: "2026-12-05".into(),
            });
        }
        let lines: Vec<String> = [
            "sudo apt-get install -y some-vendor-thing",
            "sudo apt install -y tailscale",
            "sudo apt-get install -y another-thing",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let t = translate_with(&lines, &i, &c, None);
        assert!(matches!(&t.lines[0].1, Verdict::Saved(ch) if ch.picks[0].value == "vendor"));
        assert_eq!(t.lines[1].1, Verdict::Recipe("tailscale".into()));
        assert_eq!(t.lines[2].1, Verdict::Unknown);
        assert_eq!(t.saved().len(), 1);
        assert_eq!(t.unknown(), ["sudo apt-get install -y another-thing"]);
        // Without choices, as before.
        assert_eq!(translate(&lines, &i).unknown().len(), 2);
    }

    #[test]
    fn a_run_reads_as_data_with_each_lines_key() {
        use crate::sandbox::{Distro, Ending, NewCommand, Report};
        let report = Report {
            ending: Ending::Failed(1),
            distro: Distro::Ubuntu,
            downloads: vec![],
            commands: vec![NewCommand {
                name: "demo".into(),
                path: ".local/bin/demo".into(),
            }],
            menu_entries: vec![],
            groups: vec![],
            shell: vec![],
            temporary: 0,
            copy: vec![],
            replaces: vec![],
            looked_for: vec!["/etc/os-release".into()],
            system_lines: DOCKER[6..8].iter().map(|s| s.to_string()).collect(),
            missing: vec![],
            outside: vec![],
            answers: vec![],
            not_found: vec![],
            asked_lines: vec![],
            asked_other_linux: false,
            stopped_with: vec![],
            home_needed: vec![],
            connections: vec![],
            network: crate::sandbox::Network::Unknown,
            ran: vec![],
        };
        let t = translate(&report.system_lines, &index());
        let v = report_json(&report, &t);
        let text = serde_json::to_string(&v).unwrap();
        let back: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(back["ending"], "failed");
        assert_eq!(back["code"], 1);
        assert_eq!(back["distro"], "ubuntu");
        assert_eq!(back["commands"][0]["name"], "demo");
        assert_eq!(back["lines"][0]["verdict"]["kind"], "recipe");
        assert_eq!(back["lines"][0]["verdict"]["recipes"][0], "docker");
        assert!(
            back["lines"][0]["key"]
                .as_str()
                .unwrap()
                .starts_with("install containerd.io docker-buildx-plugin")
        );
        assert_eq!(
            back["lines"][1]["key"],
            "systemctl enable --now docker.service"
        );
    }

    #[test]
    fn a_link_a_recipe_stands_for_is_found() {
        let i = index();
        let (id, r) = i
            .recipe_for_command("curl -fsSL https://get.docker.com | sh")
            .unwrap();
        assert_eq!((id, r.name.as_str()), ("docker", "Docker"));
        assert_eq!(
            i.recipe_for_command("curl -fsSL https://tailscale.com/install.sh | sh")
                .unwrap()
                .0,
            "tailscale"
        );
        assert!(
            i.recipe_for_command("https://get.docker.com.evil/x")
                .is_none()
        );
        assert!(i.recipe_for_command("https://example.com").is_none());
    }
}
