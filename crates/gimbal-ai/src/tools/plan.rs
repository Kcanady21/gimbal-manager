// SPDX-License-Identifier: GPL-3.0-or-later
//! The plan Add a tool… shows before anything runs, and the rules that turn
//! its settings into a command, environment and headers (AI8b).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::tools::{Added, Grants};

/// One setting the person fills in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanSetting {
    /// The key name: also the keyring entry's `name` when kept in the keyring.
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub required: bool,
    /// Marked `isSecret`, or guessed from its name or description.
    #[serde(default)]
    pub secret: bool,
    /// The secret was guessed from a word (not marked by the Registry), so
    /// the tick can be changed.
    #[serde(default)]
    pub secret_guessed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// `format: filepath`: a folder chooser and a folder grant.
    #[serde(default)]
    pub file_path: bool,
    /// The Registry's `format` string (`uri`, `boolean`, `filepath`, …).
    #[serde(default)]
    pub format: String,
    /// Set by the director when it makes the plan: the default points at
    /// this computer, the home network or Tailscale (AI8b r1, F5).
    #[serde(default)]
    pub local_note: bool,
    /// `env`, `header` or `arg`.
    #[serde(default)]
    pub target: String,
    /// The environment variable, header or flag name.
    #[serde(default)]
    pub target_name: String,
    /// A value with `{name}` placeholders, or null when the value is the
    /// setting itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_template: Option<String>,
    #[serde(default)]
    pub boolean: bool,
}

/// Another supported (or unsupported) way a Registry entry can run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtherWay {
    pub label: String,
    /// `npm`, `pypi`, `oci`, `url`, `sse`, `mcpb`, `nuget` or `http`.
    pub kind: String,
    #[serde(default)]
    pub package: String,
    #[serde(default)]
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Why it isn't the one shown ("uses an older connection…", "not
    /// supported yet").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A whole plan, as `tools.plan` answers and the dialog draws.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPlan {
    pub id: String,
    pub title: String,
    pub description: String,
    pub version: String,
    /// `npm`, `pypi`, `oci`, `program` or `url`.
    pub kind: String,
    pub package: String,
    /// `registry` or `pasted`.
    pub source: String,
    #[serde(default)]
    pub registry_name: String,
    #[serde(default)]
    pub publisher: String,
    #[serde(default)]
    pub vouches: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// The exact command shown in the monospaced box.
    pub command: String,
    /// What is spawned: `node`, `.venv/bin/x`, a path, `docker`.
    #[serde(default)]
    pub program: String,
    /// Arguments, with `{setting}` placeholders before values are applied.
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub header_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env_keys: Vec<String>,
    #[serde(default)]
    pub settings: Vec<PlanSetting>,
    #[serde(default)]
    pub access: Grants,
    #[serde(default)]
    pub leaves_out: Vec<String>,
    #[serde(default)]
    pub other_ways: Vec<OtherWay>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_code: Option<String>,
    #[serde(default)]
    pub sandbox: bool,
    /// The npm package's own bin script (relative to the package folder).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npm_bin: Option<String>,
    /// The PyPI console script's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    /// A note under the "How it runs" line (Docker's network).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_note: Option<String>,
}

/// The settings turned into the parts of `tools.json`'s added entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Applied {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub env_keys: Vec<String>,
    pub headers: BTreeMap<String, String>,
    pub header_keys: Vec<String>,
    pub url: Option<String>,
    pub grants: Grants,
}

/// Decision 10's keyword guess.
pub fn looks_secret(name: &str, description: &str) -> bool {
    let text = format!("{name} {description}").to_ascii_lowercase();
    ["key", "token", "secret", "password"]
        .iter()
        .any(|w| text.contains(w))
}

fn substitute_plain(
    template: &str,
    settings: &[PlanSetting],
    values: &BTreeMap<String, String>,
    secret_left: &mut BTreeSet<String>,
) -> String {
    let mut out = String::new();
    let chars: Vec<char> = template.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{'
            && let Some(end) = chars[i + 1..].iter().position(|c| *c == '}')
        {
            let name: String = chars[i + 1..i + 1 + end].iter().collect();
            if let Some(s) = settings.iter().find(|s| s.name == name) {
                if s.secret && !values.contains_key(&name) {
                    secret_left.insert(name.clone());
                    out.push('{');
                    out.push_str(&name);
                    out.push('}');
                } else if let Some(v) = values.get(&name).cloned().or_else(|| s.default.clone()) {
                    out.push_str(&v);
                } else {
                    out.push('{');
                    out.push_str(&name);
                    out.push('}');
                }
                i += end + 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Turns the form's values into the command, environment and headers. A
/// setting marked secret whose value wasn't sent is kept in the keyring and
/// named in `env_keys` / `header_keys`; all other settings are plain.
pub fn apply_values(
    plan: &ToolPlan,
    values: &BTreeMap<String, String>,
    grants: Option<Grants>,
) -> Result<Applied, String> {
    apply_values_keyed(plan, values, grants, None)
}

/// Like [`apply_values`], with the secret names that are in the keyring
/// now. An optional secret that isn't in the keyring is left out instead of
/// making the tool fail for a missing key.
pub fn apply_values_keyed(
    plan: &ToolPlan,
    values: &BTreeMap<String, String>,
    grants: Option<Grants>,
    key_present: Option<&BTreeSet<String>>,
) -> Result<Applied, String> {
    let mut out = Applied {
        command: plan.program.clone(),
        url: plan.url.clone(),
        grants: grants.unwrap_or_else(|| plan.access.clone()),
        ..Default::default()
    };
    let mut left_env = BTreeSet::new();
    let mut left_header = BTreeSet::new();
    let mut arg_values = values.clone();
    for s in &plan.settings {
        if s.target == "arg" {
            let v = values
                .get(&s.name)
                .cloned()
                .or_else(|| s.default.clone())
                .unwrap_or_default();
            if v.is_empty() && s.required {
                return Err(format!("{} is required.", label_of(s)));
            }
            if s.secret && !values.contains_key(&s.name) {
                return Err(format!(
                    "{} is a secret that would go on the command line, which Gimbal won't do.",
                    label_of(s)
                ));
            }
            arg_values.insert(s.name.clone(), v);
        }
    }
    for a in &plan.args {
        out.args.push(substitute_plain(
            a,
            &plan.settings,
            &arg_values,
            &mut BTreeSet::new(),
        ));
    }
    // Fixed env/headers already on the plan (from pasted JSON, for example).
    for (k, v) in &plan.env {
        out.env.insert(
            k.clone(),
            substitute_plain(v, &plan.settings, values, &mut left_env),
        );
    }
    for (k, v) in &plan.headers {
        out.headers.insert(
            k.clone(),
            substitute_plain(v, &plan.settings, values, &mut left_header),
        );
    }
    for name in &plan.env_keys {
        if !out.env_keys.contains(name) {
            out.env_keys.push(name.clone());
        }
    }
    for name in &plan.header_keys {
        if !out.header_keys.contains(name) {
            out.header_keys.push(name.clone());
        }
    }
    for s in &plan.settings {
        match s.target.as_str() {
            "env" => {
                let sent = values.get(&s.name).cloned();
                let value = sent.clone().or_else(|| s.default.clone());
                if sent.is_none() && s.secret {
                    if let Some(present) = key_present
                        && !present.contains(&s.name)
                        && !s.required
                    {
                        continue;
                    }
                    if let Some(t) = &s.value_template {
                        let mut tleft = BTreeSet::new();
                        let filled = substitute_plain(t, &plan.settings, values, &mut tleft);
                        out.env.insert(s.target_name.clone(), filled);
                    } else if s.name == s.target_name {
                        // Kept in the keyring under the environment variable's name.
                        if !out.env.contains_key(&s.target_name) {
                            out.env.insert(s.target_name.clone(), String::new());
                        }
                    }
                    if !out.env_keys.contains(&s.name) {
                        out.env_keys.push(s.name.clone());
                    }
                } else if let Some(t) = &s.value_template {
                    let mut tleft = BTreeSet::new();
                    let filled = substitute_plain(t, &plan.settings, values, &mut tleft);
                    out.env.insert(s.target_name.clone(), filled);
                    for n in tleft {
                        if !out.env_keys.contains(&n) {
                            out.env_keys.push(n);
                        }
                    }
                } else {
                    let v = value.unwrap_or_default();
                    if s.required && v.is_empty() && !s.file_path {
                        return Err(format!("{} is required.", label_of(s)));
                    }
                    out.env.insert(s.target_name.clone(), v);
                }
            }
            "header" => {
                let sent = values.get(&s.name).cloned();
                let value = sent.clone().or_else(|| s.default.clone());
                if sent.is_none() && s.secret {
                    if let Some(present) = key_present
                        && !present.contains(&s.name)
                        && !s.required
                    {
                        continue;
                    }
                    if let Some(t) = &s.value_template {
                        let mut tleft = BTreeSet::new();
                        let filled = substitute_plain(t, &plan.settings, values, &mut tleft);
                        out.headers.insert(s.target_name.clone(), filled);
                    } else if s.name == s.target_name {
                        out.headers.entry(s.target_name.clone()).or_default();
                    }
                    if !out.header_keys.contains(&s.name) {
                        out.header_keys.push(s.name.clone());
                    }
                } else if let Some(t) = &s.value_template {
                    let mut tleft = BTreeSet::new();
                    let filled = substitute_plain(t, &plan.settings, values, &mut tleft);
                    out.headers.insert(s.target_name.clone(), filled);
                } else {
                    let v = value.unwrap_or_default();
                    if s.required && v.is_empty() {
                        return Err(format!("{} is required.", label_of(s)));
                    }
                    out.headers.insert(s.target_name.clone(), v);
                }
            }
            _ => {}
        }
    }
    if let Some(url) = &plan.url {
        let mut left = BTreeSet::new();
        out.url = Some(substitute_plain(url, &plan.settings, values, &mut left));
    }
    // Secrets in a URL or in an argument can't travel safely.
    if !left_env.is_empty() || !left_header.is_empty() {
        // The runtime replaces these from the keyring.
    }
    Ok(out)
}

fn label_of(s: &PlanSetting) -> String {
    if s.description.is_empty() {
        s.name.clone()
    } else {
        s.description.clone()
    }
}

/// The added entry made from a plan and its applied values.
pub fn into_added(plan: &ToolPlan, id: &str, applied: Applied) -> Added {
    Added {
        id: id.to_string(),
        title: plan.title.clone(),
        source: plan.source.clone(),
        registry_name: plan.registry_name.clone(),
        version: plan.version.clone(),
        pin: String::new(),
        kind: plan.kind.clone(),
        package: plan.package.clone(),
        command: applied.command,
        args: applied.args,
        env: applied.env,
        env_keys: applied.env_keys,
        url: applied.url,
        headers: applied.headers,
        header_keys: applied.header_keys,
        grants: applied.grants,
    }
}

/// Sets each setting's `local_note`: the director's one lookup when it
/// makes the plan (decision 5a, AI8b r1 F5). Secret settings are never
/// checked.
pub fn annotate_local_notes(plan: &mut ToolPlan) {
    for s in &mut plan.settings {
        s.local_note = !s.secret
            && s.default.as_deref().is_some_and(|v| {
                crate::tools::is_local_address_resolved(
                    v,
                    &s.name,
                    &s.description,
                    &s.format,
                    false,
                )
            });
    }
}

/// The notes under settings that point at the home network, from the
/// plan's `local_note` flags.
pub fn setting_notes(plan: &ToolPlan) -> BTreeMap<String, String> {
    let mut notes = BTreeMap::new();
    for s in &plan.settings {
        if s.local_note {
            notes.insert(
                s.name.clone(),
                "This points at your home network. The tool can't reach it unless you turn on Can reach programs on this computer and your home network.".into(),
            );
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(name: &str, target: &str, secret: bool, required: bool) -> PlanSetting {
        PlanSetting {
            name: name.into(),
            secret,
            required,
            target: target.into(),
            target_name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn optional_secrets_without_a_key_are_left_out_and_required_ones_are_kept() {
        let plan = ToolPlan {
            settings: vec![
                setting("X-API-Key", "header", true, false),
                setting("OTHER_KEY", "env", true, true),
            ],
            ..Default::default()
        };
        let present = BTreeSet::new();
        let a = apply_values_keyed(&plan, &BTreeMap::new(), None, Some(&present)).unwrap();
        assert!(!a.header_keys.contains(&"X-API-Key".to_string()));
        assert!(!a.headers.contains_key("X-API-Key"));
        assert!(a.env_keys.contains(&"OTHER_KEY".to_string()));
        // With the key present it is used.
        let mut present = BTreeSet::new();
        present.insert("X-API-Key".to_string());
        let b = apply_values_keyed(&plan, &BTreeMap::new(), None, Some(&present)).unwrap();
        assert!(b.header_keys.contains(&"X-API-Key".to_string()));
        // Unticked secret: the value goes in plain.
        let mut values = BTreeMap::new();
        values.insert("X-API-Key".into(), "plain-key".into());
        let c = apply_values_keyed(&plan, &values, None, Some(&present)).unwrap();
        assert_eq!(
            c.headers.get("X-API-Key").map(String::as_str),
            Some("plain-key")
        );
        assert!(!c.header_keys.contains(&"X-API-Key".to_string()));
    }

    #[test]
    fn secret_words_are_guessed() {
        assert!(looks_secret("X-API-Key", ""));
        assert!(looks_secret("FOO", "The access token"));
        assert!(looks_secret("DB_PASSWORD", ""));
        assert!(looks_secret("CLIENT_SECRET", ""));
        assert!(!looks_secret("TZ", "Time zone"));
    }

    #[test]
    fn header_templates_keep_their_plain_prefix_and_name_the_key() {
        let plan = ToolPlan {
            settings: vec![PlanSetting {
                name: "api_key".into(),
                secret: true,
                required: true,
                target: "header".into(),
                target_name: "Authorization".into(),
                value_template: Some("Bearer {api_key}".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut present = BTreeSet::new();
        present.insert("api_key".to_string());
        let a = apply_values_keyed(&plan, &BTreeMap::new(), None, Some(&present)).unwrap();
        assert_eq!(
            a.headers.get("Authorization").map(String::as_str),
            Some("Bearer {api_key}")
        );
        assert_eq!(a.header_keys, ["api_key"]);
    }

    #[test]
    fn local_defaults_get_the_note_and_public_ones_do_not() {
        let mut plan = ToolPlan::default();
        plan.settings.push(PlanSetting {
            name: "URL".into(),
            default: Some("http://192.168.1.2:8123".into()),
            ..Default::default()
        });
        plan.settings.push(PlanSetting {
            name: "PUB".into(),
            default: Some("https://example.com/mcp".into()),
            ..Default::default()
        });
        annotate_local_notes(&mut plan);
        let notes = setting_notes(&plan);
        assert!(
            notes
                .get("URL")
                .unwrap()
                .contains("Can reach programs on this computer")
        );
        assert!(!notes.contains_key("PUB"));
    }
}
