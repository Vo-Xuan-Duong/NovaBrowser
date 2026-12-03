(() => {
  "use strict";

  const { invoke } = window.__TAURI__.core;
  const icons = window.NovaIcons;
  if (!icons) throw new Error("Lucide icon registry failed to load");
  icons.hydrate();
  const i18n = window.NovaI18n;
  if (!i18n) throw new Error("Browser translations failed to load");
  i18n.setLanguage("system");
  const appWindow = window.__TAURI__.webviewWindow.getCurrentWebviewWindow();
  const listen = (event, handler) => appWindow.listen(event, handler);
  const pageArea = document.getElementById("page-area");
  const pageFrame = document.getElementById("page-frame");
  const blockedPanel = document.getElementById("search-blocked");
  const blockedQueryLabel = document.getElementById("search-blocked-query");
  const blockedButtons = [
    document.getElementById("search-blocked-bing"),
    document.getElementById("search-blocked-duckduckgo"),
    document.getElementById("search-blocked-google"),
    document.getElementById("search-blocked-view"),
  ];
  const address = document.getElementById("address");
  const tabList = document.getElementById("tab-list");
  const permissionBlocked = document.getElementById("permission-blocked");
  let permissionNoticeTimer = null;
  function clearPermissionNotice() {
    clearTimeout(permissionNoticeTimer);
    permissionBlocked.hidden = true;
    permissionBlocked.textContent = "";
  }
  const statusBubble = document.getElementById("status-bubble");
  const statusMessage = document.getElementById("status-message");
  const loadingIndicator = document.getElementById("loading-indicator");
  const bookmarkButton = document.getElementById("bookmark-current");
  const bookmarksBar = document.getElementById("bookmarks-bar");
  const homeAction = document.getElementById("home-action");
  const libraryPanel = document.getElementById("library-panel");
  const libraryList = document.getElementById("library-list");
  const libraryTitle = document.getElementById("library-title");
  const libraryTitleIcon = document.getElementById("library-title-icon");
  const historyFooter = document.getElementById("history-footer");
  const menu = document.getElementById("browser-menu");
  const menuButton = document.getElementById("browser-menu-button");
  const downloadsDialog = document.getElementById("downloads-dialog");
  const findBar = document.getElementById("find-bar");
  const findInput = document.getElementById("find-query");
  const findCount = document.getElementById("find-count");
  let findRequest = 0;
  let findIndex = 0;
  let findTimer;
  let currentZoom = 100;
  const privateWindowButton = document.getElementById("new-private-window");
  privateWindowButton.addEventListener("click", () => void call("browser_open_private"));

  let lastSize = "";
  // The optional Servo build paints site content in a native child HWND.
  // The trusted NovaBrowser UI remains the only Tauri-capable document.
  let nativeServo = false;
  let nativeLayoutQueued = false;
  let lastNativeLayout = "";

  function scheduleNativeLayout(force = false) {
    if (!nativeServo || nativeLayoutQueued) return;
    nativeLayoutQueued = true;
    requestAnimationFrame(() => {
      nativeLayoutQueued = false;
      const rect = pageArea.getBoundingClientRect();
      const visible = !pageArea.hidden && !settingsView.isOpen()
        && libraryPanel.hidden && blockedPanel.hidden
        && menu.hidden && !downloadsDialog.open
        && /^https?:\/\//i.test(currentTabAddress);
      // The Rust command converts CSS pixels to physical parent-client pixels.
      const top = Math.max(0, Math.round(rect.top * 100) / 100);
      const state = [top, visible].join("|");
      if (!force && lastNativeLayout === state) return;
      lastNativeLayout = state;
      void call("browser_surface_layout", { top, visible }, error => {
        if (lastNativeLayout === state) lastNativeLayout = "";
        if (String(error).includes("Servo command queue is full")) {
          setTimeout(() => scheduleNativeLayout(), 100);
        }
      });
    });
  }
  let libraryMode = "bookmarks";
  let activeTabId = null;
  let currentTitle = "New tab";
  let currentTabAddress = "";
  let lastTabs = [];
  let currentPreferences = { homepage: "nova://home", showHomeButton: true, showBookmarksBar: false };
  let bookmarksRefreshSeq = 0;
  let blockedSearchQuery = null;
  let settingsSection = "general";
  let lastWebsite = null;

  function updateSearchBlock(query) {
    // Backend sends a query string or null; never render query HTML.
    const valid = typeof query === "string"
      && query.trim().length > 0 && query.length <= 4096;
    blockedSearchQuery = valid ? query : null;
    blockedPanel.hidden = !blockedSearchQuery;
    blockedQueryLabel.textContent = blockedSearchQuery || "";
    for (const button of blockedButtons) button.disabled = false;
    if (blockedSearchQuery) {
      pageFrame.removeAttribute("src");
      pageFrame.style.visibility = "hidden";
    }
    scheduleNativeLayout();
  }

  async function searchAfterBlock(provider) {
    const query = blockedSearchQuery;
    if (!query) return;
    for (const button of blockedButtons) button.disabled = true;
    try {
      // Explicit consent: no automatic provider substitution or default
      // search-setting changes. The query stays inside this user's action.
      await invoke("browser_search_with_provider", { query, provider });
    } catch (error) {
      showError(error);
      for (const button of blockedButtons) button.disabled = false;
    }
  }

  async function viewBlockedGooglePage() {
    if (!blockedSearchQuery) return;
    for (const button of blockedButtons) button.disabled = true;
    try {
      await invoke("browser_dismiss_search_notice");
    } catch (error) {
      showError(error);
      for (const button of blockedButtons) button.disabled = false;
    }
  }

  document.getElementById("search-blocked-bing")
    .addEventListener("click", () => void searchAfterBlock("bing"));
  document.getElementById("search-blocked-duckduckgo")
    .addEventListener("click", () => void searchAfterBlock("duckduckgo"));
  document.getElementById("search-blocked-google")
    .addEventListener("click", () => void searchAfterBlock("google"));
  document.getElementById("search-blocked-view")
    .addEventListener("click", () => void viewBlockedGooglePage());

  function applyBrowserPreferences(settings) {
    if (!settings) return;
    currentPreferences = { ...currentPreferences, ...settings };
    homeAction.hidden = !currentPreferences.showHomeButton;
    bookmarksBar.hidden = !currentPreferences.showBookmarksBar;
    homeView.setPreferences(currentPreferences);
    if (!bookmarksBar.hidden) void refreshBookmarksBar();
    else {
      ++bookmarksRefreshSeq;
      bookmarksBar.replaceChildren();
    }
    void publishSize();
  }

  async function refreshBookmarksBar() {
    const seq = ++bookmarksRefreshSeq;
    if (bookmarksBar.hidden) return;
    try {
      const entries = await invoke("browser_get_bookmarks");
      if (seq !== bookmarksRefreshSeq || bookmarksBar.hidden) return;
      bookmarksBar.replaceChildren();
      if (!Array.isArray(entries) || entries.length === 0) {
        const empty = document.createElement("span");
        empty.className = "bookmarks-bar-empty";
        empty.textContent = i18n.t("Bookmarks you save will appear here");
        bookmarksBar.append(empty);
        return;
      }
      for (const bookmark of entries) {
        const link = document.createElement("button");
        link.type = "button";
        link.className = "bookmarks-bar-entry";
        link.title = bookmark.url;
        link.append(icons.create("bookmark"));
        const name = document.createElement("span");
        name.textContent = bookmark.title || bookmark.url;
        link.append(name);
        link.addEventListener("click", () => {
          void call("browser_navigate", { address: bookmark.url });
        });
        bookmarksBar.append(link);
      }
    } catch (error) {
      showError(error);
    }
  }


  const homeView = window.NovaHome.create({
    invoke, i18n,
    onSearch(query, provider) {
      closeLibrary();
      void call("browser_search_with_provider", { query, provider });
    },
    onNavigate(target) {
      closeLibrary();
      void call("browser_navigate", { address: target });
    },
    onCustomize() { void openSettings("appearance"); },
    onError: showError,
  });

  // Keep the internal Home and Settings panels separate from the Obscura
  // screenshot viewport. A virtual tab never paints a previous site's frame.
  function syncDocumentView() {
    if (currentTabAddress === "nova://settings") {
      homeView.hide();
      pageArea.hidden = true;
      bookmarkButton.disabled = true;
      scheduleNativeLayout();
      if (!settingsView.isOpen()) {
        void settingsView.open(settingsSection, () => currentTabAddress === "nova://settings").catch(showError);
      }
      return;
    }
    settingsView.close();
    const isHome = currentTabAddress === "nova://home";
    if (isHome) homeView.show();
    else homeView.hide();
    const wasHidden = pageArea.hidden;
    pageArea.hidden = isHome;
    bookmarkButton.disabled = isHome || !/^https?:\/\//i.test(currentTabAddress);
    // Resizing the Obscura viewport is required only when the page becomes
    // visible again; repeated tab/status updates must not trigger new frames.
    if (!isHome && wasHidden) {
      lastSize = "";
      void publishSize();
    }
    scheduleNativeLayout();
  }

  const settingsView = window.NovaSettings.create({
    invoke, listen,
    getConsoleTab: () => lastTabs.find(tab => tab.id === lastWebsite?.id) ? lastWebsite : null,
    onRequestClose() {
      if (activeTabId && lastTabs.length > 1) void call("browser_close_tab", { tabId: activeTabId });
      else void call("browser_navigate", { address: "nova://home" });
    },
    onOpen() {
      clearPermissionNotice();
      closeLibrary();
      homeView.hide();
      pageArea.hidden = true;
      bookmarkButton.disabled = true;
      refreshActiveTabChrome();
      scheduleNativeLayout();
    },
    onRoute(section) {
      settingsSection = section;
      address.value = section === "general" ? "nova://settings" : `nova://settings/${section}`;
    },
    onSaved(settings) {
      applyBrowserPreferences(settings);
      if (homeView.isOpen()) void homeView.refresh();
      void refreshBookmarkState();
    },
    onClose() {
      address.value = currentTabAddress;
      refreshActiveTabChrome();
      if (!homeView.isOpen()) pageArea.focus();
      void refreshBookmarkState();
    },
  });

  function refreshActiveTabChrome() {
    const active = document.querySelector(".tab.is-active");
    if (!active) return;
    const showingSettings = settingsView.isOpen();
    const title = active.querySelector(".tab-title");
    if (title) title.textContent = showingSettings ? i18n.t("Settings") : i18n.t(currentTitle);
    const icon = active.querySelector(".brand-mark");
    if (icon) icon.replaceChildren(icons.create(showingSettings ? "settings-2" : "globe"));
    document.title = showingSettings ? i18n.t("Settings") + " - NovaBrowser" : `${i18n.t(currentTitle)} - NovaBrowser`;
  }

  // Native tab operations stay in the browser's trusted chrome. Remote
  // websites never receive a Tauri command bridge.
  const tabContextMenu = document.createElement("div");
  tabContextMenu.className = "tab-context-menu";
  tabContextMenu.setAttribute("role", "menu");
  tabContextMenu.setAttribute("aria-label", i18n.t("Tab actions"));
  tabContextMenu.hidden = true;
  document.body.append(tabContextMenu);

  function closeTabContextMenu() {
    tabContextMenu.hidden = true;
    tabContextMenu.replaceChildren();
  }

  function showTabContextMenu(tab, x, y) {
    closeTabContextMenu();
    tabContextMenu.setAttribute("aria-label", i18n.t("Tab actions"));
    const addAction = (text, iconName, action, disabled = false, detail = "") => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "tab-context-action";
      button.setAttribute("role", "menuitem");
      button.disabled = disabled;
      if (detail) button.title = i18n.t(detail);
      const symbol = document.createElement("span");
      symbol.className = "tab-context-icon";
      symbol.append(icons.create(iconName));
      const name = document.createElement("span");
      name.textContent = i18n.t(text);
      button.append(symbol, name);
      button.addEventListener("click", () => {
        closeTabContextMenu();
        action();
      });
      tabContextMenu.append(button);
    };
    if (nativeServo) {
      if (tab.sleeping) {
        addAction("Wake tab", "globe", () => {
          void call("browser_activate_tab", { tabId: tab.id });
        });
      } else {
        addAction("Sleep tab", "moon", () =>
          void call("browser_sleep_tab", { tabId: tab.id }),
          tab.active || !/^https?:\/\//i.test(tab.address),
          tab.active ? "Switch tabs before sleeping the active page" :
            "The website will reload when the tab is selected again");
      }
    }
    addAction("New tab", "plus", () => {
      void call("browser_new_tab");
    });
    if (tab.closable) {
      addAction("Close tab", "x", () => {
        void call("browser_close_tab", { tabId: tab.id });
      });
    }
    tabContextMenu.hidden = false;
    // Position inside the viewport even at the right/bottom edge.
    const width = tabContextMenu.offsetWidth;
    const height = tabContextMenu.offsetHeight;
    tabContextMenu.style.left = Math.max(8, Math.min(x, window.innerWidth - width - 8)) + "px";
    tabContextMenu.style.top = Math.max(8, Math.min(y, window.innerHeight - height - 8)) + "px";
    tabContextMenu.querySelector("button:not(:disabled)")?.focus();
  }
  document.addEventListener("pointerdown", (event) => {
    if (!tabContextMenu.hidden && !tabContextMenu.contains(event.target)) {
      closeTabContextMenu();
    }
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !tabContextMenu.hidden) {
      event.preventDefault();
      closeTabContextMenu();
    }
  });

  function renderTabs(tabs) {
    closeTabContextMenu();
    lastTabs = [...tabs];
    tabList.replaceChildren();
    for (const tab of tabs) {
      const item = document.createElement("div");
      item.className = `tab${tab.active ? " is-active" : ""}${tab.sleeping ? " is-sleeping" : ""}`;
      item.setAttribute("role", "tab");
      item.setAttribute("aria-selected", String(tab.active));
      item.tabIndex = tab.active ? 0 : -1;
      item.addEventListener("contextmenu", (event) => {
        event.preventDefault();
        showTabContextMenu(tab, event.clientX, event.clientY);
      });
      item.addEventListener("keydown", (event) => {
        if (event.key === "ContextMenu" || (event.key === "F10" && event.shiftKey)) {
          event.preventDefault();
          const rect = item.getBoundingClientRect();
          showTabContextMenu(tab, rect.left + 12, rect.bottom - 4);
        }
      });
      item.addEventListener("click", (event) => {
        if (!event.target.closest(".tab-close")) {
          void call("browser_activate_tab", { tabId: tab.id });
        }
      });

      const mark = document.createElement("span");
      mark.className = "brand-mark";
      mark.setAttribute("aria-hidden", "true");
      mark.append(icons.create(tab.sleeping ? "moon" :
        tab.address === "nova://settings" ? "settings-2" : "globe"));
      const title = document.createElement("span");
      title.className = "tab-title";
      title.textContent = tab.active && settingsView.isOpen()
        ? i18n.t("Settings") : i18n.t(tab.title || "New tab");
      if (tab.active) title.id = "tab-title";
      if (tab.sleeping) {
        item.title = i18n.t("Sleeping tab — opens when selected");
        item.setAttribute("aria-label", i18n.t("Sleeping tab: {title}", {
          title: tab.title || i18n.t("New tab"),
        }));
      }
      const close = document.createElement("button");
      close.className = "tab-close";
      close.type = "button";
      close.append(icons.create("x"));
      close.title = i18n.t("Close tab");
      close.setAttribute("aria-label", i18n.t("Close {title}", { title: tab.title || i18n.t("New tab") }));
      close.hidden = !tab.closable;
      close.addEventListener("click", (event) => {
        event.stopPropagation();
        void call("browser_close_tab", { tabId: tab.id });
      });
      item.append(mark, title, close);
      tabList.append(item);

      if (tab.active) {
        if (activeTabId !== tab.id) clearPermissionNotice();
        if (activeTabId !== tab.id || currentTabAddress !== (tab.address || "")) closeFind();
        activeTabId = tab.id;
        currentZoom = tab.zoom ?? 100;
        currentTitle = tab.title || "New tab";
        currentTabAddress = tab.address || "";
        if (/^https?:\/\//i.test(currentTabAddress)) lastWebsite = { id: tab.id, address: currentTabAddress };
        if (!settingsView.isOpen() && document.activeElement !== address) address.value = currentTabAddress;
        item.scrollIntoView({ block: "nearest", inline: "nearest" });
      }
    }
    document.getElementById("zoom-label").textContent = `${currentZoom}%`;
    syncDocumentView();
  }

  function showError(error) {
    statusMessage.textContent = i18n.t(String(error));
    statusBubble.classList.add("is-visible");
  }

  async function call(command, args, onError) {
    try {
      return await invoke(command, args);
    } catch (error) {
      if (onError) onError(error);
      showError(error);
      return undefined;
    }
  }

  document.getElementById("address-form").addEventListener("submit", (event) => {
    event.preventDefault();
    const target = address.value.trim();
    const internal = /^nova:\/\/settings(?:\/(general|appearance|language|search|tabs|performance|privacy|developer|about))?\/?$/i.exec(target);
    if (internal) {
      void openSettings((internal[1] || "general").toLowerCase());
      address.blur();
      return;
    }
    address.value = target;
    void call("browser_navigate", { address: target });
    address.blur();
    if (!homeView.isOpen()) pageArea.focus();
  });

  document.getElementById("back").addEventListener("click", () => {
    void call("browser_back");
  });
  document.getElementById("forward").addEventListener("click", () => {
    void call("browser_forward");
  });
  document.getElementById("reload").addEventListener("click", () => {
    if (!settingsView.isOpen()) void call("browser_reload");
  });
  homeAction.addEventListener("click", () => {
    void call("browser_navigate", { address: currentPreferences.homepage });
  });

  function setBookmarkIcon(bookmarked) {
    bookmarkButton.classList.toggle("is-bookmarked", bookmarked);
    bookmarkButton.replaceChildren(icons.create(bookmarked ? "bookmark-check" : "bookmark"));
    const label = i18n.t(bookmarked ? "Remove bookmark" : "Bookmark this page");
    bookmarkButton.setAttribute("aria-label", label);
    bookmarkButton.title = label;
  }

  async function refreshBookmarkState() {
    if (settingsView.isOpen()) return;
    const url = address.value.trim();
    if (!/^https?:\/\//i.test(url)) {
      setBookmarkIcon(false);
      return;
    }
    const bookmarked = await call("browser_is_bookmarked", { url });
    // Discard stale requests when a tab was switched during the lookup.
    if (address.value.trim() !== url) return;
    setBookmarkIcon(bookmarked === true);
  }

  bookmarkButton.addEventListener("click", async () => {
    const url = address.value.trim();
    if (!/^https?:\/\//i.test(url)) return;
    const bookmarked = await call("browser_toggle_bookmark", {
      title: currentTitle || url,
      url,
    });
    if (typeof bookmarked === "boolean") {
      setBookmarkIcon(bookmarked);
      void refreshBookmarksBar();
      if (libraryMode === "bookmarks" && !libraryPanel.hidden) void renderLibrary("bookmarks");
    }
  });

  function closeLibrary() {
    libraryPanel.hidden = true;
    scheduleNativeLayout();
  }

  async function renderLibrary(mode) {
    libraryMode = mode;
    const isHistory = mode === "history";
    libraryTitle.textContent = i18n.t(isHistory ? "Browsing history" : "Bookmarks");
    libraryTitleIcon.replaceChildren(icons.create(isHistory ? "clock" : "folder-open"));
    historyFooter.hidden = !isHistory;
    document.getElementById("history-tab").classList.toggle("is-active", isHistory);
    document.getElementById("bookmarks-tab").classList.toggle("is-active", !isHistory);
    libraryPanel.hidden = false;
    scheduleNativeLayout();
    libraryList.replaceChildren();

    const entries = await call(isHistory ? "browser_get_history" : "browser_get_bookmarks");
    if (!Array.isArray(entries)) return;
    if (entries.length === 0) {
      const empty = document.createElement("div");
      empty.className = "library-empty";
      empty.textContent = i18n.t(isHistory ? "Pages you visit will appear here" : "Your saved pages will appear here");
      libraryList.append(empty);
      return;
    }

    for (const entry of entries) {
      const row = document.createElement("div");
      row.className = "library-entry";
      const open = document.createElement("button");
      open.className = "entry-open";
      open.type = "button";
      const title = document.createElement("span");
      title.className = "entry-title";
      title.textContent = entry.title || entry.url;
      const subtitle = document.createElement("span");
      subtitle.className = "entry-url";
      subtitle.textContent = isHistory && entry.visitedAt
        ? `${new Date(entry.visitedAt * 1000).toLocaleString(i18n.locale())} · ${entry.url}`
        : entry.url;
      open.append(title, subtitle);
      open.addEventListener("click", () => {
        address.value = entry.url;
        closeLibrary();
        void call("browser_navigate", { address: entry.url });
      });
      row.append(open);

      if (!isHistory) {
        const remove = document.createElement("button");
        remove.className = "entry-remove";
        remove.type = "button";
        remove.append(icons.create("trash"));
        remove.setAttribute("aria-label", i18n.t("Remove {name}", { name: entry.title || entry.url }));
        remove.addEventListener("click", async () => {
          await call("browser_remove_bookmark", { url: entry.url });
          await refreshBookmarkState();
          void refreshBookmarksBar();
          void renderLibrary("bookmarks");
        });
        row.append(remove);
      }
      libraryList.append(row);
    }
  }

  document.getElementById("show-bookmarks").addEventListener("click", () => {
    if (libraryMode === "bookmarks" && !libraryPanel.hidden) closeLibrary();
    else void renderLibrary("bookmarks");
  });
  document.getElementById("show-history").addEventListener("click", () => {
    if (libraryMode === "history" && !libraryPanel.hidden) closeLibrary();
    else void renderLibrary("history");
  });
  document.getElementById("history-tab").addEventListener("click", () => void renderLibrary("history"));
  document.getElementById("bookmarks-tab").addEventListener("click", () => void renderLibrary("bookmarks"));
  document.getElementById("close-library").addEventListener("click", closeLibrary);
  document.getElementById("clear-history").addEventListener("click", async () => {
    await call("browser_clear_history");
    void renderLibrary("history");
  });

  function openSettings(section = "general") {
    settingsSection = section;
    if (currentTabAddress === "nova://settings") {
      return settingsView.open(section, () => currentTabAddress === "nova://settings").catch(showError);
    }
    return call("browser_new_tab_at", { address: "nova://settings" });
  }

  function setMenuOpen(open, restoreFocus = false) {
    menu.hidden = !open;
    menuButton.setAttribute("aria-expanded", String(open));
    if (open) {
      closeLibrary();
      for (const action of ["find", "zoom-in", "zoom-out", "zoom-reset"]) {
        menu.querySelector(`[data-menu="${action}"]`).disabled = !hasLivePage();
      }
      menu.querySelector("button:not(:disabled)").focus();
    } else if (restoreFocus) menuButton.focus();
    scheduleNativeLayout();
  }

  const menuActions = {
    "new-tab": () => call("browser_new_tab"),
    "new-window": () => call("browser_open_window"),
    reopen: () => call("browser_reopen_tab"),
    private: () => call("browser_open_private"),
    history: () => renderLibrary("history"),
    downloads: openDownloads,
    bookmarks: () => renderLibrary("bookmarks"),
    privacy: () => openSettings("privacy"),
    find: openFind,
    "zoom-in": () => zoomBy(25),
    "zoom-out": () => zoomBy(-25),
    "zoom-reset": () => setZoom(100),
    settings: () => openSettings(),
    exit: () => appWindow.close(),
  };
  menuButton.addEventListener("click", () => setMenuOpen(menu.hidden, true));
  menu.addEventListener("click", (event) => {
    const item = event.target.closest("[data-menu]");
    if (!item) return;
    setMenuOpen(false, true);
    void menuActions[item.dataset.menu]?.();
  });
  menu.addEventListener("keydown", (event) => {
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End', 'Tab'].includes(event.key)) return;
    if (event.key === "Tab") { setMenuOpen(false, true); return; }
    const items = [...menu.querySelectorAll("button:not([hidden]):not(:disabled)")];
    const current = items.indexOf(document.activeElement);
    const index = event.key === "Home" ? 0 : event.key === "End" ? items.length - 1
      : (current + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
    event.preventDefault();
    items[index]?.focus();
  });

  document.addEventListener("click", (event) => {
    if (!menu.hidden && !menu.contains(event.target) && !menuButton.contains(event.target)) setMenuOpen(false);
    if (!libraryPanel.hidden && !libraryPanel.contains(event.target)
        && !event.target.closest("#show-bookmarks, #show-history, #browser-menu")) closeLibrary();
  });

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      if (!menu.hidden) {
        event.preventDefault();
        setMenuOpen(false, true);
        return;
      }
      if (!findBar.hidden) {
        event.preventDefault();
        closeFind(true);
        return;
      }
      closeLibrary();
    }
  });

  document.getElementById("minimize").addEventListener("click", () => void appWindow.minimize());
  document.getElementById("maximize").addEventListener("click", () => void appWindow.toggleMaximize());
  document.getElementById("close").addEventListener("click", () => void appWindow.close());

  const titlebar = document.getElementById("titlebar");
  titlebar.addEventListener("mousedown", (event) => {
    if (event.button === 0 && !event.target.closest(".tab, #new-tab, .window-controls")) {
      void appWindow.startDragging();
    }
  });
  titlebar.addEventListener("dblclick", (event) => {
    if (!event.target.closest(".tab, #new-tab, .window-controls")) void appWindow.toggleMaximize();
  });

  // Existing tab and history data are rendered dynamically; rebuild only
  // those chrome elements when a saved or preview language changes.
  i18n.onChange(() => {
    if (lastTabs.length) renderTabs(lastTabs);
    refreshActiveTabChrome();
    setBookmarkIcon(bookmarkButton.classList.contains("is-bookmarked"));
    if (!libraryPanel.hidden) void renderLibrary(libraryMode);
    if (!bookmarksBar.hidden) void refreshBookmarksBar();
    if (statusBubble.classList.contains("is-visible")) i18n.apply();
  });

  document.getElementById("new-tab").addEventListener("click", () => {
    void call("browser_new_tab");
  });

  function pagePoint(event) {
    const rect = pageArea.getBoundingClientRect();
    return { x: (event.clientX - rect.left) / rect.width, y: (event.clientY - rect.top) / rect.height };
  }

  pageArea.addEventListener("click", (event) => {
    if (nativeServo) return; // Servo receives native mouse events.
    if (event.target.closest("button") || !hasLivePage()) return;
    pageArea.focus();
    void call(event.ctrlKey ? "browser_open_link_at" : "browser_click", pagePoint(event));
  });
  pageArea.addEventListener("auxclick", (event) => {
    if (nativeServo || event.button !== 1 || !hasLivePage()) return;
    event.preventDefault();
    void call("browser_open_link_at", pagePoint(event));
  });

  pageArea.addEventListener("wheel", (event) => {
    if (nativeServo) return;
    event.preventDefault();
    const rect = pageArea.getBoundingClientRect();
    void call("browser_scroll", {
      x: (event.clientX - rect.left) / rect.width,
      y: (event.clientY - rect.top) / rect.height,
      dx: event.deltaX,
      dy: event.deltaY,
    });
  }, { passive: false });

  pageArea.addEventListener("keydown", (event) => {
    if (nativeServo) return;
    if (event.ctrlKey || event.altKey || event.metaKey) return;
    let key = event.key;
    if (key === "Backspace") key = "__NOVA_BACKSPACE__";
    else if (key === "Delete") key = "__NOVA_DELETE__";
    else if (key === "Enter") key = "__NOVA_ENTER__";
    else if (key.length !== 1 && !(Array.from(key).length === 1 && key.codePointAt(0) > 0xffff)) return;
    else if (key.charCodeAt(0) < 32) return;
    event.preventDefault();
    void call("browser_type", { key });
  });

  window.addEventListener("keydown", (event) => {
    if (event.defaultPrevented || event.isComposing) return;
    const key = event.key.toLowerCase();
    if (event.altKey && key === "f") {
      event.preventDefault();
      setMenuOpen(menu.hidden, true);
    } else if (event.ctrlKey && key === "f" && hasLivePage()) {
      event.preventDefault();
      openFind();
    } else if (event.ctrlKey && key === "j") {
      event.preventDefault();
      openDownloads();
    } else if (event.ctrlKey && ["+", "=", "-", "0"].includes(key) && hasLivePage()) {
      event.preventDefault();
      if (key === "0") setZoom(100);
      else zoomBy(key === "-" ? -25 : 25);
    } else if (event.ctrlKey && event.shiftKey && key === "n") {
      event.preventDefault();
      void call("browser_open_private");
    } else if (event.ctrlKey && !event.shiftKey && key === "n" && !nativeServo
        && document.documentElement.dataset.privateMode !== "true") {
      event.preventDefault();
      void call("browser_open_window");
    } else if (event.ctrlKey && event.shiftKey && key === "t") {
      event.preventDefault();
      void call("browser_reopen_tab");
    } else if (event.ctrlKey && (event.key === "Tab" || key === "pageup" || key === "pagedown")) {
      event.preventDefault();
      if (lastTabs.length > 1) {
        const index = lastTabs.findIndex((tab) => tab.active);
        const backwards = event.shiftKey || key === "pageup";
        const next = (index + (backwards ? -1 : 1) + lastTabs.length) % lastTabs.length;
        void call("browser_activate_tab", { tabId: lastTabs[next].id });
      }
    } else if (event.ctrlKey && !event.shiftKey && /^[1-8]$/.test(key)) {
      const tab = lastTabs[Number(key) - 1];
      if (tab) {
        event.preventDefault();
        void call("browser_activate_tab", { tabId: tab.id });
      }
    } else if (event.altKey && key === "home") {
      event.preventDefault();
      void call("browser_navigate", { address: currentPreferences.homepage });
    } else if (event.ctrlKey && key === "t") {
      event.preventDefault();
      void call("browser_new_tab");
    } else if (event.ctrlKey && event.key.toLowerCase() === "w") {
      event.preventDefault();
      if (activeTabId) void call("browser_close_tab", { tabId: activeTabId });
    } else if (event.ctrlKey && event.key.toLowerCase() === "l") {
      event.preventDefault();
      address.focus();
      address.select();
    } else if (event.ctrlKey && event.key.toLowerCase() === "d") {
      event.preventDefault();
      bookmarkButton.click();
    } else if (event.ctrlKey && event.key.toLowerCase() === "h") {
      event.preventDefault();
      void renderLibrary("history");
    } else if (event.ctrlKey && event.key === ",") {
      event.preventDefault();
      void openSettings();
    } else if (event.ctrlKey && event.shiftKey && event.key.toLowerCase() === "b") {
      event.preventDefault();
      void renderLibrary("bookmarks");
    } else if ((event.ctrlKey && event.key.toLowerCase() === "r") || event.key === "F5") {
      event.preventDefault();
      if (!settingsView.isOpen()) void call("browser_reload");
    }
  });

  function hasLivePage() {
    return blockedPanel.hidden && /^https?:\/\//i.test(currentTabAddress);
  }

  const downloadUrl = document.getElementById("download-url");
  const downloadStatus = document.getElementById("download-status");
  const downloadStart = document.getElementById("download-start");
  function openDownloads() {
    if (downloadsDialog.open) return;
    closeLibrary();
    downloadsDialog.showModal();
    downloadUrl.focus();
    scheduleNativeLayout();
  }
  downloadsDialog.addEventListener("close", () => scheduleNativeLayout());
  document.getElementById("downloads-close").addEventListener("click", () => downloadsDialog.close());
  document.getElementById("download-form").addEventListener("submit", async (event) => {
    event.preventDefault();
    if (downloadStart.disabled) return;
    downloadStart.disabled = true;
    downloadStatus.textContent = i18n.t("Downloading…");
    try {
      const path = await invoke("browser_download", { address: downloadUrl.value });
      const entry = document.createElement("li");
      entry.textContent = path;
      const list = document.getElementById("download-list");
      list.prepend(entry);
      if (list.children.length > 25) list.lastElementChild.remove();
      downloadStatus.textContent = i18n.t("Download complete");
    } catch (error) {
      downloadStatus.textContent = String(error);
    } finally {
      downloadStart.disabled = false;
    }
  });

  function setZoom(value) {
    if (!hasLivePage() || value === currentZoom) return;
    void call("browser_zoom", { percent: value });
  }

  function zoomBy(step) { setZoom(Math.min(200, Math.max(75, currentZoom + step))); }

  function openFind() {
    if (!hasLivePage()) return;
    findBar.hidden = false;
    findInput.focus();
    findInput.select();
    void publishSize();
  }

  function closeFind(restoreFocus = false) {
    if (findBar.hidden) return;
    clearTimeout(findTimer);
    ++findRequest;
    findBar.hidden = true;
    findInput.value = findCount.textContent = "";
    if (restoreFocus) pageArea.focus();
    void publishSize();
  }

  function runFind() {
    clearTimeout(findTimer);
    const request = ++findRequest;
    if (!findInput.value || !hasLivePage()) {
      findCount.textContent = "";
      return;
    }
    void call("browser_find", { tab: activeTabId, request, query: findInput.value, index: findIndex });
  }
  findInput.addEventListener("input", () => {
    clearTimeout(findTimer);
    ++findRequest;
    findIndex = 0;
    findTimer = setTimeout(runFind, 110);
  });
  findBar.addEventListener("submit", (event) => { event.preventDefault(); ++findIndex; runFind(); });
  document.getElementById("find-previous").addEventListener("click", () => { --findIndex; runFind(); });
  document.getElementById("find-close").addEventListener("click", () => closeFind(true));

  function publishSize() {
    if (nativeServo) {
      scheduleNativeLayout();
      return Promise.resolve();
    }
    const rect = pageArea.getBoundingClientRect();
    const size = `${Math.round(rect.width)}x${Math.round(rect.height)}`;
    if (size === lastSize || rect.width < 1 || rect.height < 1) return Promise.resolve();
    lastSize = size;
    return call("browser_resize", { width: rect.width, height: rect.height });
  }

  new ResizeObserver(() => {
    void publishSize();
    scheduleNativeLayout();
  }).observe(pageArea);
  window.addEventListener("resize", () => {
    lastNativeLayout = "";
    scheduleNativeLayout(true);
  });

  async function connectEvents() {
    await Promise.all([
      listen("browser-status", ({ payload }) => {
        if (payload.address) {
          if (payload.address !== currentTabAddress) clearPermissionNotice();
          currentTabAddress = payload.address;
          if (!settingsView.isOpen() && document.activeElement !== address) address.value = payload.address;
          syncDocumentView();
        }
        if (!settingsView.isOpen()) void refreshBookmarkState();
        statusMessage.textContent = i18n.t(payload.message);
        statusBubble.classList.toggle("is-visible", payload.showStatus);
        loadingIndicator.classList.toggle("is-loading", payload.loading);
      }),
      listen("browser-permission-denied", ({ payload }) => {
        if (payload !== activeTabId || settingsView.isOpen() || !libraryPanel.hidden) return;
        if (!/^https?:\/\//i.test(currentTabAddress)) return;
        clearPermissionNotice();
        permissionBlocked.textContent = i18n.t("Permission blocked");
        permissionBlocked.title = i18n.t("Website permission requests are blocked in the current Servo preview.");
        permissionBlocked.hidden = false;
        permissionNoticeTimer = setTimeout(clearPermissionNotice, 5000);
      }),
      listen("browser-focus-address", () => {
        address.focus();
        address.select();
      }),
      listen("browser-history", ({ payload }) => {
        document.getElementById("back").disabled = !payload.canBack;
        document.getElementById("forward").disabled = !payload.canForward;
      }),
      listen("browser-find-result", ({ payload }) => {
        if (findBar.hidden || payload.tab !== activeTabId || payload.request !== findRequest) return;
        const [selected, total] = Array.isArray(payload.result) ? payload.result : [0, 0];
        findCount.textContent = `${selected} / ${total}`;
        if (selected) findIndex = selected - 1;
      }),
      listen("browser-find-shortcut", openFind),
      listen("browser-tabs", ({ payload }) => renderTabs(payload)),
      listen("browser-title", ({ payload }) => {
        currentTitle = payload || "Untitled page";
        refreshActiveTabChrome();
        if (libraryMode === "bookmarks" && !libraryPanel.hidden) void renderLibrary("bookmarks");
      }),
      listen("browser-search-blocked", ({ payload }) => {
        updateSearchBlock(payload);
      }),
      listen("browser-frame", ({ payload }) => {
        if (nativeServo) return;
        // A newly activated lazy tab has no frame until its page loads.
        // Clear the previous tab's image rather than showing stale content.
        if (payload && blockedPanel.hidden) {
          pageFrame.src = `data:image/png;base64,${payload}`;
          pageFrame.style.visibility = "visible";
        } else {
          pageFrame.removeAttribute("src");
          pageFrame.style.visibility = "hidden";
        }
      }),
    ]);
    // The backend advertises the actual renderer; no UI engine guessing.
    nativeServo = await invoke("browser_get_engine_mode") === "servo";
    const privateMode = await invoke("browser_is_private");
    document.documentElement.dataset.privateMode = String(privateMode);
    privateWindowButton.hidden = !nativeServo;
    menu.querySelector('[data-menu="private"]').hidden = false;
    menu.querySelector('[data-menu="new-window"]').hidden = nativeServo || privateMode;
    document.getElementById("private-window-label").hidden = !privateMode;
    document.getElementById("private-home-note").hidden = !privateMode;
    if (nativeServo) {
      pageFrame.removeAttribute("src");
      pageFrame.style.visibility = "hidden";
      document.documentElement.dataset.pageEngine = "servo";
      lastNativeLayout = "";
      scheduleNativeLayout(true);
    }
    await publishSize();
    const settings = await call("browser_get_settings");
    if (settings) settingsView.applySaved(settings);
    // Register listeners *before* the engine publishes restored tabs.
    // Startup is one-shot; the engine decides between restoring a session
    // and opening the configured homepage on the first launch.
    await call("browser_frontend_ready");
  }

  void connectEvents().catch(showError);
})();
