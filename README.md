# handoff

Keeps `HANDOFF.md` current for AI coding agents: every failed attempt, decision and gotcha is recorded with its reason, so a fresh session never repeats a dead end or reopens a settled choice.

A coding agent starts every session with no memory of the last one. Whatever it learned (why an approach failed, why a design was chosen, which test is flaky) lives only in that conversation, so the next session pays for the same lessons again. `handoff` gives those lessons one place to live. It wires itself into the instructions the agent already reads and, where the harness has hooks, it refuses to let a session stop until the file is current.

## Install

**Prebuilt binary.** Download `handoff-<version>-<target>.tar.gz` for your platform from the [latest release](https://github.com/benjaminjamesxyz/handoff/releases/latest) and check it against `SHA256SUMS`. Then unpack it and let the binary install itself:

```bash
tar -xzf handoff-0.1.0-x86_64-unknown-linux-gnu.tar.gz
./handoff-0.1.0-x86_64-unknown-linux-gnu/handoff install     # onto PATH, and wired into omp
handoff --version
```

Releases cover Linux and macOS, on x86_64 and arm64.

**From source.** You need a Rust toolchain (edition 2024, let-chains; tested with 1.100.0). `git` on `PATH` enables the staleness check.

```bash
git clone https://github.com/benjaminjamesxyz/handoff.git
cd handoff
cargo build --release
target/release/handoff install     # onto PATH, and wired into omp
handoff --version
```

`handoff install` does two things: it copies the binary onto `PATH`, and it wires omp at user level (see below). `cargo install --path .` only builds and installs the binary. `handoff install --to DIR` puts the binary somewhere else.

## Quick start

Run it from the project you want agents to work in:

```bash
handoff init "Durable webhook retries"

handoff add goal "Failed deliveries are retried from a queue, so a deploy no longer drops them" \
  --done "scripts/kill_during_retry.sh delivers the retry after a restart"
handoff add next "Make the 3 schedule tests deterministic with the frozen_clock fixture"

handoff add fail "LISTEN/NOTIFY to wake workers" \
  --why "notifications sent while no worker is connected are lost"
handoff add decision "Queue lives in Postgres, not Redis" \
  --why "platform team runs no new stateful service" --rejected "Redis streams"
handoff add done "Worker claims jobs with SKIP LOCKED" --how "test_no_double_claim passes"
handoff add verify "Fast check" --cmd "pytest tests/retries -q" --expect "all pass in about 20s"
```

That produces a `HANDOFF.md` like this (excerpt):

```markdown
<!-- handoff:v1 -->
# Handoff: Durable webhook retries

Updated: 2026-11-30T09:12:40Z · branch `retries-queue` · HEAD `4e1a9c2` · tree: dirty (2 paths)

> **Next agent:** read this whole file before changing anything, then run `handoff check`.
> Where this file and the repo disagree, trust the repo. Record every finding as you go
> with `handoff add`: a session can end at any moment.

## Goal
- Failed deliveries are retried from a queue, so a deploy no longer drops them — done when: scripts/kill_during_retry.sh delivers the retry after a restart <!-- 2026-11-30T09:12:41Z 4e1a9c2 -->

## Next steps
- Make the 3 schedule tests deterministic with the frozen_clock fixture <!-- 2026-11-30T09:12:44Z 4e1a9c2 -->

## Tried and failed — do not retry
- LISTEN/NOTIFY to wake workers — why it failed: notifications sent while no worker is connected are lost <!-- 2026-11-30T09:12:50Z 4e1a9c2 -->

## Decisions — do not reopen without a new reason
- Queue lives in Postgres, not Redis — why: platform team runs no new stateful service — rejected: Redis streams <!-- 2026-11-30T09:12:55Z 4e1a9c2 -->
```

The next session reads it and knows, without asking: not to propose Redis, not to retry `LISTEN/NOTIFY`, what to do first, and how to check its work.

## Commands

| Command | What it does |
| --- | --- |
| `handoff init [TITLE]` | Create `HANDOFF.md` and wire the procedure and hooks. Never overwrites. |
| `handoff add KIND TEXT [FLAGS]` | Record one finding. |
| `handoff rm KIND [NUMBER\|TEXT]` | Remove an entry. With neither, list them. |
| `handoff check` | Compare the file with git; flag staleness, secrets and size. |
| `handoff wire [--no-hooks]` | Put the procedure into the instruction files agents read, and the hooks into the harnesses that have them. |
| `handoff unwire [--global]` | Remove this project's hooks; the instruction files stay. `--global` removes omp's user-level wiring instead. |
| `handoff hook EVENT` | What those hooks run: `prompt`, `stop` or `failure`. |
| `handoff install [--to DIR]` | Copy the binary onto `PATH` (default `~/.local/bin`) and wire omp for every project. |
| `handoff --version` | Print the version. |

Every command exits `0` on success and `1` otherwise, so an agent can tell when a recording failed. The one exception is `handoff hook stop`, which exits `2` when it refuses to let a session stop.

## What can be recorded

Sections appear in this order: what stops an agent from repeating a mistake comes first.

| Kind | Records | Flags |
| --- | --- | --- |
| `goal` | What to achieve. Replaces the previous goal. | `--done CHECK` |
| `next` | One concrete action, in order. The first is where the next agent resumes. | |
| `fail` | An approach that was tried. | `--why REASON` (required) |
| `decision` | A choice that is settled. | `--why REASON` (required), `--rejected ALTERNATIVE` |
| `rule` | A constraint or a never. | |
| `gotcha` | A trap. | `--fix WORKAROUND` |
| `done` | What is finished. | `--how "verified by ..."` (prints `NOT VERIFIED` when absent) |
| `verify` | A command that checks the work. | `--cmd COMMAND` (required), `--expect RESULT` (required) |
| `question` | Something only the user can answer. | |

## Starting a session

```console
$ handoff check
HANDOFF.md: 29 lines, 1031 bytes
recorded: 2026-11-29T19:55:53Z · branch `retries-queue` · HEAD `974bc67` · tree: dirty (3 paths)
current:  2026-11-29T19:55:53Z · branch `retries-queue` · HEAD `8079a69` · tree: clean
WARN  HEAD moved from `974bc67`: 2 commit(s) since the last update, so claims about the code may be stale
WARN  working tree changed: dirty (3 paths) -> clean
handoff procedure wired into: AGENTS.md
hooks wired into: Claude Code, omp

Run before continuing (this tool never runs them):
  Fast check — run: `pytest tests/retries -q` — expect: all pass in about 20s
```

Every write restamps the `Updated:` line from git, so `check` can tell a fresh file from a stale one. A handoff is a set of claims to verify, not the truth: where the file and the repository disagree, the repository wins.

`check` also fails when the file is over 200 lines or 25 KiB, when `Goal` or `Next steps` is empty, when a line looks like a secret, or when an instruction file lacks the procedure.

## Making it automatic

Nobody has to remember to run these commands. `handoff init` does two things so that the agent does them on its own.

**Instructions.** A procedure block goes into the project's instruction files. It tells an agent to read `HANDOFF.md` and run `handoff check` first, never to retry a recorded dead end, and to record each finding in the same step as the work it describes: the goal when a task starts, a dead end the moment something fails, a decision the moment it chooses, finished work once verified, and the exact next action before it stops.

- The block always goes into `AGENTS.md`, which is created when missing. Claude Code, Codex, Copilot CLI, Cursor, Antigravity and OpenCode all read it.
- Claude Code reads `AGENTS.md` only when no `CLAUDE.md` exists. So `CLAUDE.md`, `.claude/CLAUDE.md` and `GEMINI.md` also get the block when they are present. They are never created.
- For a project that already has a `HANDOFF.md`, `handoff wire` adds or refreshes the block. Running it again changes nothing.

**Hooks**, for the harnesses that have them: Claude Code (`.claude/settings.json`) and omp (`.omp/hooks/pre/handoff.ts`). Each gets three:

| Hook | When it runs | What it does |
| --- | --- | --- |
| Brief | before each prompt | Puts the state of `HANDOFF.md` and the recording rule into the agent's context. |
| Stop gate | when the agent tries to stop | If the repository changed since the last `handoff add`, sends the agent back with the exact commands to record the work. Any recording restamps the file and opens the gate. |
| Failure nudge | after a failed shell command | Hands the agent the `handoff add fail "..." --why "..."` for that command. It is up to the agent whether the failure was a real dead end. |

- Existing settings are merged, never replaced. What was there stays.
- If `handoff` is not on `PATH`, every hook stays silent. Run `handoff install` first.
- `handoff wire --no-hooks` installs only the instructions. `handoff unwire` removes the hooks and keeps the instructions; `handoff unwire --global` removes omp's user-level wiring.
- A turn that changed nothing in the repository is never held up.

omp can also be wired once, at user level: `handoff install` puts the same hook in `~/.omp/agent/hooks/pre/handoff.ts` and the procedure in `~/.omp/agent/AGENTS.md`. From then on every omp session follows it in any project that has a `HANDOFF.md`, whether or not that project was wired. In a project without one the hooks stay silent, and the procedure says to run `handoff init` when the user wants to start using it. `handoff unwire --global` undoes this.

## Design notes

- **A dead end without its reason gets retried.** `add fail` and `add decision` refuse to run without `--why`.
- **The file stays small enough to be read.** Claude Code loads at most the first 200 lines of a memory file, so a duplicate finding is refused and `check` fails over budget.
- **Mechanical facts come from git, not from the model's memory.** The tool stamps the branch, HEAD and tree state itself and makes one bounded line edit per command; it never rewrites the file, so hand edits survive.
- **`check` never runs the recorded commands.** A file in a repository must not become code execution at session start. It prints them for the agent to run.
- **A file the tool did not write is left alone.** `HANDOFF.md` must carry the `<!-- handoff:v1 -->` marker.
- **A session does not stop on a stale file.** The stop gate blocks only when the repository changed since the last recording, and a hook that cannot run `handoff` fails open.
- **A failed command comes back with the command that records it.** Deciding whether a failure is a dead end takes judgment, so the hook offers the `handoff add fail` and the agent decides.

Background and sources for these choices:

- [What to save so a new AI coding session continues accurately](https://paqad.ai/articles/what-to-save-for-a-new-ai-coding-session): date every claim, re-check against git, keep only what the next session needs.
- [Handoff document for Claude](https://knowledgework.ai/guides/handoff-document-for-claude): dead ends and decisions need their reasons; a stale handoff is worse than none.
- [How Claude remembers your project](https://code.claude.com/docs/en/memory): the 200-line and 25 KiB limits, and instructions as context rather than enforcement.
- [Effective harnesses for long-running agents](https://www.anthropic.com/research/effective-harnesses-for-long-running-agents): a progress file plus git history is how a fresh session gets its bearings.
- [AGENTS.md in every coding agent](https://leanopstech.com/blog/agents-md-every-coding-agent): which agents read which instruction file.
- [Claude Code hooks reference](https://code.claude.com/docs/en/hooks): the `UserPromptSubmit`, `Stop` and `PostToolUseFailure` events the hooks use.

## Limits

- Hooks exist only for Claude Code and omp. Other agents get the procedure block, which is an instruction they can still skip.
- The stop gate adds one or two commands to every turn that changed the repository.
- omp's gate does not fire for task subagents, and omp drops `AGENTS.md` from them.
- The secret scan looks for nine common key patterns. It is a safety net, not a guarantee.
- `check` compares the file with git. It does not run tests; the recorded `verify` commands are the agent's job.
- Tested on Linux. macOS is untested. Windows is not supported: replacing an existing file by rename fails there.

## Development

```bash
cargo test                             # Rust: unit tests and the CLI
bun test tests/omp_hook.test.ts        # the omp hook, against a fake omp and a fake handoff
```

### Cutting a release

Set `version` in `Cargo.toml`, commit, then push a tag that matches it. A tag that does not match is refused.

```bash
git tag -a v0.1.0 -m "handoff 0.1.0"
git push origin v0.1.0
```

The `Release` workflow runs the tests, builds for the four targets, and publishes the archives with `SHA256SUMS` as a GitHub release.

## License

GNU General Public License v2. See [LICENSE](LICENSE).
