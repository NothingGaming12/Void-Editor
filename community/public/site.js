// Small helpers. Every page works without them.
"use strict";

// One sound at a time, with its progress round the button.
const player = new Audio();
let playing = null;
const label = (button, on) => button.setAttribute("aria-label", button.getAttribute("aria-label").replace(/^\w+/, on ? "Pause" : "Play"));
function stop() {
  if (!playing) return;
  playing.classList.remove("on");
  playing.style.removeProperty("--done");
  label(playing, false);
  playing = null;
}
player.addEventListener("timeupdate", () => {
  if (playing && player.duration) playing.style.setProperty("--done", `${(100 * player.currentTime) / player.duration}%`);
});
player.addEventListener("ended", stop);
for (const button of document.querySelectorAll("button.play")) {
  button.hidden = false;
  button.addEventListener("click", () => {
    if (playing === button) {
      player.pause();
      return stop();
    }
    stop();
    playing = button;
    button.classList.remove("broken");
    button.classList.add("on");
    label(button, true);
    player.src = button.dataset.sound;
    player.play().catch((e) => {
      if (playing !== button || e.name === "AbortError") return;
      button.classList.add("broken");
      stop();
    });
  });
}

// Ask before anything that cannot be undone.
for (const form of document.querySelectorAll("form[data-confirm]"))
  form.addEventListener("submit", (e) => {
    if (!confirm(form.dataset.confirm)) e.preventDefault();
  });

// Uploading: say at once when a file is too large, and that work is going on.
for (const form of document.querySelectorAll("form[data-max]")) {
  const file = form.elements.file;
  const check = () => {
    const over = file.files[0]?.size > Number(form.dataset.max);
    file.setCustomValidity(over ? "This file is too large." : "");
    return !over;
  };
  file.addEventListener("change", () => {
    if (!check()) return file.reportValidity();
    const name = file.files[0]?.name ?? "";
    if (name.endsWith(".toml")) form.querySelector("[value=theme]").checked = true;
    else if (name) form.querySelector("[value=sound]").checked = true;
    if (!form.elements.title.value) form.elements.title.value = name.replace(/\.\w+$/, "").replace(/[_-]+/g, " ").slice(0, 60);
  });
  form.addEventListener("submit", () => {
    const button = form.querySelector("button.main");
    button.disabled = true;
    button.textContent = "Uploading and checking";
  });
}
// Coming back with the browser's Back button must not leave it stuck.
addEventListener("pageshow", (e) => e.persisted && location.reload());
