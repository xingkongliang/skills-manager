---
name: manage-skills
description: Manage the user's shared agent-skill library via skills-manager-cli — install, update, remove, deploy or undeploy skills per agent or into a project's own agent directories, manage presets, organize tags, search, and adopt existing skills. Use this whenever the user wants Claude Code, Codex, Grok Build (formerly Cursor), or another agent to gain or lose a skill (globally or in one repo), wants to organize the central library, or asks what is installed or deployed. Prefer this over direct agent-folder installs because Skills Manager preserves source metadata, preset membership, updates, and cross-agent deployment state.
---

## Before doing anything

1. **Resolve the CLI first, then use the path it prints.** Run this once (POSIX
   shell):

   ```bash
   D="$HOME/.skills-manager/bin"
   B="$D/skills-manager-cli"; [ -e "$B" ] || B="$B.exe"   # .exe on Windows
   if [ -s "$D/.version" ] && [ -x "$B" ]; then
     echo "$B"
   elif [ -s "$D/.version" ] || [ -e "$B" ]; then
     echo BRIDGE_BROKEN
   else
     P="$(command -v skills-manager-cli 2>/dev/null || true)"
     [ -x "$P" ] && echo "$P"
   fi
   ```

   **Substitute the printed path into every command below**, wherever the
   examples write `$SM`. Do not carry `$SM` as a shell variable: each command
   you run is a new shell, so an assignment made here is gone by the next one.

   The three outcomes:

   - **A path under `~/.skills-manager/bin`** — the desktop app published this
     copy, and the `.version` stamp appears only after it has been verified, so
     it always matches the app the user is running. Use it.
   - **`BRIDGE_BROKEN`** — something the app left behind is here but does not
     add up: an unstamped binary, or a stamp with no binary beside it. Either is
     what a copy that failed half-way leaves. **Stop.** Do not go looking
     for another CLI: that binary may predate a safety fix, and the machine has
     a desktop app whose version nothing here can match. Ask the user to open
     the Skills Manager app once, which republishes it.
   - **A path from PATH** — nothing was ever published here, so there is no
     stale copy to worry about: this is a CLI-only machine (a server install, a
     standalone download, a hand-built binary). Use it, but note it can be
     older than a desktop app if one is also installed.

   If nothing is printed at all, this skill doesn't apply — fall back to
   find-skills, or tell the user to install Skills Manager.
2. **Check its version once: `"$SM" --version`.** This document describes
   1.48.0 and later. On an older CLI, use only read-only commands from here
   (`list`, `show`, `status`, `check`) and ask the user to update the Skills
   Manager app before changing anything. Before 1.47.0, `agents disable`
   deletes every deployment of that agent, and `skills undeploy` and
   `presets undeploy` delete a copy the user edited without saying so.
3. **The CLI's own help is the reference.** Read `"$SM" --help` once: it
   explains the library, presets and deployments, the output and the exit
   codes. Read `"$SM" <group> <command> --help` before you use a command that
   changes something: it describes the result fields and when it refuses. It
   always matches the CLI you are running, which this document may not.

Pass `--json` when you parse output yourself.

## What the user decides

When Skills Manager refuses to touch a file, tell them the path and the
reason. These steps can lose their work or change
something they did not ask about, so take them only after they agree:

- `--force` (deletes or replaces edited files), `--shared` (takes the skill
  from other agents too), and moving or deleting a file that is in the way.
- Updates reported with `held_back_removals`. Only the desktop app can go
  ahead with those.
- `skills remove`, and deleting a preset or a tag, beyond what they asked for.
  With more than one, show the `--dry-run` first.
- Which skill to install, when a search or a repository offers several.
- Overwriting a note they already wrote.
- Registering a project folder they did not ask to have managed. If a
  registered folder is gone, ask whether it moved.

Everything else they asked for can go ahead.

## Common requests

| The user wants | Commands |
|---|---|
| A skill for some purpose | `skills search`, `skills install <install_ref>`, then `skills deploy` to the agents they named. Installing alone makes nothing visible |
| To see what they have, or what an agent has | `skills list`, with `--deployed-to <agent>`, `--preset` or `--tag` to narrow it |
| To turn a preset on or off | `presets deploy`, `presets undeploy`. Changing its members deploys nothing |
| A skill in this repository only | `projects show .`, `projects add .` if it is not registered, `projects deploy` |
| To save a skill from this repository to the library | `projects show .` for its `relative_path`, then `projects import` |
| To bring in skills already in an agent's folder | `skills adopt <folder> --dry-run`, then without it once they confirm the list |
| A skill's SKILL.md has a new `name` | `skills rename <ref> --dry-run`, show the plan, then run it without the flag. Updating never renames |
| To make an adopted or local skill updatable | `skills set-source`. Removing and reinstalling loses its tags, presets and deployments |
| Everything up to date | `skills update --all`. Report what was refreshed, held back or failed |
| To know why an agent does not see a skill | `skills status <skill>` and `agents list` |

```bash
"$SM" --json skills install https://github.com/anthropics/skills/tree/main/skills/pdf
"$SM" --json skills deploy pdf --agent claude_code --agent codex
"$SM" --json projects deploy . pdf --agent claude_code
```

Do not edit agent directories or `~/.skills-manager/skills/` by hand: sources,
preset membership, updates and deployment state would no longer match the disk.
