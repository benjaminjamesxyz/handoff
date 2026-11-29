<!-- handoff:procedure v1 -->
## Handoff procedure (maintained by `handoff wire`, not by hand)
`HANDOFF.md` is what earlier sessions learned: settled decisions, dead ends and their reasons. Follow this without being asked; nobody will remind you.
1. First action of every session: read `HANDOFF.md`, then run `handoff check`. Where the file and the repo disagree, trust the repo.
2. Never retry anything under "Tried and failed". Never reopen anything under "Decisions" without a new reason. Obey "Rules and constraints".
3. Record findings as they happen, not at the end, with `handoff add KIND TEXT [flags]` (kinds and flags: `handoff --help`), in the same step as the work they describe:
   - you start a task: `goal "..." --done "the check that proves it"`
   - an approach, command or library fails you: `fail "what was tried" --why "why it failed"`
   - you choose between alternatives: `decision "what" --why "why" --rejected "the other option"`
   - the user states a preference, a constraint or a forbidden action: `rule "..."`
   - something non-obvious bites: `gotcha "the trap" --fix "the workaround"`
   - you finish and verify a piece of work: `done "what" --how "how it was verified"`
   - you learn a command that checks the work: `verify "label" --cmd "command" --expect "healthy result"`
   - only the user can answer something: `question "..."`
   A session can end at any moment.
4. Before ending a turn with work unfinished, make `Next steps` name the exact next action (`handoff add next "..."`; `handoff rm next TEXT` for steps that are done).
5. Keep `HANDOFF.md` under 200 lines and free of secrets.
<!-- /handoff:procedure -->
<!-- /handoff:procedure -->
