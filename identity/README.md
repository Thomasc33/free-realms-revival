# Shared ID (optional)

A small service with which a player can show servers that they are the same player as last time, by signing in with Google,
Apple or Discord. **It is off and nothing is deployed.** Nobody needs it to play. [DESIGN.md](DESIGN.md) says how it works, what it protects
against and what it keeps.

| File | What it is |
|---|---|
| `worker.js` | the service, a Cloudflare Worker |
| `providers.js` | Google, Apple and Discord |
| `assertion.js` | the signed statement and the hashes |
| `schema.sql` | everything it stores |
| `keygen.js` | makes the secrets |
| `vectors.json` | an example that the service and the game server must agree on |

The launcher's half is `launcher/src/account_link.rs`, the server's `prototype/osfr-tools/src/linked_identity.rs`.

Tests: `cd identity`, then `node --test` (tested with Node 26; it needs `node:sqlite`). They contact nobody.

## Before you start

The owner decided on 2026-12-23: the service launches **switched off**, and legal advice comes before switching it on; the minimum age stays **16**; the player
ID stays separate for each server identity. Players under 16 get solo play only: the launcher asks for the month and year of birth
and decides (`launcher/src/age.rs`, `MIN_AGE`; keep it the same as `MIN_AGE` in `wrangler.toml`). The phone app will use the same rule.

**Do not switch it on before the launcher asks when a known server identity appears at a new address.** That is not built yet. Without it,
hosts who share one identity can follow a player across their servers (DESIGN.md, "Left open", 3).

1. **Ask a lawyer** about children (COPPA, GDPR); DESIGN.md has the questions.
2. **Write a privacy notice** with a contact address and put it on the website. Google and Apple ask for its address.
3. **Choose the service's address and keep it**, best a name on a domain of your own, such as `id.example.com`. The providers, the launcher
   and every sign-in depend on it. A `workers.dev` address works too; everyone can see it, so choose a name that is not your own.

## Switch it on

You need a free Cloudflare account, [Node](https://nodejs.org), a Google account and your Apple developer account. Run the commands in this folder.
Below, `https://ID` is the service's address.

1. **Database.** `npx wrangler d1 create shared-id` prints a `database_id`; put it into `wrangler.toml`. Then
   `npx wrangler d1 execute shared-id --remote --file schema.sql`.
2. **Google.** In the [Google Cloud console](https://console.cloud.google.com) make a project, then under **Google Auth Platform**:
   - fill in **Branding** (name, website, privacy notice), and under **Audience** choose **External** and publish the app;
   - under **Data access** add only `openid`;
   - under **Clients** create a **Web application** (not Desktop) with the redirect address `https://ID/callback/google`.
   - Put the client ID into `GOOGLE_CLIENT_ID` in `wrangler.toml`, then run `npx wrangler secret put GOOGLE_CLIENT_SECRET` and paste the secret.
3. **Apple** (needed as soon as an iOS app offers another sign-in). In the [developer account](https://developer.apple.com/account), under **Identifiers**:
   - make or pick an **App ID** with **Sign in with Apple**;
   - make a **Services ID** for it, with your domain and the return address `https://ID/callback/apple`;
   - under **Keys** make a key for Sign in with Apple and download the `.p8` file. Apple gives it only once.
   - Put the Services ID, your Team ID and the key's ID into `APPLE_CLIENT_ID`, `APPLE_TEAM_ID` and `APPLE_KEY_ID`.
   - Store the key. PowerShell: `Get-Content -Raw AuthKey_XXXX.p8 | npx wrangler secret put APPLE_PRIVATE_KEY`.
4. **Discord** (optional). In the [developer portal](https://discord.com/developers/applications) make an application; under **OAuth2** add
   the redirect `https://ID/callback/discord`. The client ID goes into `DISCORD_CLIENT_ID`, the secret into `npx wrangler secret put DISCORD_CLIENT_SECRET`.
5. **Our own secrets.** Cloudflare never shows a stored secret again, and **without `PEPPER` every player would become a stranger**. So make it once,
   keep a copy in a password manager, and delete the file:
   ```
   node keygen.js pepper > pepper.txt
   Get-Content -Raw pepper.txt | npx wrangler secret put PEPPER
   ```
   The signing key needs no copy, because it can be replaced. This prints the **public key for game servers**; write it down:
   `node keygen.js signing | npx wrangler secret put SIGNING_KEY_A`
6. **Publish.** Set `ISSUER_OPEN = "yes"` in `wrangler.toml`, then `npx wrangler deploy`. For your own domain, add it in the Cloudflare
   dashboard under the Worker's **Settings > Domains & Routes** first. Wrangler may ask to create the Worker at the first secret; say yes.
7. **Tell the launcher.** Set `ISSUER_URL` in `launcher/src/account_link.rs` to `https://ID` (no `/` at the end) and release a launcher.
   The shared ID then appears under **Settings > Advanced settings**.
8. **Tell the hosts.** Publish the public key from step 5. See below.
9. **Try it:** sign in with each company, join a test server with `accept`, then `require`, press **Copy my data**, then delete the shared ID.

Never put a secret, the `.p8` file or `pepper.txt` into this repository.

## For a host

`osfr-login` takes two options; without them it ignores shared IDs:

- `--shared-id ignore|accept|require`. `accept` notes the shared ID of players who show one. `require` takes only players with one, and one account for each;
  accounts with the admin role are exempt.
- `--shared-id-keys FILE`: a text file with the issuer's public key, 64 hex digits, one a line, at most four.

The links are in `<accounts file>.shared-ids.json` (for `accounts.json`: `accounts.shared-ids.json`). To let a player start over, stop the server and take their entry out.
Move, restore or delete the two files together: old links next to new accounts belong to the wrong players.
`freerealms-server` and the launcher's Host page do not pass these options yet.

## Later

- **Block somebody everywhere:** `npx wrangler d1 execute shared-id --remote --command "UPDATE accounts SET blocked = 1 WHERE id = '...'"`. The ID is the `account` in
  the player's **Copy my data**. A host only knows their own server's number, from which nobody can work backwards without `PEPPER`; there is no tool for that yet.
- **Changing the signing key:** `node keygen.js signing | npx wrangler secret put SIGNING_KEY_B`; publish the new public key; wait until hosts have added it;
  set `SIGNING_KEY_USE = "B"` and deploy. Next time the other way round. If a key was stolen, change at once and tell hosts to remove the old one.
- **Off for now:** `ISSUER_OPEN = "no"` and deploy. **For good:** also empty `ISSUER_URL` for the next launcher, tell hosts to go back to `ignore`, and run
  `npx wrangler delete` and `npx wrangler d1 delete shared-id`.

## What it costs

Nothing on Cloudflare's free plan as of December 2026; past a daily limit it stops until midnight UTC and there is no bill (DESIGN.md has the numbers). Apple's
developer account is paid.
