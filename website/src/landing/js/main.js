/* Void Editor landing page. Progressive enhancement only: without this script
   every section, link and command is already on the page. Nothing is stored in
   the browser: no cookies, no storage. */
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

  /* ---------------------------------------------------------- speed ramp: the dot rides the curve */
  // The dot walks the curve's own path (getPointAtLength), so it is on the line
  // at every moment. Its speed follows the idea of a slow-mo dip: full speed on
  // the flat parts, about a quarter of it at the bottom. It fades out at the
  // right end and back in at the left, so the loop has no jump. Only runs while
  // the card is on screen; with reduced motion the dot rests in the dip (CSS).
  $$(".ill-ramp").forEach(function (ill) {
    var path = $(".curve-line", ill), dot = $(".dot", ill);
    if (!path || !dot || typeof path.getTotalLength !== "function" || reduce.matches) return;
    var N = 240, PERIOD = 4600, FADE = 0.06, VB_W = 240, INSET = 10, TOP = 14;
    var len = path.getTotalLength(), pts = [], at = [0], total = 0, i;
    for (i = 0; i <= N; i++) pts.push(path.getPointAtLength((len * i) / N));
    for (i = 1; i <= N; i++) {
      var y = (pts[i].y + pts[i - 1].y) / 2; // 22 on the flat, 70 at the bottom
      var depth = Math.min(1, Math.max(0, (y - 22) / 48));
      total += 1 / (1 - 0.76 * Math.sqrt(depth)); // equal steps of path; slower the deeper
      at.push(total);
    }
    var raf = 0, start = 0;
    function place(now) {
      var f = ((now - start) % PERIOD) / PERIOD, want = f * total;
      var lo = 0, hi = N;
      while (hi - lo > 1) { var mid = (lo + hi) >> 1; if (at[mid] <= want) lo = mid; else hi = mid; }
      var k = (want - at[lo]) / (at[hi] - at[lo] || 1);
      var px = pts[lo].x + (pts[hi].x - pts[lo].x) * k, py = pts[lo].y + (pts[hi].y - pts[lo].y) * k;
      var sx = (ill.clientWidth - 2 * INSET) / VB_W; // the curve is stretched to the card's width
      dot.style.transform = "translate(" + (INSET + px * sx).toFixed(2) + "px," + (TOP + py).toFixed(2) + "px)";
      dot.style.opacity = String(Math.min(1, f / FADE, (1 - f) / FADE));
    }
    function frame(now) { place(now); raf = requestAnimationFrame(frame); }
    dot.classList.add("walk");
    place(0);
    ill.onLive = function (on) {
      if (on && !raf) { if (!start) start = performance.now(); raf = requestAnimationFrame(frame); }
      if (!on && raf) { cancelAnimationFrame(raf); raf = 0; }
    };
    ill.rampAt = function (t) { place(start + t); }; // for checking: the dot at t ms into the loop
  });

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
      entries.forEach(function (e) {
        e.target.classList.toggle("live", e.isIntersecting);
        if (e.target.onLive) e.target.onLive(e.isIntersecting);
      });
    }, { threshold: 0.2 });
    ills.forEach(function (el) { live.observe(el); });
  } else {
    ills.forEach(function (el) { el.classList.add("live"); if (el.onLive) el.onLive(true); });
  }

  /* ---------------------------------------------------------- the logo on whole physical pixels */
  // Like the app: draw the 32 px logo at the largest whole multiple that fits its
  // CSS slot in physical pixels, never at a fractional scale. The hero's logo
  // (data-fit) also shrinks until the whole hero, down to the "other ways" row,
  // fits the window on desktops and laptops; phones simply scroll.
  // The hero logo's file has 6 empty rows above the art and 7 below; its
  // margins take them out (see .logo), so only 19 of its 32 rows take up room.
  var hero = $(".hero"), heroInner = $(".hero-inner"), ROWS = 19 / 32;
  function fitSlot(img, slot) {
    if (!img.hasAttribute("data-fit") || !hero || !heroInner || window.innerWidth <= 760) return slot;
    var cs = getComputedStyle(hero);
    var avail = doc.clientHeight - (header ? header.offsetHeight : 0) -
      parseFloat(cs.paddingTop) - parseFloat(cs.paddingBottom);
    var rest = heroInner.offsetHeight - img.getBoundingClientRect().height * ROWS;
    return Math.min(slot, (avail - rest) / ROWS);
  }
  function snapLogos() {
    var dpr = window.devicePixelRatio || 1;
    $$("img[data-pixel]").forEach(function (img) {
      if (!img.dataset.slot) img.dataset.slot = img.getAttribute("width");
      img.style.width = img.style.height = img.style.margin = "";
      img.style.transform = "";
      var slot = fitSlot(img, img.getBoundingClientRect().width || +img.dataset.slot);
      // at least 3x (96 px): below that the hero scrolls rather than shrink further
      var k = Math.max(img.hasAttribute("data-fit") ? Math.ceil((96 * dpr) / 32) : 1, Math.floor((slot * dpr) / 32));
      var css = (k * 32) / dpr;
      img.style.width = css + "px";
      img.style.height = css + "px";
      if (img.hasAttribute("data-fit")) img.style.margin = (-6 * k) / dpr + "px 0 " + (-7 * k) / dpr + "px";
      // land on a whole physical pixel
      var r = img.getBoundingClientRect();
      var dx = Math.round(r.left * dpr) / dpr - r.left;
      var dy = Math.round(r.top * dpr) / dpr - r.top;
      img.style.transform = dx || dy ? "translate(" + dx + "px," + dy + "px)" : "";
    });
  }
  snapLogos();
  if (document.fonts && document.fonts.ready) document.fonts.ready.then(snapLogos);
  window.addEventListener("resize", debounce(snapLogos, 120));
  if (window.matchMedia) {
    try {
      window.matchMedia("(resolution: " + (window.devicePixelRatio || 1) + "dppx)").addEventListener("change", snapLogos);
    } catch (e) { /* old browsers */ }
  }

  /* ---------------------------------------------------------- screenshots: tilt and full-size view */
  // Each screenshot links to its full-size file (that is all there is without
  // JS); here it opens in a modal <dialog> instead. Esc, the close button or a
  // click outside the picture closes it, and focus goes back to the link.
  var lb = $("#lightbox");
  if (lb && typeof lb.showModal === "function") {
    var lbFig = $(".lb-fig", lb), lbCap = $(".lb-cap", lb), opener = null;
    var lbImg = document.createElement("img");
    lbImg.className = "lb-img";
    lbImg.decoding = "async";
    lbFig.insertBefore(lbImg, lbFig.firstChild);
    $$("a[data-lightbox]").forEach(function (a) {
      a.addEventListener("click", function (e) {
        if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return; // new tab etc.: the plain link
        e.preventDefault();
        var img = $("img", a), cap = a.parentNode.querySelector("figcaption");
        lbImg.width = +a.getAttribute("data-w");
        lbImg.height = +a.getAttribute("data-h");
        lbImg.alt = img ? img.alt : "";
        lbImg.src = a.getAttribute("href");
        lbCap.textContent = cap ? cap.textContent : "";
        opener = a;
        doc.classList.add("lb-open");
        lb.showModal();
      });
    });
    lb.addEventListener("click", function (e) {
      if (e.target === lb || e.target === lbImg || e.target === lbFig) lb.close();
    });
    lb.addEventListener("close", function () {
      doc.classList.remove("lb-open");
      if (opener) opener.focus();
      opener = null;
    });
  }
  // The large frame leans a little toward the pointer (mouse only, motion allowed).
  var tilt = $(".shot-main .shot-frame");
  var finePointer = window.matchMedia && window.matchMedia("(hover: hover) and (pointer: fine)");
  if (tilt && finePointer && finePointer.matches && !reduce.matches) {
    var tiltFrame = 0, rx = 0, ry = 0;
    var setTilt = function () {
      tiltFrame = 0;
      tilt.style.setProperty("--rx", rx.toFixed(2) + "deg");
      tilt.style.setProperty("--ry", ry.toFixed(2) + "deg");
    };
    tilt.addEventListener("pointermove", function (e) {
      var r = tilt.getBoundingClientRect();
      ry = ((e.clientX - r.left) / r.width - 0.5) * 4;
      rx = -((e.clientY - r.top) / r.height - 0.5) * 3;
      tilt.classList.add("tilting");
      if (!tiltFrame) tiltFrame = requestAnimationFrame(setTilt);
    });
    tilt.addEventListener("pointerleave", function () {
      tilt.classList.remove("tilting");
      rx = ry = 0;
      if (!tiltFrame) tiltFrame = requestAnimationFrame(setTilt);
    });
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
  // the source archives have no name on the page: take it from the link
  Object.keys(assets).forEach(function (k) {
    if (!assets[k].name) assets[k].name = decodeURIComponent((assets[k].url || "").split("/").pop() || "");
  });
  var version = ($("[data-version]") || {}).textContent;

  function setMain() {
    var btn = $("#dl-main"), label = $("#dl-label"), meta = $("#dl-meta");
    if (!btn) return;
    var a = os === "windows" ? assets.setup : os === "linux" ? assets.appimage : null;
    if (!a) return; // phones, macs and the rest: the neutral button scrolls to every option
    btn.setAttribute("href", a.url);
    label.textContent = os === "windows" ? "Download for Windows" : "Download for Linux (AppImage)";
    // the file it gives you and its size; the version is in the badge above
    meta.textContent = a.name + " · " + a.size;
    btn.setAttribute("data-file", a.name);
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
  // The built page carries release.json's version, date, links and sizes, and
  // they always work. This asks GitHub's API (the one other host this page
  // talks to; no cookies, nothing stored) for the latest release and refreshes
  // them in place: the version badge and every "v1.2.3", the release date, the
  // main Download button (link, file name, size), the "other ways" links, the
  // download cards, SHA256SUMS, the source archives and the commands that name
  // a file. /releases/latest never returns drafts or pre-releases. On any
  // failure (offline, rate limit, odd answer, files still uploading) the page
  // keeps what it has, silently. Exposed as VOID.release for checking only.
  var REPO_DL = /^https:\/\/github\.com\/NothingGaming12\/Void-Editor\/releases\/download\/v[^/]+\/[^/]+$/;
  var PATTERNS = { // key -> file name; a (\d...) group must be the release's version
    setup: /^void-editor-(\d+\.\d+\.\d+)-windows-x64-setup\.exe$/,
    zip: /^void-editor-(\d+\.\d+\.\d+)-windows-x64\.zip$/,
    appimage: /^void-editor-(\d+\.\d+\.\d+)-x86_64\.AppImage$/,
    sums: /^SHA256SUMS$/,
    manifest: /^SOURCE-MANIFEST\.txt$/,
    sources: /^void-editor-(\d+\.\d+\.\d+)-third-party-sources\.tar$/,
    appimage_sources: /^void-editor-(\d+\.\d+\.\d+)-appimage-sources\.tar$/
  };
  var BUILT = version; // release.json's version, as built into the page
  function mb(n) { return (n / 1048576).toFixed(1) + " MB"; }
  function cmp(a, b) {
    var pa = a.split("."), pb = b.split(".");
    for (var i = 0; i < 3; i++) {
      var x = parseInt(pa[i], 10) || 0, y = parseInt(pb[i], 10) || 0;
      if (x !== y) return x > y ? 1 : -1;
    }
    return 0;
  }
  // Apply one /releases/latest answer. Returns true when it changed the page.
  function useRelease(rel) {
    if (!rel || typeof rel !== "object" || rel.draft || rel.prerelease || !rel.tag_name) return false;
    var v = String(rel.tag_name).replace(/^v/, "");
    if (!/^\d+\.\d+\.\d+$/.test(v) || !BUILT || cmp(v, BUILT) < 0) return false; // never go back
    var found = {}, n = 0;
    (Array.isArray(rel.assets) ? rel.assets : []).forEach(function (a) {
      if (!a || typeof a.name !== "string" || typeof a.browser_download_url !== "string") return;
      if (!REPO_DL.test(a.browser_download_url) || !(a.size > 0)) return;
      Object.keys(PATTERNS).forEach(function (k) {
        var m = PATTERNS[k].exec(a.name);
        if (m && (m.length < 2 || m[1] === v) && !found[k]) {
          found[k] = { name: a.name, url: a.browser_download_url, size: mb(a.size) };
          n++;
        }
      });
    });
    if (!n) return false;
    // a newer release is only taken once its three downloads are all there
    if (v !== BUILT && !(found.setup && found.zip && found.appimage)) return false;
    var date = /^\d{4}-\d{2}-\d{2}/.test(rel.published_at || "") ? rel.published_at.slice(0, 10) : null;
    applyRelease(v, date, typeof rel.html_url === "string" ? rel.html_url : "", found);
    return true;
  }
  function checkRelease(url) {
    if (!window.fetch) return Promise.resolve(false);
    var ctl = window.AbortController ? new AbortController() : null;
    var timer = setTimeout(function () { if (ctl) ctl.abort(); }, 6000);
    return fetch(url, {
      headers: { Accept: "application/vnd.github+json" },
      credentials: "omit",
      referrerPolicy: "no-referrer",
      signal: ctl ? ctl.signal : undefined
    })
      .then(function (r) { return r.ok ? r.json() : null; })
      .then(function (rel) { clearTimeout(timer); return useRelease(rel); })
      .catch(function () { clearTimeout(timer); return false; });
  }
  function applyRelease(v, date, page, found) {
    Object.keys(found).forEach(function (k) {
      var old = assets[k], neu = found[k];
      if (!old) return; // a file this page has no place for
      $$('[data-asset="' + k + '"]').forEach(function (a) { a.setAttribute("href", neu.url); });
      $$('[data-asset-name="' + k + '"]').forEach(function (el) { el.textContent = neu.name; });
      $$('[data-asset-size="' + k + '"]').forEach(function (el) { el.textContent = neu.size; });
      if (old.name && old.name !== neu.name) {
        $$('[data-asset-of="' + k + '"]').forEach(function (el) {
          var swap = function (s) { return s.split(old.url).join(neu.url).split(old.name).join(neu.name); };
          if (el.hasAttribute("data-copy")) el.setAttribute("data-copy", swap(el.getAttribute("data-copy")));
          if (el.children.length === 0) el.textContent = swap(el.textContent);
        });
      }
      assets[k] = neu;
    });
    if (/^https:\/\/github\.com\/NothingGaming12\/Void-Editor\/releases\//.test(page)) {
      $$("[data-release-link]").forEach(function (a) { a.setAttribute("href", page); });
    }
    $$("[data-version]").forEach(function (el) { el.textContent = v; });
    if (date) $$("[data-date]").forEach(function (el) { el.textContent = date; });
    version = v;
    setMain();
  }
  VOID.release = { use: useRelease, check: checkRelease };
  if (version) checkRelease("https://api.github.com/repos/NothingGaming12/Void-Editor/releases/latest");

  function debounce(fn, ms) {
    var t;
    return function () { clearTimeout(t); t = setTimeout(fn, ms); };
  }
})();
