/* Void Editor website: shared helpers. GPL-3.0-or-later. No tracking, no storage. */
"use strict";
var VOID = (function () {
  var reduce = window.matchMedia("(prefers-reduced-motion: reduce)");

  function copyText(text) {
    if (navigator.clipboard && window.isSecureContext) {
      return navigator.clipboard.writeText(text);
    }
    // http:// previews: the old way
    return new Promise(function (resolve, reject) {
      var t = document.createElement("textarea");
      t.value = text;
      t.setAttribute("readonly", "");
      t.style.position = "fixed";
      t.style.opacity = "0";
      document.body.appendChild(t);
      t.select();
      try {
        document.execCommand("copy") ? resolve() : reject(new Error("copy failed"));
      } catch (e) {
        reject(e);
      }
      document.body.removeChild(t);
    });
  }

  var live;
  function announce(msg) {
    if (!live) {
      live = document.createElement("div");
      live.className = "sr-only";
      live.setAttribute("aria-live", "polite");
      document.body.appendChild(live);
    }
    live.textContent = "";
    setTimeout(function () { live.textContent = msg; }, 30);
  }

  /** Copy button: shows "copied" for a moment. `label` is the element whose text changes. */
  function flash(btn, ok) {
    var label = btn.querySelector(".copy-label") || btn;
    var old = btn.getAttribute("data-label") || label.textContent;
    btn.setAttribute("data-label", old);
    label.textContent = ok ? "copied" : "press Ctrl+C";
    btn.classList.toggle("ok", ok);
    announce(ok ? "Copied to the clipboard" : "Could not copy");
    clearTimeout(btn._t);
    btn._t = setTimeout(function () {
      label.textContent = old;
      btn.classList.remove("ok");
    }, 1400);
  }

  function bindCopy(root) {
    (root || document).addEventListener("click", function (e) {
      var btn = e.target.closest("[data-copy]");
      if (!btn) return;
      var text = btn.getAttribute("data-copy");
      if (!text) {
        var src = btn.closest("[data-copy-scope]");
        var code = src && src.querySelector("code");
        text = code ? code.textContent : "";
      }
      copyText(text).then(function () { flash(btn, true); }, function () { flash(btn, false); });
    });
  }

  return { reduce: reduce, copyText: copyText, flash: flash, bindCopy: bindCopy, announce: announce };
})();
