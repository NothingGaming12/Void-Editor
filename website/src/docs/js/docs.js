/* Void Editor docs: menu, copy buttons, heading links, contents highlight and search.
   Without this script every page and link still works. Nothing is stored. */
(function () {
  "use strict";
  var $ = function (s, r) { return (r || document).querySelector(s); };
  var $$ = function (s, r) { return Array.prototype.slice.call((r || document).querySelectorAll(s)); };

  VOID.bindCopy();

  /* ---------------------------------------------------------- mobile menu */
  var btn = $("#menu-btn"), side = $("#sidebar"), scrim = $("#scrim");
  btn.hidden = false;
  function setMenu(open) {
    btn.setAttribute("aria-expanded", open ? "true" : "false");
    side.classList.toggle("open", open);
    scrim.hidden = !open;
    if (open) {
      var cur = $('[aria-current="page"]', side) || $("a", side);
      if (cur) cur.focus({ preventScroll: true });
    }
  }
  btn.addEventListener("click", function () { setMenu(btn.getAttribute("aria-expanded") !== "true"); });
  scrim.addEventListener("click", function () { setMenu(false); });
  document.addEventListener("keydown", function (e) {
    if (e.key === "Escape" && side.classList.contains("open")) { setMenu(false); btn.focus(); }
  });
  var cur = $('[aria-current="page"]', side);
  if (cur && cur.scrollIntoView && window.innerWidth > 860) cur.scrollIntoView({ block: "nearest" });

  /* ---------------------------------------------------------- copy buttons on code */
  $$(".prose pre").forEach(function (pre) {
    pre.setAttribute("data-copy-scope", "");
    var b = document.createElement("button");
    b.type = "button";
    b.className = "copy-btn";
    b.setAttribute("data-copy", "");
    b.innerHTML = '<span class="copy-label">copy</span>';
    pre.appendChild(b);
  });

  /* ---------------------------------------------------------- heading links */
  $$(".prose h2[id], .prose h3[id], .prose h4[id]").forEach(function (h) {
    var a = document.createElement("a");
    a.className = "h-anchor";
    a.href = "#" + h.id;
    a.textContent = "#";
    a.setAttribute("aria-label", "Link to " + h.textContent);
    h.insertBefore(a, h.firstChild);
  });

  /* ---------------------------------------------------------- contents: highlight the section in view */
  var tocLinks = $$(".toc a");
  if (tocLinks.length && "IntersectionObserver" in window) {
    var byId = {};
    tocLinks.forEach(function (a) { byId[decodeURIComponent(a.hash.slice(1))] = a; });
    var heads = Object.keys(byId).map(function (id) { return document.getElementById(id); }).filter(Boolean);
    var visible = new Set();
    var io = new IntersectionObserver(function (entries) {
      entries.forEach(function (e) { e.isIntersecting ? visible.add(e.target) : visible.delete(e.target); });
      var top = null;
      heads.forEach(function (h) { if (!top && visible.has(h)) top = h; });
      if (!top) {
        // between headings: the last one above the fold
        heads.forEach(function (h) { if (h.getBoundingClientRect().top < 120) top = h; });
      }
      tocLinks.forEach(function (a) { a.classList.toggle("active", top && byId[top.id] === a); });
    }, { rootMargin: "-70px 0px -60% 0px" });
    heads.forEach(function (h) { io.observe(h); });
  }

  /* ---------------------------------------------------------- search over titles and headings */
  var wrap = $("#search"), q = $("#q"), list = $("#q-results");
  var index = window.VOID_DOCS_INDEX || [];
  if (!wrap || !index.length) return;
  wrap.hidden = false;
  var items = [];
  index.forEach(function (p) {
    items.push({ title: p.t, page: p.g, url: p.u, text: p.t, weight: 3 });
    p.h.forEach(function (h) { items.push({ title: h[0], page: p.t, url: p.u + "#" + h[1], text: h[0], weight: 1 }); });
  });
  function norm(s) { return s.toLowerCase().normalize("NFD").replace(/[̀-ͯ]/g, ""); }
  items.forEach(function (it) { it.n = norm(it.text); });
  function esc(s) { return s.replace(/[&<>"]/g, function (c) { return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]; }); }
  function mark(text, words) {
    var out = esc(text);
    words.forEach(function (w) {
      if (!w) return;
      var i = norm(text).indexOf(w);
      if (i < 0) return;
      var raw = text.slice(i, i + w.length);
      out = out.replace(esc(raw), "<mark>" + esc(raw) + "</mark>");
    });
    return out;
  }
  var sel = -1, shown = [];
  function render() {
    var words = norm(q.value).trim().split(/\s+/).filter(Boolean);
    if (!words.length) { close(); return; }
    shown = items
      .map(function (it) {
        var score = 0;
        for (var i = 0; i < words.length; i++) {
          var at = it.n.indexOf(words[i]);
          if (at < 0) return null;
          score += (at === 0 || it.n[at - 1] === " " ? 3 : 1) * it.weight;
        }
        return { it: it, score: score };
      })
      .filter(Boolean)
      .sort(function (a, b) { return b.score - a.score || a.it.text.length - b.it.text.length; })
      .slice(0, 8)
      .map(function (r) { return r.it; });
    sel = shown.length ? 0 : -1;
    list.innerHTML = shown.length
      ? shown.map(function (it, i) {
          return '<li role="option" id="qr-' + i + '" aria-selected="' + (i === sel) + '"><a href="' + esc(it.url) + '" tabindex="-1">' +
            mark(it.title, words) + '<span class="q-page">' + esc(it.page) + "</span></a></li>";
        }).join("")
      : '<li class="q-empty" role="presentation">Nothing found. Try another word.</li>';
    list.hidden = false;
    q.setAttribute("aria-expanded", "true");
    q.setAttribute("aria-activedescendant", sel >= 0 ? "qr-0" : "");
  }
  function move(d) {
    if (!shown.length) return;
    sel = (sel + d + shown.length) % shown.length;
    $$("li[role=option]", list).forEach(function (li, i) { li.setAttribute("aria-selected", i === sel ? "true" : "false"); });
    q.setAttribute("aria-activedescendant", "qr-" + sel);
    var li = $("#qr-" + sel);
    if (li) li.scrollIntoView({ block: "nearest" });
  }
  function close() {
    list.hidden = true;
    q.setAttribute("aria-expanded", "false");
    q.removeAttribute("aria-activedescendant");
  }
  q.addEventListener("input", render);
  q.addEventListener("focus", function () { if (q.value) render(); });
  q.addEventListener("keydown", function (e) {
    if (e.key === "ArrowDown") { e.preventDefault(); move(1); }
    else if (e.key === "ArrowUp") { e.preventDefault(); move(-1); }
    else if (e.key === "Enter" && sel >= 0 && shown[sel]) { e.preventDefault(); location.href = shown[sel].url; close(); }
    else if (e.key === "Escape") { if (!list.hidden) { close(); } else { q.value = ""; q.blur(); } }
  });
  document.addEventListener("click", function (e) { if (!wrap.contains(e.target)) close(); });
  document.addEventListener("keydown", function (e) {
    var t = e.target;
    var typing = t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.isContentEditable);
    if (e.key === "/" && !typing && !e.ctrlKey && !e.metaKey && !e.altKey) { e.preventDefault(); q.focus(); q.select(); }
  });
})();
