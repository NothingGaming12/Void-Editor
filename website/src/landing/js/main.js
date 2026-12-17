/* Void Editor landing page. Progressive enhancement only: without this script
   every section, link and command is already on the page. The only thing kept
   in the browser is the entry gate's "seen" flag in sessionStorage (gone when
   the browser closes); no cookies, nothing else. */
(function () {
  "use strict";
  var doc = document.documentElement;
  var reduce = VOID.reduce;
  var $ = function (s, r) { return (r || document).querySelector(s); };
  var $$ = function (s, r) { return Array.prototype.slice.call((r || document).querySelectorAll(s)); };

  VOID.bindCopy();

  /* ---------------------------------------------------------- the entry gate */
  // The inline script in <head> puts "gate" on <html> for the first plain visit
  // to / in this browser session on a wide screen; CSS then shows #gate from the
  // first paint. This makes it a working modal: the page behind is inert and
  // does not scroll, Tab stays on the two buttons, Escape skips. Enter or skip
  // is remembered in sessionStorage ("void-gate"), nothing else is stored.
  //
  // Enter: the logo falls toward you in whole-number steps (crisp, nearest
  // pixels) until its dark centre fills the window; that darkness then breaks
  // into square blocks from the middle out, and the hero logo underneath
  // steps back down from 4x to its place. All of it is Web Animations with
  // stepped timing; with reduced motion the gate simply fades.
  (function () {
    var gate = $("#gate");
    if (!gate || !doc.classList.contains("gate")) {
      if (gate) gate.parentNode.removeChild(gate);
      return;
    }
    doc.classList.add("gate-ready");
    var enterBtn = $("#gate-enter"), skipBtn = $("#gate-skip");
    var box = $(".gate-logo-box", gate), logo = $(".gate-logo", gate), blocks = $(".gate-blocks", gate);
    var behind = $$("body > *").filter(function (el) { return el !== gate && el.tagName !== "SCRIPT"; });
    var busy = false, unit = 8; // CSS px per logo pixel
    var byKey = true; // closed from the keyboard: show the focus ring where focus lands
    behind.forEach(function (el) { el.setAttribute("inert", ""); });

    // the logo at the largest whole physical-pixel scale that fits, on whole pixels
    function fit() {
      if (busy) return;
      var dpr = window.devicePixelRatio || 1;
      var want = Math.min(window.innerHeight * 0.34, window.innerWidth * 0.3, 320);
      var k = Math.max(2, Math.floor((want * dpr) / 32));
      unit = k / dpr;
      logo.style.width = logo.style.height = 32 * unit + "px";
      box.style.transform = "";
      var r = box.getBoundingClientRect();
      var dx = Math.round(r.left * dpr) / dpr - r.left, dy = Math.round(r.top * dpr) / dpr - r.top;
      box.style.transform = dx || dy ? "translate(" + dx + "px," + dy + "px)" : "";
    }
    fit();
    window.addEventListener("resize", fit);
    try { enterBtn.focus({ preventScroll: true }); } catch (e) { enterBtn.focus(); }

    function remember() {
      try { sessionStorage.setItem("void-gate", "1"); } catch (e) { /* storage blocked: the inline script never shows the gate then */ }
    }
    function done() {
      window.removeEventListener("resize", fit);
      document.removeEventListener("keydown", keys, true);
      behind.forEach(function (el) { el.removeAttribute("inert"); });
      doc.classList.remove("gate", "gate-run", "gate-hole");
      if (gate.parentNode) gate.parentNode.removeChild(gate);
      // focus goes to the top of the page: the main download button
      var to = $("#dl-main");
      if (to) { try { to.focus({ preventScroll: true, focusVisible: byKey }); } catch (e) { to.focus(); } }
    }
    function skip() {
      if (busy) return;
      busy = true;
      remember();
      done();
    }
    function keys(e) {
      if (e.key === "Tab") {
        e.preventDefault();
        if (busy) return;
        var f = [enterBtn, skipBtn], i = f.indexOf(document.activeElement);
        f[(i + (e.shiftKey ? -1 : 1) + f.length) % f.length].focus();
      } else if (e.key === "Escape" && !busy) {
        e.preventDefault();
        skip();
      }
    }
    document.addEventListener("keydown", keys, true);
    skipBtn.addEventListener("click", function (e) { byKey = e.detail === 0; skip(); });
    enterBtn.addEventListener("click", function (e) {
      if (busy) return;
      byKey = e.detail === 0; // a click from Enter or Space has no click count
      busy = true;
      remember();
      gate.classList.add("run");
      doc.classList.add("gate-run");
      if (reduce.matches || typeof gate.animate !== "function") {
        doc.classList.remove("gate");
        if (typeof gate.animate !== "function") return done();
        gate.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 180, easing: "ease-out", fill: "forwards" }).onfinish = done;
        return;
      }
      fall();
    });

    var STEP = "steps(1, end)";
    function fall() {
      var ZOOM = 640, OPEN = 600, FRAME = 1000 / 24; // ms; the blocks move on a 24 fps grid
      var dpr = window.devicePixelRatio || 1;
      var W = gate.clientWidth, H = gate.clientHeight, g = gate.getBoundingClientRect();

      // 1. the words go in two steps
      $$(".gate-txt", gate).forEach(function (el) {
        el.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 110, easing: "steps(2, end)", fill: "forwards" });
      });

      // 2. the logo falls toward you around the hole's centre (the corner of
      // logo pixels 16,14). Its flat dark centre reaches 4 logo pixels left and
      // right of that point and 2 up and down: scale until that covers the window.
      var r = logo.getBoundingClientRect();
      var ox = r.left - g.left + 16 * unit, oy = r.top - g.top + 14 * unit;
      var top = Math.ceil(Math.max(Math.max(ox, W - ox) / 4, Math.max(oy, H - oy) / 2) / unit);
      var seq = [1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64, 96, 128].filter(function (m) { return m * 1.3 < top; });
      seq.push(top);
      var n = seq.length - 1, frames = [];
      seq.forEach(function (m, i) {
        // each step a little shorter than the last: it speeds up as it falls
        var at = i === 0 ? 0 : 0.1 + 0.8 * (1 - Math.pow(1 - i / n, 1.7));
        frames.push({ transform: "scale(" + m + ")", offset: at, easing: STEP });
      });
      frames.push({ transform: "scale(" + top + ")", offset: 1 });
      logo.style.willChange = "transform";
      logo.animate(frames, { duration: ZOOM, fill: "forwards" });

      // 3. at the bottom of the fall the window is the hole's colour; swap the
      // logo for a grid of blocks of that colour and the page for the backdrop
      var hero = $(".hero .logo"), wrap = $(".hero .logo-wrap");
      var hr = hero.getBoundingClientRect(), wr = wrap.getBoundingClientRect();
      var hu = hr.width / 32;
      var cx = hr.left - g.left + 16 * hu, cy = hr.top - g.top + 14 * hu;
      var B = Math.round(Math.max(40, Math.min(72, W / 28)) * dpr) / dpr;
      var x0 = cx - Math.ceil(cx / B) * B, y0 = cy - Math.ceil(cy / B) * B;
      var list = [], far = 0, x, y;
      for (y = y0; y < H; y += B) {
        for (x = x0; x < W; x += B) {
          var d = Math.sqrt(Math.pow(x + B / 2 - cx, 2) + Math.pow((y + B / 2 - cy) * 1.25, 2));
          far = Math.max(far, d);
          list.push({ x: x, y: y, d: d });
        }
      }
      var frag = document.createDocumentFragment();
      list.forEach(function (b) {
        var el = document.createElement("i");
        el.style.left = b.x + "px";
        el.style.top = b.y + "px";
        el.style.width = el.style.height = B + "px";
        var when = (0.74 * (b.d / far) + 0.26 * Math.random()) * (OPEN - FRAME);
        el.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 1, delay: ZOOM + Math.round(when / FRAME) * FRAME, fill: "both" });
        frag.appendChild(el);
      });
      blocks.appendChild(frag);
      blocks.animate([{ visibility: "hidden" }, { visibility: "visible" }], { duration: 1, delay: ZOOM, fill: "both" });
      logo.animate([{ visibility: "visible" }, { visibility: "hidden" }], { duration: 1, delay: ZOOM, fill: "forwards" });
      var bg = getComputedStyle(gate).backgroundColor;
      gate.animate([{ backgroundColor: bg }, { backgroundColor: "transparent" }], { duration: 1, delay: ZOOM, fill: "forwards" })
        .finished.then(function () { doc.classList.remove("gate"); doc.classList.add("gate-hole"); }); // the hero's words rise from here

      // 4. the hero logo, first seen as its own dark centre at 4x, steps back to 1x
      wrap.style.transformOrigin = (cx + g.left - wr.left) + "px " + (cy + g.top - wr.top) + "px";
      wrap.animate([
        { transform: "scale(4)", easing: STEP },
        { transform: "scale(3)", offset: 0.3, easing: STEP },
        { transform: "scale(2)", offset: 0.56, easing: STEP },
        { transform: "scale(1)", offset: 0.8 },
        { transform: "scale(1)" }
      ], { duration: 420, delay: ZOOM + FRAME, fill: "backwards" });

      gate.animate([{ opacity: 1 }, { opacity: 1 }], { duration: ZOOM + OPEN + 40 }).finished.then(function () {
        wrap.style.transformOrigin = "";
        done();
      });
    }
  })();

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
