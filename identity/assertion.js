// The signed statement a game server checks, and the keyed hashes behind it.
// `prototype/osfr-tools/src/linked_identity.rs` reads it; vectors.json holds an example both must agree on.
//
//   version 1 | key ID 8 | player ID 16 | issued u64 LE | expires u64 LE | Ed25519 signature 64   = 105 bytes
//
// The signature also covers the server's identity, the player's public key on that server and the login nonce.
// They are not in the statement: a server puts in its own, so a statement made for another login cannot pass.

const VERSION = 1; // Ed25519 and this layout; there is no other algorithm to ask for.
const DOMAIN = new TextEncoder().encode("osfr-linked-id-v1");
export const LIFETIME = 120;

export const toHex = (bytes) => Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
export const fromHex = (text) => Uint8Array.from(text.match(/../g) ?? [], (pair) => parseInt(pair, 16));
export const toBase64Url = (bytes) =>
  btoa(String.fromCharCode(...bytes)).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
export const fromBase64Url = (text) =>
  Uint8Array.from(atob(text.replaceAll("-", "+").replaceAll("_", "/")), (c) => c.charCodeAt(0));

export const sha256 = async (bytes) =>
  new Uint8Array(await crypto.subtle.digest("SHA-256", typeof bytes === "string" ? new TextEncoder().encode(bytes) : bytes));

/** HMAC-SHA-256 under the service's one long-lived secret. `purpose` keeps the uses apart. */
export async function keyed(pepper, purpose, text) {
  const raw = new TextEncoder().encode(pepper.trim());
  const key = await crypto.subtle.importKey("raw", raw, { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  return new Uint8Array(await crypto.subtle.sign("HMAC", key, new TextEncoder().encode(`${purpose}\n${text}`)));
}

/** The player's ID on one server. Servers with different identities cannot tell that their IDs are the
 *  same person; servers that share one identity get the same ID (DESIGN.md, "Left open"). */
export const playerId = async (pepper, account, server) =>
  (await keyed(pepper, "player-v1", `${account}\n${server}`)).slice(0, 16);

/** `jwk` is the text keygen.js makes; `server`, `key` and `nonce` are 32 bytes each. */
export async function sign(jwk, { player, server, key, nonce, now }) {
  const { x, d } = JSON.parse(jwk);
  const secret = await crypto.subtle.importKey("jwk", { kty: "OKP", crv: "Ed25519", x, d }, "Ed25519", false, ["sign"]);
  const head = new Uint8Array(41);
  head[0] = VERSION;
  head.set((await sha256(fromBase64Url(x))).slice(0, 8), 1);
  head.set(player, 9);
  const view = new DataView(head.buffer);
  view.setBigUint64(25, BigInt(now), true);
  view.setBigUint64(33, BigInt(now + LIFETIME), true);
  const message = Uint8Array.from([...DOMAIN, ...head, ...server, ...key, ...nonce]);
  return Uint8Array.from([...head, ...new Uint8Array(await crypto.subtle.sign("Ed25519", secret, message))]);
}
