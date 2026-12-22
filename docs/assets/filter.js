(() => {
  function normalize(value) {
    return value.normalize("NFKD").replace(/\p{Mark}/gu, "").toLowerCase()
      .replace(/[^\p{Letter}\p{Number}]+/gu, " ").trim();
  }

  for (const root of document.querySelectorAll("[data-filter]")) {
    const form = root.querySelector(".filter-form");
    const query = form.elements.q;
    const workspace = form.elements.workspace;
    const clear = form.querySelector(".filter-clear");
    const status = form.querySelector(".filter-status");
    const empty = root.querySelector(".filter-empty");
    const workspaceNames = new Set(Array.from(workspace.options, option => option.value));
    const items = Array.from(root.querySelectorAll("[data-filter-item]"), element => ({
      element,
      search: normalize(`${element.dataset.search ?? ""} ${element.textContent}`),
      workspaces: (element.dataset.workspace ?? "").split(/\s+/),
    }));
    const groups = Array.from(root.querySelectorAll("[data-filter-group]"), element => ({
      element,
      items: Array.from(element.querySelectorAll("[data-filter-item]")),
    }));
    const groupTargets = new Map(groups.filter(group => group.element.id)
      .map(group => [`#${group.element.id}`, group.element]));
    const navigation = root.closest(".docs-layout") ?? root;
    const jumps = Array.from(navigation.querySelectorAll('.on-page a[href^="#"], .guide-jumps a[href^="#"]'))
      .filter(link => groupTargets.has(link.hash))
      .map(link => ({ element: link.closest("li") ?? link, group: groupTargets.get(link.hash) }));
    let editing = false;

    function update() {
      const terms = normalize(query.value).split(/\s+/).filter(Boolean);
      let visible = 0;
      for (const item of items) {
        const match = (!workspace.value || item.workspaces.includes(workspace.value)) &&
          terms.every(term => item.search.includes(term));
        item.element.hidden = !match;
        if (match) visible += 1;
      }
      for (const group of groups) {
        group.element.hidden = group.items.every(item => item.hidden);
      }
      for (const jump of jumps) jump.element.hidden = jump.group.hidden;
      root.dispatchEvent(new Event("filterchange", { bubbles: true }));
      clear.disabled = !query.value && !workspace.value;
      empty.hidden = visible !== 0;
      const count = `${visible.toLocaleString()} of ${items.length.toLocaleString()} ${status.dataset.noun}`;
      if (status.textContent !== count) status.textContent = count;
    }

    function readURL() {
      editing = false;
      const params = new URLSearchParams(window.location.search);
      query.value = params.get("q") ?? "";
      const selected = params.get("workspace") ?? "";
      workspace.value = workspaceNames.has(selected) ? selected : "";
      update();
    }

    function writeURL(replace = false) {
      const url = new URL(window.location.href);
      for (const [key, value] of [["q", query.value.trim()], ["workspace", workspace.value]]) {
        if (value) url.searchParams.set(key, value);
        else url.searchParams.delete(key);
      }
      if (url.href === window.location.href) return;
      if (replace) window.history.replaceState(null, "", url);
      else window.history.pushState(null, "", url);
    }

    function clearFilters() {
      query.value = "";
      workspace.value = "";
      editing = false;
      update();
      writeURL();
      query.focus();
    }

    query.addEventListener("input", () => {
      update();
      writeURL(editing);
      editing = true;
    });
    query.addEventListener("blur", () => { editing = false; });
    workspace.addEventListener("change", () => {
      update();
      writeURL();
    });
    clear.addEventListener("click", clearFilters);
    query.addEventListener("keydown", event => {
      if (event.key === "Escape" && !clear.disabled) {
        event.preventDefault();
        clearFilters();
      }
    });
    form.addEventListener("submit", event => {
      event.preventDefault();
      editing = false;
    });
    document.addEventListener("keydown", event => {
      const active = document.activeElement;
      if (event.key !== "/" || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey ||
          active?.isContentEditable || active?.closest("input, textarea, select, [role=textbox]")) return;
      event.preventDefault();
      query.focus();
    });
    window.addEventListener("popstate", readURL);
    form.hidden = false;
    readURL();
  }

  const commands = Array.from(document.querySelectorAll("details[data-command]"));
  if (commands.length) {
    // Fetch this workspace's public catalog only when someone asks for raw help.
    const download = document.querySelector("a[data-catalog]");
    let catalog;
    async function descriptions() {
      const response = await fetch(download.href);
      if (!response.ok) throw new Error("Catalog unavailable");
      const records = await response.json();
      return new Map(records.map(row => [row.verb, row.description]));
    }
    for (const command of commands) {
      const control = command.querySelector(".command-json");
      const text = control.querySelector("code");
      control.hidden = false;
      control.addEventListener("toggle", async () => {
        if (!control.open || control.dataset.loaded) return;
        text.textContent = "Loading…";
        try {
          catalog ??= descriptions();
          const description = (await catalog).get(command.id);
          if (!description) throw new Error("Unknown verb");
          text.textContent = JSON.stringify(description, null, 2);
          control.dataset.loaded = "true";
        } catch {
          catalog = undefined;
          text.textContent = "Could not load the catalog. Use the CLI help command above.";
        }
      });
    }

    function revealCommand() {
      let id;
      try {
        id = decodeURIComponent(window.location.hash.slice(1));
      } catch {
        return;
      }
      const command = document.getElementById(id);
      if (!command?.matches("details[data-command]")) return;
      command.open = true;
      command.querySelector("summary").focus({ preventScroll: true });
      command.scrollIntoView({ block: "start" });
    }

    let closed;
    window.addEventListener("beforeprint", () => {
      if (closed) return;
      closed = commands.filter(command => !command.open);
      for (const command of closed) command.open = true;
    });
    window.addEventListener("afterprint", () => {
      if (!closed) return;
      for (const command of closed) command.open = false;
      closed = undefined;
    });
    window.addEventListener("hashchange", revealCommand);
    // Initial fragment navigation can move focus after deferred scripts run.
    if (document.readyState === "complete") revealCommand();
    else window.addEventListener("load", () => requestAnimationFrame(revealCommand), { once: true });
  }
})();
