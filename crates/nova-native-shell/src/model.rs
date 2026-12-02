//! UI-side state derived from browser events, never a second browser runtime.
use serde::Deserialize;
use serde_json::Value;
use crate::storage::MAX_TABS;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Tab {
    pub id: String,
    pub title: String,
    pub address: String,
    pub active: bool,
    pub closable: bool,
    pub sleeping: bool,
}

#[derive(Default)]
pub(crate) struct Model {
    pub tabs: Vec<Tab>,
    pub address: String,
    pub status: String,
    pub can_back: bool,
    pub can_forward: bool,
}

impl Model {
    pub fn active(&self) -> Option<&Tab> { self.tabs.iter().find(|tab| tab.active) }
    pub fn show_page(&self) -> bool {
        crate::engine_api::external_page_url(&self.address).is_ok()
            && self.active().is_some_and(|tab| !tab.sleeping)
    }
    /// Returns true for recognized state events. Unknown events stay outside the UI.
    pub fn apply(&mut self, event: &str, payload: Value) -> bool {
        match event {
            "browser-tabs" => {
                let Ok(tabs) = serde_json::from_value::<Vec<Tab>>(payload) else { return false };
                if tabs.len() > MAX_TABS || tabs.iter().filter(|tab| tab.active).count() != 1 {
                    return false;
                }
                self.address = tabs.iter().find(|tab| tab.active)
                    .map(|tab| tab.address.clone()).unwrap_or_default();
                self.tabs = tabs;
            }
            "browser-status" => {
                if let Some(address) = payload.get("address").and_then(Value::as_str) {
                    self.address = address.to_owned();
                }
                self.status = payload.get("message").and_then(Value::as_str)
                    .unwrap_or("").chars().take(300).collect();
            }
            "browser-history" => {
                self.can_back = payload.get("canBack").and_then(Value::as_bool).unwrap_or(false);
                self.can_forward = payload.get("canForward").and_then(Value::as_bool).unwrap_or(false);
            }
            "browser-permission-denied" => self.status = "Website permission blocked".into(),
            "browser-search-blocked" => {
                if payload.is_string() { self.status = "Search provider requested verification".into(); }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn tab(address: &str, sleeping: bool) -> Value {
        json!([{"id":"nova-tab-1","title":"Example","address":address,
                "active":true,"closable":false,"sleeping":sleeping}])
    }
    #[test]
    fn page_visibility_follows_live_external_tabs_only() {
        let mut m = Model::default();
        assert!(m.apply("browser-tabs", tab("nova://home", false)));
        assert!(!m.show_page());
        assert!(m.apply("browser-tabs", tab("https://example.org/", true)));
        assert!(!m.show_page());
        assert!(m.apply("browser-tabs", tab("https://example.org/", false)));
        assert!(m.show_page());
        assert!(m.apply("browser-status", json!({"address":"nova://home","message":"Home"})));
        assert!(!m.show_page());
    }
    #[test]
    fn malformed_tabs_do_not_replace_current_state() {
        let mut m = Model::default();
        m.apply("browser-tabs", tab("https://example.org/", false));
        assert!(!m.apply("browser-tabs", json!([])));
        assert!(m.show_page());
        assert!(!m.apply("unknown", json!(null)));
    }
}
