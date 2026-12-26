// Home and Download pages: ask GitHub whether a release exists, then point the buttons at its files.
// Until that answer arrives (or without JavaScript) every button leads to a page that exists.
"use strict";

const REPO = "Thomasc33/free-realms-revival";
const FILES = `https://github.com/${REPO}/releases/latest/download/`;
const SYSTEMS = {
  windows: ["Windows", "FreeRealmsRevival-Setup-x64.exe", "For Windows 10 and 11, 64-bit."],
  linux: ["Linux", "FreeRealmsRevival-x86_64.AppImage", "Experimental. The launcher is made for Linux, the game runs in Wine."],
  linuxArm: ["Linux on ARM", "FreeRealmsRevival-aarch64.AppImage", "Experimental. You must install a Wine that runs PC programs yourself."],
};

function visitorSystem() {
  const agent = navigator.userAgent;
  // An iPad says it is a Mac, but no Mac has a touch screen.
  if (/Android|iPhone|iPad|iPod|Mobile/i.test(agent) || (/Macintosh/.test(agent) && navigator.maxTouchPoints > 1)) return "phone";
  if (/Windows/.test(agent)) return "windows";
  if (/Macintosh/.test(agent)) return "mac";
  if (/Linux/.test(agent) && !/CrOS/.test(agent)) return "linux";
  return "other";
}

// Browsers on ARM Linux often say x86_64. Some tell the truth when asked; else the player gets the PC file.
async function isArm() {
  if (/aarch64|arm64/i.test(navigator.userAgent)) return true;
  try {
    return (await navigator.userAgentData.getHighEntropyValues(["architecture"])).architecture === "arm";
  } catch {
    return false;
  }
}

// {state: "ready", version, assets} | {state: "none"} | {state: "unknown"}
async function latestRelease() {
  try {
    const reply = await fetch(`https://api.github.com/repos/${REPO}/releases/latest`, {
      headers: { Accept: "application/vnd.github+json" },
      referrerPolicy: "no-referrer",
      signal: AbortSignal.timeout(8000),
    });
    if (reply.status === 404) return { state: "none" };
    if (!reply.ok) return { state: "unknown" };
    const release = await reply.json();
    const version = /^v\d+\.\d+\.\d+[\w.-]{0,20}$/.test(release.tag_name) ? release.tag_name : "";
    return { state: "ready", version, assets: new Set(release.assets.map((asset) => asset.name)) };
  } catch {
    return { state: "unknown" };
  }
}

function showHome(system, release) {
  const button = document.getElementById("download");
  const note = document.getElementById("download-note");
  if (release.state === "none") {
    button.textContent = "Coming soon";
    button.classList.add("waiting");
    note.textContent = "The first version is not out yet. We are getting it ready.";
    return;
  }
  if (system === "phone") {
    note.textContent = "You need a computer to play: Windows, or Mac and Linux, which are experimental. A first version for iPhone and iPad is in a small private test, by invitation only. The Download page says how to ask.";
    return;
  }
  if (system === "mac") {
    button.textContent = "See all downloads";
    note.textContent = "Mac is experimental. We have tried it only on Macs with Apple chips.";
    return;
  }
  const choice = SYSTEMS[system];
  if (!choice) return;
  const [label, file, detail] = choice;
  button.textContent = `Download for ${label}`;
  note.textContent = detail;
  if (release.state === "ready" && release.assets.has(file)) {
    button.href = FILES + file;
    if (release.version) note.textContent = `${release.version}. ${detail}`;
  }
}

function showDownloads(system, release) {
  const status = document.getElementById("release-status");
  if (release.state === "none") {
    status.textContent = "There is no release yet. The first version is still being made, so there is nothing to download today. The buttons will start working on this page when it is ready.";
  } else if (release.state === "unknown") {
    status.textContent = "We could not ask GitHub about the newest version just now. The buttons take you to the releases page, where you can look for yourself.";
  } else {
    status.textContent = `The newest version${release.version ? ` is ${release.version}` : " is ready"}. Pick your system below.`;
  }
  for (const link of document.querySelectorAll("a[data-asset]")) {
    if (release.state === "ready" && release.assets.has(link.dataset.asset)) {
      link.href = FILES + link.dataset.asset;
    } else if (release.state !== "unknown") {
      link.removeAttribute("href");
      link.setAttribute("role", "link");
      link.setAttribute("aria-disabled", "true");
      const why = release.state === "none" ? "Not ready yet" : "Not in this version";
      if (link.classList.contains("button")) link.textContent = why;
      else if (link.closest(".second")) link.closest(".second").hidden = true;
      else link.textContent += ` (${why.toLowerCase()})`;
    }
  }
  const mine = document.querySelector(`[data-system="${system}"]`);
  if (mine) {
    mine.querySelector(".yours").hidden = false;
    mine.parentElement.prepend(mine);
  }
}

Promise.all([latestRelease(), isArm()]).then(([release, arm]) => {
  const system = visitorSystem();
  if (document.getElementById("release-status")) showDownloads(system, release);
  else showHome(system === "linux" && arm ? "linuxArm" : system, release);
});
