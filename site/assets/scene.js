// Moving scenery behind the page. The still in site.css stays for small screens, for people who
// ask for less motion or less data, and wherever the video cannot play.
(() => {
  const calm = matchMedia("(prefers-reduced-motion: reduce)");
  if (calm.matches || navigator.connection?.saveData || !matchMedia("(min-width: 48rem)").matches) return;
  const video = document.createElement("video");
  video.className = "scenery";
  video.muted = video.loop = video.autoplay = video.playsInline = true;
  video.setAttribute("aria-hidden", "true");
  video.tabIndex = -1;
  video.src = "assets/game/scenery.mp4";
  const button = document.createElement("button");
  button.type = "button";
  button.className = "motion";
  const label = () => { button.textContent = video.paused ? "Play background" : "Pause background"; };
  video.addEventListener("play", label);
  video.addEventListener("pause", label);
  video.addEventListener("error", () => { video.remove(); button.remove(); });
  video.addEventListener("playing", () => video.classList.add("ready"), { once: true });
  button.addEventListener("click", () => (video.paused ? video.play().catch(label) : video.pause()));
  calm.addEventListener("change", () => calm.matches && video.pause());
  label();
  document.body.prepend(video);
  document.body.append(button);
  video.play().catch(label);
})();
