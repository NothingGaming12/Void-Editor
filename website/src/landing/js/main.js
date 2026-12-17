/* Void Editor landing page. Progressive enhancement only: without this script
   every section, link and command is already on the page. Nothing is stored. */
(function () {
  "use strict";
  var doc = document.documentElement;
  var reduce = VOID.reduce;
  var $ = function (s, r) { return (r || document).querySelector(s); };
  var $$ = function (s, r) { return Array.prototype.slice.call((r || document).querySelectorAll(s)); };

  VOID.bindCopy();

  /* ---------------------------------------------------------- header border on scroll */
  var header = $("#header");
  function onScroll() { header.classList.toggle("scrolled", window.scrollY > 8); }
  window.addEventListener("scroll", onScroll, { passive: true });
  onScroll();

  /* ---------------------------------------------------------- reveal and live illustrations */
  var reveals = $$(".reveal");
  if (!("IntersectionObserver" in window) || reduce.matches) {
    reveals.forEach(function (el) { el.classList.add("in"); });
  } else {
    var io = new IntersectionObserver(function (entries) {
      entries.forEach(function (e) {
        if (e.isIntersecting) {
          e.target.classList.add("in");
          io.unobserve(e.target);
        }
      });
    }, { rootMargin: "0px 0px -8% 0px", threshold: 0.08 });
    reveals.forEach(function (el) { io.observe(el); });
  }
  // feature illustrations only animate while on screen
  var ills = $$(".ill");
  if ("IntersectionObserver" in window) {
    var live = new IntersectionObserver(function (entries) {
      entries.forEach(function (e) { e.target.classList.toggle("live", e.isIntersecting); });
    }, { threshold: 0.2 });
    ills.forEach(function (el) { live.observe(el); });
  } else {
    ills.forEach(function (el) { el.classList.add("live"); });
  }

  /* ---------------------------------------------------------- the logo on whole physical pixels */
  // Like the app: draw the 32 px logo at the largest whole multiple that fits its
  // CSS slot in physical pixels, never at a fractional scale.
  function snapLogos() {
    var dpr = window.devicePixelRatio || 1;
    $$("img[data-pixel]").forEach(function (img) {
      if (!img.dataset.slot) img.dataset.slot = img.getAttribute("width");
      img.style.width = img.style.height = "";
      var slot = img.getBoundingClientRect().width || +img.dataset.slot;
      var k = Math.max(1, Math.floor((slot * dpr) / 32));
      var css = (k * 32) / dpr;
      img.style.width = css + "px";
      img.style.height = css + "px";
      // land on a whole physical pixel
      var r = img.getBoundingClientRect();
      var dx = Math.round(r.left * dpr) / dpr - r.left;
      var dy = Math.round(r.top * dpr) / dpr - r.top;
      img.style.transform = dx || dy ? "translate(" + dx + "px," + dy + "px)" : "";
    });
  }
  snapLogos();
  window.addEventListener("resize", debounce(snapLogos, 120));
  if (window.matchMedia) {
    try {
      window.matchMedia("(resolution: " + (window.devicePixelRatio || 1) + "dppx)").addEventListener("change", snapLogos);
    } catch (e) { /* old browsers */ }
  }

  /* ---------------------------------------------------------- hero parallax */
  var stage = $("#stage");
  var fine = window.matchMedia("(pointer: fine)");
  if (stage && fine.matches && !reduce.matches) {
    var hero = $(".hero"), raf = 0, mx = 0, my = 0;
    hero.addEventListener("pointermove", function (e) {
      var r = hero.getBoundingClientRect();
      mx = ((e.clientX - r.left) / r.width) * 2 - 1;
      my = ((e.clientY - r.top) / r.height) * 2 - 1;
      if (!raf) raf = requestAnimationFrame(function () {
        raf = 0;
        stage.style.setProperty("--mx", mx.toFixed(3));
        stage.style.setProperty("--my", my.toFixed(3));
      });
    });
    hero.addEventListener("pointerleave", function () {
      stage.style.setProperty("--mx", "0");
      stage.style.setProperty("--my", "0");
    });
  }
  // pause the hero's loops while it is off screen
  if (stage && "IntersectionObserver" in window) {
    new IntersectionObserver(function (entries) {
      stage.classList.toggle("paused", !entries[0].isIntersecting);
    }).observe(stage);
  }

  /* ---------------------------------------------------------- which system is this? */
  function detectOS() {
    var uad = navigator.userAgentData;
    var p = ((uad && uad.platform) || navigator.platform || "").toLowerCase();
    var ua = navigator.userAgent.toLowerCase();
    if (/android|iphone|ipad|ipod/.test(ua) || (uad && uad.mobile)) return "other";
    if (p.indexOf("win") === 0 || /windows nt/.test(ua)) return "windows";
    if (/linux|x11/.test(p) || (/linux/.test(ua) && !/cros/.test(ua))) return "linux";
    return "other";
  }
  var os = detectOS();
  var assets = {}; // key -> {name,url,size}
  $$("[data-asset]").forEach(function (a) {
    var k = a.getAttribute("data-asset");
    if (!assets[k]) assets[k] = { url: a.getAttribute("href") };
  });
  $$("[data-asset-name]").forEach(function (el) { assets[el.getAttribute("data-asset-name")].name = el.textContent; });
  $$("[data-asset-size]").forEach(function (el) { assets[el.getAttribute("data-asset-size")].size = el.textContent; });
  var version = ($("[data-version]") || {}).textContent;

  function setMain() {
    var btn = $("#dl-main"), label = $("#dl-label"), meta = $("#dl-meta");
    if (!btn) return;
    var a = os === "windows" ? assets.setup : os === "linux" ? assets.appimage : null;
    if (!a) return; // phones, macs and the rest: the neutral button scrolls to every option
    btn.setAttribute("href", a.url);
    label.textContent = os === "windows" ? "Download for Windows" : "Download for Linux (AppImage)";
    meta.textContent = "v" + version + " · " + a.size + " · " + (os === "windows" ? "installer, no admin rights" : "x86_64 AppImage");
    var card = $(os === "windows" ? "#file-setup" : "#file-appimage");
    if (card) card.classList.add("is-you");
  }
  setMain();

  /* ---------------------------------------------------------- terminal: tabs and typing */
  var term = $("#term");
  var tabs = $$('[role="tab"]', term);
  var panels = { "tab-win": $("#panel-win"), "tab-linux": $("#panel-linux") };
  function select(tab, focus) {
    tabs.forEach(function (t) {
      var on = t === tab;
      t.setAttribute("aria-selected", on ? "true" : "false");
      t.tabIndex = on ? 0 : -1;
      panels[t.id].hidden = !on;
    });
    if (focus) tab.focus();
    typePanel(panels[tab.id]);
  }
  tabs.forEach(function (t, i) {
    t.addEventListener("click", function () { select(t, false); });
    t.addEventListener("keydown", function (e) {
      var d = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
      if (e.key === "Home") d = -i;
      if (e.key === "End") d = tabs.length - 1 - i;
      if (d) { e.preventDefault(); select(tabs[(i + d + tabs.length) % tabs.length], true); }
    });
  });
  $$("[data-tab]").forEach(function (a) {
    a.addEventListener("click", function () {
      select(a.getAttribute("data-tab") === "linux" ? tabs[1] : tabs[0], false);
    });
  });

  var typed = new WeakSet();
  var termSeen = false;
  function typePanel(panel) {
    if (!termSeen || typed.has(panel) || reduce.matches) return;
    typed.add(panel);
    var lines = $$(".tl", panel);
    lines.forEach(function (l) { l.classList.add("pending"); });
    var i = 0;
    (function next() {
      if (i >= lines.length) return;
      var line = lines[i++];
      line.classList.remove("pending");
      var code = $("code", line);
      if (!code) { setTimeout(next, 140); return; }
      var full = code.textContent;
      // screen readers get the whole command at once
      var shown = document.createElement("span");
      shown.setAttribute("aria-hidden", "true");
      shown.className = "caret";
      code.setAttribute("aria-label", full);
      code.textContent = "";
      code.appendChild(shown);
      var n = 0;
      var step = Math.max(1, Math.round(full.length / 38));
      (function tick() {
        n = Math.min(full.length, n + step);
        shown.textContent = full.slice(0, n);
        if (n < full.length) {
          setTimeout(tick, 22 + Math.random() * 30);
        } else {
          code.removeAttribute("aria-label");
          code.textContent = full;
          setTimeout(next, 260);
        }
      })();
    })();
  }

  var startTab = os === "linux" ? tabs[1] : tabs[0];
  tabs.forEach(function (t) { panels[t.id].hidden = t !== startTab; });
  tabs.forEach(function (t) {
    var on = t === startTab;
    t.setAttribute("aria-selected", on ? "true" : "false");
    t.tabIndex = on ? 0 : -1;
  });
  if ("IntersectionObserver" in window && !reduce.matches) {
    var tio = new IntersectionObserver(function (entries) {
      if (entries[0].isIntersecting) {
        termSeen = true;
        tio.disconnect();
        typePanel(panels[$('[aria-selected="true"]', term).id]);
      }
    }, { threshold: 0.45 });
    tio.observe(term);
  }

  /* ---------------------------------------------------------- palette: copy and accent picker */
  $$(".swatch .sw-hex").forEach(function (el) { el.classList.add("copy-label"); });
  var dots = $$(".accent-dot");
  dots.forEach(function (b) {
    b.addEventListener("click", function () {
      var name = b.getAttribute("data-accent"), hover = b.getAttribute("data-hover");
      doc.style.setProperty("--accent", "var(--p-" + name + ")");
      doc.style.setProperty("--accent-hover", "var(--p-" + hover + ")");
      dots.forEach(function (d) { d.setAttribute("aria-pressed", d === b ? "true" : "false"); });
      VOID.announce("Accent: " + b.textContent.trim());
    });
  });

  /* ---------------------------------------------------------- newest release from GitHub */
  // The static links above are always valid. This asks GitHub's API (the one
  // other host this page talks to) whether a newer release exists, and if so
  // points the buttons at it. Any failure leaves the page as it is.
  var PATTERNS = {
    setup: /^void-editor-(.+)-windows-x64-setup\.exe$/,
    zip: /^void-editor-(.+)-windows-x64\.zip$/,
    appimage: /^void-editor-(.+)-x86_64\.AppImage$/,
    sums: /^SHA256SUMS$/
  };
  function mb(n) { return (n / 1048576).toFixed(1) + " MB"; }
  function newer(a, b) {
    var pa = a.split(/[.-]/), pb = b.split(/[.-]/);
    for (var i = 0; i < 3; i++) {
      var x = parseInt(pa[i], 10) || 0, y = parseInt(pb[i], 10) || 0;
      if (x !== y) return x > y;
    }
    return false;
  }
  if (window.fetch && version) {
    var ctl = window.AbortController ? new AbortController() : null;
    var timer = setTimeout(function () { if (ctl) ctl.abort(); }, 6000);
    fetch("https://api.github.com/repos/NothingGaming12/Void-Editor/releases/latest", {
      headers: { Accept: "application/vnd.github+json" },
      credentials: "omit",
      referrerPolicy: "no-referrer",
      signal: ctl ? ctl.signal : undefined
    })
      .then(function (r) { return r.ok ? r.json() : null; })
      .then(function (rel) {
        clearTimeout(timer);
        if (!rel || rel.draft || rel.prerelease || !rel.tag_name) return;
        var v = String(rel.tag_name).replace(/^v/, "");
        if (!/^\d+\.\d+\.\d+$/.test(v) || !newer(v, version)) return;
        var found = {};
        (rel.assets || []).forEach(function (a) {
          Object.keys(PATTERNS).forEach(function (k) {
            if (PATTERNS[k].test(a.name) && /^https:\/\/github\.com\//.test(a.browser_download_url)) {
              found[k] = { name: a.name, url: a.browser_download_url, size: mb(a.size) };
            }
          });
        });
        if (!found.setup || !found.zip || !found.appimage) return; // not complete yet: keep ours
        applyRelease(v, rel.html_url, found);
      })
      .catch(function () { clearTimeout(timer); });
  }
  function applyRelease(v, page, found) {
    Object.keys(found).forEach(function (k) {
      var old = assets[k], neu = found[k];
      if (!old) return;
      $$('[data-asset="' + k + '"]').forEach(function (a) { a.setAttribute("href", neu.url); });
      $$('[data-asset-name="' + k + '"]').forEach(function (el) { el.textContent = neu.name; });
      $$('[data-asset-size="' + k + '"]').forEach(function (el) { el.textContent = neu.size; });
      if (old.name) {
        $$('[data-asset-of="' + k + '"]').forEach(function (el) {
          var swap = function (s) { return s.split(old.url).join(neu.url).split(old.name).join(neu.name); };
          if (el.hasAttribute("data-copy")) el.setAttribute("data-copy", swap(el.getAttribute("data-copy")));
          if (el.children.length === 0) el.textContent = swap(el.textContent);
        });
      }
      assets[k] = neu;
    });
    if (/^https:\/\/github\.com\//.test(page)) {
      $$("[data-release-link]").forEach(function (a) { a.setAttribute("href", page); });
    }
    $$("[data-version]").forEach(function (el) { el.textContent = v; });
    $$("[data-date]").forEach(function (el) { el.textContent = "latest"; });
    version = v;
    setMain();
  }

  function debounce(fn, ms) {
    var t;
    return function () { clearTimeout(t); t = setTimeout(fn, ms); };
  }
})();
