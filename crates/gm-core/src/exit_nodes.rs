// SPDX-License-Identifier: GPL-3.0-or-later
//! Exit nodes by region, and the fastest Mullvad server in a country
//! (gimbal-manager-prompts/M35-exit-node-picker.md).
//!
//! - **Regions** (EN1): Tailscale gives each Mullvad server a country but no
//!   continent, so the regions are this file's table.
//! - **The fastest server** (EN2): a few servers per country are pinged at
//!   their public address (`tailscale ping` can't reach Mullvad's
//!   WireGuard-only servers; a plain `ping` can, without root). The public
//!   addresses come from `tailscale debug netmap`, read only for
//!   WireGuard-only peers (Mullvad's), never for the person's own devices.
//! - **When nothing could be timed**: the city nearest the server
//!   `tailscale exit-node suggest` names (Tailscale picks that one from how
//!   fast its own relays answer), else Tailscale's fixed ranking
//!   (`Priority`, the same for everyone). Never location services: nothing
//!   here uses geoclue, and where the person is stays in memory for the
//!   pick only.
//! - **The bar** (EN4): Noctalia's lists as `noctalia msg config-get` prints
//!   them, and the lane with or without Gimbal's tile.
//!
//! No GTK, no D-Bus, no commands run: gm-system runs them.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::tailscale::{Backend, ExitNode, Status};

/// Gimbal's Noctalia plugin and the name its tile has in a bar lane
/// (`[widget.exit-node]` in gimbal-nix's gimbal.toml).
pub const PLUGIN_ID: &str = "kyle/gimbal-exit-node";
pub const BAR_WIDGET: &str = "exit-node";
/// The lanes of Noctalia's main bar.
pub const LANES: [&str; 3] = ["bar.main.start", "bar.main.center", "bar.main.end"];

/// At most this many servers per city are timed, and this many in all.
pub const PER_CITY: usize = 2;
pub const MAX_CANDIDATES: usize = 24;
/// Times this close count as a tie, which Tailscale's ranking breaks.
pub const TIE_MS: f64 = 2.0;
/// How long a country's pick is reused.
pub const CACHE_SECS: u64 = 600;

/// `ping`'s arguments for one server: three quick pings, a second's wait
/// each (0.2 s apart is the shortest a user may ask for).
pub fn ping_args(addr: &str) -> Vec<String> {
    ["-n", "-q", "-c", "3", "-i", "0.2", "-W", "1", addr]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum Region {
    NorthAmerica,
    CentralSouthAmerica,
    Europe,
    MiddleEast,
    Africa,
    Asia,
    Oceania,
    Other,
}

impl Region {
    /// In the order the lists show them.
    pub const ALL: [Region; 8] = [
        Region::NorthAmerica,
        Region::CentralSouthAmerica,
        Region::Europe,
        Region::MiddleEast,
        Region::Africa,
        Region::Asia,
        Region::Oceania,
        Region::Other,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Region::NorthAmerica => "North America",
            Region::CentralSouthAmerica => "Central & South America",
            Region::Europe => "Europe",
            Region::MiddleEast => "Middle East",
            Region::Africa => "Africa",
            Region::Asia => "Asia",
            Region::Oceania => "Oceania",
            Region::Other => "Other",
        }
    }
}

/// A country's region by its two-letter code. Mullvad's 49 countries (Dec
/// 10, 2026) are all here, with their likely neighbours; a new one shows
/// under "Other" until it's added.
pub fn region(code: &str) -> Region {
    match code.to_ascii_uppercase().as_str() {
        "US" | "CA" | "MX" => Region::NorthAmerica,
        "AR" | "BO" | "BR" | "CL" | "CO" | "CR" | "EC" | "GT" | "PA" | "PE" | "PY" | "UY"
        | "VE" => Region::CentralSouthAmerica,
        "AL" | "AT" | "BA" | "BE" | "BG" | "CH" | "CY" | "CZ" | "DE" | "DK" | "EE" | "ES"
        | "FI" | "FR" | "GB" | "GR" | "HR" | "HU" | "IE" | "IS" | "IT" | "LT" | "LU" | "LV"
        | "MD" | "ME" | "MK" | "MT" | "NL" | "NO" | "PL" | "PT" | "RO" | "RS" | "SE" | "SI"
        | "SK" | "UA" => Region::Europe,
        "AE" | "BH" | "IL" | "JO" | "KW" | "OM" | "QA" | "SA" | "TR" => Region::MiddleEast,
        "EG" | "GH" | "KE" | "MA" | "NG" | "TN" | "ZA" => Region::Africa,
        "BD" | "HK" | "ID" | "IN" | "JP" | "KH" | "KR" | "KZ" | "LK" | "MY" | "PH" | "PK"
        | "SG" | "TH" | "TW" | "VN" => Region::Asia,
        "AU" | "NZ" => Region::Oceania,
        _ => Region::Other,
    }
}

/// A city's servers, best first (Tailscale's ranking, then online).
#[derive(Debug, Clone, PartialEq)]
pub struct City {
    pub name: String,
    pub servers: Vec<ExitNode>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Country {
    pub code: String,
    pub name: String,
    pub cities: Vec<City>,
    /// The exit node in use is here.
    pub current: bool,
}

impl Country {
    /// The country's states (the USA's: Mullvad names US cities "Miami, FL"),
    /// alphabetical by name, each as its own area with the code "US-FL" and
    /// the name "Florida". Empty for a country whose cities don't all name
    /// a state.
    pub fn states(&self) -> Vec<Country> {
        if !self.code.eq_ignore_ascii_case("US") || self.cities.is_empty() {
            return Vec::new();
        }
        let mut by_state: BTreeMap<&'static str, Vec<City>> = BTreeMap::new();
        for c in &self.cities {
            match state_of(&c.name) {
                Some(st) => by_state.entry(st).or_default().push(c.clone()),
                None => return Vec::new(),
            }
        }
        let mut out: Vec<Country> = by_state
            .into_iter()
            .map(|(st, cities)| Country {
                code: format!("{}-{st}", self.code.to_ascii_uppercase()),
                name: state_name(st).unwrap_or(st).to_string(),
                current: cities.iter().any(|c| c.servers.iter().any(|n| n.current)),
                cities,
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    pub fn servers(&self) -> usize {
        self.cities.iter().map(|c| c.servers.len()).sum()
    }

    /// The city in use, if it's here.
    pub fn current_city(&self) -> Option<&City> {
        self.cities
            .iter()
            .find(|c| c.servers.iter().any(|n| n.current))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RegionGroup {
    pub region: Region,
    pub countries: Vec<Country>,
}

/// Mullvad's servers: region (in `Region::ALL` order) → country
/// (alphabetical) → city (alphabetical). Empty regions are left out.
pub fn by_region(s: &Status) -> Vec<RegionGroup> {
    let mut groups: BTreeMap<Region, Vec<Country>> = BTreeMap::new();
    for (name, cities) in s.mullvad() {
        let code = cities
            .values()
            .flatten()
            .find_map(|n| n.location.as_ref().map(|l| l.country_code.clone()))
            .unwrap_or_default();
        let cities: Vec<City> = cities
            .into_iter()
            .map(|(city, nodes)| City {
                name: city,
                servers: nodes.into_iter().cloned().collect(),
            })
            .collect();
        let current = cities.iter().any(|c| c.servers.iter().any(|n| n.current));
        groups.entry(region(&code)).or_default().push(Country {
            code,
            name,
            cities,
            current,
        });
    }
    groups
        .into_iter()
        .map(|(region, countries)| RegionGroup { region, countries })
        .collect()
}

/// A country by its code ("US"), or one of its states ("US-FL").
pub fn country(s: &Status, code: &str) -> Option<Country> {
    let (cc, state) = match code.split_once('-') {
        Some((cc, st)) => (cc, Some(st)),
        None => (code, None),
    };
    let c = by_region(s)
        .into_iter()
        .flat_map(|g| g.countries)
        .find(|c| c.code.eq_ignore_ascii_case(cc))?;
    match state {
        None => Some(c),
        Some(_) => c
            .states()
            .into_iter()
            .find(|st| st.code.eq_ignore_ascii_case(code)),
    }
}

/// The USA's states and DC by their two-letter codes.
const STATES: [(&str, &str); 51] = [
    ("AL", "Alabama"),
    ("AK", "Alaska"),
    ("AZ", "Arizona"),
    ("AR", "Arkansas"),
    ("CA", "California"),
    ("CO", "Colorado"),
    ("CT", "Connecticut"),
    ("DE", "Delaware"),
    ("DC", "Washington DC"),
    ("FL", "Florida"),
    ("GA", "Georgia"),
    ("HI", "Hawaii"),
    ("ID", "Idaho"),
    ("IL", "Illinois"),
    ("IN", "Indiana"),
    ("IA", "Iowa"),
    ("KS", "Kansas"),
    ("KY", "Kentucky"),
    ("LA", "Louisiana"),
    ("ME", "Maine"),
    ("MD", "Maryland"),
    ("MA", "Massachusetts"),
    ("MI", "Michigan"),
    ("MN", "Minnesota"),
    ("MS", "Mississippi"),
    ("MO", "Missouri"),
    ("MT", "Montana"),
    ("NE", "Nebraska"),
    ("NV", "Nevada"),
    ("NH", "New Hampshire"),
    ("NJ", "New Jersey"),
    ("NM", "New Mexico"),
    ("NY", "New York"),
    ("NC", "North Carolina"),
    ("ND", "North Dakota"),
    ("OH", "Ohio"),
    ("OK", "Oklahoma"),
    ("OR", "Oregon"),
    ("PA", "Pennsylvania"),
    ("RI", "Rhode Island"),
    ("SC", "South Carolina"),
    ("SD", "South Dakota"),
    ("TN", "Tennessee"),
    ("TX", "Texas"),
    ("UT", "Utah"),
    ("VT", "Vermont"),
    ("VA", "Virginia"),
    ("WA", "Washington"),
    ("WV", "West Virginia"),
    ("WI", "Wisconsin"),
    ("WY", "Wyoming"),
];

/// A US state's name by its code.
pub fn state_name(code: &str) -> Option<&'static str> {
    STATES
        .iter()
        .find(|(c, _)| c.eq_ignore_ascii_case(code))
        .map(|(_, n)| *n)
}

/// The state a US city name ends with ("Miami, FL" → "FL"; Mullvad writes
/// "Washington DC" without the comma).
pub fn state_of(city: &str) -> Option<&'static str> {
    let tail = match city.rsplit_once(',') {
        Some((_, t)) => t.trim(),
        None if city.trim().ends_with(" DC") => "DC",
        None => return None,
    };
    STATES.iter().find(|(c, _)| *c == tail).map(|(c, _)| *c)
}

/// The search over a country's cities: the city, the country, their codes,
/// or (in the USA) the state's name or code.
pub fn city_matches(city: &City, text: &str) -> bool {
    let Some(l) = city.servers.first().and_then(|n| n.location.as_ref()) else {
        return false;
    };
    if Status::matches(l, text) {
        return true;
    }
    let t = text.trim().to_lowercase();
    l.country_code.eq_ignore_ascii_case("US")
        && state_of(&city.name).is_some_and(|st| {
            st.eq_ignore_ascii_case(&t)
                || state_name(st).is_some_and(|n| n.to_lowercase().contains(&t))
        })
}

fn priority(n: &ExitNode) -> i64 {
    n.location.as_ref().map(|l| l.priority).unwrap_or(0)
}

/// The servers to time in a country: online ones only, one per city first
/// (so a small city near the person isn't left out), then a second per city
/// while there's room; the biggest cities first in each round. At most
/// `PER_CITY` per city and `MAX_CANDIDATES` in all.
pub fn candidates(country: &Country) -> Vec<ExitNode> {
    let mut cities: Vec<Vec<&ExitNode>> = country
        .cities
        .iter()
        .map(|c| c.servers.iter().filter(|n| n.online).collect::<Vec<_>>())
        .filter(|l| !l.is_empty())
        .collect();
    // Stable: cities with the same number of servers stay alphabetical.
    cities.sort_by_key(|l| std::cmp::Reverse(l.len()));
    let mut out = Vec::new();
    for round in 0..PER_CITY {
        for list in &cities {
            if out.len() >= MAX_CANDIDATES {
                return out;
            }
            if let Some(n) = list.get(round) {
                out.push((*n).clone());
            }
        }
    }
    out
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct NetmapPeer {
    addresses: Option<Vec<String>>,
    endpoints: Option<Vec<String>>,
    is_wire_guard_only: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct Netmap {
    peers: Option<Vec<NetmapPeer>>,
}

/// An `ip:port` or `[ipv6]:port` endpoint's IPv4 address.
fn ipv4_of(endpoint: &str) -> Option<String> {
    if endpoint.starts_with('[') {
        return None;
    }
    let (ip, _) = endpoint.rsplit_once(':')?;
    ip.parse::<std::net::Ipv4Addr>().ok().map(|a| a.to_string())
}

/// `tailscale debug netmap`: each WireGuard-only peer's Tailscale IPv4
/// address → its public IPv4 address. Other peers (the person's own
/// devices) are skipped.
pub fn endpoints(netmap_json: &str) -> Result<HashMap<String, String>, String> {
    let n: Netmap =
        serde_json::from_str(netmap_json).map_err(|e| format!("Tailscale's netmap: {e}"))?;
    let mut out = HashMap::new();
    for p in n.peers.unwrap_or_default() {
        if p.is_wire_guard_only != Some(true) {
            continue;
        }
        let Some(ts_ip) = p
            .addresses
            .unwrap_or_default()
            .iter()
            .filter_map(|a| a.split('/').next())
            .find(|a| a.parse::<std::net::Ipv4Addr>().is_ok())
            .map(str::to_string)
        else {
            continue;
        };
        if let Some(public) = p
            .endpoints
            .unwrap_or_default()
            .iter()
            .find_map(|e| ipv4_of(e))
        {
            out.insert(ts_ip, public);
        }
    }
    Ok(out)
}

/// The average from `ping -q`'s summary ("rtt min/avg/max/mdev =
/// 18.5/20.7/23.2/1.9 ms", or busybox's "round-trip min/avg/max = …").
pub fn ping_average(out: &str) -> Option<f64> {
    let line = out.lines().find(|l| l.contains("min/avg/max"))?;
    let values = line.split('=').nth(1)?.trim();
    values.split('/').nth(1)?.trim().parse().ok()
}

/// The fastest of the timed servers (`times`: Tailscale IP → ms). Times
/// within `TIE_MS` of the fastest are a tie, which Tailscale's ranking
/// breaks.
pub fn fastest(candidates: &[ExitNode], times: &HashMap<String, f64>) -> Option<(ExitNode, f64)> {
    let timed: Vec<(&ExitNode, f64)> = candidates
        .iter()
        .filter_map(|n| times.get(&n.ip).map(|t| (n, *t)))
        .filter(|(_, t)| t.is_finite())
        .collect();
    let best = timed.iter().map(|(_, t)| *t).fold(f64::INFINITY, f64::min);
    timed
        .into_iter()
        .filter(|(_, t)| *t <= best + TIE_MS)
        .max_by(|(a, ta), (b, tb)| {
            priority(a)
                .cmp(&priority(b))
                .then(tb.partial_cmp(ta).unwrap_or(std::cmp::Ordering::Equal))
        })
        .map(|(n, t)| (n.clone(), t))
}

/// The server `tailscale exit-node suggest` names, from its first line
/// ("Suggested exit node: us-mia-wg-002.mullvad.ts.net.").
pub fn suggested(out: &str) -> Option<String> {
    let name = out
        .lines()
        .find_map(|l| l.trim().strip_prefix("Suggested exit node:"))?
        .trim()
        .trim_end_matches('.')
        .to_string();
    (!name.is_empty()).then_some(name)
}

/// Where a server named by `suggest` is: (latitude, longitude), if
/// Tailscale gave its city's place.
pub fn place_of(s: &Status, name: &str) -> Option<(f64, f64)> {
    let host = name.split('.').next()?;
    s.nodes
        .iter()
        .find(|n| n.name == host)
        .and_then(|n| n.location.as_ref())
        .map(|l| (l.latitude, l.longitude))
        .filter(|&(lat, lon)| lat != 0.0 || lon != 0.0)
}

/// Great-circle distance in km.
pub fn distance_km(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (la1, lo1) = (a.0.to_radians(), a.1.to_radians());
    let (la2, lo2) = (b.0.to_radians(), b.1.to_radians());
    let h = ((la2 - la1) / 2.0).sin().powi(2)
        + la1.cos() * la2.cos() * ((lo2 - lo1) / 2.0).sin().powi(2);
    2.0 * 6371.0 * h.sqrt().asin()
}

fn best_online(servers: &[ExitNode]) -> Option<&ExitNode> {
    servers.iter().find(|n| n.online)
}

/// The best online server of the country's city nearest `from`.
pub fn nearest(country: &Country, from: (f64, f64)) -> Option<ExitNode> {
    country
        .cities
        .iter()
        .filter_map(|c| {
            let best = best_online(&c.servers)?;
            let l = c.servers.iter().find_map(|n| n.location.as_ref())?;
            if l.latitude == 0.0 && l.longitude == 0.0 {
                return None;
            }
            Some((best, distance_km(from, (l.latitude, l.longitude))))
        })
        .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(n, _)| n.clone())
}

/// Tailscale's ranking over the whole country: the highest `Priority` that's
/// online.
pub fn ranked(country: &Country) -> Option<ExitNode> {
    country
        .cities
        .iter()
        .flat_map(|c| c.servers.iter())
        .filter(|n| n.online)
        .max_by(|a, b| priority(a).cmp(&priority(b)).then(b.name.cmp(&a.name)))
        .cloned()
}

/// How a server was chosen when nothing could be timed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fallback {
    /// The city nearest the server Tailscale suggests.
    Nearest,
    /// Tailscale's fixed ranking.
    Ranking,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub node: ExitNode,
    pub ms: Option<f64>,
    pub fallback: Option<Fallback>,
}

/// EN2's choice in a country: the fastest timed server; else the city
/// nearest `from`; else Tailscale's ranking.
pub fn decide(
    country: &Country,
    candidates: &[ExitNode],
    times: &HashMap<String, f64>,
    from: Option<(f64, f64)>,
) -> Option<Pick> {
    if let Some((node, ms)) = fastest(candidates, times) {
        return Some(Pick {
            node,
            ms: Some(ms),
            fallback: None,
        });
    }
    if let Some(node) = from.and_then(|f| nearest(country, f)) {
        return Some(Pick {
            node,
            ms: None,
            fallback: Some(Fallback::Nearest),
        });
    }
    ranked(country).map(|node| Pick {
        node,
        ms: None,
        fallback: Some(Fallback::Ranking),
    })
}

/// "Mullvad: Miami, FL, USA" or the device's name.
pub fn place_words(n: &ExitNode) -> String {
    match &n.location {
        Some(l) => format!("Mullvad: {}, {}", l.city, l.country),
        None => n.name.clone(),
    }
}

/// What the Exit node row says after a pick.
pub fn pick_words(n: &ExitNode, ms: Option<f64>, fallback: Option<Fallback>) -> String {
    let place = place_words(n);
    match (ms, fallback) {
        (Some(ms), _) => format!("{place} · {} ms", ms.round() as i64),
        (None, Some(Fallback::Nearest)) => {
            format!("{place} (couldn't time the servers; used the nearest city)")
        }
        (None, Some(Fallback::Ranking)) => {
            format!("{place} (couldn't time the servers; used Tailscale's ranking)")
        }
        (None, None) => place,
    }
}

/// One country's last pick, reused for `CACHE_SECS` (the server, never where
/// the person is).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cached {
    pub ip: String,
    #[serde(default)]
    pub ms: Option<f64>,
    #[serde(default)]
    pub fallback: Option<Fallback>,
    /// Seconds since the Unix epoch.
    pub at: u64,
}

/// Country code → its last pick (`~/.cache/gimbal-manager/exit-nodes.json`).
pub type Cache = BTreeMap<String, Cached>;

/// A pick still fresh at `now` whose server is still online here. Only timed
/// picks are reused: a fallback is tried again.
pub fn from_cache(cache: &Cache, country: &Country, now: u64) -> Option<Pick> {
    let c = cache.get(&country.code.to_ascii_uppercase())?;
    if c.ms.is_none() || now.saturating_sub(c.at) >= CACHE_SECS {
        return None;
    }
    let node = country
        .cities
        .iter()
        .flat_map(|c| c.servers.iter())
        .find(|n| n.ip == c.ip && n.online)?;
    Some(Pick {
        node: node.clone(),
        ms: c.ms,
        fallback: c.fallback,
    })
}

/// The cache's text read back; anything unreadable is an empty cache.
pub fn read_cache(text: &str) -> Cache {
    serde_json::from_str(text).unwrap_or_default()
}

/// The milliseconds a fresh cache entry has for the exit node in use.
pub fn cached_ms(cache: &Cache, ip: &str, now: u64) -> Option<f64> {
    cache
        .values()
        .find(|c| c.ip == ip && now.saturating_sub(c.at) < CACHE_SECS)
        .and_then(|c| c.ms)
}

// `gimbal-manager --exit-node …`'s answers (EN5), read by the bar's tile.

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Current {
    pub name: String,
    pub ip: String,
    pub country: String,
    pub country_code: String,
    pub city: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Fallback>,
}

impl Current {
    pub fn of(n: &ExitNode, ms: Option<f64>, fallback: Option<Fallback>) -> Current {
        let l = n.location.clone().unwrap_or_default();
        Current {
            name: n.name.clone(),
            ip: n.ip.clone(),
            country: l.country,
            country_code: l.country_code,
            city: l.city,
            ms,
            fallback,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatusOut {
    /// Tailscale is connected.
    pub running: bool,
    pub current: Option<Current>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lan_access: Option<bool>,
    /// "Exit node: Miami, FL, USA · 21 ms", "Exit node: off".
    pub words: String,
}

/// The tile's tooltip and the panel's first line.
pub fn status_words(current: Option<&ExitNode>, ms: Option<f64>, fb: Option<Fallback>) -> String {
    match current {
        None => "Exit node: off".into(),
        Some(n) => {
            let w = pick_words(n, ms, fb);
            format!("Exit node: {}", w.strip_prefix("Mullvad: ").unwrap_or(&w))
        }
    }
}

pub fn status_out(
    s: Option<&Status>,
    lan: Option<bool>,
    ms: Option<f64>,
    fb: Option<Fallback>,
) -> StatusOut {
    let running = s.is_some_and(|s| s.backend == Backend::Running);
    let current = s.filter(|_| running).and_then(|s| s.current());
    StatusOut {
        running,
        current: current.map(|n| Current::of(n, ms, fb)),
        lan_access: lan.filter(|_| running),
        words: status_words(current, ms, fb),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OwnOut {
    pub name: String,
    pub ip: String,
    pub online: bool,
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CountryOut {
    pub code: String,
    pub name: String,
    pub cities: usize,
    pub servers: usize,
    pub current: bool,
    /// The city in use, when it's here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    /// The USA's states, each with a code like "US-FL" for `fastest`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub states: Vec<CountryOut>,
}

fn country_out(c: &Country) -> CountryOut {
    CountryOut {
        code: c.code.clone(),
        name: c.name.clone(),
        cities: c.cities.len(),
        servers: c.servers(),
        current: c.current,
        city: c.current_city().map(|x| x.name.clone()),
        states: c.states().iter().map(country_out).collect(),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RegionOut {
    pub name: String,
    pub countries: Vec<CountryOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ListOut {
    #[serde(flatten)]
    pub status: StatusOut,
    pub own: Vec<OwnOut>,
    pub regions: Vec<RegionOut>,
}

pub fn list_out(
    s: Option<&Status>,
    lan: Option<bool>,
    ms: Option<f64>,
    fb: Option<Fallback>,
) -> ListOut {
    let status = status_out(s, lan, ms, fb);
    let (own, regions) = match s.filter(|_| status.running) {
        None => (Vec::new(), Vec::new()),
        Some(s) => (
            s.own()
                .into_iter()
                .map(|n| OwnOut {
                    name: n.name.clone(),
                    ip: n.ip.clone(),
                    online: n.online,
                    current: n.current,
                })
                .collect(),
            by_region(s)
                .into_iter()
                .map(|g| RegionOut {
                    name: g.region.name().into(),
                    countries: g.countries.iter().map(country_out).collect(),
                })
                .collect(),
        ),
    };
    ListOut {
        status,
        own,
        regions,
    }
}

// Noctalia's lists (EN4).

/// A list as `noctalia msg config-get` prints it: `[ 'tray', 'network' ]`.
pub fn parse_list(text: &str) -> Option<Vec<String>> {
    let inner = text.trim().strip_prefix('[')?.strip_suffix(']')?.trim();
    if inner.is_empty() {
        return Some(Vec::new());
    }
    inner
        .split(',')
        .map(|item| {
            let t = item.trim();
            t.strip_prefix('\'')
                .and_then(|t| t.strip_suffix('\''))
                .or_else(|| t.strip_prefix('"').and_then(|t| t.strip_suffix('"')))
                .map(str::to_string)
        })
        .collect()
}

/// A list for `noctalia msg config-set`: `['tray', 'network']`.
pub fn list_text(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|i| format!("'{i}'")).collect();
    format!("[{}]", quoted.join(", "))
}

/// The lane with Gimbal's tile right after `network` (first when there's
/// no `network`); unchanged when it's already there.
pub fn lane_with(lane: &[String]) -> Vec<String> {
    if lane.iter().any(|w| w == BAR_WIDGET) {
        return lane.to_vec();
    }
    let at = lane
        .iter()
        .position(|w| w == "network")
        .map(|i| i + 1)
        .unwrap_or(0);
    let mut out = lane.to_vec();
    out.insert(at, BAR_WIDGET.to_string());
    out
}

/// The lane without Gimbal's tile.
pub fn lane_without(lane: &[String]) -> Vec<String> {
    lane.iter().filter(|w| *w != BAR_WIDGET).cloned().collect()
}

/// The tests' status: Kyle's real shape cut down (Dec 10, 2026), with places,
/// two Miami servers, Atlanta, Chicago ranked highest, an offline server,
/// Dallas and Houston (a state with two cities), Sweden and one of the
/// person's own devices.
#[doc(hidden)]
pub mod testing {
    pub const STATUS: &str = r#"{
  "BackendState": "Running", "AuthURL": "",
  "Self": {"ID": "nSELF", "HostName": "desk", "TailscaleIPs": ["100.64.0.1"], "Online": true},
  "CurrentTailnet": {"Name": "ada@example.com"},
  "Peer": {
    "k1": {"ID": "nHOME", "HostName": "home-server", "TailscaleIPs": ["100.64.0.2"], "Online": true, "ExitNodeOption": true},
    "k2": {"ID": "nMIA1", "HostName": "us-mia-wg-001", "TailscaleIPs": ["100.80.0.1"], "Online": true, "ExitNodeOption": true, "Location": {"Country": "USA", "CountryCode": "US", "City": "Miami, FL", "CityCode": "MIA", "Latitude": 25.7617, "Longitude": -80.1918, "Priority": 100}},
    "k3": {"ID": "nMIA2", "HostName": "us-mia-wg-002", "TailscaleIPs": ["100.80.0.2"], "Online": true, "ExitNodeOption": true, "Location": {"Country": "USA", "CountryCode": "US", "City": "Miami, FL", "CityCode": "MIA", "Latitude": 25.7617, "Longitude": -80.1918, "Priority": 100}},
    "k4": {"ID": "nATL1", "HostName": "us-atl-wg-001", "TailscaleIPs": ["100.80.1.1"], "Online": true, "ExitNodeOption": true, "Location": {"Country": "USA", "CountryCode": "US", "City": "Atlanta, GA", "CityCode": "ATL", "Latitude": 33.749, "Longitude": -84.388, "Priority": 100}},
    "k5": {"ID": "nCHI1", "HostName": "us-chi-wg-301", "TailscaleIPs": ["100.80.2.1"], "Online": true, "ExitNodeOption": true, "Location": {"Country": "USA", "CountryCode": "US", "City": "Chicago, IL", "CityCode": "CHI", "Latitude": 41.8781, "Longitude": -87.6298, "Priority": 200}},
    "k6": {"ID": "nCHI2", "HostName": "us-chi-wg-302", "TailscaleIPs": ["100.80.2.2"], "Online": false, "ExitNodeOption": true, "Location": {"Country": "USA", "CountryCode": "US", "City": "Chicago, IL", "CityCode": "CHI", "Latitude": 41.8781, "Longitude": -87.6298, "Priority": 300}},
    "k8": {"ID": "nDAL1", "HostName": "us-dal-wg-001", "TailscaleIPs": ["100.80.3.1"], "Online": true, "ExitNodeOption": true, "Location": {"Country": "USA", "CountryCode": "US", "City": "Dallas, TX", "CityCode": "DAL", "Latitude": 32.7767, "Longitude": -96.797, "Priority": 100}},
    "k9": {"ID": "nHOU1", "HostName": "us-hou-wg-001", "TailscaleIPs": ["100.80.4.1"], "Online": true, "ExitNodeOption": true, "Location": {"Country": "USA", "CountryCode": "US", "City": "Houston, TX", "CityCode": "HOU", "Latitude": 29.7604, "Longitude": -95.3698, "Priority": 100}},
    "k7": {"ID": "nSTO1", "HostName": "se-sto-wg-001", "TailscaleIPs": ["100.81.0.1"], "Online": true, "ExitNode": true, "ExitNodeOption": true, "Location": {"Country": "Sweden", "CountryCode": "SE", "City": "Stockholm", "CityCode": "STO", "Latitude": 59.3293, "Longitude": 18.0686, "Priority": 100}}
  }
}"#;

    /// `tailscale debug netmap` for the same servers (public addresses from
    /// the documentation ranges), plus the person's own device, whose
    /// addresses must never be read.
    pub const NETMAP: &str = r#"{"Peers": [
  {"Name": "home-server.example.ts.net.", "Addresses": ["100.64.0.2/32"], "Endpoints": ["198.51.100.7:41641", "192.168.1.5:41641"]},
  {"Name": "us-mia-wg-001.mullvad.ts.net.", "Addresses": ["100.80.0.1/32", "fd7a::1/128"], "Endpoints": ["192.0.2.1:51820", "[2001:db8::1]:51820"], "IsWireGuardOnly": true},
  {"Name": "us-mia-wg-002.mullvad.ts.net.", "Addresses": ["100.80.0.2/32"], "Endpoints": ["[2001:db8::2]:51820", "192.0.2.2:51820"], "IsWireGuardOnly": true},
  {"Name": "us-atl-wg-001.mullvad.ts.net.", "Addresses": ["100.80.1.1/32"], "Endpoints": ["192.0.2.11:51820"], "IsWireGuardOnly": true},
  {"Name": "us-chi-wg-301.mullvad.ts.net.", "Addresses": ["100.80.2.1/32"], "Endpoints": ["192.0.2.21:51820"], "IsWireGuardOnly": true},
  {"Name": "us-chi-wg-302.mullvad.ts.net.", "Addresses": ["100.80.2.2/32"], "Endpoints": null, "IsWireGuardOnly": true},
  {"Name": "us-dal-wg-001.mullvad.ts.net.", "Addresses": ["100.80.3.1/32"], "Endpoints": ["192.0.2.41:51820"], "IsWireGuardOnly": true},
  {"Name": "us-hou-wg-001.mullvad.ts.net.", "Addresses": ["100.80.4.1/32"], "Endpoints": ["192.0.2.51:51820"], "IsWireGuardOnly": true},
  {"Name": "se-sto-wg-001.mullvad.ts.net.", "Addresses": ["100.81.0.1/32"], "Endpoints": ["192.0.2.31:51820"], "IsWireGuardOnly": true}
]}"#;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status() -> Status {
        Status::parse(testing::STATUS).unwrap()
    }

    /// Mullvad's 49 countries on Dec 10, 2026.
    const MULLVAD: &[&str] = &[
        "AL", "AR", "AT", "AU", "BE", "BG", "BR", "CA", "CH", "CL", "CO", "CZ", "DE", "DK", "EE",
        "ES", "FI", "FR", "GB", "GR", "HK", "HR", "HU", "ID", "IE", "IL", "IT", "JP", "MX", "MY",
        "NG", "NL", "NO", "NZ", "PE", "PH", "PL", "PT", "RO", "RS", "SE", "SG", "SI", "SK", "TH",
        "TR", "UA", "US", "ZA",
    ];

    #[test]
    fn every_mullvad_country_has_a_region() {
        assert_eq!(MULLVAD.len(), 49);
        for c in MULLVAD {
            assert_ne!(region(c), Region::Other, "{c}");
        }
        assert_eq!(region("us"), Region::NorthAmerica);
        assert_eq!(region("BR"), Region::CentralSouthAmerica);
        assert_eq!(region("GB"), Region::Europe);
        assert_eq!(region("IL"), Region::MiddleEast);
        assert_eq!(region("ZA"), Region::Africa);
        assert_eq!(region("JP"), Region::Asia);
        assert_eq!(region("NZ"), Region::Oceania);
        assert_eq!(region("XX"), Region::Other);
        assert_eq!(region(""), Region::Other);
    }

    #[test]
    fn grouped_by_region_then_country_then_city() {
        let g = by_region(&status());
        let names: Vec<&str> = g.iter().map(|g| g.region.name()).collect();
        assert_eq!(names, vec!["North America", "Europe"]);
        let us = &g[0].countries[0];
        assert_eq!((us.code.as_str(), us.name.as_str()), ("US", "USA"));
        let cities: Vec<&str> = us.cities.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            cities,
            vec![
                "Atlanta, GA",
                "Chicago, IL",
                "Dallas, TX",
                "Houston, TX",
                "Miami, FL"
            ]
        );
        assert_eq!(us.servers(), 7);
        assert!(!us.current);
        let se = &g[1].countries[0];
        assert!(se.current);
        assert_eq!(se.current_city().unwrap().name, "Stockholm");
        assert_eq!(country(&status(), "us").unwrap().code, "US");
        assert!(country(&status(), "FR").is_none());
    }

    #[test]
    fn the_usa_by_state() {
        assert_eq!(state_of("Miami, FL"), Some("FL"));
        assert_eq!(state_of("Washington DC"), Some("DC"));
        assert_eq!(state_of("Salt Lake City, UT"), Some("UT"));
        assert_eq!(state_of("Stockholm"), None);
        assert_eq!(state_of("Somewhere, XX"), None);
        assert_eq!(state_name("tx"), Some("Texas"));
        let s = status();
        let us = country(&s, "US").unwrap();
        let states = us.states();
        let names: Vec<&str> = states.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["Florida", "Georgia", "Illinois", "Texas"]);
        let tx = country(&s, "us-tx").unwrap();
        assert_eq!((tx.code.as_str(), tx.name.as_str()), ("US-TX", "Texas"));
        let cities: Vec<&str> = tx.cities.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(cities, vec!["Dallas, TX", "Houston, TX"]);
        // A state's candidates are its own servers only.
        let fl = country(&s, "US-FL").unwrap();
        let c: Vec<String> = candidates(&fl).into_iter().map(|n| n.name).collect();
        assert_eq!(c, vec!["us-mia-wg-001", "us-mia-wg-002"]);
        assert!(!fl.current);
        assert!(country(&s, "US-WY").is_none());
        // Sweden's cities name no state.
        assert!(country(&s, "SE").unwrap().states().is_empty());
        assert!(country(&s, "SE-AB").is_none());
        // Nothing timed in Texas, near Miami: the nearer Texas city.
        let p = decide(&tx, &candidates(&tx), &HashMap::new(), Some((25.8, -80.2))).unwrap();
        assert_eq!(p.node.name, "us-hou-wg-001");
        // The search finds a state by name or code.
        let dallas = &tx.cities[0];
        assert!(city_matches(dallas, "texas"));
        assert!(city_matches(dallas, "TX"));
        assert!(city_matches(dallas, "dallas"));
        assert!(!city_matches(dallas, "florida"));
        let sto = &country(&s, "SE").unwrap().cities[0];
        assert!(!city_matches(sto, "texas"));
    }

    #[test]
    fn candidates_take_one_per_city_first() {
        let us = country(&status(), "US").unwrap();
        let c: Vec<String> = candidates(&us).into_iter().map(|n| n.name).collect();
        // Miami has two (biggest first), then the one-server cities
        // alphabetically (Chicago's online one); then Miami's second.
        // Chicago's offline server is never timed.
        assert_eq!(
            c,
            vec![
                "us-mia-wg-001",
                "us-atl-wg-001",
                "us-chi-wg-301",
                "us-dal-wg-001",
                "us-hou-wg-001",
                "us-mia-wg-002"
            ]
        );
        // A big country: at most 24, every city once before any twice.
        let mut big = us.clone();
        big.cities = (0..30)
            .map(|i| City {
                name: format!("City {i:02}"),
                servers: (0..3)
                    .map(|j| ExitNode {
                        name: format!("s{i}-{j}"),
                        ip: format!("100.90.{i}.{j}"),
                        online: true,
                        ..Default::default()
                    })
                    .collect(),
            })
            .collect();
        let c = candidates(&big);
        assert_eq!(c.len(), MAX_CANDIDATES);
        assert!(c.iter().all(|n| n.name.ends_with("-0")));
    }

    #[test]
    fn netmap_endpoints_only_for_mullvad() {
        let e = endpoints(testing::NETMAP).unwrap();
        assert_eq!(e.get("100.80.0.1").map(String::as_str), Some("192.0.2.1"));
        // IPv6 first: the IPv4 one is used, without the port.
        assert_eq!(e.get("100.80.0.2").map(String::as_str), Some("192.0.2.2"));
        // No endpoints: left out.
        assert!(!e.contains_key("100.80.2.2"));
        // The person's own device: never read.
        assert!(!e.contains_key("100.64.0.2"));
        assert!(
            !e.values()
                .any(|v| v.starts_with("198.51.100") || v.starts_with("192.168"))
        );
        assert!(endpoints("nope").is_err());
        assert!(endpoints(r#"{"Peers": null}"#).unwrap().is_empty());
    }

    #[test]
    fn ping_summary() {
        let out = "PING 192.0.2.1 (192.0.2.1) 56(84) bytes of data.\n\n--- 192.0.2.1 ping statistics ---\n3 packets transmitted, 3 received, 0% packet loss, time 403ms\nrtt min/avg/max/mdev = 18.523/20.737/23.241/1.936 ms\n";
        assert_eq!(ping_average(out), Some(20.737));
        assert_eq!(
            ping_average("round-trip min/avg/max = 1.0/2.5/4.0 ms"),
            Some(2.5)
        );
        assert_eq!(
            ping_average("3 packets transmitted, 0 received, 100% packet loss"),
            None
        );
        assert_eq!(ping_args("192.0.2.1").last().unwrap(), "192.0.2.1");
    }

    #[test]
    fn the_fastest_wins_and_ties_go_to_the_ranking() {
        let us = country(&status(), "US").unwrap();
        let c = candidates(&us);
        let t = |pairs: &[(&str, f64)]| -> HashMap<String, f64> {
            pairs.iter().map(|(ip, ms)| (ip.to_string(), *ms)).collect()
        };
        let (n, ms) = fastest(&c, &t(&[("100.80.0.1", 21.0), ("100.80.1.1", 30.0)])).unwrap();
        assert_eq!((n.name.as_str(), ms), ("us-mia-wg-001", 21.0));
        // Chicago is ranked higher: within 2 ms, it wins the tie.
        let (n, _) = fastest(&c, &t(&[("100.80.0.1", 21.0), ("100.80.2.1", 22.5)])).unwrap();
        assert_eq!(n.name, "us-chi-wg-301");
        // Equal ranking: the faster one.
        let (n, _) = fastest(&c, &t(&[("100.80.0.2", 21.5), ("100.80.0.1", 21.0)])).unwrap();
        assert_eq!(n.name, "us-mia-wg-001");
        assert!(fastest(&c, &HashMap::new()).is_none());
        // A time for a server that isn't a candidate doesn't count.
        assert!(fastest(&c, &t(&[("100.80.2.2", 1.0)])).is_none());
    }

    #[test]
    fn suggest_and_distances() {
        let s = status();
        let name = suggested(
            "Suggested exit node: us-mia-wg-002.mullvad.ts.net.\nTo accept this suggestion, use `tailscale set --exit-node=us-mia-wg-002.mullvad.ts.net.`.\n",
        )
        .unwrap();
        assert_eq!(name, "us-mia-wg-002.mullvad.ts.net");
        assert_eq!(suggested("No exit node suggestion is available."), None);
        let miami = place_of(&s, &name).unwrap();
        assert!((miami.0 - 25.7617).abs() < 1e-9);
        // Your own device has no place.
        assert_eq!(place_of(&s, "home-server"), None);
        assert_eq!(place_of(&s, "nowhere.mullvad.ts.net"), None);
        let atl = distance_km(miami, (33.749, -84.388));
        let chi = distance_km(miami, (41.8781, -87.6298));
        assert!((900.0..1000.0).contains(&atl), "{atl}");
        assert!((1800.0..2000.0).contains(&chi), "{chi}");
        assert!(distance_km(miami, miami) < 1e-6);
    }

    #[test]
    fn nothing_timed_falls_back_to_the_nearest_city_then_the_ranking() {
        let s = status();
        let us = country(&s, "US").unwrap();
        let c = candidates(&us);
        let none = HashMap::new();
        // Near Miami: a Miami server, not Chicago (Tailscale's top-ranked).
        let near_miami = Some((25.8, -80.2));
        let p = decide(&us, &c, &none, near_miami).unwrap();
        assert_eq!(p.node.name, "us-mia-wg-001");
        assert_eq!((p.ms, p.fallback), (None, Some(Fallback::Nearest)));
        // Near Atlanta.
        let p = decide(&us, &c, &none, Some((33.7, -84.4))).unwrap();
        assert_eq!(p.node.name, "us-atl-wg-001");
        // No place: Tailscale's ranking (Chicago's online one; its offline
        // server, ranked higher still, is skipped).
        let p = decide(&us, &c, &none, None).unwrap();
        assert_eq!(p.node.name, "us-chi-wg-301");
        assert_eq!(p.fallback, Some(Fallback::Ranking));
        // Timed: the time wins over everything else.
        let times: HashMap<String, f64> = [("100.80.1.1".to_string(), 9.0)].into();
        let p = decide(&us, &c, &times, near_miami).unwrap();
        assert_eq!(
            (p.node.name.as_str(), p.ms, p.fallback),
            ("us-atl-wg-001", Some(9.0), None)
        );
    }

    #[test]
    fn words() {
        let s = status();
        let us = country(&s, "US").unwrap();
        let mia = us
            .cities
            .iter()
            .find(|c| c.name == "Miami, FL")
            .unwrap()
            .servers[0]
            .clone();
        assert_eq!(
            pick_words(&mia, Some(20.737), None),
            "Mullvad: Miami, FL, USA · 21 ms"
        );
        assert_eq!(
            pick_words(&mia, None, Some(Fallback::Nearest)),
            "Mullvad: Miami, FL, USA (couldn't time the servers; used the nearest city)"
        );
        assert_eq!(
            pick_words(&mia, None, Some(Fallback::Ranking)),
            "Mullvad: Miami, FL, USA (couldn't time the servers; used Tailscale's ranking)"
        );
        assert_eq!(status_words(None, None, None), "Exit node: off");
        assert_eq!(
            status_words(Some(&mia), Some(21.0), None),
            "Exit node: Miami, FL, USA · 21 ms"
        );
        let home = s.own()[0].clone();
        assert_eq!(
            status_words(Some(&home), None, None),
            "Exit node: home-server"
        );
    }

    #[test]
    fn the_cache_keeps_timed_picks_for_ten_minutes() {
        let s = status();
        let us = country(&s, "US").unwrap();
        let mut cache = Cache::new();
        cache.insert(
            "US".into(),
            Cached {
                ip: "100.80.0.1".into(),
                ms: Some(21.0),
                fallback: None,
                at: 1000,
            },
        );
        let p = from_cache(&cache, &us, 1000 + CACHE_SECS - 1).unwrap();
        assert_eq!((p.node.name.as_str(), p.ms), ("us-mia-wg-001", Some(21.0)));
        assert!(from_cache(&cache, &us, 1000 + CACHE_SECS).is_none());
        assert_eq!(cached_ms(&cache, "100.80.0.1", 1001), Some(21.0));
        assert_eq!(cached_ms(&cache, "100.80.0.1", 1000 + CACHE_SECS), None);
        // An offline server, or a fallback, isn't reused.
        cache.get_mut("US").unwrap().ip = "100.80.2.2".into();
        assert!(from_cache(&cache, &us, 1001).is_none());
        cache.get_mut("US").unwrap().ip = "100.80.0.1".into();
        cache.get_mut("US").unwrap().ms = None;
        cache.get_mut("US").unwrap().fallback = Some(Fallback::Nearest);
        assert!(from_cache(&cache, &us, 1001).is_none());
        let text = serde_json::to_string(&cache).unwrap();
        assert_eq!(read_cache(&text), cache);
        assert!(read_cache("garbage").is_empty());
    }

    #[test]
    fn the_command_json() {
        let s = status();
        let out = serde_json::to_value(status_out(Some(&s), Some(true), None, None)).unwrap();
        assert_eq!(out["running"], true);
        assert_eq!(out["current"]["city"], "Stockholm");
        assert_eq!(out["current"]["country_code"], "SE");
        assert_eq!(out["lan_access"], true);
        assert_eq!(out["words"], "Exit node: Stockholm, Sweden");
        assert!(out["current"].get("ms").is_none());
        let l = serde_json::to_value(list_out(Some(&s), None, None, None)).unwrap();
        assert_eq!(l["running"], true);
        assert_eq!(l["own"][0]["name"], "home-server");
        assert_eq!(l["regions"][0]["name"], "North America");
        assert_eq!(l["regions"][0]["countries"][0]["code"], "US");
        assert_eq!(l["regions"][0]["countries"][0]["cities"], 5);
        assert_eq!(l["regions"][0]["countries"][0]["servers"], 7);
        let states = &l["regions"][0]["countries"][0]["states"];
        assert_eq!(states[0]["code"], "US-FL");
        assert_eq!(states[0]["name"], "Florida");
        assert_eq!(states[3]["code"], "US-TX");
        assert_eq!(states[3]["cities"], 2);
        // Other countries have no states.
        assert!(l["regions"][1]["countries"][0].get("states").is_none());
        assert_eq!(l["regions"][1]["countries"][0]["current"], true);
        assert_eq!(l["regions"][1]["countries"][0]["city"], "Stockholm");
        // Stopped or not installed: nothing to pick from.
        let stopped =
            Status::parse(&testing::STATUS.replace("\"Running\"", "\"Stopped\"")).unwrap();
        let l = serde_json::to_value(list_out(Some(&stopped), Some(true), None, None)).unwrap();
        assert_eq!(l["running"], false);
        assert!(l["current"].is_null());
        assert!(l.get("lan_access").is_none());
        assert_eq!(l["regions"].as_array().unwrap().len(), 0);
        let l = serde_json::to_value(list_out(None, None, None, None)).unwrap();
        assert_eq!(l["running"], false);
    }

    #[test]
    fn noctalia_lanes() {
        let lane = parse_list("[ 'tray', 'clipboard', 'network', 'bluetooth' ]\n").unwrap();
        assert_eq!(lane, vec!["tray", "clipboard", "network", "bluetooth"]);
        assert_eq!(parse_list("[]").unwrap(), Vec::<String>::new());
        assert_eq!(parse_list(r#"["a", "b"]"#).unwrap(), vec!["a", "b"]);
        assert!(parse_list("error: path not found: bar.main.end").is_none());
        assert!(parse_list("[ tray ]").is_none());
        let on = lane_with(&lane);
        assert_eq!(
            on,
            vec!["tray", "clipboard", "network", "exit-node", "bluetooth"]
        );
        assert_eq!(lane_with(&on), on, "already there");
        assert_eq!(
            lane_with(&["clock".to_string()]),
            vec!["exit-node", "clock"]
        );
        assert_eq!(lane_without(&on), lane);
        assert_eq!(
            list_text(&on),
            "['tray', 'clipboard', 'network', 'exit-node', 'bluetooth']"
        );
        assert_eq!(parse_list(&list_text(&on)).unwrap(), on);
    }
}
