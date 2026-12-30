//! Bring back a mirror whose device dropped (scrcpy exit code 2).
//!
//! The schedule is a pure state machine so it is tested without devices or
//! clocks: the UI feeds it the device list on every change and acts on what
//! it returns (one window, one retry).

use crate::adb::Device;
use crate::dex::DexLaunch;
use crate::scrcpy::ScrcpyConfig;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long a dropped device may take to come back.
pub const WINDOW: Duration = Duration::from_secs(60);
/// A device that never left the list (adb reconnected under us) must stay
/// online this long before the mirror restarts, so a flapping link settles.
pub const DEBOUNCE: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone)]
struct Pending {
    config: ScrcpyConfig,
    since: Instant,
    saw_absent: bool,
}

#[derive(Debug, Clone)]
struct PendingDex {
    launches: Vec<DexLaunch>,
    since: Instant,
    saw_absent: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ReconnectAction {
    /// The device is back: start this config again.
    Restart { serial: String, config: Box<ScrcpyConfig> },
    /// The device is back: relaunch its previously open `scrcpy.exe` DeX windows.
    RestartDex { serial: String, launches: Vec<DexLaunch> },
    /// The window passed without the device coming back.
    GaveUp { serial: String },
}

#[derive(Debug, Default)]
pub struct ReconnectSchedule {
    pending: HashMap<String, Pending>,
    dex_pending: HashMap<String, PendingDex>,
}

impl ReconnectSchedule {
    /// Wait for `serial` to come back, then restart `config`.
    pub fn schedule(&mut self, serial: &str, config: ScrcpyConfig, now: Instant) {
        self.pending.insert(serial.to_string(), Pending { config, since: now, saw_absent: false });
    }

    /// Wait for `serial` to come back, then relaunch its `scrcpy.exe` DeX windows.
    /// Appends to any launches already queued for `serial` rather than overwriting them.
    pub fn schedule_dex(&mut self, serial: &str, launches: Vec<DexLaunch>, now: Instant) {
        if launches.is_empty() {
            return;
        }
        match self.dex_pending.get_mut(serial) {
            Some(existing) => {
                for launch in launches {
                    if !existing.launches.iter().any(|l| l.package == launch.package) {
                        existing.launches.push(launch);
                    }
                }
                existing.since = now;
            }
            None => {
                self.dex_pending.insert(serial.to_string(), PendingDex { launches, since: now, saw_absent: false });
            }
        }
    }

    pub fn cancel(&mut self, serial: &str) {
        self.pending.remove(serial);
    }

    pub fn cancel_dex(&mut self, serial: &str) {
        self.dex_pending.remove(serial);
    }

    pub fn is_pending(&self, serial: &str) -> bool {
        self.pending.contains_key(serial) || self.dex_pending.contains_key(serial)
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty() || !self.dex_pending.is_empty()
    }

    /// Feed the current device list; returns what to do now.
    pub fn on_devices(&mut self, devices: &[Device], now: Instant) -> Vec<ReconnectAction> {
        let mut actions = Vec::new();
        let mut done = Vec::new();
        for (serial, pending) in &mut self.pending {
            if now.duration_since(pending.since) > WINDOW {
                done.push(serial.clone());
                actions.push(ReconnectAction::GaveUp { serial: serial.clone() });
                continue;
            }
            let Some(device) = devices.iter().find(|d| &d.serial == serial) else {
                pending.saw_absent = true;
                continue;
            };
            if !device.is_online() {
                pending.saw_absent = true;
                continue;
            }
            if !pending.saw_absent && now.duration_since(pending.since) < DEBOUNCE {
                continue;
            }
            done.push(serial.clone());
            actions.push(ReconnectAction::Restart { serial: serial.clone(), config: Box::new(pending.config.clone()) });
        }
        for serial in done {
            self.pending.remove(&serial);
        }

        let mut dex_done = Vec::new();
        for (serial, pending) in &mut self.dex_pending {
            if now.duration_since(pending.since) > WINDOW {
                dex_done.push(serial.clone());
                continue;
            }
            let Some(device) = devices.iter().find(|d| &d.serial == serial) else {
                pending.saw_absent = true;
                continue;
            };
            if !device.is_online() {
                pending.saw_absent = true;
                continue;
            }
            if !pending.saw_absent && now.duration_since(pending.since) < DEBOUNCE {
                continue;
            }
            dex_done.push(serial.clone());
            actions.push(ReconnectAction::RestartDex { serial: serial.clone(), launches: pending.launches.clone() });
        }
        for serial in dex_done {
            self.dex_pending.remove(&serial);
        }

        actions.sort_by_key(|a| match a {
            ReconnectAction::GaveUp { serial } => (0u8, serial.clone()),
            ReconnectAction::Restart { serial, .. } => (1u8, serial.clone()),
            ReconnectAction::RestartDex { serial, .. } => (2u8, serial.clone()),
        });
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(serial: &str, state: &str) -> Device {
        Device { serial: serial.into(), state: state.into(), connection: "usb".into(), model: None }
    }

    #[test]
    fn a_device_that_left_and_came_back_is_restarted() {
        let t0 = Instant::now();
        let mut schedule = ReconnectSchedule::default();
        schedule.schedule("A", ScrcpyConfig::default(), t0);
        assert!(schedule.on_devices(&[], t0 + Duration::from_secs(1)).is_empty());
        let actions = schedule.on_devices(&[device("A", "device")], t0 + Duration::from_secs(2));
        assert!(matches!(&actions[..], [ReconnectAction::Restart { serial, .. }] if serial == "A"));
        assert!(!schedule.is_pending("A"));
    }

    #[test]
    fn a_device_that_never_left_waits_for_the_debounce() {
        let t0 = Instant::now();
        let mut schedule = ReconnectSchedule::default();
        schedule.schedule("A", ScrcpyConfig::default(), t0);
        assert!(schedule.on_devices(&[device("A", "device")], t0 + Duration::from_millis(500)).is_empty());
        assert_eq!(schedule.on_devices(&[device("A", "device")], t0 + Duration::from_secs(2)).len(), 1);
    }

    #[test]
    fn an_offline_device_keeps_waiting() {
        let t0 = Instant::now();
        let mut schedule = ReconnectSchedule::default();
        schedule.schedule("A", ScrcpyConfig::default(), t0);
        assert!(schedule.on_devices(&[device("A", "offline")], t0 + Duration::from_secs(5)).is_empty());
        assert!(schedule.is_pending("A"));
    }

    #[test]
    fn dropped_dex_windows_relaunch_when_device_returns() {
        let t0 = Instant::now();
        let mut schedule = ReconnectSchedule::default();
        let launch = DexLaunch { serial: "A".into(), package: "com.example.app".into(), ..DexLaunch::default() };
        schedule.schedule_dex("A", vec![launch.clone()], t0);
        assert!(schedule.has_pending());
        assert!(schedule.on_devices(&[], t0 + Duration::from_secs(1)).is_empty());
        let actions = schedule.on_devices(&[device("A", "device")], t0 + Duration::from_secs(2));
        assert_eq!(actions, vec![ReconnectAction::RestartDex { serial: "A".into(), launches: vec![launch] }]);
        assert!(!schedule.has_pending());
    }

    #[test]
    fn the_schedule_gives_up_after_the_window() {
        let t0 = Instant::now();
        let mut schedule = ReconnectSchedule::default();
        schedule.schedule("A", ScrcpyConfig::default(), t0);
        let actions = schedule.on_devices(&[], t0 + WINDOW + Duration::from_secs(1));
        assert_eq!(actions, vec![ReconnectAction::GaveUp { serial: "A".into() }]);
        assert!(!schedule.is_pending("A"));
    }
}
