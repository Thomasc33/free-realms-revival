// Server list. Everything in servers.json was written by strangers: each field must match a strict
// shape or it is dropped, and text reaches the page only through textContent.
"use strict";

const REGIONS = new Map([
  ["NA", "North America"], ["EU", "Europe"], ["AS", "Asia"],
  ["OC", "Oceania"], ["SA", "South America"], ["AF", "Africa"],
]);
const HOST = /^(?:[a-z0-9-]{1,63}(?:\.[a-z0-9-]{1,63}){0,8}|\[[0-9a-f:.]{2,45}\]):(\d{1,5})$/i;
const MAX_SERVERS = 500;

// Names may use any language, but not characters that hide, reorder or stack text.
function plainText(value, limit) {
  if (typeof value !== "string") return "";
  const clean = value.slice(0, 2000)
    .replace(/[\p{Cc}\p{Zl}\p{Zp}\s]+/gu, " ")
    .replace(/[\p{Cf}\p{Co}\p{Cs}\p{Cn}ᅟᅠㅤﾠ]/gu, "")
    .replace(/(\p{M}{2})\p{M}+/gu, "$1")
    .trim();
  const letters = [...clean];
  return letters.length > limit ? `${letters.slice(0, limit).join("")}…` : clean;
}

function endpoint(value) {
  const match = typeof value === "string" && HOST.exec(value);
  return match && match[1] >= 1 && match[1] <= 65535 ? value : null;
}

function website(value) {
  if (typeof value !== "string" || value.length > 200) return null;
  try {
    const url = new URL(value);
    return url.protocol === "https:" && !url.username && !url.password ? url : null;
  } catch {
    return null;
  }
}

function readServer(entry) {
  if (entry === null || typeof entry !== "object") return null;
  const name = plainText(entry.name, 40);
  const address = endpoint(entry.address);
  const identity = typeof entry.identity === "string" && /^[0-9a-f]{64}$/.test(entry.identity) ? entry.identity : null;
  const owner = typeof entry.owner === "string" && /^[a-z0-9](?:-?[a-z0-9]){0,38}$/i.test(entry.owner) ? entry.owner : null;
  if (!name || !address || !identity || !owner) return null;
  return {
    name, address, identity, owner,
    description: plainText(entry.description, 200),
    region: REGIONS.get(entry.region) || "Region not given",
    website: website(entry.website),
    broker: endpoint(entry.broker),
    online: typeof entry.online === "boolean" ? entry.online : null,
  };
}

function element(tag, text, className) {
  const made = document.createElement(tag);
  if (text) made.textContent = text;
  if (className) made.className = className;
  return made;
}

function outsideLink(href, text) {
  const link = element("a", text);
  link.href = href;
  link.rel = "nofollow ugc noopener noreferrer";
  return link;
}

// Same short form the launcher shows when you join.
function shortFingerprint(identity) {
  return identity.slice(0, 16).toUpperCase().match(/.{4}/g).join("-");
}

function copyRow(list, label, shown, value, server) {
  const button = element("button", "Copy", "copy");
  button.type = "button";
  button.setAttribute("aria-label", `Copy ${label.toLowerCase()} of ${server.name}`);
  button.addEventListener("click", async () => {
    let done = "Copied";
    try {
      await navigator.clipboard.writeText(value);
    } catch {
      done = "Failed";
    }
    button.textContent = done;
    document.getElementById("copied").textContent = done === "Copied" ? `${label} copied.` : "Copying did not work. Select the text and copy it by hand.";
    setTimeout(() => { button.textContent = "Copy"; }, 2000);
  });
  const detail = element("dd");
  detail.append(element("code", shown), button);
  list.append(element("dt", label), detail);
}

function serverCard(server) {
  const card = element("li", "", "card");
  const title = element("h3");
  title.append(element("bdi", server.name));
  const state = element("p", "", "state");
  state.append(
    server.online === null ? element("span", "Not checked", "tag dot unknown")
      : server.online ? element("span", "Online", "tag dot on")
        : element("span", "Offline", "tag dot off"),
    element("span", server.region),
  );
  card.append(title, state);
  if (server.description) {
    const about = element("p");
    about.append(element("bdi", server.description));
    card.append(about);
  }
  const people = element("p", "Run by ");
  people.append(outsideLink(`https://github.com/${server.owner}`, `${server.owner} on GitHub`));
  if (server.website) people.append(" · Website: ", outsideLink(server.website.href, server.website.host));
  const details = element("dl");
  copyRow(details, "Address", server.address, server.address, server);
  if (server.broker && server.broker !== server.address.replace(/\d+$/, "20043")) {
    copyRow(details, "Login address", server.broker, server.broker, server);
  }
  copyRow(details, "Identity fingerprint", shortFingerprint(server.identity), server.identity, server);
  card.append(people, details);
  return card;
}

async function showServers() {
  const status = document.getElementById("server-status");
  const list = document.getElementById("server-list");
  let data;
  try {
    const reply = await fetch("servers.json", { cache: "no-cache", signal: AbortSignal.timeout(10000) });
    if (!reply.ok) throw new Error("no list");
    data = await reply.json();
    if (data?.version !== 1 || !Array.isArray(data.servers)) throw new Error("wrong shape");
  } catch {
    status.textContent = "The server list could not be loaded. Please try again in a little while.";
    return;
  }
  const seen = new Set();
  const servers = data.servers.slice(0, MAX_SERVERS).map(readServer)
    .filter((server) => server && !seen.has(server.address) && seen.add(server.address));
  // Online first, then unknown, then offline; by name inside each group.
  const rank = (server) => (server.online === null ? 1 : server.online ? 0 : 2);
  servers.sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name));
  list.append(...servers.map(serverCard));

  if (servers.length === 0) {
    status.textContent = "No servers are listed yet. Yours could be the first! You can also play on your own computer, or host for friends.";
  } else {
    status.textContent = servers.length === 1 ? "1 server listed." : `${servers.length} servers listed.`;
    const made = new Date(typeof data.generated === "string" ? data.generated : NaN);
    if (!Number.isNaN(made.getTime())) {
      status.textContent += ` List made ${made.toLocaleString([], { dateStyle: "medium", timeStyle: "short" })}. Servers come and go, so this can be out of date.`;
    }
  }
  const skipped = data.servers.length - servers.length;
  if (skipped > 0) {
    status.textContent += ` ${skipped} ${skipped === 1 ? "entry was" : "entries were"} left out because something about ${skipped === 1 ? "it" : "them"} did not look right.`;
  }
}

showServers();
