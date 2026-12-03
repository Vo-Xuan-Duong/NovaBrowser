/* NovaBrowser's native Settings page; intentionally offline and framework-free. */
(() => {
  "use strict";

  function create({ invoke, listen, onOpen, onClose, onRoute, onSaved, onRequestClose, getConsoleTab }) {
    const i18n = window.NovaI18n;
    const page = document.getElementById("settings-page");
    const form = document.getElementById("settings-form");
    const themeChoices = [...page.querySelectorAll('input[name="appearance"]')];
    const homepage = document.getElementById("homepage-setting");
    const startup = document.getElementById("startup-setting");
    const newTab = document.getElementById("new-tab-setting");
    const searchEngine = document.getElementById("search-engine-setting");
    const saveHistory = document.getElementById("save-history-setting");
    const showHome = document.getElementById("show-home-setting");
    const showBookmarks = document.getElementById("show-bookmarks-setting");
    const memorySaver = document.getElementById("memory-saver-setting");
    const sleepMinutes = document.getElementById("sleep-minutes-setting");
    const sleepExclusions = document.getElementById("sleep-exclusions-setting");
    const blockTrackers = document.getElementById("block-trackers-setting");
    const blockedDomains = document.getElementById("blocked-domains-setting");
    const language = document.getElementById("language-setting");
    const error = document.getElementById("settings-error");
    const feedback = document.getElementById("settings-feedback");
    const saveButton = document.getElementById("save-settings");
    const resetButton = document.getElementById("reset-settings");
    const clearHistory = document.getElementById("settings-clear-history");
    const clearBookmarks = document.getElementById("settings-clear-bookmarks");
    const historyMessage = document.getElementById("settings-history-message");
    const consoleTarget = document.getElementById("developer-console-target");
    const consoleStatus = document.getElementById("developer-console-status");
    const consoleOutput = document.getElementById("developer-console-output");
    const consoleMessage = document.getElementById("developer-console-message");
    const consoleLevel = document.getElementById("developer-console-level");
    const consoleStart = document.getElementById("developer-console-start");
    const consoleStop = document.getElementById("developer-console-stop");
    const consoleRefresh = document.getElementById("developer-console-refresh");
    const consoleClear = document.getElementById("developer-console-clear");
    let consoleSupported = false;
    let consoleBusy = false;
    let consoleEnabled = false;
    let consoleEntries = [];
    let consoleSequence = 0;
    let consoleGeneration = 0;
    const siteGroup = document.getElementById("site-data-group");
    const siteList = document.getElementById("site-data-list");
    const siteMessage = document.getElementById("site-data-message");
    const sitePagination = document.getElementById("site-data-pagination");
    const siteCount = document.getElementById("site-data-count");
    const sitePrev = document.getElementById("site-data-prev");
    const siteNext = document.getElementById("site-data-next");
    let siteOffset = 0;
    let siteTotal = 0;
    let siteBusy = false;
    let siteSupported = false;
    let siteRequestSequence = 0;
    const sitePageSize = 100;
    const sectionLabel = document.getElementById("settings-section-label");
    const engineValue = document.getElementById("settings-engine-value");
    const engineDescription = document.getElementById("settings-engine-description");
    const engineStatus = document.getElementById("settings-engine-status");
    const searchInput = document.getElementById("settings-search");
    const searchSummary = document.getElementById("settings-search-summary");
    const content = document.getElementById("settings-content");
    const navigation = [...page.querySelectorAll("[data-settings-section]")];
    const sections = [...page.querySelectorAll("[data-settings-panel]")];
    const systemTheme = window.matchMedia("(prefers-color-scheme: dark)");
    const labels = {
      general: "Startup", appearance: "Appearance", language: "Language & region",
      search: "Search engine", tabs: "Tabs",
      performance: "Performance", privacy: "Privacy & data", developer: "Developer tools", about: "About NovaBrowser",
    };
    let persisted = null;
    let pending = false;
    let section = "general";
    let previewTheme = "light";

    function selectedTheme() {
      return themeChoices.find((choice) => choice.checked)?.value || "light";
    }

    function applyTheme(value) {
      previewTheme = value;
      const actual = value === "system"
        ? (systemTheme.matches ? "dark" : "light")
        : value;
      document.documentElement.dataset.theme = actual === "dark" ? "dark" : "light";
    }

    systemTheme.addEventListener("change", () => {
      if (previewTheme === "system") applyTheme("system");
    });

    function readState() {
      return {
        theme: selectedTheme(),
        homepage: homepage.value.trim(),
        startup: startup.value,
        newTab: newTab.value,
        searchEngine: searchEngine.value,
        saveHistory: saveHistory.checked,
        showHomeButton: showHome.checked,
        showBookmarksBar: showBookmarks.checked,
        language: language.value,
        memorySaver: memorySaver.checked,
        sleepMinutes: Number(sleepMinutes.value),
        sleepExclusions: sleepExclusions.value.trim(),
        blockTrackers: blockTrackers.checked,
        blockedDomains: blockedDomains.value.trim(),
      };
    }

    function isDirty() {
      if (!persisted) return false;
      return Object.entries(readState()).some(([key, value]) => value !== persisted[key]);
    }

    function updateSaveState() {
      saveButton.disabled = pending || !isDirty();
      resetButton.disabled = pending || !isDirty();
    }

    function updateSearchExample() {
      const names = { google: "Google Search", bing: "Bing Search", duckduckgo: "DuckDuckGo" };
      document.getElementById("settings-search-example").textContent = i18n.t(names[searchEngine.value] || "Google Search");
    }

    function fill(settings) {
      const target = settings.theme || "light";
      const radio = themeChoices.find((choice) => choice.value === target) || themeChoices[1];
      for (const choice of themeChoices) choice.checked = choice === radio;
      homepage.value = settings.homepage || "nova://home";
      startup.value = settings.startup || "restore";
      newTab.value = settings.newTab || "nova";
      searchEngine.value = settings.searchEngine || "duckduckgo";
      saveHistory.checked = settings.saveHistory !== false;
      showHome.checked = settings.showHomeButton === true;
      showBookmarks.checked = settings.showBookmarksBar === true;
      language.value = ["system", "en", "vi"].includes(settings.language) ? settings.language : "system";
      memorySaver.checked = settings.memorySaver === true;
      const minutes = settings.sleepMinutes || 30;
      if (![...sleepMinutes.options].some(option => Number(option.value) === minutes)) sleepMinutes.add(new Option(String(minutes), String(minutes)));
      sleepMinutes.value = String(minutes);
      sleepExclusions.value = settings.sleepExclusions || "";
      blockTrackers.checked = settings.blockTrackers === true;
      blockedDomains.value = settings.blockedDomains || "";
      i18n.setLanguage(language.value);
      homepage.removeAttribute("aria-invalid");
      error.hidden = true;
      error.textContent = "";
      feedback.textContent = "";
      historyMessage.textContent = "";
      applyTheme(selectedTheme());
      updateSearchExample();
      updateSaveState();
    }

    function selectSection(name, { clearSearch = false } = {}) {
      const previousSection = section;
      section = Object.hasOwn(labels, name) ? name : "general";
      if (previousSection === "developer" && section !== "developer") resetConsolePanel();
      if (clearSearch) {
        searchInput.value = "";
        filterNavigation();
      }
      for (const button of navigation) {
        const active = button.dataset.settingsSection === section;
        button.classList.toggle("is-active", active);
        if (active) button.setAttribute("aria-current", "page");
        else button.removeAttribute("aria-current");
      }
      for (const panel of sections) panel.hidden = panel.dataset.settingsPanel !== section;
      sectionLabel.textContent = i18n.t(labels[section]);
      content.scrollTop = 0;
      if (!page.hidden) onRoute(section);
      if (section === "developer" && !page.hidden) void runConsole("list");
    }

    function filterNavigation() {
      const query = searchInput.value.toLocaleLowerCase().trim();
      let matches = 0;
      let first = null;
      for (const button of navigation) {
        const name = button.dataset.settingsSection;
        const panel = sections.find((candidate) => candidate.dataset.settingsPanel === name);
        const haystack = (labels[name] + " " + i18n.t(labels[name]) + " " + (panel?.textContent || "")).toLocaleLowerCase();
        const match = !query || haystack.includes(query);
        button.hidden = !match;
        if (match) {
          matches += 1;
          if (!first) first = name;
        }
      }
      searchSummary.textContent = !query ? "" : matches
        ? matches === 1 ? i18n.t("1 matching section") : i18n.t("{count} matching sections", { count: matches })
        : i18n.t("No matching settings");
      if (query && first && navigation.find((button) => button.dataset.settingsSection === section)?.hidden) {
        selectSection(first);
      }
    }

    let openGeneration = 0;
    async function open(name = "general", isCurrent) {
      if (!page.hidden) {
        selectSection(name, { clearSearch: true });
        return;
      }
      const generation = ++openGeneration;
      const [fresh, engine] = await Promise.all([
        invoke("browser_get_settings"),
        invoke("browser_get_engine_info").catch(() => null),
      ]);
      if (generation !== openGeneration || !isCurrent()) return;
      persisted = { ...fresh };
      fill(persisted);
      const privateMode = document.documentElement.dataset.privateMode === "true";
      saveHistory.disabled = privateMode;
      startup.disabled = privateMode;
      const isServo = engine?.mode === "servo";
      consoleSupported = isServo && engine?.running === true;
      resetConsolePanel();
      siteSupported = isServo && engine?.running === true;
      siteGroup.hidden = !isServo;
      siteList.hidden = true;
      siteList.replaceChildren();
      sitePagination.hidden = true;
      siteMessage.textContent = "";
      updateSiteButtons();
      engineValue.textContent = isServo ? "Servo 0.8 (experimental)"
        : engine?.mode === "obscura" ? "Obscura / V8" : "Unknown";
      engineDescription.textContent = isServo
        ? "Servo runs websites in a separate rendering process."
        : "Experimental Rust rendering and JavaScript engine";
      engineStatus.textContent = engine?.running ? "Active" : "Stopped";
      i18n.apply(engineValue.closest('[data-settings-panel="about"]'));
      searchInput.value = "";
      filterNavigation();
      page.hidden = false;
      onOpen();
      selectSection(name);
    }

    function close() {
      ++openGeneration;
      if (page.hidden) return;
      if (persisted) {
        applyTheme(persisted.theme);
        i18n.setLanguage(persisted.language || "system");
      }
      resetConsolePanel();
      page.hidden = true;
      feedback.textContent = "";
      error.hidden = true;
      searchInput.value = "";
      onClose();
    }

    function showError(message, invalidHomepage = false) {
      error.textContent = String(message);
      error.hidden = false;
      feedback.textContent = "";
      if (invalidHomepage) {
        homepage.setAttribute("aria-invalid", "true");
        selectSection("general", { clearSearch: true });
        homepage.focus();
      }
    }

    for (const button of navigation) {
      button.addEventListener("click", () => selectSection(button.dataset.settingsSection, { clearSearch: true }));
    }
    searchInput.addEventListener("input", filterNavigation);
    searchInput.addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        const first = navigation.find((button) => !button.hidden);
        if (first) {
          event.preventDefault();
          selectSection(first.dataset.settingsSection, { clearSearch: true });
          first.focus();
        }
      }
    });
    document.getElementById("close-settings").addEventListener("click", onRequestClose);
    resetButton.addEventListener("click", () => {
      if (!persisted || pending) return;
      fill(persisted);
      feedback.textContent = i18n.t("Changes discarded.");
    });

    function onChange() {
      error.hidden = true;
      feedback.textContent = "";
      updateSaveState();
    }
    for (const choice of themeChoices) {
      choice.addEventListener("change", () => {
        applyTheme(selectedTheme());
        onChange();
      });
    }
    for (const control of [homepage, startup, newTab, searchEngine, saveHistory, showHome, showBookmarks, memorySaver, sleepMinutes, sleepExclusions, blockTrackers, blockedDomains]) {
      control.addEventListener("change", onChange);
    }
    sleepExclusions.addEventListener("input", onChange);
    blockedDomains.addEventListener("input", onChange);
    homepage.addEventListener("input", () => {
      homepage.removeAttribute("aria-invalid");
      onChange();
    });
    searchEngine.addEventListener("change", updateSearchExample);
    language.addEventListener("change", () => {
      i18n.setLanguage(language.value);
      sectionLabel.textContent = i18n.t(labels[section]);
      updateSearchExample();
      filterNavigation();
      onChange();
    });


    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      if (pending || !persisted || !isDirty()) return;
      const next = readState();
      if (!next.homepage) { showError(i18n.t("Enter a homepage URL or search query."), true); return; }
      if (new TextEncoder().encode(next.homepage).length > 4096) {
        showError(i18n.t("Homepage is too long (maximum 4,096 bytes)."), true);
        return;
      }
      pending = true;
      updateSaveState();
      error.hidden = true;
      feedback.textContent = "";
      try {
        const saved = await invoke("browser_save_settings", next);
        persisted = { ...saved };
        fill(persisted);
        onSaved(persisted);
        feedback.textContent = i18n.t("Changes saved.");
      } catch (cause) {
        const message = String(cause);
        showError(i18n.t("Unable to save settings: {error}", { error: message }),
          /home|address|url|http/i.test(message));
      } finally {
        pending = false;
        updateSaveState();
      }
    });

    async function clearItems(kind) {
      if (pending || page.hidden) return;
      const isBookmarks = kind === "bookmarks";
      const label = isBookmarks ? i18n.t("bookmarks") : i18n.t("browsing history");
      const confirmText = isBookmarks
        ? i18n.t("Permanently clear all bookmarks from this browser?")
        : i18n.t("Permanently clear all browsing history from this browser?");
      if (!window.confirm(confirmText)) return;
      const button = isBookmarks ? clearBookmarks : clearHistory;
      button.disabled = true;
      historyMessage.textContent = "";
      try {
        await invoke(isBookmarks ? "browser_clear_bookmarks" : "browser_clear_history");
        historyMessage.textContent = i18n.t(isBookmarks ? "Bookmarks cleared." : "Browsing history cleared.");
        onSaved(persisted);
      } catch (cause) {
        historyMessage.textContent = i18n.t("Unable to clear {item}: {error}", { item: label, error: String(cause) });
      } finally {
        button.disabled = false;
      }
    }

    function updateConsoleButtons() {
      const unavailable = consoleBusy || !consoleSupported || !getConsoleTab()?.id;
      consoleStart.disabled = unavailable || consoleEnabled;
      consoleStop.disabled = unavailable || !consoleEnabled;
      consoleClear.disabled = unavailable;
      consoleRefresh.disabled = unavailable;
    }

    function resetConsolePanel() {
      consoleGeneration++;
      consoleEntries = [];
      consoleEnabled = false;
      consoleOutput.replaceChildren();
      consoleMessage.textContent = "";
      consoleStatus.textContent = i18n.t("Capture is off.");
      consoleTarget.textContent = getConsoleTab()?.address || i18n.t("No live website");
      updateConsoleButtons();
    }

    function renderConsole() {
      consoleOutput.replaceChildren();
      const level = consoleLevel.value;
      for (const entry of consoleEntries) {
        if (level !== "all" && entry.level !== level) continue;
        const row = document.createElement("div");
        row.className = "developer-console-row";
        row.dataset.level = entry.level;
        const badge = document.createElement("span");
        badge.className = "developer-console-level";
        badge.textContent = entry.level;
        const message = document.createElement("span");
        message.textContent = entry.message;
        row.append(badge, message);
        consoleOutput.append(row);
      }
      if (!consoleOutput.children.length) {
        const empty = document.createElement("p");
        empty.textContent = i18n.t("No matching console messages.");
        consoleOutput.append(empty);
      }
    }

    async function runConsole(action) {
      const tab = getConsoleTab();
      if (page.hidden || section !== "developer" || consoleBusy) return;
      consoleTarget.textContent = tab?.address || i18n.t("No live website");
      if (!consoleSupported || !tab?.id) {
        consoleMessage.textContent = i18n.t("Developer console requires a live Servo website.");
        updateConsoleButtons();
        return;
      }
      const generation = consoleGeneration;
      const requestId = "console-" + Date.now() + "-" + (++consoleSequence);
      let unsubscribe, timer;
      consoleBusy = true;
      updateConsoleButtons();
      try {
        let resolveResponse, rejectResponse;
        const response = new Promise((resolve, reject) => {
          resolveResponse = resolve;
          rejectResponse = reject;
        });
        unsubscribe = await listen("browser-console-result", ({ payload }) => {
          if (payload?.request_id !== requestId || payload.tab !== tab.id || payload.action !== action) return;
          if (payload.result?.ok === true) resolveResponse(payload.result);
          else rejectResponse(new Error(payload.result?.error || "Console request failed"));
        });
        timer = setTimeout(() => rejectResponse(new Error(i18n.t("Console request timed out."))), 10000);
        const [, result] = await Promise.all([
          invoke("browser_console", { requestId, tab: tab.id, action }), response,
        ]);
        if (generation !== consoleGeneration || page.hidden || section !== "developer" || getConsoleTab()?.id !== tab.id) return;
        consoleEnabled = result.enabled === true;
        consoleEntries = Array.isArray(result.entries) ? result.entries.slice(-60).filter(entry =>
          typeof entry?.message === "string" && ["log","debug","info","warn","error","trace","dir","table"].includes(entry.level)) : [];
        consoleStatus.textContent = i18n.t(consoleEnabled ? "Capture is on." : "Capture is off.");
        consoleMessage.textContent = result.dropped > 0 ? i18n.t("{count} older messages discarded.", { count: result.dropped }) : "";
        renderConsole();
      } catch (cause) {
        if (generation === consoleGeneration) consoleMessage.textContent = i18n.t("Console request failed: {error}", { error: String(cause) });
      } finally {
        clearTimeout(timer);
        if (unsubscribe) unsubscribe();
        consoleBusy = false;
        updateConsoleButtons();
      }
    }

    consoleStart.addEventListener("click", () => void runConsole("start"));
    consoleStop.addEventListener("click", () => void runConsole("stop"));
    consoleRefresh.addEventListener("click", () => void runConsole("list"));
    consoleClear.addEventListener("click", () => void runConsole("clear"));
    consoleLevel.addEventListener("change", renderConsole);

    function updateSiteButtons() {
      for (const button of siteGroup.querySelectorAll("button")) {
        button.disabled = siteBusy || !siteSupported;
      }
      sitePrev.disabled ||= siteOffset === 0;
      siteNext.disabled ||= siteOffset + sitePageSize >= siteTotal;
    }

    async function requestSiteData(action, site = null, offset = 0) {
      const requestId = "site-" + Date.now() + "-" + (++siteRequestSequence);
      let unsubscribe;
      let timer;
      try {
        let resolveResponse, rejectResponse;
        const response = new Promise((resolve, reject) => {
          resolveResponse = resolve;
          rejectResponse = reject;
        });
        unsubscribe = await listen("browser-site-data-result", ({ payload }) => {
          if (payload?.request_id !== requestId || payload.action !== action) return;
          if (payload.result?.ok === true) resolveResponse(payload.result);
          else rejectResponse(new Error(payload.result?.error || "Site data operation failed"));
        });
        timer = setTimeout(() => rejectResponse(new Error(i18n.t("Site data request timed out."))), 15000);
        const [, result] = await Promise.all([
          invoke("browser_site_data", { requestId, action, site, offset }),
          response,
        ]);
        return result;
      } finally {
        clearTimeout(timer);
        if (unsubscribe) unsubscribe();
      }
    }

    async function renderSiteData(offset = 0) {
      const result = await requestSiteData("list", null, offset);
      if (!Array.isArray(result.entries) || !Number.isSafeInteger(result.total) || result.total < 0) {
        throw new Error("Invalid site data response");
      }
      if (offset > 0 && offset >= result.total) {
        return renderSiteData(Math.max(0, Math.floor((result.total - 1) / sitePageSize) * sitePageSize));
      }
      siteOffset = offset;
      siteTotal = result.total;
      siteList.replaceChildren();
      for (const entry of result.entries.slice(0, sitePageSize)) {
        if (typeof entry.name !== "string" || !entry.name) continue;
        const row = document.createElement("div");
        row.className = "preferences-row";
        const details = document.createElement("span");
        details.className = "preferences-row-text";
        const title = document.createElement("strong");
        title.textContent = entry.name;
        const storage = document.createElement("small");
        storage.textContent = [
          entry.cookies && i18n.t("Cookies"), entry.local && i18n.t("Local storage"),
          entry.session && i18n.t("Session storage"),
        ].filter(Boolean).join(" · ");
        details.append(title, storage);
        const button = document.createElement("button");
        button.type = "button";
        button.className = "preferences-danger-action";
        button.textContent = i18n.t("Remove data");
        button.addEventListener("click", () => void runSiteAction("clear_site", entry.name, siteOffset));
        row.append(details, button);
        siteList.append(row);
      }
      if (!siteList.children.length) {
        const empty = document.createElement("p");
        empty.className = "site-data-empty";
        empty.textContent = i18n.t("No stored website data found.");
        siteList.append(empty);
      }
      siteList.hidden = false;
      sitePagination.hidden = siteTotal <= sitePageSize;
      siteCount.textContent = i18n.t("{start}–{end} of {total} sites", {
        start: siteTotal ? siteOffset + 1 : 0,
        end: Math.min(siteOffset + sitePageSize, siteTotal), total: siteTotal,
      });
    }

    async function runSiteAction(action, site = null, offset = 0) {
      if (siteBusy || !siteSupported || page.hidden) return;
      const confirmations = {
        clear_site: i18n.t("Remove cookies and web storage for {site}? This may sign you out.", { site }),
        clear_cookies: i18n.t("Clear all cookies? This may sign you out of websites."),
        clear_session_cookies: i18n.t("Clear all session cookies?"),
        clear_cache: i18n.t("Clear the HTTP cache?"),
      };
      if (action !== "list" && !window.confirm(confirmations[action])) return;
      siteBusy = true;
      updateSiteButtons();
      siteMessage.textContent = i18n.t("Working with website data…");
      try {
        if (action === "list") {
          await renderSiteData(offset);
          siteMessage.textContent = "";
        } else {
          await requestSiteData(action, site);
          siteMessage.textContent = i18n.t("Website data operation completed.");
          if (!siteList.hidden) {
            try { await renderSiteData(offset); }
            catch (_) { siteList.hidden = true; sitePagination.hidden = true; }
          }
        }
      } catch (cause) {
        siteMessage.textContent = i18n.t("Website data operation failed: {error}", { error: String(cause) });
      } finally {
        siteBusy = false;
        updateSiteButtons();
      }
    }

    document.getElementById("site-data-refresh").addEventListener("click", () => void runSiteAction("list"));
    sitePrev.addEventListener("click", () => void runSiteAction("list", null, Math.max(0, siteOffset - sitePageSize)));
    siteNext.addEventListener("click", () => void runSiteAction("list", null, siteOffset + sitePageSize));
    for (const [id, action] of [
      ["site-data-clear-cookies", "clear_cookies"],
      ["site-data-clear-session", "clear_session_cookies"],
      ["site-data-clear-cache", "clear_cache"],
    ]) {
      document.getElementById(id).addEventListener("click", () => void runSiteAction(action));
    }

    clearHistory.addEventListener("click", () => void clearItems("history"));
    clearBookmarks.addEventListener("click", () => void clearItems("bookmarks"));

    return Object.freeze({
      open, close, isOpen: () => !page.hidden,
      applySaved(settings) {
        persisted = { ...settings };
        if (page.hidden) {
          applyTheme(settings.theme || "light");
          i18n.setLanguage(settings.language || "system");
        }
        onSaved(persisted);
      },
    });
  }

  window.NovaSettings = Object.freeze({ create });
})();
