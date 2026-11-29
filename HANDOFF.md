<!-- handoff:v1 -->
# Handoff: handoff CLI: keep HANDOFF.md current for AI agents

Updated: 2026-11-29T19:35:43Z · branch `master` · HEAD `bef5956` · tree: dirty (4 paths)

> **Next agent:** read this whole file before changing anything, then run `handoff check`.
> Where this file and the repo disagree, trust the repo. Record every finding as you go
> with `handoff add`: a session can end at any moment.

## Goal
- A dependency-free Rust CLI that creates HANDOFF.md and records each finding into it, so a fresh agent repeats no settled decision and no dead end — done when: cargo clippy -D warnings and cargo test are clean, and `handoff check` passes on this repo <!-- 2026-11-29T19:24:34Z no-head -->

## Next steps
- Run `handoff install` when the user wants the binary on PATH (default ~/.local/bin, or --to DIR) <!-- 2026-11-29T19:30:43Z 22a16c5 -->

## Tried and failed — do not retry
- Passing format_args! from a match arm into warn(fmt::Arguments) — why it failed: E0716/E0597: the temporary is freed at the end of the arm; warn takes impl Display and the arms call format! instead <!-- 2026-11-29T19:24:34Z no-head -->
- Binding a &str returned by a helper that takes &dir.file() — why it failed: E0716: the temporary String dies at the end of the let statement; bind it first (let file = dir.file();), see tests/cli.rs <!-- 2026-11-29T19:24:34Z no-head -->
- Removing lines while iterating entries(&lines, ..) — why it failed: E0502: the iterator borrows lines; collect the indices first, then remove in reverse <!-- 2026-11-29T19:24:34Z no-head -->

## Decisions — do not reopen without a new reason
- Zero dependencies: std only, hand-rolled RFC3339 (Hinnant civil_from_days) and argument parsing — why: agents must be able to audit and install it trivially — rejected: clap and chrono <!-- 2026-11-29T19:24:34Z no-head -->
- The tool makes bounded line edits (insert, replace, remove, restamp Updated:) and never re-renders the file — why: agents and people may hand-edit entries; a re-render from a parsed struct would drop them — rejected: parse into a struct and rewrite the whole file <!-- 2026-11-29T19:24:34Z no-head -->
- check never runs the commands recorded under How to verify — why: a repo file must not become arbitrary code execution at session start; it prints them for the agent to run <!-- 2026-11-29T19:24:34Z no-head -->
- One HANDOFF.md in the working directory, updated in place — why: one file to find, and the 200-line budget forces pruning — rejected: a handoffs/<timestamp>.md chain, which duplicates dead ends across files <!-- 2026-11-29T19:24:34Z no-head -->
- Refuse to touch a HANDOFF.md without the <!-- handoff:v1 --> marker — why: an agent-written handoff would otherwise be edited or replaced silently <!-- 2026-11-29T19:24:34Z no-head -->
- Automation is a procedure block wired into the instruction files, not hooks — why: instruction files are the only mechanism every major agent loads by itself; hooks are per-agent and live in JSON settings — rejected: Claude Code SessionStart hooks, session-log mining <!-- 2026-11-29T19:35:35Z bef5956 -->

## Rules and constraints
- Sections are located by exact heading text (## <heading>); keep headings byte-identical when editing by hand <!-- 2026-11-29T19:24:34Z no-head -->
- Never put secrets in HANDOFF.md; name where they live <!-- 2026-11-29T19:24:34Z no-head -->
- Change the procedure text only in PROCEDURE in src/main.rs and run handoff wire; hand edits in AGENTS.md are overwritten <!-- 2026-11-29T19:35:35Z bef5956 -->

## Gotchas
- Removing an entry by number after an earlier add or rm reordered its section: entry 1 was Lint, not Tests — workaround: remove by a unique substring, e.g. handoff rm verify Lint <!-- 2026-11-29T19:30:50Z 22a16c5 -->

## Done — do not redo
- init, add, rm, check, wire, install implemented in src/main.rs — verified by: cargo test: 4 unit + 6 CLI tests pass; clippy -D warnings clean on rustc 1.100.0 <!-- 2026-11-29T19:35:35Z bef5956 -->

## How to verify
- Tests — run: `cargo test` — expect: 10 tests pass in about 1s <!-- 2026-11-29T19:35:35Z bef5956 -->
- Lint — run: `cargo clippy --all-targets --all-features -- -D warnings` — expect: Finished, no warnings <!-- 2026-11-29T19:35:35Z bef5956 -->

## Open questions
- omp drops every context file named AGENTS.md from task subagents (RULES.md reaches them). Should the procedure also go into RULES.md so subagents record findings? Not done. <!-- 2026-11-29T19:35:43Z bef5956 -->
