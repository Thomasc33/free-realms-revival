import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { clean, KEEP_LABEL, NOTE } from "./issue.js";
import { MAX_TEXT, MAX_TITLE, privateDetails, publicText, publicTitle } from "./scrub.js";
import vectors from "./vectors.json" with { type: "json" };
import relay, { Gate, network } from "./worker.js";

const TOKEN = "token-of-the-test";
const REPO = "octo/game";
const DAY = 24 * 60 * 60 * 1000;

test("the shared examples come out as they do in the launcher", () => {
  for (const { in: from, out } of vectors.public) {
    assert.equal(publicText(from), out);
    assert.equal(publicText(out), out, "a second time changes nothing");
  }
  for (const { in: from, out } of vectors.private) assert.equal(privateDetails(from), out);
});

test("nothing pings, links or hides in a public text", () => {
  for (const { out } of vectors.public) {
    const rest = out.replace(/!\[screenshot\]\(https:\/\/github\.com\/user-attachments\/assets\/[0-9a-f-]{36}\)/g, "");
    assert.doesNotMatch(rest, /@|#\d|https?:|<[a-z/!?]|\]\(|\]:|&#?\w+;|[\u200b-\u200f\u202a-\u202e]/i);
  }
});

test("long and nasty text is cut and does not hang", () => {
  const long = publicText("word ".repeat(9000));
  assert.equal(Array.from(long).length, MAX_TEXT);
  assert.equal(publicText(long), long);
  assert.equal(publicTitle("x y ".repeat(99)).length, MAX_TITLE);
  assert.equal(publicText("\ud800a"), "\ufffda");
  for (const part of ["a", "1", "1.", "a@", "\\", "users/", "password", "<img ", "[", "1-", ":", "\n", "%5c"]) {
    const start = performance.now();
    publicText(part.repeat(MAX_TEXT / part.length));
    assert.ok(performance.now() - start < 2000, part);
  }
});

/** The relay with storage in memory and GitHub played by `reply`. */
function set(reply = (n) => Response.json({ number: n }, { status: 201 }), more = {}) {
  const kept = new Map();
  const storage = {
    get: async (key) => structuredClone(kept.get(key)),
    put: async (key, value) => void kept.set(key, structuredClone(value)),
    delete: async (key) => kept.delete(key),
    list: async ({ prefix }) => new Map([...kept].filter(([key]) => key.startsWith(prefix))),
  };
  const env = { REPOSITORY: REPO, GITHUB_TOKEN: TOKEN, REPORTS_OPEN: "yes", PER_SENDER: "3", PER_DAY: "5", ...more };
  let last = Promise.resolve();
  const blockConcurrencyWhile = (work) => (last = last.then(work));
  const gate = new Gate({ storage, blockConcurrencyWhile }, env);
  env.GATE = { idFromName: (name) => name, get: () => ({ fetch: (url, init) => gate.fetch(new Request(url, init)) }) };
  const asked = [];
  globalThis.fetch = async (url, init) => {
    asked.push({ url, ...init, body: JSON.parse(init.body) });
    return reply(asked.length);
  };
  return { env, kept, asked };
}

const good = { version: 1, kind: "crash", title: "Crash: it closed", text: "### What happened\nIt closed." };

function post(env, body = good, { ip = "203.0.113.7", headers = {}, ...init } = {}) {
  const text = typeof body === "string" ? body : JSON.stringify(body);
  const all = {
    "Content-Type": "application/json",
    "Content-Length": String(Buffer.byteLength(text)),
    "CF-Connecting-IP": ip,
    ...headers,
  };
  const request = { url: "https://relay.example/report", method: "POST", ...init, text: async () => text };
  request.headers = new Headers(Object.entries(all).filter(([, value]) => value !== null));
  return relay.fetch(request, env);
}

test("a report becomes an issue, cleaned once more, and its link comes back", async () => {
  const { env, asked } = set(() => Response.json({ number: 12, html_url: "https://evil.example" }, { status: 201 }));
  const reply = await post(env, { ...good, title: "[Server] hi @octocat", text: "Write to rowan@example.com #5" });
  assert.equal(reply.status, 201);
  assert.deepEqual(await reply.json(), { url: `https://github.com/${REPO}/issues/12` });
  assert.equal(asked.length, 1);
  assert.equal(asked[0].url, `https://api.github.com/repos/${REPO}/issues`);
  assert.equal(asked[0].redirect, "manual");
  assert.equal(asked[0].headers.Authorization, `Bearer ${TOKEN}`);
  assert.equal(asked[0].body.title, "Server: hi [name]");
  assert.match(asked[0].body.body, /^Write to \[email\] No\. 5\n\n---\nSent from the launcher/);
  assert.deepEqual(asked[0].body.labels, ["player report", "crash"]);
  // The clean-up on GitHub's side finds nothing left to do.
  assert.equal(privateDetails(asked[0].body.body), asked[0].body.body);
});

test("anything but the launcher's exact report is refused before GitHub hears of it", async () => {
  const { env, asked } = set();
  const cases = [
    [404, good, { url: "https://relay.example/" }],
    [405, good, { method: "GET" }],
    [403, good, { headers: { Origin: "https://example.com" } }],
    [415, good, { headers: { "Content-Type": "text/plain" } }],
    [413, good, { headers: { "Content-Length": null } }],
    [413, good, { headers: { "Content-Length": "32769" } }],
    [400, "{"],
    [400, "null"],
    [400, "[]"],
    [400, { ...good, extra: 1 }],
    [400, { ...good, version: 2 }],
    [400, { ...good, kind: "toString" }],
    [400, { ...good, title: "" }],
    [400, { ...good, title: "x".repeat(MAX_TITLE + 1) }],
    [400, { ...good, text: ["x"] }],
    [400, { ...good, text: "x".repeat(MAX_TEXT + 1) }],
    [400, { ...good, text: "\u200b" }],
  ];
  for (const [status, body, init] of cases)
    assert.equal((await post(env, body, init)).status, status, JSON.stringify(body).slice(0, 80));
  assert.equal(asked.length, 0);
});

test("it is off without a token or when switched off", async () => {
  for (const off of [{ GITHUB_TOKEN: undefined }, { REPORTS_OPEN: "no" }, { REPOSITORY: "" }]) {
    const { env, asked } = set(undefined, off);
    assert.equal((await post(env)).status, 503);
    assert.equal(asked.length, 0);
  }
});

test("each sender and each day has a limit, and no address is kept", async (t) => {
  t.mock.timers.enable({ apis: ["Date"], now: 1000 * DAY });
  const { env, kept } = set();
  let n = 0;
  const send = async (ip) => (await post(env, { ...good, text: `Report ${++n} is here` }, { ip })).status;
  assert.deepEqual([await send("203.0.113.7"), await send("203.0.113.7"), await send("203.0.113.7")], [201, 201, 201]);
  assert.equal(await send("203.0.113.7"), 429, "one sender");
  assert.equal(await send("2001:db8:1:2::1"), 201);
  assert.equal(await send("2001:db8:1:2:ffff::9"), 201);
  assert.equal(await send("198.51.100.1"), 429, "everyone together");
  const before = structuredClone(kept.get("today"));
  assert.equal(Object.keys(before.senders).length, 2, "one IPv6 network is one sender");
  assert.doesNotMatch(JSON.stringify([...kept]), /203\.0|2001:|Report/);

  t.mock.timers.setTime(1001 * DAY);
  assert.equal(await send("203.0.113.7"), 201, "a new day");
  const after = kept.get("today");
  assert.notEqual(after.salt, before.salt);
  assert.ok(!Object.keys(before.senders).some((hash) => hash in after.senders));
  t.mock.timers.setTime(1040 * DAY);
  await send("203.0.113.7");
  assert.equal([...kept.keys()].filter((key) => key.startsWith("seen:")).length, 1, "old marks are gone");
});

test("the same words again are counted on the first issue", async () => {
  const { env, asked } = set();
  const text = (details) => ({ ...good, text: `${good.text}\n\n### Technical details\n- Launcher: ${details}` });
  assert.equal((await post(env, text("1"))).status, 201);
  const again = await post(env, text("2"), { ip: "198.51.100.1" });
  assert.equal(again.status, 200);
  assert.deepEqual(await again.json(), { url: `https://github.com/${REPO}/issues/1` });
  assert.equal(asked[1].url, `https://api.github.com/repos/${REPO}/issues/1/comments`);
  assert.match(asked[1].body.body, /2 times/);
  const both = await Promise.all([1, 2].map((n) => post(env, { ...good, text: "At once" }, { ip: `192.0.2.${n}` })));
  assert.deepEqual(both.map((reply) => reply.status).sort(), [201, 409]);
});

test("when GitHub refuses, the token and the reason stay here and the report can be sent again", async () => {
  const lines = [];
  const real = { ...console };
  for (const name of ["log", "info", "warn", "error", "debug"]) console[name] = (...line) => lines.push(line);
  try {
    for (const status of [301, 401, 403, 410, 422, 500]) {
      const { env, asked } = set((n) => (n === 1 ? new Response(`bad ${TOKEN}`, { status }) : Response.json({ number: 3 }, { status: 201 })));
      const reply = await post(env);
      assert.equal(reply.status, 502);
      assert.doesNotMatch(await reply.text(), new RegExp(`${TOKEN}|bad`));
      assert.equal((await post(env)).status, 201, "another try");
      assert.equal(asked.length, 2);
    }
    const { env } = set(() => {
      throw new Error(TOKEN);
    });
    const reply = await post(env);
    assert.equal(reply.status, 502);
    assert.doesNotMatch(await reply.text(), new RegExp(TOKEN));
  } finally {
    Object.assign(console, real);
  }
  assert.deepEqual(lines, [], "nothing is logged");
});

test("an IPv6 sender is its network", () => {
  assert.equal(network("203.0.113.7"), "203.0.113.7");
  assert.equal(network("2001:0DB8::1"), "2001:db8:0:0");
  assert.equal(network("2001:db8:1:2:3:4:5:6"), "2001:db8:1:2");
  assert.equal(network("::1"), "0:0:0:0");
});

/** GitHub with one issue, for the clean-up workflow. */
function tracker(issue, comments = []) {
  const calls = [];
  const call = async (method, path, body) => {
    calls.push({ method, path, body });
    if (method !== "GET") return {};
    return path.includes("/comments") ? comments : { title: "Problem", labels: [], ...issue };
  };
  return { call, calls };
}

test("private details in an issue are taken out, and the note says what stays", async () => {
  const { call, calls } = tracker({ title: "Crash for rowan@example.com", body: "In C:\\Users\\Rowan\\x\r\nsee #12 @octocat" });
  assert.equal(await clean(call, 7), "cleaned");
  assert.deepEqual(calls[1], {
    method: "PATCH",
    path: "/issues/7",
    body: { title: "Crash for [email]", body: "In C:\\Users\\[name]\\x\nsee #12 @octocat" },
  });
  assert.deepEqual(calls.at(-1), { method: "POST", path: "/issues/7/comments", body: { body: NOTE } });
  assert.match(NOTE, /not gone yet/);

  const second = tracker({ body: "a@example.com" }, [{ user: { login: "github-actions[bot]" }, body: NOTE }]);
  assert.equal(await clean(second.call, 7), "cleaned");
  assert.ok(!second.calls.some(({ method }) => method === "POST"), "the note is written once");
});

test("other issues are left alone", async () => {
  const address = "address: 203.0.113.7:20042";
  for (const [issue, result] of [
    [{ title: "[Server] Housing Party", body: address }, "left alone"],
    [{ body: address, labels: [{ name: KEEP_LABEL }] }, "left alone"],
    [{ body: address, pull_request: {} }, "left alone"],
    [{ body: null }, "nothing private found"],
    [{ body: "### What happened?\r\n\r\nThe door does not open.\r\n\r\n### Versions\r\n\r\n_No response_\r\n\r\n- [x] I left out names" }, "nothing private found"],
  ]) {
    const { call, calls } = tracker(issue);
    assert.equal(await clean(call, 7), result);
    assert.equal(calls.length, 1);
  }
});

const file = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");

test("the form has the field the launcher fills in, and is clean itself", () => {
  const form = file(".github/ISSUE_TEMPLATE/report-a-problem.yml");
  assert.match(form, /^ {4}id: what$/m);
  assert.match(form, /public, for good/);
  const labels = [...form.matchAll(/^ {6}label: (.*)$/gm)].map(([, label]) => `### ${label}`).join("\n\n");
  assert.equal(privateDetails(labels), labels);
});

test("the workflow never puts issue text into a command and skips the server form", () => {
  const flow = file(".github/workflows/issue-privacy.yml");
  assert.doesNotMatch(flow, /issue\.body|\$\{\{[^}]*\}\}[^\n]*\n?[^\n]*run:.*\$\{\{/);
  assert.equal(flow.match(/issue\.title/g).length, 1);
  assert.match(flow, /if: \$\{\{ !startsWith\(github\.event\.issue\.title, '\[Server\]'\) \}\}/);
  assert.match(flow, /^permissions: \{\}$/m);
  assert.doesNotMatch(flow, /uses: [^@\n]+@(?![0-9a-f]{40} )/);
});
