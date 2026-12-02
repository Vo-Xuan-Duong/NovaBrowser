//! Internal browser pages implemented with the shared native controls.
use windows_sys::Win32::Foundation::{HWND, HINSTANCE};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_YESNO, MB_ICONWARNING, IDYES};
use crate::controls as c;
use crate::locale::Language;
use crate::storage::{BrowserDataStore, BrowserSettings};
use crate::engine_api::external_page_url;

pub const SETTINGS: u16 = 300;
pub const BOOKMARKS: u16 = 301;
pub const HISTORY: u16 = 302;
pub const BOOKMARK_CURRENT: u16 = 303;
pub const RETURN: u16 = 304;
pub const GENERAL: u16 = 305;
pub const PERFORMANCE: u16 = 306;
pub const SAVE_SETTINGS: u16 = 307;
pub const RESET_SETTINGS: u16 = 308;
pub const LIBRARY_OPEN: u16 = 309;
pub const LIBRARY_REMOVE: u16 = 310;
pub const LIBRARY_CLEAR: u16 = 311;
pub const LIBRARY_FILTER: u16 = 312;
pub const HOME_GO: u16 = 314;
pub const HOME_GITHUB: u16 = 315;
pub const HOME_WIKI: u16 = 316;
pub const LIBRARY_LIST: u16 = 317;
const HOME_INPUT: u16 = 318;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Browser,
    General,
    Performance,
    Bookmarks,
    History,
}
impl Page {
    pub fn settings(self) -> bool { matches!(self, Self::General | Self::Performance) }
    pub fn library(self) -> bool { matches!(self, Self::Bookmarks | Self::History) }
}

#[derive(Clone)]
struct Entry { title: String, url: String }

pub struct Pages {
    pub page: Page,
    pub settings: HWND,
    pub bookmarks: HWND,
    pub history: HWND,
    pub bookmark_current: HWND,
    heading: HWND,
    return_button: HWND,
    general_button: HWND,
    performance_button: HWND,
    save: HWND,
    reset: HWND,
    general_labels: Vec<HWND>,
    homepage: HWND,
    provider: HWND,
    startup: HWND,
    new_tab: HWND,
    save_history: HWND,
    theme: HWND,
    language: HWND,
    appearance_label: HWND,
    language_label: HWND,
    locale: Language,
    performance_labels: Vec<HWND>,
    memory_saver: HWND,
    sleep_minutes: HWND,
    sleep_exclusions: HWND,
    block_trackers: HWND,
    blocked_domains: HWND,
    filter: HWND,
    filter_button: HWND,
    list: HWND,
    open: HWND,
    remove: HWND,
    clear: HWND,
    home_title: HWND,
    home_note: HWND,
    pub home_input: HWND,
    home_go: HWND,
    github: HWND,
    wiki: HWND,
    entries: Vec<Entry>,
}

const THEMES: &[&str] = &["system", "light", "dark"];
const LANGUAGES: &[&str] = &["system", "en", "vi"];
const PROVIDERS: &[&str] = &["google", "bing", "duckduckgo"];
const STARTUP: &[&str] = &["restore", "homepage"];
const NEW_TABS: &[&str] = &["nova", "homepage", "blank"];

fn position(values: &[&str], value: &str) -> usize {
    values.iter().position(|v| *v == value).unwrap_or(0)
}

fn filter_entries(entries: impl IntoIterator<Item = Entry>, query: &str) -> Vec<Entry> {
    let query = query.trim().to_lowercase();
    entries.into_iter().filter(|entry| {
        external_page_url(&entry.url).is_ok() &&
            (query.is_empty() || entry.title.to_lowercase().contains(&query) ||
                entry.url.to_lowercase().contains(&query))
    }).take(500).collect()
}

impl Pages {
    pub unsafe fn create(parent: HWND, instance: HINSTANCE) -> Result<Self, String> {
        let b = |title, id| c::button(parent, instance, title, id);
        let l = |title| c::label(parent, instance, title);
        let e = |id, limit| c::edit(parent, instance, id, limit);
        let check = |title, id| c::checkbox(parent, instance, title, id);
        let combo = |id, values: &[&str]| c::combo(parent, instance, id, values);
        Ok(Self {
            page: Page::Browser,
            settings: b("Settings", SETTINGS)?,
            bookmarks: b("Bookmarks", BOOKMARKS)?,
            history: b("History", HISTORY)?,
            bookmark_current: b("Bookmark", BOOKMARK_CURRENT)?,
            heading: l("")?,
            return_button: b("Back to browsing", RETURN)?,
            general_button: b("General", GENERAL)?,
            performance_button: b("Performance", PERFORMANCE)?,
            save: b("Save", SAVE_SETTINGS)?,
            reset: b("Discard", RESET_SETTINGS)?,
            general_labels: vec![l("Homepage")?, l("Search engine")?, l("On startup")?, l("New tab")?],
            homepage: e(330, 4096)?,
            provider: combo(331, &["Google", "Bing", "DuckDuckGo"])?,
            startup: combo(332, &["Restore last session", "Open homepage"])?,
            new_tab: combo(333, &["Nova Home", "Homepage", "Blank page"])?,
            save_history: check("Save browsing history", 334)?,
            theme: combo(341, &["System","Light","Dark"])?,
            language: combo(342, &["System","English","Vietnamese"])?,
            appearance_label: l("Appearance")?,
            language_label: l("Language")?,
            locale: Language::En,
            performance_labels: vec![l("Sleep inactive tabs after (minutes)")?, l("Never sleep these domains")?, l("Additional blocked domains")?],
            memory_saver: check("Enable Memory Saver", 335)?,
            sleep_minutes: e(336, 3)?,
            sleep_exclusions: e(337, 4096)?,
            block_trackers: check("Block ads and trackers (experimental)", 338)?,
            blocked_domains: e(339, 4096)?,
            filter: e(340, 256)?,
            filter_button: b("Search", LIBRARY_FILTER)?,
            list: c::listbox(parent, instance, LIBRARY_LIST)?,
            open: b("Open selected", LIBRARY_OPEN)?,
            remove: b("Remove bookmark", LIBRARY_REMOVE)?,
            clear: b("Clear all", LIBRARY_CLEAR)?,
            home_title: l("NovaBrowser")?,
            home_note: l("Search the web or open a favorite website.")?,
            home_input: e(HOME_INPUT, 4096)?,
            home_go: b("Search", HOME_GO)?,
            github: b("GitHub", HOME_GITHUB)?,
            wiki: b("Wikipedia", HOME_WIKI)?,
            entries: Vec::new(),
        })
    }

    pub unsafe fn open_page(&mut self, page: Page, store: &BrowserDataStore) {
        if page.settings() && !self.page.settings() { self.fill_settings(&store.settings(), store.is_private()); }
        if page.library() && self.page != page { c::set_text(self.filter, ""); }
        self.page = page;
        if page.library() { self.refresh_library(store); }
        c::set_text(self.heading, self.locale.t(match page {
            Page::General => "Settings / General",
            Page::Performance => "Settings / Performance & privacy",
            Page::Bookmarks => "Bookmarks",
            Page::History => "Browsing history (latest 100)",
            Page::Browser => "",
        }));
    }

    pub unsafe fn fill_settings(&self, settings: &BrowserSettings, private: bool) {
        c::set_text(self.homepage, &settings.homepage);
        c::select(self.provider, position(PROVIDERS, &settings.search_engine));
        c::select(self.startup, position(STARTUP, &settings.startup));
        c::select(self.new_tab, position(NEW_TABS, &settings.new_tab));
        c::set_checked(self.save_history, settings.save_history);
        c::select(self.theme, position(THEMES, &settings.theme));
        c::select(self.language, position(LANGUAGES, &settings.language));
        c::set_checked(self.memory_saver, settings.memory_saver);
        c::set_text(self.sleep_minutes, &settings.sleep_minutes.to_string());
        c::set_text(self.sleep_exclusions, &settings.sleep_exclusions);
        c::set_checked(self.block_trackers, settings.block_trackers);
        c::set_text(self.blocked_domains, &settings.blocked_domains);
        EnableWindow(self.startup, (!private) as i32);
        EnableWindow(self.save_history, (!private) as i32);
    }

    pub unsafe fn save_settings(&self, store: &BrowserDataStore) -> Result<(), String> {
        let mut settings = store.settings();
        let provider = c::selected(self.provider).and_then(|i| PROVIDERS.get(i)).ok_or("Select a search engine")?;
        let raw = c::text(self.homepage);
        if raw.trim().is_empty() { return Err("Homepage cannot be empty".into()); }
        let homepage = crate::navigation::normalize_address_with_search(&raw, provider)?;
        if homepage != "nova://home" { external_page_url(&homepage)?; }
        settings.homepage = homepage;
        settings.search_engine = (*provider).into();
        settings.startup = STARTUP[c::selected(self.startup).unwrap_or(0).min(STARTUP.len()-1)].into();
        settings.new_tab = NEW_TABS[c::selected(self.new_tab).unwrap_or(0).min(NEW_TABS.len()-1)].into();
        settings.save_history = c::checked(self.save_history);
        settings.theme = THEMES[c::selected(self.theme).unwrap_or(0).min(THEMES.len()-1)].into();
        settings.language = LANGUAGES[c::selected(self.language).unwrap_or(0).min(LANGUAGES.len()-1)].into();
        settings.memory_saver = c::checked(self.memory_saver);
        settings.sleep_minutes = c::text(self.sleep_minutes).trim().parse::<u32>()
            .ok().filter(|n| (5..=120).contains(n)).ok_or("Sleep time must be 5–120 minutes")?;
        settings.sleep_exclusions = c::text(self.sleep_exclusions);
        settings.block_trackers = c::checked(self.block_trackers);
        settings.blocked_domains = c::text(self.blocked_domains);
        store.save_settings(settings)?;
        self.fill_settings(&store.settings(), store.is_private());
        Ok(())
    }

    pub unsafe fn localize(&mut self, locale: Language) {
        self.locale = locale;
        for (hwnd, key) in [
            (self.settings,"Settings"), (self.bookmarks,"Bookmarks"), (self.history,"History"),
            (self.return_button,"Back to browsing"), (self.general_button,"General"), (self.performance_button,"Performance"),
            (self.save,"Save"), (self.reset,"Discard"), (self.save_history,"Save browsing history"),
            (self.memory_saver,"Enable Memory Saver"), (self.block_trackers,"Block ads and trackers (experimental)"),
            (self.filter_button,"Search"), (self.open,"Open selected"), (self.remove,"Remove bookmark"),
            (self.clear,"Clear all"), (self.home_note,"Search the web or open a favorite website."),
            (self.home_go,"Search"), (self.appearance_label,"Appearance"), (self.language_label,"Language"),
        ] { c::set_text(hwnd, locale.t(key)); }
        for (hwnd,key) in self.general_labels.iter().zip(["Homepage","Search engine","On startup","New tab"]) {
            c::set_text(*hwnd, locale.t(key));
        }
        for (hwnd,key) in self.performance_labels.iter().zip(["Sleep inactive tabs after (minutes)","Never sleep these domains","Additional blocked domains"]) {
            c::set_text(*hwnd, locale.t(key));
        }
        c::replace_choices(self.startup, &["Restore last session","Open homepage"].map(|v| locale.t(v)));
        c::replace_choices(self.new_tab, &["Nova Home","Homepage","Blank page"].map(|v| locale.t(v)));
        c::replace_choices(self.theme, &["System","Light","Dark"].map(|v| locale.t(v)));
        c::replace_choices(self.language, &["System","English","Vietnamese"].map(|v| locale.t(v)));
        c::set_text(self.heading, locale.t(match self.page {
            Page::General => "Settings / General", Page::Performance => "Settings / Performance & privacy",
            Page::Bookmarks => "Bookmarks", Page::History => "Browsing history (latest 100)", Page::Browser => "",
        }));
    }

    pub unsafe fn refresh_library(&mut self, store: &BrowserDataStore) {
        let entries = match self.page {
            Page::Bookmarks => store.bookmarks().into_iter().map(|b| Entry {title:b.title,url:b.url}).collect::<Vec<_>>(),
            Page::History => store.history().into_iter().map(|b| Entry {title:b.title,url:b.url}).collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        self.entries = filter_entries(entries, &c::text(self.filter));
        let rows: Vec<_> = self.entries.iter().map(|entry| {
            format!("{} — {}", entry.title.chars().take(100).collect::<String>(), entry.url)
        }).collect();
        let inserted = c::set_list(self.list, &rows);
        self.entries.truncate(inserted);
    }

    pub unsafe fn selected_url(&self) -> Option<String> {
        c::list_selected(self.list).and_then(|i| self.entries.get(i)).map(|entry| entry.url.clone())
    }

    pub unsafe fn remove_bookmark(&mut self, store: &BrowserDataStore) -> Result<(), String> {
        if self.page != Page::Bookmarks { return Ok(()); }
        let url = self.selected_url().ok_or("Select a bookmark first")?;
        store.remove_bookmark(&url)?;
        self.refresh_library(store);
        Ok(())
    }

    pub unsafe fn clear_library(&mut self, owner: HWND, store: &BrowserDataStore) -> Result<(), String> {
        let question = match self.page {
            Page::Bookmarks => "Remove all bookmarks from this profile?",
            Page::History => "Clear all browsing history from this profile?",
            _ => return Ok(()),
        };
        if MessageBoxW(owner, c::wide(self.locale.t(question)).as_ptr(), c::wide("NovaBrowser").as_ptr(),
            MB_YESNO | MB_ICONWARNING | 0x100) != IDYES { return Ok(()); }
        if self.page == Page::Bookmarks { store.clear_bookmarks()?; } else { store.clear_history()?; }
        self.refresh_library(store);
        Ok(())
    }

    pub unsafe fn focus_home(&self) { SetFocus(self.home_input); }
    pub fn filter_input(&self) -> HWND { self.filter }
    pub unsafe fn home_query(&self) -> String { c::text(self.home_input) }

    pub unsafe fn layout(&self, width: i32, height: i32, scale: f64, chrome: i32, home: bool) {
        let px = |v: i32| (f64::from(v) * scale).round() as i32;
        let place = |hwnd, x, y, w, h, show| {
            c::place(hwnd, x, y, w, h);
            c::visible(hwnd, show);
        };
        let margin = px(20);
        let w = (width - 2 * margin).max(1);
        let general = self.page == Page::General;
        let performance = self.page == Page::Performance;
        let settings = self.page.settings();
        let library = self.page.library();
        let internal = self.page != Page::Browser;
        // Page navigation is part of the trusted chrome, not the website.
        let mut x = px(6);
        for (hwnd, bw) in [(self.settings, 94), (self.bookmarks, 100), (self.history, 86), (self.bookmark_current, 114)] {
            place(hwnd, x, px(77), px(bw), px(27), true);
            x += px(bw+5);
        }
        place(self.heading, margin, chrome+px(8), w-px(150), px(24), internal);
        place(self.return_button, width-margin-px(135), chrome+px(5), px(135), px(27), internal);
        place(self.general_button, margin, chrome+px(38), px(105), px(26), settings);
        place(self.performance_button, margin+px(110), chrome+px(38), px(140), px(26), settings);
        let field_x = margin+px(240);
        let field_w = (w-px(240)).max(px(70));
        let row_y = chrome+px(74);
        let row = px(32);
        let fields = [self.homepage, self.provider, self.startup, self.new_tab];
        for (i, (label, field)) in self.general_labels.iter().zip(fields).enumerate() {
            let y = row_y+i as i32*row;
            place(*label, margin, y+px(3), px(230), px(23), general);
            place(field, field_x, y, field_w, if i==0 {px(25)} else {px(160)}, general);
        }
        place(self.save_history, margin, row_y+4*row, w, px(25), general);
        place(self.appearance_label, margin, row_y+5*row+px(3), px(230), px(23), general);
        place(self.theme, field_x, row_y+5*row, field_w, px(160), general);
        place(self.language_label, margin, row_y+6*row+px(3), px(230), px(23), general);
        place(self.language, field_x, row_y+6*row, field_w, px(160), general);
        place(self.memory_saver, margin, row_y, w, px(25), performance);
        for (i, (label, field)) in self.performance_labels.iter().zip([self.sleep_minutes,self.sleep_exclusions,self.blocked_domains]).enumerate() {
            let y = row_y+row*(i as i32+1);
            let y = if i==2 {y+row} else {y};
            place(*label, margin, y+px(3), px(230), px(23), performance);
            place(field, field_x, y, field_w, px(25), performance);
        }
        place(self.block_trackers, margin, row_y+3*row, w, px(25), performance);
        let action_y = row_y+if general {7*row} else {5*row}+px(4);
        place(self.save, margin, action_y, px(100), px(28), settings);
        place(self.reset, margin+px(108), action_y, px(120), px(28), settings);
        place(self.filter, margin, chrome+px(40), w-px(95), px(27), library);
        place(self.filter_button, width-margin-px(88), chrome+px(40), px(88), px(27), library);
        let list_y = chrome+px(76);
        let list_h = (height-list_y-px(48)).max(px(30));
        place(self.list, margin, list_y, w, list_h, library);
        let bottom = list_y+list_h+px(6);
        place(self.open, margin, bottom, px(140), px(27), library);
        place(self.remove, margin+px(150), bottom, px(135), px(27), self.page==Page::Bookmarks);
        place(self.clear, width-margin-px(105), bottom, px(105), px(27), library);
        let home = home && !internal;
        let search_w = w.min(px(580));
        let search_x = (width-search_w)/2;
        let home_y = chrome+px(50);
        place(self.home_title, search_x, home_y, search_w, px(25), home);
        place(self.home_note, search_x, home_y+px(35), search_w, px(25), home);
        place(self.home_input, search_x, home_y+px(70), search_w-px(90), px(30), home);
        place(self.home_go, search_x+search_w-px(82), home_y+px(70), px(82), px(30), home);
        place(self.github, search_x, home_y+px(115), px(120), px(30), home);
        place(self.wiki, search_x+px(130), home_y+px(115), px(120), px(30), home);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn library_filter_is_case_insensitive_and_rejects_privileged_urls() {
        let items = vec![
            Entry {title:"Example Site".into(), url:"https://example.org/".into()},
            Entry {title:"Example File".into(), url:"file:///C:/test".into()},
            Entry {title:"Other".into(), url:"https://other.example/".into()},
        ];
        let result = filter_entries(items, "EXAMPLE SITE");
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].url, "https://example.org/");
    }
}
