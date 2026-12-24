# The optional shared ID: design

Status: built and tested, off, deployed nowhere (2026-12-23). `README.md` has the steps to switch it on.

A player may sign in with Google, Apple or Discord. A community server that asks for it can then see that this is the
same player as last time. **Nobody needs it**: solo play, hosting and joining work without it, and the per-server keys
(`launcher/src/auth.rs`, `prototype/osfr-tools/src/login_auth.rs`) still do every login.

## How a login goes

```
Sign in, once in 90 days                          Join a server that asks for a shared ID
launcher -> browser: issuer/start                 launcher -> server: "do you look at shared IDs?"   (AUTH2 type 6)
browser -> issuer -> Google/Apple/Discord         launcher -> server: handle; server -> nonce        (type 1)
provider -> issuer: code, checked there           launcher -> issuer: session, server ID, my key, nonce
issuer -> browser -> 127.0.0.1: one-time code     issuer -> launcher: statement, valid for 2 minutes
launcher -> issuer: code + PKCE verifier          launcher -> server: usual proof + statement        (type 5)
issuer -> launcher: session                       server: checks the proof, then the statement
```

The statement is 105 bytes: version, key ID, player ID, issued, expires, Ed25519 signature. The signature also covers the
server's identity, the player's public key there and the nonce. Those three are **not in the statement**: the server puts
in its own values, so it cannot forget to compare them. It is not a JWT: there is no JSON or base64 to parse before login,
and no algorithm for an attacker to choose.

## What changed from the first idea

| First idea | Now | Why |
|---|---|---|
| The launcher does OAuth with the provider and sends its token to our issuer | The issuer does OAuth; the launcher gets a one-time code | Apple refuses `localhost` and IP addresses as a return address [A1] and wants a client secret signed with a private key [A2]. No provider token reaches the launcher either |
| One opaque ID | A different ID on every server | see below |
| A server with "require" always needs a fresh statement | Players it knows get in for 7 days without one | Our outage must not empty their servers |

Kept: the binding to server, key and nonce. The nonce makes the statement single-use, so the clock check can be loose.

## The owner's decisions (2026-12-23)

- **The minimum age stays 16.** Players under 16 get solo play only. The launcher does that by itself
  (`launcher/src/age.rs`), before it opens this service; the phone app will use the same rule. The page a young visitor gets
  (`LATER` in `worker.js`) promises only their own world.
- **The service launches switched off.** Legal advice comes before it is switched on.
- **The player ID stays separate for each server identity.**

**Still to build before switching on:** the launcher must ask the player when an identity it knows appears at a new address, and must not use the
saved login or ask for a statement there until they agree ("Left open", 3).

## Decisions

**One ID, or one for each server? One for each server identity.** The ID is `HMAC(secret, account, server ID)`. Servers with
different identities that compare notes cannot tell that their players are the same person; servers that share one identity can
("Left open", 3). Many players may be children, and hosts are strangers. The price:
hosts cannot share ban lists. A ban on one server does hold there: one shared ID gets one account, deleting the shared ID
and starting again with the same first sign-in gives the same ID, and the owner can block somebody everywhere. A second
Google account still gets around any of this. If shared bans are wanted later, let servers join a named group and derive
the ID from the group, and tell the player so.

**It is never a key.** The issuer, a stolen Google account or our own mistake cannot open a game account, because the
per-server key is still needed. So a player who loses that key cannot get the account back through the shared ID; the host
adds a new key by hand, as now. Automatic recovery would turn every stolen Google account into a stolen game account.

**What it carries: the ID only.** The outer limit for anything that travels between servers is ID, display name and
perhaps looks. Levels, coins, Station Cash and items never do, since any server could forge them. The first version sends
no name or looks either: a signed name would look checked when it is not, and we would store children's names and have to
moderate them. Looks can go from the launcher to the server as the player's own unsigned wish, without the issuer.

**Issuer keys.** The host pins one to four public keys in a file; nothing is fetched, so nobody can swap them on the way.
To change: publish the next public key first, wait for hosts, then set `SIGNING_KEY_USE` to the other secret. A stolen
key can make statements, but opens no account. After a theft, hosts must remove the old key from their file.

**Taking it back.** Statements live 2 minutes and are not stored, so there is no revocation list. Signing out,
deleting or blocking stops new ones at once. A server with "require" may still admit a known player for up to 7 days; the
host's own ban works at once.

**Clocks.** A server accepts 5 minutes of error either way. The launcher's clock is never used.

**Linking and takeover.** Accounts are never matched by email; we do not even ask for one. Adding a sign-in takes the
session and a fresh sign-in, both through the launcher that began. A sign-in in use cannot be added elsewhere. None can be
taken off again: whoever stole a session could add their own, take the player's off, and keep the ID for good. The way out is
"Delete" and a new sign-in, which gives the first sign-in its old ID back and leaves an added one with nothing.

**Outage.** With "accept", or no issuer, nothing changes. With "require", known players get in for 7 days and new ones wait.
A visit dated in the future, from a clock once set ahead, does not count towards the 7 days. A known player is not refused because
the server could not write the time of the visit; a new link must be written, or "one account for each ID" would not hold.
No game or solo play depends on the issuer. The launcher waits at most about 25 seconds for it within the 60-second login.

**Limits.** 30 requests a minute for each internet connection and 20 statements a minute for each account, counted by
Cloudflare in each of its locations and only roughly [C4]. Ten sessions for each account. Opening the sign-in page and leaving
for the provider write nothing to the database, so strangers cannot use up its daily quota that way. The game server's own
limits come first and are unchanged.

## Threats

| Who | Tries | What stops it |
|---|---|---|
| Hostile host | uses a player's statement on another server | The server ID and nonce are signed |
| Hostile host | gets a Google/Apple token or our session | Never sent to servers |
| Hostile hosts together | follow one player | Different IDs, **only while their servers have different identities**. Hosts who share one get the same ID ("Left open", 3). The handle, internet address and play times can match in any case |
| Banned player | new handle, or deletes the shared ID | One account for each ID; the ID comes back the same |
| Player | sells or lends a statement | It works only with their own key and nonce. Lending the whole login cannot be stopped |
| Somebody with a victim's Google account | takes the game account | The per-server key is missing |
| Somebody with the session file | asks for statements | No game account opens. The file is stored like the keys, private to the Windows user. See "Left open", 1 |
| Website | starts or finishes a sign-in for a visitor | The form is only taken from our own page (`Sec-Fetch-Site`), a cookie ties it to the browser, PKCE and a check value to the launcher; the answer only goes to 127.0.0.1 |
| Program on the player's PC | catches the one-time code, or takes the port after the launcher gave up | Useless without the verifier, which stays in the launcher. A wrong try spends the code, so at worst the sign-in fails |
| Anybody | replays a statement | The server takes each nonce once, and it lives 60 seconds |
| Reader of logs | finds a secret or a player | The server logs an account number or a refusal's kind, never a statement, nonce, key or player ID. The issuer logs nothing. The launcher logs none of it |
| Issuer's operator or a break-in there | logs in as a player | Not possible without per-server keys. They could learn which server IDs a session asks for while it happens; nothing of that is logged or stored |
| Database thief | finds out who players are | Only keyed hashes; useless without the `PEPPER` secret |

### Left open

Found by reading the code as an attacker; none opens a game account.

1. **A stolen session is a stolen shared ID**, until "Delete" or 90 days. The thief can use it with a key of their own: take the
   player's one place on a server with "require" that the player has not joined yet, or get the ID banned there. The host can take
   the entry out of the link file. "Copy my data" shows a sign-in the thief added.
2. **Another user of the same PC** who sees the sign-in link while it is open (for instance in a program's command line, which others can read on
   macOS and Linux) can finish it with *their* Google account. The launcher is then signed in as them, or their sign-in is added to
   the player's ID. PKCE cannot help, since the link carries the launcher's own challenge. "Copy my data" shows it.
3. **Servers that share one identity get the same player ID**, whatever key the player has on each. So hosts who work together, or one who
   copies another's public identity, can follow a player across those servers. The next section stops only the copying: hosts who work
   together can share the server's key as well, and no signature can show that. What helps is that the player notices: the
   launcher asks when a known identity appears at a new address. **That is required before switching on**, and is not built. Until then
   "each server sees a different number", as the launcher and the sign-in page say, holds only for honest hosts.
4. **A block does not reach an added sign-in.** After "Delete" on a blocked ID, a second Google or Discord account that had been
   added to it starts a new ID. That is no more than any second account can do.
5. **`accounts.json` and `accounts.shared-ids.json` belong together.** Account numbers are never used twice within one accounts file,
   but a host who starts a new one and keeps the old links hands old links to new players. Move, restore and delete them as a pair.
6. **The daily quota** of the free plan can be used up by many senders at once. Then nobody signs in until midnight UTC, and known
   players get in as in any outage.

## The older weakness: a relayed login (design only, nothing built)

It was there before the shared ID, which makes it neither worse nor better. It deserves its own task and its own review.

### What is wrong

A server's identity in AUTH2 is 32 random bytes that it states and that everybody may know. The player signs identity, nonce and handle.
Neither says **where** the player connected. So a hostile host H can use the identity of server S in its join details, and:

- **relay:** the player's launcher connects to H, H to S. H passes the nonce one way and the proof the other, and S gives H the login token;
- **split:** the join details name S's real broker but H's game address. The launcher gets a real token from S, and the game takes it to H.
  The two addresses are separate fields and nothing compares them. The launcher keeps one key for each identity
  (`reuse_login`), so in both cases this is the player's existing account on S.

**A server key that signs the challenge is not enough**, though an earlier version of this page said so: H can pass S's signature along like the
rest. The key proves that S takes part, not that S is at the other end. The type 3 listing check has the same limit. What stops the relay is that the
**player signs the addresses they connected to**, and S refuses any that are not its own. The key is still needed, against
a host who only pretends to be S, and so that no statement is asked for on behalf of an identity copied without its key.
It does nothing against hosts who share identity and key ("Left open", 3).

### Messages

All numbers are little-endian; the frame stays a u32 length and the body. `address` is 18 bytes: the IP in 16 (IPv4 as
`::ffff:a.b.c.d`), then the port as u16. Types 1 to 6 do not change.

```
type 7, hello:  "AUTH2" 07 | handle length u32 | handle 3..32 | launcher nonce 32                        45 to 74 bytes
  answer:       01 | server ID 32 | nonce 32 | lifetime u32 | server key 32 | server signature 64        165 bytes
  signed:       "osfr-server-v1" | server ID | server key | launcher nonce | nonce | lifetime | handle

type 8, proof:  "AUTH2" 08 | nonce 32 | player key 32 | player signature 64 | broker address 18 | game address 18
                                                                       170 bytes, or 275 with the 105-byte statement
  signed:       "osfr-login-v2" | server ID | server key | launcher nonce | nonce | broker address | game address | handle
  answer:       69 bytes as for type 2; or 02 and zeros: "these are not my addresses"
```

- Only the handle has no fixed length, and it comes last, so nothing can be read two ways. Each use of a key has its own first words
  (`osfr-listing-v1`, `osfr-server-v1`, `osfr-login-v1`, `osfr-login-v2`).
- **The launcher** checks the ID against the saved one, the key (below), then the signature, before it loads the player's key or asks the
  issuer for a statement. It signs the addresses it really uses: the broker it dialled and the login address it is about to give to the game.
- **The server** keeps the launcher's nonce with its own, spends both on the first try, and checks the player's signature, then the addresses.
  With `--address-check warn` a foreign address is only logged; with `refuse` the answer is 02, and only after a good signature. It
  tells the launcher what to say: "ask the host to add this address". The log has the address the player *dialled*, never the player's own.
- The statement does not change. `MAX_BODY` becomes 275. An answer longer than 69 bytes has a precedent in type 4.

**Which addresses are a server's own?** The port must be the broker's or login's, or one the host names, and the IP must be:

1. one the host names: `--advertise`, which every public server has already, or a new `--also-at IP[:PORT]` for tunnels, Docker, NAT and second addresses;
2. or, only when the caller's own IP is loopback, private or VPN, the local IP of this very TCP connection. This keeps home, LAN and VPN
   servers free of settings. A public caller never gets this rule: behind a forwarded port S sees its own 192.168.x.x, and
   H may have the same one in the player's network.

### The server's key

Use the Ed25519 key that exists: `listing.key`, made for every world and part of its backup. Today only public servers pass it to `osfr-login`; now all do.

- **New servers:** the identity is made from the key: the first 28 bytes of `SHA-256("osfr-server-id-v1" | server key)`, then the four bytes
  `"key1"`. It is still 32 opaque bytes for every older launcher, file and list. A launcher that sees the ending accepts only the matching
  key, from the first contact on. The mark is needed: without it, "made from another key" looks just like "made before there were keys". It is
  at the end because the short fingerprint shows the start.
- **Servers of today** keep their identity, since players' profiles and shared player IDs hang on it. Their first key is trusted on first contact, so
  **only the addresses the player's profile already has may set it**, broker and game address both. Otherwise a hostile host copies the
  identity, answers first with its own key, and the launcher would turn the real server away from then on.
- **A known identity at a new address** (join details, a link or the public list) sets no key and does not change the profile, as `reuse_login`
  does today by writing the new broker into it before any login. With a saved key, the new address must prove that key; then the server
  has moved, and the launcher still asks before it uses the login there. Without one, the launcher warns and asks. If the player says
  yes, the address goes into the profile after a good login, and the *next* login there may set the key.
- **The key belongs to one profile, not to the identity.** A player who met the copy first has a profile with the copy's key. Joining the real server then
  makes a second profile, after a question, and is not refused. `reuse_login` must compare the key as well as the identity.
- The public list does not check who owns an identity. Its key counts only for a server the player has no profile for.
- The launcher saves the key in its own file beside the profile. `Profile` refuses unknown fields, so a new field there would break
  going back to an older launcher. A damaged or missing file counts as "no key yet".
- A lost or stolen key means a new identity on a marked server. On an older one the host tells the players, who must confirm the
  new key, with a warning and at the profile's address only. No automatic change: a thief would use it.

### Older launchers and servers

| Launcher | Server | What happens |
|---|---|---|
| old | new | Types 1 and 2 or 5 as today, as long as the host allows them (`--old-logins allow`, later `refuse`) |
| new | old | Type 7 gets the usual refusal of 69 zeros. The launcher goes on with type 1 **by itself only if it has no key for this server and the identity has no mark** |
| new | new | Types 7 and 8. The key is saved if the addresses are the profile's |

That condition is the protection against a downgrade: otherwise H would simply refuse type 7. Until a player's first new login on an older
server they are no better off than today, and no worse. A relay can also present itself as an old launcher, but it needs an
`osfr-login-v1` signature for that, which a new launcher no longer gives by itself to a server whose key it has.

### Order

1. **Server release.** Types 7 and 8, `--also-at`, the key passed for every world, marked identities for new worlds. Old logins allowed.
   **Every existing world starts with `--address-check warn`**: a world whose settings do not name the option is an existing one, restored
   backups included. Setup writes `refuse` for a new world only, where nobody can be locked out yet and the first join shows a missing address.
2. **Launcher release** (Windows, macOS, phones) and `osfr-bot`: type 7 first, the saved key, the questions above, the text for refusal 02. Only after
   hosts had time for step 1, or the first contact finds only old servers.
3. **Look.** The server lists the foreign addresses players dialled and counts old logins. The host adds the addresses that are theirs with `--also-at`;
   one they do not know may be a relay, and must not be added. The launcher names servers that cannot prove themselves.
4. **Close, world by world.** The host sets `--address-check refuse`, and later `--old-logins refuse`. An update never does either for an existing
   world. Types 1, 2 and 5 leave the code only when no launcher in use needs them, phone apps waiting for a store review included.

**The price:** while a world only warns, a relay to it still works, and is only seen in the log. The key alone protects its players
against a host who does not reach the real server.

### Other ways to lock players out

| What happens | What must hold |
|---|---|
| The host goes back to an older server release after launchers saved the key | Type 7 is refused, and going on by itself would be the downgrade attack. At the profile's address the launcher explains it and offers **one old-style login, on the player's own decision**, marked identities included. The release notes say so |
| The server is busy or the player tried too often | The answer is the same 69 zeros as from an old server. With a saved key the text is "refused, or cannot prove itself: try later", never "someone is pretending" |
| `server.id` was copied or restored without `listing.key` | Today a missing key is silently made anew, and every player would meet a wrong one. The world keeps its public key beside the identity and **does not start** with another or none; the message says to bring the key back, or to change it on purpose |
| The public address changes (home connections, tunnels) | `--advertise` or `--also-at` is out of date. Such hosts stay on `warn` or keep it up to date; today's handoff to the gateway has the same limit |
| The port is remapped (Docker) | `--also-at IP:PORT` for broker and login port both. The server cannot see this itself, so `warn` is what finds it |
| More connections for each login | Against an old server type 7 comes on top, and the limit is 20 for each address and minute, shared by a household. The launcher remembers for a day that a server is old |
| Another PC or a reinstall | Keys are saved for each PC, so it starts again as a first contact at the address the player enters |

The tests that matter: a relay between two real `osfr-login` processes gets no token under `refuse`; split addresses get none; a refused type 7 is not
followed by type 1 once a key is saved, unless the player says so; a copy met at a new address changes neither key nor profile, and the real server still
works afterwards; a marked identity with another key is refused at first contact; an existing world behind a tunnel, Docker and a remapped port still lets
new and old launchers in without any new setting; an old launcher gets in at step 1; a world with a missing key does not start.

**Not covered:** somebody who controls the network between player and server. The original client speaks plain UDP under a key that everybody can
have, so they can take the token, or the whole session, after any login. Only an encrypted tunnel around the game would change that.

## Privacy, children and the law

This is a developer's reading, not legal advice. **Ask a lawyer before switching it on**, since Free Realms was made for children.

- **Kept:** a keyed hash of the provider's user number, a keyed account ID, days of joining and linking, hashes of sessions.
  **Never kept or logged:** email, name, picture, year of birth, internet address, server, play time. Cloudflare sees addresses as
  any host does, and database backups last 7 days on the free plan [C2].
- **COPPA (US, under 13).** An identifier that recognises somebody across services counts as personal information. A "mixed audience" service may ask
  the age first, in a neutral way that does not push towards an answer, and before it collects anything [L1]. So the page asks the year of
  birth without saying why or which answer passes, keeps none of it, contacts no provider before that, and a refused browser cannot
  just try again for a day. If a lawyer finds the service is *primarily* for children, this is not enough: it would need
  parents' consent, and should then stay off. The amended rule has applied in full since 2026-04-22 [L2].
- **GDPR.** Consent works alone from 16, or lower where a country says so, never below 13 [L3]. `MIN_AGE` is 16 for everybody, by the owner's decision. As only the year is
  asked, somebody who turns 17 this year passes and somebody who turns 16 does not. The launcher asks the month too, so it lets some
  people of 16 play with others whom this page still refuses.
- **See, take and delete.** "Copy my data" gives everything as JSON; "Delete" removes it at once. Of a *blocked* account the keyed ID stays,
  or deleting would lift the block. Hosts keep their number for the player; ask the host to remove it.
- Before launch the owner needs a privacy notice with a contact address, and a data processing agreement with Cloudflare.
- To check when the iOS app comes: Apple's rules for deleting accounts inside the app and revoking Apple's tokens. We keep no such token.

## Where to run it

Read on 2026-12-23 from the pages listed below.

| | Firebase Auth (Spark) | **Cloudflare Worker + D1** | Supabase (Free) |
|---|---|---|---|
| Free allowance | 50,000 users a month; with Identity Platform only 50 a month through own OIDC/SAML providers [F1] | 100,000 requests a day, 10 ms CPU each [C1]; 5 million rows read and 100,000 written a day [C3], 500 MB [C2] | 50,000 users a month, 500 MB, 2 projects [S1] |
| Past it | Pay-as-you-go plan (Blaze) | Requests fail until midnight UTC, no bill [C1] [C3] | Paid plan from $25 a month [S1] |
| Catch | Its token is for one app, not for one server and nonce. We would still need our own signer, and Google's place for one (Functions, Run) is not in Spark [F1] | We maintain the OAuth code (about 200 lines) | **Paused after a week with little activity** [S2] |
| Google / Apple / Discord | yes / yes / not built in | yes / yes / yes | all built in |
| Stores by default | email, name, picture | what `schema.sql` says | email, name, picture |
| Already used here | no | yes, `relay/` and R2 | no |

**Chosen: the Worker.** The signer has to be ours in every case, and with it Firebase or Supabase would only add a second
company that keeps children's email addresses. The free plan is enough: one login is one request, two rows read and no row
written. The "stores by default" and "built in" rows for Firebase and Supabase are from general knowledge, not from the cited pages.

### Sign-in companies

| | Cost | Notes |
|---|---|---|
| Google | free | Scope `openid` only. Google's app verification is not required for non-sensitive scopes [G1] |
| Apple | paid developer account (the owner has one) | An iOS app that offers Google or Discord must also offer a login that shares little and can hide the email address [A3]; Apple's own does. Without a scope it may answer by ordinary redirect [A1] |
| Discord | free | Scope `identify`. Its users must be 13 or older [D1]. Not OpenID Connect here, so the issuer asks Discord for the number |
| Microsoft, GitHub | not built, not researched | Microsoft would be one more OIDC row in `providers.js`; GitHub one more like Discord |

## Sources (all read 2026-12-23)

- [C1] <https://developers.cloudflare.com/workers/platform/limits/>
- [C2] <https://developers.cloudflare.com/d1/platform/limits/>
- [C3] <https://developers.cloudflare.com/d1/platform/pricing/>
- [C4] <https://developers.cloudflare.com/workers/runtime-apis/bindings/rate-limit/>
- [F1] <https://firebase.google.com/pricing>
- [S1] <https://supabase.com/pricing>
- [S2] <https://supabase.com/docs/guides/platform/free-project-pausing>
- [G1] <https://support.google.com/cloud/answer/13463073>
- [A1] <https://developer.apple.com/documentation/signinwithapplerestapi/request-an-authorization-to-the-sign-in-with-apple-server.>
- [A2] <https://developer.apple.com/documentation/accountorganizationaldatasharing/creating-a-client-secret>
- [A3] <https://developer.apple.com/app-store/review/guidelines/> (4.8)
- [D1] <https://discord.com/terms>, <https://docs.discord.com/developers/topics/oauth2>
- [L1] <https://www.ecfr.gov/current/title-16/part-312> (312.2)
- [L2] <https://www.federalregister.gov/documents/2025/04/22/2025-05904/childrens-online-privacy-protection-rule>
- [L3] <https://gdpr-info.eu/art-8-gdpr/>
