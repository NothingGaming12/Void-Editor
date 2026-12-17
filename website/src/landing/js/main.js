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
  // does not scroll, Tab stays on the button, Escape closes it at once. Enter is
  // remembered in sessionStorage ("void-gate"), nothing else is stored.
  //
  // Enter plays a boot sequence of about 3.6 s, all of it driven from one clock
  // (a Web Animation), so every frame is a pure function of the time:
  //   0     press: the button inverts, the logo splits into thin sliding slices
  //         with teal and pink copies behind; the words glitch and cut out
  //   520   TV off: scanlines and a flicker; the logo squashes into a bright
  //         line that shrinks away; a block cursor blinks
  //   1050  the boot log types itself, mauve prompts, pale green "ok"s
  //   2800  glitch burst: the log slices apart, a mauve line sweeps down
  //   3100  CRT on: a bright line in the middle opens up onto the page, the
  //         hero logo jitters and locks into place, the hero words rise
  // Escape, Space, Enter or a click during it jumps to the finished page.
  // With reduced motion the gate only fades (200 ms).
  (function () {
    var gate = $("#gate");
    if (!gate || !doc.classList.contains("gate")) {
      if (gate) gate.parentNode.removeChild(gate);
      return;
    }
    doc.classList.add("gate-ready");
    var enterBtn = $("#gate-enter"), fx = $(".gate-fx", gate);
    var card = $(".gate-card", gate), box = $(".gate-logo-box", gate), logo = $(".gate-logo", gate), term = $(".gate-term", gate);
    var behind = $$("body > *").filter(function (el) { return el !== gate && el.tagName !== "SCRIPT"; });
    var state = 0; // 0 waiting, 1 playing, 2 done
    var unit = 8, byKey = true, raf = 0, clock = null, cleanup = [];
    behind.forEach(function (el) { el.setAttribute("inert", ""); });

    // the logo at the largest whole physical-pixel scale near a fifth of the
    // height (19 of its 32 rows are art), on whole pixels
    function fit() {
      if (state) return;
      var dpr = window.devicePixelRatio || 1;
      var want = Math.min((window.innerHeight * 0.2) / 19, (window.innerWidth * 0.3) / 32);
      var k = Math.max(2, Math.floor(want * dpr));
      unit = k / dpr;
      logo.style.width = logo.style.height = 32 * unit + "px";
      logo.style.margin = -6 * unit + "px 0 " + -7 * unit + "px";
      box.style.transform = "";
      var r = box.getBoundingClientRect();
      var dx = Math.round(r.left * dpr) / dpr - r.left, dy = Math.round(r.top * dpr) / dpr - r.top;
      box.style.transform = dx || dy ? "translate(" + dx + "px," + dy + "px)" : "";
    }
    fit();
    window.addEventListener("resize", fit);
    try { enterBtn.focus({ preventScroll: true }); } catch (e) { enterBtn.focus(); }

    // the boot log's "ok"s line up: pad each dot leader to one column
    var lines = $$(".gt-l", term);
    (function () {
      var col = 0;
      lines.forEach(function (l) {
        var d = $(".gt-dots", l);
        if (d) col = Math.max(col, l.textContent.length - d.textContent.length + 8);
      });
      lines.forEach(function (l) {
        var d = $(".gt-dots", l);
        if (d) d.textContent = new Array(col - (l.textContent.length - d.textContent.length) + 1).join(".");
      });
    })();

    function remember() {
      try { sessionStorage.setItem("void-gate", "1"); } catch (e) { /* storage blocked: the inline script never shows the gate then */ }
    }
    function done() {
      if (state === 3) return;
      state = 3;
      cancelAnimationFrame(raf);
      cleanup.forEach(function (f) { f(); });
      window.removeEventListener("resize", fit);
      document.removeEventListener("keydown", keys, true);
      behind.forEach(function (el) { el.removeAttribute("inert"); });
      doc.classList.remove("gate", "gate-run");
      if (gate.parentNode) gate.parentNode.removeChild(gate);
      // focus goes to the top of the page: the main download button
      var to = $("#dl-main");
      if (to) { try { to.focus({ preventScroll: true, focusVisible: byKey }); } catch (e) { to.focus(); } }
    }
    function skip() {
      if (state) return;
      state = 2;
      remember();
      done();
    }
    // the rest of the sequence at once, the hero already in place
    function fastForward() {
      if (state !== 1) return;
      doc.classList.remove("gate");
      done();
      $$(".hero .rise, .hero .logo").forEach(function (el) {
        if (el.getAnimations) el.getAnimations().forEach(function (a) { try { a.finish(); } catch (e) { /* infinite: leave it */ } });
      });
    }
    function keys(e) {
      if (state === 1) {
        if (e.key === "Tab") e.preventDefault();
        else if ((e.key === "Escape" || e.key === " " || e.key === "Enter") && !e.repeat) { e.preventDefault(); fastForward(); }
        return;
      }
      if (state !== 0) return;
      if (e.key === "Tab") {
        e.preventDefault();
        enterBtn.focus();
      } else if (e.key === "Escape") {
        e.preventDefault();
        byKey = true;
        skip();
      }
    }
    document.addEventListener("keydown", keys, true);
    enterBtn.addEventListener("click", function (e) {
      if (state) return;
      state = 1;
      byKey = e.detail === 0; // a click from Enter or Space has no click count
      remember();
      gate.classList.add("run");
      doc.classList.add("gate-run");
      if (reduce.matches || typeof gate.animate !== "function") {
        state = 2;
        doc.classList.remove("gate");
        if (typeof gate.animate !== "function") return done();
        gate.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 200, easing: "ease-out", fill: "forwards" }).onfinish = done;
        return;
      }
      boot();
    });

    /* ---- the boot sequence ---- */
    // a fixed pseudo-random number in [0, 1) for two integers: the same frame
    // always looks the same
    function hash(a, b) {
      var h = (Math.imul(a | 0, 374761393) + Math.imul(b | 0, 668265263)) | 0;
      h = Math.imul(h ^ (h >>> 13), 1274126177);
      return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
    }
    function clamp01(x) { return x < 0 ? 0 : x > 1 ? 1 : x; }
    function span(t, a, b) { return clamp01((t - a) / (b - a)); }
    function outCubic(p) { return 1 - Math.pow(1 - p, 3); }
    function outExpo(p) { return p >= 1 ? 1 : 1 - Math.pow(2, -10 * p); }
    function el(cls, parent) {
      var e = document.createElement("div");
      e.className = cls;
      (parent || fx).appendChild(e);
      return e;
    }

    // Thin horizontal slices of an element that slide sideways, over two copies
    // of it in teal and pink: the glitch. Copies sit in `layer` exactly over the
    // original; mode() picks what shows: "src" the original, "fx" the glitch,
    // "off" neither. `rows` cuts an image along its own pixel rows.
    function Glitch(src, layer, seed, rows) {
      var dpr = window.devicePixelRatio || 1;
      var g = layer.getBoundingClientRect(), r = src.getBoundingClientRect();
      var all = [], bands = [], tints = [], mode = "";
      function put(e) {
        e.removeAttribute("id");
        e.setAttribute("aria-hidden", "true");
        if (e.tagName === "BUTTON") e.tabIndex = -1;
        var s = e.style;
        s.position = "absolute";
        s.left = r.left - g.left + "px";
        s.top = r.top - g.top + "px";
        s.width = r.width + "px";
        s.height = r.height + "px";
        s.margin = "0";
        s.minWidth = "0";
        s.transform = "none";
        s.animation = "none";
        s.transition = "none";
        s.visibility = "hidden";
        layer.appendChild(e);
        all.push(e);
        return e;
      }
      ["teal", "pink"].forEach(function (c) {
        var e;
        if (rows) { // an image: its silhouette in the tint, drawn on a 32 px canvas
          e = document.createElement("canvas");
          e.width = e.height = 32;
          e.className = "pixel";
          var x = e.getContext("2d");
          x.imageSmoothingEnabled = false;
          x.drawImage(src, 0, 0, 32, 32);
          x.globalCompositeOperation = "source-in";
          x.fillStyle = getComputedStyle(doc).getPropertyValue("--p-" + c).trim();
          x.fillRect(0, 0, 32, 32);
        } else {
          e = src.cloneNode(true);
          e.classList.add("gfx-tint");
          e.style.setProperty("--tint", "var(--p-" + c + ")");
        }
        tints.push(put(e));
      });
      // cut lines in whole physical pixels (whole logo pixels for an image)
      var step = rows ? r.height / rows : 1 / dpr, n = Math.round(r.height / step), cuts = [0], at = 0, i = 0;
      while (at < n) {
        at = Math.min(n, at + Math.max(1, Math.round(n * (rows ? 0.03 + hash(i++, seed) * 0.07 : 0.04 + hash(i++, seed) * 0.12))));
        cuts.push(at);
      }
      for (i = 0; i < cuts.length - 1; i++) {
        var b = put(src.cloneNode(true));
        b.style.clipPath = "inset(" + cuts[i] * step + "px 0 " + (n - cuts[i + 1]) * step + "px 0)";
        bands.push(b);
      }
      // moves snap to whole physical pixels, or to whole logo pixels for an image
      var q = rows ? r.height / rows : 1 / dpr;
      function px(v) { return Math.round(v / q) * q; }
      return {
        q: q,
        mode: function (m) {
          if (m === mode) return;
          mode = m;
          all.forEach(function (e) { e.style.visibility = m === "fx" ? "visible" : "hidden"; });
          src.style.visibility = m === "src" ? "" : "hidden";
        },
        // amp: how far slices move (px); busy: the share of slices out of
        // place; split: how far the teal and pink copies sit off (px)
        set: function (t, amp, busy, split) {
          bands.forEach(function (b, i) {
            var len = 38 + hash(i, seed + 5) * 70; // each slice keeps its own irregular beat
            var st = Math.floor((t + hash(i, seed + 9) * 300) / len);
            var on = hash(i * 97 + st, seed) < busy;
            var dx = on ? (hash(st, i + seed * 13) * 2 - 1) * amp : 0;
            dx = px(dx);
            b.style.transform = dx ? "translate(" + dx + "px,0)" : "none";
          });
          var st2 = Math.floor(t / 53), off = Math.max(q, px(split * (0.6 + 0.4 * hash(st2, seed + 3))));
          var show = hash(st2, seed + 6) < 0.75 ? "1" : "0";
          tints[0].style.transform = "translate(" + -off + "px,0)";
          tints[1].style.transform = "translate(" + off + "px," + (hash(st2, seed + 4) < 0.3 ? q : 0) + "px)";
          tints[0].style.opacity = tints[1].style.opacity = show;
        },
        remove: function () {
          all.forEach(function (e) { if (e.parentNode) e.parentNode.removeChild(e); });
          src.style.visibility = "";
        }
      };
    }

    function boot() {
      var dpr = window.devicePixelRatio || 1;
      var H = gate.clientHeight;
      var T_TYPE = 1050, T_TYPED = 2660, T_BURST = 2800, T_OPEN = 3100, T_END = 3600;
      window.removeEventListener("resize", fit);

      // layers, bottom to top
      var heroLayer = el("gfx-layer");
      var panelTop = el("gfx-panel top"), panelBot = el("gfx-panel bot");
      var band = el("gfx-band"), edgeA = el("gfx-edge"), edgeB = el("gfx-edge");
      fx.appendChild(term);
      var layer = el("gfx-layer"), tv = el("gfx-tv"), sweep = el("gfx-sweep"), flash = el("gfx-flash"), scan = el("gfx-scan");

      // the gate's own words and logo, ready to glitch
      var gLogo = Glitch(logo, layer, 11, 32);
      var gWords = [$(".gate-sub", gate), $(".gate-h", gate), enterBtn].map(function (e, i) { return Glitch(e, layer, 23 + i * 7); });
      var gTerm = null, gHero = null;

      // the TV-off line, across the middle of the logo's art
      var lr = logo.getBoundingClientRect(), gr = gate.getBoundingClientRect();
      var lineY = Math.round((lr.top - gr.top + lr.height * 0.484) * dpr) / dpr;
      tv.style.left = lr.left - gr.left + lr.width * 0.06 + "px";
      tv.style.width = lr.width * 0.88 + "px";
      tv.style.top = lineY - 1 + "px";
      // a bright copy of the logo's shape that takes over as it squashes
      var glow = document.createElement("canvas");
      glow.width = glow.height = 32;
      glow.className = "pixel";
      (function (x) {
        x.imageSmoothingEnabled = false;
        x.drawImage(logo, 0, 0, 32, 32);
        x.globalCompositeOperation = "source-in";
        x.fillStyle = getComputedStyle(doc).getPropertyValue("--p-text").trim();
        x.fillRect(0, 0, 32, 32);
      })(glow.getContext("2d"));
      var gs = glow.style;
      gs.position = "absolute";
      gs.left = lr.left - gr.left + "px";
      gs.top = lr.top - gr.top + "px";
      gs.width = lr.width + "px";
      gs.height = lr.height + "px";
      gs.transformOrigin = "50% 48.4375%";
      gs.opacity = "0";
      layer.appendChild(glow);
      cleanup.push(function () { if (glow.parentNode) glow.parentNode.removeChild(glow); });

      // the boot log's timing: a time for every character, with uneven typing,
      // quick dot leaders, a beat before each "ok", then scaled to fit its slot
      var plan = [], tt = 0;
      lines.forEach(function (l, i) {
        var text = l.textContent, dots = $(".gt-dots", l), ok = $(".gt-ok", l);
        var d0 = dots ? text.indexOf(dots.textContent) : -1, k0 = ok ? text.lastIndexOf("ok") : -1;
        var times = [];
        tt += i ? 60 + hash(i, 71) * 110 : 0;
        for (var c = 0; c < text.length; c++) {
          var d;
          if (c < 2) d = c ? 0 : 20; // the prompt comes with the line
          else if (d0 >= 0 && c >= d0 && c < d0 + dots.textContent.length) d = 3.2;
          else if (c === k0) d = 80 + hash(i, 5) * 90;
          else if (c === k0 + 1) d = 0;
          else if (text.charAt(c) === "." && i === 0) d = 95; // "entering the void..."
          else d = 12 + hash(i * 131 + c, 9) * 24 + (hash(c, i + 40) < 0.05 ? 70 : 0);
          tt += d;
          times.push(tt);
        }
        plan.push(times);
      });
      var scale = (T_TYPED - T_TYPE) / tt;
      plan = plan.map(function (ts) { return ts.map(function (x) { return T_TYPE + x * scale; }); });
      var cur = $(".gt-cur", term);
      function typed(t) { // which line is being typed, and how many characters of each are out
        var at = 0, counts = plan.map(function (ts, i) {
          var n = 0;
          while (n < ts.length && ts[n] <= t) n++;
          if (n) at = i;
          return n;
        });
        return { at: at, counts: counts };
      }
      var lastShown = [];

      // The page keeps a scrollbar gutter (so nothing shifts when the
      // scrollbar comes back), and the browser paints that strip over any
      // fixed box. From the glitch burst on, trade it for the same width of
      // padding on the root: the page's layout is unchanged and the gate
      // covers the whole window, so the sweep and the opening reach the edge.
      // The log re-centres by half a gutter inside the glitch.
      var widened = false;
      function widen() {
        if (widened) return;
        widened = true;
        var gut = window.innerWidth - gate.clientWidth; // the root's clientWidth ignores a gutter under overflow:hidden
        if (gut > 0 && gut < 40) {
          doc.style.scrollbarGutter = "auto";
          doc.style.paddingRight = gut + "px";
        }
      }
      var opened = false, heroLogo = $(".hero .logo");
      cleanup.push(function () {
        gLogo.remove();
        gWords.forEach(function (g) { g.remove(); });
        if (gTerm) gTerm.remove();
        if (gHero) gHero.remove();
        if (heroLogo) heroLogo.style.visibility = "";
        doc.style.scrollbarGutter = doc.style.paddingRight = "";
      });

      function render(t) {
        // 1. press: invert the button for a moment; logo and words glitch
        enterBtn.classList.toggle("press", t < 110);
        if (t < 520) {
          gLogo.mode("fx");
          var burst = hash(Math.floor(t / 60), 3) < 0.25 ? 2 : 0; // in logo pixels
          gLogo.set(t, (1 + 2.5 * span(t, 0, 500) + burst) * unit, 0.16 + 0.4 * span(t, 0, 500), unit);
        } else {
          gLogo.mode("off");
        }
        gWords.forEach(function (g, i) {
          var a = 80 + i * 25;
          if (t < a) g.mode("src");
          else if (t < 300 + i * 20) { g.mode("fx"); g.set(t, 4 + 12 * span(t, a, 300), 0.3 + 0.35 * span(t, a, 300), 1.5 + span(t, a, 300)); }
          else if (t < 400 + i * 15) { // cutting out: on and off for a few frames
            var on = hash(Math.floor(t / 33), 17 + i) < 0.45;
            g.mode(on ? "fx" : "off");
            if (on) g.set(t, 18, 0.7, 3);
          } else g.mode("off");
        });

        // 2. TV off: the logo squashes into a bright line, which shrinks away
        if (t >= 520 && t < 720) {
          var p = span(t, 520, 720), sy = 1 - 0.99 * p * p * p;
          logo.style.visibility = "visible";
          logo.style.transform = gs.transform = "scale(" + (1 + 0.08 * p) + "," + sy + ")";
          gs.opacity = String(Math.min(1, p * 1.6));
        } else if (t >= 720) {
          logo.style.visibility = "hidden";
          gs.opacity = "0";
        }
        // from here the card shows nothing: hide all of it, so removing the
        // scrollbar gutter at the burst moves nothing visible (CLS 0)
        card.style.visibility = t >= 720 ? "hidden" : "";
        var tvOn = t >= 640 && t < 960;
        tv.style.opacity = tvOn ? String(t < 720 ? span(t, 640, 720) : t < 900 ? 1 : 1 - span(t, 900, 960)) : "0";
        if (tvOn) tv.style.transform = "scaleX(" + (t < 720 ? 1 : Math.max(0.004, 1 - Math.pow(span(t, 720, 900), 2))) + ")";
        // the void: scanlines and a quick flicker
        scan.style.opacity = t < 500 ? "0" : t < T_OPEN + 40 ? "1" : String(1 - span(t, T_OPEN + 40, T_OPEN + 260));
        var fl = 0;
        if (t >= 500 && t < 640) fl = [0.09, 0, 0.05, 0, 0.035, 0, 0.02][Math.floor((t - 500) / 20)] || 0;

        // 3. the boot log
        if (t >= 880 && t < T_BURST + 250) {
          term.style.visibility = "visible";
          var ty = typed(t);
          ty.counts.forEach(function (n, i) {
            if (lastShown[i] !== n) {
              lastShown[i] = n;
              lines[i].style.clipPath = "inset(0 calc(100% - " + n + "ch) 0 0)";
            }
          });
          var n = ty.counts[ty.at], ts = plan[ty.at];
          var fresh = n && t - ts[n - 1] < 140 && n < ts.length;
          var blink = fresh || Math.floor((t - 880) / 265) % 2 === 0;
          cur.style.opacity = blink ? "1" : "0";
          cur.style.transform = "translate(" + n + "ch," + ty.at * 1.9 + "em)";
          // a faint flicker now and then
          term.style.opacity = hash(Math.floor(t / 45), 61) < 0.1 ? "0.84" : "1";
        } else if (t >= T_BURST + 250) {
          term.style.visibility = "hidden";
        }

        // 4. glitch burst: the log slices apart, a mauve line sweeps down
        if (t >= T_BURST && t < T_BURST + 250) {
          if (!gTerm) {
            widen();
            gTerm = Glitch(term, layer, 41);
          }
          var hard = hash(Math.floor(t / 40), 8) < 0.5;
          gTerm.mode(hash(Math.floor(t / 30), 77) < 0.12 ? "off" : "fx");
          gTerm.set(t, hard ? 44 : 14, hard ? 0.55 : 0.3, hard ? 4 : 2);
        } else if (gTerm) {
          gTerm.mode("off");
        }
        var sw = span(t, T_BURST + 40, T_BURST + 240);
        sweep.style.opacity = sw > 0 && sw < 1 ? "1" : "0";
        sweep.style.transform = "translateY(" + Math.round((-4 + (H + 50) * sw * sw) * dpr) / dpr + "px)";
        if (t >= T_BURST + 190 && t < T_BURST + 230) fl = 0.1;

        // 5. CRT on: a bright line opens onto the page
        if (t >= T_OPEN && !opened) {
          opened = true;
          widen();
          gate.classList.add("open");
          doc.classList.remove("gate"); // the hero's words start to rise
          if (heroLogo) {
            gHero = Glitch(heroLogo, heroLayer, 53, 32);
            gHero.mode("fx");
          }
        }
        if (opened) {
          var o = t < T_OPEN + 50 ? 0.003 : 0.003 + 0.997 * outExpo(span(t, T_OPEN + 50, T_OPEN + 450));
          panelTop.style.transform = panelBot.style.transform = "scaleY(" + (1 - o) + ")";
          band.style.transform = "scaleY(" + o + ")";
          var bo = t < T_OPEN + 50 ? 1 : 0.85 * (1 - outCubic(span(t, T_OPEN + 50, T_OPEN + 250)));
          band.style.opacity = String(bo);
          var half = (o * H) / 2, eo = String(t < T_OPEN + 40 ? 0 : 1 - span(t, T_OPEN + 180, T_OPEN + 380));

          edgeA.style.transform = "translateY(" + Math.round(-half * dpr) / dpr + "px)";
          edgeB.style.transform = "translateY(" + Math.round(half * dpr) / dpr + "px)";
          edgeA.style.opacity = edgeB.style.opacity = eo;
          if (gHero) {
            if (t < T_OPEN + 340) gHero.set(t, gHero.q * (3 * (1 - span(t, T_OPEN + 60, T_OPEN + 340)) + 1), 0.5 - 0.35 * span(t, T_OPEN, T_OPEN + 340), gHero.q);
            else gHero.mode("src");
          }
        }
        flash.style.opacity = String(fl);
      }

      clock = gate.animate([{ opacity: 1 }, { opacity: 1 }], { duration: T_END });
      clock.onfinish = function () { if (state === 1) done(); };
      // on click, not pointerdown: the gate takes the whole click, so nothing under it gets
      // it; added on the next tick, after the click on Enter has finished bubbling
      setTimeout(function () {
        gate.addEventListener("click", function (e) { e.preventDefault(); e.stopPropagation(); fastForward(); });
      }, 0);
      (function frame() {
        if (state !== 1) return;
        render(clock.currentTime || 0);
        raf = requestAnimationFrame(frame);
      })();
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
