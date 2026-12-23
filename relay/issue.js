// Run by .github/workflows/issue-privacy.yml when somebody opens or edits an issue on GitHub: takes private
// details out of the title and text. Issue text is hostile: it comes from GitHub's API and never reaches a shell.
import { fileURLToPath } from "node:url";
import { privateDetails } from "./scrub.js";

export const KEEP_LABEL = "keep text";
export const NOTE =
  "We took something out of this issue that looked private, such as an email or internet address, a folder with " +
  "a user name, or a key.\n\n" +
  "**The old text is not gone yet.** Everyone can still read it under **edited** at the top of the issue, until " +
  "you or a maintainer opens that menu, picks the old version and chooses **Delete revision from history**. " +
  "People who follow this project may also have it in an email. If it was a password or a key, change it now.\n\n" +
  `Was it nothing private? Tell us, and a maintainer can put it back and add the label \`${KEEP_LABEL}\`.`;

export async function clean(call, number) {
  const issue = await call("GET", `/issues/${number}`);
  // The "Add my server" form needs its addresses and keys; .github/workflows/server-list-form.yml reads it.
  if (issue.pull_request || /^\[server\]/i.test(issue.title)) return "left alone";
  if (issue.labels.some((label) => label.name === KEEP_LABEL)) return "left alone";
  const [title, body] = [issue.title, (issue.body ?? "").replace(/\r\n?/g, "\n")];
  const now = { title: privateDetails(title).replace(/\s+/g, " "), body: privateDetails(body) };
  if (now.title === title.replace(/\s+/g, " ") && now.body === body) return "nothing private found";
  await call("PATCH", `/issues/${number}`, now);
  const said = await call("GET", `/issues/${number}/comments?per_page=100`);
  if (!said.some((comment) => comment.user?.login === "github-actions[bot]" && comment.body === NOTE))
    await call("POST", `/issues/${number}/comments`, { body: NOTE });
  return "cleaned";
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const { GH_TOKEN, GH_REPO, ISSUE } = process.env;
  if (!/^[0-9]+$/.test(ISSUE ?? "")) throw new Error("ISSUE is not a number");
  const call = async (method, path, body) => {
    const reply = await fetch(`https://api.github.com/repos/${GH_REPO}${path}`, {
      method,
      headers: { Accept: "application/vnd.github+json", Authorization: `Bearer ${GH_TOKEN}` },
      body: body && JSON.stringify(body),
    });
    if (!reply.ok) throw new Error(`GitHub answered ${reply.status} to ${method}`);
    return reply.json();
  };
  console.log(await clean(call, ISSUE));
}
