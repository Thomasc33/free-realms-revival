// Makes the service's secrets. The secret goes to standard output, straight into the secret store, and nowhere else:
//   node keygen.js signing | npx wrangler secret put SIGNING_KEY_A     (prints the public key for game servers)
//   node keygen.js pepper  | npx wrangler secret put PEPPER
import { fromBase64Url, toBase64Url, toHex } from "./assertion.js";

const kind = process.argv[2];
if (process.stdout.isTTY) {
  console.error("Send this into `npx wrangler secret put NAME`, so that the secret is never on the screen.");
  process.exit(1);
}
if (kind === "signing") {
  const pair = await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"]);
  const { x, d } = await crypto.subtle.exportKey("jwk", pair.privateKey);
  process.stdout.write(JSON.stringify({ x, d }));
  console.error(`Public key for game servers: ${toHex(fromBase64Url(x))}`);
} else if (kind === "pepper") {
  process.stdout.write(toBase64Url(crypto.getRandomValues(new Uint8Array(32))));
} else {
  console.error("Say which: signing or pepper.");
  process.exit(1);
}
