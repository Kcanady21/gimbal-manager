// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings → Printers' links (gimbal-manager-prompts/M13-printers.md), as
//! the logged-in user:
//! - reading CUPS: `ipptool -c` with the test files below against the
//!   local CUPS (printers with their own names, states, reasons, ink and
//!   what they can do; jobs, with `requesting-user-name` so your own show
//!   their names), `lpstat -d` for the default (PR2, step 0);
//! - a person's own choices: `lpoptions` (the default, paper size,
//!   two-sided, color, quality; PR3, no password);
//! - a test page with `lp`, your own jobs cancelled with `cancel` (PR4);
//! - printers on the network not added yet (`ippfind`), and asking an
//!   address what it is (`ipptool`), PR1, PR5;
//! - adding, removing, pausing and someone else's jobs through
//!   cups-pk-helper over D-Bus (its polkit, PR2).
//!
//! Commands run in the C locale, so their words are the ones read here.

use std::collections::HashMap;

use gio::prelude::*;
use gm_core::printers::{self as pr, PrintersState};

/// CUPS on this computer.
const CUPS: &str = "ipp://localhost/";
const PK_NAME: &str = "org.opensuse.CupsPkHelper.Mechanism";
/// A test page; the package's wrapper names CUPS's own.
const TESTPRINT_ENV: &str = "GIMBAL_CUPS_TESTPRINT";

const GET_PRINTERS: &str = r#"{
  NAME "printers"
  OPERATION CUPS-Get-Printers
  GROUP operation-attributes-tag
  ATTR charset attributes-charset utf-8
  ATTR naturalLanguage attributes-natural-language en
  ATTR keyword requested-attributes printer-name,printer-info,printer-make-and-model,printer-state,printer-state-reasons,printer-state-message,device-uri,marker-names,marker-levels,marker-colors,sides-supported,media-supported,print-color-mode-supported,print-quality-supported,media-default
  STATUS successful-ok
  DISPLAY printer-name
  DISPLAY printer-info
  DISPLAY printer-make-and-model
  DISPLAY printer-state
  DISPLAY printer-state-reasons
  DISPLAY printer-state-message
  DISPLAY device-uri
  DISPLAY marker-names
  DISPLAY marker-levels
  DISPLAY marker-colors
  DISPLAY sides-supported
  DISPLAY media-supported
  DISPLAY print-color-mode-supported
  DISPLAY print-quality-supported
  DISPLAY media-default
}
"#;

const GET_JOBS: &str = r#"{
  NAME "jobs"
  OPERATION Get-Jobs
  GROUP operation-attributes-tag
  ATTR charset attributes-charset utf-8
  ATTR naturalLanguage attributes-natural-language en
  ATTR uri printer-uri $uri
  ATTR name requesting-user-name $user
  ATTR keyword which-jobs not-completed
  ATTR boolean my-jobs false
  ATTR keyword requested-attributes job-id,job-name,job-originating-user-name,job-state,job-printer-uri,job-impressions-completed
  STATUS successful-ok
  DISPLAY job-id
  DISPLAY job-name
  DISPLAY job-originating-user-name
  DISPLAY job-state
  DISPLAY job-printer-uri
  DISPLAY job-impressions-completed
}
"#;

const PROBE: &str = r#"{
  NAME "probe"
  OPERATION Get-Printer-Attributes
  GROUP operation-attributes-tag
  ATTR charset attributes-charset utf-8
  ATTR naturalLanguage attributes-natural-language en
  ATTR uri printer-uri $uri
  ATTR keyword requested-attributes printer-make-and-model,printer-info,document-format-supported
  STATUS successful-ok
  DISPLAY printer-make-and-model
  DISPLAY printer-info
  DISPLAY document-format-supported
}
"#;

/// Runs a command in the C locale: (succeeded, standard output, standard
/// error), or `None` when it can't start.
async fn run(argv: &[&str]) -> Option<(bool, String, String)> {
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE,
    );
    launcher.setenv("LC_ALL", "C", true);
    let args: Vec<&std::ffi::OsStr> = argv.iter().map(std::ffi::OsStr::new).collect();
    let p = launcher.spawn(&args).ok()?;
    let (out, err) = p.communicate_utf8_future(None).await.ok()?;
    Some((
        p.is_successful(),
        out.map(|s| s.to_string()).unwrap_or_default(),
        err.map(|s| s.to_string()).unwrap_or_default(),
    ))
}

/// A test file for `ipptool`, written where only this user can read it.
fn test_file(name: &str, text: &str) -> Option<std::path::PathBuf> {
    let dir = glib::user_runtime_dir().join("gimbal-manager");
    std::fs::create_dir_all(&dir).ok()?;
    let p = dir.join(name);
    std::fs::write(&p, text).ok()?;
    Some(p)
}

async fn ipptool(uri: &str, name: &str, text: &str, timeout: &str) -> Result<String, String> {
    let file = test_file(name, text).ok_or("Couldn't write a file for asking CUPS.")?;
    let file = file.to_string_lossy().into_owned();
    match run(&["ipptool", "-T", timeout, "-c", uri, &file]).await {
        None => Err("Printing isn't installed.".into()),
        Some((true, out, _)) => Ok(out),
        Some((false, out, err)) => Err(format!("{err}{out}").trim().to_string()),
    }
}

/// Everything the page shows (PR1, PR6).
pub async fn read() -> Result<PrintersState, String> {
    let printers = ipptool(CUPS, "printers.test", GET_PRINTERS, "5")
        .await
        .map(|csv| pr::parse_printers(&csv))
        .or_else(|e| {
            // CUPS answers "not found" when there are no printers.
            if e.contains("client-error-not-found") || e.contains("successful-ok") {
                Ok(Vec::new())
            } else {
                Err(e)
            }
        })
        .map_err(|e| {
            if e.contains("Connection refused") || e.contains("Unable to connect") {
                "Printing isn't running on this computer.".to_string()
            } else {
                format!("Couldn't read the printers: {e}")
            }
        })?;
    let jobs = ipptool(CUPS, "jobs.test", GET_JOBS, "5")
        .await
        .map(|csv| pr::parse_jobs(&csv))
        .unwrap_or_default();
    let default = run(&["lpstat", "-d"])
        .await
        .and_then(|(_, out, _)| pr::parse_default(&out));
    Ok(PrintersState {
        printers,
        jobs,
        default,
    })
}

/// This person's choices for a printer (PR3).
pub async fn options(name: &str) -> HashMap<String, String> {
    run(&["lpoptions", "-p", name])
        .await
        .map(|(_, out, _)| pr::parse_lpoptions(&out))
        .unwrap_or_default()
}

fn words_of(r: Option<(bool, String, String)>, what: &str) -> Result<(), String> {
    match r {
        None => Err("Printing isn't installed.".into()),
        Some((true, ..)) => Ok(()),
        Some((false, out, err)) => {
            let e = format!("{err} {out}");
            let e = e
                .trim()
                .trim_start_matches("lpoptions: ")
                .trim_start_matches("lp: ");
            Err(format!("{what}: {e}"))
        }
    }
}

/// Sets this person's choices: `-o key=value` arguments (PR3).
pub async fn set_options(name: &str, args: &[String]) -> Result<(), String> {
    let mut argv: Vec<&str> = vec!["lpoptions", "-p", name];
    argv.extend(args.iter().map(String::as_str));
    words_of(run(&argv).await, "Couldn't save the choice")
}

/// This person's default printer (PR3).
pub async fn set_default(name: &str) -> Result<(), String> {
    words_of(
        run(&["lpoptions", "-d", name]).await,
        "Couldn't make it the default",
    )
}

/// CUPS's own test page.
pub async fn test_page(name: &str) -> Result<(), String> {
    let file = std::env::var(TESTPRINT_ENV)
        .map_err(|_| "There's no test page on this computer.".to_string())?;
    words_of(
        run(&["lp", "-d", name, "-t", "Test page", &file]).await,
        "Couldn't print the test page",
    )
}

/// Cancels one of your own jobs (PR4).
pub async fn cancel_mine(id: u32) -> Result<(), String> {
    words_of(
        run(&["cancel", &id.to_string()]).await,
        "Couldn't cancel it",
    )
}

/// Printers on the network, as (name, address), found in a few seconds.
pub async fn found() -> Vec<(String, String)> {
    run(&["ippfind", "-T", "3", "_ipp._tcp", "_ipps._tcp", "-s", "-p"])
        .await
        .map(|(_, out, _)| pr::parse_found(&out))
        .unwrap_or_default()
}

/// Asks an address what it is (PR1, PR5): its name, and whether Gimbal can
/// print to it without a driver.
pub async fn probe(uri: &str) -> Result<(String, bool), String> {
    let csv = ipptool(uri, "probe.test", PROBE, "8").await.map_err(|e| {
        if e.contains("Unable to connect")
            || e.contains("Connection refused")
            || e.contains("timed out")
            || e.contains("No route")
            || e.contains("Name or service not known")
        {
            "Nothing answered at that address.".to_string()
        } else {
            "Something answered at that address, but not as a printer Gimbal can use.".to_string()
        }
    })?;
    let row = pr::csv_rows(&csv).into_iter().next().unwrap_or_default();
    let formats: Vec<String> = row
        .get("document-format-supported")
        .map(|f| f.split(',').map(|x| x.trim().to_string()).collect())
        .unwrap_or_default();
    let name = row
        .get("printer-make-and-model")
        .filter(|s| !s.is_empty())
        .or_else(|| row.get("printer-info"))
        .cloned()
        .unwrap_or_default();
    Ok((name, pr::driverless(&formats)))
}

// cups-pk-helper (PR2): every call may ask polkit for an administrator.

async fn pk(method: &str, args: glib::Variant) -> Result<(), String> {
    let bus = gio::bus_get_future(gio::BusType::System)
        .await
        .map_err(|_| "Couldn't reach the system.".to_string())?;
    let v = bus
        .call_future(
            Some(PK_NAME),
            "/",
            PK_NAME,
            method,
            Some(&args),
            None,
            gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
            // Long enough to type a password.
            180_000,
        )
        .await
        .map_err(|e| pk_error(&e))?;
    match v.child_value(0).get::<String>() {
        Some(e) if !e.is_empty() => Err(format!("CUPS said no: {e}")),
        _ => Ok(()),
    }
}

fn pk_error(e: &glib::Error) -> String {
    let m = e.message();
    if m.contains("NotPrivileged")
        || m.contains("not authorized")
        || m.contains("Not authorized")
        || m.contains("dismissed")
        || m.contains("AccessDenied")
    {
        "Nothing was changed: an administrator's password wasn't given.".into()
    } else if m.contains("ServiceUnknown") || m.contains("was not provided") {
        "Printers can't be changed here: cups-pk-helper isn't installed.".into()
    } else {
        format!("Nothing was changed: {m}")
    }
}

/// Adds a driverless printer (IPP Everywhere) and lets it print.
pub async fn add(name: &str, uri: &str, info: &str) -> Result<(), String> {
    pk(
        "PrinterAdd",
        (name, uri, "everywhere", info, "").to_variant(),
    )
    .await?;
    // cups-pk-helper leaves a new printer stopped (step 0).
    pk("PrinterSetEnabled", (name, true).to_variant()).await?;
    pk("PrinterSetAcceptJobs", (name, true, "").to_variant()).await
}

pub async fn remove(name: &str) -> Result<(), String> {
    pk("PrinterDelete", (name,).to_variant()).await
}

pub async fn set_paused(name: &str, paused: bool) -> Result<(), String> {
    pk("PrinterSetEnabled", (name, !paused).to_variant()).await
}

/// Someone else's job (PR4).
pub async fn cancel_any(id: u32) -> Result<(), String> {
    pk("JobCancelPurge", (id as i32, false).to_variant()).await
}
