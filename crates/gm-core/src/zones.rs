// SPDX-License-Identifier: GPL-3.0-or-later
//! Time zones for Settings → Time & language
//! (gimbal-manager-prompts/M12-time-and-language.md, LT6): tzdata's
//! `zone.tab` (one line per country and zone, so Stockholm is Sweden's, not
//! Berlin's as `zone1970.tab` has it) with `iso3166.tab`'s country names,
//! searched by city, country or zone name. Extra country names (glibc's
//! "United Kingdom" for tzdata's "Britain (UK)") can be added for the
//! search. No D-Bus, no GTK.

use std::collections::HashMap;

use crate::locales::fold;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Zone {
    /// "Europe/Paris".
    pub id: String,
    /// "Paris".
    pub city: String,
    /// "France".
    pub country: String,
    /// "FR".
    pub code: String,
    /// tzdata's note: "Eastern (most areas)".
    pub comment: String,
    /// Other names the search knows the country by.
    pub also: Vec<String>,
}

impl Zone {
    /// The list's row: "Paris", "France"; "New York", "United States ·
    /// Eastern (most areas)".
    pub fn row(&self) -> (String, String) {
        let mut sub = self.country.clone();
        if !self.comment.is_empty() {
            sub.push_str(" · ");
            sub.push_str(&self.comment);
        }
        (self.city.clone(), sub)
    }

    pub fn matches(&self, query: &str) -> bool {
        let q = fold(query.trim());
        if q.is_empty() {
            return true;
        }
        let words = [
            &self.id,
            &self.city,
            &self.country,
            &self.code,
            &self.comment,
        ];
        words.iter().any(|s| fold(s).contains(&q)) || self.also.iter().any(|s| fold(s).contains(&q))
    }
}

/// "Buenos Aires" from "America/Argentina/Buenos_Aires".
pub fn city(id: &str) -> String {
    id.rsplit('/').next().unwrap_or(id).replace('_', " ")
}

/// Reads `zone.tab` with `iso3166.tab`'s names, by city. UTC is added.
pub fn parse(zone_tab: &str, iso3166: &str) -> Vec<Zone> {
    let names: HashMap<&str, &str> = iso3166
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .map(|(c, n)| (c.trim(), n.trim()))
        .collect();
    let mut out: Vec<Zone> = zone_tab
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let (code, id) = (f.first()?.trim(), f.get(2)?.trim());
            Some(Zone {
                id: id.to_string(),
                city: city(id),
                country: names.get(code).copied().unwrap_or(code).to_string(),
                code: code.to_string(),
                comment: f.get(3).map(|c| c.trim().to_string()).unwrap_or_default(),
                also: Vec::new(),
            })
        })
        .collect();
    out.push(Zone {
        id: "UTC".into(),
        city: "UTC".into(),
        country: "Coordinated Universal Time".into(),
        ..Zone::default()
    });
    out.sort_by(|a, b| fold(&a.city).cmp(&fold(&b.city)).then(a.id.cmp(&b.id)));
    out
}

/// Adds other names for countries (code → names), e.g. from glibc's
/// locales; the first one becomes the shown name when tzdata's is a
/// shortening ("Britain (UK)").
pub fn add_names(zones: &mut [Zone], names: &HashMap<String, Vec<String>>) {
    for z in zones {
        if let Some(more) = names.get(&z.code) {
            for n in more {
                if !n.is_empty() && *n != z.country && !z.also.contains(n) {
                    z.also.push(n.clone());
                }
            }
            if z.country.contains('(')
                && let Some(first) = more.first()
            {
                let old = std::mem::replace(&mut z.country, first.clone());
                z.also.push(old);
            }
        }
    }
}

pub fn search<'a>(zones: &'a [Zone], query: &str) -> Vec<&'a Zone> {
    zones.iter().filter(|z| z.matches(query)).collect()
}

/// "UTC+1", "UTC−5", "UTC+5:30", "UTC".
pub fn offset_words(secs: i32) -> String {
    if secs == 0 {
        return "UTC".into();
    }
    let sign = if secs < 0 { '−' } else { '+' };
    let m = secs.unsigned_abs() / 60;
    let (h, m) = (m / 60, m % 60);
    if m == 0 {
        format!("UTC{sign}{h}")
    } else {
        format!("UTC{sign}{h}:{m:02}")
    }
}

/// A zone name gimbald and timedated accept: tzdata's form, nothing that
/// climbs out of the zone folder.
pub fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() < 64
        && !id.starts_with('/')
        && !id.split('/').any(|p| p.is_empty() || p == "." || p == "..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/_-+".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zones() -> Vec<Zone> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/zoneinfo");
        parse(
            &std::fs::read_to_string(dir.join("zone.tab")).unwrap(),
            &std::fs::read_to_string(dir.join("iso3166.tab")).unwrap(),
        )
    }

    #[test]
    fn zones_are_found_by_city_country_and_name() {
        let z = zones();
        let ids = |q: &str| -> Vec<String> { search(&z, q).iter().map(|z| z.id.clone()).collect() };
        assert_eq!(ids("paris"), vec!["Europe/Paris"]);
        assert_eq!(ids("Sweden"), vec!["Europe/Stockholm"]);
        assert_eq!(ids("buenos"), vec!["America/Argentina/Buenos_Aires"]);
        assert_eq!(ids("Europe/Berlin"), vec!["Europe/Berlin"]);
        assert_eq!(ids("utc"), vec!["UTC"]);
        assert!(ids("United States").contains(&"America/New_York".to_string()));
        let ny = z.iter().find(|z| z.id == "America/New_York").unwrap();
        assert_eq!(
            ny.row(),
            (
                "New York".into(),
                "United States · Eastern (most areas)".into()
            )
        );
        // By city: Anchorage first, Tokyo near the end.
        assert_eq!(z[0].id, "America/Anchorage");
        assert_eq!(search(&z, "").len(), z.len());
    }

    #[test]
    fn other_country_names_are_searched_and_shown() {
        let mut z = zones();
        let mut names = HashMap::new();
        names.insert("GB".to_string(), vec!["United Kingdom".to_string()]);
        names.insert(
            "DE".to_string(),
            vec!["Germany".to_string(), "Deutschland".to_string()],
        );
        add_names(&mut z, &names);
        let london = z.iter().find(|z| z.id == "Europe/London").unwrap();
        assert_eq!(london.country, "United Kingdom");
        assert!(london.matches("britain"));
        assert!(london.matches("united kingdom"));
        assert!(
            search(&z, "deutschland")
                .iter()
                .any(|z| z.id == "Europe/Berlin")
        );
    }

    #[test]
    fn offsets_and_names_in_words() {
        assert_eq!(offset_words(0), "UTC");
        assert_eq!(offset_words(3600), "UTC+1");
        assert_eq!(offset_words(-5 * 3600), "UTC−5");
        assert_eq!(offset_words(5 * 3600 + 1800), "UTC+5:30");
        assert_eq!(offset_words(5 * 3600 + 2700), "UTC+5:45");
        assert_eq!(city("America/Argentina/Buenos_Aires"), "Buenos Aires");
        assert!(id_ok("America/Argentina/Buenos_Aires"));
        assert!(id_ok("Etc/GMT+5"));
        assert!(id_ok("UTC"));
        assert!(!id_ok("../etc/passwd"));
        assert!(!id_ok("/Europe/Paris"));
        assert!(!id_ok("Europe//Paris"));
        assert!(!id_ok("Europe/Paris\n"));
    }
}
