# M2 启动上下文识别

**PR**：PR-C（与 M3–M5 一起提交）　**前置**：M1　**REVIEW 深度**：Standard

## 目标

根据启动目录确定 sk-tui 的工作模式：

- **全局模式**：在主目录启动，或使用 `--global`。
- **项目模式**：启动目录是已注册的工作区，或在已注册工作区的子目录中。
- **注册流程**：启动目录尚未注册时，询问后再注册。
- **拒绝**：启动目录不适合作为工作区时（见下文规则），给出原因并退出。

这一阶段只做识别和注册，**不做 TUI 界面**。识别结果先以文本形式打印出来，M3 再接入界面。

## 命令行参数（`sk-tui/main.rs`）

```text
sk-tui [OPTIONS]

  --global            忽略当前目录，直接进入全局模式
  --path <DIR>        把 <DIR> 当作启动目录（默认是当前目录）
  --lang <zh|en>      界面语言（默认：桌面端设置 → 环境变量 LANG → en）
  --print-context     （隐藏参数）以 JSON 打印识别结果后退出，不提问，也不注册
  -V, --version
  -h, --help
```

`--global` 和 `--path` 互斥，用 clap 的 `conflicts_with` 实现。

## 模块 `sk-tui/context.rs`

### 纯逻辑部分（不访问文件系统和环境变量）

```rust
pub struct ProjectEntry {
    pub record: app_lib::core::skill_store::ProjectRecord,
    /// dunce-canonicalized `record.path`; entries whose path no longer
    /// exists are dropped before this point.
    pub canonical: PathBuf,
}

pub struct ForbiddenRoot {
    pub path: PathBuf,   // canonical
    pub label: String,   // e.g. "Claude Code", "skills-manager library"
}

pub struct ContextInput<'a> {
    pub target: &'a Path,          // canonical start dir
    pub home: &'a Path,            // canonical home
    pub force_global: bool,
    pub projects: &'a [ProjectEntry],
    pub forbidden: &'a [ForbiddenRoot],
    pub git_root: Option<&'a Path>, // canonical, from find_git_root
}

pub enum Launch {
    Global,
    Project { record: ProjectRecord, via_ancestor: bool },
    Unregistered { dir: PathBuf, git_root: Option<PathBuf> },
    Refused(RefuseReason),
}

pub enum RefuseReason {
    NotADirectory(PathBuf),
    ContainsHome(PathBuf),
    Forbidden { path: PathBuf, root: PathBuf, label: String },
}

pub fn resolve(input: &ContextInput) -> Launch;
```

### 判定顺序（严格按这个顺序，第一个命中的规则生效）

1. `force_global` → `Global`。
2. `target == home` → `Global`。
3. `target` 是 `home` 的祖先（例如 `/home`、`/`）→ `Refused(ContainsHome)`。
4. **已注册的工作区**：在 `projects` 中，排除路径等于 `home` 或是 `home` 祖先的条目后，找出路径等于 `target` 或是 `target` 祖先的条目，取**最深**的那个，返回 `Project { via_ancestor: canonical != target }`。`linked` 类型的工作区也参与匹配。
   - 注册过的路径优先于第 5 条，因为用户已经在桌面端或 CLI 中明确注册过它。例如 linked workspace 可能就在 `~/.hermes/...` 下面。
5. `target` 等于某个 `forbidden` 路径，或在它下面 → `Refused(Forbidden)`。
6. 其余情况返回 `Unregistered { dir: target, git_root }`。其中 `git_root` 只在以下条件都满足时保留：不为 None、不等于 target、不等于 home、不是 home 的祖先、不在任何 forbidden 路径下。

### IO 部分

```rust
/// Walk up from `start` looking for `.git` (a directory, or a file as in
/// worktrees/submodules). Stops at (and does not inspect) `home` and the
/// filesystem root.
pub fn find_git_root(start: &Path, home: &Path) -> Option<PathBuf>;

/// Library dirs and every agent's global config dirs.
pub fn forbidden_roots(store: &SkillStore, home: &Path) -> Vec<ForbiddenRoot>;

pub fn project_entries(store: &SkillStore) -> anyhow::Result<Vec<ProjectEntry>>;
```

`forbidden_roots` 的组成如下。每一项都要先做 dunce canonicalize，canonicalize 失败时退回 `std::path::absolute`；最后去掉等于 home 或是 home 祖先的路径：

- `central_repo::home_base_dir()`（`~/.skills-manager`）、`central_repo::base_dir()`（库可能被移到了其他位置）、`central_repo::skills_dir()`，统一 label 为 `skills-manager library`。
- `tool_adapters::all_tool_adapters(store)` 中的每个 adapter：
  - `adapter.skills_dir()`，以及它的父目录（例如 `~/.claude`）。
  - `home.join(&adapter.relative_detect_dir)`。
  - label 为 `adapter.display_name`。

## 注册流程（在进入 TUI 之前，用普通 stdin/stdout 交互）

```rust
pub trait PromptIo {
    fn is_interactive(&self) -> bool;
    fn println(&mut self, line: &str);
    fn read_line(&mut self) -> std::io::Result<String>;
}

/// Ask, then register via `commands::projects::add_project_internal`.
/// Returns None when the user declines.
pub fn register_interactively(
    store: &SkillStore,
    dir: &Path,
    git_root: Option<&Path>,
    io: &mut impl PromptIo,
    lang: Lang,
) -> anyhow::Result<Option<ProjectRecord>>;
```

提示内容（中文版本；英文由 i18n 提供）：

```text
当前目录还不是 skills-manager 的工作区：
  /home/me/code/foo/src

注册后会在工作区中创建 .claude/skills 和 .claude/skills-disabled（与桌面端一致），
并出现在桌面端的项目列表中。

  [1] 注册 /home/me/code/foo/src
  [2] 注册 git 仓库根目录 /home/me/code/foo      ← 只在 git_root 存在时显示
  [q] 退出
>
```

- 注册**必须**调用 `app_lib::commands::projects::add_project_internal(store, path_string)`（决策 D2）。注册后用返回的 `id` 调用 `store.get_project_by_id` 取回 `ProjectRecord`。
- 如果 `add_project_internal` 报 “already registered”（可能是同时有别的进程注册了），重新执行一次 `resolve`，按 Project 处理。
- 非交互环境（stdin 不是 TTY）下不要提问。打印以下内容后以退出码 2 退出：
  `not a registered workspace: <dir>; run \`skills-manager-cli projects add <dir>\` first, or run sk-tui in a terminal`。

## 语言（`sk-tui/i18n.rs`，本阶段只搭骨架）

```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang { Zh, En }

pub fn detect_lang(flag: Option<&str>, app_setting: Option<&str>, env_lang: Option<&str>) -> Lang;
```

- 优先级：`--lang` > `store.get_setting("language")`（桌面端存的值，可能是 `zh`、`zh-TW`、`en`、`es`、`ko`）> 环境变量 `LANG`。以 `zh` 开头的视为 `Zh`，其余一律 `En`。
- 文案用 `fn tr(lang, Key) -> &'static str` 加 `enum Key` 实现，不引入 i18n 第三方库。本阶段只覆盖 M2 用到的文案。

## `main.rs` 流程（M2 结束时）

```text
parse args                                        // clap 在这一步处理 --version 并退出，必须放在最前面
（M8 会在这里插入桥接副本的自检）
store = app_state::initialize_cli_store()?        // 与 CLI 一致
lang  = detect_lang(...)
home  = dunce::canonicalize(dirs::home_dir()?)
target = --path 或 cwd，canonicalize；失败则 Refused(NotADirectory)
git_root = find_git_root(&target, &home)
launch = resolve(...)
if --print-context: 打印 JSON {"mode": "global"|"project"|"unregistered"|"refused", ...}，退出码 0
match launch:
  Refused  → 打印原因（含“可用 --global”提示），退出码 2
  Unregistered → register_interactively → Some(record) 则继续，None 则退出码 0
  Global / Project → 打印 "mode: … / project: …"（M3 改为启动 TUI）
```

## 测试（`cargo test --manifest-path src-tauri/Cargo.toml --bin sk-tui`）

**`resolve` 的表驱动测试**：只构造 `PathBuf` 和 `ProjectRecord`，不访问磁盘。每条判定规则至少一条用例：

| 用例 | 期望 |
|---|---|
| target == home | Global |
| `--global`，target 是任意目录 | Global |
| target = `/` 或 `/home`（home 的祖先） | Refused(ContainsHome) |
| target 恰好是已注册工作区 | Project, via_ancestor = false |
| target 是 `/r/a/b`，注册了 `/r` 和 `/r/a` | Project(`/r/a`), via_ancestor = true |
| 注册了 home 本身，target 是 `~/code/x` | 不匹配 home，结果为 Unregistered |
| target 是 `~/.claude/skills/foo`，未注册 | Refused(Forbidden, label = "Claude Code") |
| linked workspace 位于 `~/.hermes/profiles/w/skills`，target 等于它 | Project（注册优先于 forbidden） |
| target 是 `~/code/x/src`，git_root 是 `~/code/x` | Unregistered { git_root: Some } |
| git_root 等于 home | Unregistered { git_root: None } |

**`find_git_root`**：用 tempdir 测三种情况：`.git` 是目录、`.git` 是文件、走到 home 边界停止。

**`register_interactively`**：用临时 `SkillStore` 和一个 fake `PromptIo`：
- 输入 `1`：工作区被注册，`.claude/skills` 和 `.claude/skills-disabled` 已创建，返回的 record 路径正确。
- 输入 `2`：注册的是 git 根目录。
- 输入 `q`：返回 None，数据库和文件系统都没有变化。
- 非交互：不读 stdin，直接返回对应的错误。

**`detect_lang`**：`zh-TW` 视为 Zh，`es` 视为 En，参数优先级正确。

## 验收标准

- [x] 上述测试全部通过；`clippy -D warnings` 无警告。
- [x] 手动检查（在 PR 描述中贴出输出）：
  - `cd ~ && sk-tui --print-context` → global
  - `cd <已注册仓库>/src && sk-tui --print-context` → project, via_ancestor
  - `cd /tmp/newdir && sk-tui` → 出现注册提示，选 q 后没有任何变化
  - `cd ~/.claude && sk-tui` → 拒绝，并提示使用 `--global`
- [ ] 注册后，桌面端的项目列表中能看到这个工作区（如果手边有桌面端）。

### 验收记录（2026-12-09 review）

M1、M2 直接推到了 `feat/sk-tui`（无 PR），四项手动检查在 CNB 云端跑（build `cnb-ou4-1k9cbe43a`，临时分支 `tui/m0-m2-verify`：隔离 HOME + 自定义 agent + 已注册仓库的 fixture，用 `script` 伪终端进入交互提示）：

- `cd ~ && sk-tui --print-context` → `{"mode":"global"}`，退出码 0。
- `cd <已注册仓库>/src && sk-tui --print-context` → `{"mode":"project","id":…,"name":"repo","path":…,"workspace_type":"project","via_ancestor":true}`，退出码 0。
- 未注册目录：出现 `[1]/[2]/[q]` 注册提示，输入 `q` 后退出码 0；目录内没有创建 `.claude`，库中项目数仍为 1。
- `cd ~/.claude && sk-tui` → `The start directory is inside a directory skills-manager manages … / Claude Code: ~/.claude`，末行提示使用 `--global`，退出码 2。

测试与 clippy（CNB Linux，`bcf0a36`）：`cargo test` 绿——lib 718 中 711 过 7 忽略、sk-tui 34 全过、CLI 25 全过；`cargo clippy --bin sk-tui` 的 33 条警告全部位于 M0–M2 未触碰的既有 lib 文件（见 M0-findings「本地验收记录」的既有 lint 说明），`src/bin/sk-tui/` 为零。桌面端一项无环境，未验证（注册走的是桌面端自己的 `add_project_internal`，测试已验证入库）。
