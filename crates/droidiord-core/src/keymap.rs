//! Built-in gaming keymapper: maps keyboard keys and WASD clusters to multi-touch
//! normalized coordinates (`0.0..=1.0`) with disjoint pointer IDs.

use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Disjoint pointer-ID range reserved for keymapper fingers (away from mouse `u64::MAX` & pinch pointers).
pub const POINTER_ID_KEYMAP_BASE: u64 = 0x4B45_594D_4150_0000;
/// Android `MotionEvent` actions matching `droidiord_mirror::proto::action`.
pub const ACTION_DOWN: u8 = 0;
pub const ACTION_UP: u8 = 1;
pub const ACTION_MOVE: u8 = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeymapProfile {
    pub id: String,
    pub name: String,
    pub bindings: Vec<KeyBinding>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyBinding {
    pub label: String,
    pub action: KeyAction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum KeyAction {
    Tap { key: String, x: f32, y: f32 },
    Joystick { up: String, down: String, left: String, right: String, cx: f32, cy: f32, radius: f32 },
    Swipe { key: String, x1: f32, y1: f32, x2: f32, y2: f32, duration_ms: u32 },
}

/// Three ready-to-play built-in gaming profiles.
pub fn builtin_profiles() -> Vec<KeymapProfile> {
    let tap = |label: &str, key: &str, x: f32, y: f32| KeyBinding {
        label: label.into(),
        action: KeyAction::Tap { key: key.into(), x, y },
    };
    let stick = |cx: f32, cy: f32, radius: f32| KeyBinding {
        label: "Move".into(),
        action: KeyAction::Joystick {
            up: "w".into(),
            down: "s".into(),
            left: "a".into(),
            right: "d".into(),
            cx,
            cy,
            radius,
        },
    };
    vec![
        KeymapProfile {
            id: "moba".into(),
            name: "MOBA / Action RPG (WASD)".into(),
            bindings: vec![
                stick(0.16, 0.76, 0.11),
                tap("Attack", "space", 0.86, 0.78),
                tap("Skill 1", "q", 0.73, 0.84),
                tap("Skill 2", "e", 0.77, 0.68),
                tap("Skill 3", "r", 0.87, 0.58),
                tap("Interact", "f", 0.64, 0.74),
            ],
        },
        KeymapProfile {
            id: "fps".into(),
            name: "FPS / Shooter (WASD)".into(),
            bindings: vec![
                stick(0.16, 0.74, 0.11),
                tap("Jump", "space", 0.90, 0.62),
                tap("Crouch", "c", 0.83, 0.84),
                tap("Reload", "r", 0.75, 0.84),
                tap("Loot", "f", 0.66, 0.68),
                tap("Weapon 1", "1", 0.42, 0.89),
                tap("Weapon 2", "2", 0.56, 0.89),
                tap("Grenade", "g", 0.68, 0.84),
            ],
        },
        KeymapProfile {
            id: "platformer".into(),
            name: "Platformer / Arcade".into(),
            bindings: vec![
                stick(0.16, 0.78, 0.10),
                tap("Jump", "space", 0.86, 0.78),
                tap("Action", "j", 0.74, 0.78),
                KeyBinding {
                    label: "Dash".into(),
                    action: KeyAction::Swipe {
                        key: "k".into(),
                        x1: 0.74,
                        y1: 0.65,
                        x2: 0.90,
                        y2: 0.65,
                        duration_ms: 120,
                    },
                },
            ],
        },
    ]
}

fn in_unit(v: f32) -> bool {
    v.is_finite() && (0.0..=1.0).contains(&v)
}

/// Validates and parses a JSON keymap profile.
pub fn parse_profile_json(raw: &str) -> Result<KeymapProfile> {
    let profile: KeymapProfile =
        serde_json::from_str(raw).map_err(|e| Error::other(format!("invalid keymap JSON: {e}")))?;
    if profile.name.trim().is_empty() {
        return Err(Error::other("keymap profile name cannot be empty"));
    }
    if profile.bindings.is_empty() {
        return Err(Error::other("keymap profile must contain at least one binding"));
    }
    for b in &profile.bindings {
        match &b.action {
            KeyAction::Tap { x, y, .. } if !in_unit(*x) || !in_unit(*y) => {
                return Err(Error::other(format!("tap '{}' coordinates must be in 0.0..=1.0", b.label)));
            }
            KeyAction::Joystick { cx, cy, radius, .. } if !in_unit(*cx) || !in_unit(*cy) || !in_unit(*radius) => {
                return Err(Error::other(format!("joystick '{}' coordinates must be in 0.0..=1.0", b.label)));
            }
            KeyAction::Swipe { x1, y1, x2, y2, .. }
                if !in_unit(*x1) || !in_unit(*y1) || !in_unit(*x2) || !in_unit(*y2) =>
            {
                return Err(Error::other(format!("swipe '{}' coordinates must be in 0.0..=1.0", b.label)));
            }
            _ => {}
        }
    }
    Ok(profile)
}

#[derive(Debug, Clone, PartialEq)]
pub struct TouchOp {
    pub action: u8,
    pub pointer_id: u64,
    pub nx: f32,
    pub ny: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SwipeOp {
    pub pointer_id: u64,
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub duration_ms: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum KeymapDown {
    NotBound,
    Consumed { touches: Vec<TouchOp>, swipe: Option<SwipeOp> },
}

#[derive(Debug, Default)]
struct StickState {
    up: bool,
    down: bool,
    left: bool,
    right: bool,
    active: bool,
    last_pos: (f32, f32),
}

impl StickState {
    fn vector(&self) -> Option<(f32, f32)> {
        let mut dx = 0.0_f32;
        let mut dy = 0.0_f32;
        if self.left {
            dx -= 1.0;
        }
        if self.right {
            dx += 1.0;
        }
        if self.up {
            dy -= 1.0;
        }
        if self.down {
            dy += 1.0;
        }
        if dx == 0.0 && dy == 0.0 {
            return None;
        }
        if dx != 0.0 && dy != 0.0 {
            dx *= std::f32::consts::FRAC_1_SQRT_2;
            dy *= std::f32::consts::FRAC_1_SQRT_2;
        }
        Some((dx, dy))
    }
}

/// Pure stateful keymapper translating keyboard transitions into normalized touch ops.
#[derive(Debug)]
pub struct KeymapEngine {
    profile: KeymapProfile,
    held_keys: HashSet<String>,
    taps: HashMap<usize, (f32, f32)>,
    sticks: HashMap<usize, StickState>,
}

impl KeymapEngine {
    pub fn new(profile: KeymapProfile) -> Self {
        Self { profile, held_keys: HashSet::new(), taps: HashMap::new(), sticks: HashMap::new() }
    }

    pub fn profile(&self) -> &KeymapProfile {
        &self.profile
    }

    pub fn is_key_held(&self, key: &str) -> bool {
        self.held_keys.contains(&key.to_ascii_lowercase())
    }

    fn pointer_for(slot: usize) -> u64 {
        POINTER_ID_KEYMAP_BASE + slot as u64
    }

    pub fn on_key_down(&mut self, key: &str) -> KeymapDown {
        let k = key.to_ascii_lowercase();
        let mut matched = false;
        let mut touches = Vec::new();
        let mut swipe = None;
        let already = self.held_keys.contains(&k);

        for (slot, binding) in self.profile.bindings.iter().enumerate() {
            match &binding.action {
                KeyAction::Tap { key: bk, x, y } if bk.eq_ignore_ascii_case(&k) => {
                    matched = true;
                    if !already {
                        self.taps.insert(slot, (*x, *y));
                        touches.push(TouchOp {
                            action: ACTION_DOWN,
                            pointer_id: Self::pointer_for(slot),
                            nx: *x,
                            ny: *y,
                        });
                    }
                }
                KeyAction::Swipe { key: bk, x1, y1, x2, y2, duration_ms } if bk.eq_ignore_ascii_case(&k) => {
                    matched = true;
                    if !already {
                        swipe = Some(SwipeOp {
                            pointer_id: Self::pointer_for(slot),
                            x1: *x1,
                            y1: *y1,
                            x2: *x2,
                            y2: *y2,
                            duration_ms: (*duration_ms).max(40),
                        });
                    }
                }
                KeyAction::Joystick { up, down, left, right, cx, cy, radius } => {
                    let hit = if up.eq_ignore_ascii_case(&k) {
                        Some(0)
                    } else if down.eq_ignore_ascii_case(&k) {
                        Some(1)
                    } else if left.eq_ignore_ascii_case(&k) {
                        Some(2)
                    } else if right.eq_ignore_ascii_case(&k) {
                        Some(3)
                    } else {
                        None
                    };
                    if let Some(dir) = hit {
                        matched = true;
                        if !already {
                            let st = self.sticks.entry(slot).or_default();
                            match dir {
                                0 => st.up = true,
                                1 => st.down = true,
                                2 => st.left = true,
                                _ => st.right = true,
                            }
                            if let Some((dx, dy)) = st.vector() {
                                let tx = (cx + dx * radius).clamp(0.0, 1.0);
                                let ty = (cy + dy * radius).clamp(0.0, 1.0);
                                let ptr = Self::pointer_for(slot);
                                if !st.active {
                                    st.active = true;
                                    touches.push(TouchOp { action: ACTION_DOWN, pointer_id: ptr, nx: *cx, ny: *cy });
                                }
                                st.last_pos = (tx, ty);
                                touches.push(TouchOp { action: ACTION_MOVE, pointer_id: ptr, nx: tx, ny: ty });
                            } else if st.active {
                                st.active = false;
                                touches.push(TouchOp {
                                    action: ACTION_UP,
                                    pointer_id: Self::pointer_for(slot),
                                    nx: st.last_pos.0,
                                    ny: st.last_pos.1,
                                });
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if !matched {
            return KeymapDown::NotBound;
        }
        self.held_keys.insert(k);
        KeymapDown::Consumed { touches, swipe }
    }

    pub fn on_key_up(&mut self, key: &str) -> Vec<TouchOp> {
        let k = key.to_ascii_lowercase();
        if !self.held_keys.remove(&k) {
            return Vec::new();
        }
        let mut touches = Vec::new();
        for (slot, binding) in self.profile.bindings.iter().enumerate() {
            match &binding.action {
                KeyAction::Tap { key: bk, .. } if bk.eq_ignore_ascii_case(&k) => {
                    if let Some((x, y)) = self.taps.remove(&slot) {
                        touches.push(TouchOp { action: ACTION_UP, pointer_id: Self::pointer_for(slot), nx: x, ny: y });
                    }
                }
                KeyAction::Joystick { up, down, left, right, cx, cy, radius } => {
                    let hit = if up.eq_ignore_ascii_case(&k) {
                        Some(0)
                    } else if down.eq_ignore_ascii_case(&k) {
                        Some(1)
                    } else if left.eq_ignore_ascii_case(&k) {
                        Some(2)
                    } else if right.eq_ignore_ascii_case(&k) {
                        Some(3)
                    } else {
                        None
                    };
                    if let Some(dir) = hit
                        && let Some(st) = self.sticks.get_mut(&slot)
                    {
                        match dir {
                            0 => st.up = false,
                            1 => st.down = false,
                            2 => st.left = false,
                            _ => st.right = false,
                        }
                        let ptr = Self::pointer_for(slot);
                        if let Some((dx, dy)) = st.vector() {
                            let tx = (cx + dx * radius).clamp(0.0, 1.0);
                            let ty = (cy + dy * radius).clamp(0.0, 1.0);
                            if !st.active {
                                st.active = true;
                                touches.push(TouchOp { action: ACTION_DOWN, pointer_id: ptr, nx: *cx, ny: *cy });
                            }
                            st.last_pos = (tx, ty);
                            touches.push(TouchOp { action: ACTION_MOVE, pointer_id: ptr, nx: tx, ny: ty });
                        } else if st.active {
                            st.active = false;
                            touches.push(TouchOp {
                                action: ACTION_UP,
                                pointer_id: ptr,
                                nx: st.last_pos.0,
                                ny: st.last_pos.1,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        touches
    }

    /// Cleanly lifts every active joystick and tap finger (focus loss, mode switch, disconnect).
    pub fn release_all(&mut self) -> Vec<TouchOp> {
        self.held_keys.clear();
        let mut touches = Vec::new();
        for (slot, (x, y)) in self.taps.drain() {
            touches.push(TouchOp { action: ACTION_UP, pointer_id: Self::pointer_for(slot), nx: x, ny: y });
        }
        for (slot, mut st) in self.sticks.drain() {
            if st.active {
                st.active = false;
                touches.push(TouchOp {
                    action: ACTION_UP,
                    pointer_id: Self::pointer_for(slot),
                    nx: st.last_pos.0,
                    ny: st.last_pos.1,
                });
            }
        }
        touches
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasd_joystick_normalizes_diagonals_and_keeps_disjoint_tap_pointers() {
        let profile = builtin_profiles().into_iter().next().unwrap();
        let mut engine = KeymapEngine::new(profile);

        // Press W -> Down at center + Move up.
        let KeymapDown::Consumed { touches: t_w, .. } = engine.on_key_down("W") else { panic!("expected bound") };
        assert_eq!(t_w.len(), 2);
        assert_eq!(t_w[0].action, ACTION_DOWN);
        assert_eq!(t_w[1].action, ACTION_MOVE);
        let stick_ptr = t_w[0].pointer_id;

        // Repeat W -> idempotent (no duplicate Down/Move).
        let KeymapDown::Consumed { touches: t_rep, .. } = engine.on_key_down("w") else { panic!("expected bound") };
        assert!(t_rep.is_empty());

        // Add D -> diagonal Move normalized by 1/sqrt(2).
        let KeymapDown::Consumed { touches: t_d, .. } = engine.on_key_down("d") else { panic!("expected bound") };
        assert_eq!(t_d.len(), 1);
        let dx = t_d[0].nx - 0.16;
        let dy = t_d[0].ny - 0.76;
        assert!(((dx * dx + dy * dy).sqrt() - 0.11).abs() < 0.002);

        // Simultaneous Space attack uses a disjoint pointer ID.
        let KeymapDown::Consumed { touches: t_sp, .. } = engine.on_key_down("space") else { panic!("expected bound") };
        assert_eq!(t_sp.len(), 1);
        assert_ne!(t_sp[0].pointer_id, stick_ptr);

        // Release W while D is still held -> Move right, not Up.
        let up_w = engine.on_key_up("w");
        assert_eq!(up_w.len(), 1);
        assert_eq!(up_w[0].action, ACTION_MOVE);
        assert!((up_w[0].ny - 0.76).abs() < 0.002);

        // Release all lifts both stick and space cleanly.
        let released = engine.release_all();
        assert_eq!(released.len(), 2);
        assert!(released.iter().all(|o| o.action == ACTION_UP));
        assert!(engine.on_key_up("d").is_empty());
    }

    #[test]
    fn validates_profile_json_bounds() {
        let valid = serde_json::to_string(&builtin_profiles()[2]).unwrap();
        assert!(parse_profile_json(&valid).is_ok());

        let bad =
            r#"{"id":"x","name":"Bad","bindings":[{"label":"OOB","action":{"kind":"tap","key":"a","x":1.5,"y":0.5}}]}"#;
        assert!(parse_profile_json(bad).is_err());

        let empty = r#"{"id":"x","name":"Empty","bindings":[]}"#;
        assert!(parse_profile_json(empty).is_err());
    }

    #[test]
    fn opposing_stick_keys_lift_and_resume_cleanly() {
        let mut engine = KeymapEngine::new(builtin_profiles()[0].clone());
        let KeymapDown::Consumed { touches: down_w, .. } = engine.on_key_down("w") else { panic!("expected bound") };
        assert!(down_w.iter().any(|t| t.action == ACTION_DOWN));

        // Pressing S while holding W cancels the vector -> lift virtual finger instead of stalling Up.
        let KeymapDown::Consumed { touches: down_s, .. } = engine.on_key_down("s") else { panic!("expected bound") };
        assert_eq!(down_s.len(), 1);
        assert_eq!(down_s[0].action, ACTION_UP);

        // Releasing W leaves S active -> touch back down moving South.
        let up_w = engine.on_key_up("w");
        assert!(up_w.iter().any(|t| t.action == ACTION_DOWN));
    }
}
