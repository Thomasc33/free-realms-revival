// Takes a problem report from the launcher and files it as a GitHub issue, so that a player needs no
// GitHub account. The text is public for ever: it is cleaned here again, whatever the launcher did.
// Nothing about a report or its sender is ever logged, and no error says why GitHub refused.
import { MAX_TEXT, MAX_TITLE, publicText, publicTitle } from "./scrub.js";

const MAX_BODY = 32 * 1024;
const LABELS = {
  crash: "crash",
  "looks-wrong": "looks wrong",
  "quest-or-item": "quest or item",
  hosting: "hosting",
  other: "other",
};
const FOOT =
  "\n\n---\nSent from the launcher by a player without a GitHub account, so we cannot ask them questions here. " +
  "Private details are taken out automatically.";
const TELL_AT = [2, 3, 5, 10, 25, 50, 100, 250, 500];

const answer = (status, body) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff" },
  });
const refuse = (status, error) => answer(status, { error });

/** The report, or nothing when its shape is not exactly the launcher's. */
function read(text) {
  let report;
  try {
    report = JSON.parse(text);
  } catch {
    return null;
  }
  if (report === null || typeof report !== "object" || Object.keys(report).sort().join() !== "kind,text,title,version")
    return null;
  const { version, kind, title, text: words } = report;
  const fits = (value, limit) => typeof value === "string" && value.trim() !== "" && Array.from(value).length <= limit;
  return version === 1 && Object.hasOwn(LABELS, kind) && fits(title, MAX_TITLE) && fits(words, MAX_TEXT)
    ? { kind, title, text: words }
    : null;
}

/** Whom to count: an IPv4 address, or the /64 network that one home or phone gets with IPv6. */
export function network(ip) {
  if (!ip.includes(":")) return ip;
  const [head, tail] = ip.toLowerCase().split("::");
  const groups = head.split(":").filter(Boolean);
  const rest = tail?.split(":").filter(Boolean) ?? [];
  while (tail !== undefined && groups.length + rest.length < 8) groups.push("0");
  return [...groups, ...rest].slice(0, 4).map((group) => group.replace(/^0+(?=.)/, "")).join(":");
}

async function digest(text) {
  const hash = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return Array.from(new Uint8Array(hash), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function gitHub(env, path, body) {
  return fetch(`https://api.github.com/repos/${env.REPOSITORY}/issues${path}`, {
    method: "POST",
    redirect: "manual",
    signal: AbortSignal.timeout(8000),
    headers: {
      Accept: "application/vnd.github+json",
      Authorization: `Bearer ${env.GITHUB_TOKEN}`,
      "Content-Type": "application/json",
      "User-Agent": "problem-report-relay",
    },
    body: JSON.stringify(body),
  });
}

async function file(env, report) {
  const made = await gitHub(env, "", {
    title: report.title,
    body: report.text + FOOT,
    labels: ["player report", LABELS[report.kind]],
  });
  if (made.status !== 201) throw new Error("refused");
  const { number } = await made.json();
  if (!Number.isSafeInteger(number)) throw new Error("no number");
  return number;
}

async function take(request, env) {
  const { pathname } = new URL(request.url);
  if (pathname !== "/report") return refuse(404, "There is nothing here.");
  if (request.method !== "POST") return refuse(405, "Send a report with POST.");
  // The launcher is not a web page; a web page must not send reports in its visitors' name.
  if (request.headers.has("Origin")) return refuse(403, "Reports come from the launcher.");
  if (request.headers.get("Content-Type")?.split(";")[0].trim() !== "application/json")
    return refuse(415, "Send JSON.");
  const length = Number(request.headers.get("Content-Length"));
  if (!(length > 0 && length <= MAX_BODY)) return refuse(413, "The report is too long.");
  if (env.REPORTS_OPEN !== "yes" || !env.GITHUB_TOKEN || !/^[\w-]+\/[\w.-]+$/.test(env.REPOSITORY ?? ""))
    return refuse(503, "Reports are switched off.");
  const report = read(await request.text());
  if (!report) return refuse(400, "This is not a report.");

  report.title = publicTitle(report.title);
  report.text = publicText(report.text);
  if (!report.title || !report.text) return refuse(400, "Nothing is left of the report.");

  const gate = env.GATE.get(env.GATE.idFromName("gate"));
  const ask = async (body) =>
    (await gate.fetch("https://gate/", { method: "POST", body: JSON.stringify(body) })).json();
  // The technical details differ from time to time; the player's own words make a duplicate.
  const words = report.text.split("\n### Technical details")[0].toLowerCase().replace(/\s+/g, " ").trim();
  const mark = await digest(`${report.kind}\n${words}`);
  const sender = network(request.headers.get("CF-Connecting-IP") ?? "");
  const found = await ask({ step: "ask", sender, mark });
  if (found.full) return refuse(429, "There are too many reports today.");
  if (found.busy) return refuse(409, "This report is being sent already.");

  const link = (number) => ({ url: `https://github.com/${env.REPOSITORY}/issues/${number}` });
  if (found.number) {
    if (TELL_AT.includes(found.count))
      await gitHub(env, `/${found.number}/comments`, { body: `The same report came in again (${found.count} times now).` }).catch(() => {});
    return answer(200, link(found.number));
  }
  try {
    const number = await file(env, report);
    await ask({ step: "done", mark, number });
    return answer(201, link(number));
  } catch {
    await ask({ step: "failed", mark });
    return refuse(502, "GitHub did not take the report.");
  }
}

export default {
  async fetch(request, env) {
    try {
      return await take(request, env);
    } catch {
      return refuse(500, "Something went wrong.");
    }
  },
};

const DAY = 24 * 60 * 60 * 1000;
const KEEP_MARKS = 30 * DAY;
const PENDING = 60 * 1000;

/** The one place that counts. It keeps no address and no text: only hashes, numbers and today's salt. */
export class Gate {
  constructor(state, env) {
    this.state = state;
    this.env = env;
  }

  fetch(request) {
    // One at a time, so that two reports at once cannot both be the last one allowed.
    return this.state.blockConcurrencyWhile(async () => Response.json(await this.answer(await request.json())));
  }

  async answer({ step, sender, mark, number }) {
    const { storage } = this.state;
    const [now, key] = [Date.now(), `seen:${mark}`];
    if (step === "failed") {
      await storage.delete(key);
      return {};
    }
    if (step === "done") {
      await storage.put(key, { number, count: 1, at: now });
      return {};
    }
    const today = await this.today(now);
    const who = (await digest(`${today.salt}\n${sender}`)).slice(0, 32);
    const mine = today.senders[who] ?? 0;
    if (mine >= Number(this.env.PER_SENDER) || today.total >= Number(this.env.PER_DAY)) return { full: true };
    today.senders[who] = mine + 1;
    today.total += 1;
    await storage.put("today", today);

    const seen = await storage.get(key);
    if (seen?.number) {
      seen.count += 1;
      await storage.put(key, seen);
      return seen;
    }
    if (seen && now - seen.at < PENDING) return { busy: true };
    await storage.put(key, { at: now });
    return {};
  }

  /** Today's counts. A new day gets a new salt, and yesterday's hashes are gone. */
  async today(now) {
    const { storage } = this.state;
    const day = Math.floor(now / DAY);
    const kept = await storage.get("today");
    if (kept?.day === day) return kept;
    for (const [key, seen] of await storage.list({ prefix: "seen:" }))
      if (now - seen.at > KEEP_MARKS) await storage.delete(key);
    return { day, salt: crypto.randomUUID() + crypto.randomUUID(), total: 0, senders: {} };
  }
}
