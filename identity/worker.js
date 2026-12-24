// The optional shared ID: a player signs in with Google, Apple or Discord in the browser, the launcher gets a session,
// and with it a short statement for one login on one game server. No game server ever sees a provider's token or the
// session, and neither does the launcher see a provider's token. DESIGN.md has the reasons. Nothing is logged.
import { LIFETIME, fromHex, keyed, playerId, sha256, sign, toBase64Url, toHex } from "./assertion.js";
import { PROVIDERS, authorizeUrl, offered, subject } from "./providers.js";

const MAX_BODY = 2048;
const FLOW_SECONDS = 600;
const CODE_SECONDS = 120;
const SESSION_SECONDS = 90 * 24 * 3600;
const MOST_SESSIONS = 10;
const RANDOM = /^[A-Za-z0-9_-]{43}$/; // 32 bytes
const HEX32 = /^[0-9a-f]{64}$/;

const seconds = () => Math.floor(Date.now() / 1000);
const random = () => toBase64Url(crypto.getRandomValues(new Uint8Array(32)));
const hashed = async (text) => toHex(await sha256(text));
/** Compares hashes, so the time it takes says nothing about the secret. */
const same = async (a, b) => (await hashed(a)) === (await hashed(b));

const HEADERS = {
  "Cache-Control": "no-store",
  "X-Content-Type-Options": "nosniff",
  "Referrer-Policy": "no-referrer",
  "Strict-Transport-Security": "max-age=31536000",
};
const answer = (status, body) => Response.json(body, { status, headers: HEADERS });
class Refusal extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}
const refuse = (status, message) => {
  throw new Refusal(status, message);
};

// No form-action rule: browsers apply it to the redirects after the form too, and those go to the provider and back
// to the player's own PC. Nothing a visitor sends is put on a page unless it matched a pattern without any markup.
const page = (status, body, headers = {}) =>
  new Response(
    `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<title>Shared ID</title><style>body{font:18px/1.5 system-ui;max-width:34em;margin:3em auto;padding:0 1em}
button,input{font:inherit;padding:.5em 1em;margin:.3em .3em .3em 0}</style>${body}</html>`,
    {
      status,
      headers: {
        ...HEADERS,
        ...headers,
        "Content-Type": "text/html; charset=utf-8",
        "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'",
      },
    },
  );
const go = (location, cookie) =>
  new Response(null, { status: 303, headers: { ...HEADERS, Location: location, ...(cookie && { "Set-Cookie": cookie }) } });

const setCookie = (name, value, age) => `__Host-${name}=${value}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=${age}`;
const readCookie = (request, name) =>
  (request.headers.get("Cookie") ?? "")
    .split(";")
    .map((part) => part.trim())
    .find((part) => part.startsWith(`__Host-${name}=`))
    ?.slice(name.length + 8);

const LATER = `<h1>You can play without this</h1><p>We cannot make a shared ID for you. You do not need one: your own
world on your own computer is fully open to you. You can close this page.</p>`;

// ---- In the browser ------------------------------------------------------------------------------------------------

/** What the launcher put in the link: where it listens on this PC, its PKCE challenge and its own check value. */
function asked(values) {
  const [port, challenge, state] = ["port", "challenge", "state"].map((name) => values.get(name) ?? "");
  const good = /^[1-9][0-9]{3,4}$/.test(port) && Number(port) >= 1024 && Number(port) <= 65535;
  if (!good || !RANDOM.test(challenge) || !RANDOM.test(state)) refuse(400, "Start again from the launcher.");
  return { port, challenge, state };
}

function start(request, env) {
  const { port, challenge, state } = asked(new URL(request.url).searchParams);
  if (readCookie(request, "later")) return page(200, LATER);
  const buttons = offered(env)
    .map((id) => `<button name="provider" value="${id}">Continue with ${PROVIDERS[id].label}</button>`)
    .join("");
  return page(
    200,
    `<h1>Make or use a shared ID</h1>
<p>This is optional. Servers that ask for a shared ID can then see that you are the same player as last time. Each server
sees a different number, and never your name, email address or account.</p>
<p><strong>Go on only if you just pressed the sign-in button in your own launcher.</strong> If somebody sent you this link, close the page.</p>
<p>We keep a scrambled form of your account's number and the day you joined. You can delete it in the launcher.</p>
<form method="post" action="/go"><input type="hidden" name="port" value="${port}">
<input type="hidden" name="challenge" value="${challenge}"><input type="hidden" name="state" value="${state}">
<p><label>Which year were you born? <input name="year" inputmode="numeric" pattern="[0-9]{4}" maxlength="4" size="6"
autocomplete="off" required></label><br><small>We use this once and do not keep it.</small></p>${buttons}</form>`,
  );
}

async function leave(request, env) {
  // Only our own page may send this form; another website's would skip the page and its question. Not `Origin`: with
  // our no-referrer rule browsers send "null" there. A browser too old for this header is let through.
  if ((request.headers.get("Sec-Fetch-Site") ?? "same-origin") !== "same-origin") refuse(403, "Start again from the launcher.");
  const values = new URLSearchParams(await body(request, "application/x-www-form-urlencoded"));
  const { port, challenge, state } = asked(values);
  const [provider, year] = [values.get("provider"), values.get("year") ?? ""];
  if (!offered(env).includes(provider)) refuse(400, "Start again from the launcher.");
  const thisYear = new Date().getUTCFullYear();
  if (!/^[0-9]{4}$/.test(year) || Number(year) < thisYear - 120 || Number(year) > thisYear)
    refuse(400, "That is not a year of birth. Go back and try again.");
  // Only the year is asked, so whoever may still have a birthday to come this year counts as younger.
  if (readCookie(request, "later") || thisYear - Number(year) <= Number(env.MIN_AGE))
    return page(200, LATER, { "Set-Cookie": setCookie("later", "1", 24 * 3600) });
  const ours = random();
  const flow = [provider, port, challenge, state, ours, seconds() + FLOW_SECONDS].join(".");
  const mark = toBase64Url(await keyed(env.PEPPER, "flow-v1", flow));
  const { verifier, nonce } = await flowSecrets(env, ours);
  const location = authorizeUrl(provider, env, {
    redirect: callbackUrl(request, provider),
    state: ours,
    nonce,
    challenge: toBase64Url(await sha256(verifier)),
  });
  return go(location, setCookie("flow", `${flow}.${mark}`, FLOW_SECONDS));
}

const callbackUrl = (request, provider) => `${new URL(request.url).origin}/callback/${provider}`;

/** Our own PKCE verifier and nonce for the provider: made from the flow, so that nothing has to be stored. */
async function flowSecrets(env, ours) {
  const [verifier, nonce] = await Promise.all(["verifier-v1", "nonce-v1"].map((use) => keyed(env.PEPPER, use, ours)));
  return { verifier: toBase64Url(verifier), nonce: toBase64Url(nonce) };
}

async function callback(request, env, provider) {
  const query = new URL(request.url).searchParams;
  const parts = (readCookie(request, "flow") ?? "").split(".");
  const mark = parts.pop();
  const [id, port, challenge, state, ours, until] = parts;
  const good =
    parts.length === 6 &&
    (await same(mark, toBase64Url(await keyed(env.PEPPER, "flow-v1", parts.join("."))))) &&
    id === provider &&
    Number(until) >= seconds() &&
    (await same(ours, query.get("state") ?? ""));
  if (!good) refuse(400, "This sign-in is too old or began somewhere else. Start again from the launcher.");
  const home = (result) => go(`http://127.0.0.1:${port}/?${new URLSearchParams({ ...result, state })}`, setCookie("flow", "", 0));
  const given = query.get("code");
  if (!given || given.length > 2048) return home({ error: "stopped" });
  let number;
  try {
    const { verifier, nonce } = await flowSecrets(env, ours);
    number = await subject(provider, env, { code: given, redirect: callbackUrl(request, provider), verifier, nonce, now: seconds() });
  } catch {
    return home({ error: "provider" });
  }
  const code = random();
  const who = toHex(await keyed(env.PEPPER, "subject-v1", `${provider}\n${number}`));
  await env.DB.prepare("INSERT INTO codes (hash, provider, subject, challenge, expires) VALUES (?, ?, ?, ?, ?)")
    .bind(await hashed(code), provider, who, challenge, seconds() + CODE_SECONDS)
    .run();
  return home({ code });
}

// ---- For the launcher ----------------------------------------------------------------------------------------------

async function body(request, type) {
  if (request.headers.get("Content-Type")?.split(";")[0].trim() !== type) refuse(415, "Wrong content type.");
  const length = Number(request.headers.get("Content-Length"));
  if (!(length > 0 && length <= MAX_BODY)) refuse(413, "Wrong length.");
  return request.text();
}

async function fields(request, names) {
  // The launcher is not a web page; a web page has no business here.
  if (request.headers.has("Origin")) refuse(403, "This is for the launcher.");
  let sent;
  try {
    sent = JSON.parse(await body(request, "application/json"));
  } catch (error) {
    if (error instanceof Refusal) throw error;
    refuse(400, "Not JSON.");
  }
  const right = sent !== null && typeof sent === "object" && Object.keys(sent).sort().join() === [...names].sort().join();
  if (!right || !names.every((name) => typeof sent[name] === "string")) refuse(400, "Wrong fields.");
  return sent;
}

/** The account of a signed-in launcher. */
async function signedIn(env, session) {
  if (!RANDOM.test(session)) refuse(401, "Sign in again.");
  const row = await env.DB.prepare(
    "SELECT s.account, a.blocked, a.created FROM sessions s JOIN accounts a ON a.id = s.account WHERE s.hash = ? AND s.expires > ?",
  )
    .bind(await hashed(session), seconds())
    .first();
  return row ?? refuse(401, "Sign in again.");
}

/** Spends the one-time code. The code alone is worth nothing: only the launcher that began has the verifier. */
async function collect(env, { code, verifier }) {
  if (!RANDOM.test(code) || !RANDOM.test(verifier)) refuse(400, "Wrong code.");
  const row = await env.DB.prepare("DELETE FROM codes WHERE hash = ? RETURNING provider, subject, challenge, expires")
    .bind(await hashed(code))
    .first();
  if (!row || row.expires < seconds() || !(await same(row.challenge, toBase64Url(await sha256(verifier)))))
    refuse(400, "Wrong code.");
  return row;
}

const ownerOf = (env, { provider, subject }) =>
  env.DB.prepare("SELECT account FROM logins WHERE provider = ? AND subject = ?").bind(provider, subject).first();
// Both only while the account exists: another request may delete it in between, and a login without an account could
// never sign in again. Another request may also have added the same login first; look the owner up afterwards.
const addLogin = (env, { provider, subject }, account) =>
  env.DB.prepare(
    "INSERT OR IGNORE INTO logins (provider, subject, account, added) SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM accounts WHERE id = ?3)",
  ).bind(provider, subject, account, seconds());
const addSession = (env, hash, account, expires) =>
  env.DB.prepare(
    "INSERT INTO sessions (hash, account, expires) SELECT ?1, ?2, ?3 WHERE EXISTS (SELECT 1 FROM accounts WHERE id = ?2)",
  ).bind(hash, account, expires);

const POSTS = {
  /** Signs in, and makes the account the first time. */
  "/token": async (request, env) => {
    const login = await collect(env, await fields(request, ["code", "verifier"]));
    let account = (await ownerOf(env, login))?.account;
    if (!account) {
      // The same first sign-in always gives the same account, so deleting it is not a way around a server's ban,
      // and nothing has to be remembered about a deleted one.
      account = toHex(await keyed(env.PEPPER, "account-v1", `${login.provider}\n${login.subject}`));
      if (!(await env.DB.prepare("SELECT 1 FROM accounts WHERE id = ?").bind(account).first()))
        await env.DB.batch([
          env.DB.prepare("INSERT OR IGNORE INTO accounts (id, created) VALUES (?, ?)").bind(account, seconds()),
          addLogin(env, login, account),
        ]);
      // The same player may be signing in twice at once, and the other request made it all in between. Only an account
      // that still has no such login is one that was blocked and then deleted.
      account = (await ownerOf(env, login))?.account ?? refuse(409, "This sign-in no longer belongs to a shared ID.");
    }
    const session = random();
    const expires = seconds() + SESSION_SECONDS;
    const [, added] = await env.DB.batch([
      env.DB.prepare(
        "DELETE FROM sessions WHERE account = ?1 AND hash NOT IN (SELECT hash FROM sessions WHERE account = ?1 ORDER BY expires DESC LIMIT ?2)",
      ).bind(account, MOST_SESSIONS - 1),
      addSession(env, await hashed(session), account, expires),
    ]);
    if (!added.meta.changes) refuse(401, "Sign in again.");
    return { session, expires };
  },

  /** Adds another way to sign in. There is no way to take one off: whoever stole a session could use it to lock the
   *  player out for good. It takes the session and a fresh sign-in together; nothing is matched by email. */
  "/link": async (request, env) => {
    const sent = await fields(request, ["session", "code", "verifier"]);
    const { account } = await signedIn(env, sent.session);
    const login = await collect(env, sent);
    await addLogin(env, login, account).run();
    const owner = (await ownerOf(env, login)) ?? refuse(401, "Sign in again.");
    if (owner.account !== account) refuse(409, "This sign-in already belongs to another shared ID.");
    return {};
  },

  /** The statement for one login on one server. Nothing about it is stored. */
  "/assert": async (request, env) => {
    const { session, server, key, nonce } = await fields(request, ["session", "server", "key", "nonce"]);
    if (![server, key, nonce].every((value) => HEX32.test(value))) refuse(400, "Wrong fields.");
    const { account, blocked } = await signedIn(env, session);
    if (blocked) refuse(403, "This shared ID is blocked.");
    if (!(await env.ACCOUNT_LIMIT.limit({ key: account })).success) refuse(429, "Too many logins. Wait a minute.");
    const statement = await sign(env[`SIGNING_KEY_${env.SIGNING_KEY_USE}`], {
      player: await playerId(env.PEPPER, account, server),
      server: fromHex(server),
      key: fromHex(key),
      nonce: fromHex(nonce),
      now: seconds(),
    });
    return { assertion: toHex(statement), lifetime: LIFETIME };
  },

  /** Everything we hold about the player. */
  "/me": async (request, env) => {
    const { account, created, blocked } = await signedIn(env, (await fields(request, ["session"])).session);
    const rows = async (sql) => (await env.DB.prepare(sql).bind(account).all()).results;
    return {
      account,
      created,
      blocked: Boolean(blocked),
      logins: await rows("SELECT provider, subject, added FROM logins WHERE account = ?"),
      sessions: await rows("SELECT expires FROM sessions WHERE account = ?"),
    };
  },

  "/signout": async (request, env) => {
    const { session } = await fields(request, ["session"]);
    await env.DB.prepare("DELETE FROM sessions WHERE hash = ?").bind(await hashed(session)).run();
    return {};
  },

  "/signout-everywhere": async (request, env) => {
    const { account } = await signedIn(env, (await fields(request, ["session"])).session);
    await env.DB.prepare("DELETE FROM sessions WHERE account = ?").bind(account).run();
    return {};
  },

  /** Deletes the player's data. Of a blocked account the keyed ID stays, or deleting would lift the block. */
  "/delete": async (request, env) => {
    const { account } = await signedIn(env, (await fields(request, ["session"])).session);
    await env.DB.batch([
      env.DB.prepare("DELETE FROM logins WHERE account = ?").bind(account),
      env.DB.prepare("DELETE FROM sessions WHERE account = ?").bind(account),
      env.DB.prepare("DELETE FROM accounts WHERE id = ? AND blocked = 0").bind(account),
    ]);
    return {};
  },
};

/** Whom the request limit counts. One home or phone gets a whole /64 network with IPv6, so its first four groups,
 *  written out: "2001:db8::1" and "2001:db8::2" are the same network. */
export function network(ip) {
  if (!ip.includes(":")) return ip;
  const [head, tail] = ip.split("::").map((part) => (part ? part.split(":") : []));
  const zeros = tail ? Array(Math.max(0, 8 - head.length - tail.length)).fill("0") : [];
  return [...head, ...zeros, ...(tail ?? [])].slice(0, 4).join(":");
}

const open = (env) =>
  env.ISSUER_OPEN === "yes" &&
  env.PEPPER?.length >= 32 &&
  Boolean(env[`SIGNING_KEY_${env.SIGNING_KEY_USE}`]) &&
  Number(env.MIN_AGE) >= 13 &&
  offered(env).length > 0;

async function route(request, env) {
  const { pathname } = new URL(request.url);
  const post = Object.hasOwn(POSTS, pathname) ? POSTS[pathname] : null;
  const back = pathname.startsWith("/callback/") ? pathname.slice("/callback/".length) : null;
  const browser = pathname === "/start" || pathname === "/go" || (back !== null && Object.hasOwn(PROVIDERS, back));
  try {
    if (!post && !browser) refuse(404, "There is nothing here.");
    if (request.method !== (post || pathname === "/go" ? "POST" : "GET")) refuse(405, "Wrong method.");
    if (!open(env)) refuse(503, "The shared ID is switched off. You can play without it.");
    const sender = network(request.headers.get("CF-Connecting-IP") ?? "");
    if (!(await env.SENDER_LIMIT.limit({ key: sender })).success) refuse(429, "Too many requests. Wait a minute.");
    if (post) return answer(200, await post(request, env));
    if (pathname === "/start") return start(request, env);
    return pathname === "/go" ? await leave(request, env) : await callback(request, env, back);
  } catch (error) {
    // Never why, beyond our own words: an error of the database or a provider could hold private details.
    const [status, message] = error instanceof Refusal ? [error.status, error.message] : [500, "Something went wrong."];
    return browser ? page(status, `<h1>That did not work</h1><p>${message}</p>`) : answer(status, { error: message });
  }
}

export default {
  fetch: route,
  async scheduled(_event, env) {
    const now = seconds();
    await env.DB.batch(["codes", "sessions"].map((table) => env.DB.prepare(`DELETE FROM ${table} WHERE expires < ?`).bind(now)));
  },
};
