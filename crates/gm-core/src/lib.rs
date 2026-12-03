// SPDX-License-Identifier: GPL-3.0-or-later
//! Gimbal Manager's settings logic: no toolkit, no D-Bus, all testable.
#![forbid(unsafe_code)]

pub mod apps;
pub mod command;
pub mod deb;
pub mod failure;
pub mod nixindex;
pub mod settings;
pub mod wifi;
