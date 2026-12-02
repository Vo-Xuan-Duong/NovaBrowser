//! Native chrome translations; stable English keys are never persisted as settings values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language { En, Vi }

impl Language {
    pub fn resolve(preference: &str, system_locale: &str) -> Self {
        if preference == "vi" || (preference == "system" && system_locale.to_ascii_lowercase().starts_with("vi")) {
            Self::Vi
        } else { Self::En }
    }
    pub fn t<'a>(self, key: &'a str) -> &'a str {
        if self == Self::En { return key; }
        match key {
            "Back" => "Quay lại",
            "Forward" => "Tiến tới",
            "Reload" => "Tải lại",
            "Home" => "Trang chủ",
            "Go" => "Đi",
            "Close tab" => "Đóng tab",
            "Settings" => "Cài đặt",
            "Bookmarks" => "Dấu trang",
            "History" => "Lịch sử",
            "Bookmark" => "Lưu trang",
            "Bookmarked" => "Đã lưu",
            "Back to browsing" => "Về trang web",
            "General" => "Chung",
            "Performance" => "Hiệu năng",
            "Save" => "Lưu",
            "Discard" => "Bỏ thay đổi",
            "Homepage" => "Trang chủ",
            "Search engine" => "Công cụ tìm kiếm",
            "On startup" => "Khi khởi động",
            "New tab" => "Tab mới",
            "Restore last session" => "Khôi phục phiên trước",
            "Open homepage" => "Mở trang chủ",
            "Nova Home" => "Trang Nova",
            "Blank page" => "Trang trống",
            "Save browsing history" => "Lưu lịch sử duyệt web",
            "Sleep inactive tabs after (minutes)" => "Cho tab ngủ sau (phút)",
            "Never sleep these domains" => "Không cho ngủ các tên miền",
            "Additional blocked domains" => "Tên miền chặn bổ sung",
            "Enable Memory Saver" => "Bật tiết kiệm bộ nhớ",
            "Block ads and trackers (experimental)" => "Chặn quảng cáo và theo dõi (thử nghiệm)",
            "Search" => "Tìm kiếm",
            "Open selected" => "Mở mục đã chọn",
            "Remove bookmark" => "Xóa dấu trang",
            "Clear all" => "Xóa tất cả",
            "Search the web or open a favorite website." => "Tìm kiếm trên web hoặc mở trang yêu thích.",
            "Settings / General" => "Cài đặt / Chung",
            "Settings / Performance & privacy" => "Cài đặt / Hiệu năng và riêng tư",
            "Browsing history (latest 100)" => "Lịch sử duyệt web (100 mục gần nhất)",
            "Remove all bookmarks from this profile?" => "Xóa toàn bộ dấu trang của hồ sơ này?",
            "Clear all browsing history from this profile?" => "Xóa toàn bộ lịch sử của hồ sơ này?",
            "Select a search engine" => "Chọn công cụ tìm kiếm",
            "Homepage cannot be empty" => "Trang chủ không được để trống",
            "Sleep time must be 5–120 minutes" => "Thời gian ngủ phải từ 5 đến 120 phút",
            "Select a bookmark first" => "Hãy chọn dấu trang",
            "Bookmark saved" => "Đã lưu dấu trang",
            "Bookmark removed" => "Đã xóa dấu trang",
            "Settings saved" => "Đã lưu cài đặt",
            "Changes discarded" => "Đã bỏ thay đổi",
            "Browser runtime stopped" => "Tiến trình trình duyệt đã dừng",
            "Website permission blocked" => "Quyền website bị chặn",
            "Search provider requested verification" => "Công cụ tìm kiếm yêu cầu xác minh",
            "Native preview" => "Bản native thử nghiệm",
            "Private native preview" => "Bản native ẩn danh",
            "Appearance" => "Giao diện",
            "Language" => "Ngôn ngữ",
            "System" => "Theo hệ thống",
            "Light" => "Sáng",
            "Dark" => "Tối",
            "English" => "English",
            "Vietnamese" => "Tiếng Việt",
            "Starting Servo…" => "Đang khởi động Servo…",
            "No live website. Enter an address or open Home." => "Không có trang web đang chạy. Nhập địa chỉ hoặc mở trang chủ.",
            "Loading..." => "Đang tải...",
            "Untitled page" => "Trang không có tiêu đề",
            "Page loaded" => "Đã tải trang",
            "Sleep tab" => "Cho tab ngủ",
            "Reopen closed tab" => "Mở lại tab đã đóng",
            "Wake tab" => "Đánh thức tab",
            _ => key,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_language_overrides_system() {
        assert_eq!(Language::resolve("en", "vi-VN"), Language::En);
        assert_eq!(Language::resolve("system", "vi-VN"), Language::Vi);
        assert_eq!(Language::resolve("system", "en-US"), Language::En);
        assert_eq!(Language::Vi.t("Settings"), "Cài đặt");
        assert_eq!(Language::Vi.t("https://example.org"), "https://example.org");
    }
}
