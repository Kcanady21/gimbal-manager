// SPDX-License-Identifier: GPL-3.0-or-later
//! Why a Wi-Fi join failed, in plain words, from what NetworkManager reports:
//! the furthest device state reached and the device's state reason.
//!
//! Values: libnm `nm-dbus-interface.h`, NetworkManager 1.58 (`NMDeviceState`,
//! `NMDeviceStateReason`), checked in the build VM on Dec 3.
//!
//! NetworkManager doesn't tell a wrong enterprise password from a server
//! certificate that failed the check: both end the 802.1X exchange the same
//! way on D-Bus (wpa_supplicant's own detail isn't readable by a user). So
//! the enterprise message names both.

/// `NM_DEVICE_STATE_IP_CONFIG`: authentication is done, the device is
/// waiting for an address.
pub const DEVICE_IP_CONFIG: u32 = 70;

const REASON_IP_CONFIG_UNAVAILABLE: u32 = 5;
const REASON_NO_SECRETS: u32 = 7;
const REASON_SUPPLICANT_DISCONNECT: u32 = 8;
const REASON_SUPPLICANT_CONFIG_FAILED: u32 = 9;
const REASON_SUPPLICANT_FAILED: u32 = 10;
const REASON_SUPPLICANT_TIMEOUT: u32 = 11;
const REASON_DHCP_START_FAILED: u32 = 15;
const REASON_DHCP_ERROR: u32 = 16;
const REASON_DHCP_FAILED: u32 = 17;
const REASON_SSID_NOT_FOUND: u32 = 53;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Open,
    Personal,
    Enterprise,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// A personal network refused the password.
    WrongPassword,
    /// An enterprise network refused the login, or its server failed the
    /// certificate check.
    Login,
    /// The login worked, but no address came.
    NoAddress,
    /// The network wasn't found (mostly hidden networks with a typo).
    NotFound,
    TimedOut,
    Other,
}

/// `furthest`: the highest device state seen during the attempt. `reason`:
/// the device's state reason when it failed (0 when unknown).
pub fn classify(kind: Kind, furthest: u32, reason: u32, timed_out: bool) -> Failure {
    if reason == REASON_SSID_NOT_FOUND {
        return Failure::NotFound;
    }
    if furthest >= DEVICE_IP_CONFIG
        || matches!(
            reason,
            REASON_IP_CONFIG_UNAVAILABLE
                | REASON_DHCP_START_FAILED
                | REASON_DHCP_ERROR
                | REASON_DHCP_FAILED
        )
    {
        return Failure::NoAddress;
    }
    let auth = matches!(
        reason,
        REASON_NO_SECRETS
            | REASON_SUPPLICANT_DISCONNECT
            | REASON_SUPPLICANT_FAILED
            | REASON_SUPPLICANT_TIMEOUT
            | REASON_SUPPLICANT_CONFIG_FAILED
    );
    match kind {
        Kind::Personal if auth || timed_out => Failure::WrongPassword,
        Kind::Enterprise if auth || timed_out => Failure::Login,
        _ if timed_out => Failure::TimedOut,
        _ => Failure::Other,
    }
}

pub fn message(failure: Failure, name: &str, hidden: bool) -> String {
    match failure {
        Failure::WrongPassword => {
            format!("Couldn't connect to “{name}”. Check the password and try again.")
        }
        Failure::Login => format!(
            "Couldn't sign in to “{name}”. Check your email or user name and password. If they're right, the network's server may use a different certificate or domain: check Advanced, or ask your school or work which to use."
        ),
        Failure::NoAddress => format!(
            "“{name}” accepted the login but didn't give this computer an address. Try again, or choose another network."
        ),
        Failure::NotFound if hidden => {
            format!("Couldn't find “{name}”. Check the name, and that the network is in range.")
        }
        Failure::NotFound => format!("“{name}” isn't in range any more."),
        Failure::TimedOut => format!("“{name}” took too long to answer. Try again."),
        Failure::Other => format!("Couldn't connect to “{name}”."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_by_kind_state_and_reason() {
        // Wrong WPA password: NetworkManager asks for new secrets, none come.
        assert_eq!(
            classify(Kind::Personal, 60, REASON_NO_SECRETS, false),
            Failure::WrongPassword
        );
        assert_eq!(
            classify(Kind::Enterprise, 50, REASON_SUPPLICANT_DISCONNECT, false),
            Failure::Login
        );
        assert_eq!(
            classify(Kind::Enterprise, 60, 0, true),
            Failure::Login,
            "an enterprise attempt that never got past authentication"
        );
        assert_eq!(
            classify(Kind::Personal, DEVICE_IP_CONFIG, 0, true),
            Failure::NoAddress
        );
        assert_eq!(
            classify(Kind::Open, 50, REASON_DHCP_FAILED, false),
            Failure::NoAddress
        );
        assert_eq!(
            classify(Kind::Personal, 30, REASON_SSID_NOT_FOUND, false),
            Failure::NotFound
        );
        assert_eq!(classify(Kind::Open, 40, 0, true), Failure::TimedOut);
        assert_eq!(classify(Kind::Open, 40, 1, false), Failure::Other);
    }

    #[test]
    fn messages_name_the_network() {
        assert!(message(Failure::Login, "eduroam", false).contains("check Advanced"));
        assert!(message(Failure::WrongPassword, "Home", false).contains("“Home”"));
        assert!(message(Failure::NotFound, "Lab", true).contains("Check the name"));
        assert!(!message(Failure::NotFound, "Lab", false).contains("Check the name"));
    }
}
