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
   1.47.0 and later. On an older CLI, use only read-only commands from here
   (`list`, `show`, `status`, `check`) and ask the user to update the Skills
   Manager app before changing anything. Before 1.47.0, `agents disable`
   deletes every deployment of that agent, and `skills undeploy` and
   `presets undeploy` delete a copy the user edited without saying so.
3. **Always pass `--json` when you parse output yourself.** Pretty-printed output is for the user; JSON is for you. Errors include `ok=false`, a stable `code`, and `message` on stderr with a non-zero exit code.

```bash
"$SM" --json skills list
```

### When a deployment is refused

A deploy that would overwrite something that is not ours is refused outright —
nothing at those paths is deleted, and nothing else in the batch is applied
(`skills sync` is the exception: it deploys the rest, then fails naming the
paths it left).
That failure is machine-readable, so report the actual paths rather than the
sentence:

```json
{"ok": false, "code": "TARGET_CONFLICT", "kind": "target_conflict",
 "message": "Refusing to deploy: 1 of 2 target(s) …",
 "details": {"conflicts": [{"path": "/Users/me/.claude/skills/db",
                            "reason": "is not a managed deployment"}]}}
```

Tell the user which path is in the way, that its contents are untouched, and
offer the two ways out: adopt it into the library (`skills adopt`), or move it
aside and retry. Never delete it for them.

The project commands, and undeploying a global copy, refuse the same way, with these `reason`s:

| reason | from | what to tell the user |
|---|---|---|
| `exists and is not this library skill` | `projects deploy` | that directory holds something else; it was left alone and nothing in the batch was written |
| `skills "…" (…) and "…" (…) would both be written here` | `projects deploy` | two library skills have the same directory name and only one can live there; ask the user which one, then deploy just that one |
| `has content not in the library (…)` | `projects undeploy` | the project copy may have edits, extra files (`.gitignore`, `.git`, links) or be a link the user made to somewhere else; `projects import` it first, or remove it with `--force` only if they say it can go |
| `has content not in the library (it was edited, …)` or `cannot be compared with the library (…)` | `skills undeploy`, `presets undeploy` | the agent's copy was edited after it was deployed (a changed file, an added or changed `.gitignore`, any extra file, link or execute bit), or could not be checked; nothing was removed; they can copy what they want to keep out of that folder first, and you rerun with `--force` only if they say the copy can go |
| `is also read by …` | `skills undeploy`, `presets undeploy`, `projects undeploy` with `--agent` | several agents read that folder, so the skill cannot be taken from the named one alone; nothing was removed; tell the user which other agents would lose it, and rerun with `--shared` only if they agree |
| `is the library's own folder` | `projects undeploy` | the project's skills folder is a link to the library, so removing there would delete the skill itself; `--force` does not change that; the user has to replace that link first |
| `library copy differs from the project copy` | `projects import` | importing would overwrite the library version; `--force` only if they want the project version to win |
| `another copy of this skill also differs from the library` | `projects import` | several agents' copies were edited differently; they must pick one by hand |

Never add `--force` on your own.

## Mental model

There's **one central library** at `~/.skills-manager/skills/` that all agents share. Each skill has source metadata, preset membership, tags, and zero or more real deployments in agent directories. A **preset** is a reusable group; several presets may be deployed at the same time.

Keep these three states separate:
- **Library**: install/remove controls whether Skills Manager owns the skill.
- **Preset membership**: `presets add-skill/remove-skill` organizes the library only.
- **Deployment**: `skills deploy/undeploy` and `presets deploy/undeploy` control what an agent can actually see.

**Project deployments are a separate thing.** `projects deploy` puts a library skill into one project's agent directory (e.g. `<repo>/.claude/skills`). It is not recorded as a deployment: `skills status` and `deployed_to` never show it; read it with `projects show`. Deploying a preset into a project copies its current members once and makes no lasting link.

Internally, presets are still stored as scenarios for backward-compatible Git Backup. The CLI and UI call them presets.

## Install

```bash
# From skills.sh marketplace
"$SM" skills install vercel-labs/agent-skills@react-best-practices

# Any git URL. A repository whose root is the skill installs as is;
# point at the skill's folder with the /tree/branch/subpath form otherwise
"$SM" skills install https://github.com/foo/single-skill.git
"$SM" skills install https://github.com/anthropics/skills/tree/main/skills/pdf

# Local folder (the skill itself, or a folder holding exactly one skill)
"$SM" skills install ./my-skill

# Force a source type when the ref is ambiguous
"$SM" skills install foo/bar --skillssh
"$SM" skills install ./looks-like/owner-repo --local
```

`skills install` takes exactly one skill. It looks where the app's installer
looks: the folder a tree URL or local path points at, otherwise the
repository root, else its `skills/` folder. When that place holds several
skills — a repository that groups them under `skills/`, a folder of skills —
it is refused with `code: "MULTIPLE_SKILLS_FOUND"`, and nothing is installed.
`details.candidates` lists each one as `{path, name}`, `path` relative to the
repository root (or the given folder). Show the user the names, then install the
chosen ones one at a time: on GitHub, `<repo>/tree/<branch>/<path>`; locally,
`<folder>/<path>`. A source with no `SKILL.md` anywhere is refused with
`code: "SKILL_NOT_FOUND"`.

**Default is library-only** — the skill enters the DB but doesn't appear in any agent yet. Prefer an explicit follow-up deployment so scope is unambiguous:

```bash
"$SM" skills deploy <skill> --agent claude_code --agent codex
```

`--sync-preset <preset>` adds the skill to that preset and deploys it to every enabled agent, whether or not the preset is the legacy active one. `--sync` does the same for the legacy active preset and fails before installing when there is none. Both are legacy shortcuts; prefer the explicit deploy above. The install itself can succeed while the deploy partly fails, and the command still exits 0: check `synced`, which is true only when the deploy reached every enabled agent (false with no enabled agent at all). `not_deployed_to` lists the agents the write was refused or failed for (for example an unmanaged folder of the same name was in the way); the field is omitted when there are none. An agent whose earlier deployment is recorded as current counts as deployed without its files being re-read.

**Ref resolution** is deterministic, no path-existence guessing:
1. Starts with `./`, `../`, `/`, or `~/` → local path
2. Contains `://`, ends in `.git`, or starts with `git@` → git URL
3. Matches `owner/repo`, `owner/repo/skill`, or `owner/repo@skill` → skillssh
4. Otherwise → error; pass `--local` / `--git` / `--skillssh` to disambiguate

**Always verify after install** with `skills list` or `skills show <name>` so you can confirm the skill landed and report the preset / sync state back to the user.

## Search

```bash
"$SM" --json skills search "react performance" --limit 5
```

Each result has `install_ref` (paste straight into `skills install`), `installs` (popularity proxy), and `skills_sh_url`. Show the top 1–3 with install counts before installing — anything with 10K+ installs is battle-tested; anything under 100 needs a careful look at the source repo.

## Update / Check

```bash
# Re-fetch one skill (git/skillssh re-clones, local/import re-imports source dir)
"$SM" skills update <skill-name-or-id>

# Re-fetch every skill that can be refreshed (website skills come back skipped: true)
"$SM" skills update --all

# Just probe remote revisions, don't touch files
"$SM" skills check --all
```

If any skill fails to update, `update` exits non-zero with the usual error envelope on stderr; the per-skill reports still go to stdout, each failed one with its `error`, and the skills that did update stay updated. Naming a website skill is such a failure; `--all` passes over it instead.

Git updates that finish looking for a skill (including the skills.sh locator fallback) and confirm it is absent now return `update_status: "source_gone"`, `refreshed: false`, and `error: null`. This is a terminal source state, not a successful refresh or an update failure; the local copy and source binding are kept. Previously this case returned a non-null `error` and failed the command. Scripts must read `update_status` rather than infer "up to date" from `refreshed: false`. Every update report now includes `update_status`.

Background checks and automatic updates skip these skills. `skills update --all` reports them with `skipped: true`. Ordinary `skills check` preserves the state; `skills check --force` explicitly retries the revision check, and `skills update <ref>` retries the full lookup and can recover a moved or restored skill. A revision-only check does not itself prove deletion or locator recovery. Network failures, unsafe paths, and unresolved symbolic links remain errors.

`check` is the dry-run partner of `update`. A skill installed from a local folder is compared with that folder, not with any Git remote: `update_available` means the folder changed since it was imported, and `source_missing` means the folder is gone. This check always runs; the cache that spares Git remotes a round-trip within an hour (bypass it with `--force`) does not apply to it. Website skills have nothing to compare against and come back `skipped: true`.

`check` also notices when a Git repository has gained skills since: every report of a skill from that repository then carries `new_in_repo`, their directories relative to the repository root (omitted when empty). Nothing is installed. Tell the user the names, and install the ones they pick as after `MULTIPLE_SKILLS_FOUND` above. A skill stays listed until it is installed, dismissed in the app, or gone from the repository.

**An update replaces the skill's directory wholesale**, so anything written inside it that the new version does not have would be destroyed. When the CLI detects that, it applies nothing and reports the paths instead:

```jsonc
{ "name": "ppt-master", "refreshed": false,
  "held_back_removals": ["library: templates/mine.pptx"] }
```

The field is omitted entirely when nothing is held back, so test for its presence rather than for an empty array. `refreshed: false` *with* `held_back_removals` is **not a failure and not something to retry** — the skill is untouched and still on its old version. Show the user the listed paths and ask. There is no CLI flag to override this; only the desktop app can confirm and proceed, because only a person can say those files are expendable. Every path is in the library directory, hence the `library: ` prefix.

Note what this does *not* cover: a library file the user edited that the new version also ships is reported as surviving, because its path survives — the update overwrites their edits silently. Warn anyone keeping local modifications inside a library skill.

**Agents' copies (copy mode) are only refreshed while nobody has edited them.** An edited one stays on its old version, the library is updated all the same, and the report names the folder:

```jsonc
{ "name": "ppt-master", "refreshed": true,
  "kept_copies": ["/Users/me/.claude/skills/ppt-master"] }
```

`kept_copies` is omitted when empty, and `skills set-source` reports it too. Tell the user that agent still has the old version with their edits. To move it to the new one, they copy out what they want to keep, then you `undeploy --force` and deploy again. A copy deleted by hand is not brought back by an update.

## Remove

```bash
# Always preview first when removing more than one
"$SM" skills remove <skill> --dry-run

# --yes is required for the actual delete; --json mode does NOT auto-confirm
"$SM" skills remove <skill> --yes
```

Remove deletes the central-library copy, all synced targets across agents, and the DB row. It's not reversible without re-installing. An agent's copy that was edited stays in the agent's folder, and the report lists it in `kept_copies` (omitted when empty).

## Deploy / Undeploy

```bash
"$SM" skills deploy <skill> --agent claude_code
"$SM" skills undeploy <skill> --agent codex
"$SM" skills deploy <skill-a> <skill-b> --agent codex --dry-run
"$SM" skills deploy <skill> --agent claude_code --agent codex
"$SM" --json skills status <skill>
```

These commands change real managed deployments without deleting the central-library copy or changing preset membership. `skills enable/disable` are deprecated compatibility commands and do not change deployment; never use them.

`skills deploy` and `skills undeploy` always require at least one explicit `--agent`, whether the command names one skill or several. `skills status` also reports target rows left by a custom agent that is no longer registered, so stale deployments stay visible and can be cleaned with an explicit undeploy while the row exists.

In copy mode, a deploy never overwrites a copy that was edited in the agent's folder. It counts as already deployed, the rest of the batch goes ahead, and `skills deploy` / `presets deploy` list its path in `preserved` (omitted when empty). It may still be an old version: tell the user, and only if they want the library's version, let them copy out what they want to keep, then `undeploy --force` and deploy again. `skills sync` leaves such copies too, without listing them.

`skills undeploy` and `presets undeploy` remove a copy only while nobody has edited it: it matches the library, or it is still the version that was deployed. Otherwise the whole command, `--dry-run` included, is refused with `TARGET_CONFLICT` and nothing changes (see the reasons table above). The legacy `presets apply` / `presets deactivate` do not refuse: while removing the old preset's skills they leave such a copy in the agent folder and drop its record. The deploy step of `presets apply` can still stop on that folder afterwards with `TARGET_CONFLICT`, because its record is gone.

Some agents read the same folder: Cline and Warp both use `~/.agents/skills`, and Codex, GitHub Copilot, Pi and others read it besides their own. A skill can only be taken from all of them, so an undeploy with `--agent` that leaves one out is refused with `TARGET_CONFLICT`, `--dry-run` included, and names the others. Ask the user, then rerun with `--shared`: the skill goes from that folder, and what those agents have in their own folders stays. `agents` in the report includes the others whose record went with it. `presets undeploy` without `--agent` removes the preset everywhere and does not ask.

## Legacy sync

`skills sync` deploys a preset's skills to every enabled agent and only adds: it removes no other skills (unlike the old preset switch) and does not change the legacy active preset. When an agent's folder has changed, it moves that skill's deployment to the new folder: the old link is removed and an old copy is moved aside into the library's kept copies, unless another agent still uses it. Prefer `presets deploy`.

```bash
# Deploy the legacy active preset to all enabled agents
"$SM" skills sync

# Preview the target list — safe, no writes
"$SM" skills sync --dry-run

# Deploy another preset as well (the active preset is not switched)
"$SM" skills sync --preset "Web Dev"

# Only sync to a single agent (useful when one agent's directory got out of sync)
"$SM" skills sync --tool claude_code
```

## Adopt skills installed elsewhere

When skills already live in an agent's directory (e.g. installed via `npx skills add` or manual `git clone`) but aren't in the central library, pull them in:

```bash
# Dry-run scan first — lists candidates without writing
"$SM" skills adopt ~/.claude/skills --dry-run

# Adopt everything found — each becomes source_type=local (can't auto-update from git)
"$SM" skills adopt ~/.claude/skills

# Adopt a single skill and pin it to a git source so `update` works later
"$SM" skills adopt ~/.claude/skills/react-best-practices \
  --git-url https://github.com/vercel-labs/agent-skills/tree/main/react-best-practices

# Or pass --git-subpath explicitly when the URL is just the repo root
"$SM" skills adopt ~/.claude/skills/react-best-practices \
  --git-url https://github.com/vercel-labs/agent-skills \
  --git-subpath react-best-practices

# Skill lives at the repo root? Pass an empty subpath
"$SM" skills adopt ~/.claude/skills/my-skill \
  --git-url https://github.com/me/my-skill --git-subpath ""
```

`adopt` auto-excludes anything already in the DB or already a sync target, so it's safe to re-run. `--git-url` requires either a URL with a subpath (`/tree/branch/path`) or an explicit `--git-subpath` — without that, future `update` would re-clone the wrong directory, so the CLI refuses to guess.

`--git-url` only applies at the moment of adoption, while the directory is still unmanaged. Once a skill is in the library, use `set-source` below.

## Re-point a skill at a git source

```bash
# Preview: resolves the source and reports whether content differs. It clones to
# a temp dir, but writes nothing to the library or the DB.
"$SM" --json skills set-source <skill> --git-url you/skills --subpath my-skill --dry-run

# A GitHub /tree/ URL carries the branch and subpath already
"$SM" skills set-source <skill> --git-url https://github.com/you/skills/tree/main/my-skill
```

This is how a `local` skill becomes git-backed so `update` works, and how a
skill pointed at the wrong repo gets corrected. It updates the row **in place**,
so the skill id survives and the tags, preset membership and per-agent
deployments keyed to it all stay intact.

- The flag is `--subpath` here, not `--git-subpath` — that one belongs to `adopt`. Pass `--subpath ""` when the skill is at the repo root, which must itself hold a `SKILL.md`.
- `--branch` overrides a branch encoded in the URL.
- The report carries `content_changed` — a single boolean, **not** a file list. It compares the new source against the hash currently recorded for the library copy, not a fresh hash of the directory on disk, so edits made inside the central copy afterwards do not register as a difference. When it is `false` the library copy is left untouched and those edits survive; copy-mode deployments nobody edited are re-synced either way.

**`--force` is destructive, and nothing stands between it and the user's files.**
A content difference is refused without it. With it, the whole skill directory is
replaced — staged, swapped in, and the old copy deleted — so anything in the
library copy that the new source does not ship is gone. Unlike `skills update`,
this path has **no** `held_back_removals` check: nothing is withheld, and nothing
asks. `--dry-run` cannot tell you which files are at stake, only that something
differs. Never pass `--force` on the user's behalf — report `content_changed:
true`, say that proceeding overwrites the library copy wholesale, and let them
decide.

## Tag

```bash
"$SM" skills tag add <skill> web frontend
"$SM" skills tag remove <skill> frontend
"$SM" skills tag set <skill> web frontend
"$SM" skills tag rename frontend web
"$SM" skills tag delete obsolete --dry-run
"$SM" skills tag delete obsolete --yes
"$SM" skills tag list <skill>   # tags on one skill
"$SM" skills tag list           # all distinct tags
```

## Note

The user's own one-line note on a skill ("what is this for"). It stays on this
device: it is not written into `SKILL.md` or the Git backup, and upstream
updates never touch it. `skills show` includes it as `note`.

```bash
"$SM" --json skills note <skill>                       # read
"$SM" --json skills note <skill> "for PDF forms" --dry-run
"$SM" --json skills note <skill> "for PDF forms"       # set
"$SM" --json skills note <skill> ""                    # clear
```

The report is `{skill_id, name, note, changed, dry_run}`. Write a note only
when the user asks for one; do not overwrite an existing note without saying so.

Useful organization queries:

```bash
"$SM" --json skills list --untagged
"$SM" --json skills list --no-preset
"$SM" --json skills list --tag frontend
"$SM" --json skills list --preset "Web Dev"
"$SM" --json skills list --deployed-to codex
```

## Presets

```bash
"$SM" presets list
"$SM" presets current
"$SM" presets show "Web Dev"
"$SM" presets create "Web Dev" --description "Frontend work"
"$SM" presets update "Web Dev" --name "Frontend"
"$SM" presets delete "Old" --dry-run
"$SM" presets delete "Old" --yes

"$SM" presets add-skill <preset> <skill>...
"$SM" presets remove-skill <preset> <skill>...

"$SM" presets deploy <preset>                  # all enabled coding agents
"$SM" presets deploy <preset> --agent codex
"$SM" presets undeploy <preset> --agent claude_code
"$SM" presets undeploy <preset>                # every agent with target rows for this preset
"$SM" --json presets status <preset>
```

`deploy/undeploy` are additive and match the app's Preset pills. Explicit `presets apply/deactivate` commands remain for the legacy exclusive active-preset model; do not use them for normal "turn this preset on/off" requests. `presets deactivate` of the active preset leaves no preset active (it no longer switches to another one); of any other preset, it removes only the skills the active preset does not deploy.

Nothing replays a preset by itself: launching the app or the CLI, enabling an agent and restoring a backup deploy nothing from presets. Some background work still writes to folders that already have a deployment: an update refreshes copy-mode deployments (not edited ones, nor those of a disabled, removed or moved agent), and a launch converts deployments recorded in a mode an agent no longer gets.

The no-`--agent` defaults intentionally differ: deploy targets all installed, enabled coding agents; undeploy discovers the preset's actual target rows and removes them even when an agent is now disabled, uninstalled, or no longer registered. Use the no-agent undeploy for "turn this preset off everywhere."

Preset create/update/delete and add-skill/remove-skill are organization-only CLI operations. They never deploy or undeploy agent files implicitly.

## Projects

A project must be registered before any project command touches it. `<project>` is an id, the project's path (any spelling; `.` works when you are in it), or its exact name.

```bash
"$SM" --json projects list                     # registered projects; path_exists=false means the folder is gone
"$SM" projects add .                           # register the current repo (creates .claude/skills and .claude/skills-disabled)
"$SM" --json projects show .                   # agent directories (with shared_by) and the skills found in them
"$SM" --json projects show . --agent codex

"$SM" projects deploy . <skill>... --agent claude_code --dry-run
"$SM" projects deploy . <skill>... --agent claude_code
"$SM" projects deploy . --preset "Web Dev" --agent claude_code --agent codex

"$SM" projects undeploy . <skill>... --agent claude_code --dry-run
"$SM" projects undeploy . <skill>...           # every agent directory in the project

"$SM" projects import . <relative_path> --agent claude_code --dry-run
"$SM" projects import . <relative_path> --agent claude_code

"$SM" projects remove . --dry-run              # unregister only; files stay
```

- `deploy` needs at least one `--agent`, and the agent must be installed and enabled. Re-running it is safe: a target that already holds this skill reports `already_deployed` with its `sync_status`.
- Several agents can read one project directory (`.agents/skills` is read by Cline, Warp, GitLab Duo and others). Any of their keys works; `shared_by` in the output says who else sees the change, and `agent` is the key the directory is filed under. An `undeploy` with `--agent` that leaves out another installed agent reading the directory is refused and names it; rerun with `--shared` once the user agrees.
- `undeploy` only removes copies that match a library skill. A skill that exists only in the project (`sync_status: project_only`) is never removed by the CLI; tell the user to delete it in the app if they want it gone.
- `import` takes the `relative_path` that `projects show` reports. `action` is `create` (new library skill), `overwrite` or `unchanged`.
- If a project path no longer exists (`path_exists: false`), `deploy`, `undeploy` and `import` are refused. Ask the user whether it moved; do not `projects add` a new path on their behalf. `projects remove` still works to unregister it.
- Project commands cannot be combined with `--skills-root`.

## Health check

When sync misbehaves or a command errors in a confusing way:

```bash
"$SM" --json repo status   # base dir, skill / preset counts, active preset
"$SM" --json agents list  # detected agents and their target paths
"$SM" agents enable codex
"$SM" agents disable claude_code
```

`repo status` and `agents list` are read-only and are the first checks for "why isn't this skill showing up in Grok Build" questions. `agents enable` / `agents disable` only change whether the agent is offered for new deployments: enabling deploys nothing, disabling removes nothing. Changing an agent's path or removing a custom agent does not move or remove its deployments either.

To take skills away from an agent, use `skills undeploy` or `presets undeploy` (they work on a disabled agent too); to give it skills, use `skills deploy` or `presets deploy` after enabling it.

## Typical workflows

### "Find me a skill for X" / "Install a skill that does X"

1. `skills search "X" --limit 5` — show the top 1–3 hits with install counts and source.
2. If a clear winner: `skills install <install_ref>`.
3. If ambiguous: ask the user to pick.
4. Deploy it to the agent(s) the user requested with `skills deploy`.
5. `skills status <name>` to confirm the library and deployment state.

### "What skills do I have?"

```bash
"$SM" --json skills list
```

The `preset_ids`, `presets`, `deployed_to`, `tags`, and `source_type` fields are usually the most informative. The legacy `enabled` field is not deployment state. `deployed_to` (and `skills status`) is checked on disk: a deployment deleted by hand, or left in a folder the agent no longer reads, is not listed, and deploying again writes it.

### "Add skill X to this repo for Claude Code"

1. `projects show .`. If it says the project is not registered, run `projects add .` (tell the user it creates `.claude/skills`).
2. `projects deploy . X --agent claude_code --dry-run`, then the same without `--dry-run`.
3. If X is not in the library yet, install it first (`skills install`), without deploying it globally unless asked.

### "Save the skill I wrote in this repo to my library"

1. `projects show .` and find its `relative_path` and `agent`.
2. `projects import . <relative_path> --agent <agent> --dry-run`. If it is refused, report the paths (see the refusal table above).
3. Run it without `--dry-run`.

### "Pull in the skills already installed in my agent directories"

1. `skills adopt ~/.claude/skills --dry-run` (and any other agent dirs the user mentions) — show the candidate list.
2. After user confirms: `skills adopt ~/.claude/skills`.
3. For any adopted skill where the user knows the original repo, restore the update link with `skills set-source <skill> --git-url ... --subpath ...`.

### "Update everything"

```bash
"$SM" skills check --all     # see what has upstream changes
"$SM" skills update --all    # apply
```

Report which skills actually refreshed (`refreshed: true` in the JSON) vs which were already up-to-date.

## Pitfalls

- **Install succeeded but skill doesn't appear in the agent** → install defaults to library-only. Use `skills deploy <skill> --agent <key>`.
- **Preset membership changed but agent files did not** → membership is organization only. Follow with `presets deploy` or `skills deploy` when the user also asked to make it visible.
- **No active preset** (launches no longer pick one) makes `skills sync` without `--preset` and `skills install --sync` fail with "no active preset"; pass a preset explicitly, or use the additive deploy commands, which never need one.
- **Adopted skills can't be `update`d from git** → `npx skills add` and manual `git clone` don't leave source metadata, so adopt has to treat them as `local`. Re-point them with `skills set-source`. Do **not** reach for `adopt --git-url` here: adopt only ever creates new library entries, so on an already-adopted skill it refuses with `--git-url requires exactly one adoptable skill, found 0` (the `--dry-run` refuses the same way). Do **not** remove-then-reinstall either — that drops the skill id, and with it the tags, preset membership and every per-agent deployment.
- **Deployed into a project but `skills status` does not show it** → expected. Project deployments are read with `projects show`.
- **`projects ...` says "project not registered"** → run `projects add <path>` only if the user wants that folder managed.
- Use `--dry-run` before bulk remove, tag delete, preset delete, deploy, or undeploy operations, including the `projects` ones. Use `check` before `update`.
