const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const state = {
  view: "discover",
  source: "all",
  layout: localStorage.getItem("nixshelf.layout") || "grid",
  category: "all",
  busy: false,
  searchTimer: null,
  lastQuery: "",
  discoverCategories: [],
  searchResults: [],
  installedData: null,
  activeItem: null,
  packs: [],
  activePack: null,
  packSelected: new Set(),
  packAdvExpanded: new Set(),
  eacStatus: null,
  protonStatus: null,
  guidedOpen: false,
};

const $ = (id) => document.getElementById(id);

function escapeHtml(str) {
  return String(str ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function toast(msg, kind = "ok") {
  const el = document.createElement("div");
  el.className = `toast ${kind}`;
  el.textContent = msg;
  $("toast-container").appendChild(el);
  setTimeout(() => el.remove(), 3800);
}

function setDrawerOpen(open) {
  const drawer = $("log-drawer");
  drawer.classList.toggle("collapsed", !open);
  $("drawer-toggle").textContent = open ? "▼" : "▲";
}

function appendLog(line, stream = "stdout") {
  const body = $("drawer-body");
  const span = document.createElement("div");
  if (stream === "cmd") span.className = "log-cmd";
  else if (stream === "stderr") span.className = "log-err";
  span.textContent = line;
  body.appendChild(span);
  body.scrollTop = body.scrollHeight;
}

function setTaskStatus({ running, title, success, message }) {
  state.busy = running;
  const sDot = $("sidebar-status-dot");
  const dDot = $("drawer-status-dot");
  const cls = running ? "running" : success === true ? "ok" : success === false ? "err" : "idle";
  sDot.className = `status-dot ${cls}`;
  dDot.className = `status-dot ${cls}`;
  $("sidebar-status-text").textContent = running ? title : message || "Console idle";
  $("drawer-title").textContent = running ? title : `${title}${message ? " — " + message : ""}`;
  if (running) setDrawerOpen(true);
}

function switchView(view) {
  state.view = view;
  document.querySelectorAll(".nav-item").forEach((b) => {
    const active = view === "search" ? b.dataset.view === "discover" : b.dataset.view === view;
    b.classList.toggle("active", active);
  });
  document.querySelectorAll(".view").forEach((s) => {
    s.classList.toggle("active", s.id === `view-${view}`);
  });
  if (view === "installed") loadInstalled();
  if (view === "packs") loadPacks();
  if (view === "system") loadSystemInfo();
}

function iconMarkup(item) {
  const letter = (item.name || item.id || "?").slice(0, 1).toUpperCase();
  if (item.icon) {
    return `<img src="${escapeHtml(item.icon)}" data-fallback="${escapeHtml(letter)}" alt="" loading="lazy" />`;
  }
  return `<span>${escapeHtml(letter)}</span>`;
}

function wireIconFallback(root) {
  root.querySelectorAll("img[data-fallback]").forEach((img) => {
    img.addEventListener("error", () => {
      const span = document.createElement("span");
      span.textContent = img.dataset.fallback || "?";
      img.replaceWith(span);
    });
  });
}

function actionMarkup(item) {
  if (item.installed && item.removable) {
    return `<button class="btn btn-danger btn-sm" data-act="remove">Remove</button>`;
  }
  if (item.installed) {
    return `<span class="badge badge-muted">Config</span>`;
  }
  return `<button class="btn btn-primary btn-sm" data-act="install">Install</button>`;
}

function makeCard(item) {
  const card = document.createElement("div");
  card.className = "card";
  const srcBadge =
    item.source === "nix"
      ? `<span class="badge badge-nix">Nix</span>`
      : `<span class="badge badge-flatpak">Flathub</span>`;
  const instBadge = item.installed ? `<span class="badge badge-ok">Installed</span>` : "";

  card.innerHTML = `
    <div class="card-top">
      <div class="app-icon">${iconMarkup(item)}</div>
      <div class="card-info">
        <div class="card-title">${escapeHtml(item.name)}</div>
        <div class="card-id">${escapeHtml(item.id)}</div>
      </div>
    </div>
    <div class="card-summary">${escapeHtml(item.summary || "No description")}</div>
    <div class="card-foot">
      <div class="badges">${srcBadge}${instBadge}</div>
      <div>${actionMarkup(item)}</div>
    </div>
  `;

  attachItemEvents(card, item);
  return card;
}

function makeListRow(item) {
  const row = document.createElement("div");
  row.className = "list-row";
  const srcBadge =
    item.source === "nix"
      ? `<span class="badge badge-nix">Nix</span>`
      : `<span class="badge badge-flatpak">Flathub</span>`;
  const instBadge = item.installed ? `<span class="badge badge-ok">Installed</span>` : "";

  row.innerHTML = `
    <div class="app-icon">${iconMarkup(item)}</div>
    <div class="list-name-col">
      <div class="list-name">${escapeHtml(item.name)}</div>
      <div class="list-id">${escapeHtml(item.id)}</div>
    </div>
    <div class="list-summary">${escapeHtml(item.summary || "No description")}</div>
    <div class="badges">${srcBadge}${instBadge}</div>
    <div>${actionMarkup(item)}</div>
  `;

  attachItemEvents(row, item);
  return row;
}

function attachItemEvents(el, item) {
  wireIconFallback(el);
  el.addEventListener("click", (e) => {
    const btn = e.target.closest("button[data-act]");
    if (btn) {
      e.stopPropagation();
      if (btn.dataset.act === "install") handleInstall(item);
      if (btn.dataset.act === "remove") handleRemove(item);
      return;
    }
    openModal(item);
  });
}

function renderItems(container, items, emptyText = "Nothing here yet.") {
  container.innerHTML = "";
  if (!items || items.length === 0) {
    container.innerHTML = `<div class="empty-state">${escapeHtml(emptyText)}</div>`;
    return;
  }
  const wrapper = document.createElement("div");
  wrapper.className = state.layout === "list" ? "pkg-list" : "card-grid";
  const frag = document.createDocumentFragment();
  items.forEach((item) => {
    frag.appendChild(state.layout === "list" ? makeListRow(item) : makeCard(item));
  });
  wrapper.appendChild(frag);
  container.appendChild(wrapper);
}

function filterBySource(items) {
  if (state.source === "all") return items;
  return items.filter((item) => item.source === state.source);
}

function renderCategoryBar() {
  const bar = $("category-bar");
  bar.innerHTML = "";
  const totalCount = state.discoverCategories.reduce(
    (sum, cat) => sum + filterBySource(cat.items).length,
    0
  );

  const pills = [
    { id: "all", label: "All", count: totalCount },
    ...state.discoverCategories.map((c) => ({
      id: c.id,
      label: c.label,
      count: filterBySource(c.items).length,
    })),
  ];

  pills.forEach((p) => {
    const btn = document.createElement("button");
    btn.className = `cat-pill${state.category === p.id ? " active" : ""}`;
    btn.innerHTML = `<span>${escapeHtml(p.label)}</span><span class="cat-count">${p.count}</span>`;
    btn.addEventListener("click", () => {
      state.category = p.id;
      renderCategoryBar();
      renderDiscoverSections();
    });
    bar.appendChild(btn);
  });
}

function renderDiscoverSections() {
  const root = $("discover-sections");
  root.innerHTML = "";

  const visibleCats =
    state.category === "all"
      ? state.discoverCategories
      : state.discoverCategories.filter((c) => c.id === state.category);

  let renderedAny = false;
  visibleCats.forEach((cat) => {
    const items = filterBySource(cat.items);
    if (items.length === 0) return;
    renderedAny = true;

    const section = document.createElement("div");
    section.className = "cat-section";

    const head = document.createElement("div");
    head.className = "section-head";
    head.innerHTML = `
      <h2>${escapeHtml(cat.label)}</h2>
      <span class="section-sub">${items.length}</span>
    `;

    const body = document.createElement("div");
    renderItems(body, items);

    section.appendChild(head);
    section.appendChild(body);
    root.appendChild(section);
  });

  if (!renderedAny) {
    root.innerHTML = `<div class="empty-state">No apps in this category for the selected source filter.</div>`;
  }
}

function renderDiscoverSkeletons() {
  const root = $("discover-sections");
  root.innerHTML = "";
  const grid = document.createElement("div");
  grid.className = "card-grid";
  for (let i = 0; i < 9; i++) {
    const s = document.createElement("div");
    s.className = "skeleton";
    grid.appendChild(s);
  }
  root.appendChild(grid);
}

function rerenderActiveView() {
  if (state.view === "discover") {
    renderCategoryBar();
    renderDiscoverSections();
  } else if (state.view === "search") {
    if (state.searchResults.length > 0) {
      renderItems($("grid-search"), state.searchResults);
    }
  } else if (state.view === "installed" && state.installedData) {
    renderInstalledData(state.installedData);
  }
}

function openModal(item) {
  state.activeItem = item;
  $("modal-icon").innerHTML = iconMarkup(item);
  wireIconFallback($("modal-icon"));
  $("modal-name").textContent = item.name;
  $("modal-id").textContent = item.id;
  $("modal-desc").textContent = item.summary || "No description provided.";
  const badges = [];
  badges.push(
    item.source === "nix"
      ? `<span class="badge badge-nix">Nixpkgs</span>`
      : `<span class="badge badge-flatpak">Flathub</span>`
  );
  if (item.version && item.version !== "nixpkgs" && item.version !== "flathub") {
    badges.push(`<span class="badge badge-muted">${escapeHtml(item.version)}</span>`);
  }
  if (item.installed) {
    badges.push(`<span class="badge badge-ok">Installed</span>`);
  }
  $("modal-badges").innerHTML = badges.join(" ");

  const actions = $("modal-actions");
  actions.innerHTML = "";

  if (!item.installed) {
    const btn = document.createElement("button");
    btn.className = "btn btn-primary";
    btn.textContent = item.source === "nix" ? "Install via NixOS (ns)" : "Install Flatpak";
    btn.onclick = () => { closeModal(); handleInstall(item); };
    actions.appendChild(btn);
  } else if (item.removable) {
    const btn = document.createElement("button");
    btn.className = "btn btn-danger";
    btn.textContent = "Remove";
    btn.onclick = () => { closeModal(); handleRemove(item); };
    actions.appendChild(btn);
  }

  if (item.source === "nix") {
    const tryBtn = document.createElement("button");
    tryBtn.className = "btn btn-secondary";
    tryBtn.textContent = "Try once (nix run)";
    tryBtn.onclick = async () => {
      closeModal();
      try {
        await invoke("try_nix_pkg", { attr: item.id });
        toast(`Launching ${item.id} via nix run…`);
      } catch (err) {
        toast(String(err), "err");
      }
    };
    actions.appendChild(tryBtn);
  } else if (item.installed) {
    const runBtn = document.createElement("button");
    runBtn.className = "btn btn-primary";
    runBtn.textContent = "Launch";
    runBtn.onclick = async () => {
      closeModal();
      try {
        await invoke("launch_flatpak", { appId: item.id });
        toast(`Launched ${item.name}`);
      } catch (err) {
        toast(String(err), "err");
      }
    };
    actions.appendChild(runBtn);
  }

  const copyBtn = document.createElement("button");
  copyBtn.className = "btn btn-secondary";
  copyBtn.textContent = "Copy ID";
  copyBtn.onclick = () => {
    navigator.clipboard.writeText(item.id);
    toast(`Copied ${item.id}`);
  };
  actions.appendChild(copyBtn);

  $("modal-backdrop").classList.remove("hidden");
}

function closeModal() {
  $("modal-backdrop").classList.add("hidden");
  state.activeItem = null;
}

async function handleInstall(item) {
  if (state.busy) {
    toast("Another task is already running", "err");
    return;
  }
  setDrawerOpen(true);
  try {
    if (item.source === "nix") {
      await invoke("install_nix_pkg", { attr: item.id });
    } else {
      await invoke("install_flatpak", { appId: item.id });
    }
    toast(`Installed ${item.name}`, "ok");
    await refreshAll();
  } catch (err) {
    toast(`Failed: ${err}`, "err");
  }
}

async function handleRemove(item) {
  if (state.busy) {
    toast("Another task is already running", "err");
    return;
  }
  setDrawerOpen(true);
  try {
    if (item.source === "nix") {
      await invoke("remove_nix_pkg", { attr: item.id });
    } else {
      await invoke("remove_flatpak", { appId: item.id });
    }
    toast(`Removed ${item.name}`, "ok");
    await refreshAll();
  } catch (err) {
    toast(`Failed: ${err}`, "err");
  }
}

async function loadDiscover() {
  renderDiscoverSkeletons();
  try {
    const data = await invoke("get_discover");
    state.discoverCategories = data.categories || [];
    renderCategoryBar();
    renderDiscoverSections();
  } catch (err) {
    toast(`Discover error: ${err}`, "err");
  }
}

async function runSearch() {
  const q = $("search-input").value.trim();
  $("search-clear").classList.toggle("hidden", q.length === 0);
  if (q.length < 2) {
    state.lastQuery = "";
    state.searchResults = [];
    if (state.view === "search") switchView("discover");
    return;
  }
  state.lastQuery = q;
  if (state.view !== "search") switchView("search");
  $("search-heading").textContent = `Results for "${q}"`;
  $("search-meta").textContent = "Searching Nixpkgs & Flathub…";
  $("search-empty").classList.add("hidden");
  $("grid-search").innerHTML = `<div class="card-grid">${'<div class="skeleton"></div>'.repeat(6)}</div>`;

  try {
    const res = await invoke("search_packages", { query: q, source: state.source });
    if ($("search-input").value.trim() !== q) return;
    state.searchResults = res;
    $("search-meta").textContent = `${res.length} packages found`;
    if (res.length === 0) {
      $("grid-search").innerHTML = "";
      $("search-empty").classList.remove("hidden");
    } else {
      renderItems($("grid-search"), res);
    }
  } catch (err) {
    $("search-meta").textContent = "Search failed";
    toast(String(err), "err");
  }
}

function renderInstalledData(data) {
  const total = data.nix_store.length + data.flatpak.length + data.nix_config.length;
  $("installed-badge").textContent = total;
  renderItems(
    $("grid-installed-store"),
    data.nix_store,
    "No NixShelf-managed packages yet. Install any Nixpkgs package to add it to store-packages.nix."
  );
  renderItems($("grid-installed-flatpak"), data.flatpak, "No user Flatpak apps installed.");

  const cfgEl = $("grid-installed-config");
  cfgEl.innerHTML = "";
  data.nix_config.forEach((p) => {
    const c = document.createElement("div");
    c.className = "chip";
    c.textContent = `${p.id} (${p.origin})`;
    cfgEl.appendChild(c);
  });
}

async function loadInstalled() {
  try {
    const data = await invoke("get_installed");
    state.installedData = data;
    renderInstalledData(data);
  } catch (err) {
    toast(`Installed load error: ${err}`, "err");
  }
}

function packItemKey(item) {
  return `${item.source}:${item.id}`;
}

function renderPacks() {
  const grid = $("packs-grid");
  grid.innerHTML = "";
  state.packs.forEach((pack) => {
    const pct = pack.total_count > 0 ? Math.round((pack.installed_count / pack.total_count) * 100) : 0;
    const previewItems = pack.groups
      .filter((g) => !g.advanced)
      .flatMap((g) => g.items)
      .slice(0, 7);

    let rightTop = `<div class="pack-card-count">${pack.installed_count} / ${pack.total_count} installed</div>`;
    if (pack.kind === "fortnite" && state.eacStatus) {
      const e = state.eacStatus;
      rightTop = e.ready
        ? `<span class="badge badge-ok">EAC Ready · ${e.passed}/${e.total}</span>`
        : `<span class="badge badge-warn">EAC Setup · ${e.passed}/${e.total}</span>`;
    }

    const card = document.createElement("div");
    card.className = "pack-card";
    card.innerHTML = `
      <div class="pack-card-top">
        <div class="pack-card-title">${escapeHtml(pack.title)}</div>
        ${rightTop}
      </div>
      <div class="pack-card-desc">${escapeHtml(pack.subtitle)}</div>
      <div class="pack-progress"><div class="pack-progress-fill" style="width:${pct}%"></div></div>
      <div class="pack-card-preview">
        ${previewItems
          .map(
            (it) =>
              `<span class="pack-mini-tag${it.installed ? " is-inst" : ""}">${escapeHtml(it.name)}</span>`
          )
          .join("")}
      </div>
      <div class="pack-card-foot">
        <button class="btn btn-primary" data-open-pack="${escapeHtml(pack.id)}">${escapeHtml(pack.button_label)}</button>
      </div>
    `;
    card.addEventListener("click", () => openPackModal(pack));
    grid.appendChild(card);
  });
}

async function loadPacks() {
  try {
    const [packs, eac] = await Promise.all([
      invoke("get_useful_packs"),
      invoke("get_eac_status").catch(() => null),
    ]);
    state.packs = packs;
    if (eac) state.eacStatus = eac;
    renderPacks();
  } catch (err) {
    toast(`Failed to load packs: ${err}`, "err");
  }
}

function buildFortniteSections(body) {
  const eac = state.eacStatus;
  const eacBox = document.createElement("div");
  eacBox.className = "eac-box";

  const statusBadge = !eac
    ? `<span class="badge badge-muted">Checking…</span>`
    : eac.ready
      ? `<span class="badge badge-ok">Ready (${eac.passed}/${eac.total})</span>`
      : `<span class="badge badge-warn">Setup needed (${eac.passed}/${eac.total})</span>`;

  eacBox.innerHTML = `
    <div class="eac-box-head">
      <div class="eac-box-title">
        <span>Anticheat Readiness (EAC Linux v2)</span>
        ${statusBadge}
      </div>
      <button class="btn-link" id="toggle-guided-btn">${state.guidedOpen ? "Hide guide ▴" : "Guided setup ▾"}</button>
    </div>
    <div class="eac-grid">
      ${(eac ? eac.checks : [])
        .map(
          (c) => `
        <div class="eac-check">
          <span class="eac-dot ${c.ok ? "ok" : "bad"}"></span>
          <div class="list-name-col">
            <div class="eac-check-label">${escapeHtml(c.label)}</div>
            <div class="eac-check-detail">${escapeHtml(c.detail)}</div>
          </div>
        </div>`
        )
        .join("")}
    </div>
  `;

  if (state.guidedOpen) {
    const flakeSnippet = `inputs.nix-cachyos-kernel.url = "github:xddxdd/nix-cachyos-kernel/release";

# In nixosSystem modules:
inputs.nix-cachyos-kernel.nixosModules.cachyos-eac
inputs.nix-cachyos-kernel.nixosModules.epic-eac
{
  cachyos-eac.enable = true;
  services.epic-eac.enable = true;
}`;
    const guided = document.createElement("div");
    guided.className = "guided-body";
    guided.innerHTML = `
      <div class="guided-step">
        <div class="guided-step-head">
          <span>1. Enable CachyOS EAC kernel &amp; module in flake.nix</span>
          <button class="btn btn-secondary btn-sm" id="copy-eac-snippet">Copy snippet</button>
        </div>
        <p>Add <code>nix-cachyos-kernel</code> and its <code>cachyos-eac</code> / <code>epic-eac</code> modules to your NixOS flake.</p>
        <pre class="guided-code">${escapeHtml(flakeSnippet)}</pre>
      </div>
      <div class="guided-step">
        <div class="guided-step-head">
          <span>2. Enroll Secure Boot keys &amp; enable in BIOS</span>
          <button class="btn btn-secondary btn-sm" id="run-sb-status-btn">Run deep check (--status)</button>
        </div>
        <p>Enter BIOS → set Secure Boot to <strong>Setup Mode</strong> (delete PK only, enable TPM 2.0) → boot Linux and run <code>sudo nix run path:/etc/nixos#secureboot-setup</code> → reboot into BIOS and enable <strong>Secure Boot</strong>.</p>
      </div>
      <div class="guided-step">
        <div class="guided-step-head">
          <span>3. Heroic Games Launcher settings for Fortnite</span>
        </div>
        <p>Install Fortnite in Heroic → open Game Settings → Wine Version: select <strong>Proton-CachyOS</strong> → enable <strong>Easy Anti-Cheat Runtime</strong>.</p>
      </div>
    `;
    eacBox.appendChild(guided);
  }

  body.appendChild(eacBox);

  const toggleBtn = eacBox.querySelector("#toggle-guided-btn");
  if (toggleBtn) {
    toggleBtn.addEventListener("click", () => {
      state.guidedOpen = !state.guidedOpen;
      renderPackModalBody();
    });
  }
  const copyBtn = eacBox.querySelector("#copy-eac-snippet");
  if (copyBtn) {
    copyBtn.addEventListener("click", () => {
      const code = eacBox.querySelector(".guided-code")?.textContent || "";
      navigator.clipboard.writeText(code);
      toast("Copied NixOS EAC snippet");
    });
  }
  const sbBtn = eacBox.querySelector("#run-sb-status-btn");
  if (sbBtn) {
    sbBtn.addEventListener("click", async () => {
      if (state.busy) {
        toast("Another task is already running", "err");
        return;
      }
      setDrawerOpen(true);
      try {
        await invoke("run_system_action", { action: "secureboot_status" });
        toast("Secure Boot check completed", "ok");
      } catch (err) {
        toast(`Check finished: ${err}`, "err");
      }
    });
  }

  const p = state.protonStatus;
  const protonBar = document.createElement("div");
  protonBar.className = "proton-bar";
  let subText = "Checking CachyOS/proton-cachyos latest release…";
  let btnText = "Checking…";
  let btnDisabled = true;

  if (p) {
    const inst = p.installed_version ? p.installed_version : "not installed";
    const latest = p.latest_tag ? p.latest_tag : "offline";
    subText = `Heroic: ${inst} · Latest: ${latest}`;
    if (!p.latest_tag) {
      btnText = "GitHub unavailable";
      btnDisabled = true;
    } else if (!p.installed_version) {
      btnText = "Install Proton-CachyOS";
      btnDisabled = state.busy;
    } else if (p.update_available) {
      btnText = "Update Proton-CachyOS";
      btnDisabled = state.busy;
    } else {
      btnText = "Up to date";
      btnDisabled = state.busy;
    }
  }

  protonBar.innerHTML = `
    <div class="proton-info">
      <div class="proton-title">Proton-CachyOS (Heroic Runner)</div>
      <div class="proton-sub">${escapeHtml(subText)}</div>
    </div>
    <button class="btn ${p && p.update_available ? "btn-primary" : "btn-secondary"}" id="install-proton-btn" ${btnDisabled ? "disabled" : ""}>${escapeHtml(btnText)}</button>
  `;
  body.appendChild(protonBar);

  const pBtn = protonBar.querySelector("#install-proton-btn");
  if (pBtn && p && p.latest_tag) {
    pBtn.addEventListener("click", async () => {
      if (state.busy) {
        toast("Another task is already running", "err");
        return;
      }
      setDrawerOpen(true);
      pBtn.disabled = true;
      pBtn.textContent = "Downloading…";
      try {
        const installedName = await invoke("install_proton_cachyos");
        toast(`Installed ${installedName} for Heroic`, "ok");
        state.protonStatus = await invoke("get_proton_cachyos_status");
        renderPackModalBody();
      } catch (err) {
        toast(`Proton-CachyOS failed: ${err}`, "err");
        renderPackModalBody();
      }
    });
  }
}

function updatePackFooter() {
  const count = state.packSelected.size;
  $("pack-selected-info").textContent =
    count === 1 ? "1 package selected" : `${count} packages selected`;
  const btn = $("pack-install-btn");
  btn.disabled = count === 0 || state.busy;
  btn.textContent = count > 0 ? `Install selected (${count})` : "Install selected";
}

function renderPackModalBody() {
  const pack = state.activePack;
  if (!pack) return;
  const body = $("pack-modal-body");
  body.innerHTML = "";

  if (pack.kind === "fortnite") {
    buildFortniteSections(body);
  }

  pack.groups.forEach((group, idx) => {
    const gKey = `${pack.id}:${idx}`;
    const wrap = document.createElement("div");
    wrap.className = "pack-group";

    if (group.advanced) {
      const expanded = state.packAdvExpanded.has(gKey);
      const toggle = document.createElement("button");
      toggle.className = "pack-adv-toggle";
      toggle.textContent = `${expanded ? "−" : "+"} ${group.label} (${group.items.length})`;
      toggle.addEventListener("click", () => {
        if (state.packAdvExpanded.has(gKey)) state.packAdvExpanded.delete(gKey);
        else state.packAdvExpanded.add(gKey);
        renderPackModalBody();
      });
      wrap.appendChild(toggle);
      if (!expanded) {
        body.appendChild(wrap);
        return;
      }
    } else {
      const title = document.createElement("div");
      title.className = "pack-group-title";
      title.textContent = group.label;
      wrap.appendChild(title);
    }

    const list = document.createElement("div");
    list.className = "pack-items";

    group.items.forEach((item) => {
      const key = packItemKey(item);
      const checked = item.installed || state.packSelected.has(key);
      const row = document.createElement("label");
      row.className = `pack-item-row${item.installed ? " is-installed" : ""}`;

      const srcBadge =
        item.source === "nix"
          ? `<span class="badge badge-nix">Nix</span>`
          : `<span class="badge badge-flatpak">Flathub</span>`;
      const svcBadge = item.service_tag
        ? `<span class="badge badge-muted">${escapeHtml(item.service_tag)}</span>`
        : "";
      const rightBadges = item.installed
        ? `${srcBadge}${svcBadge}<span class="badge badge-ok">Installed</span>`
        : `${srcBadge}${svcBadge}`;

      row.innerHTML = `
        <input type="checkbox" class="pack-checkbox" ${checked ? "checked" : ""} ${item.installed ? "disabled" : ""} />
        <div class="list-name-col">
          <div class="pack-item-name">${escapeHtml(item.name)}</div>
          <div class="pack-item-id">${escapeHtml(item.id)}</div>
        </div>
        <div class="pack-item-summary" title="${escapeHtml(item.summary)}">${escapeHtml(item.summary)}</div>
        <div class="badges">${rightBadges}</div>
      `;

      const cb = row.querySelector("input");
      if (!item.installed) {
        cb.addEventListener("change", () => {
          if (cb.checked) state.packSelected.add(key);
          else state.packSelected.delete(key);
          updatePackFooter();
        });
      }
      list.appendChild(row);
    });

    wrap.appendChild(list);
    body.appendChild(wrap);
  });

  updatePackFooter();
}

async function openPackModal(pack) {
  state.activePack = pack;
  state.packSelected = new Set();
  state.packAdvExpanded = new Set();
  $("pack-modal-title").textContent = pack.title;
  $("pack-modal-sub").textContent = pack.subtitle;

  if (pack.kind === "fortnite") {
    state.protonStatus = null;
    state.guidedOpen = state.eacStatus ? !state.eacStatus.ready : false;
  }

  renderPackModalBody();
  $("pack-modal-backdrop").classList.remove("hidden");

  if (pack.kind === "fortnite") {
    const [eac, proton] = await Promise.all([
      invoke("get_eac_status").catch(() => null),
      invoke("get_proton_cachyos_status").catch(() => null),
    ]);
    if (eac) {
      state.eacStatus = eac;
      state.guidedOpen = !eac.ready;
    }
    if (proton) state.protonStatus = proton;
    if (state.activePack && state.activePack.id === pack.id) {
      renderPackModalBody();
      renderPacks();
    }
  }
}

function closePackModal() {
  $("pack-modal-backdrop").classList.add("hidden");
  state.activePack = null;
}

async function handlePackInstall() {
  const pack = state.activePack;
  if (!pack || state.packSelected.size === 0) return;
  if (state.busy) {
    toast("Another task is already running", "err");
    return;
  }
  const items = [];
  pack.groups.forEach((g) => {
    g.items.forEach((it) => {
      if (!it.installed && state.packSelected.has(packItemKey(it))) {
        items.push({ id: it.id, source: it.source });
      }
    });
  });
  if (items.length === 0) return;

  const packTitle = pack.title;
  closePackModal();
  setDrawerOpen(true);
  try {
    await invoke("install_pack_items", { packTitle, items });
    toast(`Installed ${items.length} package(s) from ${packTitle}`, "ok");
    await refreshAll();
  } catch (err) {
    toast(`Failed: ${err}`, "err");
  }
}

async function loadSystemInfo() {
  try {
    const [info, eac] = await Promise.all([
      invoke("get_system_info"),
      invoke("get_eac_status").catch(() => null),
    ]);
    if (eac) state.eacStatus = eac;
    $("sidebar-host").textContent = info.hostname;
    $("installed-badge").textContent =
      info.nix_store_count + info.nix_config_count + info.flatpak_count;

    const eacVal = !eac
      ? "Unknown"
      : eac.ready
        ? `Ready (${eac.passed}/${eac.total})`
        : `Setup (${eac.passed}/${eac.total})`;
    const eacCls = !eac ? "" : eac.ready ? "is-ok" : "is-warn";

    const cards = [
      ["Host", info.hostname, "", false],
      ["Generation", info.generation, "", false],
      ["Kernel", info.kernel, "", false],
      ["Disk Free (/)", `${info.disk_free} (${info.disk_used_pct} used)`, "", false],
      ["Nixpkgs Pin", info.nixpkgs_rev, "", false],
      ["Git Changes", info.git_dirty_count === 0 ? "clean" : `${info.git_dirty_count} modified`, "", false],
      ["Anticheat (EAC)", eacVal, eacCls, true],
    ];
    $("system-stats").innerHTML = cards
      .map(
        ([k, v, cls, clickable]) => `
        <div class="stat-card${clickable ? " stat-card-clickable" : ""}"${clickable ? ' id="stat-eac-card" title="Open Fortnite + Anticheat setup"' : ""}>
          <div class="stat-label">${escapeHtml(k)}</div>
          <div class="stat-val ${cls}">${escapeHtml(v)}</div>
        </div>`
      )
      .join("");

    const eacCard = $("stat-eac-card");
    if (eacCard) {
      eacCard.addEventListener("click", async () => {
        switchView("packs");
        if (state.packs.length === 0) await loadPacks();
        const fnPack = state.packs.find((p) => p.kind === "fortnite");
        if (fnPack) openPackModal(fnPack);
      });
    }
  } catch (err) {
    toast(`System info error: ${err}`, "err");
  }
}

async function refreshAll() {
  await Promise.all([loadSystemInfo(), loadInstalled(), loadDiscover(), loadPacks()]);
  if (state.view === "search" && state.lastQuery.length >= 2) {
    await runSearch();
  }
}

function setLayout(layout) {
  state.layout = layout;
  localStorage.setItem("nixshelf.layout", layout);
  document.querySelectorAll("#layout-toggle .layout-btn").forEach((b) => {
    b.classList.toggle("active", b.dataset.layout === layout);
  });
  rerenderActiveView();
}

function wireEvents() {
  document.querySelectorAll(".nav-item").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (btn.dataset.view === "discover" && state.view === "search") {
        $("search-input").value = "";
        $("search-clear").classList.add("hidden");
        state.lastQuery = "";
        state.searchResults = [];
      }
      switchView(btn.dataset.view);
    });
  });

  document.querySelectorAll("#source-pills .pill").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.source = btn.dataset.source;
      document.querySelectorAll("#source-pills .pill").forEach((b) =>
        b.classList.toggle("active", b === btn)
      );
      if (state.view === "search" && $("search-input").value.trim().length >= 2) {
        runSearch();
      } else {
        rerenderActiveView();
      }
    });
  });

  document.querySelectorAll("#layout-toggle .layout-btn").forEach((btn) => {
    btn.addEventListener("click", () => setLayout(btn.dataset.layout));
  });

  $("search-input").addEventListener("input", () => {
    clearTimeout(state.searchTimer);
    state.searchTimer = setTimeout(runSearch, 280);
  });

  $("search-input").addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      clearTimeout(state.searchTimer);
      runSearch();
    } else if (e.key === "Escape") {
      $("search-input").value = "";
      $("search-clear").classList.add("hidden");
      $("search-input").blur();
      switchView("discover");
    }
  });

  $("search-clear").addEventListener("click", () => {
    $("search-input").value = "";
    $("search-clear").classList.add("hidden");
    state.lastQuery = "";
    state.searchResults = [];
    switchView("discover");
  });

  document.addEventListener("keydown", (e) => {
    if (e.key === "/" && document.activeElement !== $("search-input")) {
      e.preventDefault();
      $("search-input").focus();
      $("search-input").select();
    } else if (e.key === "Escape") {
      closeModal();
      closePackModal();
    }
  });

  $("refresh-discover-btn").addEventListener("click", loadDiscover);
  $("refresh-installed-btn").addEventListener("click", loadInstalled);
  $("refresh-packs-btn").addEventListener("click", loadPacks);
  $("refresh-system-btn").addEventListener("click", loadSystemInfo);

  $("pack-modal-close").addEventListener("click", closePackModal);
  $("pack-cancel-btn").addEventListener("click", closePackModal);
  $("pack-modal-backdrop").addEventListener("click", (e) => {
    if (e.target === $("pack-modal-backdrop")) closePackModal();
  });
  $("pack-select-rec").addEventListener("click", () => {
    if (!state.activePack) return;
    state.packSelected.clear();
    state.activePack.groups.forEach((g) => {
      if (g.advanced) return;
      g.items.forEach((it) => {
        if (!it.installed && it.recommended) state.packSelected.add(packItemKey(it));
      });
    });
    renderPackModalBody();
  });
  $("pack-select-all").addEventListener("click", () => {
    if (!state.activePack) return;
    state.activePack.groups.forEach((g, idx) => {
      const gKey = `${state.activePack.id}:${idx}`;
      if (g.advanced && !state.packAdvExpanded.has(gKey)) return;
      g.items.forEach((it) => {
        if (!it.installed) state.packSelected.add(packItemKey(it));
      });
    });
    renderPackModalBody();
  });
  $("pack-select-none").addEventListener("click", () => {
    state.packSelected.clear();
    renderPackModalBody();
  });
  $("pack-install-btn").addEventListener("click", handlePackInstall);

  document.querySelectorAll("button[data-sys-action]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (state.busy) {
        toast("Another task is already running", "err");
        return;
      }
      setDrawerOpen(true);
      try {
        await invoke("run_system_action", { action: btn.dataset.sysAction });
        toast("System action completed", "ok");
        await loadSystemInfo();
      } catch (err) {
        toast(`Failed: ${err}`, "err");
      }
    });
  });

  $("drawer-header").addEventListener("click", (e) => {
    if (e.target.closest("#drawer-clear")) return;
    setDrawerOpen($("log-drawer").classList.contains("collapsed"));
  });
  $("log-toggle-btn").addEventListener("click", () => {
    setDrawerOpen($("log-drawer").classList.contains("collapsed"));
  });
  $("drawer-clear").addEventListener("click", () => {
    $("drawer-body").innerHTML = "";
  });

  $("modal-close").addEventListener("click", closeModal);
  $("modal-backdrop").addEventListener("click", (e) => {
    if (e.target === $("modal-backdrop")) closeModal();
  });
}

async function init() {
  wireEvents();
  setLayout(state.layout);
  await listen("task-log", (e) => appendLog(e.payload.line, e.payload.stream));
  await listen("task-status", (e) => setTaskStatus(e.payload));
  await Promise.all([loadSystemInfo(), loadDiscover()]);
}

init();
