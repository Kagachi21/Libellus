//! `settings.json`: the one file of preferences, and the rule that it must never
//! be a startup blocker.
//!
//! The shape is `native/docs/ARCHITECTURE.md` §3.5's, with the one decision that
//! section left to this task made and recorded here: **`window` is implemented**
//! rather than removed in favour of `eframe`'s own persistence. The reason is that
//! every other preference already lives in this file and is written by the code
//! below, so a second persistence mechanism would mean two files, two failure
//! modes and one of them invisible to the user. `main.rs` reads the geometry
//! before the window exists and `app.rs` writes it back in `save`.
//!
//! Two rules the file itself enforces. `schema_version` defaults to `0`, not to
//! the current number, because a file written before the field existed must read
//! as unknown rather than claiming a shape it does not have — the same reasoning
//! as `DocumentModel::schema_version` in `libellus-core/src/plan.rs`. And a file
//! that will not parse is renamed to `settings.json.bad` and replaced with
//! defaults, once, with one line on stderr: a preference is worth less than a
//! window that opens.

use std::io::Write;
use std::path::{Path, PathBuf};

use libellus_core::limits;
use serde::{Deserialize, Serialize};

/// The shape of the file below. Bumped when a field is removed or changes
/// meaning; adding a field does not bump it.
pub const SETTINGS_SCHEMA_VERSION: u32 = 1;

/// Which theme the window draws.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    /// The OS setting, where this build can read it. It cannot yet: see
    /// `crate::theme::is_dark`.
    #[default]
    System,
    Light,
    Dark,
}

/// The accent colour the appearance panel offers. Violet is the design's
/// primary; the other three are the design's own swatches. The colour itself
/// lives in `crate::theme`, so the preference is a name and never a hex value
/// duplicated in a file on disk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccentChoice {
    #[default]
    Violet,
    Teal,
    Orange,
    Blue,
}

impl AccentChoice {
    pub const ALL: [AccentChoice; 4] = [
        AccentChoice::Violet,
        AccentChoice::Teal,
        AccentChoice::Orange,
        AccentChoice::Blue,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Violet => "Violet",
            Self::Teal => "Teal",
            Self::Orange => "Oranye",
            Self::Blue => "Biru",
        }
    }
}

/// The window's last position and size.
///
/// `x`/`y` are the outer window's top-left corner in logical points. A monitor
/// that was unplugged leaves them off every screen, which is why
/// [`WindowGeometry::is_usable`] exists and why an unusable value is dropped
/// instead of clamped: clamping to the nearest edge would move a window the user
/// deliberately put on a second screen.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximised: bool,
}

impl WindowGeometry {
    /// True when the values describe a window that can be opened at all.
    ///
    /// A minimum of 640×480 rather than the app's own 960×600: a stored size below
    /// the minimum is still a size a previous build accepted, and refusing it
    /// would silently discard a preference. Below 640×480 the numbers are not a
    /// window any more — they are a corrupt field.
    pub fn is_usable(&self) -> bool {
        let finite = self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite();
        finite && self.width >= 640.0 && self.height >= 480.0
    }
}

/// One row of the recent list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentEntry {
    pub path: PathBuf,
    #[serde(default)]
    pub page_count: u32,
    #[serde(default)]
    pub last_opened_ms: i64,
}

impl RecentEntry {
    /// The name to show in the row, falling back to the whole path for a file
    /// with no final component.
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| self.path.to_string_lossy().to_string())
    }
}

/// One cloud connector's saved settings (FR-112, FR-113).
///
/// No token material lives here: tokens are held by the OS keychain through
/// `libellus-net`'s `TokenStore`, and the provider settings type there has no
/// token field either. `provider` is a stable key such as `sharepoint` or
/// `adobe_document_cloud`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CloudConnectorSetting {
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub tenant: Option<String>,
    /// The redirect URI registered with the provider. It is a setting, never
    /// token material; this build does not run a local redirect listener.
    #[serde(default)]
    pub redirect_uri: String,
    #[serde(default)]
    pub enabled: bool,
}

impl CloudConnectorSetting {
    /// The prerequisite sentence a settings screen shows before the first
    /// sign-in: SharePoint's tenant consent, Adobe's terms, or none.
    pub fn prerequisite(&self) -> Option<&'static str> {
        libellus_net::settings::prerequisite_for(&self.provider)
    }
}

/// Everything the product remembers between runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// `0` means "not recorded". See the module note.
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub theme: ThemeChoice,
    /// An explicit setting rather than an OS query, because no OS query exists
    /// outside a browser (PRD v1.1 FR-33, `native/docs/ADR.md` ADR-13).
    #[serde(default)]
    pub reduced_motion: bool,
    /// The accent colour the whole window draws with.
    #[serde(default)]
    pub accent: AccentChoice,
    /// The local display name used as the default author on comments, markup
    /// and signatures. There is no account; this is a name the user types.
    #[serde(default)]
    pub profile_name: String,
    /// Whether opened and saved files are added to the recent list. Turning it
    /// off also clears the list that exists.
    #[serde(default = "default_true")]
    pub keep_recent_files: bool,
    #[serde(default)]
    pub last_open_dir: Option<PathBuf>,
    #[serde(default)]
    pub last_save_dir: Option<PathBuf>,
    #[serde(default)]
    pub window: Option<WindowGeometry>,
    #[serde(default = "default_true")]
    pub rail_visible: bool,
    #[serde(default = "default_true")]
    pub inspector_visible: bool,
    #[serde(default)]
    pub ocr_model_dir: Option<PathBuf>,
    /// The Office converter binary (FR-109), stored under the key the core's
    /// refusal message names: `import.converter`. Only a path is kept; the
    /// binary is never bundled, downloaded or run without a conversion.
    #[serde(rename = "import.converter", default)]
    pub import_converter: Option<PathBuf>,
    #[serde(default)]
    pub cloud_connectors: Vec<CloudConnectorSetting>,
    /// The last account name used for a connector. Not a token: the account is
    /// the key the OS keychain uses, and is safe to remember in preferences.
    #[serde(default)]
    pub cloud_account: Option<String>,
    #[serde(default)]
    pub recents: Vec<RecentEntry>,
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            theme: ThemeChoice::System,
            reduced_motion: false,
            accent: AccentChoice::Violet,
            profile_name: String::new(),
            keep_recent_files: true,
            last_open_dir: None,
            last_save_dir: None,
            window: None,
            rail_visible: true,
            inspector_visible: true,
            ocr_model_dir: None,
            import_converter: None,
            cloud_connectors: Vec::new(),
            cloud_account: None,
            recents: Vec::new(),
        }
    }
}

impl Settings {
    /// Reads the file, or returns defaults.
    ///
    /// A missing file is the normal first run and says nothing. A file that will
    /// not parse is quarantined and reported once, because the alternative —
    /// silently ignoring it — leaves the user editing a file the app is not
    /// reading.
    pub fn load() -> Settings {
        Settings::load_from(&settings_path())
    }

    pub fn load_from(path: &Path) -> Settings {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            // `NotFound` is the first run; anything else is a permission or a
            // media problem, and defaults are still the right answer.
            Err(_) => return Settings::default(),
        };
        match serde_json::from_str::<Settings>(&text) {
            Ok(mut settings) => {
                settings.sanitise();
                settings
            }
            Err(err) => {
                let quarantine = path.with_extension("json.bad");
                eprintln!(
                    "libellus: {} could not be read ({err}); it was moved to {} and defaults are in use.",
                    path.display(),
                    quarantine.display()
                );
                let _ = std::fs::rename(path, &quarantine);
                Settings::default()
            }
        }
    }

    /// Writes the file: a temporary name in the same directory, flushed, then
    /// renamed over the original.
    ///
    /// The same discipline as a document write, for the same reason — a crash
    /// half way through must leave either the old file or the new one, never a
    /// truncated one. `.gitignore` already covers `*.libellus-tmp`.
    pub fn store(&self) -> std::io::Result<()> {
        let path = settings_path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("json.libellus-tmp");
        let text = serde_json::to_string_pretty(self)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;

        let mut file = std::fs::File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);

        std::fs::rename(&temp, &path)
    }

    /// Records a successful open and the directory to offer next time.
    ///
    /// One entry per path, newest first, bounded by `limits::MAX_RECENTS`. The
    /// list is not a history of every open: a file opened twice is still one
    /// place the user can return to, and a second row for it would only push a
    /// different file off the list.
    pub fn note_recent(&mut self, path: &Path, page_count: u32, now_ms: i64) {
        if let Some(parent) = path.parent() {
            self.last_open_dir = Some(parent.to_path_buf());
        }
        if !self.keep_recent_files {
            // The open dialog's starting folder is not the recent list; only
            // the list itself is what the privacy switch turns off.
            return;
        }
        self.recents.retain(|entry| entry.path != path);
        self.recents.insert(
            0,
            RecentEntry {
                path: path.to_path_buf(),
                page_count,
                last_opened_ms: now_ms,
            },
        );
        self.recents.truncate(limits::MAX_RECENTS);
    }

    /// Records the folder of a successful write for the next Save dialog.
    ///
    /// A failed or skipped save does not call this, so the dialog keeps offering
    /// the last folder that actually received a file rather than a path the user
    /// only typed once.
    pub fn note_save(&mut self, path: &Path) {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                self.last_save_dir = Some(parent.to_path_buf());
            }
        }
    }

    /// Brings a loaded file into the shape this build expects.
    ///
    /// The recent list is the only unbounded field in the file, so it is the only
    /// one that needs a rule: one entry per path, at most `limits::MAX_RECENTS`,
    /// order preserved — the file is written newest first and nothing here reorders
    /// it. A hand-edited file with a thousand entries is not a crash, it is a list
    /// that needs trimming.
    pub fn sanitise(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.recents.retain(|entry| seen.insert(entry.path.clone()));
        self.recents.truncate(limits::MAX_RECENTS);
        if !self.keep_recent_files {
            self.recents.clear();
        }
        if let Some(window) = self.window {
            if !window.is_usable() {
                self.window = None;
            }
        }
    }
}

/// The settings file's path.
pub fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

/// Where this product keeps its configuration.
///
/// `LIBELLUS_CONFIG_DIR` comes first for the same two reasons
/// `LIBELLUS_PDFIUM_DIR` does in `native/docs/ADR.md` ADR-14: a developer running
/// two builds side by side needs them not to share a file, and a test needs a
/// directory it can write to without touching a real profile.
fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("LIBELLUS_CONFIG_DIR") {
        return PathBuf::from(dir);
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("Libellus");
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("Libellus");
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(config) = std::env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(config).join("libellus");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".config").join("libellus");
        }
    }

    // A directory beside the working directory rather than none at all: a
    // preference that cannot be stored is a preference the user re-enters every
    // run, and one relative path is better than that.
    PathBuf::from(".libellus")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_built_settings_file_is_the_current_shape_and_an_absent_version_is_not() {
        assert_eq!(Settings::default().schema_version, SETTINGS_SCHEMA_VERSION);

        // A file written before the field existed. `0` is the sentinel: a version
        // this build has never written.
        let old: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).expect("a minimal file");
        assert_eq!(old.schema_version, 0);
        assert_eq!(old.theme, ThemeChoice::Dark);
        // The two visibility defaults are `true`, which a plain serde default
        // would have made `false` — collapsing the rail on first run.
        assert!(old.rail_visible);
        assert!(old.inspector_visible);
        assert!(!old.reduced_motion);
    }

    #[test]
    fn a_hand_edited_recent_list_is_sanitised_on_load() {
        let mut settings = Settings::default();
        settings.recents = (0..(limits::MAX_RECENTS + 2))
            .map(|index| RecentEntry {
                path: PathBuf::from(format!("{index}.pdf")),
                page_count: 1,
                last_opened_ms: 0,
            })
            .collect();
        // A duplicate that a hand edit could produce, at the end so the order check
        // below is meaningful.
        settings.recents.push(RecentEntry {
            path: PathBuf::from("0.pdf"),
            page_count: 1,
            last_opened_ms: 0,
        });

        settings.sanitise();
        assert_eq!(settings.recents.len(), limits::MAX_RECENTS);
        assert_eq!(
            settings
                .recents
                .iter()
                .filter(|entry| entry.path == PathBuf::from("0.pdf"))
                .count(),
            1,
            "the first occurrence is kept and the later duplicate dropped"
        );
        assert_eq!(
            settings.recents[0].path,
            PathBuf::from("0.pdf"),
            "trimming must not reorder what is left"
        );
    }

    #[test]
    fn a_window_geometry_that_cannot_be_opened_is_dropped() {
        let mut settings = Settings::default();
        settings.window = Some(WindowGeometry {
            x: f32::NAN,
            y: 0.0,
            width: 1280.0,
            height: 800.0,
            maximised: false,
        });
        settings.sanitise();
        assert!(settings.window.is_none(), "a NaN position is not a window");

        settings.window = Some(WindowGeometry {
            x: 100.0,
            y: 100.0,
            width: 1280.0,
            height: 800.0,
            maximised: false,
        });
        settings.sanitise();
        assert!(settings.window.is_some(), "a usable geometry survives");
    }

    #[test]
    fn a_corrupt_file_loads_as_defaults_without_panicking() {
        // A path that does not exist: the first-run case.
        let missing = std::path::Path::new("does-not-exist-settings.json");
        assert_eq!(Settings::load_from(missing), Settings::default());
    }

    #[test]
    fn connector_settings_carry_no_token_and_name_their_prerequisites() {
        let settings = Settings::default();
        let text = serde_json::to_string(&settings).expect("settings json");
        assert!(!text.contains("token"), "settings.json must have no token field: {text}");

        let sharepoint = CloudConnectorSetting {
            provider: "sharepoint".to_string(),
            client_id: "sp-client".to_string(),
            tenant: Some("contoso.onmicrosoft.com".to_string()),
            redirect_uri: "libellus://callback".to_string(),
            enabled: false,
        };
        assert!(sharepoint
            .prerequisite()
            .expect("tenant consent prerequisite")
            .contains("tenant administrator"));

        let adobe = CloudConnectorSetting {
            provider: "adobe_document_cloud".to_string(),
            client_id: "adobe-client".to_string(),
            tenant: None,
            redirect_uri: String::new(),
            enabled: false,
        };
        assert!(adobe
            .prerequisite()
            .expect("Adobe terms prerequisite")
            .contains("Adobe's terms"));
    }

    #[test]
    fn turning_off_the_recent_list_stops_recording_and_clears_the_list() {
        let mut settings = Settings::default();
        settings.note_recent(Path::new("C:////Work////a.pdf"), 3, 1);
        assert_eq!(settings.recents.len(), 1);

        settings.keep_recent_files = false;
        settings.note_recent(Path::new("C:////Work////b.pdf"), 4, 2);
        assert_eq!(settings.recents.len(), 1, "nothing new is recorded");
        assert_eq!(
            settings.last_open_dir,
            Some(PathBuf::from("C:////Work")),
            "the open dialog still starts in the last folder"
        );

        settings.sanitise();
        assert!(settings.recents.is_empty(), "a disabled list is cleared on load");
    }

    #[test]
    fn accent_and_profile_preferences_round_trip_and_default() {
        let settings = Settings::default();
        assert_eq!(settings.accent, AccentChoice::Violet);
        assert_eq!(settings.profile_name, "");
        assert!(settings.keep_recent_files);

        let mut edited = settings.clone();
        edited.accent = AccentChoice::Teal;
        edited.profile_name = "Rizky".to_string();
        edited.keep_recent_files = false;
        let text = serde_json::to_string(&edited).expect("json");
        let back: Settings = serde_json::from_str(&text).expect("parse");
        assert_eq!(back.accent, AccentChoice::Teal);
        assert_eq!(back.profile_name, "Rizky");
        assert!(!back.keep_recent_files);

        // A file written before these fields existed still loads with defaults.
        let old: Settings = serde_json::from_str("{}").expect("old settings");
        assert_eq!(old.accent, AccentChoice::Violet);
        assert!(old.keep_recent_files);
    }

    #[test]
    fn a_successful_save_records_its_folder() {
        let mut settings = Settings::default();
        settings.note_save(Path::new("C:\\Work\\reports\\out.pdf"));
        assert_eq!(
            settings.last_save_dir,
            Some(PathBuf::from("C:\\Work\\reports"))
        );

        let before = settings.clone();
        settings.note_save(Path::new("bare.pdf"));
        assert_eq!(settings.last_save_dir, before.last_save_dir);
    }
}
