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

/// Replays `m` over `adb shell input`, collapsing each `DOWN -> MOVE* -> UP` segment
/// into `send_tap` (travel < 16 px) or `send_swipe` (preserving gesture duration).
pub async fn replay_over_adb(serial: &str, m: &TouchMacro, speed: f32, cancel: Arc<AtomicBool>) -> Result<usize> {
    let (w, h) = device::screen_size(serial).await?.unwrap_or((1080, 2400));
    let scale = speed.clamp(0.25, 4.0);
    let to_px = |nx: f32, ny: f32| {
        let x = (nx.clamp(0.0, 1.0) * w.saturating_sub(1) as f32).round() as u32;
        let y = (ny.clamp(0.0, 1.0) * h.saturating_sub(1) as f32).round() as u32;
        (x, y)
    };
    let mut actions = 0usize;
    let mut active_down: Option<(u32, u32, u32)> = None;
    let mut last_pos = (0u32, 0u32);
    for step in &m.steps {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        let wait_ms = ((step.delay_ms as f32) / scale).round() as u64;
        if wait_ms > 0 {
            if let Some((_, _, ref mut dur)) = active_down {
                *dur = dur.saturating_add(step.delay_ms);
            } else {
                tokio::time::sleep(Duration::from_millis(wait_ms)).await;
            }
        }
        if cancel.load(Ordering::Acquire) {
            break;
        }
        match step.event {
            MacroEvent::Key { keycode } => {
                device::send_keyevent(serial, keycode).await?;
                actions += 1;
            }
            MacroEvent::Touch { action: ACTION_DOWN, nx, ny } => {
                let p = to_px(nx, ny);
                active_down = Some((p.0, p.1, 0));
                last_pos = p;
            }
            MacroEvent::Touch { action: ACTION_MOVE, nx, ny } => {
                last_pos = to_px(nx, ny);
            }
            MacroEvent::Touch { action: ACTION_UP, nx, ny } => {
                let end = to_px(nx, ny);
                if let Some((x1, y1, dur)) = active_down.take() {
                    let dx = end.0.abs_diff(x1);
                    let dy = end.1.abs_diff(y1);
                    if dx.max(dy) < 16 {
                        device::send_tap(serial, x1, y1).await?;
                    } else {
                        let swipe_ms = ((dur as f32) / scale).round().clamp(80.0, 4000.0) as u32;
                        device::send_swipe(serial, x1, y1, end.0, end.1, swipe_ms).await?;
                    }
                    actions += 1;
                } else {
                    device::send_tap(serial, last_pos.0, last_pos.1).await?;
                    actions += 1;
                }
            }
            MacroEvent::Touch { .. } => {}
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
}
