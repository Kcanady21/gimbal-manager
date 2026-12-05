// SPDX-License-Identifier: GPL-3.0-or-later
//! Debian version order, as dpkg compares versions (gimbal-manager-prompts/
//! P5d-deb-updates.md, U5): `[epoch:]upstream[-revision]`. The epoch
//! compares as a number; upstream and revision compare part by part, text
//! then digits, where text compares letters before other characters, `~`
//! before anything (even the end), and digits compare by value. No I/O.

use std::cmp::Ordering;

/// Splits `[epoch:]upstream[-revision]`. A missing epoch is 0 and a
/// missing revision is empty (which compares like "0").
fn split(v: &str) -> (u64, &str, &str) {
    let v = v.trim();
    let (epoch, rest) = match v.split_once(':') {
        Some((e, r)) if e.chars().all(|c| c.is_ascii_digit()) && !e.is_empty() => {
            (e.parse().unwrap_or(0), r)
        }
        _ => (0, v),
    };
    match rest.rsplit_once('-') {
        Some((up, rev)) => (epoch, up, rev),
        None => (epoch, rest, ""),
    }
}

/// dpkg's weight of a character in the text part: `~` lowest, then the end
/// of the part, then letters, then everything else.
fn order(c: Option<char>) -> i32 {
    match c {
        Some('~') => -1,
        None => 0,
        Some(c) if c.is_ascii_digit() => 0,
        Some(c) if c.is_ascii_alphabetic() => c as i32,
        Some(c) => c as i32 + 256,
    }
}

/// dpkg's `verrevcmp`.
fn part(a: &str, b: &str) -> Ordering {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        // The text before the next digits.
        while (i < a.len() && !a[i].is_ascii_digit()) || (j < b.len() && !b[j].is_ascii_digit()) {
            let ac = order(a.get(i).copied().filter(|c| !c.is_ascii_digit()));
            let bc = order(b.get(j).copied().filter(|c| !c.is_ascii_digit()));
            if ac != bc {
                return ac.cmp(&bc);
            }
            i += 1;
            j += 1;
        }
        // The digits, by value (leading zeros don't count).
        while i < a.len() && a[i] == '0' {
            i += 1;
        }
        while j < b.len() && b[j] == '0' {
            j += 1;
        }
        let mut first = Ordering::Equal;
        while i < a.len() && a[i].is_ascii_digit() && j < b.len() && b[j].is_ascii_digit() {
            if first == Ordering::Equal {
                first = a[i].cmp(&b[j]);
            }
            i += 1;
            j += 1;
        }
        if i < a.len() && a[i].is_ascii_digit() {
            return Ordering::Greater;
        }
        if j < b.len() && b[j].is_ascii_digit() {
            return Ordering::Less;
        }
        if first != Ordering::Equal {
            return first;
        }
    }
    Ordering::Equal
}

/// Compares two Debian versions.
pub fn compare(a: &str, b: &str) -> Ordering {
    let (ea, ua, ra) = split(a);
    let (eb, ub, rb) = split(b);
    ea.cmp(&eb)
        .then_with(|| part(ua, ub))
        .then_with(|| part(ra, rb))
}

/// Whether `found` is newer than `installed` (never the same, never older).
pub fn is_newer(found: &str, installed: &str) -> bool {
    !found.trim().is_empty() && compare(found, installed) == Ordering::Greater
}

#[cfg(test)]
mod tests {
    use super::*;
    use Ordering::*;

    #[test]
    fn dpkg_order() {
        // Each answer checked with `dpkg --compare-versions` (dpkg 1.22,
        // Ubuntu, Dec 5, 2026).
        let cases = [
            ("1.0~rc1", "1.0", Less),
            ("1.0", "1.0~rc1", Greater),
            ("1:0.9", "2.0", Greater),
            ("1.0-1", "1.0-2", Less),
            ("1.0a", "1.0", Greater),
            ("1.0", "1.0-0", Equal),
            ("1.0", "1.0", Equal),
            ("0:1.0", "1.0", Equal),
            ("1.0-1", "1.0", Greater),
            ("1.2.10", "1.2.9", Greater),
            ("1.01", "1.1", Equal),
            ("1.0~~", "1.0~", Less),
            ("1.0+b1", "1.0", Greater),
            ("1.0.a", "1.0+a", Greater),
            ("158.0.8127.107-1", "158.0.8127.98-1", Greater),
            ("1:1.0.0.87", "1:1.0.0.86", Greater),
            ("1.149.0", "1.149.0-1796167719", Less),
            (
                "0.2026.12.02.08.21.stable.02",
                "0.2026.12.02.08.21.stable.01",
                Greater,
            ),
        ];
        for (a, b, want) in cases {
            assert_eq!(compare(a, b), want, "{a} vs {b}");
        }
        assert!(is_newer("4.54.1", "4.53.292"));
        assert!(!is_newer("4.53.292", "4.53.292"));
        assert!(!is_newer("", "1"));
    }
}
