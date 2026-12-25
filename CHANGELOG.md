# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.51.0] - 2026-12-25

### Release Overview
- Add a new skill to your agents right after installing it, and find skills faster: one row of filters that are remembered while the app runs, and a search that also finds agents.

### User-facing
- **Add to agents right after installing** — The notice after an install has a button for it. The agents you picked last time are already checked, and nothing is added until you confirm. Installed skills on the leaderboard have the same button (#814).
- **Filters take one row** — How a skill was installed and where it comes from are now in one **Filter** menu, with counts. Tags stay on one row and expand on demand. Next to the title you see how many skills are shown, and one click clears the filters (#813).
- **Search and filters are remembered** — They are still there when you come back to the page, separately for the Library and each preset, until you quit the app (#813).
- **Descriptions show two lines** — To add or edit a note, use the **⋯** menu on the card (#813).
- **⌘K / Ctrl+K also finds agents and the Backup page** — Skills whose name matches come first. A new icon next to the app's title opens it too (#815).
- **Agent and project pages label only what needs attention** — Skills that are in sync no longer say so (#815).
- **Removing a skill from an agent has its own icon** — It used to look the same as deleting files (#815).

### Developer & Governance
- The app's install commands return the ids of the installed skills. The CLI is unchanged (#814).
- The README pictures show the current interface, with demo data.

## [1.50.0] - 2026-12-25

### Release Overview
- Skill cards show which agents have a skill, an agent's page shows how much of each preset it has, and three more agents are supported.

### User-facing
- **See which agents have a skill** — A card shows only the agents that have the skill. The **+** next to them opens a list with a switch for each agent. Before, some could be hidden behind a number (#806).
- **See how much of a preset is added** — On an agent's or a project's page, each preset says whether it is added, or how much of it. Click it to add it, add the rest or remove it. Before, one click changed the agent at once (#806).
- **Presets on All Agents ask first** — They are now in an **Add Preset** menu, which names the agents it will change before it adds anything (#806).
- **Add a preset to the agents you pick** — A preset's own page has a button for it (#806).
- **Presets come before projects in the sidebar** — The buttons for a new preset and a new project are now on the group headings, folded groups stay folded, and the list fades out while there is more below (#805).
- **Three more agents** — Freebuff, thanks to @JonathanPitre (#753), CodeArts Doer, thanks to @sunianyu (#796), and Rovo CLI, thanks to @sraizada42 (#789).
- **Fixed: Escape closed too much** — Pressing it in a confirmation no longer also ends selecting several skills (#806).
- **Fixed: cards changed height while selecting** — The update label stays where it is (#804).
- **Fixed: outdated text on the Backup page** — It described GitHub sign-in and the 100 MB limit as planned. Both are already there (#804).

### Developer & Governance
- **CLI change** (the CLI is the agents' interface): in `skills list`, `skills show` and `skills status`, a skill that contains other skills lists their names in the new `children` field, and `skills list --query` also finds it by those names. Other skills have no such field. Thanks to @sunianyu (#795).
- An agent without a default project folder, such as Rovo CLI, is no longer resolved to the project's root folder (#789).

## [1.49.0] - 2026-12-24

### Release Overview
- Updating a skill from Git asks before it overwrites files you edited, a batch update shows every skill it left alone, and an agent's page shows the skills it reads from shared folders.

### User-facing
- **Your edits in the library are kept until you decide** — Updating a skill from Git used to overwrite files you had edited in the library. Such an update now waits and lists those files, so you can choose. If the installed version can no longer be downloaded, edits still cannot be detected. Thanks to @keros68 (#506, #256).
- **See every skill a batch update left alone** — When an update would delete or overwrite files, a window lists all of those skills, and you decide one by one. After an automatic update at launch, the notice has a **View** button (#802, #787).
- **Show only skills with an update** — The Library and the preset pages have a filter for it, and when you select several skills, Update is next to the selection instead of in a menu (#802, #678, #603).
- **Shared folders an agent also reads** — Some agents read more than one folder, such as `~/.agents/skills`. An agent's card and page name them, and the page lists their skills, read-only, with a filter by folder. Thanks to @Isshin-O (#698).
- **Fixed: links and folders did not open from the Linux AppImage on some desktops** — Thanks to @MagnanGG (#750, #708).
- **Fixed: double-clicking the title bar on macOS** — It zooms the window again. Thanks to @northsea4 and @GoodScholar (#800).
- **Fixed: wide gaps between Russian letters on macOS** — Thanks to @Joynik (#739).
- **Fixed: names and descriptions cut short** — A `---` inside a value in `SKILL.md` ended the header early, and files that start with a byte order mark showed no name. Thanks to @kolinabir (#791).

### Developer & Governance
- **CLI change** (the CLI is the agents' interface): `skills update` also holds back an update that would overwrite edited library files. New `held_back_changes` lists each path with its `kind`, `removed` or `overwritten`. `held_back_removals` keeps its format and now includes both (#506).
- The installed revision of a Git skill is stored in the sync metadata, so edits are still recognized after a restart and on another device (#506).
- `manage-skills` points agents to the CLI's own `--help` instead of repeating it (#780).
- The README says which features belong in Skills Manager (#801).

## [1.48.0] - 2026-12-23

### Release Overview
- Installing more skills from a repository you already use takes one click, a project can use its presets for only the agents you pick, and checking for app updates works behind a shared proxy.

### User-facing
- **Your repositories on the Git Install tab** — The tab lists the repositories you have installed from. Click one to open its import dialog: skills you don't have yet come first and are ticked, and the ones you have are marked as installed (#786, #611, #694).
- **Search and a grid in the Git import dialog** — Find a skill by name or description, and see how many are selected. Select All and Deselect All only affect the skills your search shows. Thanks to @Number2099 (#712).
- **Choose which agents a project's presets are used for** — A project's page has a new row, **Use presets for**: all agents by default, or only the ones you pick. It goes back to all agents the next time you open the project (#783, #700).
- **Cards stay where they are** — On a preset's page, using a skill's switch no longer moves its card (#782, #702).
- **Notes in the list view** — A skill with your own note shows the note in place of its description, and searching the Library also finds notes (#782, #754).
- **Full names in the sidebar** — Point at an agent, project or preset to see a name that is too long to fit (#782, #697).
- **Fixed: checking for app updates failed behind a shared proxy** — The check used a GitHub service that limits requests per network address. It now reads the release file first and uses that service only as a fallback. Thanks to @zhirogo (#760).
- **Fixed: a manual backup could be missing from the history** — If an automatic backup had already uploaded your changes, backing up by hand added no version. Now it does. Thanks to @SanzarRehman (#758, #757).
- **Fixed: OpenCode was not named when it would lose a skill** — OpenCode also reads `~/.agents/skills`, and `.agents/skills` in a project. Removing a skill from there now names OpenCode too. Thanks to @Isshin-O (#785, #698).
- **Fixed: broken image for skills published by a website** — They now show a globe (#777).
- What's new has a line at the bottom for giving the project a star on GitHub (#781).

### Developer & Governance
- **CLI changes** (the CLI is the agents' interface):
  - Every command has a description, and its `--help` explains the result fields and when it refuses (#779).
  - Refusals that `--force` or `--shared` can lift say to ask the user first. Codes, `details` and `reason` are unchanged. Without `--json`, a refusal also prints the paths its message leaves out (#779).
  - An unknown agent error lists the installed agents (#779).
  - `skills update` and `skills check` take several skills (#779).
  - `skills check` gains `--offline`: local skills are checked, remote ones are reported as `skipped` with their stored status. It cannot be combined with `--force`. Thanks to @bsbofmusic (#706, #705).
  - `skills undeploy` from the shared folder refuses without `--shared` when OpenCode is installed (#785).
  - `skills enable`, `skills disable`, `skills sync`, `presets apply` and `presets deactivate` are hidden from `--help` and still work (#779).
- The bundled `manage-skills` skill says which CLI version it describes (#778).
- Review guide: recorded how #765 got through, and to read a contributor's diff before running it (#776, #784).

## [1.47.0] - 2026-12-22

### Release Overview
- Skills Manager now writes to an agent's folder only when you ask it to, shows what is really on disk, and keeps the edits you made there. The sidebar is shorter, every preset has a page of its own, and a large library with many linked projects no longer brings the app to a standstill.

### User-facing
- **Behaviour change: nothing is deployed behind your back** — Starting the app, enabling an agent, changing its path and restoring a backup no longer deploy the active preset, and disabling an agent no longer removes its skills. After a restore, the app offers to add the library or a preset to the agents you choose; you can skip that (#761).
- **Behaviour change: clicking a preset only adds** — Clicking a preset pill adds the skills that are missing, all in one step. If something else is in the way, nothing is written and the app lists the paths. Clicking a preset that is fully installed no longer removes it: use the × next to it, which asks first (#769).
- **What you see is what is on disk** — A skill counts as deployed only when its link or copy is really in the folder the agent reads. One you deleted by hand is no longer shown as installed (#767).
- **Your edits in an agent's folder are kept** — With Sync Mode set to Copy, updating, deploying or deleting a skill no longer overwrites or removes a copy you have edited; the app tells you which ones it kept. Removing the skill from that agent asks before deleting the copy. If an agent's or a project's skills folder is a link to the library, removing a skill there no longer deletes it from the library (#759, #768).
- **Asks before taking a skill from other agents** — Some agents read the same folder: Codex also reads `~/.agents/skills`, for example, where Cline and Warp keep theirs. Removing a skill from such a folder now names the other agents and asks first (#772).
- **New skills in a repository are pointed out** — When a repository you installed from has gained skills, the Library names them after an update check. Choose the ones you want or dismiss the notice; nothing is installed by itself (#771, #349).
- **A shorter sidebar** — The Dashboard is gone, and the app opens the workspace you used last. Lobster agents are in the All Agents overview, with a switch between the two kinds. Backup opens from Settings and from the Library toolbar (#773).
- **Every preset has its own page** — Choose a preset's skills on its page. The Library no longer carries the switches of whichever preset you looked at last; each card shows the presets a skill is in and whether it is deployed (#774).
- **No more standstill with a large library** — Updating one skill used to rewrite the records of all of them, and each write started two more scans of every project, until twenty ran at once. Unchanged records are no longer written, and scans no longer overlap. Thanks to @FurmaPanda for a very thorough report (#775, #765).

### Developer & Governance
- **CLI changes** (the CLI is the agents' interface). The bundled `manage-skills` skill describes all of them:
  - `skills undeploy` and `presets undeploy` refuse a copy that was edited, with `TARGET_CONFLICT`, and change nothing. New `--force` deletes it anyway (#759).
  - `skills undeploy`, `presets undeploy` and `projects undeploy` with `--agent` refuse when another installed agent reads the same folder, and name it. New `--shared` removes the skill for all of them (#770).
  - `skills check` gains `new_in_repo`: skills the repository has gained, omitted when empty (#771).
  - `skills update`, `skills set-source` and `skills remove` gain `kept_copies`; `skills deploy` and `presets deploy` list edited copies in `preserved`. `held_back_removals` now covers library files only (#768).
  - `deployed_to` and `skills status` no longer list a deployment that is not on disk where the agent reads it (#767).
  - `agents enable` and `agents disable` only change availability. `skills sync --preset` no longer changes the active preset, and `presets deactivate` no longer switches to another one. `install --sync-preset` deploys whether or not that preset is active, and reports `not_deployed_to` (#761).
  - `skills deploy` and `presets deploy` report writes that failed, even when an earlier deployment left a record (#769).
- Presets, agents and the library keep their own load errors, so one that loads no longer hides that another failed (#773).
- Sync metadata files are written only when their content changes, which also spares the Git backup needless work (#775).
- README screenshots show the new interface.

## [1.46.0] - 2026-12-17

### Release Overview
- Your own notes on skills, a two-column skill detail sheet with a Files tab, and a "What's new" dialog after each update; plus fixes for backups shared with Windows, Antigravity deployments, large source diffs and the Linux AppImage. macOS builds are now signed by a new Apple Developer account. 1.45.0 was never published; its changes are part of this release.

### User-facing
- **macOS: allow keychain access once more after updating** — This release is signed with a new Apple Developer account. The first time the app reads your Git backup token after updating, macOS asks again for access to the keychain item. Choose **Always Allow** and it will not ask again. Downloads still open without any security workaround.
- **See what's new after an update** — The first time you open the app after updating, a "What's new" dialog lists what changed for you in that release. If you skipped several releases, it covers each of them, up to five. It appears once per update; **What's new** in Settings, next to the version, opens it again at any time. The notes ship with the app, so the dialog works offline (#669).
- **Notes on skills** — Add a one-line note of your own to any skill in the Library, under its description, from the card or the detail sheet: what it is for, why you installed it. Notes stay on this device. They are not written into SKILL.md or the Git backup, and updates never touch them. Thanks to @lsy23 (#736, #265, #709).
- **A new skill detail sheet** — The detail sheet now has two columns: the document, with Local / Diff / Source / Files tabs, and a side column with presets, agents, the projects the skill is in, and its source (revision, last check, a Check button, and the library path with copy and reveal). The new **Files** tab lists every file in the skill and opens it; relative links inside a document open in place. The status badge, the Update pill, the `⋯` menu and tags are in the header. Project and workspace sheets use the same layout (#687).
- **Behaviour change: the switch on a "pending sync" agent** — On the active preset, an agent row marked "pending sync" now has its switch turn that agent off, and the **Pending sync** pill deploys. In 1.44.0 the switch deployed (#687).
- **Opening a git skill no longer goes online** — The source document and the diff load only when you open their tab (#687).
- **Cursor is now shown as Grok Build** — Cursor was renamed Grok Build on 2026-11-30, and the `grok` terminal agent is now listed as **Grok Build CLI**. Only the names change: the same folders are used and nothing needs redoing (#747, #742).
- **Pick an icon for a custom agent** — Custom agents get an icon picker in Settings, and the icon is used wherever the agent appears. Thanks to @Carlo1911 (#444).
- **Antigravity sees the skills you deploy** — On Windows without Developer Mode, Antigravity skipped the directory junctions used in place of links; in a project's `.agents/skills` it ignores links on every platform. Antigravity now gets copies in both places, whatever the Sync Mode. Existing global links on Windows are converted at the next launch; for project links, undeploy and deploy again (#691, #653).
- **Antigravity installed as CLI only is detected** — A machine with just the `agy` CLI used to show Antigravity as not installed. Thanks to @keros68 (#726).
- **Changing Sync Mode converts existing deployments** — Switching from Symlink to Copy now turns the skills already deployed to agents into copies; it used to affect only new deployments. Switching from Copy to Symlink leaves existing copies alone. Project deployments are not converted yet. Thanks to @zerone0x (#685, #654).
- **Skills removed upstream stop being retried** — When a skill's repository no longer contains it, the skill is marked as removed upstream instead of failing on every check. Your copy and its source are kept, automatic checks skip it, and a manual update looks again, so a skill that was moved or restored recovers. Thanks to @ZhuYichuan, whose discussion defined this (#655, #608, #671).
- **A name chosen at install survives** — A skill installed under a name of your own no longer reverts to the name in its SKILL.md after a restart or a restore (#711).
- **Huge source diffs no longer exhaust memory** — A source that added thousands of files (a `.venv`, for example) could take the window to 13 GB. The diff preview now lists at most 200 files and 2 MiB of text, opens one file at a time in a long list, and summarizes very large files. Updating still applies every change (#690, #658).
- **Updates no longer loop at startup** — With a busy file watcher, the startup check-and-update round could rerun every half minute for hours, stacking notifications until the window went white. It now runs once per launch, and a repeated notification replaces the previous one.
- **Git backups shared with Windows** — Syncing no longer aborts on changes that are only line endings, which Git for Windows produces by default; neither does the automatic backup round. Thanks to @adham-2002 (#681, #688). Windows now records a skill's path inside its repository with `/`, and the one-time rewrite of older records does not conflict with an edit made on another device. Thanks to @JonathanPitre (#720, #745).
- **Library filters** — When grouped sources are collapsed or a filter hides selected skills, the toolbar and the delete confirmation say how many selected skills are not shown. A long tag row folds to two rows. The add-skills drawer can filter by Source, like the Library. Skills installed from a website show the channel **Website**. Thanks to @ZhuYichuan (#606, #607, #670).
- **Keyboard and screen readers** — A skill card's Update and More buttons are reachable on their own; the drag handle owns sorting and shows on focus (#609).
- **Linux AppImage** — Built with a newer Tauri bundler, which fixes the gray window on recent Mesa (`EGL_BAD_PARAMETER`) and makes the AppImage's `.DirIcon` link relative. Please tell us in #638 if the window is still gray (#748, #638, #573).
- The command palette's label and the "No content changes" notice are now translated (#749).

### Developer & Governance
- **CLI changes** (the CLI is the agents' interface):
  - New `skills note <skill> [text] [--dry-run]`: omit the text to read, pass `""` to clear. It reports `{skill_id, name, note, changed, dry_run}`; the note is one line, trimmed, with line breaks turned into spaces. `skills show` gains a `note` field (#736).
  - `skills install` refuses a source that is not exactly one skill, with `MULTIPLE_SKILLS_FOUND` (candidates in `details.candidates`) or `SKILL_NOT_FOUND` (#684).
  - A failed `skills update` exits non-zero, and reports gain a `skipped` field; `--all` passes over website skills. `remove --dry-run` and `adopt --git-url --dry-run` fail where the real run would (#684).
  - An update whose skill was removed upstream reports `update_status: "source_gone"` with `refreshed: false` and `error: null` instead of failing (#655).
  - `skills deploy` and `presets deploy` treat a deployment left outside the agent's current skills folder as drifted: it counts in `changed_pairs` and the audit, and the old copy is listed in a new `preserved` field instead of being deleted. `presets deploy` also checks the recorded sync mode (#746, #718).
  - `skills deploy` counts and audits pairs whose recorded mode the current Sync Mode no longer allows, dry run included (#685).
  - The CLI's `git` backup commands follow the app's steps: credentials go to the keychain, never `.git/config` (#684).
- Creating or deleting a preset in the app no longer undeploys skills (#684).
- Security: a skills.sh id must be a single, portable directory name; one like `../../x` is rejected instead of installing outside the library. Operations that replace or delete a skill's folder refuse a record pointing outside the library (#689, #422).
- Database schema v10 adds `skill_notes`. Once a library has been opened by 1.46.0, version 1.44.0 refuses to open it.
- Sync metadata stores the installed name when it differs from SKILL.md; metadata without the field still loads (#711).
- `@tauri-apps/cli` 2.10.0 → 2.13.1; the `tauri` crate and plugins are unchanged (#748).
- macOS signing and notarization use the new Apple Developer account (Team `L5SCDD4TAX`); the release workflow is unchanged.
- The "What's new" dialog reads the `CHANGELOG.md` / `CHANGELOG-zh.md` bundled at build time and shows only "Release Overview" and "User-facing". A frontend test fails when the two files list different releases or a recent release uses a non-standard section heading (#669).
## [1.44.0] - 2026-11-12

### Release Overview
- Agents can now manage project-level skills through the CLI, the skill detail sheet shows what is actually deployed instead of what a preset intends, and a rendering error no longer leaves a blank window.

### User-facing
- **Manage project skills from the CLI** — `skills-manager-cli` gains a `projects` group: `list`, `show`, `add`, `remove`, `deploy`, `undeploy` and `import`. An agent working in a repository can now register it, deploy library skills or a whole preset into it, and bring a skill written there back into the library. Every command that changes something takes `--dry-run`. The bundled `manage-skills` skill explains the commands to agents. Thanks to @vtxyer and @haringuyendev, whose pull requests this builds on (#660, #309, #486).
- **The skill detail sheet shows what is deployed** — The agent rows and "synced x / y" used to follow the preset's switch for each agent, which starts out on. A skill just added to a preset therefore showed every agent as synced while nothing was on disk. A green tick now means the skill is enabled and deployed. On the active preset, an enabled agent that has not been deployed to yet shows "pending sync", and clicking it deploys. Thanks to @akushonkamen (#662, #548, #384).
- **Agents that share a skills folder can each be deployed to** — Several agents read the same folder; Codex, GitHub Copilot and Pi all read `~/.agents/skills`, for example. With the sync mode set to Copy, deploying a skill to the second of them from its card, the detail sheet or a preset was refused, and installing into the active preset reported success without deploying to it. The second agent now takes over the copy that is already there when it matches the library. A copy you have edited is left alone and the deploy is refused, as before (#663).
- **A rendering error no longer blanks the window** — When a page failed while rendering, the whole window turned a plain colour with no way out. It now shows the error, with buttons to copy the details, export logs and reload (#659).
- **Adding the same project folder twice is refused clearly** — A project is stored under its canonical path, so a second spelling of the same folder (a trailing slash, a symlink) no longer registers a duplicate. The message names the project that already has it (#660).
- **A missing project folder is reported, not recreated** — When a registered project's folder no longer exists, adding, removing or importing a skill there says so. Adding a skill used to recreate the folder (#660).
- **The theme follows the system by default** — When you have never picked a theme, the app now follows the system's light or dark appearance; it used to open dark. This also applies after updating: on a light system you will get the light theme. A theme you chose yourself is kept (#652, #369).

### Developer & Governance
- Removing a project skill copy and importing one into the library are now checked in Rust, not only in the frontend: removal without `force` is refused unless the copy is in sync or is a link to the library copy, and an import is refused when several copies of the skill in the project differ from the library. The app passes `force` after its own confirmation dialog, so its behaviour is unchanged (#660).
- Importing a project skill into the library now takes `RepoLock`, writes sync metadata and an audit entry, and resolves and authorizes its destination under the lock (#660).
- A project deploy batch that would overwrite something that is not that skill, or send two skills to one directory, is refused as a whole with `TARGET_CONFLICT`. Any agent that reads a shared project directory can be named with `--agent`, not only the one the directory is filed under (#660).
- Outside batch deploys, a `skill_targets` row belonging to another agent only lets a deploy adopt a directory whose content matches the library; it never authorizes replacing one. Removal checks for other rows by physical directory, so a path alias through a symlink is recognized. `skills sync --dry-run` accounts for writes made earlier in the same run. Batch deploys no longer take a row for a different skill at the same path as permission (#663).
- `get_skill_tool_toggles` returns `deployed` for each agent, read from `skill_targets`; the TypeScript type requires it (#662).
- New direct dependency `dunce`, for canonical Windows paths without the verbatim prefix. It was already in the lockfile (#660).
- The Linux CI job runs `cargo test`; it used to run `cargo check` only (#661).
## [1.43.4] - 2026-11-10

### Release Overview
- Three fixes: TRAE CN project skills land in the folder TRAE CN reads, a stuck backup no longer blocks update checks indefinitely, and a skill in a folder several agents share appears once when scanning local skills.

### User-facing
- **TRAE CN project skills go where TRAE CN reads them** — In a project workspace, skills for TRAE CN were deployed to `<project>/.trae-cn/skills`, which TRAE CN does not read; only its global folder is `~/.trae-cn/skills`. They now go to `<project>/.trae/skills`, and TRAE CN shares that row with TRAE IDE, which reads the same folder. Skills that earlier versions put in `.trae-cn/skills` are left there: add them to the project again, and the old folder can be deleted. Thanks to @zhirogo (#645, #632, #247).
- **A stuck backup no longer blocks update checks indefinitely** — When the backup remote stopped answering during a background backup (for example an SSH connection that never replies), the backup kept the library locked, and every update check failed with "skills repository is busy" for as long as it stayed stuck. Git commands that reach the backup remote now give up after 300 seconds and report an error, so update checks wait at most five minutes. Your own SSH configuration is used as before. Thanks to @Carlo1911 (#585).
- **Each skill appears once when scanning local skills** — Several agents read the same folder; Codex, GitHub Copilot, Pi and others all read `~/.agents/skills`. Scan Local Skills listed a skill in that folder once for each of them, so one skill showed up with six identical locations. Each folder is now listed once, under the first agent that finds it (#646, #641).

### Developer & Governance
- Network git in the backup repository (fetch, push, pull, ls-remote, clone) now runs through a killable wait with a 300s deadline, matching the clone timeout, with `GIT_TERMINAL_PROMPT=0`, a closed stdin and an HTTP low-speed abort. No `GIT_SSH_COMMAND` is injected. The auto-backup fetch stays inside `RepoLock`, because a fetch outside it races a clone that replaces the directory, so this bounds the hang rather than removing the busy errors (#585).
- `scanner::push_discovered` skips a path that is already recorded, so the scan's `skills_found` and discovered list count each path once, under the first adapter that finds it. Later adapters no longer hash the same directory again (#646).
- The `trae_cn` adapter now has `project_relative_skills_dir = ".trae/skills"`; it used to fall back to its global `.trae-cn/skills`. Nothing is migrated (#645).
## [1.43.3] - 2026-11-03

### Release Overview
- Skills deployed to Antigravity now land in the folders Antigravity reads. A network hiccup during an update check no longer marks every skill from a repository as having an update. And a project folder that several agents share stays usable when only some of them are installed.

### User-facing
- **Antigravity finds deployed skills** — Skills Manager deployed Antigravity skills to `~/.gemini/antigravity/skills`, which current versions of Antigravity do not read. Global skills now go to `~/.gemini/config/skills`, which the Antigravity app, IDE and CLI all read, and project skills go to `<project>/.agents/skills`. At the next sync, skills already deployed to Antigravity are deployed again in the new folder. Links in the old folder are removed, and copies there move into `kept-copies/antigravity/` in the library, as with any change to an agent's folder. Thanks to @ZhuYichuan (#605), and to @zhirogo, who proposed the same paths earlier in #458 (#602, #461, #409, #217).
- **A failed comparison no longer shows as an update** — For skills installed from a folder inside a repository, the update check makes a second request that compares that folder with the installed version. When that request failed, for example over a dropped connection, every such skill from the repository showed "Update", and the badge, the notifications and auto-update all acted on it. These skills now show a failed check, keep their installed version, and are checked again next time. You can still update one from its card. Thanks to @HengYangDS (#583, #582).
- **Shared project folders stay usable** — In a project workspace, agents that read the same folder share one row; Antigravity, Cline, Warp and GitLab Duo all use `.agents/skills`, for example. The row counted as installed and enabled only when the first agent in it was. So skills could not be added there by a Warp user without Cline, by a custom agent sharing a built-in agent's folder, or by TRAE CN with its project folder set to `.trae/skills` and TRAE IDE not installed. The row is now usable while any agent that reads the folder is installed and enabled. Thanks to @GoodScholar for tracking this down in #489 (#633, #431, #632).

### Developer & Governance
- `skills-manager-cli skills check --json` reports the skills from the second item above as `error`, with the comparison's message in `last_check_error`, where it used to report `update_available`. Skills installed from a repository root, and subpath skills already at the remote head, are unchanged. No new status is introduced (#583).
- `project_agent_targets_for_record` takes "installed" and "enabled" from every adapter whose project folder matches the row, not only from the adapter whose key the row carries. `export_skill_to_project` filters on the same state. The row still carries the first adapter's key. The regression test reads that key instead of naming it, because #605 changed which adapter comes first (#633, #634).
## [1.43.2] - 2026-11-01

### Release Overview
- Opening a skill no longer blanks the window on older macOS, launches and CLI commands stop re-reading every skill's files, and the skill preview hides metadata headers written with Windows line endings.

### User-facing
- **Opening a skill no longer turns the window black on older macOS** — On WebKit before Safari 16.4 (for example macOS Monterey without the latest Safari), showing a skill's SKILL.md hit a regular-expression feature that engine does not support, and the whole window went blank until the app was quit. Those systems now show the skill as plain Markdown: tables, checklists and strikethrough appear as text (#627, #613).
- **Faster launches and CLI commands with large skills** — Every launch, and every `skills-manager-cli` command, re-read every file of every skill to see whether it had changed; one skill with 13,000 files made that about 90 seconds on Windows. A skill is now read again only when its files' names, sizes or modification times change. The first launch after updating still reads everything once (#628, #623).
- **Skill preview hides Windows-style metadata headers** — The metadata header of a SKILL.md saved with Windows line endings, or one that ends the file, showed up in the preview, and an empty header hid the instructions up to the next `---` line. Thanks to @Jiandong7 (#620).

### Developer & Governance
- Database schema v9 adds `skill_content_stamps`, a local cache of each skill's file fingerprint and the hash it was recorded with. A fingerprint is stored only when every file was read and none changed during the read, and is ignored once the skill's recorded hash changes. Accepted limit: a rewrite that keeps both the size and the modification time reads as unchanged; the inode change time still catches it on macOS and Linux, not on Windows. As with earlier schema changes, an older version refuses a database this one has upgraded (#628).
- `SkillMarkdown` probes regex lookbehind once at load. Vite 7 targets safari16, so esbuild turns remark-gfm's lookbehind literal into a runtime `new RegExp` that only fails when a document renders (#627).
## [1.43.1] - 2026-10-27

### Release Overview
- Copies you edited in an agent's folder are no longer overwritten by routine syncs while the library is unchanged, and the CLI's `skills check` now checks skills installed from a local folder.

### User-facing
- **Edited copies stay put while the library is unchanged** — For skills deployed as copies, applying a preset from the PresetBar, adding skills from the Add Skills sheet, batch deploys, the sync after an install, and an update or reimport that changed nothing all copied the skill again, which threw away edits made in the agent's folder. These now leave the copy alone while the library's content is the same as when it was deployed, as the startup sync already did. When the library does change, the copy is still replaced, as before. Such a copy switches to a link at the next content change, or when you undeploy and deploy the skill again (#598).
- **`skills-manager-cli skills check` checks local skills** — It skipped skills installed from a local folder or imported, and reported them with `skipped: true`. It now compares them with their source folder, as the app does, and reports `up_to_date`, `update_available` or `source_missing`. Local checks always run; the update-check cache is only for Git sources. Skills from websites are still skipped (#597, #590).

### Developer & Governance
- The startup sync's check for whether a deployed copy is still current is now one function, `recorded_target_is_current`, and all five sync paths call it. Only the calling agent's own record counts, so agents sharing one skills folder (amp and replit, cline and warp) behave as before. When a file or a foreign link sits where the copy should be, the startup sync now reports the refusal instead of skipping it silently (#598).
- `skills/manage-skills` now explains what `check` compares for a local skill and what `update_available` and `source_missing` mean (#597).
## [1.43.0] - 2026-10-21

### Release Overview
- My Skills can filter and group skills by where they came from, and MiniMax Code and the overseas edition of WorkBuddy are now supported. Skills uploaded from the Global Workspace no longer vanish at the next launch, copies with your edits survive an agent's skills folder moving, and Settings refuses a central repository folder the next launch could not move to.

### User-facing
- **Filter and group My Skills by source** — A source picker shows only the skills from one source, and a grouping toggle puts each source under one header with its skill count. One repository counts as one source whether it was added by SSH, HTTPS, `owner/repo` or skills.sh; site skills group by domain. Sources with more than one skill start collapsed, and a search opens every group. Dragging is off while grouping is on. Thanks to @ZhuYichuan (#589, #530).
- **MiniMax Code** is a built-in agent: user skills go to `~/.minimax/skills`, project skills to `<repo>/.minimax/skills`. Thanks to @ZhuYichuan (#592).
- **WorkBuddy AI (overseas edition)** — The overseas edition of WorkBuddy reads skills from `~/.workbuddy-ai/skills`, so skills deployed to WorkBuddy never loaded there. It is now its own agent, WorkBuddy AI; the domestic edition keeps `~/.workbuddy/skills`. Thanks to @huaqian0226 (#588, #587, #468).
- **Skills uploaded from the Global Workspace stay in the library** — After an upload, the next launch of the app or the CLI could drop the skill and its deployments from the library, while its files stayed on disk. Uploads now save everything the library needs. Records already lost are not brought back. Thanks to @drkraft (#586).
- **Edited copies survive an agent's skills folder moving** — When an agent's skills folder moved, either in Settings or because an update changed its default path, copies deployed at the old path were deleted together with any edits made in them. They are now moved into `kept-copies/<agent>/` inside the library. Links at the old path are still removed. Undeploying, disabling an agent, or switching to a preset without the skill still removes the copy (#595, #593).
- **Settings refuses a central repository folder it cannot move to** — A new library location takes effect at the next launch, and that launch refused a folder that was not empty or that sat inside the current library. It did so silently, so the setting looked like it did nothing (#509, #541). Settings now refuses such a folder when you save, with a message instead of `[object Object]`. The migration warning appears under the path, and the hints say to quit the app completely, including from the tray (#596).
- **Clearer error when a source no longer has a skill** — Installing a skill missing from the fetched repository showed a temporary folder path. The message now names the skill and asks you to check the source and its subfolder (#594).
- **Windows: install with Scoop** — `scoop bucket add extras`, then `scoop install extras/skills-manager`. Thanks to @12dxc for adding it to Scoop Extras (#591).

### Developer & Governance
- Frontend component tests: Vitest with jsdom, an `npm test` script, and tests for PresetBar. The Frontend CI job runs them. Thanks to @huoguojun123 (#570).
- `REVIEW.md` sets how deep a review goes from what a change touches, and lists the failure classes that keep recurring in this repository.
- "Inside the current library" now resolves links, both when saving the path and in the startup migration. Before, a target reached through a link into the library passed, and the startup migration then tried to copy the library into itself (#596).
- `sync_skill_to_active_scenario` now leaves alone a path that another tool has a live deployment at, as `sync_desired_targets` already did (#595).
## [1.42.2] - 2026-10-18

### Release Overview
- Two fixes for Linux and Windows: backups and Git installs work again in the Linux AppImage, and Windows and Linux no longer show an empty strip at the top of the window.

### User-facing
- **Linux AppImage: backups and Git installs work again** — In the AppImage, Back Up Now and installing or updating skills from Git could fail with a Git HTTPS helper / libcurl symbol lookup error. The system `git` was loading libraries bundled inside the AppImage. Git now runs with the system's own libraries. Thanks to @JonathanPitre (#539, #536).
- **Windows and Linux: no empty strip at the top of the window** — A 28px band reserved for the macOS window buttons also appeared on Windows and Linux, just below the native title bar. It now appears only on macOS. Thanks to @YageGeng (#547).

### Developer & Governance
- The two identical `git_command()` helpers in `git_fetcher.rs` and `git_backup.rs` are now one, in `core/git_command.rs`. On Linux, when `APPDIR` is set, Git child processes no longer inherit `LD_LIBRARY_PATH`; the app's own environment is unchanged. The new regression test runs only on Linux, and the Linux CI job only runs `cargo check`.
## [1.42.1] - 2026-10-17

### Release Overview
- Fixes for skills that came back after being removed from a preset, preset changes that did not reach other devices, monorepo skills that always showed an update, and workspace folders deleted by a single click. The market now shows the real error, and local, Windows and Linux installs get smaller fixes.

### User-facing
- **Removing a skill from a workspace asks first** — In a library skill's Project Workspaces block, clicking the green "Added" chip deleted the skill's folder from the workspace at once. The folder did not go to the Trash, and in a linked workspace it is the folder the agent reads. The chip now asks first. On a project page, turning an agent off for a skill, or turning a preset off, also asks when a workspace copy differs from the library (#542).
- **Skills removed from the active preset stay removed** — Removing a skill that belongs to the active preset came back at the next launch. This happened whether you removed it on an agent page, from the tray, or with `skills-manager-cli presets undeploy` / `skills undeploy`. The removal is now kept, and deploying the skill again brings it back (#549).
- **Removing the last preset member syncs to your other devices** — When you removed the last skill from your presets, other devices kept the old membership. They could even back it up again, so the removed skill came back everywhere. Removals now sync (#553).
- **Monorepo skills no longer always show an update** — A skill installed from a subfolder of a repository was flagged "update available" after any commit anywhere in that repository. Now only changes to its own folder count (#561, #507).
- **Remove a partially added preset** — When only some of a preset's skills are in a workspace, a × next to the preset removes them. Thanks to @huoguojun123 (#571).
- **The market shows the real error** — When skills.sh could not be reached, the market said `[object Object]`. It now shows the cause, such as a timeout or a DNS failure (#529).
- **Uploading a local-only skill whose folder links back into the library works** — It failed with "infinite recursion". Thanks to @shuaiyafei (#565, #560).
- **Windows: installing a local skill** now shows the skill's name, not its full path, in the confirmation. Thanks to @shuaiyafei (#558, #512).
- **Linux: the tray icon no longer turns into another Tauri app's icon** while both are running. Thanks to @jubeater (#564, #563).

### Developer & Governance
- Settings reads the app version at runtime with `getVersion()`. The locale files hold a `{{version}}` template, and `release:prepare` no longer rewrites them. Thanks to @shuaiyafei (#557, #511).
- Sync metadata counts a preset snapshot as complete when `schema.json` and `scenarios/` exist. A missing `scenario-skills/` now means zero memberships, because Git drops the empty directory.
- Per-agent preset toggles changed outside the skill detail panel are written to that member's metadata file under the repo lock. Before, they were stored only in the database, and the next reindex overwrote them. `apply_skills_to_tools` now writes these toggles for active-preset skills before it adds or removes anything.
- The update check for subfolder skills fetches only trees and commits (`--filter=blob:none --depth=1`) into a throwaway bare repository. It compares the subfolder's tree and every ancestor `.gitattributes` with libgit2. Any failure still reports an update.
- When the central destination of a local install is a real directory, the install returns early; a symlink there is still copied into the library.
## [1.42.0] - 2026-10-14

### Release Overview
- Spanish and Korean join the interface languages and Traditional Chinese is now fully translated; search treats `-`, `_` and spaces alike; on macOS, clicking the Dock icon brings the window back; colours, sizes and corners are more consistent, and easier to read in light mode.

### User-facing
- **Spanish and Korean** — Choose Español or 한국어 under Settings → Language. On first launch, a Spanish or Korean system language selects it automatically. With five languages, the setting is now a drop-down. Thanks to @Carlo1911 (#476) and @siakun (#355).
- **Traditional Chinese is complete** — 72 strings that still appeared in Simplified Chinese are now translated, including close behaviour, the tray icon, proxy settings, the source diff and batch tag editing.
- **Search treats `-`, `_` and spaces alike** — "wrap up" finds `wrap-up` in the Library, agent workspaces, projects, the command palette and Add Skills. The Library also searches each skill's folder name. Thanks to @shuaiyafei (#543, #510).
- **macOS: clicking the Dock icon brings the window back** after it was closed to the tray or minimized. Thanks to @sean0407 (#538, #526).
- **Easier to read in light mode** — Preset icons, status icons and several success, warning and delete labels used shades meant for dark backgrounds and nearly vanished on light ones. Font sizes and corner radii across the app now follow one scale (#544, #545, #551).

### Developer & Governance
- `npm run lint` runs two new checks. `scripts/check-ui-spec.mjs` rejects corner radii and font sizes off the scale, colour literals in class names, and palette text colours readable in only one theme. `scripts/check-i18n.mjs` requires `zh.json` to match `en.json` key for key; other locales may lag, since missing keys fall back to English, but must not keep keys `en.json` dropped or use other placeholders.
- `release:prepare` updates the version string in every `src/i18n/*.json`, so a new locale needs no script change. The Prepare Release workflow now commits every file the script writes; before, it staged only five of them.
- All skill searches share `src/lib/skillSearch.ts`.
- The `RunEvent::Reopen` handler is macOS-only, so Windows and Linux builds no longer warn about its unused arguments (#552).
## [1.41.0] - 2026-10-11

### Release Overview
- Skills that websites publish themselves, including Feishu/Lark's official skills, now install from the market; restoring a backup no longer loses local skills; plus Escape to close details, a remembered view and window size, and a folder shortcut on project pages.

### User-facing
- **Install skills that websites publish themselves** — skills.sh also lists skills hosted on a company's own site rather than on GitHub, such as Feishu/Lark's official `lark-*` skills. Installing them failed because the app looked for a GitHub repository that does not exist. They now install from the market, from a pasted `skills.sh/site/…` link, or with `skills-manager-cli skills install`, and `skills search` prints a ref you can install as-is. Downloads use HTTPS only and are checked for size, paths and checksums. These skills are snapshots: they are not checked for updates, and reinstalling fetches the current version. Thanks to @samuelbushi (#382, #381).
- **Restoring a backup no longer loses local skills** — Cloning a remote backup onto a library that already had skills silently replaced a local skill that shared its name with a different remote copy, and re-cloning deleted commits that were never pushed. A clone now stops and puts everything back when same-named skills differ, and offers to save your local versions to a `skills-local-copies-…` folder next to the library before continuing. Re-clone keeps the old history unless all of it is in the remote (#531, #532).
- **Escape closes the skill detail panel**, unless a dialog or the command palette is on top. Thanks to @GoodScholar (#494, #453).
- **The grid/list choice is remembered** across the Library, agent workspaces and projects, and after a restart; grid stays the default. Thanks to @GoodScholar (#493, #442).
- **The window reopens where you left it** — its position and size are restored at launch. If it was on a monitor that is no longer connected, the system places it instead. Thanks to @yinfall (#404).
- **Show a project's folder in the file manager** by clicking the folder icon next to the project's name. Thanks to @ZhuYichuan (#473).
- **Git installs accept `owner/repo.git` and `ssh://` addresses** — they were rewritten into addresses that do not exist (`….git.git`, `github.com/ssh://…`). Thanks to @crmmc (#517, #516).

### Developer & Governance
- New `core/well_known.rs` reads a site's `/.well-known/agent-skills/` or `/.well-known/skills/` index (v1 file lists and v2 archives with a digest). Website skills are recorded as source type `well-known`, keyed by their canonical `skills.sh/site/<domain>/<skill>` URL. The install-target rule they share with skills.sh installs now also refuses a folder that exists on disk without a record.
- `core/file_manager.rs` gathers the tray, Settings and log-export file-manager calls; its arguments stay `OsString`, so paths that are not valid UTF-8 pass through unchanged (#537).
- `tauri-plugin-window-state` is added; the main window starts hidden and is shown once its saved state is restored.
- New `frontend.yml` CI runs lint and the production build whenever frontend sources, config or the lockfile change.
## [1.40.3] - 2026-10-02

### Release Overview
- Fixes for backups that could never sync, an app that quit at launch, and a CLI bridge that never installed on Windows; presets get editable descriptions, and the CLI can register custom agents.

### User-facing
- **Backup and sync work when git uses its newer "reftable" format** — If your git is set to create reftable repositories, the skills library was created in that format, which Skills Manager cannot read: every sync failed and the repository looked broken (`HEAD` pointing at `refs/heads/.invalid`). New libraries now always use the classic format. An existing reftable library gets a clear message with the command to convert it (Git 2.48+), and automatic backup reports it instead of stopping silently (#504).
- **The app no longer quits at launch when its sync metadata is empty** — If the metadata in the library listed no skills while skill folders existed, every launch stopped before showing a window (silently on Windows). When the app's database still accounts for every skill folder, the metadata is now rebuilt from it and the app starts normally (#421).
- **Windows: the CLI bridge installs again** — Copying the bundled `skills-manager-cli.exe` into place failed on every launch with "the file is being used by another process", because Windows briefly keeps a just-run program locked. The app now waits that out (#487).
- **Presets have an editable description** — "Rename" is now "Edit": you can set or clear a preset's description, shown when hovering the preset in the sidebar and preset bar (#498).
- **`skills-manager-cli agents add-custom`** — Register a custom agent from the command line. The README has a new section on running the CLI inside WSL to manage agents installed there (#501).

### Developer & Governance
- Sync metadata's "no skills listed" refusal is a typed error (`EmptySkillMetadata`), so startup can recover from that case alone; the reindex after a backup sync still fails hard.
- `add_custom_tool_internal` is shared by the GUI command and the CLI.
## [1.40.2] - 2026-09-30

### Release Overview
- A batch of small fixes: preset switching, dark-mode diffs, collapsed agent icons, and a false "update available" after installing a skill's dependencies.

### User-facing
- **Choosing a preset while a skill's details are open now works** — The detail panel stayed on top, so the click looked like it did nothing until a reload. Thanks to @GoodScholar (#491, #485).
- **Dark mode: the diff view is readable** — Changed lines kept their light red/green backgrounds under near-white text. Thanks to @GoodScholar (#492, #488).
- **Agents hidden behind `+N` can be toggled** — Clicking `+N` opened the skill's details instead; it now expands the row so every agent can be installed or removed. Thanks to @GoodScholar (#490, #441).
- **Installing dependencies no longer shows as an update** — Running `npm install` or creating a Python venv in a locally imported skill's source made the update check offer an update. `node_modules`, `.venv` and `venv` are now looked past by that check (#502).
- **Windows: agent paths display with one separator style** — Paths read like `~\.workbuddy/skills`; display only, the folders were always correct (#495).

### Developer & Governance
- The dependency-folder skip is confined to the update check's tiebreaker. The content hash itself is unchanged, because repairs that replace a folder when hashes match would otherwise delete a locally installed `node_modules`.
- The two copies of `compactHomePath` were merged into `src/utils.ts`.
## [1.40.1] - 2026-09-26

### Release Overview
- Changing the central repository path now actually takes effect, and several ways a sync could delete or misplace a skill directory are closed.

### User-facing
- **Changing the central repository path now takes effect** — Saving a new path switched the running app to it immediately while its database stayed at the old location, so the first thing written afterwards (a lock file, an install) landed in the new folder. The move at the next launch only accepts an empty folder, so it refused on every launch from then on, and Settings kept showing the old path. The running app now stays on the current library until you restart; Settings shows where it will move. If you are already stuck, restarting is enough in most cases: leftovers the app recreates by itself (the lock file, empty folders, OS metadata) no longer block the move — anything else still does, and nothing is removed then. After a move, skill links in agent and project folders are pointed at the new location, and a move across drives keeps the old copy renamed to `<name>.moved-<time>` instead of leaving it in place. Thanks to @ZhuYichuan, whose diagnosis in #472 this builds on (#449, #469, #393).
- **A folder you put in place of a deployed skill is no longer deleted** — Disabling an agent, changing its path, deleting a skill or a custom agent, or unchecking a skill for one agent removed whatever sat at the recorded location without checking it was still ours. They now remove it only while it still matches the deployment. Thanks to @zhirogo (#460, #435).
- **Importing a nested skill (Hermes categories) keeps its path** — It was imported at a flat top-level name, which could replace a category folder of the same name. Thanks to @GoodScholar (#482, #436).
- **CLI `--dry-run` reports the conflicts the real run would hit** — `skills deploy`, `presets deploy` and `skills sync` dry runs now run the same ownership check as the real deployment. Thanks to @GoodScholar (#483, #437).
- **Agents that share a skills folder no longer lose each other's deployments** — Disabling one of them, or unchecking a skill for it, removed the shared copy the other agent still used.

### Developer & Governance
- Every process that uses the app's library (app, CLI, `--skills-root`) holds a shared lease for its lifetime; moving the library requires it exclusively, so a move can't run under an agent's CLI call or a second launch. Ordinary CLI commands no longer carry out a pending move; `repo set-path` does, unless the app is running, and refuses `--skills-root`.
- The cross-volume copy recreates symlinks instead of following them, and removes a partial copy on failure so the retry isn't blocked by its own leftovers.
- `repo status` reports `pending_base_dir` while a move waits for a restart.
## [1.40.0] - 2026-09-17

### Release Overview
- Adding skills in bulk, a project workspace that counts each skill once, and an end to the disk thrashing the update check caused on macOS.

### User-facing
- **Add skills in bulk** — The Add Skills sheet gains Select all / Deselect all and Shift+click range selection, with a count of what is selected. Setting up a new project meant clicking every skill individually; enabling 10–30 at once is now two clicks. Only skills that are actually addable in the current filtered view are touched. Thanks to @ZhuYichuan (#428).
- **A project workspace now counts each skill once** — A repository that ships several skills was miscounted: the same skill deployed to three agents counted as three, and sync health was tallied per copy rather than per skill. Worse, matching a project copy back to its library skill scored the candidates and took the highest, so a tie was broken arbitrarily — two skills with identical content could bind a copy to the wrong one and show a sync status belonging to another skill. Copies are now grouped before counting, with a group reporting the most severe status it carries, and the match resolves in layers, refusing to guess when a layer leaves more than one candidate. Thanks to @lijianqiang12 (#267, #262).
- **macOS: checking all updates no longer thrashes the disk** — Every acquisition of the central repository lock fsynced its stamp file, which on macOS flushes the whole volume's cache and bills every dirty page in it — including other processes' — to this app. The update check takes that lock once per skill by design, so a library of ~75 skills issued 75 whole-volume barriers per round; one hour of it was reported by the system as 2.1 GB of "file backed memory dirtied", 24x over the disk-writes limit. The stamp exists only to name the operation holding the lock, and mutual exclusion comes from `flock`, never from the file's contents.
- **A non-Chinese interface no longer falls back to Chinese** — Any string without a translation in the selected language showed Simplified Chinese. English is the fallback everywhere now, except Traditional Chinese, which still falls back to Simplified. Thanks to @jonathanleiva15 (#394).
- **Fixed: Shift+clicking a range painted the rows' text in highlight blue**, because the browser extends its own text selection from the previous click. The picker rows are click targets rather than prose, so they now opt out of text selection.

### Developer & Governance
- The Vite dev server no longer watches `src-tauri/target`, where a single `cargo build` produced tens of thousands of file events and stalled hot reload. Thanks to @loeanxi (#397).
- Two defects were found reviewing #267 before release. The new layered match put the central directory name above the content hash, so a library holding both `Code Review` and `code-review` bound the first one's export — written under the slug `code-review` — to the second one's row; since importing a project copy back installs into the matched row's directory, that would have overwritten the other skill. A hash identifying exactly one skill is now consulted right after `source_ref`, while several skills sharing a hash still fall through to the directory and name layers, so #267's own fix is untouched. Separately, a preset with copies on some but not all of a project's agents reported as never applied rather than partially applied.
- The comments #267 added were translated to English, matching the rest of the codebase.
## [1.39.0] - 2026-09-15

### Release Overview
- Preset chips wrap instead of being cut off, and line endings alone no longer make a skill look out of date. Also adds GitLab Duo as a built-in agent, and fixes two bugs that could leave you stuck: a confirmation dialog whose buttons scrolled off screen, and imported skills that permanently reported a missing source.

### User-facing
- **Preset chips now wrap instead of being cut off** — With more than about nine presets the row overflowed the window and the ones past the edge could not be reached with a mouse at all. They now wrap onto as many lines as they need, so every preset stays visible and clickable. Thanks to @ZhuYichuan (#447, #341).
- **Skills no longer sit at "update available" forever on a Windows + macOS pair** — A skill imported from a local folder is compared against that folder byte for byte, and Git for Windows converts line endings on checkout by default. The same skill is therefore CRLF on one machine and LF on the other, the comparison never matched, and re-importing only rewrote the library in the local encoding — so the two machines pushed the same skill back and forth, each seeing an update the other had just "made". Line endings alone no longer count as a difference. Everything else still does: a file the comparison cannot read, a directory it cannot enter, and content that is not valid UTF-8 all keep their byte-exact treatment rather than being assumed to match, and the stored identity of a skill is unchanged. Thanks to @WingSky2022 (#440).
- **GitLab Duo is now a built-in agent** (54 supported out of the box). It deploys to `~/.gitlab/duo/skills` and also discovers skills in the shared `~/.agents/skills` root. **On Windows, set the skills directory manually**: GitLab Duo reads `%APPDATA%\GitLab\duo\skills`, which this release does not detect automatically, so Duo will otherwise show as not installed. (#433)
- **Fixed: the update confirmation dialog could not be dismissed when it listed many files.** Updating a skill whose new version drops a lot of files grew the dialog past the top and bottom of the window, with no scrollbar and both buttons off screen. The dialog now caps its height and scrolls the file list instead, at every text size. (#430)
- **Fixed: an imported skill could permanently report "source missing" after its source directory was adopted.** When the agent directory a skill was imported from got turned into a managed deployment, removing that deployment orphaned the skill's source — update checks then failed forever even though the central copy was intact. The source is now re-pointed at the central copy before the replacement happens. A skill whose source is reached through a symlink is left alone, since the symlink is only unlinked and the real folder survives. (#425)

### Developer & Governance
- The byte hash `hash_entries` is untouched and remains every skill's stored identity. The line-ending comparison is a separate, stricter function consulted only when two byte hashes already disagree, so no stored hash is invalidated and no migration is needed.
- `npm run release:prepare` now syncs `package-lock.json` alongside `package.json`. Its version field had been stale at 1.22.1 while the app was at 1.38.0, so every contributor's `npm install` produced a stray diff.
- Corrected the GitLab Duo adapter's path comment, which described the Windows location correctly and then claimed the Unix path applied everywhere but the `XDG_CONFIG_HOME` / `GLAB_CONFIG_DIR` cases — omitting Windows itself.
## [1.38.0] - 2026-09-08

### Release Overview
- Installing one skill out of a large repository now downloads that skill, not the repository.

### User-facing
- Installing or updating a skill whose source names one skill directory now fetches only that directory, using a partial clone and a sparse checkout. Installing `mcp-builder` out of `anthropics/skills` went from 15 MB to 472 KB of cache on disk. Skills from the same repository share one cache, so the second one costs only its own files. Anything that can go wrong here — a server that refuses partial clones, a git too old to read the arguments the way we mean them, a subdirectory upstream has since moved, a source that names a folder of skills rather than one skill — falls back to the full checkout, so this can only make an install faster, never make it fail.
- A configured proxy no longer defeats the repository cache. The cache refresh passed the proxy setting to `git fetch` in a position git rejects outright, so for proxy users the refresh failed every time and every install and update re-cloned the whole repository from scratch. A proxy changed after a repository was first cached is now picked up too.
- Cancelling an install no longer throws away a healthy repository cache, which used to make the next install download everything again.
- The repository cache is now bounded. Nothing ever deleted an entry before, so it grew by one checkout per repository forever — 569 MB across 48 repositories on an ordinary machine, the oldest untouched for four months. Above 1 GB the least recently used repositories are dropped; they are re-downloaded only if that skill is installed or updated again. A repository another install is working on is skipped, never deleted underneath it.

### Developer & Governance
- `clone_repo_ref_scoped` is the single clone entry point; the narrow path is taken only when the caller names one skill directory. Preview with no subpath, skills.sh locator installs, `resolve_skill_dir`'s repo-wide fallback and any container subpath all still get a whole tree from a separate cache slot, so the flows that search a repository are untouched.
- The narrow guard requires the subpath to be a skill, not merely to contain one. A container would otherwise pass while leaving `resolve_skill_dir`'s locator search on a one-directory tree, where it does not fail cleanly — it can resolve a different skill that happens to be in scope.
- A narrow checkout is materialized by copying the cache, not by `git clone --local`: cloning from a partial clone makes the source serve objects it does not have and aborts with "could not fetch <oid> from promisor remote".
- `sparse-checkout set` succeeds on a path the repository does not have, simply leaving it absent, so the result is inspected for an actual skill before it is used. Subpaths are never tidied up before being handed to git: on unix a trailing space or a backslash is a legal part of a directory name, so rewriting one would narrow to a neighbour and pass the guard while the caller read a path the checkout lacks.
- The cache-side `sparse-checkout`, `checkout` and `reset --hard` all fetch blobs over the network in a partial clone, so they carry the clone's timeout, cancel flag and current proxy.
- An install checkout is detached from its promisor remote before it leaves this module, so it is not a partial clone. This is what keeps the narrow clone from taxing every future change: callers run plain `git` against the checkout, and without the detach any command reaching an unfetched object would silently become a network round trip that can hang. Detached, a missing object is an immediate error — exactly as in the shallow full checkout that came before. The precise claim is that nothing fetches behind a caller's back; an explicit `fetch` or `pull` against origin would still use the network, and no caller does that. Three settings can register a promisor remote, so all three are cleared, and one of the tests asserts the outcome over a real `file://` partial clone rather than the names of the settings.

## [1.37.1] - 2026-09-07

### Release Overview
- Toolbar fixes in the library, the global and lobster workspaces, and project pages: multi-select moves into the main toolbar, and the library toolbar stops breaking its own labels apart at narrow widths.

### User-facing
- The library toolbar no longer wraps its filter labels mid-word. Below roughly 1100px of toolbar width the segmented buttons collapsed to one character per line and the search field was squeezed from 280px down to 65px. Entering select mode made it visible rather than causing it: the longer "Cancel selection" label pushed an already borderline row over the edge. Segmented labels now stay on one line on every page, and the number of toolbar rows no longer changes when you toggle select mode.
- Multi-select now shares the right-hand toolbar border with the backup, update, refresh and view controls, the same way in the library, the global and lobster workspaces, and project pages. A divider separates the view controls from selection mode, while the labelled selection button keeps its independent active state.

### Developer & Governance
- `.app-segmented-button` carries `whitespace-nowrap`, so a segmented label can no longer break on any page. `ProjectDetail` and `WorkspaceView` already pinned their segmented controls with `shrink-0`; `MySkills` was the only view missing it.

## [1.37.0] - 2026-09-06

### Release Overview
- Batch operations reworked: bulk sync to agents, bulk removal in the global and lobster workspaces, and two selection defects that made the buttons act on more than they said.

### User-facing
- Selecting skills and then changing a filter no longer leaves an invisible selection behind. Selecting ten skills, switching to another tag and pressing delete used to act on the nine that had scrolled out of the filter. The selection is now trimmed to what is on screen when the filter changes, and cleared when you switch project or agent.
- The enable/disable button now counts what it will actually change. With 23 of 30 selected skills already enabled, it said "Enable 30" and then reported "7 enabled".
- New: sync a batch of skills to one or more agents from the library, instead of opening each skill's detail panel. The dialog shows how many of the selection each agent already has, and only adds the missing ones.
- New: select mode in the global and lobster workspaces, which had none. "Remove" is kept as two separate buttons there, because it means two different things: unsyncing a managed skill leaves the central copy intact, while deleting a local-only skill cannot be undone. Both confirmations list the affected skills by name.
- Bulk tag edits and enable/disable now show progress and cannot be triggered twice by accident.
- The toolbar keeps update and delete in the "…" menu, so the buttons on screen are the ones you reach for; delete no longer carries the same visual weight as an everyday action.
- The select-mode entry moved out of the grid/list switcher, where it read as a third view, and now has a label.
- Escape leaves select mode, and also closes the confirmation, tag and sync dialogs, which previously ignored it.
- Editing tags from a project now says that tags live in the central library and reach every project using those skills.
- Toolbar controls line up: search field, segmented controls and buttons were 36, 38, 40 and 42px tall next to each other, and are now all 40px. The Add Skill button also picks up the app's standard primary-button colouring.

### Developer & Governance
- `MultiSelectToolbar` takes an action list with three tones instead of twenty business-specific props, which is what makes the overflow menu and the workspace's two removal semantics expressible without a fourth variant.
- `useMultiSelect` adjusts the selection during render rather than in an effect, per React's guidance and eslint's `react-hooks` rules, and derives the live selection from the current items so a deleted key cannot re-select a later item that reuses its path.
- Toolbar sizing moved into `.app-toolbar-segmented` / `.app-toolbar-button` component classes; the sky, violet, amber and red-600 literals in the bulk toolbar and `CardActionMenu` were replaced with the repo's own tokens.
- A set of workspace i18n keys that had been unreferenced since an earlier refactor is in use again for the bulk removal flow.
## [1.36.2] - 2026-09-05

### Release Overview
- Two git source fixes: a skill pinned to a tag no longer fails its update check forever, and skills hosted on a private repository work in the desktop app.

### User-facing
- A skill installed from a tag (`.../tree/v1.2.3/...`) no longer shows a permanent "check failed" badge. Installation always accepted a tag, but the update check looked for a branch of that name and never found one, so the failure could not be cleared by retrying.
- Skills on a private repository can now be checked and installed from the desktop app. They previously failed with libgit2's own wording — "remote authentication required but no callback set" — while the same skills worked from the CLI, because the app never handed git a way to obtain credentials. Credentials now come from the app's keychain entry, your git credential helper (osxkeychain, Git Credential Manager, libsecret), or ssh-agent.
- When no credentials are available, the message says which host needs a sign-in instead of quoting a libgit2 error code.
- A tag source no longer re-downloads its repository on every update check.
- The skill detail panel labelled the source ref "Branch" even when it held a tag; it now reads "Branch / Tag".

### Developer & Governance
- Both revision resolvers match refs by exact name across `refs/heads` and `refs/tags`, preferring a branch, then an annotated tag's peeled commit, then the tag object. Taking the first line of `ls-remote` output would have adopted an annotated tag's object sha and reported an update on every check.
- Tree-URL disambiguation lists tags as well as heads, matched in a second pass so a tag cannot claim a URL a branch explains.
- The git2 clone fallback can check out a tag: it inits an empty repository and shallow-fetches the tag ref, rather than cloning the default branch first.
- All three git2 network entry points in `git_fetcher` install credentials, not just the one the bug report named — the two clone paths meant a private source could be diagnosed but not installed. The keychain is read from inside the callback, so a public source no longer touches it at all.
- The backup engine (`git2_engine`) is deliberately untouched; it has its own credentials path already in production.
- New tests cover ref ordering, annotated vs lightweight tags, branch-beats-tag disambiguation, and the credentials callback. Three network-dependent tests are ignored by default; one of them empties PATH to exercise the fallback on a machine with no git.
## [1.36.1] - 2026-09-03

### Release Overview
- Applying a preset in a project reaches every agent you have enabled, and the Windows installer no longer flashes a console window on the first launch after an install.

### User-facing
- **A project preset now reaches all of your agents** — Applying a preset inside a project only ever deployed to Claude Code, Codex, Cursor, Gemini CLI and GitHub Copilot, and to at most three of them. Every other agent — Pi, ZCode, DeepSeek Harness, Kimi, and the rest — was dropped without a word, which is why disabling Claude Code and Codex made the others start working. Priority now only decides the order; every installed and enabled agent is included. Thanks to @ZhuYichuan for the diagnosis and the fix (#400, #403).
- **A stale hidden preference no longer narrows that list** — An older version had a "save default agents" button whose setting outlived the button. If you ever used it, your projects kept deploying to that frozen subset, with nothing in the interface to show it or change it — so the fix above would not have reached you. That leftover setting is now removed on upgrade.
- **The preset bar waits for your real agent list** — Opening a project and clicking a preset before its agent list finished loading could deploy to Claude Code alone. The bar now appears once the real list has arrived.
- **No more console window flashing on Windows** — The helper that publishes the bundled command-line tool ran without hiding its window, so a black console appeared and vanished on the first launch after every install (#413).

### Developer & Governance
- `cli_bridge` routes its `--version` verification through a constructor that sets `CREATE_NO_WINDOW`, the flag every other spawn in the crate already used. It is named so a future spawn here has somewhere obvious to go.
- Migration v7→v8 deletes the orphaned `project_default_export_agents` row. It tolerates a database with no settings table rather than failing an upgrade over a cleanup, and is covered by a test verified to fail when the delete is removed.
- `getDefaultExportAgents` is now a pure function of the project's agent targets, and `presetBarAgentKeys` holds the bar back until those targets have actually loaded rather than deriving from the claude_code-only stand-in.
- A batching change to preset application was reverted before release: cross-vendor review found it misreported per-agent outcomes, since only the backend's validation pass is all-or-nothing while its write loop is not.
## [1.36.0] - 2026-08-29

### Release Overview
- Your coding agents can now drive Skills Manager themselves — installing, updating and deploying skills on your behalf, through the same library and sync engine the app uses.

### User-facing
- **Let your agents manage skills** — Claude Code, Codex, Cursor and the rest can now install a skill, deploy it to another agent, or report what is where, by driving Skills Manager rather than writing into an agent's folder behind its back. Sources, preset membership, update tracking and per-agent deployment state all stay intact. The Dashboard offers a one-time setup: pick which agents should be able to do it, and the app installs the `manage-skills` skill and deploys it to exactly those. Nothing is pre-selected, and the prompt disappears for good once you have acted on it or dismissed it — afterwards it is an ordinary library skill, managed from the agent badges on its own card.
- **The CLI is where agents can find it** — The command-line tool has always shipped inside the desktop app, but on macOS it sat inside the `.app` and on Windows inside the install directory, where nothing could reach it. The app now keeps a copy at `~/.skills-manager/bin/`, refreshed on every launch, so agents can use it without anything being added to your PATH. On Linux the `.deb` and `.rpm` already placed it on PATH and still do.
- **A refused deployment now says which directory is in the way** — When a deploy would overwrite something Skills Manager does not own, it refuses and leaves your content untouched. Until now the reason arrived as one long sentence, so an agent asked to do the deployment could only read it back to you. It now carries the actual path, which means your agent can name the directory, confirm nothing in it was deleted, and offer to import it into the library or move it aside.

### Developer & Governance
- New `core/cli_bridge.rs` publishes the bundled CLI to `~/.skills-manager/bin/` off the main thread at startup. A copy rather than a symlink: an AppImage is mounted at a temporary path, Windows reserves symlink creation for administrators, and a relocated `.app` would leave a dangling link. The location is the home directory rather than `central_repo::base_dir()`, which the user can move.
- A `.version` stamp is written last and removed first, and gates the copy: a stale bridge can be a binary that predates the #363 fix and so deletes user directories a current one refuses to touch, which the database's own `user_version` gate cannot catch because such a fix carries no migration. Invalidation has three fallbacks — unlink, truncate, remove the binary itself — so a locked or read-only stamp on Windows cannot leave the pair vouching for itself; when none can take effect the publish is abandoned rather than run with a stamp that lies. The copy is verified by running `--version` with whole-token equality before it is published.
- `AppError` gains an optional `details`, omitted from the wire format when absent, and an `ErrorKind::TargetConflict` that the CLI emits as a `TARGET_CONFLICT` envelope carrying `conflicts[].path`. Only an ownership refusal is classified that way: two library skills planning onto one path stays `InvalidInput`, and a target that cannot be inspected is `Io`, since telling a caller to adopt or move content that may not exist is worse than no advice. The refusal wording now has a single definition so the sentence and the structured form cannot drift.
- The bundled `manage-skills` skill resolves the CLI before anything else, preferring the published copy over whatever is on PATH — a hand-installed binary is often several releases behind while writing the same database. Resolution yields a path to substitute into later commands rather than a shell variable, because each command an agent runs is a new process. An unstamped binary, or a stamp with no binary, stops the skill rather than sending it looking for something that may be older still.
- Both READMEs now carry the skills.sh badge and the `npx skills add` line, so the skill has an entry point for people who never open the app.

## [1.35.1] - 2026-08-28

### Release Overview
- In a project with two agents, an edit made under the second one could not reach the Skills Center, and following the status the app then showed would overwrite that edit. Fixed, together with the cases where no push is safe at all.

### User-facing
- **An edit under any agent now reaches the center** (#327) — A project skill exists once per agent directory and the card aggregates them. The card lit "update to center" if *any* copy was edited, but pushed the copy whose agent name sorted first. Editing under Codex while Claude Code was also configured therefore pushed the untouched Claude copy: the toast said success, nothing of the edit arrived, and the freshly written center then read as newer — so following the card to "update to project" destroyed the edit. The copy that actually carries the edit is pushed now, and the others are realigned from the center afterwards so the card settles instead of flipping. Thanks to @enshulv. Fixes #322.
- **When no copy can be shown to be safe, nothing is written** — If more than one copy of a skill is anything other than in sync with the center, the update is refused and the conflict is named, rather than picking one and silently stranding the rest. Only "in sync" proves a copy holds nothing of its own: it is a content match, while "center is newer" is decided by timestamp *after* the contents already differed, so such a copy can hold work that a pull would destroy. **This is stricter than before**: two agents each holding their own not-yet-imported copy of the same skill now have to be reconciled into one before the center will accept it.

### Developer & Governance
- `classify_sync_status` returns `center_newer` only after the content hashes differ, then picks a side by mtime — it is not proof that the project copy is redundant. The realign step treated it as proof, and the refusal threshold was drawn at "edited" rather than "not provably clean"; both let a copy holding unique content be overwritten by a later action the card itself offered.
- Pushing rebuilds the center directory, moving its mtime to now, which is what turned every stranded copy into `center_newer` — a status whose only remaining card action overwrites all variants, and which the backend's guard does not refuse (it refuses `project_newer` only). That chain, not the push itself, was the data-loss path.
- Sibling realignment runs serially. Two agents' skills roots can be symlinks onto one directory, and each realign rebuilds its target, so concurrent calls on one path failed for no real reason and the batch counted it as a failure.
- Three rounds of cross-vendor review; the substantive defects stopped appearing after the second. Widening the refusal made the bookkeeping it was working around unreachable, so the change ends 38 lines shorter than its first draft.
- Known and unfixed: if two agents' skills roots are symlinks onto one directory, one physical skill scans as two edited copies and the refusal cannot be resolved by editing files. Collapsing roots by canonical path is a scanner change, deliberately not made here.
- These are frontend-only changes and the repo has no frontend test runner, so `test.yml` does not cover them. Verification was `lint`, `build`, and review.

## [1.35.0] - 2026-08-27

### Release Overview
- ZCode joins the supported agents, Linux ARM64 gets its own packages, and a fresh install now opens in the language your system is set to instead of always Simplified Chinese.
- Kimi Code is repointed at the directories it actually reads. Skills synced to Kimi were being written where Kimi never looks — **after upgrading, sync Kimi once more**.

### User-facing
- **ZCode is supported out of the box** (#370) — User-level skills sync to `~/.zcode/skills/` and project-level skills to `<repo>/.zcode/skills`, the same symmetric layout as Claude Code. Plugin skills under `~/.zcode/cli/plugins/` are deliberately not scanned, matching the Claude Code plugin-marketplace policy. That brings the built-in agent count to 53. Thanks to @brofea, who also supplied the official mark from z.ai rather than a redrawn one. Closes #243, #319.
- **Kimi Code skills land where Kimi reads them** (#270) — The adapter deployed to `~/.config/agents/skills` and looked for `~/.kimi` to decide Kimi was installed. Those are the *old kimi-cli*'s locations; kimi-code is a separate generation that reads `$KIMI_CODE_HOME/skills/` (default `~/.kimi-code/skills/`) and `<project>/.kimi-code/skills/`. So a sync reported success while Kimi saw nothing, and an installed Kimi was shown as missing. Both are fixed. **Upgrading rewrites the paths but does not move files**: skills already copied to `~/.config/agents/skills` stay there — that directory is still Amp's and Replit's — so Kimi needs one more sync for its skills to arrive. Thanks to @Libeny.
- **A fresh install opens in your system's language** (#374) — The first-run language was hardcoded to Simplified Chinese, so anyone who does not read it had to find 设置 → 语言 in a UI they could not navigate. The first launch now reads `navigator.languages` and picks the first locale the app can serve, falling back to English. An explicit script beats the region, so `zh-Hans-HK` stays Simplified. An existing choice is never touched — this runs only when neither the saved setting nor localStorage has one. Thanks to @sammcj.
- **Linux ARM64 has its own packages** (#351) — Releases shipped Linux x86_64, macOS ARM64 and Windows x64; an ARM64 Linux machine had nothing it could run, and the macOS ARM64 assets are Mach-O binaries that will not help. `.deb` and `.rpm` are now built natively on an ARM64 runner. Thanks to @superwjfeng.

### Developer & Governance
- Retargeting one tool no longer deletes a directory another tool is still deployed to. Adapters can share a skills directory — Amp and Replit both use `~/.config/agents/skills`, and Kimi did until this release — and the stale-target cleanup removed the path outright without checking who else was pointing at it. Introduced by the Kimi move and caught before release by a cross-vendor review; the regression test fails without the guard.
- `detectLanguage` matches the primary subtag rather than a bare prefix. `startsWith("zh")` also matched `zha` (Zhuang) and `startsWith("en")` matched `enm` (Middle English), consuming the tag and discarding the next entry in the list, which is the one the user actually prefers.
- Three ZCode pull requests were open at once (#338, #370, #390), none of them answered before the next arrived. #370 was taken for using z.ai's own mark; the other two are closed as superseded with the reason stated. The README count and the path-contract test came from #390's work.

## [1.34.2] - 2026-08-16

### Release Overview
- A project copy you had just edited could be reported as the older side, and acting on that reading overwrote your edit. Both sides of the comparison now come from the files themselves.

### User-facing
- **Project sync status no longer judges the library by the wrong clock** — Freshness was decided by comparing the project copy's file timestamp against a database column that records when the library's row was written. Editing files in the library does not move that column, and a metadata-only write moves it while nothing changed, so a project copy you had just edited could be shown as "center is newer". Following that status and pulling from the center then replaced your edit. Both sides are now read from the files.
- **The refusal that protects a newer local copy is more reliable** — "Pull from center" for an agent workspace declines when the local copy is ahead, and that check reads the same comparison, so a library whose row merely looked recent could defeat it.

### Developer & Governance
- `classify_sync_status` walks the center once and answers both the live-hash comparison and its newest content mtime from that walk — replacing one walk plus a database read, so there is no new cost and no cache needed to avoid one.
- Diagnosis is from PR #328, which found it while building a much larger change. Only this part is taken: that PR also snapshots before overwriting and resolves conflicts newest-wins, both of which this project deliberately dropped — 1.34.0 answers the same moment by stopping and asking instead.
- Two existing tests passed only because of the bug, each fabricating an `updated_at` old enough to stand in for age. They now build that age on disk and assert the database column cannot flip the answer. Reverse-verified in both directions.
## [1.34.1] - 2026-08-16

### Release Overview
- Fixes a regression in 1.34.0: if you had already added DeepSeek Harness as a custom agent by hand, its skills paths became impossible to change.

### User-facing
- **A custom agent shadowed by a new built-in can have its paths edited again** (#378) — A custom agent's key is derived from its display name, so an agent added as "DeepSeek Harness" was stored under `deepseek_harness` — the same key 1.34.0 shipped as a built-in. From then on the built-in was what the app resolved and displayed, while path edits were written to the hidden custom definition: the save reported success and the path never moved. Both paths are editable again, and no cleanup is needed. The same would have happened to anyone whose hand-added agent shared a key with any future built-in.

### Developer & Governance
- `find_adapter_with_store` resolves a built-in ahead of a custom tool of the same key, but both path writers checked custom tools first and stored the edit where nothing reads it. Both now consult built-ins first; a genuine custom agent still keeps its paths on its own definition.
- The store side of each command is split into `apply_tool_skills_dir` and `apply_tool_project_skills_dir` so the writes can be exercised against a real store — the commands are async and take Tauri `State`, which is why neither had a test.
- 3 regression tests, reverse-verified: restoring the old precedence in either writer fails its test while the genuine-custom-agent case keeps passing.
## [1.34.0] - 2026-08-16

### Release Overview
- An update can no longer quietly take away files that live inside a skill's folder. When the new version does not have paths that exist now, the update stops and names them instead of applying.

### User-facing
- **An update that would remove files now stops and says which ones** (#256) — Updating replaces a skill's folder wholesale, so anything written inside it that the new version does not have was destroyed without warning. The reporter lost the PowerPoint templates `ppt-master` had generated into its own `templates/`, and only found out afterwards. Every update now first works out which paths exist today and are simply absent from the new version. If any are, nothing is applied: the desktop app lists them and lets you decide, and the skill stays exactly as it was until you do.
- **Unattended updates never make that decision for you** — The startup batch, the background scheduler and the CLI hold the skill back rather than proceed. Its update badge stays, so nothing is lost or hidden; you see the paths when you update it yourself. The CLI reports them as `held_back_removals`.
- **Deployed copies are covered, not just the library** — An agent you deploy to in copy mode gets its folder rebuilt on every sync, so files written into that copy were at the same risk. Each reported path says where it lives, so you know which directory to rescue it from.
- **Re-importing a local skill and re-pointing its source are guarded the same way** — Both replace the whole folder, and the batch button calls the first one "update" as well.
- **Known limit, worth stating plainly**: this compares paths, not contents. A file you edited that the new version also ships keeps its path, so it reads as surviving and your edits are still overwritten silently. Keep local modifications outside the skill folder, or back the library up before updating.
- **DeepSeek Harness is supported** — Deploys to `~/.dsh/skills`. 52 agents out of the box.
- **Git backup no longer tracks compiled Python artifacts** — A skill that runs Python scripts filled the backup repository with `__pycache__/` and `.pyc` files that change on every run. They are now ignored and untracked from existing backups.

### Developer & Governance
- `core/removals.rs` answers one question — which paths exist under the current tree and not under the replacement — and nothing else. It compares by path, since a file whose contents change still exists afterwards and listing it would bury the ones that do not; rolls a wholly-absent directory up to a single entry, so a nested `.git` cannot bury the dialog under thousands of object files; treats a file/directory/symlink shape change as a removal; and returns an error rather than guessing when a path can be neither confirmed present nor confirmed absent, because a wrong "nothing will be lost" is the exact failure it exists to prevent.
- The comparison runs against the staged tree that actually lands, not the raw clone: `installer::copy_skill_dir` drops `.git` and every symlink, so comparing against the clone produced real false negatives.
- Approving is bound to a SHA-256 over the revision and the exact sorted set of paths. The confirming call re-clones, re-stages and recomputes; a set that no longer matches asks again rather than acting on a stale answer. Re-import and relink bind to their own domains.
- `StagedPathGuard` removes a declined skill's staged directory on drop, and is released only after the swap has succeeded, so a failure between the two cannot leave a `.staged-<uuid>` directory behind for the metadata rebuild to adopt as a new skill.
- Audit logs record a held-back update as such instead of as a successful no-op.
- The `manage-skills` skill documents the held-back shape, including that `held_back_removals` is omitted when empty and that no CLI flag accepts it — the field's own doc comment had pointed at a `--force` that `skills update` does not have.
- DeepSeek Harness paths were read out of `packages/util/home-paths` and `packages/skill/skill-filesystem` rather than taken from its README; its shared `~/.agents/skills` root is registered for discovery only, as with Codex and Copilot.
- 453 tests pass.
## [1.33.1] - 2026-08-12

### Release Overview
- Security fix: a crafted git URL could make an install copy a directory from outside the cloned repository into your library. Update if you install skills from links other people share.

### User-facing
- **Installing from a git URL can no longer reach outside the repository** — The path part of a `…/tree/<branch>/<path>` URL was joined onto the clone without checking that it stayed inside it, so a URL whose path climbed far enough resolved to an arbitrary directory on your machine, which was then copied into the library and reported as a successful install. Because the library can be backed up to a git remote, content pulled in this way could also leave the machine. The same applies to a skills.sh shorthand whose `@` part contains a path. Both are now refused. This affected the desktop app and the CLI equally.
- **A git URL pointing at a directory that does not exist is now an error** — It used to fall back to searching the whole repository, which for a repository that groups its skills installed the entire `skills/` container as a single entry. Installing `…/tree/main/artifacts-builder` from a repo whose real path is `skills/web-artifacts-builder` now says so instead of quietly installing 17 unrelated skills as one.
- **Updates no longer substitute a different directory when a skill moves upstream** — If a skills.sh skill's recorded path was taken over by a container or an unrelated directory, an update copied that over your installed skill. The recorded path is now used only when it still holds a skill; otherwise the skill is looked up at its new home, as it already was when the path disappeared entirely.

### Developer & Governance
- `resolve_skill_dir` validates both the requested subpath and the directory finally resolved by `find_skill_dir` with `path_guard::is_path_safe`, covering the locator route as well: `parse_skillssh_shorthand` does not constrain the part after `@` to a single path segment, and `find_skill_dir` joins that id onto the checkout in three places.
- 10 regression tests: `..`, absolute-path and symlink escapes with and without a locator; a missing path with no locator; locator recovery after an upstream move; a locator finding nothing (preserving the #278 assertions); and container enumeration for the preview/confirm install flow.
## [1.33.0] - 2026-08-12

### Release Overview
- A skill you wrote locally and later published to git can now be pointed at that repository without being reinstalled, so it starts receiving updates while keeping its tags, presets and deployments.

### User-facing
- **`skills set-source` re-points an installed skill at a git source in place** — Converting a local skill to a git-backed one previously had no safe path: `install` allocates `<name>-2` and leaves you with a duplicate, `remove` + `install` drops the skill id and with it the tags, preset membership and per-agent deployments, and the desktop app's relink is local-to-local only. The new command updates the skill in place, so everything keyed to its id survives and `update` works from then on.
- **The re-point refuses to guess** — A `--subpath` that does not exist, is not a skill directory, or resolves outside the checkout is an error, never a silent fallback to scanning the whole repository. `--dry-run` reports what would change without needing `--force`, and content that differs from the library copy is only overwritten with `--force`.

### Developer & Governance
- `set_git_source_internal` reuses `update_skill_after_reinstall`, so the row is updated by id. The clone runs outside the repo lock and the row is re-read after locking, refusing to apply a decision made against a stale snapshot; identical content skips file work entirely rather than rewriting the central copy for a metadata-only change.
- Strict subpath resolution is guarded by `path_guard::is_path_safe`, covering absolute paths, `..` traversal and symlinks escaping the checkout, with 7 unit tests.
- CI: publishing a release now triggers a rebuild of skillsmanager.dev.
- Documentation: `skills set-source` in both READMEs; demo screenshots refreshed for the 1.32 UI.
## [1.32.0] - 2026-08-11

### Release Overview
- Deploying a skill can no longer delete a directory Skills Manager did not create. Every write to an Agent directory now has to prove the target is ours before replacing it, and anything it cannot vouch for is left untouched and reported.

### User-facing
- **Deployment refuses to overwrite content that is not ours (#363)** — A skill whose name collides with a directory you created yourself was silently deleted, and the operation reported success. Deployment now replaces only an absent target, a link already pointing at the skill, or a deployment the app has a record of. Anything else is left byte-for-byte intact and the reason is shown. Adopt the existing directory into the library, or move it aside, to continue.
- **`skills export --dest` no longer wipes the destination** — Exporting to a path that already existed deleted it recursively; `--dest ~/Documents` left nothing but a `SKILL.md`. A non-empty destination is now refused, with `--force` to overwrite deliberately.
- **Turning a skill off keeps content that replaced it** — Undeploy, preset switching, and the Agent toggle deleted whatever the app's records pointed at. If you had replaced a managed skill with your own directory, that directory is now preserved and reported instead of deleted.
- **Failures explain themselves** — Adding skills from the library, or applying a preset, used to report only "N skills failed". The affected path, the reason, and what to do about it now appear in the message.
- **Switching an already-deployed skill from symlink to copy mode works** — It previously failed every time with a spurious "infinite recursion" error.

### Developer & Governance
- `sync_engine::sync_skill` takes an explicit `ReplacePolicy` (`NoClobber` / `Recorded { mode }` / `UserConfirmed`), so all nine call sites must state what they are authorized to destroy. Removal is type-specific, closing the window where an object swapped in after the check could be recursively deleted.
- Batch deployment preflights every pair before writing anything and pools ownership evidence per target path, so Agents sharing one skills directory deploy correctly while contradictory records refuse.
- Ownership refusals are reported rather than thrown from `sync_desired_targets`; startup logs them and cannot be blocked from launching by a collision, while explicit user actions surface them as errors.
- 17 regression tests covering the authorization table, startup behavior, shared skills directories, contradictory records, and preservation on undeploy.
- Documentation: link the official site at skillsmanager.dev, and correct the supported agent count to 51.
## [1.31.0] - 2026-08-09

### Release Overview
- Skills Manager now ships an agent-ready CLI that can manage the shared library, real per-agent deployments, presets, tags, and Agent availability without driving the desktop UI.

### User-facing
- **Claude Code, Codex, and other agents can manage Skills Manager directly** — The CLI can list and filter skills, inspect deployment status, deploy or undeploy one or several skills, enable or disable Agents, and create, edit, delete, inspect, deploy, or undeploy presets. Tag operations now include set, rename, and guarded deletion.
- **Preset deployment is additive** — Several presets can be deployed at the same time. Creating a preset or changing its members only organizes the library; it never changes Agent files implicitly. `presets undeploy` without an Agent removes the preset everywhere it actually has target records, including disabled, uninstalled, or no-longer-registered custom Agents.
- **Automation has safer, machine-readable behavior** — `--json` returns stable error codes, bulk destructive operations support `--dry-run`, preset membership updates are atomic, and deployment commands verify the resulting database rows and filesystem state before reporting success. Successful pairs in a partially failed batch are still recorded accurately.
- **Standalone CLI downloads join every release** — Release assets now include `skills-manager-cli` binaries for macOS arm64/x64, Windows x64, and Linux x64. The macOS binaries are Developer ID signed with the hardened runtime and accepted by Apple's notarization service.

### Developer & Governance
- Preset CRUD and membership, tag mutation, and Agent toggles now expose shared internal implementations used by both Tauri commands and the CLI. The desktop app keeps its existing active-preset transitions while CLI organization commands remain side-effect-free.
- Deployment selection and verification use actual `skill_targets` rows when removing files, so stale deployments remain discoverable after an Agent is disabled or removed. Audits are emitted only for verified pairs that really changed, including successful pairs before a partial-failure response.
- The release workflow builds the Rust CLI for all four target triples, gives every asset a collision-free platform name, imports the Developer ID certificate into an isolated temporary keychain for standalone macOS CLI signing, verifies the signing identity and hardened runtime, requires an explicit `Accepted` notarization status, and refuses to publish a draft missing any CLI or updater artifact. `release:prepare` now keeps Cargo package and lockfile versions aligned with the app version.
- The bundled `manage-skills` skill and both READMEs document the CLI installation paths, state model, safe workflows, and the difference between disabling an Agent, undeploying a skill, and undeploying a preset.

## [1.30.0] - 2026-08-07

### Release Overview
- macOS can now install updates from inside the app, and every platform tells you when a new version exists. Updating stays a decision you make: nothing is ever downloaded or installed on its own.
- The agent list in Settings leads with the agents actually found on your machine instead of a hand-kept "mainstream" list.

### User-facing
- **In-app updates on macOS** — When an update is available, Settings offers **Install Update** instead of only a link to GitHub. This became possible once builds were signed with a Developer ID certificate and notarized, because the replacement bundle now carries a signature macOS keeps trusting. The **Download** link stays alongside it for anyone who prefers installing by hand. Linux still links to the release page: only the AppImage can be replaced in place, and a .deb or .rpm install is indistinguishable from it here.
- **This change first pays off when updating _from_ this release** — Which buttons the update section shows is part of the app you already have installed, so v1.29.0 still sends macOS users to GitHub for this one upgrade. From this release onward, macOS updates happen in place.
- **A new version now announces itself** — The app checks for a newer version shortly after launch and, if one exists, shows a notification and marks Settings in the sidebar. It only tells you; downloading and installing still require your click. There is no automatic app update, and none is planned. (The separate *Skill* Auto-Update setting is unchanged and still governs skills only.)
- **Restarting after an update is your call** — Once an update is installed, a notification offers **Restart Now** and waits. Nothing restarts on its own, so an update can never interrupt what you were doing.
- **Updates work behind a proxy** — The installer now uses the proxy configured in Settings. Previously the version *check* honoured that proxy while the *download* did not, so anyone reaching GitHub through one was told a new version existed and then could not install it.
- **A clear message instead of a failed update** — Updating from inside a mounted .dmg, or from a copy macOS is running in its quarantine sandbox, cannot work: the replaced app is written somewhere that gets discarded. The app now detects this and asks you to move it to Applications first, rather than downloading the update and failing at the end.
- **The agent list groups by what you actually have** — Settings used to split agents into "Built-in" and "More Agents" by a hand-kept list, which had drifted: Pi and WorkBuddy sat up top while OpenHands, Cline, Goose and Continue — each far more widely used — were folded away. The split is now **Detected Agents** (found on this machine) and **Other Supported Agents**, so the top of the list is the agents you can actually sync to, and it stays accurate on its own as you install or remove them.
- **The rest of the list is ordered by how widely used each agent is** — The collapsed section reads as a "what else could I install" list, so it is ranked rather than arbitrary. Your own drag-and-drop ordering still wins wherever you have set one.

### Developer & Governance
- `restart_app` and `quit_app` share `teardown_before_exit`, so the exit-time local backup commit cannot be skipped by restarting instead of quitting — restarting outright would have silently dropped it.
- Restart goes through `AppHandle::request_restart` rather than `restart`. On the main thread the latter spawns the replacement process and exits without emitting `RunEvent::Exit`, and `tauri-plugin-single-instance` removes its socket only on that event. The old process normally exits before the new one can connect, but nothing enforces that ordering, and losing the race means the new instance sees a live singleton and exits — taking the app down instead of restarting it.
- `update_install_blocker` reports only the two states the updater cannot recover from: a Gatekeeper-translocated copy, and an `EROFS` failure when probing the bundle's parent directory. A general writability test was rejected deliberately — a `/Applications` copy owned by another admin account is not writable by this process either, and there the updater's own privileged prompt succeeds.
- The macOS release job now unpacks the `.app.tar.gz` it produced and runs the full signature, hardened-runtime, staple and `spctl` assertions against the extracted bundle. That archive, not the `.app` or the `.dmg`, is what the updater unpacks over a running install, so it is the artifact whose signature decides whether an updated copy still launches. The assertions were factored into a shared shell function rather than duplicated.
- The version check and the updater keep separate sources (GitHub Releases API and `latest.json`). Collapsing them onto the updater's `check()` would mean a missing platform entry or a failed updater request reports "you're on the latest version" and hides the download link too.
- No `tauri-plugin-process` dependency: `AppHandle::restart` is in Tauri core, and the plugin only wraps it for IPC.
- `MAINSTREAM_AGENT_KEYS` is gone. Grouping now reads `ToolInfo.installed`, which the backend already reported, so nobody has to re-curate a membership list as products rise and fall — the previous one had gone stale within days of being edited.
- `DEFAULT_PRIORITY_ORDER` grew from 9 entries to a ranked head of 23, measured 2026-08-07 from GitHub stars for the open-source agents and market position for the closed-source ones. The rationale, the numbers and the caveat that stars overstate general-purpose assistants are recorded next to the list, so the next edit starts from evidence rather than impressions. Existing saved orders still take precedence; this only changes what a user who has never dragged sees.

## [1.29.0] - 2026-08-05

### Release Overview
- macOS builds are now signed with an Apple Developer ID certificate and notarized by Apple. Downloading the app and opening it just works — no "unidentified developer" dialog, no trip through System Settings, no Terminal commands.

### User-facing
- **macOS no longer blocks the app on first launch** — Previous builds were ad-hoc signed, which is enough to avoid the "app is damaged" error but not enough for Gatekeeper: every user still had to click through "Apple could not verify … is free of malware" and find **Open Anyway** in System Settings → Privacy & Security. Builds are now signed with a Developer ID Application certificate, submitted to Apple for notarization, and have the resulting ticket stapled to the bundle, which is what lets Gatekeeper approve them silently.
- **One-time keychain re-authorization when you upgrade** — Moving to a Developer ID certificate changes the app's code signature, and macOS ties keychain permissions to that signature. The first launch after upgrading asks again for access to the `skills-manager-git-backup` entry (the GitHub backup token). Choose **Always Allow**; because the signing identity is now stable across releases, later updates should not ask again.
- Releases up to and including v1.28.5 are unaffected and still need the workarounds documented in the README.

### Developer & Governance
- Release builds sign with `APPLE_SIGNING_IDENTITY` from repository secrets instead of the hard-coded ad-hoc `-` identity that was introduced to work around #138.
- Notarization authenticates with an App Store Connect API key rather than an Apple ID plus app-specific password. The key is scoped to notarization instead of the whole Apple account, and — unlike app-specific passwords, which Apple revokes automatically whenever the account password changes — it does not silently break the release pipeline later.
- A new pre-build step validates every required macOS secret and fails the job by name if one is missing. Without it a missing secret makes `tauri-action` fall back to a linker-only signature that has no sealed resources and fails `codesign --verify`, which is exactly the #138 failure mode.
- The same step decodes the API key into `$RUNNER_TEMP/private_keys/AuthKey_<KeyID>.p8` (Tauri wants a path, not the key contents), restricts it to mode 600, and rejects a value that does not decode to a PEM private key.
- Signing credentials are exposed as step-level environment variables, so the checkout, Node, Rust toolchain, and cache actions never see them.
- Post-build verification now asserts the signing authority is a Developer ID Application certificate and that the hardened runtime is enabled, then runs `xcrun stapler validate` and `spctl --assess` — the same check macOS performs at first launch.
- Both READMEs describe the notarized behaviour and scope the old Gatekeeper workarounds to the releases that actually need them.

## [1.28.5] - 2026-08-04

### Release Overview
- Update checks no longer hold the skills repository while they talk to the network, so an install, update, or relink started at the same time stops failing with "repository is busy" — and "check all updates" itself got substantially faster. Plus a round of tag-filter fixes for lists that could go silently empty with no way back.

### User-facing
- **"Skills repository is busy" during an update check is fixed** — Checking for updates asks each remote for its newest revision, which can take 30–57 seconds when the query is throttled. That entire round-trip ran while holding the central-repo lock, so anything you started meanwhile — install, update, relink — waited 20 seconds and then failed with `skills repository is busy`. All four check paths (check all, single skill, the tray's "check for updates", and each background auto-update round) now resolve remotes *before* taking the lock, which is then held only for the status write. (#315)
- **"Check all updates" is much faster** — Remotes were queried one at a time, so a single slow remote stalled the whole batch. They are now resolved concurrently (up to 8 at once) and deduplicated per remote: skills installed from different subdirectories of one monorepo cost one query in total instead of one each.
- **Deleting a tag's last skill no longer empties the list for good** — The tag's pill disappeared while its filter stayed active, so the list silently rendered empty with no visible filter left to turn off. Stale filters are now dropped automatically in My Skills, Workspace, and a project's detail page. (#318)
- **The same fix for "Untagged"** — That pill is conditional too, so filtering by Untagged and then deleting every untagged skill hit the identical dead end.
- **My Skills can clear its filters** — It was the only list without a reset control, so any filter combination matching nothing was a dead end. Its empty state now offers "Clear filters" whenever a filter is active.
- **Renaming a tag keeps your filter** — The filter followed the rename, then was dropped a moment later because the tag list refreshes asynchronously.
- **Switching projects no longer shows another project's skills** — A slow skill scan's response could land after you had already moved to a different project, swapping its skills in under the current route.

### Developer & Governance
- The batch update check is now two phases: resolve every distinct remote once — keyed by `(clone_url, branch)`, bounded at 8 concurrent `git ls-remote` calls — off the central-repo lock, then take the lock per skill only to write the status columns. `resolve_remote_revision` is safe to run concurrently: it shells out to `git ls-remote`, and its libgit2 fallback builds a fresh uuid-named bare repo per call.
- Splitting resolve from apply opened a race the merged PR did not cover: a reinstall keeps a skill's row and repoints its source (`update_skill_after_reinstall`), so a revision read from the old remote could be written against the new one. Every prefetched revision now carries the `(clone_url, branch)` it was resolved for, and the apply side re-derives that key from the freshly read record and discards anything that no longer matches.
- `check_skill_update_internal_with_remote` is network-free by contract — a skill with no usable prefetch is deferred to the next round rather than resolved inline, which would have put an `ls-remote` back under the lock at the check-TTL boundary. `check_skill_update_internal` is now `prefetch_skill_remote` plus that apply step, and its contract is that the caller does not hold the lock (only the CLI's `check` uses it).
- `pruneStaleTagFilters` returns the same Set reference when nothing is stale (avoiding a re-render loop), skips pruning while the skill list is empty (an empty list says nothing about which tags are valid), and counts tags carried by a loaded skill as available — which is what closes the rename window. `ProjectDetail`'s skill load gained the request-id guard `WorkspaceView` already used.
- Rust test suite at 401 passing, including new coverage for the prefetch key check, the failed-prefetch status write, and the concurrent resolution contract.

## [1.28.4] - 2026-08-04

### Release Overview
- Interface consistency pass: a skill card now looks and behaves the same on every page, Settings and Backup adopt the shared controls, and a skill with a pending update is no longer indistinguishable from an up-to-date one in multi-select.

### User-facing
- **The skill card is one card again** — My Skills, Workspace, and a project's detail page each drew the same object differently. All of them now share one layout: a fixed leading slot that holds the status dot, the drag handle on hover, or the multi-select checkbox (so the title never shifts), the name, an amber "update" pill when one is pending, and a switch pinned to the top-right. The grid card's floating hover toolbar — which used to cover the skill name — is gone; drag, update, and delete moved into a "…" overflow menu, and deleting now asks for confirmation instead of acting immediately.
- **A pending update stays visible while selecting** — In multi-select, the grid card hid the header update pill *and* suppressed the body badge, so a skill with an update looked exactly like one without. The badge now appears whenever the pill is hidden.
- **A partially enabled skill no longer reads as disabled** — On a project page, a skill whose variants are only partly enabled showed as fully off. Its status dot is now amber for that in-between state, and the whole card no longer dims.
- **Settings matches the rest of the app** — Row headings, help text, spacing, and dividers follow the same scale as every other page. Booleans that take effect immediately (tray icon, Git engine) are switches rather than checkboxes, language is a segmented control, and agent cards put their switch at the right edge and keep equal height whether or not the agent is installed. The redundant "enabled / disabled" pill is gone — the switch already says it; "not installed" stays, since the switch cannot express it.
- **Behavior change: the "default startup preset" setting is removed** — It overrode whichever preset was active on every launch. Startup now simply restores the preset you last had active.
- **Consistent corners across dialogs, sheets, and the sidebar** — Buttons, inputs, and navigation rows inside modals were noticeably squarer than the pages behind them; they now use the same radius scale.

### Developer & Governance
- The card rework introduces `CardActionMenu` (replacing the standalone `DeleteSkillButton`, which routed deletion outside `ConfirmDialog`) and three card tokens — `--color-border-faint`, `--shadow-card`, `--shadow-card-hover`. `ToggleSwitch` gained a `loading` prop so the agent toggle and Backup's auto-backup row keep their in-flight spinner; it replaced the last two private 28×16 switches with hardcoded emerald/zinc colors. An open card menu lifts its wrapper to `z-30`, because the card's hover transform creates a stacking context that would otherwise clip it.
- Settings' local `fieldClass` / `actionButtonClass` / `segmentedButtonClass` constants now compose `.app-input` / `.app-button-secondary` / `.app-segmented-button` instead of redefining them at different sizes and radii.
- Removing the default-startup-preset setting required deleting all three readers, not just the UI row: `ensure_default_startup_scenario` read `default_scenario` on every launch, so dropping only the frontend would have locked users into a preset with no way to change it. The CLI now falls back to the first preset. The stored settings row is left in place as inert data.
- Arbitrary radii across `src/` drop from 101 to 27; the remainder are Agent icon cells (spec'd at `rounded-[4px]`, and three drifted cells are corrected here) and `HelpDialog`'s deliberate `rounded-[28px]`.
- READMEs gained a Trendshift badge.
- Backend Rust suite at 393 passing; frontend `npm run build` clean.
## [1.28.3] - 2026-07-13

### Release Overview
- Windows-focused reliability patch: the app can no longer be bricked at launch by a half-finished central-library move, deeply nested skills install correctly on Windows, and several workspace, backup, and dark-theme fixes land alongside.

### User-facing
- **Windows: the app no longer fails to open after relocating the central library** — After moving the central library to another drive, an incomplete move could leave read-only Git pack files at the destination. The next launch tried to copy over them, hit "access denied (os error 5)", and the app died before any window or log appeared — it just wouldn't open. Migration now only ever moves into an empty destination; if it can't complete, the app keeps running against your existing library at its previous location (nothing is lost) and shows a banner explaining how to finish the move. A failed migration can no longer crash startup (#252).
- **Windows: installing skills with deeply nested paths no longer fails** — The app now declares long-path awareness in its manifest, so installing a skill whose files sit behind a long, deeply nested path no longer fails with "path too long" (works together with Windows' `LongPathsEnabled`) (#298, #299).
- **Sidebar presets reappear immediately after a sync or restore** — After cloning, re-cloning, syncing, connecting to GitHub, or restoring (including first-run restore), the preset list in the sidebar stayed empty until you restarted the app, even though the data had already been restored to the database. It now refreshes in place (#302).
- **Workspace cards count skills installed outside Skills Manager** — An agent's overview card counted only skills from the managed library, so an agent whose skills were installed by other means showed 0. The card now counts each agent's real on-disk skills, matching the per-agent detail badge (#287).
- **Dark-theme agent icons are visible again** — Monochrome-black agent icons (codex, roo_code) were invisible on dark backgrounds; they are now inverted under the dark theme (#279, #304).

### Developer & Governance
- `migrate_repo_if_needed` was rewritten to be infallible — it returns a decision (`Proceed` / `UseSource`) instead of an error, so a migration failure can never panic through the pre-window `.expect` in `run()`. Root cause: the crash only occurred when *overwriting* an existing read-only file, so migration now refuses any non-empty target (never blind-merging older source over newer data) and a fresh target makes the copy structurally incapable of overwriting a read-only pack. On failure it falls back to the intact source via a runtime base-dir override; detailed errors are deferred to `record_startup_error` and flushed once the logger exists (the pre-logger `log::error!` was a no-op); migration is skipped when a CLI base override is active. A grok review pass added two fixes: source/target are compared canonically (`fs::canonicalize`) so a cosmetic path difference — case, `8.3`, or a symlink — isn't taken for a real move and looped forever; and the fallback banner was reworded so it never tells the user to empty the path shown in Settings (which, under the override, is the live library). +6 Rust tests.
- The Windows long-path fix embeds a custom app manifest via `build.rs` (`app_manifest()` replaces Tauri's default, so the Common-Controls v6 dependency is re-declared); it is ignored on non-Windows targets. The workspace/backup/icon fixes (#302, #287, #279/#304) were codex (gpt-5.5) reviewed; follow-ups: conflict-resolution and background auto-backup completion also refresh presets/skills, and overview counts rebuild fresh so a failed scan falls back to the managed library.
- Backend Rust suite at 393 passing; frontend `npm run build` clean.

## [1.28.2] - 2026-07-10

### Release Overview
- Performance and correctness patch: faster startup and snappier actions, installing a specific skill can no longer pull in an entire repository by mistake, and the auto-update settings match the rest of the page.

### User-facing
- **Faster startup and snappier actions** — Launch no longer blocks on a full scan of every agent's skill directories; that reconciliation now runs in the background after the window is up. Project workspace scanning walks each skill's files once instead of twice, and the file watcher no longer fires a redundant full refresh in response to the app's own writes. Addresses the slow-startup / laggy-actions reports (#248).
- **Installing a missing skill errors instead of installing the whole repo** — Asking to install a specific skill whose name doesn't exist in the source (an upstream rename or removal, a stale index, or a typo) previously fell back to copying the entire repository as a single "skill", duplicating every skill it contained. It now fails with a clear "skill not found" error and installs nothing (#278).
- **Auto-update settings use segmented controls** — The "check interval" and "auto-apply" options on the Settings page were plain dropdowns; they now use the same segmented-button controls as the rest of the page (theme, sync mode, tray), so every option is visible at a glance (#241).

### Developer & Governance
- Startup-performance fix (#285) landed after three rounds of codex review: the stranded-target backfill moved off `setup()` into a post-window `spawn_blocking` gated by a candidate-set signature; project/workspace scanning collapsed two full directory walks per skill into one; and a 1.2s monotonic self-write mute window on the file watcher, refined to path-level muting plus a content-hash directory fingerprint so genuine external events are still delivered. +5 Rust tests.
- Install fix (#280) makes `find_skill_dir` bail when a requested `skill_id` matches nothing, preserving the container/root fallback only for the `skill_id == None` enumeration flow; a read-only codex review confirmed no caller regressions, and a follow-up added — then strengthened after a second codex pass — a regression guard for the legitimate root-frontmatter-name match.
- The README Star History chart is now self-hosted (`scripts/gen-star-history.py` plus a bundled font) instead of embedding the third-party image.
- Backend Rust test suite at 387 passing; frontend `npm run build` clean.
## [1.28.1] - 2026-07-05

### Release Overview
- Hardening patch from the first real-world multi-device sync: legacy leftovers from older app versions no longer permanently block merging, sync failures show their actual reason, and the Backup page says "sync" instead of "back up" when remote updates are involved.

### User-facing
- **Legacy leftovers no longer block syncing** — Libraries that were backed up by older app versions could carry invisible remains (skill folders without metadata, half-written temp files committed long ago). The very first real two-device merge hit exactly this and failed permanently with an opaque error. Merging now cleans temp junk out of the merged result automatically and tolerates pre-existing unmanaged folders — they sync along untouched; only inconsistencies a merge itself would introduce still abort.
- **Failure cards show the real reason** — Sync errors previously displayed only the outermost summary ("object merge aborted") while the actual cause stayed hidden; the full error chain now reaches the Backup page, making failures diagnosable without log spelunking.
- **"Sync Now" instead of "Back Up Now"** — With "local changes: 0 · remote updates: 1" the button said "Back Up Now", reading like a push that might overwrite the remote. The pending state now distinguishes its three situations: remote-only updates get their own title ("Updates from your other devices"), an explicit "nothing here is uploaded or overwritten" description, and a "Sync Now" button; mixed states say that syncing merges per skill and neither side overwrites the other.

### Developer & Governance
- Plan-stage input self-heal: residual files inside the managed metadata namespace that the app never writes (`*.tmp.*` atomic-write leftovers, non-JSON strays) are dropped from the merged tree; every commit path also deletes such leftovers from the working tree first — a push-only machine never runs the reconcile cleanup, which is how one got committed in the first place.
- Validator rule 4 gains a grandfather set: skill dirs already unclaimed in either merge input are tolerated (viewpoint-independent: the union of both tips); the merged tree stays strict about orphans a merge would introduce. Input-tip validation (old-client checks) additionally tolerates committed metadata junk via the new `validate_input_tip`.
- `classify_git_chain` preserves the full anyhow error chain (`{:#}`) for all backup command errors.
- A codex review of the incident fixes surfaced two gaps, both fixed: the old-client tip validation still hard-failed on committed temp files, and the legacy-dirt integration test silently lost its "junk already in history" topology because the app's own commit path now cleans temp files — it commits via raw git now and was mutation-verified (disabling the plan-stage drop makes it fail). Backend tests: 377.
## [1.28.0] - 2026-07-04

### Release Overview
- Backup becomes true multi-device sync: changes back up automatically and flow between your devices hands-free, merges understand skills instead of text lines, and a conflict never blocks a sync or overwrites your work — it waits for your decision with a safety snapshot behind every choice.

### User-facing
- **Automatic backup** — A couple of minutes after you stop editing, changes are committed and uploaded in the background; quitting the app saves locally first and the next launch uploads it. A new Backup-page toggle controls it (on by default), and a failed run stays visible as a status card with a plain-language reason instead of a vanishing toast.
- **Hands-free two-way sync** — When another device pushed changes, the background round now merges them in and pushes back automatically — connected devices converge without anyone clicking Sync. Manual "Back Up Now" still works anytime.
- **Skill-aware merging** — Syncs now merge per skill instead of per text line: renaming a skill on one machine combines cleanly with editing its content on another, deletions propagate only when the other side didn't touch the skill, and metadata always moves together with its folder.
- **Conflicts wait for you instead of blocking** — If the same skill was edited on two devices at once, everything else syncs normally; that skill keeps your local version and appears under "Needs attention" on the Backup page and as an amber badge on its Library card. Choose keep mine / use remote / keep both (the remote copy lands as a normal skill named after its device) — a safety snapshot is taken before any choice, so every decision is undoable. While a conflict is open, remote changes to that skill pause automatic sync; everything else keeps flowing.
- **Backups signed by device** — Each device gets a name (editable on the Backup page); backup history and merge summaries show which device made each change, so "yesterday 22:14 · Work Laptop · 3 skills updated" reads like a timeline.
- **Sync races resolved silently** — Backing up while another device pushes at the same moment no longer surfaces as a scary "needs recovery" error: the whole sync runs as one transaction that automatically refetches, re-merges, and retries the upload.
- **Oversized skills stay local** — Skills over 100 MB are excluded from backup by default (kept fully usable on this machine, labeled on the Backup page). Skills already backed up are never silently removed; shrink an excluded skill and it re-enters the backup automatically.
- **Fuller disconnect options** — Alongside "Disconnect this machine", the Backup page now offers "Revoke authorization" (opens the right GitHub page for how you connected, then disconnects locally) and a danger-zone "Delete remote backup" routed through GitHub's own type-the-name confirmation.
- **Reconnect in one click** — When the backup fails because the GitHub authorization was revoked or expired, the status card now offers "Reconnect GitHub" to run the sign-in again in place.
- **Protection against old app versions** — If an older Skills Manager wrote to the same backup, syncing detects it: harmless writes proceed with an upgrade reminder, unsafe line-level merges are blocked with the device named, and repositories never touched by a new version keep the old sync behavior unchanged.

### Developer & Governance
- New `core/merge` engine (merge-engine design v4, four codex design reviews): component-level three-way decisions (content / path / attrs), canonical metadata rebuild for byte-identical convergence (tree-OID-equal merges on both devices), viewpoint-free path-collision reassignment with pending placeholders, and a strict merged-tree validator that aborts with zero changes on any invariant violation.
- Pending conflicts derive from commit trailers (`Skills-Manager-Conflicts` / `Resolved`) so they replicate via push/pull and survive re-clones; hidden refs pin the counterpart version against GC with a staging→promote protocol; a crash-safe apply sequence (pre-merge/applying anchors) plus a startup recovery that settles the working tree and rescues user edits into snapshot tags.
- Protocol markers (`.skills-manager/protocol.json` + commit trailer) ride every app commit, powering two-tier old-client detection with a legacy fallback; the app's own line merges (escape hatch and legacy path) are stamped so other devices don't misattribute them.
- The object merge is the default engine with `merge_engine=system` as the opt-out; the GUI sync and CLI `git pull` share one gated path, and a new one-lock `git_backup_sync` command replaces the frontend commit/pull/push orchestration (push rejections retry fetch+merge up to 3×).
- Two codex code reviews on the implementation (6 + 5 findings): fixed a checkout-rollback crash window, stale conflict pointers after offline re-declarations, UseRemote nested-path data loss, oversized-exclusion gaps in init/restore/shrink paths, and unknown-auth-method revocation; declined findings are documented with rationale (and one pinned by an empirical test).
- Fixed a latent reindex bug: path reassignments between skills (rename chains after merges) could trip the `central_path` UNIQUE constraint mid-loop; rows now park on placeholders first.
- CLI gains `git prune-sync-refs` to clean `refs/skills-manager/*` copies that mirror-style pushes uploaded to the remote; SQLite migration v7 adds the rebuildable `pending_conflicts` projection.
- Backend test suite grows from 304 to 375 (decision matrix, tree-OID convergence, two-repo integration incl. the R3 counterexample, crash-recovery branches, protocol violations, damping, oversized exclusion); README backup section and the in-app help rewritten for the redesigned product.
## [1.27.0] - 2026-07-03

### Release Overview
- Backup redesign Phase 2: connect your backup by signing in with GitHub — no repository setup, no tokens to paste, no git knowledge required.

### User-facing
- **Sign in with GitHub** — The Backup page's new primary connect path: click once, enter an 8-character code in the browser, and the app does the rest — creates a private `skills-manager-backup` repository (name adjustable), stores the sign-in credential in the system keychain, and then either restores your existing backup or pushes the first one. The credential never appears in any file, and the app never sees your GitHub password.
- **Personal access token as the advanced option** — Prefer a token, or need it as a network fallback? An "advanced" toggle in the same panel accepts a PAT with the same automatic repository setup, plus a pre-filled token-creation link. Network errors during sign-in point here explicitly.
- **Public-repository warning** — Repositories the app creates are always private; if you connect a pre-existing PUBLIC repository, a warning now explains what that exposes and how to change the visibility on GitHub.
- **Built-in Git engine (experimental)** — A new Settings toggle routes the backup's HTTPS network operations (fetch, push, clone, remote checks) through the app's built-in Git engine: no system git required, credentials injected in memory from the keychain. Default off; SSH and custom remotes always use system git; switch back anytime.

### Developer & Governance
- New `core/github_api.rs`: minimal GitHub REST client (token validation, find-or-create private repo, device flow start/poll) with stable error markers mapped to plain-language copy; honors the app proxy setting. Both device-flow endpoints verified against the live OAuth client id.
- The OAuth App client id ships in the binary by design (public identifier, device flow enabled); there is deliberately no client secret. On authorization the OAuth token completes the entire connect in the backend — it never reaches the webview.
- New `core/git2_engine.rs`: network-operations-only scope, keychain credentials via the git2 callback (2-attempt cap), errors normalized to system git's vocabulary so the existing UI error mapping and recovery routing work unchanged; push parity (tracking ref + upstream config) covered by local bare-repo roundtrip and non-fast-forward rejection tests.
- Engine preference syncs from settings at every network command entry; a failed built-in-engine clone cleans its partial target so retries don't wedge.
- Windows test fix: platform-correct `file:///C:/...` URLs in the git2 engine tests.

## [1.26.0] - 2026-07-03

### Release Overview
- First installment of the backup redesign (cluster #24 / #264): a dedicated Backup page, restores that are always undoable, and access tokens moved out of files into the OS keychain.

### User-facing
- **New "Backup" page** — A sidebar entry that gathers everything backup-related in one place: connection status, Back Up Now, snapshot history with one-click restore, a clear list of what is and isn't backed up, and Disconnect. The Library toolbar's backup controls collapse into a single status dot that links here; the Git URL field in Settings remains as an advanced entry.
- **Restore is always undoable** — Before restoring any snapshot, the current state (including unsaved edits) is first saved as a visible snapshot of its own and shown in the history; a failed restore rolls back to it automatically. The old "commit or sync before restoring" blocker is gone.
- **Access tokens leave your files** — Tokens embedded in backup URLs (`https://user:token@host/...`) are automatically migrated into the OS keychain (macOS Keychain / Windows Credential Manager / Linux Secret Service): `.git/config` and the app database are rewritten to the credential-free URL and the connection is re-verified, with a full rollback if any step fails. Newly saved or cloned URLs are sanitized the same way. Git receives credentials in memory only — tokens no longer appear in any file or log.
- **Disconnect also removes this machine's credential** — Disconnecting deletes the stored keychain credential along with the remote configuration. Remote data and other devices are unaffected.
- **Clearer status language** — The pending state now says how many skills have unbacked changes, and a failed backup stays visible as a red status card with a plain-language reason and a Retry button instead of a vanishing toast.
- **First-launch restore** — On a fresh install with an empty library, the app asks up front: start fresh, or restore from a backup? Pasting the backup repository URL brings everything over (#193/#140 lesson: the restore entry must not be buried in a toolbar).
- **Size warnings** — The Backup page warns when a single skill folder exceeds 100 MB or the whole backup exceeds 1 GB (warn-only for now; oversized skills are still included).

### Developer & Governance
- New `git_credentials` core module: keyring v3 (`apple-native` / `windows-native` / `sync-secret-service` with vendored libdbus), URL userinfo parsing, and a static askpass script that only echoes environment variables — no secrets on disk.
- New commands `git_backup_sanitize_remote_url`, `git_backup_migrate_credentials`, `git_backup_size_report`; `git_backup_set_remote` returns the sanitized URL and `git_backup_restore_version` returns the safety-point tag. App startup runs the credential migration idempotently in the background.
- Backup-redesign Phase 1 acceptance is now automated: #244 (status stays in-sync across a simulated restart), #260 (disconnect clears origin and setting, idempotent), migration rollback leaves no half-migrated state, restore safety point captures dirty edits, and URL credential parsing — 304 tests total.
- `test.yml` gains a Linux cargo-check job so Linux-only compile breaks (e.g. keyring's vendored libdbus) surface on push instead of at release time; previously Linux was only compiled by the release workflow.
- Git error mapping extracted from the Backup page into `lib/gitErrors.ts`, shared with the first-run dialog; backup proposal Phase 1 status updated in `docs/backup-redesign-proposal.md` §7.

## [1.25.2] - 2026-07-03

### Release Overview
- A data-trust patch for the two top-ranked P0 issues: project workspaces finally honor symlink mode, and a broken central-library config no longer silently presents as an empty library.

### User-facing
- **Project workspaces now honor symlink mode** — Installing a skill into a project workspace, or updating it from the center, always copied files no matter what the sync-mode setting said; these paths never requested a symlink, which is why the v1.23.1 Windows junction fix never helped and macOS was affected too. They now follow the sync-mode setting exactly like the global workspace, reusing the same platform fallbacks. Updating also refuses to overwrite a project copy that has unsynced local edits, mirroring the global-workspace protection. Note: project symlinks point at this machine's central library and won't travel with the repo — the sync-mode setting description now says so (#225, #202).
- **A broken central-library config no longer looks like losing every skill** — When `repo-config.json` was unreadable, corrupt, or contained an invalid path, the app silently fell back to the default location and created a fresh empty library there, presenting as "the library was rebuilt, all skills gone" while the data still sat at the configured path. Settings now shows a warning banner explaining the fallback and that the data is still at the previously configured location (#228 follow-up report).
- **Safer install/update guardrails** — The copy-overlap guard now rejects a source that cannot be resolved (missing or dangling symlink) and mutual source/destination containment before any destructive step runs, hardening local-skill updates against data loss (#199 hardening).

### Developer & Governance
- Central-repo config loading now distinguishes missing / valid / invalid states; new `get_central_repo_warnings` command feeds the Settings banner.
- The legacy `.agent-skills` migration ran after directory creation had already made its condition false (dead code since the ordering changed); it now runs first. Also removed a `home_dir().unwrap()` on that path.
- Global local-skill updates (`update_agent_local_skill_from_center`) follow the sync-mode setting as well.
- 7 new unit tests: guard edge cases (missing/dangling source, mutual containment), hashing through a symlinked root, and config three-state loading. Root causes and fix plans were adversarially reviewed (codex, read-only sandbox) before implementation.

## [1.25.1] - 2026-07-03

### Release Overview
- A backup-trust patch: sync status no longer misreports "central is newer" after a restart, and the Git backup remote can now actually be disconnected.

### User-facing
- **Sync status stays consistent across restarts** — Uploading a skill to the central library and restarting the app no longer flips the project-workspace status from "in sync" to "central is newer". Reindexing now preserves a skill's timestamp when its content is unchanged (#244).
- **Disconnect Git backup** — Settings → Git Sync Configuration now has a Disconnect button that removes the remote configuration from this machine; local skills and the remote repository are kept. Previously a cleared remote URL always reappeared on reopen because the UI backfilled it from `.git/config` — the saved setting is now the single source of truth (#260, also resolves the "cannot reset configuration" part of #108).
- **Copy consistency** — Backup-related copy now consistently refers to the "Library" page (previously "My Skills").

### Developer & Governance
- New `git_backup_remove_remote` Tauri command: idempotently removes the git origin and clears the saved remote URL setting, so a retry after a partial disconnect converges.
- Two new unit tests cover the disconnect path (origin removal is idempotent; succeeds on a non-repo directory).

## [1.25.0] - 2026-06-19

### Release Overview
- This release adds global tag rename and delete from the skill filter bar via a right-click context menu.

### User-facing
- **Right-click tag management from the filter bar** — Right-click any tag pill in the filter bar to open a context menu with Rename and Delete options.
- **Rename tags globally** — The Rename action opens a modal dialog, applies the new tag name to all skills, and updates any active filters automatically.
- **Delete tags globally with confirmation** — The Delete action asks for confirmation before removing the tag from all skills.
- **Cleaner filter pills** — The previous hover-icon design (✏️/🗑️ on each pill) has been removed; left-click still filters by tag as before.

### Developer & Governance
- Added `src/components/TagRenameDialog.tsx` for the modal rename dialog.
- The backend `rename_tag` / `delete_tag` SQLite commands were already shipped in v1.24.0; this release wires them into the redesigned filter-bar UX.
- Added `tagName` and `manageHint` i18n keys to English, Simplified Chinese, and Traditional Chinese.

## [1.24.0] - 2026-06-18

### Release Overview
- A new built-in agent: OMP Agent (oh-my-pi) now ships out of the box, with skills syncing to oh-my-pi's native user- and project-level skill paths.

### User-facing
- **OMP Agent (oh-my-pi) is now a built-in agent** — oh-my-pi ships out of the box with its own icon. User-level skills sync to `~/.omp/agent/skills`, and project-level skills to `<repo>/.omp/skills` — matching oh-my-pi's native skill discovery, whose project-scope path drops the `agent` segment. OMP Agent is listed under the "more agents" section in Settings and sits after the mainstream coding agents in the default agent order (#235).

### Developer & Governance
- Added the `omp_agent` tool adapter with asymmetric default paths (user `~/.omp/agent/skills`, project `<repo>/.omp/skills`) per oh-my-pi's `native` discovery provider; it is placed after `opencode` in `DEFAULT_PRIORITY_ORDER` and excluded from `MAINSTREAM_AGENT_KEYS`. Unit tests cover the adapter's default paths and the new-agent insertion order for existing users.
## [1.23.2] - 2026-06-17

### Release Overview
- A sync-accuracy fix: copy-mode skills that contain Python scripts no longer get falsely flagged "center changed" after their scripts run, because compiled-Python artifacts are now excluded from skill content hashing.

### User-facing
- **Running a skill's Python scripts no longer marks it as out-of-sync** — For skills deployed in copy mode, executing their Python scripts created `__pycache__/*.pyc` bytecode caches inside the agent's copy. Those cache files were folded into the skill's content hash, so the copy diverged from the central library and the skill stayed flagged "center changed" until a manual re-sync. `__pycache__` directories and `*.pyc` files are now excluded from content hashing (and from the source-diff view), so a skill keeps reading as in-sync after its scripts run. Symlink-mode skills were never affected, since the deployed link and the library are the same files.

### Developer & Governance
- `content_hash` now ignores `__pycache__` and `*.pyc` through the shared `list_content_files` enumeration, so the update badge and the source-diff stay consistent; added unit tests covering both a `__pycache__` directory and a loose `.pyc` file.

## [1.23.1] - 2026-06-10

### Release Overview
- A Windows link-mode rescue release: when Windows blocks symlink creation (no admin rights, Developer Mode off), skills now sync as directory junctions instead of silently degrading to full copies. Also adds a CI job that finally runs the Rust test suite on macOS and Windows.

### User-facing
- **Symlink mode now works on Windows without Developer Mode** — Creating real symlinks on Windows requires admin rights or Developer Mode, so for most users the "symlink" sync mode silently fell back to copying every skill into each agent's folder, ballooning disk usage for large skills. When a symlink cannot be created, Skills Manager now creates a directory junction instead — junctions need no privilege on local NTFS volumes and stay live-linked to the central library exactly like symlinks. Full copy remains only as the last resort, e.g. for WSL targets (`\\wsl.localhost\...`), which Windows cannot link to from user mode (#126, #38). Note: targets that already degraded to copies are not converted automatically — trigger a manual re-sync (or update the skill) to switch them to junctions.
- **Dangling directory links are now removed correctly on Windows** — Deleting a synced skill whose directory symlink/junction pointed at an already-removed source used to fail silently and leave a broken link behind; removal now classifies links by their own metadata instead of following them.

### Developer & Governance
- New `Test` CI workflow runs `cargo test` on macOS and Windows for every push/PR touching `src-tauri/`, so `cfg(windows)` code paths (symlink/junction sync, removal) are finally exercised automatically; a `taskkill vctip.exe` step keeps the Windows post-job cache save from flaking.
- Skill content hashes now use `/` path separators on Windows too, so identical skill content hashes identically across platforms; existing Windows hashes recompute once on next sync.
- Fixed the pull-conflict git test to pin the bare remote's initial branch to `main` — CI runners have no global `init.defaultBranch`, which left the cloned repo on an unborn branch and broke the test everywhere except dev machines.
## [1.23.0] - 2026-06-06

### Release Overview
- A release centered on cleaner skill/preset boundaries: installing a skill now only adds it to the central library instead of silently joining the active preset, and preset exports and agent ordering respect which agents are actually enabled. Also adds Grok as a built-in agent.

### User-facing
- **Grok is now a built-in agent** — Grok ships out of the box with skill paths at `~/.grok/skills` and `<repo>/.grok/skills`, slotted right after Codex in the default order and the Settings agent group, with its own icon.
- **Installing a skill no longer auto-adds it to the active preset** — Installs now only add the skill to the central library. Previously each install was silently added to whichever preset was active and synced to your agents; because the active preset drifts (creating a preset auto-activates it, deleting the active one picks a replacement, startup restores the default), skills leaked into unintended presets and had to be removed by hand. To enable an installed skill, add it to a preset (or install it to an agent) explicitly — matching the CLI, which already behaved this way (#213).
- **Preset exports target only enabled agents** — Exporting a preset to a project now writes to agents that are both installed and enabled, instead of also touching disabled ones, so a disabled agent no longer receives preset skills (#206).
- **Newly added agents keep their canonical order** — For users who already have a saved agent order, a newly registered priority agent (such as Grok) is now inserted right after its predecessor in the default order instead of being appended at the bottom.

### Developer & Governance
- All five desktop install paths now pass `None` to `store_installed_skill_unlocked` instead of the active scenario, and the batch-import "already exists" branch no longer re-adds skills to the active preset; the function's `Option` parameter is retained for the CLI's `--sync` / `--sync-preset` (#213, #214).
- Collapsed the duplicated `installed && enabled` agent-filter predicate (`getDefaultExportAgents`, `initialSheetAgents`, `presetBarAgentKeys`) into a single `enabledInstalledAgentKeys()` helper so the availability rule cannot drift between call sites (#206).
- `merge_order` now inserts a new priority agent right after its predecessor in `DEFAULT_PRIORITY_ORDER` (non-priority agents still append), with unit tests for fresh install, new-priority insertion, and non-priority append.
- Added video intro links (YouTube + Bilibili) to the README.
## [1.22.5] - 2026-06-01

### Release Overview
- A Git-sync reliability release: the very first backup to a fresh remote now actually uploads instead of silently reporting "Up to date", conflicting edits from two machines recover gracefully instead of wedging the library, and Git operations are now logged so sync problems can be diagnosed. Built-in agents also gain editable project skill paths.

### User-facing
- **First backup to a new remote now uploads** — Setting up backup against a freshly created empty repository used to commit everything locally but never push, so Sync reported "Up to date" while the remote stayed empty. The first sync now correctly performs the initial push (setting up upstream tracking), so a new remote is populated as expected (#162, #179, #116).
- **Sync conflicts recover instead of breaking the library** — When two machines edited the same skill and both synced, the merge conflict left the repository in a stuck state that blocked all future syncs (and could even prevent the app from loading). Sync now rolls back the failed merge automatically and offers a one-click "re-clone from remote" recovery, with skills that exist only locally preserved (#169).
- **Built-in agents get editable project skill paths** — The per-project skills path (and reset-to-default) that was previously only available for custom agents now works for built-in agents too. Each path row exposes edit/reset actions on hover for both the global and project paths.

### Developer & Governance
- Fixed the sync push gate in `handleGitSync`: a `no_upstream` repo reports `ahead = 0` (there is no `@{upstream}` to diff against), so the old `committed || ahead > 0` condition skipped the first push entirely. It now also pushes when `upstream_health === "no_upstream"`, relying on the backend `push -u` path to establish tracking.
- Added structured logging across the Git backup subsystem (`init`/`set_remote`/`commit`/`push`/`pull`/`snapshot`/`restore`/`clone`/`reclone`) at INFO, with a single WARN failure chokepoint in `run_git_checked`; remote URLs are redacted. Previously the subsystem emitted no logs, leaving "sync silently did nothing" reports undiagnosable.
- `pull_unlocked` now runs the merge via `run_git` and, on conflict, logs a warning, runs best-effort `git merge --abort` to clear the conflicted tree and `MERGE_HEAD`, then bails with a recognizable `SYNC_CONFLICT` error; the frontend routes that to the recovery dialog (re-clone only for conflicts). Regression tests cover first-push-to-empty-remote and the two-sided conflict abort.
- Built-in agent project-path overrides persist in a new `custom_tool_project_paths` setting (an empty value or one equal to the built-in default clears the override); the Settings path UI was unified so global and project rows share the same right-aligned hover actions.
## [1.22.4] - 2026-05-30

### Release Overview
- A fix release that restores the missing delete/manage button after uploading a global-workspace skill to the central library, and makes the "update available" badge agree with what the Diff tab actually shows.

### User-facing
- **Uploaded skills get their delete button back** — Uploading a skill from the Global Workspace to the central library used to leave the card with no actions at all: the skill was synced but unmanaged, so neither a delete nor a re-upload button appeared. Newly uploaded skills are now registered as managed targets, and a one-time startup repair restores the button for skills that were already stranded by the earlier behavior.
- **Update badge and diff now agree** — The "update available" badge hashed the whole skill directory, but the Diff tab only compared the main `SKILL.md`, so a change inside `references/`, `scripts/`, an added/removed file, or an exec-bit flip would flag an update yet show an empty diff. The Diff tab now reports per-file changes across the entire skill directory, so the badge and the diff always match.

### Developer & Governance
- Uploading a local agent skill to the center now reuses the regular `sync_single_skill_to_tool` path so the adopted skill becomes a managed target consistent with every other managed skill; the freshly inserted skill row is rolled back if target registration fails.
- Added a `backfill_stranded_agent_targets` startup repair that scans each installed, enabled agent for center skills whose `source_ref` points at an agent skills dir but lack a target. It matches strictly by `source_ref` (never content hash, to avoid adopting look-alikes) and only repairs skills the workspace classifies as `in_sync` (since the sync rewrites the agent artifact from central). The pass is idempotent and short-circuits on a cheap pre-check once everything is targeted.
- Shared one file-enumeration helper (`content_hash::list_content_files`) for both hashing and diffing so their scope can never drift, and added a `get_skill_source_diff` command returning per-file entries (added / removed / modified; text / binary / too_large / permission_only); the Diff tab renders `SkillSourceDiffViewer` per changed file, lazily loaded on open.
- Documented the macOS 15 Gatekeeper "could not verify this app is free of malware" dialog in the README, with a screenshot and the steps to open the app anyway.
- CI: skip the rust-cache save step to avoid false-positive failures on Windows release builds.
## [1.22.3] - 2026-05-30

### Release Overview
- A small fix release that keeps each project's agent buttons readable in the skill detail panel when a project targets many agents.

### User-facing
- **Agent buttons no longer overflow the card** — In a skill's detail panel, projects that target many agents used to push the per-agent add/installed buttons past the card edge, where they were clipped. The buttons now sit on their own line below the project name and wrap as needed, so both the project name and every agent button stay visible (#188, #189).

### Developer & Governance
- Restructured the project row in `SkillProjectsSection` from a single horizontal flex line to a two-line stack (name + wrapping chip row), dropped the `shrink-0` that prevented `flex-wrap` from triggering, left-aligned the chips under the project name, and cleaned up the leftover indentation in the chip map block.
## [1.22.2] - 2026-05-28

### Release Overview
- A maintenance release that fixes a startup crash and makes skills visible to the Codex CLI again.

### User-facing
- **Codex skills are visible again** — Skills now deploy to `~/.codex/skills/`, which is where the Codex CLI actually reads user-level skills. Earlier builds wrote them to `~/.agents/skills/`, so installed skills never showed up in Codex; that path is kept as a discovery fallback so existing installs still surface in the Codex tab (#182).
- **No more startup crash from stale presets** — Fixed a foreign-key panic that could crash the app on launch when a preset still referenced a skill that had been deleted. Stale memberships are now skipped (and logged) during reindex instead of aborting startup (#170).

### Developer & Governance
- Sync logging is quieter and more useful: dropped the spurious `package-lock` peer-marker noise and now warns when a stale preset membership is skipped, with a regression test covering memberships that point at a missing skill or preset.
- Reworked both CHANGELOG files and the release-notes template around three audience-aware sections (Release Overview / User-facing / Developer & Governance), replacing the old Added/Changed/Fixed/Removed split.
- Release notes are now assembled with auto-injected metadata — release date, the previous-tag→current-tag compare URL, and a verification block — and an awk pass strips any empty section so half-filled entries can't leak placeholder headings.

## [1.22.1] - 2026-05-22

### Release Overview
- This release cleans up two confusing status indicators so the Library cards and Settings agent toggle are readable at a glance.

### User-facing
- **Library card status indicator** — Removed the small circle in the top-left of each Library skill card. It conflated "synced to any agent" with preset membership, which the green left border already shows; per-agent sync status remains in the bottom-right agent dots.
- **Discoverable agent toggle in Settings** — The tiny status icon next to each agent has been replaced with a macOS-style switch (green = enabled, gray = disabled). The previous icon looked like a status badge, so users didn't realize they could click it to enable or disable an agent.

## [1.22.0] - 2026-05-21

### User-facing
- **Skill auto-update** — New **Settings → Skill Auto-Update** section. Pick a background check frequency (hourly / every 6 hours / daily) so the "update available" badge stays current while the app is open, and optionally enable **Apply updates automatically** to pull and apply detected upstream updates without a manual click — off by default; when off, updates are only flagged in the Library. The redundant in-Settings "Check Now" button was removed, since the Library toolbar already has "Check All".
- **Lobster Agents** now form their own group in the sidebar, separate from coding agents.
- Applying a preset from the tray menu is no longer blocked while a skill update check is running.
- **Presets are curation labels** — Adding or removing a skill from a preset no longer immediately changes what is deployed to your agents; deployment happens only when you explicitly apply a preset.

### Developer & governance
- Reworked the preset model around curation-label semantics: membership edits are decoupled from disk sync, with explicit batch apply modes and a workspace-scoped tray apply path.
- The background auto-update scheduler polls every 15 minutes to honor the shortest (hourly) interval and to pick up settings changes promptly.
- Tray preset-apply and update-check use independent locks so the two operations no longer block each other.

## [1.21.0] - 2026-05-18

### Added
- **Add from Library sheet** — In any workspace, click **+ Add Skills** to open a unified picker: search your central library, toggle target agents with always-visible chips (with select-all / clear shortcuts), and batch-add multiple skills in one click.
- **Untagged filter pill** in the Library tag-filter row to quickly surface skills that haven't been tagged yet.
- **Delete from agent cards** — In **Global Workspace**, skills that only live inside an agent's directory (not linked from the central library) can now be deleted right from the card. In **Project Workspaces** the per-card delete button is always visible instead of hover-only.
- **Activity log bundled with Export Logs** — Install / remove / update / sync operations are recorded locally, and **Settings → Export Logs** now packages them together with recent log files into a single zip — much easier to attach when filing an issue.
- **Startup timing diagnostics** added to logs to help track down slow Windows launches (#153).

### Changed
- **Dashboard refocused on library-wide state** — The hero replaces the old "Current Preset: …" framing with total library skills, sync coverage, and the actual count of installed-and-enabled agents. Recent activity now pulls from all managed skills.
- **Faster Copy-mode sync** — Skip the per-file rewrite when the source hash hasn't changed; large libraries (especially on Windows) now resync noticeably faster (#153).

### Fixed
- **Global Workspace agent reload could get stuck** — A stale "loaded agent" reference is now cleared on cleanup so switching agents always re-fetches.
- **Project Workspace skill toggles** behave more reliably after changing the target agent set.

## [1.20.0] - 2026-05-18

### Added
- **`skills-manager-cli` write commands** — the CLI now lets agents fully manage skills: `install` (local path / git URL / `owner/repo[@skill]` shorthand), `update`, `check`, `remove`, `sync`, `search` (skills.sh marketplace, no API key), `adopt` (pull existing skills from agent directories into the central library), and `tag add/remove/list`. Every command supports `--json`; `remove`, `sync`, and `adopt` support `--dry-run`. `remove` always requires `--yes`.
- **`presets add-skill` / `remove-skill` CLI commands** — manage which skills belong to a preset from the command line.
- **`presets deactivate` CLI command** (with `close` / `stop` / `off` / `disable` aliases) — close a preset and tear down its sync targets. When the closed preset is the active one a replacement is applied automatically; when it isn't, the active preset is re-synced so any shared skills keep their sync targets.
- **`manage-skills` skill** (`assets/manage-skills/SKILL.md`) — drop into `~/.claude/skills/` so Claude Code (and other agents) prefers `skills-manager-cli` over installing skills directly into one agent's directory.
- **Cmd/Ctrl+R in the app** — refresh skills, presets, and agent status without restarting (ignored while typing in an input).

### Changed
- **User-facing scenario terminology is now preset terminology** — Tauri commands (`apply_preset_to_default`, etc.), CLI subcommands (`skills-manager-cli presets ...`), CLI JSON fields (`preset_id` / `preset_name`), frontend types, and i18n keys now consistently use `preset`. The CLI keeps `scenarios`, `--scenario`, and `--sync-scenario` as hidden backward-compatible aliases for one release. Internal Rust types, the SQLite schema, and Git Backup metadata still use `scenario` for compatibility.
- **Enable/disable a skill by preset membership** — `presets add-skill` / `presets remove-skill` are now the supported way to include or exclude a skill from sync. The legacy `enabled` flag is no longer consulted when computing what to sync.
- **Sidebar preset selection sticks across external switches** — when the CLI or tray menu switches the active preset, the sidebar only follows if you were already viewing the previous active preset. A preset you're browsing manually is no longer yanked away.

### Deprecated
- **`skills enable` / `skills disable` CLI** — both are now no-ops that print a deprecation notice. Use `presets add-skill` / `presets remove-skill` instead.

### Fixed
- **`presets close <non-active preset>` no longer breaks the active preset's sync** — previously closing a non-active preset removed sync targets for any skill it shared with the active preset; the active preset is now re-synced afterwards.
- **`skills disable` no longer secretly re-enables the skill** — the deprecated command used to flip the legacy `enabled` flag back to `true`, the opposite of what was asked. It now leaves the flag alone.

### Removed
- **SkillsMP AI search** — the third-party `skillsmp.com` integration (API key in Settings, "AI Search" toggle in Install Skills, the `search_skillsmp` Tauri command) has been removed. The free skills.sh marketplace and its keyword search remain. The SkillsMP service was not used by any major agent ecosystem and added a paid third-party dependency without unique value.

## [1.19.3] - 2026-05-17

### Added
- **Report Issue button (Settings → About)** — one click copies app version, OS, enabled agents, UI language, and a smart excerpt of recent logs to the clipboard, then opens a pre-filled GitHub issue template so you just paste and submit.
- **Export Logs button (Settings → About)** — bundles the most recent log files (with sensitive paths and tokens sanitized) into a zip in your Downloads folder and reveals it in your file manager so you can drag it straight into an issue.
- **Crash banner on next launch** — if the previous session crashed, Settings → About now shows a red banner with a one-click report button so unexpected exits don't go unnoticed.
- **GitHub issue templates** — bug reports and feature requests now have lightweight bilingual templates that guide you to use the buttons above.

### Changed
- **Production builds now write a log file** (Info level, 5 MB × 3 rotation). User home paths, git credentials, tokens, and email addresses are sanitized before anything is exported or copied. Repeated noisy lines are collapsed so important events stay visible.

### Fixed
- **Runaway git-fetch loop that pinned CPU at 100%+ and could freeze the window** — a self-driving fetch loop (refresh → fetch → file-watcher → refresh) has been cut; on some macOS setups this also presented as the skill preview going black and only `⌘Q` being able to close the app (#144, #69, #151, #150).
- **Tray icon visible on Windows / Linux** — the previous all-white tray icon disappeared on light Windows taskbars; non-macOS platforms now use a colored variant while macOS keeps the template-style white icon (#154, #149).



### Fixed
- **Codex skills now use the official `~/.agents/skills` location** — Codex reads user-level skills only from `~/.agents/skills` per its official docs, but skills-manager was deploying to `~/.codex/skills` (which Codex never reads) and not scanning `~/.agents/skills`. Both deployment target and discovery are now corrected; skills already at the old `~/.codex/skills` remain visible for backward compatibility (#143, #147).
- **GitHub Copilot also scans `~/.agents/skills`** — in addition to the existing `~/.copilot/skills` (#147).
- **Real error message on local install failure** — `[object Object]` no longer shows in the toast when an install fails; the actual error is displayed (#101).
- **Description in the central list refreshes when SKILL.md changes** — editing `SKILL.md` externally now updates the displayed description without re-import (#92).
- **No more false "install failed" toast when install actually succeeded** — post-install refresh failures (background scan / state refresh) are now silently logged instead of being surfaced as install errors (#92).
- **Changing the central repository path twice before restart no longer loses data** — the migration source is now tracked even across multiple path changes within one session (#92).
- **Multi-variant skill installs prefer the generic version** — when a repo ships several agent-specific variants (`.cursor/skills/<id>`, `.claude/skills/<id>`, …), the installer now consistently picks `.agents/skills/<id>` instead of an arbitrary one (#103).

## [1.19.1] - 2026-05-15

### Fixed
- **macOS "app is damaged" error on first launch** — Release builds are now ad-hoc signed in CI, so downloading the `.dmg` no longer triggers the Gatekeeper "damaged" warning that forced users to run `xattr -cr` manually (#138).
- **Black screen when opening a skill detail on older macOS** — The skill detail sheet now uses explicit stacking, fixing a regression where the panel rendered as a black overlay on Monterey/older WKWebView versions (#69, #144).
- **Importing skills from nested category folders** — `git` skill import now walks nested category directories instead of only looking at top-level folders, so repos that organize skills under subcategories import correctly (#121).
## [1.19.0] - 2026-05-13

### Added
- **Agent-local skills in Global Workspace** — Each agent's page now lists every skill in its global folder, including ones installed outside Skills Manager. Per agent you can upload a local-only skill into your central library, pull library updates down to a local copy, or remove a managed one — with search and tag filtering on the list.

### Changed
- **Install skills straight from the card** — Every skill card now shows an agent icon badge for each enabled agent (replacing the old two-letter labels). Click a badge to install or remove that skill for that agent right from the card; the badge shows live sync state with a spinner while the change is applied.
- **Customizable agent order** — Settings lets you drag to reorder agents within each group (mainstream / more / custom), and that order is used everywhere agents appear — skill card badges, workspace lists, and toggles.
- **Unified skill-card click** — Clicking anywhere on a skill card opens its detail panel in the Library, Global Workspace, and Project Workspace; action buttons no longer also trigger the card click.
- **Help dialog** — Added a "Global Workspace" entry and refreshed the Library and Settings entries to cover the new agent icon badges and agent reordering.

### Fixed
- **OpenCode project skills path** — Project-level skills for OpenCode are now installed to `<project>/.opencode/skills/`, where OpenCode actually reads them, instead of `<project>/.config/opencode/skills/`.
- **Opening an agent in Global Workspace no longer reloads the page several times** — the agent-local skills list is fetched once per agent, and a slow request left over from a previously selected agent can no longer overwrite the current one.
- **CLI hardening** — `skills-manager-cli` now returns JSON error envelopes when `--json` is set (including argument-parse errors), refuses to clone into a non-empty non-git directory, sets a 5-second SQLite busy timeout so running it alongside the desktop app doesn't fail immediately, and handles `PATH` correctly on Windows.

## [1.18.0] - 2026-05-09

### Changed

- **Scenarios renamed to Presets** — "场景 / Scenario" has been renamed to "Preset" throughout the app (UI labels, sidebar, settings, help, and all translations). If you were using scenarios, they are now called Presets and work exactly the same way — no data migration needed.
- **Preset bar replaces the "Apply Preset" modal** — Presets now appear as inline pill tags directly below the search and tag filters in Global Workspace and Project Workspace. Click a pill to instantly activate or deactivate all its skills for the current agent scope. Active presets show ✓; partially installed ones show an installed/total count. No more modal dialog.
- **Global Workspace redesigned** — Each agent now has its own dedicated page accessible from the sidebar. Use the pinned **All Agents** entry to manage skills across every installed agent at once. Tag filters, multi-select, and batch remove are all available per-agent.
- **Sidebar improvements** — The Presets and Project Workspaces sections can be collapsed. Agents in the Global Workspace section support drag-to-reorder.
- **Agent icons added** — Built-in agents now show their own icons across Settings, Global Workspace, project dialogs, and agent toggles, making multi-agent lists easier to scan.
- **More Preset icons** — Presets now offer a broader icon picker, including options for agents, CLI work, data, analytics, research, security, automation, infrastructure, and experiments.

## [1.17.0] - 2026-05-07

### Added
- Agent-friendly CLI (`skills-manager-cli`) to operate on the skills repo without opening the desktop app — list, inspect, and export skills; preview and apply scenarios; run git backup commands. Supports `--json` for scripting and `--skills-root` to point at any cloned skills checkout. Install with `npm run cli:install`.

### Fixed
- Git Backup: cloning a remote skills repository on Windows no longer fails — the repo lock has been moved outside the skills directory so the clone target can be empty when needed.
- CLI: `--skills-root` no longer writes `skills-manager.db` and other manager state into the parent directory of the cloned skills repo. Per-checkout state now lives under `~/.skills-manager/external/`, namespaced by the canonical path of the skills root.

## [1.16.1] - 2026-05-01

### Changed
- Project pages now feature **Add Skills to Project** as the primary action — a high-contrast button right next to the project title, plus a one-time inline tip showing where to bulk-add by tag.
- The Add Skills dialog calls out tag filtering ("Filter by tag — pick one or more tags to bulk-add related skills") so the batch workflow is discoverable instead of hidden.
- Empty project pages now show a clear **Add Skills from Library** call-to-action so first-time visitors know what to do next.
- Added a new **Recommended Workflows** entry to the Help dialog covering single-agent, multi-project, and multi-machine flows.

## [1.16.0] - 2026-05-01

### Changed
- Clicking a scene in the sidebar now only opens it for browsing/editing — it no longer immediately syncs skills to your agents. Use the new **Apply to Default** button at the top of My Skills to sync the viewed scene whenever you're ready. The first time you open a scene after upgrading, an inline tip explains the new flow.

### Added
- Show **Applied** / **Not applied yet** status next to the scene title so it's clear which scene is currently live on disk vs. which one you're editing.
- Warn when no agent is enabled/installed so you can't accidentally trigger an apply with no target.

## [1.15.2] - 2026-04-29

### Changed
- Replaced the single-skill delete confirmation modal with an inline popover next to the trash button. Deletions now run in the background with a per-card spinner, so you can keep deleting other skills without waiting for each one to finish.

### Fixed
- Sped up scenario switching, especially for libraries with many skills.

## [1.15.1] - 2026-04-28

### Added
- Show real-time clone progress while installing skills from Git repositories.
- Cache cloned Git repositories to speed up repeated installs and reduce network wait time.

### Changed
- Redesigned the Git backup experience with clearer health status and recovery actions.
- Improved the Git toolbar layout to reduce crowding around filter controls.
- Use symlinks as the default sync mode for faster scenario switching and a single source of truth.

### Fixed
- Improved Git sync robustness and recovery behavior.
- Avoided no-op commit failures when initializing Git backup.
- Hardened sync metadata handling across lifecycle events and Windows directory cleanup.
- Improved cached Git checkout isolation and materialization reliability.
- Improved bulk skill deletion performance by processing selected skills in one operation.

## [1.15.0] - 2026-04-25

### Added
- Allow editing project skills path for custom agents
- Multi-device sync metadata support
- New cyan/teal S app icon design

### Changed
- Updated sidebar icon to match the new S design (transparent background)

### Fixed
- Wrap Dock icon in proper macOS squircle so corners render rounded
- Emit refresh event when polling rescan picks up new watch directories
- Stop watching empty skill dirs so users can delete agent folders
- Remove emptied skills-disabled directory after re-enabling last skill

## [1.14.3] - 2026-04-21

### Added
- 

### Changed
- 

### Fixed
- 

### Removed
- 
## [1.14.3] - 2026-04-21

### Changed
- Improved text size scaling to keep the Settings page scrollable at all zoom levels

### Fixed
- Fixed symlink skill uninstall failure on Windows
- Fixed Windows symlink sync issues when using agent directories
- Added logging for Windows symlink fallback to aid troubleshooting

## [1.14.2] - 2026-04-21

### Added
- 

### Changed
- 

### Fixed
- Avoid black screen when opening skill detail sheet on macOS
- Preserve update check settings when importing skills from archives
- Sync skill symlinks to agent directories on install

## [1.14.1] - 2026-04-18

### Added
- Command palette for quick navigation and actions
- Per-agent sync status indicators to see which agents need syncing
- Bulk tag editing for skills to organize skills faster
- Agent toggle in project detail panel for quick agent assignment
- Skill detail panel with local/diff/center tabs to compare skill versions
- Agent dots and tags displayed in skill detail panel

### Changed
- Improved project workspace skill management with better organization
- Skill detail panel now fully scrollable with a persistent close button

### Fixed
- Removed agent assignment count label from project skill cards for a cleaner look

### Removed
- No removals in this release
## [1.14.0] - 2026-04-18

### Added
- Bulk skill update actions to update multiple installed skills in one step
- Custom central repository path support for users who keep their managed skills outside the default location

### Changed
- Refined Settings form controls for a cleaner and more consistent configuration experience

### Fixed
- Deduplicated startup skill update notifications to avoid repeated alerts for the same update
- Updated Antigravity path defaults so installs and sync use the correct skills directory
- Tightened Claude Code skill discovery and import matching to avoid false positives from plugin marketplace caches and mismatched same-name skills

### Removed
- No removals in this release
## [1.13.3] - 2026-04-11

### Changed
- Linking an external workspace no longer asks for a disabled-skills directory. Skills Manager now creates and uses a sibling `*-disabled` folder automatically, and gracefully degrades to read-only mode when that folder cannot be created.

## [1.13.2] - 2026-04-11

### Fixed
- Quitting Skills Manager on Linux no longer terminates other running applications or the desktop session (#47)

## [1.13.1] - 2026-04-10

### Fixed
- Prevented symlink cycles from causing infinite loops when scanning project skills or computing timestamps
- Validated symlink targets in skill document reads to stay within allowed project roots
- Fixed import matching to stay consistent with the sync-status displayed in the UI

## [1.13.0] - 2026-04-10

### Added
- Improved agent assignment controls in project workspaces for clearer setup and management flows

### Changed
- Refined sidebar typography and alignment for a cleaner, more consistent app layout
- Refreshed in-app help content and guidance copy for a clearer user experience

### Fixed
- No user-facing bug fixes in this release

### Removed
- No removals in this release
## [1.12.0] - 2026-04-10

### Added
- Skill source diff viewer to compare source changes before updating local skills
- Richer skill detail metadata panel with source and update context
- Missing local skill source handling to keep installed skills manageable even when source files disappear
- Project improvements including empty project initialization, tag-filtered batch export, and sidebar sync health indicator
- Expanded agent support and refined agent settings management

### Changed
- Clarified project workspace wording and add-skill actions across project flows
- Improved routing for startup skill update notifications and refined parts of the settings and sidebar UI

### Fixed
- Prevent skill detail markdown refreshes from resetting the current view
- Avoid incorrect file swaps for monorepo no-op updates and show the correct update toast
- Improved project sync status accuracy, git sync error messages, and network error detection
- Fixed grid card height alignment, sidebar action button layout shift, larger text clipping, and scenario sync mode persistence
## [1.11.1] - 2026-03-28

### Changed
- Simplified custom agent form layout and copy
- Bilingual release notes (English + Chinese) in GitHub Releases
- Updated README with custom tools documentation

### Fixed
- Prevent action buttons clipping with larger text size in Settings

## [1.11.0] - 2026-03-27

### Added
- Custom agent support: add, configure, and remove user-defined agents with custom skills directories
- Path override for built-in agents: customize skills directory for any supported agent
- Inline path editing with native folder picker in Settings
- Legacy tool key migration (clawdbot → openclaw) with automatic data migration

### Fixed
- Fixed tool key remap logic that could incorrectly drop existing records during migration
## [1.10.0] - 2026-03-25

### Added
- Drag-and-drop skill reordering in project skill lists
- Clickable skill cards on dashboard for quick navigation
- Marketplace contributor quick filter
- Expand/collapse all groups button in marketplace view
- Auto-check skill updates on startup with notification badge
- Toast notification navigation (click to jump to relevant page)
- Text size setting for better readability
- zh-TW locale support

### Changed
- Simplified marketplace layout by removing source grouping
- Improved scan with plugin directory detection, rename support, and date display

### Fixed
- Missing dnd-kit dependencies causing build errors
- React hook violations and lint warnings
- Scenario deletion edge cases and sync error logging
- Git duplicate warning on skill scan
## [1.9.0] - 2026-03-23

### Added
- Multi-select batch operations for skills and project skills
- Per-scenario skill-agent toggles for fine-grained control
- Auto-create Default scenario when no scenarios exist

### Fixed
- Improved batch operation resilience and export selection handling
## [1.8.0] - 2026-03-23

### Added
- Drag-and-drop reordering for scenarios and projects in sidebar
- Git install preview dialog with backup sync
- Dynamic overflow for source filter tags with popover popup
- System tray menu improvements with scenario switcher

### Fixed
- Prevent skill install from overwriting existing skills; improved name collision detection
- Preserve Unix file permissions when extracting ZIP archives
- Security hardening: path traversal prevention, CSP improvements, input sanitization
- Temp directory cleanup in git preview/install lifecycle
- Source filter overflow robustness, accessibility, and layout fixes
## [1.7.0] - 2026-03-22

### Added
- Custom tray icon with full-color RGBA rendering on macOS
- Hide-to-tray on window close with configurable close action dialog
- Tray icon toggle in settings with lazy tray creation
- Proxy support for git clone and network requests
- Multi-select mode and batch delete for My Skills
- Enable/disable toggle for agents in Settings

### Fixed
- Improved tray close behavior with proper quit flow and UI polish
- Consolidated proxy handling and added URL validation
- Security hardening across frontend, backend, and CI
- Better error handling for batch delete and missing i18n keys
## [1.6.0] - 2026-03-19

### Added
- Show current snapshot version in git version history panel

### Changed
- Enlarged sidebar logo for better visibility
- Improved error handling and code structure

### Fixed
- Fixed snapshot tag display format in version history
- Fixed commit message placeholder text
## [1.5.0] - 2026-03-18

### Added
- Git snapshot versioning: create and restore point-in-time snapshots of your skills library
- Batch import skills from a local folder
- Snapshot tags are now automatically pushed to remote during sync

### Changed
- Redesigned skill detail panel header layout
- Sync button uses amber tone instead of red for better visual clarity
- Deeper directory scanning when reconciling skills index (supports nested folder structures)

### Fixed
- Snapshot restore now correctly handles file deletions with automatic rollback on failure
- Duplicate snapshot tags no longer created when retrying after a failed push
## [1.4.1] - 2026-03-15

### Added
- Skill installation can now be cancelled mid-progress
- Clone timeout to prevent installations from hanging indefinitely
- Duplicate install detection to prevent reinstalling the same skill
- Single instance restriction to prevent multiple app windows

### Changed
- Improved app responsiveness by making all backend operations async

### Fixed
- Skill directory not recognized when folder name differs from SKILL.md name
- Install button not showing "Cancel" label text
- Auto-update not working on Windows
- Release builds missing updater signature files
## [1.4.0] - 2026-03-14

### Added
- Install progress toasts and installed state indicators for skill cards

### Changed
- Browse commands now async with client-side search result caching for better performance

### Fixed
- Disable autocorrect and spellcheck on all search inputs

## [1.3.0] - 2026-03-12

### Added
- Project management: view and manage `.claude/skills/` in project directories
- Skill actions for project skills (import, export, toggle, delete)
- Skill tagging system with filter UI
- Sync status tracking and bidirectional update for project skills

### Changed
- Extracted SkillMarkdown component and improved tag UX
- Hardened project skill path traversal and use dir_name as stable key

## [1.2.0] - 2026-03-12

### Added
- Git backup and sync for skill library with multi-machine sync support
- Git sync controls (commit & push, pull) on My Skills page

### Changed
- Moved Git sync operations from Settings to My Skills page for easier access
- Simplified Git backup UI by removing custom commit message input
- Updated Git sync documentation to reflect new UI layout

## [1.1.3] - 2026-03-09

### Added
- In-app auto-update support via tauri-plugin-updater

### Fixed
- Improve update UX with semver comparison, fallback download, and i18n fixes

## [1.1.2] - 2026-03-09

### Added
- Check-for-updates button in Settings page

## [1.1.1] - 2026-03-09

### Added
- Sort market search results by download count

### Fixed
- Debounce market search input to reduce lag and prevent stale results
- Improve light/dark mode color contrast and simplify skill status badges
- Improve text readability across light and dark themes
- Increase font sizes for readability and add CJK font stack
- Increase font sizes and window dimensions for better readability

## [1.1.0] - 2026-03-08

### Added
- Windows and Linux support: cross-platform file manager opening, console window suppression
- Backend command `get_central_repo_path` to expose real repo path to frontend
- Tool adapter fallback strategy for `.config/` paths on Windows

### Changed
- UI text from macOS-specific ("Open in Finder", "Built for macOS") to cross-platform wording
- Settings page now displays dynamic repo path instead of hardcoded `~/.skills-manager/`
- CI Windows smoke check reduced to `cargo check` only (avoids duplicate frontend build)
- Renamed `open_central_repo_in_finder` to `open_central_repo_folder` across backend and frontend

### Fixed
- Windows `explorer.exe` false error due to non-zero exit code on success
- Missing Linux `/home/<user>` → `~` path abbreviation in Settings UI

## [1.0.1] - 2026-03-08

### Added
- GitHub Actions cross-platform build workflow (macOS, Linux, Windows)
- CHANGELOG and macOS troubleshooting guide

### Changed
- Moved sync/unsync buttons from skill card list into SkillDetailPanel
- Moved assets (icon, demo GIFs) from docs/ to assets/
- Set bundle targets to "all" for cross-platform builds

## [1.0.0] - 2025-03-08

### Added
- Initial release of Skills Manager v2 with Tauri backend
- Scenario management: create, rename, delete, and switch scenarios
- Scenario icons and sync engine improvements
- Light/dark theme support with system preference detection
- Global search dialog and help dialog
- Configurable sync mode and startup scenario sync
- External link button for market skill cards
- Market search/filter, error banners, and enhanced confirm dialog
- Skill update checking and updating for git-based skills
- Load-more pagination for market skill list
- Skill deduplication: check central path before installing

### Changed
- Redesigned MySkills card and list layout for compactness
- Unified UI styling with compact, consistent design system
- Paginate market skill list and flatten local scan UI
- Consolidated skill card metadata into a single priority-based status badge
- Compact skill card and list row layout with inline action buttons
- Compact market toolbar layout and redesigned skill cards
- Simplified local install section UI
- Improved skill detail panel rendering and market card layout
- Introduced shared app-page utility classes and standardized UI layout
- Removed global search and topbar; added help button to settings
- Updated app icons

### Fixed
- Replaced CSS `-webkit-app-region` drag with programmatic Tauri drag bar
- Replaced Hammer icon with custom app logo image in sidebar
