// The companies a player can sign in with. We ask each only for its user number: no email address, no name.
import { fromBase64Url, toBase64Url } from "./assertion.js";

const text = new TextEncoder();
const SKEW = 60;

/** `needs` lists the settings a provider must have to be offered; `pkce` says whether it documents PKCE for this flow. */
export const PROVIDERS = {
  google: {
    label: "Google",
    needs: ["GOOGLE_CLIENT_ID", "GOOGLE_CLIENT_SECRET"],
    authorize: "https://accounts.google.com/o/oauth2/v2/auth",
    token: "https://oauth2.googleapis.com/token",
    keys: "https://www.googleapis.com/oauth2/v3/certs",
    issuers: ["https://accounts.google.com", "accounts.google.com"],
    scope: "openid",
    pkce: true,
    client: (env) => env.GOOGLE_CLIENT_ID,
    secret: (env) => env.GOOGLE_CLIENT_SECRET,
  },
  apple: {
    label: "Apple",
    needs: ["APPLE_CLIENT_ID", "APPLE_TEAM_ID", "APPLE_KEY_ID", "APPLE_PRIVATE_KEY"],
    authorize: "https://appleid.apple.com/auth/authorize",
    token: "https://appleid.apple.com/auth/token",
    keys: "https://appleid.apple.com/auth/keys",
    issuers: ["https://appleid.apple.com"],
    // Without a scope Apple shares only the user number and may answer with an ordinary redirect.
    scope: "",
    pkce: false,
    client: (env) => env.APPLE_CLIENT_ID,
    secret: appleSecret,
  },
  discord: {
    label: "Discord",
    needs: ["DISCORD_CLIENT_ID", "DISCORD_CLIENT_SECRET"],
    authorize: "https://discord.com/oauth2/authorize",
    token: "https://discord.com/api/oauth2/token",
    // Not OpenID Connect: we ask Discord who the token belongs to, and keep only the number.
    user: "https://discord.com/api/users/@me",
    scope: "identify",
    pkce: true,
    client: (env) => env.DISCORD_CLIENT_ID,
    secret: (env) => env.DISCORD_CLIENT_SECRET,
  },
};

export const offered = (env) => Object.keys(PROVIDERS).filter((id) => PROVIDERS[id].needs.every((name) => env[name]));

/** Apple's client secret is a short statement signed with the key from the developer account. */
async function appleSecret(env, now) {
  const pem = env.APPLE_PRIVATE_KEY.replace(/-----[^-]+-----/g, "").replace(/\s+/g, "");
  const der = Uint8Array.from(atob(pem), (c) => c.charCodeAt(0));
  const curve = { name: "ECDSA", namedCurve: "P-256" };
  const key = await crypto.subtle.importKey("pkcs8", der, curve, false, ["sign"]);
  const part = (value) => toBase64Url(text.encode(JSON.stringify(value)));
  const claims = { iss: env.APPLE_TEAM_ID, iat: now, exp: now + 300, aud: "https://appleid.apple.com", sub: env.APPLE_CLIENT_ID };
  const body = `${part({ alg: "ES256", kid: env.APPLE_KEY_ID })}.${part(claims)}`;
  const signature = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, key, text.encode(body));
  return `${body}.${toBase64Url(new Uint8Array(signature))}`;
}

export function authorizeUrl(id, env, { redirect, state, nonce, challenge }) {
  const provider = PROVIDERS[id];
  const query = { client_id: provider.client(env), redirect_uri: redirect, response_type: "code", state };
  if (provider.scope) query.scope = provider.scope;
  if (provider.keys) query.nonce = nonce;
  if (provider.pkce) Object.assign(query, { code_challenge: challenge, code_challenge_method: "S256" });
  if (id === "apple") query.response_mode = "query";
  if (id === "google") query.prompt = "select_account";
  return `${provider.authorize}?${new URLSearchParams(query)}`;
}

async function json(url, init) {
  const reply = await fetch(url, { ...init, redirect: "manual", signal: AbortSignal.timeout(8000) });
  if (!reply.ok) throw new Error("the provider refused");
  return reply.json();
}

/** The provider's number for the player who came back with `code`. Its tokens are dropped here. */
export async function subject(id, env, { code, redirect, verifier, nonce, now }) {
  const provider = PROVIDERS[id];
  const form = {
    grant_type: "authorization_code",
    code,
    redirect_uri: redirect,
    client_id: provider.client(env),
    client_secret: await provider.secret(env, now),
  };
  if (provider.pkce) form.code_verifier = verifier;
  const tokens = await json(provider.token, { method: "POST", body: new URLSearchParams(form) });
  const found = provider.user
    ? (await json(provider.user, { headers: { Authorization: `Bearer ${tokens.access_token}` } })).id
    : (await claims(tokens.id_token, provider, { audience: provider.client(env), nonce, now })).sub;
  if (typeof found !== "string" || found.length < 1 || found.length > 255) throw new Error("no user number");
  return found;
}

/** The contents of an ID token whose signature, issuer, audience, nonce and time are right. */
export async function claims(token, provider, { audience, nonce, now }) {
  const parts = String(token).split(".");
  if (parts.length !== 3) throw new Error("not a token");
  const [head, body] = parts.slice(0, 2).map((part) => JSON.parse(new TextDecoder().decode(fromBase64Url(part))));
  // The algorithm is ours to choose, never the token's.
  if (head.alg !== "RS256" || typeof head.kid !== "string") throw new Error("wrong algorithm");
  const key = await crypto.subtle.importKey(
    "jwk",
    await providerKey(provider.keys, head.kid, now),
    { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
    false,
    ["verify"],
  );
  const signed = text.encode(`${parts[0]}.${parts[1]}`);
  if (!(await crypto.subtle.verify("RSASSA-PKCS1-v1_5", key, fromBase64Url(parts[2]), signed)))
    throw new Error("wrong signature");
  const fits =
    provider.issuers.includes(body.iss) &&
    body.aud === audience &&
    (body.azp === undefined || body.azp === audience) &&
    body.nonce === nonce &&
    Number.isFinite(body.exp) &&
    body.exp > now - SKEW &&
    Number.isFinite(body.iat) &&
    body.iat < now + SKEW;
  if (!fits) throw new Error("not for us, or not now");
  return body;
}

const kept = new Map();

/** A provider's public key, from memory for up to an hour; an unknown key ID asks again, at most once a minute. */
async function providerKey(url, kid, now) {
  const pick = (entry) => entry?.keys.find((key) => key.kid === kid && key.kty === "RSA");
  let entry = kept.get(url);
  const age = entry ? now - entry.at : Infinity;
  if (age > 3600 || age < 0 || (!pick(entry) && age > 60)) {
    entry = { keys: (await json(url)).keys, at: now };
    kept.set(url, entry);
  }
  const key = pick(entry);
  if (!key) throw new Error("unknown key");
  return { kty: "RSA", n: key.n, e: key.e };
}
