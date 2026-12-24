// The whole service with a database in memory and the providers played here. Nothing is contacted.
import assert from "node:assert/strict";
import { createHash, generateKeyPairSync, sign as nodeSign, verify as nodeVerify, createPublicKey } from "node:crypto";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { beforeEach, test } from "node:test";
import { fromBase64Url, fromHex, playerId, sign, toBase64Url, toHex } from "./assertion.js";
import { PROVIDERS } from "./providers.js";
import vectors from "./vectors.json" with { type: "json" };
import issuer, { network } from "./worker.js";

const HOST = "https://id.example";
const b64 = (value) => Buffer.from(typeof value === "string" ? value : JSON.stringify(value)).toString("base64url");
const hash = (text) => createHash("sha256").update(text).digest("base64url");
const rsa = generateKeyPairSync("rsa", { modulusLength: 2048 });
const strangerRsa = generateKeyPairSync("rsa", { modulusLength: 2048 });
const ec = generateKeyPairSync("ec", { namedCurve: "P-256" });
const APPLE_KEY = ec.privateKey.export({ type: "pkcs8", format: "pem" });
const [SERVER, OTHER, KEY, NONCE] = ["2a", "2b", "0b", "0c"].map((byte) => byte.repeat(32));

/** D1's few calls that we use, on Node's own SQLite. */
function database() {
  const db = new DatabaseSync(":memory:");
  db.exec(readFileSync(new URL("schema.sql", import.meta.url), "utf8"));
  const prepare = (sql) => {
    let values = [];
    const it = {
      bind: (...given) => ((values = given), it),
      first: async () => db.prepare(sql).get(...values) ?? null,
      all: async () => ({ results: db.prepare(sql).all(...values) }),
      now: () => ({ meta: { changes: Number(db.prepare(sql).run(...values).changes) } }),
      run: async () => it.now(),
    };
    return it;
  };
  const batch = async (list) => {
    db.exec("BEGIN");
    try {
      const done = list.map((one) => one.now());
      db.exec("COMMIT");
      return done;
    } catch (error) {
      db.exec("ROLLBACK");
      throw error;
    }
  };
  return { prepare, batch, db };
}

let env, sent, providerUser, change;
beforeEach(() => {
  const counts = new Map();
  const limiter = (most) => ({
    limit: async ({ key }) => ({ success: (counts.set(key, (counts.get(key) ?? 0) + 1), counts.get(key) <= most) }),
  });
  env = {
    ISSUER_OPEN: "yes",
    SIGNING_KEY_USE: "A",
    SIGNING_KEY_A: JSON.stringify(vectors.signing_key),
    PEPPER: vectors.pepper,
    MIN_AGE: "16",
    GOOGLE_CLIENT_ID: "google-client",
    GOOGLE_CLIENT_SECRET: "google-secret",
    APPLE_CLIENT_ID: "apple-client",
    APPLE_TEAM_ID: "TEAM",
    APPLE_KEY_ID: "KEYID",
    APPLE_PRIVATE_KEY: APPLE_KEY,
    DISCORD_CLIENT_ID: "discord-client",
    DISCORD_CLIENT_SECRET: "discord-secret",
    DB: database(),
    SENDER_LIMIT: limiter(1000),
    ACCOUNT_LIMIT: limiter(20),
  };
  sent = [];
  providerUser = "user-1";
  change = {};
});

/** The provider's servers. `change` damages what they say. */
let nonceAsked;
globalThis.fetch = async (url, init = {}) => {
  sent.push({ url, form: init.body && Object.fromEntries(init.body), headers: init.headers });
  if (change.down) return new Response("private details", { status: 500 });
  const provider = Object.values(PROVIDERS).find((p) => [p.token, p.keys, p.user].includes(url));
  assert.ok(provider, `nothing else may be contacted: ${url}`);
  if (url === provider.keys) return Response.json({ keys: [{ ...rsa.publicKey.export({ format: "jwk" }), kid: "k1" }] });
  if (url === provider.user) return Response.json({ id: providerUser, username: "Rowan", email: "rowan@example.com" });
  if (provider.user) return Response.json({ access_token: "discord-token" });
  const now = Math.floor(Date.now() / 1000);
  const head = { alg: "RS256", kid: "k1", ...change.head };
  const claims = {
    iss: provider.issuers[0],
    aud: init.body.get("client_id"),
    sub: providerUser,
    nonce: nonceAsked,
    iat: now,
    exp: now + 600,
    email: "rowan@example.com",
    ...change.claims,
  };
  const body = `${b64(head)}.${b64(claims)}`;
  const signature = nodeSign("sha256", Buffer.from(body), change.stranger ? strangerRsa.privateKey : rsa.privateKey);
  return Response.json({ id_token: change.token ?? `${body}.${signature.toString("base64url")}` });
};

const ask = (path, init = {}) => issuer.fetch(new Request(HOST + path, { redirect: "manual", ...init }), env);
const post = async (path, body, headers = {}) => {
  const text = typeof body === "string" ? body : JSON.stringify(body);
  const reply = await ask(path, {
    method: "POST",
    headers: { "Content-Type": "application/json", "Content-Length": String(text.length), ...headers },
    body: text,
  });
  return { status: reply.status, body: await reply.json() };
};
const form = (path, values, headers = {}) => {
  const text = String(new URLSearchParams(values));
  return ask(path, {
    method: "POST",
    headers: { "Content-Type": "application/x-www-form-urlencoded", "Content-Length": String(text.length), ...headers },
    body: text,
  });
};

const launcher = () => {
  const verifier = toBase64Url(crypto.getRandomValues(new Uint8Array(32)));
  return { verifier, port: "50123", challenge: hash(verifier), state: "s".repeat(43) };
};
const flow = ({ port, challenge, state }) => ({ port, challenge, state });
const adult = String(new Date().getUTCFullYear() - 30);

/** From the launcher's link to the one-time code at its loopback address. */
async function browser(provider = "google", user = "user-1", me = launcher()) {
  providerUser = user;
  const left = await form("/go", { ...flow(me), provider, year: adult });
  assert.equal(left.status, 303);
  const at = new URL(left.headers.get("Location"));
  nonceAsked = at.searchParams.get("nonce");
  const cookie = left.headers.get("Set-Cookie").split(";")[0];
  const back = await ask(`/callback/${provider}?code=provider-code&state=${at.searchParams.get("state")}`, { headers: { Cookie: cookie } });
  const home = back.headers.get("Location") && new URL(back.headers.get("Location"));
  return { me, at, cookie, back, home, code: home?.searchParams.get("code") };
}
async function signIn(provider, user) {
  const { me, code } = await browser(provider, user);
  const reply = await post("/token", { code, verifier: me.verifier });
  assert.equal(reply.status, 200);
  return reply.body.session;
}
const statement = async (session, server = SERVER) => (await post("/assert", { session, server, key: KEY, nonce: NONCE })).body.assertion;
const player = async (session, server) => (await statement(session, server)).slice(18, 50);
const rows = (table) => env.DB.db.prepare(`SELECT * FROM ${table}`).all();

test("the shared example comes out as the game server expects it", async () => {
  const v = vectors;
  assert.equal(toHex(await playerId(v.pepper, v.account, v.server)), v.player);
  const [server, key, nonce] = [v.server, v.key, v.nonce].map(fromHex);
  const made = await sign(JSON.stringify(v.signing_key), { player: fromHex(v.player), server, key, nonce, now: v.now });
  assert.equal(toHex(made), v.assertion);
  assert.equal(toHex(fromBase64Url(v.signing_key.x)), v.public_key);
});

test("a player signs in and gets a statement for one login on one server", async () => {
  for (const provider of ["google", "apple", "discord"]) {
    const { at, home, me, code, back } = await browser(provider);
    assert.equal(at.origin + at.pathname, PROVIDERS[provider].authorize);
    assert.equal(at.searchParams.get("redirect_uri"), `${HOST}/callback/${provider}`);
    assert.doesNotMatch(at.search, /email|profile|name/, "only the user number is asked for");
    assert.equal(home.origin, "http://127.0.0.1:50123");
    assert.equal(home.searchParams.get("state"), me.state);
    assert.equal([...home.searchParams].length, 2);
    assert.match(back.headers.get("Set-Cookie"), /^__Host-flow=; .*Max-Age=0/);

    const { form: exchanged } = sent.find((one) => one.url === PROVIDERS[provider].token);
    if (PROVIDERS[provider].pkce) assert.equal(hash(exchanged.code_verifier), at.searchParams.get("code_challenge"));
    if (provider === "apple") {
      const [head, claims, signature] = exchanged.client_secret.split(".");
      const key = { key: ec.publicKey, dsaEncoding: "ieee-p1363" };
      assert.ok(nodeVerify("sha256", Buffer.from(`${head}.${claims}`), key, Buffer.from(signature, "base64url")));
      assert.equal(JSON.parse(Buffer.from(claims, "base64url")).sub, "apple-client");
    }

    const { status, body } = await post("/token", { code, verifier: me.verifier });
    assert.equal(status, 200);
    const reply = await post("/assert", { session: body.session, server: SERVER, key: KEY, nonce: NONCE });
    assert.deepEqual(Object.keys(reply.body), ["assertion", "lifetime"]);
    const bytes = Buffer.from(reply.body.assertion, "hex");
    assert.equal(bytes.length, 105);
    const message = Buffer.concat([Buffer.from("osfr-linked-id-v1"), bytes.subarray(0, 41), ...[SERVER, KEY, NONCE].map((h) => Buffer.from(h, "hex"))]);
    const key = createPublicKey({ key: { kty: "OKP", crv: "Ed25519", x: vectors.signing_key.x }, format: "jwk" });
    assert.ok(nodeVerify(null, message, key, bytes.subarray(41)));
  }
});

test("the same player has the same ID on a server, and another on every other server", async () => {
  const [first, again, stranger] = [await signIn("google", "a"), await signIn("google", "a"), await signIn("google", "b")];
  assert.equal(await player(first, SERVER), await player(again, SERVER));
  assert.notEqual(await player(first, SERVER), await player(first, OTHER));
  assert.notEqual(await player(first, SERVER), await player(stranger, SERVER));
});

test("nothing personal is stored", async () => {
  await signIn("discord", "555000111");
  await browser("google", "555000222");
  const all = JSON.stringify(["accounts", "logins", "sessions", "codes"].map(rows));
  assert.doesNotMatch(all, /555000|rowan|example\.com|127\.0|discord-token/i);
});

test("a bad ID token is refused, whatever is wrong with it", async () => {
  const now = Math.floor(Date.now() / 1000);
  const none = `${b64({ alg: "none", kid: "k1" })}.${b64({ sub: "user-1" })}.`;
  const cases = [
    { stranger: true },
    { head: { alg: "HS256" } },
    { head: { alg: "none" } },
    { head: { kid: "k2" } },
    { claims: { iss: "https://evil.example" } },
    { claims: { aud: "another-app" } },
    { claims: { aud: ["google-client", "another-app"] } },
    { claims: { azp: "another-app" } },
    { claims: { nonce: "another" } },
    { claims: { exp: now - 3600 } },
    { claims: { iat: now + 3600 } },
    { claims: { sub: "" } },
    { claims: { sub: 7 } },
    { token: none },
    { token: "x" },
    { token: "a.b.c" },
    { down: true },
  ];
  for (const one of cases) {
    change = one;
    const { home } = await browser();
    assert.equal(home.searchParams.get("error"), "provider", JSON.stringify(one));
    assert.equal(home.searchParams.get("code"), null);
  }
  assert.equal(rows("codes").length, 0);
});

test("a one-time code works once, in time, and only for the launcher that began", async () => {
  const first = await browser();
  const wrong = launcher().verifier;
  assert.equal((await post("/token", { code: first.code, verifier: wrong })).status, 400);
  assert.equal((await post("/token", { code: first.code, verifier: first.me.verifier })).status, 400, "a wrong try spends it");
  const second = await browser();
  assert.equal((await post("/token", { code: second.code, verifier: second.me.verifier })).status, 200);
  assert.equal((await post("/token", { code: second.code, verifier: second.me.verifier })).status, 400);
  const late = await browser();
  env.DB.db.exec("UPDATE codes SET expires = 1");
  assert.equal((await post("/token", { code: late.code, verifier: late.me.verifier })).status, 400);
});

test("a sign-in that began in another browser, or was changed on the way, stops", async () => {
  const { at, cookie } = await browser();
  const state = at.searchParams.get("state");
  const back = (path, cookies) => ask(path, cookies ? { headers: { Cookie: cookies } } : {});
  const good = `/callback/google?code=x&state=${state}`;
  for (const [path, cookies] of [
    [good, null],
    [good, cookie.replace(".50123.", ".50124.")],
    [good, "__Host-flow=x"],
    [`/callback/google?code=x&state=${"z".repeat(43)}`, cookie],
    ["/callback/google?code=x", cookie],
    [`/callback/discord?code=x&state=${state}`, cookie],
  ]) {
    const reply = await back(path, cookies);
    assert.equal(reply.status, 400, path);
    assert.equal(reply.headers.get("Location"), null);
  }
  const stopped = await back(`/callback/google?error=access_denied&state=${state}`, cookie);
  assert.equal(new URL(stopped.headers.get("Location")).searchParams.get("error"), "stopped");
});

test("the browser is only ever sent back to this PC", async () => {
  const good = flow(launcher());
  const link = (more) => `/start?${new URLSearchParams({ ...good, ...more })}`;
  const shown = await ask(link({}));
  assert.equal(shown.status, 200);
  assert.match(shown.headers.get("Content-Security-Policy"), /default-src 'none'.*frame-ancestors 'none'/);
  for (const more of [
    { port: "80" },
    { port: "99999" },
    { port: "50123@evil.example" },
    { port: "" },
    { challenge: "short" },
    { state: `"><script>${"x".repeat(33)}` },
  ]) {
    const reply = await ask(link(more));
    assert.equal(reply.status, 400, JSON.stringify(more));
    assert.doesNotMatch(await reply.text(), /script|evil/);
    assert.equal((await form("/go", { ...good, provider: "google", year: adult, ...more })).status, 400);
  }
});

test("a young player is not signed in, is told nothing about the limit, and cannot just try again", async () => {
  const me = flow(launcher());
  const thisYear = new Date().getUTCFullYear();
  assert.doesNotMatch(await (await ask(`/start?${new URLSearchParams(me)}`)).text(), /\b1[0-9]\b years|older|parent/i);
  for (const age of [0, 12, 15, 16]) {
    const reply = await form("/go", { ...me, provider: "google", year: String(thisYear - age) });
    assert.equal(reply.status, 200, `${age}`);
    const said = await reply.text();
    assert.match(said, /You can play without this/);
    assert.doesNotMatch(said, /server|\b1[0-9]\b|older|young|parent/i, "it promises no joining and names no limit");
    const cookie = reply.headers.get("Set-Cookie").split(";")[0];
    const again = await form("/go", { ...me, provider: "google", year: adult }, { Cookie: cookie });
    assert.equal(again.headers.get("Location"), null);
    assert.match(await (await ask(`/start?${new URLSearchParams(me)}`, { headers: { Cookie: cookie } })).text(), /You can play without/);
  }
  assert.equal((await form("/go", { ...me, provider: "google", year: String(thisYear - 17) })).status, 303);
  for (const year of ["", "abcd", "1700", String(thisYear + 1)])
    assert.equal((await form("/go", { ...me, provider: "google", year })).status, 400, year);
  assert.equal(sent.length, 0, "nobody was asked about them");
});

test("two sign-ins become one player only when the player links them", async () => {
  const session = await signIn("google", "a");
  const mine = await player(session);
  const link = async (who, provider, user) => {
    const { me, code } = await browser(provider, user);
    return (await post("/link", { session: who, code, verifier: me.verifier })).status;
  };
  assert.equal(await link(session, "apple", "x"), 200);
  assert.equal(await link(session, "apple", "x"), 200, "twice changes nothing");
  assert.equal(await player(await signIn("apple", "x")), mine);
  const stranger = await signIn("discord", "s");
  assert.equal(await link(stranger, "google", "a"), 409, "a login in use cannot be taken over");
  assert.equal(await player(await signIn("google", "a")), mine);
  assert.equal(await link("n".repeat(43), "google", "new"), 401);
});

test("a stolen session cannot lock the player out for good", async () => {
  const session = await signIn("google", "a");
  const mine = await player(session);
  const { me, code } = await browser("discord", "thief");
  assert.equal((await post("/link", { session, code, verifier: me.verifier })).status, 200);
  assert.equal((await post("/unlink", { session, provider: "google" })).status, 404, "there is no such thing");
  assert.equal(await player(await signIn("google", "a")), mine);
  assert.equal((await post("/delete", { session })).status, 200);
  assert.equal(await player(await signIn("google", "a")), mine, "deleting is a fresh start for the player");
  assert.notEqual(await player(await signIn("discord", "thief")), mine, "and the end for the thief");
});

/** Lets `act` happen once, right after the service's first statement that starts with `sql`. */
function after(sql, act) {
  const { prepare } = env.DB;
  env.DB.prepare = (text) => {
    const it = prepare(text);
    if (text.startsWith(sql)) {
      const { first } = it;
      it.first = async () => {
        env.DB.prepare = prepare;
        const row = await first();
        await act();
        return row;
      };
    }
    return it;
  };
}

test("an account deleted in the middle of a request leaves nothing behind", async () => {
  const gone = () => env.DB.db.exec("DELETE FROM logins; DELETE FROM sessions; DELETE FROM accounts");
  const session = await signIn("google", "a");
  const link = await browser("apple", "x");
  after("DELETE FROM codes", gone);
  assert.equal((await post("/link", { session, code: link.code, verifier: link.me.verifier })).status, 401);
  for (const table of ["accounts", "logins", "sessions", "codes"]) assert.equal(rows(table).length, 0, table);
  await signIn("google", "a");
  const again = await browser("google", "a");
  after("SELECT account FROM logins", gone);
  assert.equal((await post("/token", { code: again.code, verifier: again.me.verifier })).status, 401);
  for (const table of ["accounts", "logins", "sessions", "codes"]) assert.equal(rows(table).length, 0, table);
  await signIn("google", "a");
});

test("two first sign-ins at once both work, as one player", async () => {
  // The second one finishes at each point where the first has looked and not yet written.
  for (const [user, sql] of [["a", "SELECT account FROM logins"], ["b", "SELECT 1 FROM accounts"]]) {
    const [one, two] = [await browser("google", user), await browser("google", user)];
    const token = ({ code, me }) => post("/token", { code, verifier: me.verifier });
    let second;
    after(sql, async () => (second = await token(two)));
    const first = await token(one);
    assert.deepEqual([first.status, second.status], [200, 200], sql);
    assert.equal(await player(first.body.session), await player(second.body.session));
  }
  assert.deepEqual([rows("accounts").length, rows("logins").length], [2, 2]);
});

test("another website cannot send the sign-in form", async () => {
  const values = { ...flow(launcher()), provider: "google", year: adult };
  for (const site of ["cross-site", "same-site", "none"]) {
    const reply = await form("/go", values, { "Sec-Fetch-Site": site });
    assert.deepEqual([reply.status, reply.headers.get("Set-Cookie")], [403, null], site);
  }
  assert.equal((await form("/go", values, { "Sec-Fetch-Site": "same-origin", Origin: "null" })).status, 303);
});

test("a player can see, sign out of and delete everything", async () => {
  const session = await signIn("google", "a");
  const before = await player(session);
  const other = await signIn("google", "a");
  const { body: mine } = await post("/me", { session });
  assert.deepEqual([mine.logins.length, mine.logins[0].provider, mine.sessions.length, mine.blocked], [1, "google", 2, false]);
  await post("/signout", { session: other });
  assert.equal((await post("/me", { session: other })).status, 401);
  assert.equal((await post("/delete", { session })).status, 200);
  for (const table of ["accounts", "logins", "sessions", "codes"]) assert.equal(rows(table).length, 0, table);
  assert.equal((await post("/assert", { session, server: SERVER, key: KEY, nonce: NONCE })).status, 401);
  assert.equal(await player(await signIn("google", "a")), before, "a new start does not shake off a server's ban");
  const [a, b] = [await signIn("google", "a"), await signIn("google", "a")];
  await post("/signout-everywhere", { session: a });
  assert.equal((await post("/me", { session: b })).status, 401);
});

test("a blocked player gets no statement, and deleting does not lift the block", async () => {
  const session = await signIn("google", "a");
  env.DB.db.exec("UPDATE accounts SET blocked = 1");
  assert.equal((await post("/assert", { session, server: SERVER, key: KEY, nonce: NONCE })).status, 403);
  assert.equal((await post("/delete", { session })).status, 200);
  assert.deepEqual([rows("logins").length, rows("sessions").length, rows("accounts").length], [0, 0, 1]);
  const { me, code } = await browser("google", "a");
  assert.equal((await post("/token", { code, verifier: me.verifier })).status, 409);
});

test("sessions end, and there are at most ten", async () => {
  const session = await signIn("google", "a");
  env.DB.db.exec("UPDATE sessions SET expires = 1");
  assert.equal((await post("/me", { session })).status, 401);
  await browser();
  env.DB.db.exec("UPDATE codes SET expires = 1");
  await issuer.scheduled({}, env);
  assert.equal(rows("sessions").length + rows("codes").length, 0);
  for (let n = 0; n < 12; n++) await signIn("google", "a");
  assert.equal(rows("sessions").length, 10);
});

test("odd requests are refused without details", async () => {
  const session = await signIn("google", "a");
  const good = { session, server: SERVER, key: KEY, nonce: NONCE };
  for (const [body, status] of [
    ["", 413],
    ["{", 400],
    ["null", 400],
    ["[]", 400],
    [{ ...good, more: "x" }, 400],
    [{ ...good, nonce: undefined }, 400],
    [{ ...good, nonce: 7 }, 400],
    [{ ...good, server: SERVER.toUpperCase() }, 400],
    [{ ...good, key: KEY.slice(2) }, 400],
    [{ ...good, session: "x" }, 401],
    [{ ...good, session: "x".repeat(43) }, 401],
    [{ ...good, session: "x".repeat(3000) }, 413],
  ])
    assert.equal((await post("/assert", body)).status, status, JSON.stringify(body).slice(0, 80));
  assert.equal((await post("/assert", good, { Origin: "https://evil.example" })).status, 403);
  assert.equal((await post("/assert", good, { "Content-Type": "text/plain" })).status, 415);
  assert.equal((await ask("/assert")).status, 405);
  for (const path of ["/", "/callback/constructor", "/constructor", "/callback/"]) assert.equal((await ask(path)).status, 404, path);
  env.DB.prepare = () => {
    throw new Error("secret detail");
  };
  assert.deepEqual(await post("/assert", good), { status: 500, body: { error: "Something went wrong." } });
});

test("limits hold for a sender and for an account", async () => {
  const session = await signIn("google", "a");
  const good = { session, server: SERVER, key: KEY, nonce: NONCE };
  const seen = [];
  for (let n = 0; n < 21; n++) seen.push((await post("/assert", good)).status);
  assert.deepEqual([seen.filter((s) => s === 200).length, seen.at(-1)], [20, 429]);
  const keys = [];
  env.SENDER_LIMIT = { limit: async ({ key }) => (keys.push(key), { success: false }) };
  for (const ip of ["203.0.113.7", "2001:db8:1:2:3:4:5:6"]) assert.equal((await post("/me", { session }, { "CF-Connecting-IP": ip })).status, 429);
  assert.deepEqual(keys, ["203.0.113.7", "2001:db8:1:2"]);
  for (const ip of ["2001:db8::1", "2001:db8::7:8:9:a", "2001:db8:0:0:1:2:3:4"]) assert.equal(network(ip), "2001:db8:0:0", ip);
  assert.deepEqual(["::1", "fe80::", ""].map(network), ["0:0:0:0", "fe80:0:0:0", ""]);
});

test("without its settings the service is off, and only ready providers are offered", async () => {
  const link = `/start?${new URLSearchParams(flow(launcher()))}`;
  env.DISCORD_CLIENT_SECRET = "";
  const text = await (await ask(link)).text();
  assert.ok(text.includes("Continue with Google") && !text.includes("Discord"));
  assert.equal((await form("/go", { ...flow(launcher()), provider: "discord", year: adult })).status, 400);
  const all = env;
  for (const missing of [{ ISSUER_OPEN: "no" }, { PEPPER: "" }, { SIGNING_KEY_A: "" }, { SIGNING_KEY_USE: "B" }, { MIN_AGE: "x" }]) {
    env = { ...all, ...missing };
    assert.equal((await ask(link)).status, 503, JSON.stringify(missing));
  }
});
