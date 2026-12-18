// SPDX-License-Identifier: GPL-3.0-or-later
//! M46: the Library follows `apps.json`, `apps-held.json` and
//! `apps-pinned.json` when something other than this window changes them:
//! `gimbal install` and `gimbal remove` in a terminal, the apt bridge, the
//! weekly run, another window, going back in History.
//!
//! gimbald writes those files through a temporary file renamed over them, so
//! the folder is watched, not the files. A change waits a second (one
//! refresh per burst), and waits longer while a job runs: gimbald writes the
//! new list before the rebuild and puts the old one back when the rebuild
//! fails, so an app shows only once its install has worked. The window's own
//! jobs refresh when they end, which also clears a change seen meanwhile.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gio::prelude::*;
use gm_system::JobSignal;

use crate::apps_page::{AppsPage, Source};

/// The files the Library draws from, beside each other in the config folder.
pub const FILES: [&str; 3] = [
    gm_core::apps::FILE_NAME,
    gm_core::versions::HELD_FILE,
    gm_core::pinned::FILE_NAME,
];

/// How long a change waits before the list is read again.
const WAIT: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Watch {
    monitor: RefCell<Option<gio::FileMonitor>>,
    subscriptions: RefCell<Vec<gio::SignalSubscription>>,
    /// gimbald jobs seen running and not yet finished.
    running: RefCell<BTreeSet<u32>>,
    /// The window's own jobs, from their start to their refresh.
    own: Cell<u32>,
    /// A watched file changed since the list was last read.
    changed: Cell<bool>,
    /// The files as they were when the list was last read: a change that
    /// leaves them so (the window's own job, read by its own refresh) reads
    /// nothing again.
    seen: RefCell<Vec<Option<Vec<u8>>>>,
    /// The timer is set.
    waiting: Cell<bool>,
    /// How many times the watch read the list again (for the tests).
    pub refreshes: Cell<u32>,
}

/// Starts watching the config folder and, on the real system, gimbald's
/// jobs.
pub fn start(page: &Rc<AppsPage>) {
    let dir = gio::File::for_path(page.source.config_dir());
    match dir.monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
        Ok(monitor) => {
            let weak = Rc::downgrade(page);
            monitor.connect_changed(move |_, file, other, _| {
                let ours = |f: Option<&gio::File>| {
                    f.and_then(|f| f.basename())
                        .is_some_and(|n| FILES.iter().any(|w| n.as_os_str() == *w))
                };
                if (ours(Some(file)) || ours(other))
                    && let Some(p) = weak.upgrade()
                {
                    changed(&p);
                }
            });
            page.watch.monitor.replace(Some(monitor));
        }
        Err(e) => eprintln!("gimbal-manager: can't watch the installed apps' files: {e}"),
    }
    if matches!(page.source, Source::System) {
        let weak = Rc::downgrade(page);
        glib::spawn_future_local(async move {
            let client = match gm_system::Client::system().await {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("gimbal-manager: can't follow Gimbal's jobs: {e}");
                    return;
                }
            };
            let Some(page) = weak.upgrade() else { return };
            let w = Rc::downgrade(&page);
            let subs = client.watch_jobs(move |signal| {
                if let Some(p) = w.upgrade() {
                    job(&p, signal);
                }
            });
            page.watch.subscriptions.replace(subs);
        });
    }
}

/// A watched file changed.
fn changed(page: &Rc<AppsPage>) {
    page.watch.changed.set(true);
    arm(page);
}

/// What gimbald said about a job (the tests send these themselves).
pub fn job(page: &Rc<AppsPage>, signal: JobSignal) {
    let w = &page.watch;
    match signal {
        JobSignal::Running(id) => {
            w.running.borrow_mut().insert(id);
        }
        JobSignal::Finished(id) => {
            w.running.borrow_mut().remove(&id);
        }
        JobSignal::Gone => w.running.borrow_mut().clear(),
    }
    if w.changed.get() {
        arm(page);
    }
}

/// The window starts a job of its own; it refreshes when it ends.
pub fn own_started(page: &AppsPage) {
    page.watch.own.set(page.watch.own.get() + 1);
}

/// The window's own job ended, just before its refresh.
pub fn own_ended(page: &AppsPage) {
    page.watch.own.set(page.watch.own.get().saturating_sub(1));
}

/// The list is being read (by anyone): a change seen before it is in.
pub fn read(page: &AppsPage) {
    page.watch.changed.set(false);
    page.watch.seen.replace(contents(page));
}

fn contents(page: &AppsPage) -> Vec<Option<Vec<u8>>> {
    let dir = page.source.config_dir();
    FILES
        .iter()
        .map(|name| std::fs::read(dir.join(name)).ok())
        .collect()
}

fn busy(page: &AppsPage) -> bool {
    !page.watch.running.borrow().is_empty() || page.watch.own.get() > 0 || page.busy.get()
}

/// Sets the timer, unless it's set.
fn arm(page: &Rc<AppsPage>) {
    if page.watch.waiting.replace(true) {
        return;
    }
    let weak: Weak<AppsPage> = Rc::downgrade(page);
    glib::timeout_add_local_once(WAIT, move || {
        if let Some(p) = weak.upgrade() {
            p.watch.waiting.set(false);
            due(&p);
        }
    });
}

/// The timer ran out: read the list again, or wait for the job.
fn due(page: &Rc<AppsPage>) {
    if !page.watch.changed.get() {
        return;
    }
    if busy(page) {
        // A job's end (gimbald's Finished, the window's own refresh)
        // decides; the timer only covers a sandbox run between dialogs.
        if page.watch.running.borrow().is_empty() && page.watch.own.get() == 0 {
            arm(page);
        }
        return;
    }
    if contents(page) == *page.watch.seen.borrow() {
        page.watch.changed.set(false);
        return;
    }
    page.watch.refreshes.set(page.watch.refreshes.get() + 1);
    crate::apps_page::refresh(page);
}
