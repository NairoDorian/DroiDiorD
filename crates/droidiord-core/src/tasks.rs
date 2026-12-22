//! Which app runs on which display: the task list of `dumpsys activity activities`.
//!
//! The dump lists each display (`Display #N (activities from top to bottom):`),
//! then its tasks (`* Task{… #ID type=… visible=…}`, nested for containers) and,
//! under each leaf task, its activities top first (`* Hist  #k: ActivityRecord{… pkg/.Activity tID}`).
//! Checked against an Android 15 emulator (2026-12-22).

use crate::adb::require_adb;
use crate::error::{Error, Result};
use crate::process::tokio_command;
use serde::Serialize;

/// One task on one display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DisplayTask {
    pub display_id: u32,
    pub task_id: u32,
    /// Package of the task's top activity.
    pub package: String,
    /// Top activity, e.g. `com.android.settings/.SubSettings`.
    pub activity: String,
    pub visible: bool,
    /// A launcher (home) task.
    pub home: bool,
}

/// Tasks of every display, topmost first within a display.
pub async fn list(serial: &str) -> Result<Vec<DisplayTask>> {
    let adb = require_adb()?;
    let output =
        tokio_command(&adb).args(["-s", serial, "shell", "dumpsys", "activity", "activities"]).output().await?;
    if !output.status.success() {
        return Err(Error::other("dumpsys activity failed: the device may be offline"));
    }
    Ok(parse(&String::from_utf8_lossy(&output.stdout)))
}

/// Parse `dumpsys activity activities`. Container tasks without activities are skipped.
pub fn parse(text: &str) -> Vec<DisplayTask> {
    let mut tasks = Vec::new();
    let mut display: Option<u32> = None;
    // The innermost task header seen whose top activity has not come yet: (id, visible, home).
    let mut pending: Option<(u32, bool, bool)> = None;
    for line in text.lines() {
        if !line.is_empty() && !line.starts_with(' ') {
            // A new top-level section: a display, or the end of the display list.
            display = line.strip_prefix("Display #").and_then(|rest| rest.split_whitespace().next()?.parse().ok());
            pending = None;
            continue;
        }
        let Some(display_id) = display else { continue };
        let line = line.trim_start();
        if let Some(rest) = line.strip_prefix("* Task{") {
            pending = parse_task_header(rest);
        } else if line.starts_with("* Hist ")
            && let Some((task_id, visible, home)) = pending.take()
            && let Some(activity) = record_component(line)
        {
            let package = activity.split('/').next().unwrap_or_default().to_string();
            tasks.push(DisplayTask { display_id, task_id, package, activity, visible, home });
        }
    }
    tasks
}

/// `10b378 #15 type=standard … visible=true …}` to (id, visible, home).
fn parse_task_header(rest: &str) -> Option<(u32, bool, bool)> {
    let mut id = None;
    let (mut visible, mut home) = (false, false);
    for token in rest.trim_end_matches('}').split_whitespace() {
        if let Some(n) = token.strip_prefix('#') {
            id = n.parse().ok();
        } else if token == "type=home" {
            home = true;
        } else if token == "visible=true" {
            visible = true;
        }
    }
    Some((id?, visible, home))
}

/// The component of `ActivityRecord{535caea u0 com.android.settings/.SubSettings t15}`.
fn record_component(line: &str) -> Option<String> {
    let inside = line.split_once("ActivityRecord{")?.1.split('}').next()?;
    let component = inside.split_whitespace().nth(2)?;
    component.contains('/').then(|| component.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Trimmed from an Android 15 emulator with Settings on virtual display 11.
    const DUMP: &str = "ACTIVITY MANAGER ACTIVITIES (dumpsys activity activities)
Display #11 (activities from top to bottom):
  * Task{10b378 #15 type=standard A=1000:com.android.settings.root U=0 visible=true visibleRequested=true mode=fullscreen translucent=false sz=2}
    isSleeping=false
    topResumedActivity=ActivityRecord{535caea u0 com.android.settings/.SubSettings t15}
    * Hist  #1: ActivityRecord{535caea u0 com.android.settings/.SubSettings t15}
      packageName=com.android.settings processName=com.android.settings
    * Hist  #0: ActivityRecord{96e91ea u0 com.android.settings/.Settings t15}
      packageName=com.android.settings processName=com.android.settings

  * Task{9000803 #24 type=home U=0 visible=false visibleRequested=false mode=fullscreen translucent=true sz=1}
    * Task{fd057ac #25 type=home A=10179:com.google.android.apps.nexuslauncher U=0 rootTaskId=24 visible=false visibleRequested=false mode=fullscreen translucent=true sz=1}
      * Hist  #0: ActivityRecord{36305fe u0 com.google.android.apps.nexuslauncher/com.android.launcher3.secondarydisplay.SecondaryDisplayLauncher t25}

  Resumed activities in task display areas (from top to bottom):
    Resumed: ActivityRecord{535caea u0 com.android.settings/.SubSettings t15}

Display #0 (activities from top to bottom):

  * Task{a0ce3c #1 type=home U=0 visible=true visibleRequested=true mode=fullscreen translucent=false sz=1}
    * Task{f1d8af2 #7 type=home I=com.google.android.apps.nexuslauncher/.NexusLauncherActivity U=0 rootTaskId=1 visible=true visibleRequested=true mode=fullscreen translucent=false sz=2}
      mLastPausedActivity: ActivityRecord{db3a7c0 u0 com.google.android.apps.nexuslauncher/.NexusLauncherActivity t7}
      * Hist  #1: ActivityRecord{db3a7c0 u0 com.google.android.apps.nexuslauncher/.NexusLauncherActivity t7}

  * Task{5fbd22b #8 type=undefined U=0 visible=false visibleRequested=false mode=fullscreen translucent=true sz=2}
    mCreatedByOrganizer=true
    * Task{636607 #10 type=undefined U=0 rootTaskId=8 visible=false visibleRequested=false mode=multi-window translucent=true sz=0}
ActivityTaskSupervisor state:
  * Task{ffffff #99 type=standard U=0 visible=true sz=1}
    * Hist  #0: ActivityRecord{1 u0 not.a/.Display t99}
";

    #[test]
    fn tasks_per_display_top_first() {
        let tasks = parse(DUMP);
        let summary: Vec<_> =
            tasks.iter().map(|t| (t.display_id, t.task_id, t.package.as_str(), t.visible, t.home)).collect();
        assert_eq!(
            summary,
            vec![
                (11, 15, "com.android.settings", true, false),
                (11, 25, "com.google.android.apps.nexuslauncher", false, true),
                (0, 7, "com.google.android.apps.nexuslauncher", true, true),
            ]
        );
        assert_eq!(tasks[0].activity, "com.android.settings/.SubSettings");
    }

    #[test]
    fn junk_is_empty() {
        assert!(parse("").is_empty());
        assert!(parse("Display #x\n  * Task{ #nope}\n  * Hist  #0: ActivityRecord{}\n").is_empty());
    }
}
