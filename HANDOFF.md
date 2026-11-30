<!-- handoff:v1 -->
# Handoff: handoff CLI: keep HANDOFF.md current for AI agents

Updated: 2026-11-30T05:25:40Z · branch `master` · HEAD `ebd7ec2` · tree: dirty (6 paths)

> **Next agent:** read this whole file before changing anything, then run `handoff check`.
> Where this file and the repo disagree, trust the repo. Record every finding as you go
> with `handoff add`: a session can end at any moment.

## Goal
- A dependency-free Rust CLI that creates HANDOFF.md and records each finding into it, so a fresh agent repeats no settled decision and no dead end — done when: cargo clippy -D warnings and cargo test are clean, and `handoff check` passes on this repo <!-- 2026-11-29T19:24:34Z no-head -->

## Next steps
- Run `handoff install` when the user wants the binary on PATH (default ~/.local/bin, or --to DIR) <!-- 2026-11-29T19:30:43Z 22a16c5 -->
- Watch the first real omp sessions with the stop gate; if it holds up trivial turns, narrow the gate (for example to tracked source changes only) <!-- 2026-11-29T19:56:14Z 36fa703 -->
- Tag v0.2.0 when the user agrees: Cargo.toml is at 0.2.0 with the user-level omp wiring unreleased (git tag -a v0.2.0 -m 'handoff 0.2.0' && git push origin v0.2.0) <!-- 2026-11-30T05:25:40Z ebd7ec2 -->

## Tried and failed — do not retry
- Passing format_args! from a match arm into warn(fmt::Arguments) — why it failed: E0716/E0597: the temporary is freed at the end of the arm; warn takes impl Display and the arms call format! instead <!-- 2026-11-29T19:24:34Z no-head -->
- Binding a &str returned by a helper that takes &dir.file() — why it failed: E0716: the temporary String dies at the end of the let statement; bind it first (let file = dir.file();), see tests/cli.rs <!-- 2026-11-29T19:24:34Z no-head -->
- Removing lines while iterating entries(&lines, ..) — why it failed: E0502: the iterator borrows lines; collect the indices first, then remove in reverse <!-- 2026-11-29T19:24:34Z no-head -->
- Mapping the check() success flag straight onto the exit code with i32::from — why it failed: i32::from(true) is 1, the failure code, so every check exited inverted; map with |ok| i32::from(!ok) <!-- 2026-11-29T19:56:14Z 36fa703 -->
- Wiring after HANDOFF.md was stamped, so init made its own file stale — why it failed: AGENTS.md, .claude and .omp counted as work done since the last update; init now wires first and wire restamps <!-- 2026-11-29T19:56:14Z 36fa703 -->
- Packaging step used mkdir dist/<name> without -p on a fresh checkout — why it failed: dist/ does not exist before the step, so mkdir failed; simulating the workflow's shell steps locally caught it <!-- 2026-11-29T20:06:44Z 0defc6a -->
- gh release create in a job without a checkout — why it failed: gh resolves the repository through git and fails with 'not a git repository'; set GH_REPO to github.repository <!-- 2026-11-29T20:14:47Z a390a62 -->
- A CLI test ran handoff install without isolating omp's user directory — why it failed: it wrote the hook and AGENTS.md into the real ~/.omp/agent; every install call in tests now sets PI_CODING_AGENT_DIR <!-- 2026-11-30T05:25:40Z ebd7ec2 -->

## Decisions — do not reopen without a new reason
- The tool makes bounded line edits (insert, replace, remove, restamp Updated:) and never re-renders the file — why: agents and people may hand-edit entries; a re-render from a parsed struct would drop them — rejected: parse into a struct and rewrite the whole file <!-- 2026-11-29T19:24:34Z no-head -->
- check never runs the commands recorded under How to verify — why: a repo file must not become arbitrary code execution at session start; it prints them for the agent to run <!-- 2026-11-29T19:24:34Z no-head -->
- One HANDOFF.md in the working directory, updated in place — why: one file to find, and the 200-line budget forces pruning — rejected: a handoffs/<timestamp>.md chain, which duplicates dead ends across files <!-- 2026-11-29T19:24:34Z no-head -->
- Refuse to touch a HANDOFF.md without the <!-- handoff:v1 --> marker — why: an agent-written handoff would otherwise be edited or replaced silently <!-- 2026-11-29T19:24:34Z no-head -->
- Automation is the instruction block plus hooks where the harness has them (Claude Code settings, omp hook file): brief each prompt, stop gate, failure nudge — why: an instruction can be skipped; the gate makes recording happen anyway. Hooks cover only some harnesses, so the block stays the universal layer — rejected: hooks only; session-log mining <!-- 2026-11-29T19:56:14Z 36fa703 -->
- serde_json (preserve_order) is the only dependency, for merging hooks into .claude/settings.json — why: hand-rolled JSON merging risks corrupting a user's settings; one ubiquitous crate is the smaller risk — rejected: string surgery on JSON; hooking only projects without settings <!-- 2026-11-29T19:56:14Z 36fa703 -->
- The stop gate blocks only on staleness (HEAD, branch or tree differ from the recorded state), never on empty sections, size or secrets — why: those are not caused by the turn that is ending, and a gate that cannot be satisfied traps the session <!-- 2026-11-29T19:56:14Z 36fa703 -->
- HANDOFF.md's own modification is left out of the tree state — why: writing the handoff is not work; with a tracked HANDOFF.md every add would otherwise make the file stale again <!-- 2026-11-29T19:56:14Z 36fa703 -->
- Release workflow: tag v<version> must equal the Cargo.toml version; Linux and macOS on x86_64 and arm64; GitHub-owned actions plus Bun's setup action only — why: a tag that lies about the version is worse than no release; a small supply chain; Windows is unsupported by the code itself — rejected: third-party release actions; cross-compiling Linux arm64 on an x86_64 runner <!-- 2026-11-29T20:06:44Z 0defc6a -->
- handoff install also wires omp at user level: hooks/pre/handoff.ts plus AGENTS.md holding a conditional procedure block — why: a binary on PATH does nothing until the agent is told to use it, and user-level wiring reaches projects that were never wired — rejected: wiring only per project <!-- 2026-11-30T05:25:40Z ebd7ec2 -->

## Rules and constraints
- Sections are located by exact heading text (## <heading>); keep headings byte-identical when editing by hand <!-- 2026-11-29T19:24:34Z no-head -->
- Never put secrets in HANDOFF.md; name where they live <!-- 2026-11-29T19:24:34Z no-head -->
- Change the procedure text only in PROCEDURE in src/main.rs and run handoff wire; hand edits in AGENTS.md are overwritten <!-- 2026-11-29T19:35:35Z bef5956 -->
- Hooks fail open: a hook that cannot run handoff, or finds no HANDOFF.md, exits 0 without output <!-- 2026-11-29T19:56:14Z 36fa703 -->

## Gotchas
- Removing an entry by number after an earlier add or rm reordered its section: entry 1 was Lint, not Tests — workaround: remove by a unique substring, e.g. handoff rm verify Lint <!-- 2026-11-29T19:30:50Z 22a16c5 -->

## Done — do not redo
- Release v0.1.0 published: four archives and SHA256SUMS through the Release workflow — verified by: GitHub run 46305428501 succeeded; the release page lists five assets <!-- 2026-11-30T05:25:40Z ebd7ec2 -->
- init, add, rm, check, wire, unwire [--global], hook, install (binary plus user-level omp wiring); omp adapter in hooks/omp-handoff.ts — verified by: cargo test: 6 unit + 7 CLI; bun test: 3; real omp -p sessions recorded through both the project hook and the user-level hook <!-- 2026-11-30T05:25:40Z ebd7ec2 -->

## How to verify
- Lint — run: `cargo clippy --all-targets --all-features -- -D warnings` — expect: Finished, no warnings <!-- 2026-11-29T19:35:35Z bef5956 -->
- omp hook — run: `bun test tests/omp_hook.test.ts` — expect: 3 pass <!-- 2026-11-29T19:56:14Z 36fa703 -->
- Tests — run: `cargo test` — expect: 13 tests pass in about 1s <!-- 2026-11-30T05:25:40Z ebd7ec2 -->

## Open questions
- omp drops every context file named AGENTS.md from task subagents (RULES.md reaches them). Should the procedure also go into RULES.md so subagents record findings? Not done. <!-- 2026-11-29T19:35:43Z bef5956 -->
- The Claude Code hooks follow its hooks reference (UserPromptSubmit, Stop, PostToolUseFailure) but were never run in a real Claude Code session. Unverified. <!-- 2026-11-29T19:56:14Z 36fa703 -->
