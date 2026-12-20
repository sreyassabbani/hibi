// The script of Hibi's exported websites. The pages are complete without it, apart from
// protected ones; it adds routing, search, the theme picker and the graph. Unlocking follows
// Electron's site/bootstrap.tsx.
(() => {
  "use strict";
  const $ = (selector, node = document) => node.querySelector(selector);
  const $$ = (selector, node = document) => Array.from(node.querySelectorAll(selector));
  const make = (tag, attributes = {}, text = "") => {
    const node = document.createElement(tag);
    for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, value);
    node.textContent = text;
    return node;
  };
  const pageRoute = (path) => path.split("/").map(encodeURIComponent).join("/") + "/";
  const bytes = (value) => Uint8Array.from(atob(value), (c) => c.charCodeAt(0));
  const source =
    window.__HIBI_WORKSPACE__ ?? JSON.parse($("#workspace-data")?.textContent ?? "{}");

  function unlock(data) {
    const form = $("#site-unlock");
    const input = $("#site-password");
    const button = $("button", form);
    const error = $("#site-unlock-error");
    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      button.disabled = input.disabled = true;
      button.textContent = "Unlocking…";
      error.textContent = "";
      try {
        if (!crypto.subtle) throw new Error("Open this file locally or serve it over HTTPS.");
        const material = await crypto.subtle.importKey(
          "raw",
          new TextEncoder().encode(input.value),
          "PBKDF2",
          false,
          ["deriveKey"],
        );
        const key = await crypto.subtle.deriveKey(
          { name: "PBKDF2", salt: bytes(data.salt), iterations: data.iterations, hash: "SHA-256" },
          material,
          { name: "AES-GCM", length: 256 },
          false,
          ["decrypt"],
        );
        const decoded = await crypto.subtle.decrypt(
          { name: "AES-GCM", iv: bytes(data.iv) },
          key,
          bytes(data.ciphertext),
        );
        input.value = "";
        open(JSON.parse(new TextDecoder().decode(decoded)));
      } catch (reason) {
        error.textContent = String(reason?.message).includes("HTTPS")
          ? reason.message
          : "Incorrect password or damaged export.";
        button.disabled = input.disabled = false;
        button.textContent = "Unlock";
      }
    });
  }

  function open(site) {
    document.title = site.title;
    document.documentElement.lang = site.language;
    document.head.append(make("style", { id: "site-overrides" }, site.css));
    if (site.favicon) document.head.append(make("link", { rel: "icon", href: site.favicon }));
    $("#root").innerHTML = site.html;
    start(site.config);
  }

  function start(config) {
    const site = $(".documentation-site");
    if (!site) return;
    const content = $(".site-content");
    const pages = $$(".site-document-layout[data-page]");
    const byPath = new Map(pages.map((page) => [page.dataset.page, page]));
    const hashed = config.routing === "hash";
    const local = location.protocol === "file:";
    const root = new URL($('meta[name="hibi-root"]')?.content ?? "./", location.href);
    const mobile = matchMedia("(max-width: 700px)");
    let current = config.page ?? config.home;

    const destination = (path, anchor = "") => {
      if (hashed)
        return "#" + new URLSearchParams({ page: path, ...(anchor ? { anchor } : {}) });
      const route = path === config.home ? "" : pageRoute(path);
      const hash = anchor ? "#" + encodeURIComponent(anchor) : "";
      return new URL(`${route}${local ? "index.html" : ""}${hash}`, root).href;
    };
    const go = (path, anchor) => {
      if (hashed) location.hash = destination(path, anchor);
      else location.href = destination(path, anchor);
    };
    // A large folder's pages share their sidebar, with addresses from the site's folder.
    const list = $(".site-sidebar");
    if (!list.firstChild && window.__HIBI_NAV__) {
      list.innerHTML = window.__HIBI_NAV__;
      for (const link of $$("a[href]", list)) {
        link.setAttribute("href", new URL(link.getAttribute("href"), root).href);
        if (link.dataset.nav === current) link.setAttribute("aria-current", "page");
      }
    }
    // A folder opened from disk has no server to turn a folder into its page.
    if (local && !hashed)
      for (const link of $$("a[href]")) {
        if (link.getAttribute("href").startsWith("#")) continue;
        const url = new URL(link.getAttribute("href"), location.href);
        if (url.protocol !== "file:" || !url.pathname.endsWith("/")) continue;
        url.pathname += "index.html";
        link.setAttribute("href", url.href);
      }

    function show() {
      const params = new URLSearchParams(location.hash.slice(1));
      current = params.get("page") ?? config.home;
      const page = byPath.get(current);
      for (const node of pages) node.hidden = node !== page;
      for (const node of $$(".site-breadcrumbs")) node.hidden = node.dataset.page !== current;
      $(".site-missing").hidden = Boolean(page);
      for (const link of $$("[data-nav]")) {
        if (link.dataset.nav === current) link.setAttribute("aria-current", "page");
        else link.removeAttribute("aria-current");
      }
      document.title = `${page?.dataset.title ?? "Page not found"} · ${config.name}`;
      const anchor = params.get("anchor");
      const target =
        anchor && page && $$("[data-anchor]", page).find((n) => n.dataset.anchor === anchor);
      if (target) (target.closest("h1,h2,h3,h4,h5,h6") ?? target).scrollIntoView();
      else content.scrollTop = 0;
      if (mobile.matches) sidebar(false);
      spy();
    }

    const toggle = $(".site-toggle");
    function sidebar(open) {
      site.dataset.sidebar = String(open);
      toggle.setAttribute("aria-expanded", String(open));
    }
    toggle.hidden = false;
    toggle.addEventListener("click", () => sidebar(site.dataset.sidebar !== "true"));
    $(".site-nav-scrim").addEventListener("click", () => sidebar(false));
    mobile.addEventListener("change", () => sidebar(!mobile.matches));
    if (mobile.matches) sidebar(false);

    function spy() {
      const page = hashed ? byPath.get(current) : pages[0];
      if (!page) return;
      const links = $$("[data-heading]", page);
      let active = links[0]?.dataset.heading;
      for (const heading of $$("h1,h2,h3,h4,h5,h6", page)) {
        const anchor = heading.dataset.anchor ?? heading.id;
        if (heading.getBoundingClientRect().top > 96) break;
        if (links.some((link) => link.dataset.heading === anchor)) active = anchor;
      }
      for (const link of links) {
        if (link.dataset.heading === active) link.setAttribute("aria-current", "location");
        else link.removeAttribute("aria-current");
      }
    }
    content.addEventListener("scroll", spy, { passive: true });
    for (const link of $$(".site-outline-mobile a"))
      link.addEventListener("click", () => (link.closest("details").open = false));
    if (hashed) {
      addEventListener("hashchange", show);
      show();
    } else spy();

    // Search, the theme picker and the graph share one overlay.
    let overlay;
    let returnFocus;
    function close() {
      if (!overlay) return;
      overlay.remove();
      overlay = undefined;
      returnFocus?.focus?.();
    }
    function dialog(label, className) {
      close();
      returnFocus = document.activeElement;
      overlay = make("div", { class: "site-overlay" });
      const box = make("div", {
        class: `site-dialog ${className}`,
        role: "dialog",
        "aria-modal": "true",
        "aria-label": label,
      });
      const header = make("header");
      const closer = make("button", { type: "button", "aria-label": "Close" }, "×");
      closer.addEventListener("click", close);
      header.append(make("h2", {}, label), closer);
      box.append(header);
      overlay.append(box);
      overlay.addEventListener("click", (event) => event.target === overlay && close());
      site.append(overlay);
      return box;
    }

    let shared;
    function load() {
      if (!config.data) return Promise.resolve(undefined);
      shared ??= new Promise((resolve, reject) => {
        const script = make("script", { src: new URL(config.data, root).href });
        script.onload = () => resolve(window.__HIBI_SITE__);
        script.onerror = () => reject(new Error("This export is incomplete."));
        document.head.append(script);
      });
      return shared;
    }

    const words = (text) => text.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? [];
    let records;
    async function index() {
      if (records) return records;
      const data = await load();
      const list = [];
      const add = (path, anchor, title, text) =>
        list.push({ path, anchor, title, titles: words(title), texts: words(text) });
      if (data)
        for (const page of data.search) {
          add(page.p, "", page.t, page.x);
          for (const [anchor, label] of page.h) add(page.p, anchor, label, page.t);
        }
      else
        for (const page of pages) {
          const { page: path, title } = page.dataset;
          add(path, "", title, `${path} ${$("article", page).textContent}`);
          for (const heading of $$("article :is(h2,h3,h4,h5,h6)[data-anchor]", page))
            add(path, heading.dataset.anchor, heading.textContent.trim(), title);
        }
      return (records = list);
    }
    function distance(a, b, limit) {
      if (Math.abs(a.length - b.length) > limit) return limit + 1;
      let row = Array.from({ length: b.length + 1 }, (_, i) => i);
      for (let i = 1; i <= a.length; i++) {
        const next = [i];
        for (let j = 1; j <= b.length; j++)
          next[j] = Math.min(row[j] + 1, next[j - 1] + 1, row[j - 1] + (a[i - 1] !== b[j - 1]));
        if (Math.min(...next) > limit) return limit + 1;
        row = next;
      }
      return row[b.length];
    }
    // Every word of the query must start, or nearly spell, a word of the page; titles count more.
    function search(list, query) {
      const terms = words(query);
      if (!terms.length) return [];
      const match = (term, candidates) => {
        const fuzz = Math.min(6, Math.round(term.length * 0.2));
        let best = 0;
        for (const word of candidates) {
          if (word === term) return 1;
          if (word.startsWith(term)) best = Math.max(best, 0.75);
          else if (fuzz && distance(term, word, fuzz) <= fuzz) best = Math.max(best, 0.45);
        }
        return best;
      };
      const found = [];
      for (const record of list) {
        let score = 0;
        for (const term of terms) {
          const hit = Math.max(4 * match(term, record.titles), match(term, record.texts));
          if (!hit) {
            score = 0;
            break;
          }
          score += hit;
        }
        if (score) found.push([score, record]);
      }
      return found
        .sort((a, b) => b[0] - a[0])
        .slice(0, 50)
        .map(([, record]) => record);
    }

    function palette() {
      const box = dialog("Search documentation", "site-palette");
      const input = make("input", {
        type: "search",
        placeholder: "Search documentation",
        "aria-label": "Search documentation",
        autocomplete: "off",
      });
      const results = make("div", { class: "site-results", role: "listbox" });
      box.append(input, results);
      input.focus();
      let shown = [];
      let selected = 0;
      const choose = (record) => {
        close();
        go(record.path, record.anchor);
      };
      const mark = () =>
        $$("button", results).forEach((button, i) => {
          button.setAttribute("aria-selected", String(i === selected));
          if (i === selected) button.scrollIntoView({ block: "nearest" });
        });
      async function update() {
        const query = input.value.trim();
        let list;
        try {
          list = await index();
        } catch (error) {
          results.replaceChildren(make("p", {}, error.message));
          return;
        }
        if (query !== input.value.trim()) return;
        const pageTitles = new Map(list.filter((r) => !r.anchor).map((r) => [r.path, r.title]));
        shown = query ? search(list, query) : list.filter((r) => !r.anchor).slice(0, 50);
        selected = 0;
        results.replaceChildren(
          ...shown.map((record) => {
            const button = make("button", { type: "button", role: "option" });
            button.append(
              make("span", {}, record.title),
              make("small", {}, record.anchor ? pageTitles.get(record.path) : record.path),
            );
            button.addEventListener("click", () => choose(record));
            return button;
          }),
        );
        if (!shown.length) results.append(make("p", {}, "No results"));
        mark();
      }
      input.addEventListener("input", update);
      input.addEventListener("keydown", (event) => {
        if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          const step = event.key === "ArrowDown" ? 1 : -1;
          selected = (selected + step + shown.length) % (shown.length || 1);
          mark();
        } else if (event.key === "Enter" && shown[selected]) {
          event.preventDefault();
          choose(shown[selected]);
        }
      });
      update();
    }
    const finder = $(".site-search");
    finder.hidden = false;
    finder.addEventListener("click", palette);
    addEventListener("keydown", (event) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        palette();
      } else if (event.key === "Escape") {
        if (overlay) close();
        else if (mobile.matches) sidebar(false);
      }
    });

    theme(config, dialog);

    const graphButton = $(".site-graph-open");
    if (graphButton && config.graph) {
      graphButton.hidden = false;
      graphButton.addEventListener("click", async () => {
        const graph = config.graph === true ? (await load()).graph : config.graph;
        drawGraph(dialog("Graph", "site-graph-dialog"), graph, current, (path) => {
          close();
          go(path, "");
        });
      });
    }
  }

  function theme(config, dialog) {
    const button = $(".site-theme");
    if (!button || !config.picker) return;
    const key = config.storageKey;
    let chosen = { ...config.theme };
    try {
      chosen = { ...chosen, ...JSON.parse(localStorage.getItem(key) ?? "{}") };
    } catch {
      /* Storage may be unavailable; the site's own colours apply. */
    }
    const dark = matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const mode = chosen.mode === "system" ? (dark.matches ? "dark" : "light") : chosen.mode;
      document.documentElement.dataset.scheme = chosen[mode];
    };
    dark.addEventListener("change", apply);
    apply();
    button.hidden = false;
    button.addEventListener("click", () => {
      const box = dialog("Appearance", "site-appearance");
      const form = make("form");
      const choice = (name, label, options) => {
        const row = make("label", {}, label);
        const select = make("select", { name });
        for (const [value, text] of options) select.append(make("option", { value }, text));
        select.value = chosen[name];
        select.addEventListener("change", () => {
          chosen[name] = select.value;
          try {
            localStorage.setItem(key, JSON.stringify(chosen));
          } catch {
            /* The choice lasts until the page closes. */
          }
          apply();
        });
        row.append(select);
        form.append(row);
      };
      const list = (mode) =>
        config.schemes.filter((scheme) => scheme[2] === mode)
          .map(([id, name]) => [id, name]);
      choice("mode", "Appearance", [
        ["system", "System"],
        ["light", "Light"],
        ["dark", "Dark"],
      ]);
      choice("light", "Light theme", list("light"));
      choice("dark", "Dark theme", list("dark"));
      box.append(form);
      $("select", box).focus();
    });
  }

  function drawGraph(box, graph, current, open) {
    const svgName = "http://www.w3.org/2000/svg";
    const svg = (tag, attributes) => {
      const node = document.createElementNS(svgName, tag);
      for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, value);
      return node;
    };
    const filter = make("input", {
      type: "search",
      "aria-label": "Filter graph notes",
      placeholder: "Filter notes…",
    });
    const view = svg("svg", { "aria-label": "Note graph" });
    box.append(filter, view);
    // A few hundred rounds of repelling notes and pulling linked ones together.
    const count = graph.nodes.length;
    const spots = graph.nodes.map((_, i) => {
      const angle = (i / count) * Math.PI * 2;
      return { x: Math.cos(angle) * 30 * Math.sqrt(count), y: Math.sin(angle) * 30 * Math.sqrt(count) };
    });
    const rounds = count > 600 ? 40 : 200;
    for (let round = 0; round < rounds; round++) {
      const heat = 1 - round / rounds;
      const push = spots.map((a) => ({ x: -a.x * 0.01, y: -a.y * 0.01 }));
      for (let i = 0; i < count; i++)
        for (let j = i + 1; j < count; j++) {
          const x = spots[i].x - spots[j].x || 0.1;
          const y = spots[i].y - spots[j].y || 0.1;
          const force = 1800 / (x * x + y * y);
          push[i].x += x * force;
          push[i].y += y * force;
          push[j].x -= x * force;
          push[j].y -= y * force;
        }
      for (const [a, b] of graph.edges) {
        const x = spots[b].x - spots[a].x;
        const y = spots[b].y - spots[a].y;
        const force = (Math.hypot(x, y) - 80) / 400;
        push[a].x += x * force;
        push[a].y += y * force;
        push[b].x -= x * force;
        push[b].y -= y * force;
      }
      spots.forEach((spot, i) => {
        spot.x += Math.max(-20, Math.min(20, push[i].x)) * heat;
        spot.y += Math.max(-20, Math.min(20, push[i].y)) * heat;
      });
    }
    function draw() {
      const query = filter.value.toLowerCase();
      const shown = graph.nodes.map((node) => node.id.toLowerCase().includes(query));
      const visible = spots.filter((_, i) => shown[i]);
      const xs = visible.map((spot) => spot.x);
      const ys = visible.map((spot) => spot.y);
      const left = Math.min(0, ...xs) - 60;
      const top = Math.min(0, ...ys) - 40;
      view.setAttribute(
        "viewBox",
        `${left} ${top} ${Math.max(0, ...xs) + 60 - left} ${Math.max(0, ...ys) + 40 - top}`,
      );
      view.replaceChildren();
      for (const [a, b] of graph.edges)
        if (shown[a] && shown[b])
          view.append(
            svg("line", { x1: spots[a].x, y1: spots[a].y, x2: spots[b].x, y2: spots[b].y }),
          );
      graph.nodes.forEach((node, i) => {
        if (!shown[i]) return;
        const group = svg("g", { role: "link", tabindex: 0, "aria-label": node.label });
        if (node.id === current) group.setAttribute("aria-current", "page");
        const label = svg("text", { x: spots[i].x, y: spots[i].y + 18 });
        label.textContent = node.label;
        group.append(svg("circle", { cx: spots[i].x, cy: spots[i].y, r: 5 }), label);
        group.addEventListener("click", () => open(node.id));
        group.addEventListener("keydown", (event) => event.key === "Enter" && open(node.id));
        view.append(group);
      });
    }
    filter.addEventListener("input", draw);
    filter.focus();
    draw();
  }

  if (source.encrypted) unlock(source);
  else start(source);
})();
