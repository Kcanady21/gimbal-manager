// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → About (M15 AF1): what this computer is and which software it
//! runs, in words, from what the system shows any user: DMI's names,
//! `/proc/cpuinfo`, `/proc/meminfo`, `lspci -mm`, the block devices,
//! `/etc/os-release` and the installed `flake.lock`. No serial number is
//! read or shown (AF7).

use crate::drives::size_label;
use crate::sysupdate::Locked;

/// The DMI fields read from `/sys/class/dmi/id` (all readable as the user).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dmi {
    pub sys_vendor: String,
    pub product_name: String,
    pub product_version: String,
    pub board_vendor: String,
    pub board_name: String,
    pub bios_vendor: String,
    pub bios_version: String,
    pub bios_date: String,
}

/// Values firmware makers leave in fields they didn't fill in.
fn placeholder(s: &str) -> bool {
    let l = s.trim().to_ascii_lowercase();
    l.is_empty()
        || l.contains("to be filled")
        || l.contains("default string")
        || l.contains("not specified")
        || l.contains("not applicable")
        || l.starts_with("system product")
        || l.starts_with("system version")
        || l.starts_with("system manufacturer")
        || l.starts_with("type1productconfigid")
        || l == "none"
        || l == "o.e.m."
        || l == "oem"
        || l == "x.x"
        || l == "0123456789"
        || l == "123456789"
        || l == "unknown"
}

/// A maker's name as people say it: "Micro-Star International Co., Ltd."
/// → "MSI", "ASUSTeK COMPUTER INC." → "ASUS", "LENOVO" → "Lenovo".
pub fn vendor_name(raw: &str) -> String {
    let t = raw.trim();
    let l = t.to_ascii_lowercase();
    let known = [
        ("micro-star", "MSI"),
        ("asustek", "ASUS"),
        ("gigabyte", "Gigabyte"),
        ("lenovo", "Lenovo"),
        ("dell", "Dell"),
        ("hewlett-packard", "HP"),
        ("hp", "HP"),
        ("acer", "Acer"),
        ("asrock", "ASRock"),
        ("apple", "Apple"),
        ("microsoft", "Microsoft"),
        ("samsung", "Samsung"),
        ("toshiba", "Toshiba"),
        ("intel", "Intel"),
        ("advanced micro devices", "AMD"),
        ("system76", "System76"),
        ("tuxedo", "TUXEDO"),
        ("framework", "Framework"),
        ("qemu", "QEMU"),
        ("innotek", "VirtualBox"),
        ("vmware", "VMware"),
    ];
    for (start, name) in known {
        if l == start || l.starts_with(&format!("{start} ")) || l.starts_with(&format!("{start},"))
        {
            return name.to_string();
        }
    }
    // "Foo Computer Inc." → "Foo Computer".
    let mut out = t.to_string();
    for end in [
        ", Inc.",
        " Inc.",
        " INC.",
        ", Ltd.",
        " Co., Ltd.",
        " Co.,Ltd.",
        " Corporation",
        " Corp.",
        ", LLC",
        " LLC",
        " GmbH",
        " Limited",
    ] {
        if let Some(s) = out.strip_suffix(end) {
            out = s.trim_end_matches(',').trim().to_string();
        }
    }
    out
}

/// The model in words: "Framework Laptop 13 (AMD Ryzen 7040Series)",
/// "MSI PRO X870-P WIFI" (a desktop board whose product name is only a
/// code), "Lenovo ThinkPad X1 Carbon Gen 11" (Lenovo puts the name in the
/// version).
pub fn model_name(d: &Dmi) -> String {
    let vendor = if placeholder(&d.sys_vendor) {
        vendor_name(&d.board_vendor)
    } else {
        vendor_name(&d.sys_vendor)
    };
    let mut name = if placeholder(&d.product_name) {
        String::new()
    } else {
        d.product_name.trim().to_string()
    };
    if vendor == "Lenovo" && !placeholder(&d.product_version) {
        name = d.product_version.trim().to_string();
    }
    // A board named "PRO X870-P WIFI (MS-7E47)" says more than "MS-7E47".
    let board = d.board_name.trim();
    if !placeholder(board) && (name.is_empty() || (board.contains(&name) && board != name)) {
        name = match board.rfind(" (") {
            Some(i) if board.ends_with(')') => board[..i].trim().to_string(),
            _ => board.to_string(),
        };
    }
    match (vendor.is_empty(), name.is_empty()) {
        (true, true) => "Unknown computer".to_string(),
        (true, false) => name,
        (false, true) => format!("{vendor} computer"),
        (false, false) if name.to_lowercase().starts_with(&vendor.to_lowercase()) => name,
        (false, false) => format!("{vendor} {name}"),
    }
}

/// "03.20 (June 23, 2026)" from DMI's version and `MM/DD/YYYY` date.
pub fn bios_words(d: &Dmi) -> Option<String> {
    let v = d.bios_version.trim();
    if placeholder(v) {
        return None;
    }
    let date = d.bios_date.trim().split('/').collect::<Vec<_>>();
    let months = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    if let [m, day, y] = date[..]
        && let (Ok(m), Ok(day)) = (m.parse::<usize>(), day.parse::<u32>())
        && (1..=12).contains(&m)
        && y.len() == 4
    {
        return Some(format!("{v} ({} {day}, {y})", months[m - 1]));
    }
    Some(v.to_string())
}

/// The processor: its name, and physical cores and threads.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cpu {
    pub name: String,
    pub cores: usize,
    pub threads: usize,
}

/// `/proc/cpuinfo` → the processor. The name drops what repeats elsewhere:
/// "AMD Ryzen 9 9900X 12-Core Processor" → "AMD Ryzen 9 9900X", "… w/
/// Radeon 760M Graphics" (the graphics have their own line), "(R)",
/// "(TM)", "CPU @ 2.40GHz".
pub fn cpu(cpuinfo: &str) -> Cpu {
    let mut name = String::new();
    let mut threads = 0;
    let mut pairs = std::collections::BTreeSet::new();
    let (mut phys, mut core) = (String::new(), String::new());
    for line in cpuinfo.lines().chain(std::iter::once("")) {
        let (k, v) = match line.split_once(':') {
            Some((k, v)) => (k.trim(), v.trim()),
            None => ("", ""),
        };
        match k {
            "processor" => threads += 1,
            "model name" if name.is_empty() => name = v.to_string(),
            "physical id" => phys = v.to_string(),
            "core id" => core = v.to_string(),
            "" if !core.is_empty() => {
                pairs.insert((phys.clone(), core.clone()));
                phys.clear();
                core.clear();
            }
            _ => {}
        }
    }
    let mut n = name
        .replace("(R)", "")
        .replace("(r)", "")
        .replace("(TM)", "")
        .replace("(tm)", "");
    if let Some(i) = n.find(" w/ ") {
        n.truncate(i);
    }
    if let Some(i) = n.find(" CPU @ ").or_else(|| n.find(" @ ")) {
        n.truncate(i);
    }
    let words: Vec<&str> = n.split_whitespace().collect();
    let mut words = words;
    if words.last() == Some(&"Processor") {
        words.pop();
        if words.last().is_some_and(|w| w.ends_with("-Core")) {
            words.pop();
        }
    }
    if words.last() == Some(&"CPU") {
        words.pop();
    }
    Cpu {
        name: words.join(" "),
        cores: if pairs.is_empty() {
            threads
        } else {
            pairs.len()
        },
        threads,
    }
}

/// "AMD Ryzen 9 9900X, 12 cores (24 threads)".
pub fn cpu_words(c: &Cpu) -> String {
    let name = if c.name.is_empty() {
        "Processor"
    } else {
        &c.name
    };
    match (c.cores, c.threads) {
        (0, _) => name.to_string(),
        (1, t) if t <= 1 => format!("{name}, 1 core"),
        (c, t) if t > c => format!("{name}, {c} cores ({t} threads)"),
        (c, _) => format!("{name}, {c} cores"),
    }
}

/// `MemTotal` in kB from `/proc/meminfo`.
pub fn mem_total_kb(meminfo: &str) -> Option<u64> {
    meminfo
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|v| v.parse().ok())
}

/// The memory installed, rounded: the kernel's total is short of what's
/// installed by what the firmware and graphics keep (a 64 GB Framework
/// shows 60.6 GiB), so a total within 15% under a usual size is that size.
pub fn memory_words(total_kb: u64) -> String {
    let gib = total_kb as f64 / (1024.0 * 1024.0);
    let usual = [
        1u64, 2, 3, 4, 6, 8, 12, 16, 20, 24, 32, 40, 48, 64, 96, 128, 192, 256, 384, 512, 768,
        1024, 1536, 2048,
    ];
    for size in usual {
        let s = size as f64;
        if gib <= s && gib >= s * 0.85 {
            return format!("{size} GB");
        }
    }
    if gib < 1.0 {
        return format!("{} MB", (total_kb as f64 / 1024.0).round() as u64);
    }
    format!("{} GB", gib.round() as u64)
}

/// Splits one `lspci -mm` line into its quoted and bare fields.
fn lspci_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for ch in line.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            ' ' if !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The part of "Navi 31 [Radeon RX 7900 XT/7900 XTX]" in brackets, or all of it.
fn bracketed(s: &str) -> &str {
    match (s.rfind('['), s.rfind(']')) {
        (Some(a), Some(b)) if b > a + 1 => &s[a + 1..b],
        _ => s,
    }
}

/// The graphics cards in `lspci -mm`'s list, by name: "AMD Radeon RX 7900
/// XT/7900 XTX/7900 GRE/7900M", "NVIDIA GeForce RTX 4090", "Red Hat Virtio
/// 1.0 GPU". Two of the same card show once with "(2)".
pub fn graphics(lspci_mm: &str) -> Vec<String> {
    let mut names: Vec<(String, usize)> = Vec::new();
    for line in lspci_mm.lines() {
        let f = lspci_fields(line);
        if f.len() < 4 {
            continue;
        }
        let class = f[1].to_ascii_lowercase();
        if !(class.contains("vga") || class.contains("3d") || class.contains("display")) {
            continue;
        }
        let v = bracketed(&f[2]);
        let vendor = match v.split('/').next().unwrap_or(v) {
            s if s == f[2] => vendor_name(s),
            s => s.trim().to_string(),
        };
        let device = bracketed(&f[3]).trim().to_string();
        let name = if device.to_lowercase().starts_with(&vendor.to_lowercase()) {
            device
        } else {
            format!("{vendor} {device}")
        };
        match names.iter_mut().find(|(n, _)| *n == name) {
            Some((_, count)) => *count += 1,
            None => names.push((name, 1)),
        }
    }
    names
        .into_iter()
        .map(|(n, c)| if c > 1 { format!("{n} ({c})") } else { n })
        .collect()
}

/// The graphics cards in `lspci -mm -D`'s list, by slot (`0000:03:00.0`)
/// and name as `graphics` words them (M28: two of the same card stay apart).
pub fn graphics_by_slot(lspci_mm_d: &str) -> Vec<(String, String)> {
    lspci_mm_d
        .lines()
        .filter_map(|line| {
            let f = lspci_fields(line);
            if f.len() < 4 {
                return None;
            }
            let one = format!("x \"{}\" \"{}\" \"{}\"", f[1], f[2], f[3]);
            graphics(&one).pop().map(|name| (f[0].clone(), name))
        })
        .collect()
}

/// A drive, from `/sys/block`.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Disk {
    /// "nvme0n1".
    pub device: String,
    pub model: String,
    pub bytes: u64,
    #[serde(default)]
    pub removable: bool,
    #[serde(default)]
    pub usb: bool,
    /// The drive holding `/`.
    #[serde(default)]
    pub system: bool,
    /// Free space on `/`, for the system drive.
    #[serde(default)]
    pub free: Option<u64>,
}

/// Internal drives only: not loop, RAM, zram, device-mapper, optical,
/// removable or USB.
pub fn internal(d: &Disk) -> bool {
    let n = d.device.as_str();
    !(n.starts_with("loop")
        || n.starts_with("ram")
        || n.starts_with("zram")
        || n.starts_with("dm-")
        || n.starts_with("sr")
        || n.starts_with("md")
        || d.removable
        || d.usb
        || d.bytes == 0)
}

/// "Samsung SSD 990 EVO 1TB, 2.0 TB (412 GB free)".
pub fn disk_words(d: &Disk) -> String {
    let model = d.model.split_whitespace().collect::<Vec<_>>().join(" ");
    let model = if model.is_empty() {
        format!("Drive {}", d.device)
    } else {
        model
    };
    match (d.system, d.free) {
        (true, Some(free)) => format!(
            "{model}, {} ({} free)",
            size_label(d.bytes),
            size_label(free)
        ),
        _ => format!("{model}, {}", size_label(d.bytes)),
    }
}

/// The version in a Nix store path's name: `…-noctalia-5.6.0/bin/noctalia`
/// → "5.6.0"; none in `…-mango-nightly`.
pub fn store_version(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/nix/store/")?;
    let name = rest.split('/').next()?;
    let (_, name) = name.split_once('-')?;
    let parts: Vec<&str> = name.split('-').collect();
    let i = parts
        .iter()
        .position(|p| p.chars().next().is_some_and(|c| c.is_ascii_digit()))?;
    if i == 0 {
        return None;
    }
    Some(parts[i..].join("-"))
}

/// `mango -v` → "0.19.3" ("mango 0.19.3(release)").
pub fn mango_version(output: &str) -> Option<String> {
    let w = output.split_whitespace().nth(1)?;
    let v = w.split('(').next()?.trim();
    (!v.is_empty() && v.chars().next()?.is_ascii_digit()).then(|| v.to_string())
}

/// "NixOS 26.11 (Zokor)" from `/etc/os-release` (Gimbal OS keeps NixOS's
/// version: the line names what it is).
pub fn nixos_words(os_release: &str) -> Option<String> {
    let get = |key: &str| {
        os_release.lines().find_map(|l| {
            l.strip_prefix(&format!("{key}="))
                .map(|v| v.trim_matches('"').to_string())
        })
    };
    if get("ID").as_deref() != Some("nixos") {
        return get("PRETTY_NAME");
    }
    let version = get("VERSION").or_else(|| get("VERSION_ID"))?;
    Some(format!("NixOS {version}"))
}

fn date_words(seconds: i64) -> Option<String> {
    // Days since 1970 → a civil date (Howard Hinnant's algorithm).
    let days = seconds.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    Some(format!("{} {d}, {y}", months.get((m - 1) as usize)?))
}

/// The Gimbal OS line: ("Gimbal OS, Dec 6, 2026", "Version df196ac").
pub fn gimbal_words(lock: Option<&Locked>) -> (String, String) {
    match lock {
        Some(l) => {
            let title = match l.last_modified.and_then(date_words) {
                Some(d) => format!("Gimbal OS, {d}"),
                None => "Gimbal OS".to_string(),
            };
            (title, format!("Version {}", l.short()))
        }
        None => (
            "Gimbal OS".to_string(),
            "This system doesn't record which Gimbal OS it follows.".to_string(),
        ),
    }
}

/// Everything the page shows, read once.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Details {
    pub name: String,
    pub model: String,
    #[serde(default)]
    pub bios: Option<String>,
    pub cpu: String,
    pub memory: String,
    #[serde(default)]
    pub graphics: Vec<String>,
    #[serde(default)]
    pub disks: Vec<Disk>,
    /// ("Gimbal OS, Dec 6, 2026", "Version df196ac").
    pub gimbal: (String, String),
    #[serde(default)]
    pub nixos: Option<String>,
    pub kernel: String,
    #[serde(default)]
    pub mango: Option<String>,
    #[serde(default)]
    pub noctalia: Option<String>,
    pub manager: String,
}

/// "Mango 0.19.3, Noctalia 5.6.0".
pub fn desktop_words(d: &Details) -> String {
    let part = |name: &str, v: &Option<String>| match v {
        Some(v) => format!("{name} {v}"),
        None => name.to_string(),
    };
    format!(
        "{}, {}",
        part("Mango", &d.mango),
        part("Noctalia", &d.noctalia)
    )
}

/// Copy details (AF1): plain text for a bug report or a forum post.
pub fn copy_text(d: &Details) -> String {
    let mut out = Vec::new();
    out.push(format!("Computer: {}", d.model));
    if let Some(b) = &d.bios {
        out.push(format!("BIOS: {b}"));
    }
    out.push(format!("Processor: {}", d.cpu));
    out.push(format!("Memory: {}", d.memory));
    for g in &d.graphics {
        out.push(format!("Graphics: {g}"));
    }
    for disk in d.disks.iter().filter(|x| internal(x)) {
        out.push(format!("Storage: {}", disk_words(disk)));
    }
    out.push(format!("{} ({})", d.gimbal.0, d.gimbal.1));
    if let Some(n) = &d.nixos {
        out.push(format!("Base: {n}"));
    }
    out.push(format!("Kernel: Linux {}", d.kernel));
    out.push(format!("Desktop: {}", desktop_words(d)));
    out.push(format!("Gimbal Manager: {}", d.manager));
    out.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn framework() -> Dmi {
        Dmi {
            sys_vendor: "Framework".into(),
            product_name: "Laptop 13 (AMD Ryzen 7040Series)".into(),
            product_version: "A5".into(),
            board_vendor: "Framework".into(),
            board_name: "FRANMDCP05".into(),
            bios_vendor: "INSYDE Corp.".into(),
            bios_version: "03.20".into(),
            bios_date: "06/23/2026".into(),
        }
    }

    #[test]
    fn model_names_from_real_dmi_sets() {
        assert_eq!(
            model_name(&framework()),
            "Framework Laptop 13 (AMD Ryzen 7040Series)"
        );
        // Kyle's desktop: the product name is only the board's code.
        let msi = Dmi {
            sys_vendor: "Micro-Star International Co., Ltd.".into(),
            product_name: "MS-7E47".into(),
            product_version: "1.0".into(),
            board_vendor: "Micro-Star International Co., Ltd.".into(),
            board_name: "PRO X870-P WIFI (MS-7E47)".into(),
            ..Dmi::default()
        };
        assert_eq!(model_name(&msi), "MSI PRO X870-P WIFI");
        let oem = Dmi {
            sys_vendor: "To Be Filled By O.E.M.".into(),
            product_name: "To Be Filled By O.E.M.".into(),
            board_vendor: "ASRock".into(),
            board_name: "B650M Pro RS".into(),
            ..Dmi::default()
        };
        assert_eq!(model_name(&oem), "ASRock B650M Pro RS");
        let vm = Dmi {
            sys_vendor: "QEMU".into(),
            product_name: "Standard PC (Q35 + ICH9, 2009)".into(),
            product_version: "pc-q35-10.1".into(),
            ..Dmi::default()
        };
        assert_eq!(model_name(&vm), "QEMU Standard PC (Q35 + ICH9, 2009)");
        let lenovo = Dmi {
            sys_vendor: "LENOVO".into(),
            product_name: "21HMCTO1WW".into(),
            product_version: "ThinkPad X1 Carbon Gen 11".into(),
            ..Dmi::default()
        };
        assert_eq!(model_name(&lenovo), "Lenovo ThinkPad X1 Carbon Gen 11");
        let dell = Dmi {
            sys_vendor: "Dell Inc.".into(),
            product_name: "XPS 13 9340".into(),
            ..Dmi::default()
        };
        assert_eq!(model_name(&dell), "Dell XPS 13 9340");
        assert_eq!(model_name(&Dmi::default()), "Unknown computer");
    }

    #[test]
    fn the_bios_line_spells_the_date() {
        assert_eq!(
            bios_words(&framework()).as_deref(),
            Some("03.20 (June 23, 2026)")
        );
        let odd = Dmi {
            bios_version: "1.A93".into(),
            bios_date: "sometime".into(),
            ..Dmi::default()
        };
        assert_eq!(bios_words(&odd).as_deref(), Some("1.A93"));
        assert_eq!(bios_words(&Dmi::default()), None);
    }

    fn cpuinfo(name: &str, cores: usize, threads: usize) -> String {
        (0..threads)
            .map(|i| {
                format!(
                    "processor\t: {i}\nvendor_id\t: AuthenticAMD\nmodel name\t: {name}\nphysical id\t: 0\ncore id\t\t: {}\ncpu cores\t: {cores}\n\n",
                    i % cores
                )
            })
            .collect()
    }

    #[test]
    fn processor_names_and_cores() {
        let c = cpu(&cpuinfo("AMD Ryzen 9 9900X 12-Core Processor", 12, 24));
        assert_eq!(cpu_words(&c), "AMD Ryzen 9 9900X, 12 cores (24 threads)");
        let c = cpu(&cpuinfo("AMD Ryzen 5 7640U w/ Radeon 760M Graphics", 6, 12));
        assert_eq!(cpu_words(&c), "AMD Ryzen 5 7640U, 6 cores (12 threads)");
        let c = cpu(&cpuinfo("Intel(R) Core(TM) i7-8550U CPU @ 1.80GHz", 4, 8));
        assert_eq!(cpu_words(&c), "Intel Core i7-8550U, 4 cores (8 threads)");
        // The VM: 8 threads, one per core.
        let c = cpu(&cpuinfo("AMD Ryzen 9 9900X 12-Core Processor", 8, 8));
        assert_eq!(cpu_words(&c), "AMD Ryzen 9 9900X, 8 cores");
        // No core ids (some ARM boards): the threads count as cores.
        let c = cpu("processor\t: 0\nmodel name\t: Cortex-A76\n\nprocessor\t: 1\n\n");
        assert_eq!(cpu_words(&c), "Cortex-A76, 2 cores");
    }

    #[test]
    fn memory_is_rounded_to_what_is_installed() {
        assert_eq!(memory_words(63_575_456), "64 GB", "the Framework");
        assert_eq!(memory_words(126_860_328), "128 GB", "the desktop");
        assert_eq!(memory_words(12_234_772), "12 GB", "the VM");
        assert_eq!(memory_words(16_000_000), "16 GB");
        assert_eq!(memory_words(7_900_000), "8 GB");
        // Nowhere near a usual size: the total, rounded.
        assert_eq!(memory_words(10 * 1024 * 1024), "10 GB");
        assert_eq!(memory_words(500 * 1024), "500 MB");
        assert_eq!(
            mem_total_kb("MemTotal:       63575456 kB\nMemFree: 1 kB\n"),
            Some(63_575_456)
        );
    }

    #[test]
    fn graphics_cards_by_name() {
        let desktop = r#"03:00.0 "VGA compatible controller" "Advanced Micro Devices, Inc. [AMD/ATI]" "Navi 31 [Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M]" -rcc -p00 "XFX Limited" "Device 7905"
07:00.0 "Non-Volatile memory controller" "Sandisk Corp" "SanDisk Ultra 3D / WD PC SN530, IX SN530, Blue SN550 NVMe SSD (DRAM-less)" -r01 -p02 "Sandisk Corp" "WD Blue SN550 NVMe SSD"
11:00.0 "VGA compatible controller" "Advanced Micro Devices, Inc. [AMD/ATI]" "Navi 31 [Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M]" -rcc -p00 "XFX Limited" "Device 7905"
79:00.0 "VGA compatible controller" "Advanced Micro Devices, Inc. [AMD/ATI]" "Granite Ridge [Radeon Graphics]" -rc2 -p00 "Micro-Star International Co., Ltd. [MSI]" "Device 7e47"
"#;
        assert_eq!(
            graphics(desktop),
            vec![
                "AMD Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M (2)",
                "AMD Radeon Graphics"
            ]
        );
        let laptop = r#"c1:00.0 "VGA compatible controller" "Advanced Micro Devices, Inc. [AMD/ATI]" "Phoenix1 [Radeon 740M / 760M / 780M Graphics]" -rcb -p00 "Framework Computer Inc." "Device 0006""#;
        assert_eq!(
            graphics(laptop),
            vec!["AMD Radeon 740M / 760M / 780M Graphics"]
        );
        let vm = r#"00:02.0 "VGA compatible controller" "Red Hat, Inc." "Virtio 1.0 GPU" -r01 -p00 "Red Hat, Inc." "QEMU""#;
        assert_eq!(graphics(vm), vec!["Red Hat Virtio 1.0 GPU"]);
        let nvidia = r#"01:00.0 "VGA compatible controller" "NVIDIA Corporation" "AD102 [GeForce RTX 4090]" -ra1 "ASUSTeK Computer Inc." "Device 889d""#;
        assert_eq!(graphics(nvidia), vec!["NVIDIA GeForce RTX 4090"]);
        let intel = r#"00:02.0 "VGA compatible controller" "Intel Corporation" "Alder Lake-P GT2 [Iris Xe Graphics]" -r0c "Lenovo" "Device 22e5""#;
        assert_eq!(graphics(intel), vec!["Intel Iris Xe Graphics"]);
        assert!(graphics("").is_empty());
    }

    #[test]
    fn drives_in_words_and_only_internal_ones() {
        let d = Disk {
            device: "nvme0n1".into(),
            model: "CT1000P310SSD8    ".into(),
            bytes: 1_000_204_886_016,
            system: true,
            free: Some(412_000_000_000),
            ..Disk::default()
        };
        assert!(internal(&d));
        assert_eq!(disk_words(&d), "CT1000P310SSD8, 1.0 TB (412 GB free)");
        let usb = Disk {
            device: "sdd".into(),
            bytes: 64_000_000_000,
            usb: true,
            ..Disk::default()
        };
        assert!(!internal(&usb));
        for name in ["loop0", "zram0", "dm-0", "sr0"] {
            let d = Disk {
                device: name.into(),
                bytes: 1,
                ..Disk::default()
            };
            assert!(!internal(&d), "{name}");
        }
        let bare = Disk {
            device: "vda".into(),
            bytes: 85_899_345_920,
            ..Disk::default()
        };
        assert_eq!(disk_words(&bare), "Drive vda, 86 GB");
    }

    #[test]
    fn versions_from_store_paths_and_mango() {
        assert_eq!(
            store_version(
                "/nix/store/4mp14nqqvyqpw2zvh91lhlvrh55jfibk-noctalia-5.6.0/bin/noctalia"
            )
            .as_deref(),
            Some("5.6.0")
        );
        assert_eq!(
            store_version("/nix/store/9lxwlf843vzbidgn1d4cxr54fgkkfkax-mango-nightly/bin/mango"),
            None
        );
        assert_eq!(
            store_version("/nix/store/0gspkzbjd4izzkn3nc58zm41xyf187rl-pciutils-3.15.0/bin/lspci")
                .as_deref(),
            Some("3.15.0")
        );
        assert_eq!(store_version("/usr/bin/mango"), None);
        assert_eq!(
            mango_version("mango 0.19.3(release)\n").as_deref(),
            Some("0.19.3")
        );
        assert_eq!(mango_version("usage: mango [-v]"), None);
    }

    #[test]
    fn the_software_lines() {
        let os = "NAME=\"Gimbal OS\"\nID=nixos\nPRETTY_NAME=\"Gimbal OS 26.11 (Zokor)\"\nVERSION=\"26.11 (Zokor)\"\nVERSION_ID=\"26.11\"\n";
        assert_eq!(nixos_words(os).as_deref(), Some("NixOS 26.11 (Zokor)"));
        assert_eq!(
            nixos_words("ID=debian\nPRETTY_NAME=\"Debian GNU/Linux 13\"\n").as_deref(),
            Some("Debian GNU/Linux 13")
        );
        let lock = Locked {
            rev: "df196ac99ef6a6073b6e82259a6f41bf34cf416f".into(),
            last_modified: Some(1_796_573_481),
            origin: None,
            nixpkgs: None,
        };
        assert_eq!(
            gimbal_words(Some(&lock)),
            (
                "Gimbal OS, Dec 6, 2026".to_string(),
                "Version df196ac".to_string()
            )
        );
        assert_eq!(gimbal_words(None).0, "Gimbal OS");
        assert_eq!(date_words(0).as_deref(), Some("Jan 1, 1970"));
        assert_eq!(date_words(951_782_400).as_deref(), Some("Feb 29, 2000"));
    }

    #[test]
    fn copy_details_has_everything_but_serials() {
        let d = Details {
            name: "kyle-framework".into(),
            model: "Framework Laptop 13 (AMD Ryzen 7040Series)".into(),
            bios: Some("03.20 (June 23, 2026)".into()),
            cpu: "AMD Ryzen 5 7640U, 6 cores (12 threads)".into(),
            memory: "64 GB".into(),
            graphics: vec!["AMD Radeon 740M / 760M / 780M Graphics".into()],
            disks: vec![
                Disk {
                    device: "nvme0n1".into(),
                    model: "CT1000P310SSD8".into(),
                    bytes: 1_000_204_886_016,
                    system: true,
                    free: Some(412_000_000_000),
                    ..Disk::default()
                },
                Disk {
                    device: "sda".into(),
                    model: "USB stick".into(),
                    bytes: 64_000_000_000,
                    usb: true,
                    ..Disk::default()
                },
            ],
            gimbal: ("Gimbal OS, Dec 6, 2026".into(), "Version df196ac".into()),
            nixos: Some("NixOS 26.11 (Zokor)".into()),
            kernel: "7.3.6".into(),
            mango: Some("0.19.3".into()),
            noctalia: Some("5.6.0".into()),
            manager: "0.24.0".into(),
        };
        assert_eq!(
            copy_text(&d),
            "Computer: Framework Laptop 13 (AMD Ryzen 7040Series)\n\
             BIOS: 03.20 (June 23, 2026)\n\
             Processor: AMD Ryzen 5 7640U, 6 cores (12 threads)\n\
             Memory: 64 GB\n\
             Graphics: AMD Radeon 740M / 760M / 780M Graphics\n\
             Storage: CT1000P310SSD8, 1.0 TB (412 GB free)\n\
             Gimbal OS, Dec 6, 2026 (Version df196ac)\n\
             Base: NixOS 26.11 (Zokor)\n\
             Kernel: Linux 7.3.6\n\
             Desktop: Mango 0.19.3, Noctalia 5.6.0\n\
             Gimbal Manager: 0.24.0\n"
        );
        let no_versions = Details {
            mango: None,
            noctalia: None,
            ..d
        };
        assert_eq!(desktop_words(&no_versions), "Mango, Noctalia");
    }

    #[test]
    fn graphics_by_slot_keeps_two_of_the_same_apart() {
        let text = "0000:03:00.0 \"VGA compatible controller\" \"Advanced Micro Devices, Inc. [AMD/ATI]\" \"Navi 31 [Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M]\" -rcc -p00 \"XFX Limited\" \"Device 7905\"
0000:07:00.0 \"Non-Volatile memory controller\" \"Sandisk Corp\" \"SanDisk Ultra 3D\" -r01 -p02 \"Sandisk Corp\" \"WD Blue\"
0000:11:00.0 \"VGA compatible controller\" \"Advanced Micro Devices, Inc. [AMD/ATI]\" \"Navi 31 [Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M]\" -rcc -p00 \"XFX Limited\" \"Device 7905\"";
        let by = graphics_by_slot(text);
        assert_eq!(by.len(), 2);
        assert_eq!(by[0].0, "0000:03:00.0");
        assert_eq!(by[1].0, "0000:11:00.0");
        assert_eq!(by[0].1, by[1].1);
        assert!(by[0].1.contains("Radeon RX 7900 XT"), "{}", by[0].1);
    }
}
