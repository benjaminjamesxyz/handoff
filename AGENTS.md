<!-- handoff:procedure v1 -->
## Handoff procedure (maintained by `handoff wire`, not by hand)
`HANDOFF.md` is what earlier sessions learned: settled decisions, dead ends and their reasons. Follow this without being asked.
1. First action of every session: read `HANDOFF.md`, then run `handoff check`. Where the file and the repo disagree, trust the repo.
2. Never retry anything under "Tried and failed". Never reopen anything under "Decisions" without a new reason. Obey "Rules and constraints".
3. Record each finding the moment it is known with `handoff add KIND TEXT [flags]` (kinds and flags: `handoff --help`): every failed approach (`fail --why`), every decision (`decision --why`), every trap (`gotcha --fix`), every constraint (`rule`), every finished piece (`done --how`, or no `--how` when unverified), every check command (`verify --cmd --expect`), every open question (`question`). A session can end at any moment.
4. Before ending a turn with work unfinished, make `Next steps` name the exact next action (`handoff add next`).
5. Keep `HANDOFF.md` under 200 lines and free of secrets; drop stale entries with `handoff rm`.
<!-- /handoff:procedure -->
