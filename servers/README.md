# Community servers

Each `.json` file here is one server that players see in the launcher's **Servers** tab and on the website.
Free Realms Revival is an unofficial fan project. Being listed is not an endorsement: strangers run these
servers, and nobody here has checked them for safety.

## Before you list your server

**Your server's IP address becomes public, for good.** If you host at home, that is your home's internet
address. Strangers can see roughly where you live and can attack your connection. This repository keeps its
history, so removing your server later does not make the address secret again.

Only want to play with friends? Do not list your server. Put your PCs on a VPN such as
[Tailscale](https://tailscale.com), pick **Friends nearby** on the launcher's Host tab, and send your
friends the join details.

If you are not an adult, ask a parent or guardian first.

## Add your server

1. In the launcher, open **Host** and pick **Internet**. Forward the ports it shows.
2. Tick **List my realm**, then press **HOST & PLAY**. Leave it running: GitHub asks your server for proof that
   it is yours.
3. Press **Copy for GitHub**.
4. Read the [server operator terms](../docs/Server-operator-terms.md). In short: no selling of anything, and no
   benefit in the game for a donation.
5. Open the [Add my server form](https://github.com/Thomasc33/free-realms-revival/issues/new?template=add-server.yml),
   paste what you copied, fill in the rest, tick the boxes and send it.

A few minutes later the form answers. If something is wrong, it says what: edit your form and it is checked
again. If all is well, it makes a pull request, and a person reads that before your server appears.

## Change or remove your server

Send the same form again from the same GitHub account, and choose **Add or change my server** or
**Remove my server**. Your server is recognised by its identity, so a new IP address or a new name is fine.
Your server must be running to change its entry, not to remove it.

Only the GitHub account that added an entry, or a maintainer, can change or remove it. Lost your account?
Open an issue.

## If you know git

Add `servers/<name>.json` in a pull request (lowercase letters, digits and dashes in the file name). This is an
example, not a real server:

```json
{
  "name": "Housing Party",
  "description": "Come decorate",
  "address": "203.0.113.7:20042",
  "broker": "203.0.113.7:20043",
  "identity": "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
  "listing_key": "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100",
  "owner": "your-github-name",
  "region": "EU",
  "website": "https://example.org",
  "terms": "2026-12-23",
  "rules": {
    "cheats": false,
    "cheats_used": false,
    "starting_coins": 500,
    "starting_station_cash": 0,
    "coin_rate": 100,
    "xp_rate": 200
  }
}
```

`freerealms-server registry-entry` prints this file for your own server. Leave `website` out if you have none; `description` may be `""`. Check your file with
`python scripts/servers.py check`.

## The rules

- `name`: 3 to 32 plain letters, digits and simple punctuation. `description`: up to 100. No links in either.
- Nothing that sounds official, like staff, or like the companies behind the original game.
- Fit for children.
- A public IP address, not a name such as `play.example.org` (the launcher connects only to IP addresses), with
  login on port 20042 and the login broker on port 20043.
- The server proves its identity: it signs a fresh random number with its listing key.
- At most three servers per person.
- `terms`: the version of the [server operator terms](../docs/Server-operator-terms.md) that you accept. Every
  new or changed entry needs it; an older entry without it stays listed until its next change.
  The terms are a condition of this list, not of the software: its licence is the AGPL, and you may run a server
  without being listed.
- `rules` (you may leave it out): what players should know before they join. `cheats`: every player may cheat on
  their own character. `cheats_used`: cheats were on at some time. A change to a listed entry
  cannot take this back. It is not a guarantee: a host can lose the label by removing the entry and adding it
  again, or by listing the server with a new identity.
  `starting_coins` and `starting_station_cash`: what a new character gets. `coin_rate` and `xp_rate`: percent of
  the usual game, 200 is double.

**The rules are what the host says, not proof.** Anyone can change their server's code, so a server can lie about
all of this. The check only looks at whether the values make sense.

## What happens after that

About every half hour each server is asked for its proof again, and the list shows whether it is online. A
server that has been offline for two weeks is marked, not deleted. GitHub cannot reach IPv6 addresses, so those
show as not checked and a maintainer has to look at them by hand.
