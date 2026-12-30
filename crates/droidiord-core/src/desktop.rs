//! The desktop-mode shell layout: wallpaper, desktop shortcuts and folders,
//! taskbar pins, widgets and the default window engine. Persisted per device
//! (or under `default`). Field names match OMEGUI's `DexShellConfig`, so its
//! backups import unchanged.

use serde::{Deserialize, Serialize};

/// The settings key used when no device is selected.
pub const DEFAULT_SHELL: &str = "default";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderChild {
    pub package_name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form_factor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GridKind {
    App,
    Folder,
}

/// One desktop icon: an app shortcut or a folder of shortcuts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GridItem {
    pub id: String,
    pub kind: GridKind,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form_factor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<FolderChild>>,
}

impl GridItem {
    pub fn app(package: &str, label: &str, form_factor: &str) -> Self {
        Self {
            id: format!("app-{package}"),
            kind: GridKind::App,
            label: label.to_string(),
            package_name: Some(package.to_string()),
            form_factor: Some(form_factor.to_string()),
            children: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Widgets {
    pub telemetry: bool,
    pub media: bool,
    pub quick_actions: bool,
}

impl Default for Widgets {
    fn default() -> Self {
        Self { telemetry: true, media: true, quick_actions: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DesktopShell {
    /// `preset` | `image`
    pub wallpaper_type: String,
    /// A wallpaper id for `preset`, a file path or URL for `image`.
    pub wallpaper_value: String,
    pub wallpaper_blur: u32,
    /// Darkening over the wallpaper, 0..=80 percent.
    pub wallpaper_dim: u32,
    /// `bottom` | `floating` | `top`
    pub taskbar_pos: String,
    /// `small` | `medium` | `large`
    pub icon_size: String,
    pub grid_items: Vec<GridItem>,
    pub pinned_packages: Vec<String>,
    pub widgets: Widgets,
    pub default_form_factor: String,
    pub default_fps: u32,
    pub default_codec: String,
    pub default_hwdec: String,
    pub flex_display: bool,
    pub keep_active: bool,
    pub no_decorations: bool,
    pub turn_screen_off: bool,
    pub force_stop_on_launch: bool,
    /// Columns used to tile new windows.
    pub grid_columns: u32,
    /// Open apps in the app's own windows (built-in engine) instead of scrcpy.exe windows.
    pub builtin_windows: bool,
    /// App window stream: `fast` | `balanced` | `quality` (see [`DesktopShell::stream`]).
    pub quality: String,
}

impl DesktopShell {
    /// Video bit rate and frame cap for app windows. `fast` suits weak Wi-Fi; `quality`
    /// leaves the frame rate to the phone.
    pub fn stream(&self) -> (u32, Option<u32>) {
        match self.quality.as_str() {
            "fast" => (3_000_000, Some(30)),
            "quality" => (20_000_000, None),
            _ => (8_000_000, Some(self.default_fps)),
        }
    }
}

impl Default for DesktopShell {
    fn default() -> Self {
        Self {
            wallpaper_type: "preset".into(),
            wallpaper_value: "dex-aurora".into(),
            wallpaper_blur: 0,
            wallpaper_dim: 15,
            taskbar_pos: "bottom".into(),
            icon_size: "medium".into(),
            grid_items: vec![
                GridItem::app("com.android.settings", "Settings", "desktop"),
                GridItem::app("com.android.chrome", "Chrome", "hd"),
                GridItem::app("com.google.android.documentsui", "Files", "desktop"),
                GridItem::app("com.google.android.youtube", "YouTube", "hd"),
                GridItem {
                    id: "folder-workspace".into(),
                    kind: GridKind::Folder,
                    label: "Workspace".into(),
                    package_name: None,
                    form_factor: None,
                    children: Some(vec![
                        FolderChild {
                            package_name: "com.google.android.gm".into(),
                            label: "Gmail".into(),
                            form_factor: Some("desktop".into()),
                        },
                        FolderChild {
                            package_name: "com.google.android.calendar".into(),
                            label: "Calendar".into(),
                            form_factor: Some("desktop".into()),
                        },
                        FolderChild {
                            package_name: "com.google.android.apps.docs".into(),
                            label: "Drive".into(),
                            form_factor: Some("desktop".into()),
                        },
                    ]),
                },
            ],
            pinned_packages: vec![
                "com.android.settings".into(),
                "com.android.chrome".into(),
                "com.google.android.youtube".into(),
                "com.google.android.documentsui".into(),
            ],
            widgets: Widgets::default(),
            default_form_factor: "desktop".into(),
            default_fps: 60,
            default_codec: "h264".into(),
            default_hwdec: "auto".into(),
            flex_display: true,
            keep_active: true,
            no_decorations: false,
            turn_screen_off: false,
            force_stop_on_launch: true,
            grid_columns: 3,
            builtin_windows: true,
            quality: "balanced".into(),
        }
    }
}

impl DesktopShell {
    /// Put `package` on the desktop. No change when it is already there.
    pub fn pin_to_desktop(&mut self, package: &str, label: &str) -> bool {
        if self.grid_items.iter().any(|i| i.package_name.as_deref() == Some(package)) {
            return false;
        }
        let form_factor = self.default_form_factor.clone();
        self.grid_items.push(GridItem::app(package, label, &form_factor));
        true
    }

    pub fn remove_item(&mut self, id: &str) {
        self.grid_items.retain(|i| i.id != id);
    }

    pub fn rename_folder(&mut self, id: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if let Some(item) = self.grid_items.iter_mut().find(|i| i.id == id && i.kind == GridKind::Folder) {
            item.label = name.to_string();
        }
    }

    pub fn set_item_form_factor(&mut self, id: &str, form_factor: &str) {
        if let Some(item) = self.grid_items.iter_mut().find(|i| i.id == id) {
            item.form_factor = Some(form_factor.to_string());
        }
    }

    /// New empty folder; returns its id.
    pub fn create_folder(&mut self, name: &str) -> String {
        let name = name.trim();
        let label = if name.is_empty() { "New folder" } else { name };
        let mut n = self.grid_items.len();
        let id = loop {
            let id = format!("folder-{n}");
            if !self.grid_items.iter().any(|i| i.id == id) {
                break id;
            }
            n += 1;
        };
        self.grid_items.push(GridItem {
            id: id.clone(),
            kind: GridKind::Folder,
            label: label.to_string(),
            package_name: None,
            form_factor: None,
            children: Some(Vec::new()),
        });
        id
    }

    /// Copy an app into a folder (it stays on the desktop too).
    pub fn add_to_folder(&mut self, folder_id: &str, child: FolderChild) -> bool {
        let Some(folder) = self.grid_items.iter_mut().find(|i| i.id == folder_id && i.kind == GridKind::Folder) else {
            return false;
        };
        let children = folder.children.get_or_insert_with(Vec::new);
        if children.iter().any(|c| c.package_name == child.package_name) {
            return false;
        }
        children.push(child);
        true
    }

    pub fn remove_from_folder(&mut self, folder_id: &str, package: &str) {
        if let Some(folder) = self.grid_items.iter_mut().find(|i| i.id == folder_id)
            && let Some(children) = folder.children.as_mut()
        {
            children.retain(|c| c.package_name != package);
        }
    }

    pub fn is_pinned(&self, package: &str) -> bool {
        self.pinned_packages.iter().any(|p| p == package)
    }

    /// Pin or unpin on the taskbar; returns the new state.
    pub fn toggle_pin(&mut self, package: &str) -> bool {
        if self.is_pinned(package) {
            self.pinned_packages.retain(|p| p != package);
            false
        } else {
            self.pinned_packages.push(package.to_string());
            true
        }
    }

    /// Pin only (never unpins): what "Pin to desktop and taskbar" means.
    pub fn ensure_pinned(&mut self, package: &str) {
        if !self.is_pinned(package) {
            self.pinned_packages.push(package.to_string());
        }
    }
}

/// Two letters for an app icon: first letters of the first two words, else
/// the first two characters.
pub fn initials(label: &str) -> String {
    let words: Vec<&str> = label.split_whitespace().collect();
    let letters: String = if words.len() >= 2 {
        words.iter().take(2).filter_map(|w| w.chars().next()).collect()
    } else {
        label.chars().filter(|c| c.is_alphanumeric()).take(2).collect()
    };
    if letters.is_empty() { "AP".into() } else { letters.to_uppercase() }
}

/// A stable 0..7 colour slot for a package.
pub fn color_slot(package: &str) -> usize {
    let mut h: u32 = 0;
    for code in package.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(u32::from(code));
    }
    (h % 7) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omegui_shell_json_loads() {
        let json = r#"{"wallpaperType":"preset","wallpaperValue":"cyber-neon","wallpaperBlur":4,
            "wallpaperDim":20,"taskbarPos":"floating","iconSize":"large","gridItems":[],
            "pinnedPackages":["a.b"],"widgets":{"telemetry":false,"media":true,"quickActions":true},
            "defaultFormFactor":"hd","defaultFps":90,"defaultCodec":"h265","defaultHwdec":"auto",
            "flexDisplay":false,"keepActive":true,"noDecorations":false,"turnScreenOff":true,
            "forceStopOnLaunch":true}"#;
        let shell: DesktopShell = serde_json::from_str(json).unwrap();
        assert_eq!(shell.wallpaper_value, "cyber-neon");
        assert!(!shell.widgets.telemetry);
        assert_eq!(shell.grid_columns, 3, "missing keys take defaults");
        assert_eq!(shell.stream(), (8_000_000, Some(90)), "an old shell is balanced at its own fps");
        let fast = DesktopShell { quality: "fast".into(), ..shell.clone() };
        assert_eq!(fast.stream(), (3_000_000, Some(30)));
        assert_eq!(DesktopShell { quality: "quality".into(), ..shell }.stream(), (20_000_000, None));
    }

    #[test]
    fn folders_and_pins() {
        let mut shell = DesktopShell::default();
        assert!(!shell.pin_to_desktop("com.android.settings", "Settings"));
        assert!(shell.pin_to_desktop("org.mozilla.firefox", "Firefox"));
        let folder = shell.create_folder("  ");
        shell.rename_folder(&folder, "  Work Apps  ");
        assert_eq!(shell.grid_items.iter().find(|i| i.id == folder).unwrap().label, "Work Apps");
        shell.rename_folder(&folder, "   ");
        assert_eq!(shell.grid_items.iter().find(|i| i.id == folder).unwrap().label, "Work Apps");
        let child =
            FolderChild { package_name: "org.mozilla.firefox".into(), label: "Firefox".into(), form_factor: None };
        assert!(shell.add_to_folder(&folder, child.clone()));
        assert!(!shell.add_to_folder(&folder, child));
        assert!(shell.toggle_pin("org.mozilla.firefox"));
        assert!(!shell.toggle_pin("org.mozilla.firefox"));
        shell.ensure_pinned("x.y");
        shell.ensure_pinned("x.y");
        assert_eq!(shell.pinned_packages.iter().filter(|p| *p == "x.y").count(), 1);
    }

    #[test]
    fn icon_initials() {
        assert_eq!(initials("Google Chrome"), "GC");
        assert_eq!(initials("youtube"), "YO");
        assert_eq!(initials(""), "AP");
    }
}
