use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::navigation::normalize_address_with_search;

const MAX_HISTORY_ENTRIES: usize = 500;
pub const MAX_TABS: usize = 8;
const MAX_SESSION_URL_LENGTH: usize = 4096;

// Stage writes next to the profile so the rename stays on the same volume.
fn write_profile_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    // A killed process can leave a staging file behind. Never truncate or
    // reuse one, even if the operating system has recycled its process ID.
    let (temp_path, mut file) = loop {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".nova-profile-{}-{id}.tmp", std::process::id()));
        match options.open(&candidate) {
            Ok(file) => break (candidate, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };

    let staged = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    // Never delete the old profile to make the rename succeed. A failed
    // replacement must leave it intact.
    let result = staged.and_then(|()| fs::rename(&temp_path, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    pub title: String,
    pub url: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Visit {
    pub title: String,
    pub url: String,
    pub visited_at: u64,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct BrowserSettings {
    pub theme: String,
    pub homepage: String,
    pub startup: String,
    pub new_tab: String,
    pub search_engine: String,
    pub save_history: bool,
    pub show_home_button: bool,
    pub show_bookmarks_bar: bool,
    pub language: String,
    pub memory_saver: bool,
    pub sleep_minutes: u32,
    pub sleep_exclusions: String,
    pub block_trackers: bool,
    pub blocked_domains: String,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            theme: "light".to_string(),
            homepage: "nova://home".to_string(),
            startup: "restore".to_string(),
            new_tab: "nova".to_string(),
            search_engine: "duckduckgo".to_string(),
            save_history: true,
            show_home_button: false,
            show_bookmarks_bar: false,
            language: "system".to_string(),
            memory_saver: false,
            sleep_minutes: 30,
            sleep_exclusions: String::new(),
            block_trackers: false,
            blocked_domains: String::new(),
        }
    }
}

impl BrowserSettings {
    /// Profiles from older versions can be missing fields or contain
    /// unsupported values. Keep the rest of the profile instead of discarding
    /// bookmarks and tabs when settings need a fallback.
    pub fn sanitized(mut self) -> Self {
        if !matches!(self.theme.as_str(), "light" | "dark" | "system") {
            self.theme = "light".to_string();
        }
        if !matches!(self.startup.as_str(), "restore" | "homepage") {
            self.startup = "restore".to_string();
        }
        if !matches!(self.new_tab.as_str(), "nova" | "homepage" | "blank") {
            self.new_tab = "nova".to_string();
        }
        if !matches!(self.search_engine.as_str(), "google" | "bing" | "duckduckgo") {
            self.search_engine = "duckduckgo".to_string();
        }
        if !matches!(self.language.as_str(), "system" | "en" | "vi") {
            self.language = "system".to_string();
        }
        self.sleep_minutes = self.sleep_minutes.clamp(5, 120);
        self.sleep_exclusions = self.sleep_exclusions.chars().take(4096).collect();
        self.blocked_domains = self.blocked_domains.chars().take(4096).collect();
        self.homepage = if self.homepage.len() <= MAX_SESSION_URL_LENGTH {
            normalize_address_with_search(&self.homepage, &self.search_engine)
                .unwrap_or_else(|_| BrowserSettings::default().homepage)
        } else {
            BrowserSettings::default().homepage
        };
        self
    }
}


#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct BrowserSession {
    pub tabs: Vec<SessionTab>,
    pub active_index: usize,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionTab {
    pub title: String,
    pub url: String,
}

impl BrowserSession {
    /// Reject invalid and privileged URLs before restoring stored tabs.
    fn sanitized(self) -> Self {
        let mut tabs = Vec::new();
        let mut selected = None;
        for (original_index, mut tab) in self.tabs.into_iter().enumerate() {
            if tabs.len() >= MAX_TABS { break; }
            let valid = tab.url.is_empty() || matches!(tab.url.as_str(), "nova://home" | "nova://settings") || (
                tab.url.len() <= MAX_SESSION_URL_LENGTH
                    && Url::parse(&tab.url).ok().is_some_and(|url| {
                        matches!(url.scheme(), "http" | "https") && url.host_str().is_some()
                    })
            );
            if !valid { continue; }
            if original_index == self.active_index {
                selected = Some(tabs.len());
            }
            tab.title = tab.title.chars().take(240).collect();
            tabs.push(tab);
        }
        let active_index = selected.unwrap_or_else(|| {
            self.active_index.min(tabs.len().saturating_sub(1))
        });
        Self { tabs, active_index }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct BrowserData {
    bookmarks: Vec<Bookmark>,
    home_shortcuts: Vec<Bookmark>,
    visits: Vec<Visit>,
    settings: BrowserSettings,
    session: BrowserSession,
}

pub struct BrowserDataStore {
    path: Option<PathBuf>,
    data: Arc<Mutex<BrowserData>>,
    restores_session: bool,
    // All normal windows keep the same OS lock alive until the last closes.
    _profile_lock: Option<Arc<fs::File>>,
}

impl BrowserDataStore {
    pub fn home_shortcuts(&self) -> Vec<Bookmark> {
        self.lock().home_shortcuts.clone()
    }

    pub fn save_home_shortcuts(&self, shortcuts: Vec<Bookmark>) -> Result<(), String> {
        if shortcuts.len() > 8 || shortcuts.iter().any(|item| {
            item.title.trim().is_empty() || item.title.chars().count() > 80
                || crate::engine_api::external_page_url(&item.url).is_err()
        }) {
            return Err("Invalid Home shortcut".into());
        }
        let mut data = self.lock();
        let previous = std::mem::replace(&mut data.home_shortcuts, shortcuts);
        if let Err(error) = self.save(&data) {
            data.home_shortcuts = previous;
            return Err(error);
        }
        Ok(())
    }

    /// Refuse concurrent writers and invalid existing profiles. Never replace
    /// a corrupt or unreadable profile with an empty one implicitly.
    pub fn load_exclusive(path: PathBuf) -> Result<Self, String> {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut lock_path = path.as_os_str().to_os_string();
        lock_path.push(".lock");
        let lock = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false)
            .open(&lock_path).map_err(|e| format!("Cannot open profile lock: {e}"))?;
        lock.try_lock().map_err(|e| format!("Profile is in use or cannot be locked: {e}"))?;
        let data = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<BrowserData>(&bytes)
                .map_err(|e| format!("Cannot read profile JSON; original file preserved: {e}"))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => BrowserData::default(),
            Err(e) => return Err(format!("Cannot read profile: {e}")),
        };
        Ok(Self::from_data(path, data, Some(lock)))
    }

    // Test helper for existing serialization and failure-injection tests.
    #[cfg(test)]
    fn load(path: PathBuf) -> Self {
        let data = fs::read(&path).ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        Self::from_data(path, data, None)
    }

    fn from_data(path: PathBuf, mut data: BrowserData, profile_lock: Option<fs::File>) -> Self {
        // Migrate the demo homepage shipped in early previews, but preserve
        // manually selected homepages and real browsing sessions.
        let demo_homepage = data.settings.homepage == "https://example.com/";
        if demo_homepage {
            data.settings.homepage = "nova://home".to_string();
            if data.settings.new_tab == "homepage" {
                data.settings.new_tab = "nova".to_string();
            }
            if !data.session.tabs.is_empty() && data.session.tabs.iter().all(|tab| {
                tab.url == "https://example.com/"
                    && matches!(tab.title.as_str(), "Example Domain" | "New tab" | "Untitled page")
            }) {
                data.session = BrowserSession {
                    tabs: vec![SessionTab { title: "New tab".into(), url: "nova://home".into() }],
                    active_index: 0,
                };
            }
        }
        data.settings = data.settings.sanitized();
        Self {
            path: Some(path),
            data: Arc::new(Mutex::new(data)),
            restores_session: true,
            _profile_lock: profile_lock.map(Arc::new),
        }
    }

    /// An isolated browser profile that never reads or writes a profile file.
    pub fn private() -> Self {
        let mut data = BrowserData::default();
        data.settings.save_history = false;
        data.settings.startup = "homepage".into();
        Self { path: None, data: Arc::new(Mutex::new(data)), restores_session: false, _profile_lock: None }
    }

    pub fn secondary_window(&self) -> Self {
        Self {
            path: self.path.clone(),
            data: self.data.clone(),
            restores_session: false,
            _profile_lock: self._profile_lock.clone(),
        }
    }

    pub fn is_private(&self) -> bool { self.path.is_none() }

    fn lock(&self) -> MutexGuard<'_, BrowserData> {
        self.data.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn save(&self, data: &BrowserData) -> Result<(), String> {
        let Some(path) = self.path.as_ref() else { return Ok(()) };
        let bytes = serde_json::to_vec_pretty(data).map_err(|error| error.to_string())?;
        write_profile_atomically(path, &bytes).map_err(|error| error.to_string())
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.lock().bookmarks.iter().any(|bookmark| bookmark.url == url)
    }

    pub fn toggle_bookmark(&self, title: String, url: String) -> Result<bool, String> {
        let mut data = self.lock();
        let previous = data.bookmarks.clone();
        let is_bookmarked = if let Some(index) = data.bookmarks.iter().position(|item| item.url == url) {
            data.bookmarks.remove(index);
            false
        } else {
            data.bookmarks.push(Bookmark { title, url });
            true
        };
        if let Err(error) = self.save(&data) {
            data.bookmarks = previous;
            return Err(error);
        }
        Ok(is_bookmarked)
    }

    pub fn clear_bookmarks(&self) -> Result<(), String> {
        let mut data = self.lock();
        let old = std::mem::take(&mut data.bookmarks);
        if let Err(error) = self.save(&data) {
            data.bookmarks = old;
            return Err(error);
        }
        Ok(())
    }

    pub fn remove_bookmark(&self, url: &str) -> Result<(), String> {
        let mut data = self.lock();
        let previous = data.bookmarks.clone();
        data.bookmarks.retain(|bookmark| bookmark.url != url);
        if let Err(error) = self.save(&data) {
            data.bookmarks = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn bookmarks(&self) -> Vec<Bookmark> {
        let mut bookmarks = self.lock().bookmarks.clone();
        bookmarks.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
        bookmarks
    }

    pub fn history(&self) -> Vec<Visit> {
        self.lock().visits.iter().rev().take(100).cloned().collect()
    }

    pub fn settings(&self) -> BrowserSettings {
        self.lock().settings.clone()
    }

    pub fn session(&self) -> BrowserSession {
        if !self.restores_session { return BrowserSession::default(); }
        self.lock().session.clone().sanitized()
    }

    pub fn save_session(&self, session: BrowserSession) -> Result<(), String> {
        if !self.restores_session { return Ok(()); }
        let mut data = self.lock();
        let previous = std::mem::replace(&mut data.session, session.sanitized());
        if let Err(error) = self.save(&data) {
            data.session = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn save_settings(&self, mut settings: BrowserSettings) -> Result<(), String> {
        if self.is_private() {
            settings.save_history = false;
            settings.startup = "homepage".into();
        }
        let mut data = self.lock();
        let previous = std::mem::replace(&mut data.settings, settings.sanitized());
        if let Err(error) = self.save(&data) {
            data.settings = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn clear_history(&self) -> Result<(), String> {
        let mut data = self.lock();
        let previous = std::mem::take(&mut data.visits);
        if let Err(error) = self.save(&data) {
            data.visits = previous;
            return Err(error);
        }
        Ok(())
    }

    /// Replace a provisional page title after the native engine reports the
    /// real document title. Never create a new visit or change its timestamp.
    pub fn update_visit_title(&self, url: &str, title: &str) -> Result<(), String> {
        let title = title.trim();
        if title.is_empty() || title.len() > 4096 { return Ok(()); }
        let mut data = self.lock();
        if let Some(index) = data.visits.iter().rposition(|visit| visit.url == url) {
            if data.visits[index].title == title { return Ok(()); }
            let previous = std::mem::replace(&mut data.visits[index].title, title.to_owned());
            if let Err(error) = self.save(&data) {
                data.visits[index].title = previous;
                return Err(error);
            }
        }
        Ok(())
    }

    pub fn record_visit(&self, title: String, url: String) -> Result<(), String> {
        if self.is_private() { return Ok(()); }
        let mut data = self.lock();
        let previous = data.visits.clone();
        let visited_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or_default();
        if let Some(last) = data.visits.last_mut().filter(|last| last.url == url) {
            last.title = title;
            last.visited_at = visited_at;
        } else {
            data.visits.push(Visit { title, url, visited_at });
            if data.visits.len() > MAX_HISTORY_ENTRIES {
                let excess = data.visits.len() - MAX_HISTORY_ENTRIES;
                data.visits.drain(0..excess);
            }
        }
        if let Err(error) = self.save(&data) {
            data.visits = previous;
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile_test_dir(scenario: &str) -> PathBuf {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "nova-profile-{scenario}-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir(&directory).unwrap();
        directory
    }

    #[test]
    fn exclusive_profile_rejects_second_writer_and_preserves_corrupt_json() {
        let directory = profile_test_dir("exclusive");
        let path = directory.join("profile.json");
        let first = BrowserDataStore::load_exclusive(path.clone()).unwrap();
        assert!(BrowserDataStore::load_exclusive(path.clone()).is_err());
        drop(first);
        let second = BrowserDataStore::load_exclusive(path.clone()).unwrap();
        drop(second);
        fs::write(&path, b"{incomplete").unwrap();
        assert!(BrowserDataStore::load_exclusive(path.clone()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{incomplete");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn failed_profile_mutations_roll_back_in_memory() {
        let directory = profile_test_dir("rollback");
        let store = BrowserDataStore::load(directory.clone());
        assert!(store.toggle_bookmark("Example".into(), "https://example.org/".into()).is_err());
        assert!(store.bookmarks().is_empty());
        assert!(store.record_visit("Example".into(), "https://example.org/".into()).is_err());
        assert!(store.history().is_empty());
        assert!(store.save_session(BrowserSession {
            tabs: vec![SessionTab { title: "Example".into(), url: "https://example.org/".into() }],
            active_index: 0,
        }).is_err());
        assert!(store.session().tabs.is_empty());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn saves_replace_the_profile_and_ignore_unpublished_staging_files() {
        let directory = profile_test_dir("replace");
        let path = directory.join("profile.json");
        let orphan = directory.join(".nova-profile-orphan.tmp");
        let store = BrowserDataStore::load(path.clone());
        let changed = BrowserSettings { theme: "dark".into(), ..BrowserSettings::default() };
        store.save_settings(changed.clone()).unwrap();
        fs::write(&orphan, b"{incomplete").unwrap();

        store.toggle_bookmark("Rust".into(), "https://www.rust-lang.org/".into()).unwrap();

        let loaded = BrowserDataStore::load(path);
        assert_eq!(loaded.settings(), changed);
        assert!(loaded.is_bookmarked("https://www.rust-lang.org/"));
        assert_eq!(fs::read(&orphan).unwrap(), b"{incomplete");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn failed_replacement_keeps_destination_and_removes_its_staging_file() {
        let directory = profile_test_dir("failed-replace");
        let path = directory.join("profile.json");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("keep"), b"unchanged").unwrap();

        assert!(write_profile_atomically(&path, b"{}").is_err());
        assert_eq!(fs::read(path.join("keep")).unwrap(), b"unchanged");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn secondary_window_retains_profile_lock_and_keeps_session_separate() {
        let directory = profile_test_dir("secondary-window");
        let path = directory.join("profile.json");
        let primary = BrowserDataStore::load_exclusive(path.clone()).unwrap();
        let secondary = primary.secondary_window();
        let private = BrowserDataStore::private();
        let shortcut = Bookmark { title: "Example".into(), url: "https://example.org/".into() };
        secondary.save_home_shortcuts(vec![shortcut]).unwrap();
        assert_eq!(primary.home_shortcuts()[0].title, "Example");
        assert!(private.home_shortcuts().is_empty());
        let saved = BrowserSession { tabs: vec![SessionTab { title: "Settings".into(), url: "nova://settings".into() }], active_index: 0 };
        primary.save_session(saved.clone()).unwrap();
        secondary.save_session(BrowserSession::default()).unwrap();
        assert!(secondary.session().tabs.is_empty());
        drop(primary);
        assert!(BrowserDataStore::load_exclusive(path.clone()).is_err());
        drop(secondary);
        let reloaded = BrowserDataStore::load_exclusive(path).unwrap();
        assert_eq!(reloaded.session(), saved);
        assert_eq!(reloaded.home_shortcuts()[0].url, "https://example.org/");
        drop(reloaded);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn private_profile_never_records_visits_or_sessions() {
        let store = BrowserDataStore::private();
        assert!(store.is_private());
        assert!(!store.settings().save_history);
        store.record_visit("Private".into(), "https://example.org/".into()).unwrap();
        store.save_session(BrowserSession {
            tabs: vec![SessionTab { title: "Private".into(), url: "https://example.org/".into() }],
            active_index: 0,
        }).unwrap();
        store.save_settings(BrowserSettings::default()).unwrap();
        assert!(store.history().is_empty());
        assert!(store.session().tabs.is_empty());
        assert!(!store.settings().save_history);
        assert_eq!(store.settings().startup, "homepage");
    }

    #[test]
    fn settings_are_compatible_with_old_and_invalid_profiles() {
        let missing: BrowserSettings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(missing.sanitized().homepage, BrowserSettings::default().homepage);
        let invalid: BrowserSettings = serde_json::from_str(
            r#"{"theme":"midnight","homepage":"javascript:alert(1)"}"#
        ).unwrap();
        assert_eq!(invalid.sanitized(), BrowserSettings::default());
        let search: BrowserSettings = serde_json::from_str(
            r#"{"theme":"dark","homepage":"hello browser"}"#
        ).unwrap();
        assert!(search.sanitized().homepage.starts_with("https://html.duckduckgo.com/html/?q="));
    }

    #[test]
    fn expanded_preferences_migrate_old_profiles() {
        let old: BrowserSettings = serde_json::from_str(
            r#"{"theme":"dark","homepage":"https://example.com/"}"#
        ).unwrap();
        let settings = old.sanitized();
        assert_eq!(settings.theme, "dark");
        assert_eq!(settings.startup, "restore");
        assert_eq!(settings.new_tab, "nova");
        assert_eq!(settings.search_engine, "duckduckgo");
        assert!(settings.save_history);
    }

    #[test]
    fn expanded_preferences_survive_a_profile_round_trip() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("nova-preferences-{}-{stamp}.json", std::process::id()));
        let store = BrowserDataStore::load(path.clone());
        let changed = BrowserSettings {
            theme: "system".into(),
            homepage: "https://example.org/".into(),
            startup: "homepage".into(),
            new_tab: "blank".into(),
            search_engine: "duckduckgo".into(),
            save_history: false,
            show_home_button: true,
            show_bookmarks_bar: true,
            language: "vi".into(),
            memory_saver: true,
            sleep_minutes: 10,
            sleep_exclusions: "example.org".into(),
            block_trackers: true,
            blocked_domains: "tracker.example".into(),
        };
        store.save_settings(changed.clone()).unwrap();
        let recovered = BrowserDataStore::load(path.clone());
        assert_eq!(recovered.settings(), changed);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn memory_saver_defaults_and_limits() {
        let legacy: BrowserSettings = serde_json::from_str("{}").unwrap();
        assert!(!legacy.memory_saver);
        assert!(!legacy.block_trackers);
        assert!(legacy.blocked_domains.is_empty());
        assert_eq!(legacy.sleep_minutes, 30);
        assert_eq!(BrowserSettings { sleep_minutes: 0, ..legacy.clone() }.sanitized().sleep_minutes, 5);
        assert_eq!(BrowserSettings { sleep_minutes: 999, ..legacy }.sanitized().sleep_minutes, 120);
    }

    #[test]
    fn invalid_preferences_fall_back_without_discarding_good_values() {
        let corrupt: BrowserSettings = serde_json::from_str(
            r#"{"theme":"system","homepage":"https://example.com/","startup":"random","newTab":"unknown","searchEngine":"unknown","saveHistory":false}"#
        ).unwrap();
        let safe = corrupt.sanitized();
        assert_eq!(safe.theme, "system");
        assert_eq!(safe.startup, "restore");
        assert_eq!(safe.new_tab, "nova");
        assert_eq!(safe.search_engine, "duckduckgo");
        assert!(!safe.save_history);
        assert!(!safe.show_home_button);
        assert!(!safe.show_bookmarks_bar);
        assert_eq!(safe.language, "system");
    }

    #[test]
    fn language_setting_accepts_supported_values_and_rejects_invalid_values() {
        for language in ["system", "en", "vi"] {
            let setting = BrowserSettings { language: language.into(), ..BrowserSettings::default() };
            assert_eq!(setting.sanitized().language, language);
        }
        let setting = BrowserSettings { language: "ar".into(), ..BrowserSettings::default() };
        assert_eq!(setting.sanitized().language, "system");
        let legacy: BrowserSettings = serde_json::from_str(
            r#"{"theme":"light","homepage":"https://example.com/"}"#
        ).unwrap();
        assert_eq!(legacy.sanitized().language, "system");
    }

    #[test]
    fn preserves_internal_home_tabs_across_session_serialization() {
        let restored = BrowserSession {
            tabs: vec![SessionTab { title: "New tab".into(), url: "nova://home".into() }],
            active_index: 0,
        }.sanitized();
        assert_eq!(restored.tabs.len(), 1);
        assert_eq!(restored.tabs[0].url, "nova://home");
    }

    #[test]
    fn migrates_the_original_demo_homepage_and_demo_only_session() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("nova-migrate-home-{}-{stamp}.json", std::process::id()));
        fs::write(&path, r#"{"settings":{"homepage":"https://example.com/","newTab":"homepage"},"session":{"tabs":[{"title":"Example Domain","url":"https://example.com/"}],"activeIndex":0}}"#).unwrap();
        let profile = BrowserDataStore::load(path.clone());
        assert_eq!(profile.settings().homepage, "nova://home");
        assert_eq!(profile.settings().new_tab, "nova");
        assert_eq!(profile.session().tabs[0].url, "nova://home");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn updating_a_page_title_preserves_visit_identity_and_cleared_history() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!(
            "nova-visit-title-{}-{stamp}.json", std::process::id()
        ));
        let url = "https://example.org/article";
        let store = BrowserDataStore::load(path.clone());
        store.record_visit("Loading...".into(), url.into()).unwrap();
        let timestamp = store.history()[0].visited_at;

        store.update_visit_title(url, "Example article").unwrap();
        store.update_visit_title(url, "Example article").unwrap();
        let visits = store.history();
        assert_eq!(visits.len(), 1, "a title update must not add a second visit");
        assert_eq!(visits[0].title, "Example article");
        assert_eq!(visits[0].visited_at, timestamp);

        store.clear_history().unwrap();
        store.update_visit_title(url, "Late title from Servo").unwrap();
        assert!(store.history().is_empty(), "late title updates cannot restore deleted visits");

        let loaded = BrowserDataStore::load(path.clone());
        assert!(loaded.history().is_empty());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn clearing_bookmarks_does_not_clear_history() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("nova-clear-bookmarks-{}-{stamp}.json", std::process::id()));
        let store = BrowserDataStore::load(path.clone());
        store.toggle_bookmark("Example".into(), "https://example.com/".into()).unwrap();
        store.record_visit("Example".into(), "https://example.com/".into()).unwrap();
        store.clear_bookmarks().unwrap();
        let loaded = BrowserDataStore::load(path.clone());
        assert!(loaded.bookmarks().is_empty());
        assert_eq!(loaded.history().len(), 1);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn a_failed_settings_save_keeps_previous_in_memory_value() {
        // A directory cannot be used as a regular file on Windows/Linux.
        let store = BrowserDataStore::load(std::env::temp_dir());
        let previous = store.settings();
        let error = store.save_settings(BrowserSettings {
            theme: "dark".into(),
            homepage: "https://www.rust-lang.org/".into(),
            ..BrowserSettings::default()
        });
        assert!(error.is_err());
        assert_eq!(store.settings(), previous);
    }

    #[test]
    fn restores_tabs_from_existing_profile_without_losing_bookmarks() {
        let suffix = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("nova-session-{}-{suffix}.json", std::process::id()));
        let store = BrowserDataStore::load(path.clone());
        store.toggle_bookmark("Example".into(), "https://example.com/".into()).unwrap();
        store.save_session(BrowserSession {
            tabs: vec![
                SessionTab { title: "First".into(), url: "https://example.com/".into() },
                SessionTab { title: "Second".into(), url: "https://www.rust-lang.org/".into() },
            ],
            active_index: 1,
        }).unwrap();
        let recovered = BrowserDataStore::load(path.clone());
        assert_eq!(recovered.session().active_index, 1);
        assert_eq!(recovered.session().tabs.len(), 2);
        assert_eq!(recovered.session().tabs[1].title, "Second");
        assert!(recovered.is_bookmarked("https://example.com/"));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn invalid_and_excessive_tabs_are_filtered() {
        let session = BrowserSession {
            tabs: std::iter::once(SessionTab {
                title: "Unsafe".into(), url: "javascript:alert(1)".into(),
            }).chain((0..20).map(|i| SessionTab {
                title: format!("Page {i}"), url: format!("https://example.com/{i}"),
            })).collect(),
            active_index: 100,
        }.sanitized();
        assert_eq!(session.tabs.len(), MAX_TABS);
        assert_eq!(session.active_index, MAX_TABS - 1);
        assert!(session.tabs.iter().all(|tab| tab.url.starts_with("https://")));
    }

    #[test]
    fn preserves_active_tab_when_invalid_entries_are_removed() {
        let session = BrowserSession {
            tabs: vec![
                SessionTab { title: "Bad".into(), url: "file:///etc/passwd".into() },
                SessionTab { title: "A".into(), url: "https://a.example/".into() },
                SessionTab { title: "B".into(), url: "https://b.example/".into() },
            ],
            active_index: 2,
        }.sanitized();
        assert_eq!(session.active_index, 1);
        assert_eq!(session.tabs[session.active_index].title, "B");
    }

    #[test]
    fn supports_legacy_profile_without_session_field() {
        let old = r#"{"bookmarks":[],"visits":[],"settings":{"theme":"dark","homepage":"https://example.com/"}}"#;
        let profile: BrowserData = serde_json::from_str(old).unwrap();
        assert_eq!(profile.settings.theme, "dark");
        assert!(profile.session.tabs.is_empty());
    }
}
