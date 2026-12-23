# Problem reports

The launcher's **Report a problem** page can send a report to this small program, which files it as an issue on our
GitHub page. A player then needs no GitHub account. Without it (`"reports"` in `address.json` is empty, as now) the
page opens GitHub's own form in the player's browser instead.

| File | What it is |
|---|---|
| `worker.js` | the relay, a Cloudflare Worker |
| `rules.json` | what counts as private; read by the relay, by the launcher and by the clean-up on GitHub |
| `scrub.js` | applies the rules here; `launcher/src/scrub.rs` does it in the launcher |
| `vectors.json` | examples that both must turn into the same text |
| `issue.js` | cleans issues written on GitHub, run by `.github/workflows/issue-privacy.yml` |

Tests: `cd relay`, then `node --test` (Node 22 or newer). They contact nobody.

## Switch it on

You need a GitHub account that owns the repository, a free Cloudflare account and [Node](https://nodejs.org).

1. **Make the labels.** On GitHub open **Issues > Labels** and add `player report`, `crash`, `looks wrong`,
   `quest or item`, `hosting`, `other` and `keep text`.
2. **Make a token.** On GitHub: your picture > **Settings** > **Developer settings** > **Personal access tokens** >
   **Fine-grained tokens** > **Generate new token**.
   - Repository access: **Only select repositories**, and pick this one repository.
   - Permissions: add **Issues** and set it to **Read and write**. GitHub adds **Metadata** (read) by itself. Nothing else.
   - Expiration: a year or less, with a reminder in your calendar. When it runs out, reports fail until step 4 is done again.
   - Copy the token. Never put it in a file, a chat or this repository.
   - Issues will show the account that made the token, so yours, as their author, and GitHub does not notify you of your
     own issues: look at the label `player report` now and then.
3. **Publish the relay.** In this folder run `npx wrangler deploy`. The first time it opens your browser to log in to
   Cloudflare. At the end it prints the address, such as `https://problem-reports.your-name.workers.dev`. That address
   ends up in the launcher, so everyone can see it: choose a workers.dev name that is not your own.
4. **Give it the token.** Run `npx wrangler secret put GITHUB_TOKEN` and paste the token when it asks. Until then the
   relay answers that reports are switched off.
5. **Tell the launcher.** From the top folder: `python scripts/address.py --reports https://problem-reports.your-name.workers.dev`.
   Then release a new launcher. Launchers people already have keep using GitHub's form.
6. **Try it once** from the new launcher, look at the issue, and delete it.

## Switch it off

- For now: set `REPORTS_OPEN = "no"` in `wrangler.toml` and run `npx wrangler deploy`. The launcher then offers GitHub's form.
- At once, whatever happens: delete the token on GitHub.
- For good: `npx wrangler delete`, delete the token, and `python scripts/address.py --reports ""` before the next release.

If the repository moves, `scripts/address.py --repository` also changes `wrangler.toml`; publish the relay again.

## What it costs

Nothing on Cloudflare's free plan, as of December 2026. The plan allows
[100,000 requests a day and 10 ms of computing time for each](https://developers.cloudflare.com/workers/platform/limits/),
and for the counter (a Durable Object)
[100,000 requests and 100,000 written rows a day](https://developers.cloudflare.com/durable-objects/platform/pricing/).
Past a limit the relay stops answering until the next day (midnight UTC) and there is no bill. An ordinary report needs
a few milliseconds; a very odd one can go over the 10 and fail, and the player is then offered GitHub's form.

## What protects it

- It takes only a POST of exactly `{"version": 1, "kind", "title", "text"}`: at most 32 KB, a title of 100 letters and a
  text of 6,000. Web pages are refused.
- It cleans the text again, because anyone can write to it without the launcher. Mentions, links, issue numbers, HTML and
  hidden text stop working too, so a report cannot ping people or hide anything.
- 5 reports a day from one internet connection and 100 from everyone (`wrangler.toml`). The same words again within 30 days
  do not make a new issue: the first one gets a comment now and then with the count.
- It logs nothing, keeps no text, and never repeats GitHub's answer. If the token leaks anyway, it can only write issues here.

**How senders are counted.** The relay keeps a hash of the internet address (for IPv6, of the home's network) mixed with
random salt. Both are replaced at the first report of a new day. The limits of that:

- Whoever can read the relay's storage can still find an IPv4 address behind today's hash by trying them all.
- Cloudflare itself sees the address of every request, and can restore a Durable Object's older storage for a while.
- People behind one address (a school, some mobile networks) share the 5 reports, and someone with many addresses gets more.
  The daily limit for everyone holds against that, but it also means that such a person can use it up. GitHub's form still works then.

**What cleaning cannot do.** It works by patterns. A name in the middle of a sentence, or a street, stays. That is why the
launcher shows the text first and asks for no names. If something slipped through, delete the issue: editing it leaves the
old text in its history.

## The clean-up on GitHub

`issue-privacy.yml` looks at every issue that is opened or edited on GitHub, except the "Add my server" form. If it finds
something private it edits the issue and comments. **The old text stays in the edit history** until the author or a
maintainer deletes that version by hand (**edited** > the old version > **Options** > **Delete revision from history**);
GitHub has no way for a program to do it that we know of. The label `keep text` makes it leave an issue alone.
Comments are not cleaned.
