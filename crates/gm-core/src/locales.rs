// SPDX-License-Identifier: GPL-3.0-or-later
//! Languages and formats for Settings → Time & language
//! (gimbal-manager-prompts/M12-time-and-language.md, LT6), read from
//! glibc's own locale sources (`share/i18n/locales`, in glibc itself, so on
//! every system):
//! - the list: each `ll_CC` locale with its names in English
//!   (`LC_IDENTIFICATION`'s language and territory) and in itself
//!   (`LC_ADDRESS`'s `lang_name` and `country_name`);
//! - a locale's formats (dates, times, numbers, money, paper, units), and a
//!   preview built from them, not written by hand.
//!
//! The sources say `copy "other"` for a category they share; that's
//! followed. No D-Bus, no GTK.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// One of glibc's sources, by category: its keywords and raw values, and
/// the locale a category copies.
#[derive(Debug, Default)]
struct Source {
    values: HashMap<String, Vec<(String, String)>>,
    copies: HashMap<String, String>,
}

fn parse_source(text: &str) -> Source {
    let mut comment = '%';
    let mut escape = '/';
    // Lines, with escaped line ends joined.
    let mut lines: Vec<String> = Vec::new();
    let mut pending = String::new();
    for raw in text.lines() {
        let t = raw.trim_end();
        if let Some(c) = t.strip_prefix("comment_char ") {
            comment = c.trim().chars().next().unwrap_or(comment);
            continue;
        }
        if let Some(c) = t.strip_prefix("escape_char ") {
            escape = c.trim().chars().next().unwrap_or(escape);
            continue;
        }
        if pending.is_empty() && t.trim_start().starts_with(comment) {
            continue;
        }
        // An escape character at the end (not itself escaped) continues the line.
        let ends_escaped = {
            let n = t.chars().rev().take_while(|c| *c == escape).count();
            n % 2 == 1
        };
        if ends_escaped {
            pending.push_str(t.trim_start());
            pending.pop();
            continue;
        }
        pending.push_str(t.trim_start());
        lines.push(std::mem::take(&mut pending));
    }
    let mut s = Source::default();
    let mut cat: Option<String> = None;
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("END ") {
            if cat.as_deref() == Some(rest.trim()) {
                cat = None;
            }
            continue;
        }
        if cat.is_none() {
            if line.starts_with("LC_") && !line.contains(char::is_whitespace) {
                cat = Some(line.to_string());
            }
            continue;
        }
        let c = cat.clone().unwrap_or_default();
        let (key, value) = match line.find(char::is_whitespace) {
            Some(i) => (&line[..i], line[i..].trim()),
            None => (line, ""),
        };
        if key == "copy" {
            if let Some(name) = strings(value, escape).into_iter().next() {
                s.copies.insert(c, name);
            }
            continue;
        }
        s.values
            .entry(c)
            .or_default()
            .push((key.to_string(), format!("{escape}{value}")));
    }
    s
}

/// A raw value: `"a";"b"` strings (with `<U00E4>` and escaped characters)
/// or bare numbers. The first character of `raw` is the escape character
/// (as `parse_source` stores it).
fn values(raw: &str) -> Vec<String> {
    let mut chars = raw.chars();
    let escape = chars.next().unwrap_or('/');
    strings(chars.as_str(), escape)
}

fn strings(value: &str, escape: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => in_quotes = !in_quotes,
            ';' if !in_quotes => out.push(std::mem::take(&mut cur).trim().to_string()),
            c if c == escape && in_quotes => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            '<' => {
                // <Uxxxx>, a code point.
                let mut name = String::new();
                for n in chars.by_ref() {
                    if n == '>' {
                        break;
                    }
                    name.push(n);
                }
                match name
                    .strip_prefix('U')
                    .and_then(|h| u32::from_str_radix(h, 16).ok())
                    .and_then(char::from_u32)
                {
                    Some(ch) => cur.push(ch),
                    None => {
                        cur.push('<');
                        cur.push_str(&name);
                        cur.push('>');
                    }
                }
            }
            c => cur.push(c),
        }
    }
    let last = cur.trim().to_string();
    if !last.is_empty() || !out.is_empty() {
        out.push(last);
    }
    out
}

/// Reads sources from a `share/i18n` folder, each once.
pub struct Reader {
    dir: PathBuf,
    cache: HashMap<String, Option<Source>>,
}

impl Reader {
    pub fn new(i18n: &Path) -> Reader {
        Reader {
            dir: i18n.join("locales"),
            cache: HashMap::new(),
        }
    }

    fn load(&mut self, name: &str) -> bool {
        if !self.cache.contains_key(name) {
            let ok_name = !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_@-.".contains(c));
            let s = ok_name
                .then(|| std::fs::read_to_string(self.dir.join(name)).ok())
                .flatten()
                .map(|t| parse_source(&t));
            self.cache.insert(name.to_string(), s);
        }
        self.cache.get(name).is_some_and(Option::is_some)
    }

    /// A keyword's values in a category, following copies.
    fn get(&mut self, locale: &str, cat: &str, key: &str) -> Option<Vec<String>> {
        let mut name = locale.to_string();
        for _ in 0..8 {
            if !self.load(&name) {
                return None;
            }
            let src = self.cache.get(&name)?.as_ref()?;
            if let Some(v) = src
                .values
                .get(cat)
                .and_then(|kv| kv.iter().find(|(k, _)| k == key))
            {
                return Some(values(&v.1));
            }
            name = src.copies.get(cat)?.clone();
        }
        None
    }

    fn one(&mut self, locale: &str, cat: &str, key: &str) -> Option<String> {
        self.get(locale, cat, key)?.into_iter().next()
    }

    fn num(&mut self, locale: &str, cat: &str, key: &str) -> Option<i64> {
        self.one(locale, cat, key)?.trim().parse().ok()
    }

    /// A locale's names, or `None` if there's no such source.
    pub fn locale(&mut self, name: &str) -> Option<Locale> {
        if !self.load(name) {
            return None;
        }
        let language = self.one(name, "LC_IDENTIFICATION", "language")?;
        let territory = self
            .one(name, "LC_IDENTIFICATION", "territory")
            .unwrap_or_default();
        Some(Locale {
            name: name.to_string(),
            language,
            territory,
            lang_name: self
                .one(name, "LC_ADDRESS", "lang_name")
                .unwrap_or_default(),
            country_name: self
                .one(name, "LC_ADDRESS", "country_name")
                .unwrap_or_default(),
            country_code: name.split('_').nth(1).unwrap_or_default().to_string(),
        })
    }

    /// Every `ll_CC` (or `lll_CC`) locale in the folder, by language.
    pub fn list(&mut self) -> Vec<Locale> {
        let mut names: Vec<String> = std::fs::read_dir(&self.dir)
            .map(|d| {
                d.flatten()
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|n| plain_name(n))
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        let mut out: Vec<Locale> = names.iter().filter_map(|n| self.locale(n)).collect();
        out.sort_by(|a, b| {
            a.language
                .to_lowercase()
                .cmp(&b.language.to_lowercase())
                .then(a.territory.cmp(&b.territory))
        });
        out
    }

    /// A locale's formats.
    pub fn formats(&mut self, name: &str) -> Option<Formats> {
        self.locale(name)?;
        let list = |r: &mut Reader, key: &str, n: usize| -> Vec<String> {
            let mut v = r.get(name, "LC_TIME", key).unwrap_or_default();
            v.resize(n, String::new());
            v
        };
        let grouping = |r: &mut Reader, cat: &str, key: &str| -> Vec<i64> {
            r.get(name, cat, key)
                .unwrap_or_default()
                .iter()
                .filter_map(|g| g.trim().parse().ok())
                .collect()
        };
        let am_pm = list(self, "am_pm", 2);
        Some(Formats {
            d_fmt: self.one(name, "LC_TIME", "d_fmt").unwrap_or_default(),
            t_fmt: self.one(name, "LC_TIME", "t_fmt").unwrap_or_default(),
            t_fmt_ampm: self.one(name, "LC_TIME", "t_fmt_ampm").unwrap_or_default(),
            am_pm: [am_pm[0].clone(), am_pm[1].clone()],
            day: list(self, "day", 7),
            abday: list(self, "abday", 7),
            mon: list(self, "mon", 12),
            abmon: list(self, "abmon", 12),
            first_weekday: self.num(name, "LC_TIME", "first_weekday").unwrap_or(1) as u32,
            decimal_point: self
                .one(name, "LC_NUMERIC", "decimal_point")
                .unwrap_or_else(|| ".".into()),
            thousands_sep: self
                .one(name, "LC_NUMERIC", "thousands_sep")
                .unwrap_or_default(),
            grouping: grouping(self, "LC_NUMERIC", "grouping"),
            currency_symbol: self
                .one(name, "LC_MONETARY", "currency_symbol")
                .unwrap_or_default(),
            mon_decimal_point: self
                .one(name, "LC_MONETARY", "mon_decimal_point")
                .unwrap_or_else(|| ".".into()),
            mon_thousands_sep: self
                .one(name, "LC_MONETARY", "mon_thousands_sep")
                .unwrap_or_default(),
            mon_grouping: grouping(self, "LC_MONETARY", "mon_grouping"),
            frac_digits: self.num(name, "LC_MONETARY", "frac_digits").unwrap_or(2) as u32,
            p_cs_precedes: self.num(name, "LC_MONETARY", "p_cs_precedes").unwrap_or(1) == 1,
            p_sep_by_space: self.num(name, "LC_MONETARY", "p_sep_by_space").unwrap_or(0) as u32,
            paper: (
                self.num(name, "LC_PAPER", "height").unwrap_or(297) as u32,
                self.num(name, "LC_PAPER", "width").unwrap_or(210) as u32,
            ),
            measurement: self.num(name, "LC_MEASUREMENT", "measurement").unwrap_or(1) as u32,
        })
    }

    /// "German (Germany)" for `de_DE.UTF-8`, or the name as it is.
    pub fn describe(&mut self, id: &str) -> String {
        match self.locale(base(id)) {
            Some(l) if !l.territory.is_empty() => format!("{} ({})", l.language, l.territory),
            Some(l) => l.language,
            None => id.to_string(),
        }
    }
}

/// `de_DE`, `ast_ES`: no `@` variants, no charset in the name.
fn plain_name(n: &str) -> bool {
    let Some((l, c)) = n.split_once('_') else {
        return false;
    };
    (2..=3).contains(&l.len())
        && l.chars().all(|ch| ch.is_ascii_lowercase())
        && c.len() == 2
        && c.chars().all(|ch| ch.is_ascii_uppercase())
}

/// `de_DE` from `de_DE.UTF-8`.
pub fn base(id: &str) -> &str {
    id.strip_suffix(".UTF-8").unwrap_or(id)
}

/// The name NixOS and `LANG` use: `de_DE.UTF-8`.
pub fn id(name: &str) -> String {
    format!("{}.UTF-8", base(name))
}

/// A locale name gimbald and gimbal-nix accept: `ll_CC.UTF-8`.
pub fn id_ok(id: &str) -> bool {
    id.strip_suffix(".UTF-8").is_some_and(plain_name)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Locale {
    /// `de_DE`.
    pub name: String,
    /// In English: "German", "American English".
    pub language: String,
    /// In English: "Germany".
    pub territory: String,
    /// In itself: "Deutsch".
    pub lang_name: String,
    /// In itself: "Deutschland".
    pub country_name: String,
    /// "DE".
    pub country_code: String,
}

impl Locale {
    pub fn id(&self) -> String {
        id(&self.name)
    }

    /// The language list's row: "German", "Germany · Deutsch".
    pub fn language_row(&self) -> (String, String) {
        let mut sub = self.territory.clone();
        if !self.lang_name.is_empty()
            && self.lang_name.to_lowercase() != self.language.to_lowercase()
        {
            if !sub.is_empty() {
                sub.push_str(" · ");
            }
            sub.push_str(&self.lang_name);
        }
        (self.language.clone(), sub)
    }

    /// The formats list's row: "Germany", "German".
    pub fn formats_row(&self) -> (String, String) {
        (self.territory.clone(), self.language.clone())
    }

    /// Whether a search matches it (any of its names or codes).
    pub fn matches(&self, query: &str) -> bool {
        let q = fold(query.trim());
        q.is_empty()
            || [
                &self.name,
                &self.language,
                &self.territory,
                &self.lang_name,
                &self.country_name,
            ]
            .iter()
            .any(|s| fold(s).contains(&q))
    }
}

/// Lowercase, with common accents taken off, for searching.
pub fn fold(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => {
                'a'
            }
            'ç' | 'Ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
            'ñ' | 'Ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => {
                'o'
            }
            'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
            'ý' | 'ÿ' | 'Ý' => 'y',
            '_' => ' ',
            c => c.to_lowercase().next().unwrap_or(c),
        })
        .collect()
}

/// A moment, as the page has it from the clock (local time).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    pub year: i32,
    /// 1–12.
    pub month: u32,
    /// 1–31.
    pub day: u32,
    /// 0 = Sunday … 6 = Saturday.
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// What a locale's formats say, from glibc's source.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Formats {
    pub d_fmt: String,
    pub t_fmt: String,
    pub t_fmt_ampm: String,
    pub am_pm: [String; 2],
    pub day: Vec<String>,
    pub abday: Vec<String>,
    pub mon: Vec<String>,
    pub abmon: Vec<String>,
    /// 1 = Sunday, 2 = Monday (weeks counted from a Sunday, as glibc's do).
    pub first_weekday: u32,
    pub decimal_point: String,
    pub thousands_sep: String,
    pub grouping: Vec<i64>,
    pub currency_symbol: String,
    pub mon_decimal_point: String,
    pub mon_thousands_sep: String,
    pub mon_grouping: Vec<i64>,
    pub frac_digits: u32,
    pub p_cs_precedes: bool,
    pub p_sep_by_space: u32,
    /// Height, width in millimetres.
    pub paper: (u32, u32),
    /// 1 metric, 2 US.
    pub measurement: u32,
}

impl Formats {
    /// strftime for the conversions locales use, with glibc's `-`, `_`,
    /// `0` and `^` flags; `%Z` is left out (the preview has no zone name).
    pub fn strftime(&self, fmt: &str, m: &Moment) -> String {
        let mut out = String::new();
        let mut chars = fmt.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            let mut flag = None;
            while let Some(&f) = chars.peek() {
                if "-_0^#".contains(f) {
                    flag = Some(f);
                    chars.next();
                } else {
                    break;
                }
            }
            // E and O modifiers: the plain conversion.
            if let Some(&('E' | 'O')) = chars.peek() {
                chars.next();
            }
            let Some(conv) = chars.next() else { break };
            let num = |v: u32, width: usize, pad: char| -> String {
                match flag {
                    Some('-') => v.to_string(),
                    Some('_') => format!("{v:>width$}"),
                    Some('0') => format!("{v:0>width$}"),
                    _ if pad == ' ' => format!("{v:>width$}"),
                    _ => format!("{v:0>width$}"),
                }
            };
            let h12 = match m.hour % 12 {
                0 => 12,
                h => h,
            };
            let am = &self.am_pm[if m.hour < 12 { 0 } else { 1 }];
            let text = match conv {
                'a' => self.abday[m.weekday as usize % 7].clone(),
                'A' => self.day[m.weekday as usize % 7].clone(),
                'b' | 'h' => self.abmon[(m.month as usize + 11) % 12].clone(),
                'B' => self.mon[(m.month as usize + 11) % 12].clone(),
                'd' => num(m.day, 2, '0'),
                'e' => num(m.day, 2, ' '),
                'm' => num(m.month, 2, '0'),
                'y' => num((m.year.rem_euclid(100)) as u32, 2, '0'),
                'Y' => m.year.to_string(),
                'C' => num((m.year / 100) as u32, 2, '0'),
                'H' => num(m.hour, 2, '0'),
                'k' => num(m.hour, 2, ' '),
                'I' => num(h12, 2, '0'),
                'l' => num(h12, 2, ' '),
                'M' => num(m.minute, 2, '0'),
                'S' => num(m.second, 2, '0'),
                'p' => am.clone(),
                'P' => am.to_lowercase(),
                'Z' | 'z' => String::new(),
                'T' => self.strftime("%H:%M:%S", m),
                'R' => self.strftime("%H:%M", m),
                'D' => self.strftime("%m/%d/%y", m),
                'F' => self.strftime("%Y-%m-%d", m),
                'r' => self.strftime(
                    if self.t_fmt_ampm.is_empty() {
                        "%I:%M:%S %p"
                    } else {
                        &self.t_fmt_ampm
                    },
                    m,
                ),
                'x' => self.strftime(&self.d_fmt, m),
                'X' => self.strftime(&self.t_fmt, m),
                'n' => "\n".into(),
                't' => "\t".into(),
                '%' => "%".into(),
                other => format!("%{other}"),
            };
            out.push_str(&if flag == Some('^') {
                text.to_uppercase()
            } else {
                text
            });
        }
        out
    }

    /// The short date (`%x`).
    pub fn date(&self, m: &Moment) -> String {
        self.strftime(&self.d_fmt, m).trim().to_string()
    }

    /// The time (`%X`), without seconds' zone name.
    pub fn time(&self, m: &Moment) -> String {
        self.strftime(&self.t_fmt, m).trim().to_string()
    }

    /// Whether times are on a 12-hour clock.
    pub fn twelve_hour(&self) -> bool {
        let t = if self.t_fmt.contains("%r") {
            &self.t_fmt_ampm
        } else {
            &self.t_fmt
        };
        t.contains("%I") || t.contains("%l") || t.contains("%r")
    }

    /// A number with the locale's separators: 1,234,567.89.
    pub fn number(&self, whole: u64, cents: u32) -> String {
        format!(
            "{}{}{cents:02}",
            group(whole, &self.thousands_sep, &self.grouping),
            self.decimal_point
        )
    }

    /// An amount of money: $1,234.56, 1.234,56 €.
    pub fn money(&self, whole: u64, cents: u32) -> String {
        let grouping = if self.mon_grouping.is_empty() {
            &self.grouping
        } else {
            &self.mon_grouping
        };
        let mut n = group(whole, &self.mon_thousands_sep, grouping);
        if self.frac_digits > 0 {
            n.push_str(&self.mon_decimal_point);
            // `cents` is two digits; other fractions cut or pad them.
            let two = format!("{:02}", cents % 100);
            let d = self.frac_digits as usize;
            if d <= 2 {
                n.push_str(&two[..d]);
            } else {
                n.push_str(&two);
                n.push_str(&"0".repeat(d - 2));
            }
        }
        let space = if self.p_sep_by_space == 0 {
            ""
        } else {
            "\u{a0}"
        };
        if self.p_cs_precedes {
            format!("{}{space}{n}", self.currency_symbol)
        } else {
            format!("{n}{space}{}", self.currency_symbol)
        }
    }

    /// "A4", "Letter", or the size.
    pub fn paper_words(&self) -> String {
        match self.paper {
            (297, 210) => "A4".into(),
            (279, 216) => "Letter".into(),
            (356, 216) => "Legal".into(),
            (h, w) => format!("{w} × {h} mm"),
        }
    }

    pub fn units_words(&self) -> &'static str {
        if self.measurement == 2 {
            "US (inches, pounds, °F)"
        } else {
            "Metric (centimetres, kilograms, °C)"
        }
    }

    /// "Monday": the first day of the week.
    pub fn week_starts(&self) -> String {
        let i = (self.first_weekday.max(1) - 1) as usize % 7;
        // In the locale's own language.
        self.day.get(i).cloned().unwrap_or_default()
    }
}

/// `whole` with `sep` between groups, as glibc's grouping says (the last
/// size repeats; -1 or 0 ends grouping).
fn group(whole: u64, sep: &str, grouping: &[i64]) -> String {
    let digits = whole.to_string();
    if sep.is_empty() || grouping.is_empty() {
        return digits;
    }
    let mut groups: Vec<&str> = Vec::new();
    let mut rest = digits.as_str();
    let mut i = 0;
    loop {
        let size = *grouping.get(i).unwrap_or(grouping.last().unwrap_or(&3));
        if size <= 0 || rest.len() <= size as usize {
            groups.push(rest);
            break;
        }
        let (a, b) = rest.split_at(rest.len() - size as usize);
        groups.push(b);
        rest = a;
        i += 1;
    }
    groups.reverse();
    groups.join(sep)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reader() -> Reader {
        Reader::new(&Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/i18n"))
    }

    // Monday 7 December 2026, 14:05:09.
    const NOW: Moment = Moment {
        year: 2026,
        month: 12,
        day: 7,
        weekday: 1,
        hour: 14,
        minute: 5,
        second: 9,
    };

    #[test]
    fn sources_are_read_with_their_escapes_and_copies() {
        let s = parse_source(
            "comment_char %\nescape_char /\n% a comment\nLC_TIME\nd_fmt \"%d//%m\"\nday \"Mo\";/\n  \"Di\"\nEND LC_TIME\nLC_PAPER\ncopy \"i18n\"\nEND LC_PAPER\n",
        );
        let d = &s.values["LC_TIME"];
        assert_eq!(values(&d[0].1), vec!["%d/%m"]);
        assert_eq!(values(&d[1].1), vec!["Mo", "Di"]);
        assert_eq!(s.copies["LC_PAPER"], "i18n");
        assert_eq!(strings("\"<U00E4>b\";3", '/'), vec!["äb", "3"]);
    }

    #[test]
    fn the_list_has_names_in_english_and_in_themselves() {
        let mut r = reader();
        let list = r.list();
        let names: Vec<&str> = list.iter().map(|l| l.name.as_str()).collect();
        // "i18n" isn't a locale; sorted by language.
        assert_eq!(
            names,
            vec![
                "en_US", "en_GB", "en_CA", "fr_CA", "fr_FR", "de_DE", "hi_IN"
            ]
        );
        let de = list.iter().find(|l| l.name == "de_DE").unwrap();
        assert_eq!(
            de.language_row(),
            ("German".into(), "Germany · Deutsch".into())
        );
        assert_eq!(de.formats_row(), ("Germany".into(), "German".into()));
        assert_eq!(de.id(), "de_DE.UTF-8");
        let hi = list.iter().find(|l| l.name == "hi_IN").unwrap();
        assert_eq!(hi.language_row().1, "India · हिन्दी");
        assert!(hi.matches("भारत"));
        assert!(de.matches("deutsch"));
        assert!(
            list.iter()
                .find(|l| l.name == "fr_CA")
                .unwrap()
                .matches("francais")
        );
        assert_eq!(r.describe("de_DE.UTF-8"), "German (Germany)");
        assert_eq!(r.describe("xx_YY.UTF-8"), "xx_YY.UTF-8");
    }

    #[test]
    fn previews_come_from_each_locales_own_formats() {
        let mut r = reader();
        let us = r.formats("en_US").unwrap();
        assert_eq!(us.date(&NOW), "12/07/2026");
        assert_eq!(us.time(&NOW), "02:05:09 PM");
        assert!(us.twelve_hour());
        assert_eq!(us.number(1_234_567, 89), "1,234,567.89");
        assert_eq!(us.money(1234, 56), "$1,234.56");
        assert_eq!(us.paper_words(), "Letter");
        assert!(us.units_words().starts_with("US"));
        assert_eq!(us.week_starts(), "Sunday");

        let gb = r.formats("en_GB").unwrap();
        assert_eq!(gb.date(&NOW), "07/12/26");
        assert_eq!(gb.time(&NOW), "14:05:09");
        assert!(!gb.twelve_hour());
        assert_eq!(gb.money(1234, 56), "£1,234.56");
        // LC_PAPER and LC_MEASUREMENT copied from i18n.
        assert_eq!(gb.paper_words(), "A4");
        assert!(gb.units_words().starts_with("Metric"));
        assert_eq!(gb.week_starts(), "Monday");

        let de = r.formats("de_DE").unwrap();
        assert_eq!(de.date(&NOW), "07.12.2026");
        assert_eq!(de.number(1_234_567, 89), "1.234.567,89");
        assert_eq!(de.money(1234, 56), "1.234,56\u{a0}€");
        assert_eq!(de.strftime("%A, %e. %B", &NOW), "Montag,  7. Dezember");
        assert_eq!(de.week_starts(), "Montag");

        let ca = r.formats("fr_CA").unwrap();
        assert_eq!(ca.date(&NOW), "2026-12-07");

        let hi = r.formats("hi_IN").unwrap();
        // %-d: no padding.
        assert_eq!(hi.date(&NOW), "7/12/26");
        assert!(r.formats("xx_YY").is_none());
    }

    #[test]
    fn grouping_follows_the_locale() {
        assert_eq!(group(1_234_567, ",", &[3]), "1,234,567");
        assert_eq!(group(12_345_678, ",", &[3, 2]), "1,23,45,678");
        assert_eq!(group(1234, "", &[3]), "1234");
        assert_eq!(group(999, ",", &[3]), "999");
        assert_eq!(group(1_234_567, ".", &[-1]), "1234567");
    }

    #[test]
    fn ids_are_checked() {
        assert!(id_ok("de_DE.UTF-8"));
        assert!(id_ok("ast_ES.UTF-8"));
        assert!(!id_ok("de_DE"));
        assert!(!id_ok("sr_RS@latin.UTF-8"));
        assert!(!id_ok("../x_YY.UTF-8"));
        assert_eq!(id("de_DE"), "de_DE.UTF-8");
        assert_eq!(base("de_DE.UTF-8"), "de_DE");
    }
}
