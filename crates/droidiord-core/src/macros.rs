//! Resolution-independent touch & key macro recorder with fleet ADB replay.

use crate::device;
use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const MAX_STEPS: usize = 2000;
const MOVE_THROTTLE_MS: u128 = 25;
const MAX_STEP_DELAY_MS: u32 = 10_000;
const ACTION_DOWN: u8 = 0;
const ACTION_UP: u8 = 1;
const ACTION_MOVE: u8 = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MacroEvent {
    Touch { action: u8, nx: f32, ny: f32 },
    Key { keycode: u32 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroStep {
    pub delay_ms: u32,
    pub event: MacroEvent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TouchMacro {
    pub id: String,
    pub name: String,
    pub steps: Vec<MacroStep>,
}

/// Captures normalized `(0.0..=1.0)` touch and key events with move throttling.
#[derive(Debug, Default)]
pub struct MacroRecorder {
    steps: Vec<MacroStep>,
    last_event: Option<Instant>,
    last_move: Option<Instant>,
}

impl MacroRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    fn delay_since_last(&mut self, now: Instant) -> u32 {
        let ms = match self.last_event {
            Some(prev) => now.saturating_duration_since(prev).as_millis().min(MAX_STEP_DELAY_MS as u128) as u32,
            None => 0,
        };
        self.last_event = Some(now);
        ms
    }

    pub fn record_touch(&mut self, action: u8, x: i32, y: i32, fw: u32, fh: u32, now: Instant) {
        if self.steps.len() >= MAX_STEPS || fw == 0 || fh == 0 {
            return;
        }
        if action == ACTION_DOWN {
            self.last_move = Some(now);
        } else if action == ACTION_MOVE {
            if self.last_move.is_some_and(|t| now.saturating_duration_since(t).as_millis() < MOVE_THROTTLE_MS) {
                return;
            }
            self.last_move = Some(now);
        } else if action == ACTION_UP {
            self.last_move = None;
        }
        let max_x = fw.saturating_sub(1).max(1) as f32;
        let max_y = fh.saturating_sub(1).max(1) as f32;
        let nx = (x as f32 / max_x).clamp(0.0, 1.0);
        let ny = (y as f32 / max_y).clamp(0.0, 1.0);
        let delay_ms = self.delay_since_last(now);
        self.steps.push(MacroStep { delay_ms, event: MacroEvent::Touch { action, nx, ny } });
    }

    pub fn record_key(&mut self, keycode: u32, now: Instant) {
        if self.steps.len() >= MAX_STEPS {
            return;
        }
        let delay_ms = self.delay_since_last(now);
        self.steps.push(MacroStep { delay_ms, event: MacroEvent::Key { keycode } });
    }

    pub fn finish(self, name: String) -> Option<TouchMacro> {
        if self.steps.is_empty() {
            return None;
        }
        let id = format!("mac-{}", chrono::Utc::now().timestamp_millis());
        let label = if name.trim().is_empty() { "Recorded macro".to_string() } else { name.trim().to_string() };
        Some(TouchMacro { id, name: label, steps: self.steps })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ReplayOp {
    Sleep(u64),
    Key(u32),
    Tap(u32, u32),
    Swipe(u32, u32, u32, u32, u32),
}

const LONG_PRESS_MIN_MS: u32 = 250;

fn normalize_speed(speed: f32) -> f32 {
    if speed.is_finite() { speed.clamp(0.25, 4.0) } else { 1.0 }
}

/// Converts normalized recorded macro steps into concrete ADB replay operations.
fn plan_replay(steps: &[MacroStep], width: u32, height: u32, speed: f32) -> Vec<ReplayOp> {
    let scale = normalize_speed(speed);
    let to_px = |nx: f32, ny: f32| {
        let nx = if nx.is_finite() { nx.clamp(0.0, 1.0) } else { 0.0 };
        let ny = if ny.is_finite() { ny.clamp(0.0, 1.0) } else { 0.0 };
        let x = (nx * width.saturating_sub(1) as f32).round() as u32;
        let y = (ny * height.saturating_sub(1) as f32).round() as u32;
        (x, y)
    };
    let mut ops = Vec::new();
    let mut active_down: Option<(u32, u32, u32)> = None;
    for step in steps {
        let wait_ms = ((step.delay_ms as f32) / scale).round() as u64;
        if wait_ms > 0 {
            if matches!(step.event, MacroEvent::Key { .. }) {
                ops.push(ReplayOp::Sleep(wait_ms));
            } else if let Some((_, _, ref mut dur)) = active_down {
                *dur = dur.saturating_add(step.delay_ms);
            } else {
                ops.push(ReplayOp::Sleep(wait_ms));
            }
        }
        match step.event {
            MacroEvent::Key { keycode } => ops.push(ReplayOp::Key(keycode)),
            MacroEvent::Touch { action: ACTION_DOWN, nx, ny } => {
                let p = to_px(nx, ny);
                active_down = Some((p.0, p.1, 0));
            }
            MacroEvent::Touch { action: ACTION_MOVE, .. } => {}
            MacroEvent::Touch { action: ACTION_UP, nx, ny } => {
                let end = to_px(nx, ny);
                if let Some((x1, y1, dur)) = active_down.take() {
                    let dx = end.0.abs_diff(x1);
                    let dy = end.1.abs_diff(y1);
                    if dx.max(dy) < 16 {
                        if dur >= LONG_PRESS_MIN_MS {
                            let hold_ms = ((dur as f32) / scale).round().clamp(80.0, 4000.0) as u32;
                            ops.push(ReplayOp::Swipe(x1, y1, x1, y1, hold_ms));
                        } else {
                            ops.push(ReplayOp::Tap(x1, y1));
                        }
                    } else {
                        let swipe_ms = ((dur as f32) / scale).round().clamp(80.0, 4000.0) as u32;
                        ops.push(ReplayOp::Swipe(x1, y1, end.0, end.1, swipe_ms));
                    }
                } else {
                    ops.push(ReplayOp::Tap(end.0, end.1));
                }
            }
            MacroEvent::Touch { .. } => {}
        }
    }
    ops
}

/// Replays `m` over `adb shell input`, collapsing each `DOWN -> MOVE* -> UP` segment
/// into `send_tap`, stationary long-press `send_swipe`, or directional `send_swipe`.
pub async fn replay_over_adb(serial: &str, m: &TouchMacro, speed: f32, cancel: Arc<AtomicBool>) -> Result<usize> {
    let (w, h) = device::screen_size(serial).await?.unwrap_or((1080, 2400));
    let mut actions = 0usize;
    for op in plan_replay(&m.steps, w, h, speed) {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        match op {
            ReplayOp::Sleep(ms) => tokio::time::sleep(Duration::from_millis(ms)).await,
            ReplayOp::Key(keycode) => {
                device::send_keyevent(serial, keycode).await?;
                actions += 1;
            }
            ReplayOp::Tap(x, y) => {
                device::send_tap(serial, x, y).await?;
                actions += 1;
            }
            ReplayOp::Swipe(x1, y1, x2, y2, ms) => {
                device::send_swipe(serial, x1, y1, x2, y2, ms).await?;
                actions += 1;
            }
        }
    }
    Ok(actions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_normalizes_throttles_moves_and_round_trips_json() {
        let mut rec = MacroRecorder::new();
        assert!(rec.is_empty());
        let t0 = Instant::now();
        rec.record_touch(ACTION_DOWN, 500, 1000, 1001, 2001, t0);
        rec.record_touch(ACTION_MOVE, 520, 1000, 1001, 2001, t0 + Duration::from_millis(10));
        rec.record_touch(ACTION_MOVE, 550, 1000, 1001, 2001, t0 + Duration::from_millis(40));
        rec.record_touch(ACTION_MOVE, 580, 1000, 1001, 2001, t0 + Duration::from_millis(50)); // throttled
        rec.record_touch(ACTION_UP, 600, 1000, 1001, 2001, t0 + Duration::from_millis(80));
        rec.record_key(4, t0 + Duration::from_millis(150));

        assert_eq!(rec.len(), 4);
        let mac = rec.finish("Test swipe".into()).unwrap();
        assert_eq!(mac.name, "Test swipe");
        assert!(
            matches!(mac.steps[0].event, MacroEvent::Touch { action: ACTION_DOWN, nx, ny } if (nx - 0.5).abs() < 0.001 && (ny - 0.5).abs() < 0.001)
        );
        assert_eq!(mac.steps[3].delay_ms, 70);

        let json = serde_json::to_string(&mac).unwrap();
        let back: TouchMacro = serde_json::from_str(&json).unwrap();
        assert_eq!(back, mac);
        assert!(MacroRecorder::new().finish("empty".into()).is_none());
    }

    #[test]
    fn plan_replay_handles_nan_speed_long_press_orphan_up_and_keys() {
        let steps = vec![
            MacroStep { delay_ms: 0, event: MacroEvent::Touch { action: ACTION_DOWN, nx: 0.5, ny: 0.5 } },
            MacroStep { delay_ms: 100, event: MacroEvent::Key { keycode: 4 } },
            MacroStep { delay_ms: 600, event: MacroEvent::Touch { action: ACTION_UP, nx: 0.5, ny: 0.5 } },
            MacroStep { delay_ms: 0, event: MacroEvent::Touch { action: ACTION_UP, nx: 0.25, ny: 0.75 } },
        ];
        let ops = plan_replay(&steps, 1001, 2001, f32::NAN);
        assert_eq!(
            ops,
            vec![
                ReplayOp::Sleep(100),
                ReplayOp::Key(4),
                ReplayOp::Swipe(500, 1000, 500, 1000, 600),
                ReplayOp::Tap(250, 1500),
            ]
        );
    }
}
