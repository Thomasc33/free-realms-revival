// Takes personal details out of a problem report. The rules are in rules.json; launcher/src/scrub.rs applies
// the same file, and vectors.json holds the examples that both must agree on.
import list from "./rules.json" with { type: "json" };

export const MAX_TEXT = 6000;
export const MAX_TITLE = 100;
const MAX_INPUT = 20000;
const PASSES = 8;

const compiled = list.rules.map((rule) => ({
  ...rule,
  find: new RegExp(rule.find, "gimu"),
  keep: rule.keep && new RegExp(rule.keep, "imu"),
}));

const pass = (text, markup) =>
  compiled
    .filter((rule) => markup || !rule.markup)
    .reduce(
      (now, rule) =>
        now.replace(rule.find, (match, group) =>
          rule.keep?.test(match) ? match : rule.with.replace("$1", () => group ?? ""),
        ),
      text,
    );

const lines = (text) => text.replace(/\r\n?|[\u2028\u2029]/g, "\n");
// Full-width letters and signs look like the plain ones.
const plain = (text) =>
  text.replace(/[\uff01-\uff5e]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0)).replace(/\u3000/g, " ");

// Pictures uploaded to GitHub keep their address: each one is a single private-use letter while the rules run.
const PICTURES = new RegExp(list.pictures, "giu");
const FIRST = 0xe000;

function settle(text, markup) {
  const pictures = [];
  text = text
    .replace(/[\ue000-\uf8ff]/g, "")
    .replace(PICTURES, (url) => (pictures.length < 100 ? String.fromCharCode(FIRST + pictures.push(url) - 1) : ""));
  for (let i = 0; i < PASSES; i++) {
    const next = pass(text, markup);
    if (next === text) break;
    text = next;
  }
  return text.replace(/[\ue000-\uf8ff]/g, (letter) => pictures[letter.charCodeAt(0) - FIRST]);
}

function cut(text, limit) {
  const letters = Array.from(text);
  return letters.length <= limit ? text : `${letters.slice(0, limit - 5).join("")}[cut]`;
}

/** A report as it may be shown to everyone: no personal details, no mentions, links or hidden text. */
export function publicText(text, limit = MAX_TEXT) {
  text = Array.from(text.toWellFormed()).slice(0, MAX_INPUT).join("");
  return cut(settle(plain(lines(text)), true).trim(), limit);
}

export function publicTitle(text) {
  return publicText(text.replace(/\s+/g, " "), MAX_TITLE).replace(/\s+/g, " ");
}

/** Personal details only: for an issue somebody wrote on GitHub, where links and mentions are their own. */
export const privateDetails = (text) => settle(lines(text), false);
