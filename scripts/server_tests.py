#!/usr/bin/env python3
"""The server's whole test suite in parts, for .github/workflows/server-tests.yml.

  server_tests.py run PART PARTS OUT.json   build and run one part: part 0 holds the tests inside the library and the
                                            programs, parts 1 to PARTS share the files of prototype/osfr-tools/tests
  server_tests.py judge PARTS FOLDER        put all parts together and compare the failures with tests/needs-lab.txt

Each part compiles for itself: one machine would need longer for the 600 test programs than all parts together, and
they would not fit on its disk. A test that fails is red, unless needs-lab.txt names it with its reason."""
import json, os, re, signal, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SERVER = ROOT / "prototype/osfr-tools"
KNOWN = SERVER / "tests/needs-lab.txt"
LAB = ROOT.parent / "lab"
# What some tests read instead of their usual folder in the lab.
PLACES = {
    "OSFR_OPENING_REFERENCE": "references/rust-opening-cooking-original-assets",
    "OSFR_VENDOR_CONTENT": "reports/round70-native-20261016T061000Z/content",
}
LIMIT = 900  # seconds for one test program
WHOLE = "(the whole program)"


def part_files(part: int, parts: int) -> list[str]:
    """Large files first, dealt out like cards, so that every part gets about the same."""
    files = sorted((SERVER / "tests").glob("*.rs"), key=lambda p: (-p.stat().st_size, p.name))
    return [p.stem for i, p in enumerate(files) if i % parts == part - 1]


def build(part: int, parts: int) -> tuple[list[tuple[str, str]], list[str]]:
    """The test programs, and the names of those that do not compile."""
    wanted = [] if part == 0 else part_files(part, parts)
    what = [w for name in wanted for w in ("--test", name)] or ["--lib", "--bins"]
    words = ["cargo", "test", "--locked", "--no-run", "--no-fail-fast", "--message-format=json-render-diagnostics", *what]
    done = subprocess.run(words, cwd=SERVER, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    programs = []
    for line in done.stdout.splitlines():
        row = json.loads(line) if line.startswith("{") else {}
        if row.get("reason") == "compiler-artifact" and row["profile"]["test"] and row.get("executable"):
            kind = row["target"]["kind"][0]
            programs.append((("" if kind == "test" else f"{kind}:") + row["target"]["name"], row["executable"]))
    missing = sorted(set(wanted) - {name for name, _ in programs})
    if done.returncode and not missing:
        missing = ["the library or a program"]
    return sorted(programs), missing


def call(words: list[str], env: dict[str, str]) -> tuple[int | None, str]:
    """Exit code (None: stopped after LIMIT) and everything it said."""
    own_group = {} if os.name == "nt" else {"start_new_session": True}
    job = subprocess.Popen(words, cwd=SERVER, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace", **own_group)
    try:
        said, _ = job.communicate(timeout=LIMIT)
        return job.returncode, said
    except subprocess.TimeoutExpired:
        job.kill() if os.name == "nt" else os.killpg(job.pid, signal.SIGKILL)
        return None, job.communicate()[0]


def names(program: str, env: dict[str, str], *more: str) -> set[str]:
    code, said = call([program, "--list", *more], env)
    if code:
        sys.exit(f"{program} does not list its tests:\n{said}")
    return set(re.findall(r"^(.+): test$", said, re.MULTILINE))


def read_result(code: int | None, said: str) -> dict[str, str]:
    """The failed tests and what they said. A program that broke off counts as one failure."""
    if not re.search(r"^test result: ", said, re.MULTILINE):
        how = f"stopped after {LIMIT} s" if code is None else f"ended with {code} and no result"
        return {WHOLE: f"{how}\n{said[-1500:]}"}
    lists = re.findall(r"^failures:\n((?:    .+\n)+)", said, re.MULTILINE)
    failed = [line.strip() for line in lists[-1].splitlines()] if lists else []
    if code and not failed:
        return {WHOLE: f"ended with {code}\n{said[-1500:]}"}
    texts = {}
    for name in failed:
        text = re.search(rf"^---- {re.escape(name)} stdout ----\n(.*?)(?=^---- .+ stdout ----$|^failures:$)", said,
                         re.MULTILINE | re.DOTALL)
        words = text[1].strip() if text else ""
        texts[name] = words if len(words) < 6000 else f"{words[:2000]}\n[...]\n{words[-4000:]}"
    return texts


def run(part: int, parts: int, out: Path) -> None:
    env = dict(os.environ, CARGO_MANIFEST_DIR=str(SERVER), PYTHON=sys.executable)
    env |= {name: str(LAB / place) for name, place in PLACES.items() if (LAB / place).is_dir()}
    programs, missing = build(part, parts)
    nothing = {"passed": [], "failed": {WHOLE: "does not compile, see the log of this part"}, "ignored": 0, "seconds": 0}
    result = {name: nothing for name in missing}
    for name, program in programs:
        start = time.monotonic()
        every, ignored = names(program, env), names(program, env, "--ignored")
        failed = read_result(*call([program], env))
        took = round(time.monotonic() - start, 1)
        passed = [] if WHOLE in failed else sorted(every - ignored - failed.keys())
        result[name] = {"passed": passed, "failed": failed, "ignored": len(ignored), "seconds": took}
        print(f"{name}: {len(passed)} passed, {len(failed)} failed, {len(ignored)} ignored, {took} s", flush=True)
        for test, text in failed.items():
            print(f"  FAILED {test}\n" + "\n".join(f"    {line}" for line in text.splitlines()[:12]), flush=True)
    out.write_text(json.dumps(result), "utf-8")
    if missing:
        sys.exit("Does not compile: " + ", ".join(missing))


def known() -> dict[str, str]:
    rows = {}
    for line in KNOWN.read_text("utf-8").splitlines():
        if line.strip() and not line.startswith("#"):
            test, bar, reason = line.partition(" | ")
            if not bar or not reason.strip() or test in rows:
                sys.exit(f"{KNOWN.name}: needs `file::test | reason`, each test once: {line}")
            rows[test] = reason.strip()
    return rows


def judge(parts: int, folder: Path) -> int:
    listed, passed, failed, ignored, slow = known(), set(), {}, 0, []
    lost = [str(n) for n in range(parts + 1) if not (folder / f"part-{n}.json").is_file()]
    for file in folder.glob("part-*.json"):
        for name, row in json.loads(file.read_text("utf-8")).items():
            passed |= {f"{name}::{test}" for test in row["passed"]}
            failed |= {f"{name}::{test}": text for test, text in row["failed"].items()}
            ignored += row["ignored"]
            slow.append((row["seconds"], name))
    new = sorted(failed.keys() - listed.keys())
    lines = [f"# {len(passed)} passed, {len(failed)} failed, {ignored} ignored", ""]
    if lost:
        lines += [f"**No result from part {', '.join(lost)}: it did not compile or did not finish.**", ""]
    lines += [f"## Failures that are not in {KNOWN.name}: {len(new)}", ""]
    for test in new:
        why = next((line for line in failed[test].splitlines() if line.strip() and "panicked at" not in line), "")
        lines.append(f"- `{test}` | {why.strip()[:200]}")
    gone = sorted(listed.keys() & passed)
    lines += ["", f"## In {KNOWN.name}, but they pass: {len(gone)}", "", *(f"- `{test}`" for test in gone)]
    unseen = [] if lost else sorted(listed.keys() - passed - failed.keys())
    lines += ["", f"## In {KNOWN.name}, but not run: {len(unseen)}", "", *(f"- `{test}`" for test in unseen)]
    lines += ["", "## Slowest", "", *(f"- {name}: {seconds} s" for seconds, name in sorted(slow, reverse=True)[:10])]
    text = "\n".join(lines) + "\n"
    print(text)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as page:
            page.write(text[:900_000])
    return 1 if new or lost else 0


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["run", part, parts, out]:
            run(int(part), int(parts), Path(out).resolve())
        case ["judge", parts, folder]:
            sys.exit(judge(int(parts), Path(folder)))
        case _:
            sys.exit(__doc__)
