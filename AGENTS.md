# AGENTS.md: rules for every AI working here (Codex, Claude, any other)

Two or more AIs work on this folder, sometimes at the same time. **`WORKLOG.md`** is what prevents one AI
overwriting the other's work (it stays local, it is not in git). Follow these steps every time.

The folder is also a **public** git repo: https://github.com/hadihans202-debug/glass-desktop (branch `main`).
- Commit only finished, working changes, with a clear message; never commit what `.gitignore` excludes
  (`HANDOFF.md`, `GLASS-PLAN.md`, `WORKLOG.md`, settings, logs, exes, backups): they hold personal details.
- Push only when the owner asks. Before pushing, check the diff for personal details (names, emails, Wi-Fi names,
  account names, keys).
- `git diff` / `git log` show what the other agent changed since the last commit: use them before editing a file.

First read `START-HERE.md` (what the apps are, where they live, how to build/deploy, the owner's rules).

## Before you edit anything
1. Open `WORKLOG.md` and read the **Claims** table.
2. If a file you need is claimed by another agent and the claim is less than 3 hours old, **don't touch it**.
   Tell the owner which agent holds it and wait, or ask the owner to release it.
3. Add your own row to **Claims**: agent name, the exact files (or folder) you will edit, the time, and one line on why.
   Claim only what you will really edit. `Glass\src\Core.cs` and `GLASS-PLAN.md` are shared hot spots: claim them for
   as short a time as possible.
4. Back up before a big change: copy the files you claimed to `glass-backup\<name>-before-<topic>\`
   (or `ModePicker.before-<topic>.cs`), like the existing backups.

## While you work
- Edit only the files you claimed. If you discover you need another file, claim it first (same rule as above).
- Never deploy while another agent's claim includes `Program Files` / deploy, or while a game is running.
- Only one agent deploys at a time: deploying counts as claiming `DEPLOY` in the Claims table.

## When you finish (or stop)
1. Remove your row from **Claims**.
2. Add an entry at the **top** of **Log**: date/time, agent, files changed, what changed and why (2-5 lines),
   whether it was deployed, and anything you left half-done.
3. For Glass work, also add the details to `GLASS-PLAN.md` the way earlier entries do (it is the long-form record).

## If two agents edited the same file anyway
Don't "fix" it by overwriting. Compare the file with the newest backup, tell the owner what each agent changed,
and let the owner decide.

## Names to use in WORKLOG.md
`Codex`, `Claude (<session title or short name>)`. Claude sometimes runs several sessions at once; each signs its own.
