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

## Decisions

**One ID, or one for each server? One for each.** The ID is `HMAC(secret, account, server ID)`. Two servers that compare
notes cannot tell that their players are the same person; many players may be children, and hosts are strangers. The price:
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

**Taking it back.** Statements live 2 minutes and are not stored, so there is no revocation list. Signing out, unlinking,
deleting or blocking stops new ones at once. A server with "require" may still admit a known player for up to 7 days; the
host's own ban works at once.

**Clocks.** A server accepts 5 minutes of error either way. The launcher's clock is never used.

**Linking and takeover.** Accounts are never matched by email; we do not even ask for one. Adding a sign-in takes the
session and a fresh sign-in, both through the launcher that began. A sign-in in use cannot be added elsewhere, the last
one cannot be removed, and removing one ends all other sessions. A removed one cannot sign in or start a new account.

**Outage.** With "accept", or no issuer, nothing changes. With "require", known players get in for 7 days and new ones wait.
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
| Hostile hosts together | follow one player | Different IDs. The handle, internet address and play times can still match |
| Banned player | new handle, or deletes the shared ID | One account for each ID; the ID comes back the same |
| Player | sells or lends a statement | It works only with their own key and nonce. Lending the whole login cannot be stopped |
| Somebody with a victim's Google account | takes the game account | The per-server key is missing |
| Somebody with the session file | asks for statements | Same, and it is stored like the keys, private to the Windows user. They could add their own sign-in: "Copy my data" lists sign-ins, "Delete" ends it |
| Website | finishes a sign-in for a visitor | A cookie ties it to the browser, PKCE and a check value to the launcher; the answer only goes to 127.0.0.1 |
| Program on the player's PC | catches the one-time code | Useless without the verifier, which stays in the launcher |
| Issuer's operator or a break-in there | logs in as a player | Not possible without per-server keys. They could learn which server IDs a session asks for while it happens; nothing of that is logged or stored |
| Database thief | finds out who players are | Only keyed hashes; useless without the `PEPPER` secret |

**Not solved, and older than this:** a server's identity in AUTH2 is a number it states, not a key it proves. A hostile host
that a player joined *under another server's fingerprint* can pass both sides' messages along and take the login token. The
statement does not make that worse or better. The cure is a server key that signs the challenge; the listing key
(AUTH2 type 3) could do it. This deserves its own task.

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
- **GDPR.** Consent works alone from 16, or lower where a country says so, never below 13 [L3]. `MIN_AGE` is 16 for everybody. As only the year is
  asked, somebody who turns 17 this year passes and somebody who turns 16 does not.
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
