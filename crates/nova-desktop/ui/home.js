/* Internal Home and new-tab page. */
(() => {
  "use strict";

  function create({ invoke, i18n, onSearch, onNavigate, onCustomize, onError }) {
    const page = document.getElementById("home-page");
    const form = document.getElementById("home-search-form");
    const search = document.getElementById("home-search-input");
    const provider = document.getElementById("home-search-provider");
    const list = document.getElementById("home-shortcuts-list");
    const add = document.getElementById("home-add-shortcut");
    const dialog = document.getElementById("home-shortcut-dialog");
    const name = document.getElementById("home-shortcut-name");
    const address = document.getElementById("home-shortcut-address");
    const error = document.getElementById("home-shortcut-error");
    const remove = document.getElementById("home-delete-shortcut");
    const save = document.getElementById("home-save-shortcut");
    let shortcuts = [];
    let editing = -1;
    let saving = false;
    let generation = 0;

    function edit(index) {
      if (saving) return;
      editing = index;
      const item = shortcuts[index];
      name.value = item?.title || "";
      address.value = item?.url || "";
      remove.hidden = !item;
      error.hidden = true;
      dialog.showModal();
      name.focus();
    }

    function render() {
      list.replaceChildren(...shortcuts.map((item, index) => {
        const row = document.createElement("div");
        row.className = "home-shortcut-item";
        const link = document.createElement("button");
        link.type = "button";
        link.className = "home-shortcut";
        link.title = item.url;
        const icon = document.createElement("span");
        icon.className = "home-shortcut-avatar";
        icon.textContent = Array.from(item.title)[0]?.toLocaleUpperCase() || "";
        const label = document.createElement("span");
        label.className = "home-shortcut-name";
        label.textContent = item.title;
        link.append(icon, label);
        link.addEventListener("click", () => onNavigate(item.url));
        const more = document.createElement("button");
        more.type = "button";
        more.className = "home-shortcut-edit";
        more.setAttribute("aria-label", i18n.t("Edit shortcut") + " " + item.title);
        more.append(window.NovaIcons.create("ellipsis"));
        more.addEventListener("click", () => edit(index));
        row.append(link, more);
        return row;
      }));
      add.disabled = shortcuts.length >= 8;
    }

    async function persist(next) {
      saving = save.disabled = remove.disabled = true;
      error.hidden = true;
      try {
        await invoke("browser_save_home_shortcuts", { shortcuts: next });
        shortcuts = next;
        dialog.close();
        render();
        if (!page.hidden) add.focus();
      } catch (cause) {
        error.textContent = i18n.t(String(cause));
        error.hidden = false;
      } finally {
        saving = save.disabled = remove.disabled = false;
      }
    }

    document.getElementById("home-shortcut-form").addEventListener("submit", (event) => {
      event.preventDefault();
      if (saving) return;
      try {
        const raw = address.value.trim();
        const url = new URL(raw.includes("://") ? raw : "https://" + raw);
        if (!["http:", "https:"].includes(url.protocol) || url.username || url.password || !name.value.trim()) {
          throw new Error();
        }
        const next = [...shortcuts];
        next[editing < 0 ? next.length : editing] = { title: name.value.trim(), url: url.href };
        void persist(next);
      } catch {
        error.textContent = i18n.t("Enter a name and an HTTP or HTTPS address.");
        error.hidden = false;
      }
    });
    remove.addEventListener("click", () => {
      if (!saving) void persist(shortcuts.filter((_, index) => index !== editing));
    });
    add.addEventListener("click", () => edit(-1));
    document.getElementById("home-cancel-shortcut").addEventListener("click", () => dialog.close());
    document.getElementById("home-customize").addEventListener("click", onCustomize);
    form.addEventListener("submit", (event) => {
      event.preventDefault();
      const query = search.value.trim();
      if (query) onSearch(query, provider.value);
    });

    async function show() {
      if (!page.hidden) return;
      page.hidden = false;
      const request = ++generation;
      try {
        const items = await invoke("browser_get_home_shortcuts");
        if (request !== generation) return;
        shortcuts = items;
        render();
      } catch (cause) {
        if (request === generation) onError(cause);
      }
    }

    i18n.onChange(render);
    return Object.freeze({
      show,
      hide() {
        ++generation;
        if (dialog.open) dialog.close();
        page.hidden = true;
      },
      refresh: render,
      isOpen: () => !page.hidden,
      focusSearch: () => search.focus(),
      setPreferences(settings) { provider.value = settings?.searchEngine || "duckduckgo"; },
    });
  }

  window.NovaHome = Object.freeze({ create });
})();
