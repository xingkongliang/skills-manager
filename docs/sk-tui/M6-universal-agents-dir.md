# M6 `.agents` 通用目录（方案 A）

**PR**：PR-D　**前置**：M5　**REVIEW 深度**：Deep（改了 `commands/projects.rs` 的部署规划）

## 目标

把 `.agents/skills` 作为一个特殊的 target：配置一次，所有读取它的 agent 都能用。

决策 D3（方案 A）规定：

- **项目模式**：`<proj>/.agents/skills` 即使没有检测到任何读取方 agent 已安装，**也允许部署**；但如果读取方 agent **全部被用户禁用**，仍然拒绝。
- **全局模式**：不放宽。`~/.agents/skills` 必须有已安装、已启用的主目录 agent（默认是 Cline 和 Warp），否则这一行不可选，并说明原因。
- CLI 和桌面端行为**不变**：新增的选项默认关闭，只有 sk-tui 会打开它。

## 背景（读代码前先了解）

- **项目内读取 `.agents/skills` 的 adapter**，即 `project_relative_skills_dir() == ".agents/skills"`：antigravity（通过 `project_relative_skills_dir` 覆盖）、cline、warp、gitlab_duo（通过覆盖）。`agent_skill_configs` 把它们合并为一组，组的 key 是列表中第一个，目前是 `antigravity`。**不要依赖这个 key**，要按目录判断。
- **全局 `~/.agents/skills`**：
  - 以它为主目录（`relative_skills_dir`）的：cline、warp。
  - 把它作为额外扫描目录（`additional_scan_dirs`）读取的：codex、github_copilot、pi、deepseek_harness、gitlab_duo、minimax_code。
- 现在的规划规则在 `commands/projects.rs::plan_project_deploy` 中，见 “Agents must be installed and enabled” 那一段循环：`!row.installed` 时拒绝，`!row.enabled` 时也拒绝。
- 一个目录组的 `row.enabled` 的计算方式（`project_agent_targets_for_record`）：有成员已安装时，看已安装的成员中是否有未禁用的；都没有安装时，看所有成员中是否有未禁用的。所以“全部禁用”会得到 `enabled == false`。

## 1. lib 改动

### 1.1 `core/tool_adapters.rs`

```rust
/// The project and home-relative skills directory several agents read
/// (Cline, Warp, Antigravity and GitLab Duo in a project; Cline and Warp as
/// their own global directory, others as an extra one).
pub const UNIVERSAL_SKILLS_DIR: &str = ".agents/skills";
```

**不改任何 adapter 的定义。**

### 1.2 `commands/projects.rs`

```rust
/// Options that relax `plan_project_deploy`'s agent checks. The default is
/// what the app and the CLI do.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProjectDeployOptions {
    /// Accept the shared `.agents/skills` directory when none of the agents
    /// that read it is detected as installed. sk-tui sets this: several
    /// agents read the directory by convention, and writing it does not
    /// depend on which of them this machine has. A directory whose readers
    /// are all disabled is still refused.
    pub allow_undetected_universal_dir: bool,
}

pub fn plan_project_deploy(store, project_id, skill_ids, agents) -> Result<…> {
    plan_project_deploy_with(store, project_id, skill_ids, agents, ProjectDeployOptions::default())
}

pub fn plan_project_deploy_with(store, project_id, skill_ids, agents, opts: ProjectDeployOptions) -> Result<…> {
    // 原 plan_project_deploy 的函数体，只改“检查 row”这一处
}
```

把检查逻辑提取成一个纯函数，便于测试：

```rust
fn ensure_deploy_row_usable(
    row: &ProjectAgentTargetDto,
    is_universal_dir: bool,
    opts: ProjectDeployOptions,
    agent: &str,
) -> Result<(), AppError> {
    if !row.installed && !(opts.allow_undetected_universal_dir && is_universal_dir) {
        return Err(AppError::invalid_input(format!("Agent is not installed: {}", agent)));
    }
    if !row.enabled {
        return Err(AppError::invalid_input(format!("Agent is disabled: {}", agent)));
    }
    Ok(())
}
```

- 错误文案必须与原来**逐字一致**。
- `is_universal_dir` 的判断方式：工作区类型不是 `linked`，并且该组的 key 对应的 adapter 满足 `project_relative_skills_dir() == tool_adapters::UNIVERSAL_SKILLS_DIR`。adapter 从 `tool_adapters::all_tool_adapters(store)` 中找。**不要**用组的 key 是否等于 `"antigravity"` 来判断。

### 1.3 `core/workspace_ops.rs`

```rust
pub fn deploy_to_project_with(
    store, reference, references, preset, agents, dry_run,
    opts: commands::projects::ProjectDeployOptions,
) -> anyhow::Result<ProjectDeploymentReport>;
```

原来的 `deploy_to_project` 改为调用 `deploy_to_project_with(…, Default::default())`。CLI **不改**。

`plan_project_undeploy` 本来就接受未安装或已禁用的 agent，用于清理旧副本，**不需要改**。

## 2. sk-tui 改动

### 2.1 `sk-tui/universal.rs`（纯逻辑）

```rust
pub struct AgentFacts {
    pub key: String,
    pub display_name: String,
    pub skills_dir: PathBuf,            // 已解析的全局目录
    pub additional_scan_dirs: Vec<String>, // adapter.additional_scan_dirs（相对 home 的路径）
    pub installed: bool,
    pub enabled: bool,
}

/// Global mode: which target id is ~/.agents/skills, and who else reads it.
pub fn global_universal(
    home: &Path,
    targets: &[TargetRow],
    agents: &[AgentFacts],
) -> Option<(String /*target id*/, Vec<String> /*extra reader display names*/)>;

/// Project mode: the target whose dir is <project>/.agents/skills.
pub fn project_universal(project: &Path, targets: &[TargetRow]) -> Option<String>;

pub struct DuplicateWarning {
    pub skill_id: String,
    pub reader_key: String,
    pub reader_name: String,
    pub own_target_id: String,
}

/// Global mode only. After the planned change, a skill would sit in both
/// ~/.agents/skills and the own dir of an agent that reads both.
pub fn duplicate_warnings(
    universal_id: &str,
    readers: &[(String /*key*/, String /*name*/, String /*own target id*/)],
    effective_after: impl Fn(&str /*target*/, &str /*skill*/) -> bool,
    touched_skills: &[String],
) -> Vec<DuplicateWarning>;
```

- **比较路径**：用 `home.join(UNIVERSAL_SKILLS_DIR)`，和 target 的 `dir` 都经过 `std::path::absolute` 后比较。如果两者都存在，再用 `dunce::canonicalize` 比较一次，以处理 `~/.agents` 是软链接的情况。
- **全局额外读取方**：`additional_scan_dirs` 包含 `UNIVERSAL_SKILLS_DIR`，`installed && enabled`，并且它自己的 target 不是这个通用目录的成员。
- `effective_after(t, s)` 表示执行本次计划之后，skill s 是否在 target t 上，即“snapshot + 变更集”的结果。

### 2.2 Snapshot（修改 M3 的构建逻辑）

- **两种模式**：识别出通用目录对应的 target 后，设置 `is_universal = true`，并在排序时把它**放在第一位**。
  - 标题显示为 `★ .agents/skills（通用）`。
  - 第二行显示读取方：项目模式为 `member_names`；全局模式为 `member_names` 加上“也会读取：” 和 `extra_readers`。
- **项目模式**：通用目录行的 `selectable = enabled`，**忽略 `installed`**。如果 `!installed`，显示灰色提示“未检测到读取方 agent，仍可部署”，但**不要**设置 `unavailable`。
- **全局模式**：通用目录行的 `selectable` 规则与 M3 相同（`deploy_keys` 不为空）。不可选时，设置 `unavailable = UniversalNeedsOwner`，文案为“全局 ~/.agents/skills 需要 Cline 或 Warp 已安装并启用”。文案中的 agent 名称取自该组的 `member_names`，**不要写死**。
- `AgentFacts` 的来源：`tool_adapters::all_tool_adapters(store)`（提供 `additional_scan_dirs`、`is_installed()`、`skills_dir()`），加上 `tool_service::get_disabled_tools(store)`。

### 2.3 Backend（项目模式）

M4 和 M5 中所有调用 `workspace_ops::deploy_to_project` 的地方，都改为调用
`deploy_to_project_with(…, ProjectDeployOptions { allow_undetected_universal_dir: true })`。

这个选项只影响通用目录这一组，对其他组没有作用，所以可以无条件传入。

### 2.4 预览中的提示（项目模式）

如果通用目录的 batch 中有新增项，同时满足以下两个条件：同步方式为 symlink，并且 Antigravity 当前未安装或已禁用（所以会按设置使用链接）；就在 `notes` 中加一条：

> Antigravity 不加载指向工作区外的链接（#653）。现在没有检测到可用的 Antigravity，所以按设置写入链接。如果以后要在 Antigravity 中使用这些 skill，需要移除后重新部署（届时会自动改为复制）。

### 2.5 预览中的重复加载警告（仅全局模式）

- 生成预览时，对本次涉及的 skill 调用 `duplicate_warnings`，把结果加到对应 BatchPreview 的 `notes` 中：
  > Codex 会同时从 `~/.codex/skills` 和 `~/.agents/skills` 加载 brainstorming。
- 预览弹窗中新增按键 `D`（大写）：在变更集中，为每条警告添加 `(own_target_id, skill_id) → Remove`，然后重新生成预览。
- 预览由变更集生成，所以 preset 预览（M5）中**只显示警告，不提供 `D`**，以免和“preset 操作不经过变更集”的规则冲突。

## 3. 测试

### lib（`commands/projects.rs` 的 `project_plan_tests`）

| # | 测试 | 说明 |
|---|---|---|
| L1 | `ensure_deploy_row_usable` 覆盖 5 种组合 | 已安装且启用 → Ok；未安装、非通用目录 → “not installed”；未安装、通用目录、选项关闭 → “not installed”；未安装、通用目录、选项打开 → Ok；已禁用、通用目录、选项打开 → “disabled” |
| L2 | `fixture(&[])`，用 `plan_project_deploy_with(…, allow = true)` 部署到 `project_agent_group(store, &rec, "warp")` 的 key | Ok，路径为 `<repo>/.agents/skills/demo`。无论开发机上是否装了 Cline，这条测试都成立 |
| L3 | 在 `disabled_tools` 中写入所有以 `.agents/skills` 为项目目录的 adapter key（**从 adapter 列表中动态取出**），然后选项打开 | Err，消息包含 “disabled” |
| L4 | 现有的所有 `plan_project_deploy` 测试 | 不修改，并且全部通过 |

### sk-tui

| # | 测试 | 说明 |
|---|---|---|
| U1 | `global_universal` | 用假的 `AgentFacts`：cline 和 warp 的 `skills_dir` 都是 `home/.agents/skills`，codex 的 `additional_scan_dirs` 包含 `.agents/skills` 且已安装。期望：返回通用目录的 target id，额外读取方为 [Codex] |
| U2 | `duplicate_warnings` | 有 Codex 自己的 target 和通用目录的 target：只部署到其一时，没有警告；两者都会有这个 skill 时，有警告；agent 自己的 target 就是通用目录时（比如 cline），没有警告 |
| U3 | 项目模式端到端 | 不覆盖任何内置 agent 的路径。通用目录行可选；部署 demo 后，`<repo>/.agents/skills/demo` 存在 |
| U4 | 全局模式端到端 | Backend 的 home 注入为临时目录 T；用 `custom_tool_paths` 把 cline 和 warp 指向 `T/.agents/skills`。期望：通用目录行置顶、可选；部署后，两个 key 都有记录 |
| U5 | 全局模式，通用目录不可选 | 不给 cline 和 warp 设置路径覆盖，并在 `disabled_tools` 中写入这两个 key。期望：通用目录行不可选，`unavailable == UniversalNeedsOwner` |

> 为了让 U4 和 U5 可测，全局 backend 的构造函数要接收 `home: PathBuf`。M2 和 M3 中已经通过 `ModeInfo::Global { home }` 把它传进来了。

## 验收标准

- [x] 测试通过；CLI 的测试和黄金对比（M1 的脚本）结果不变。
- [x] `git diff feat/sk-tui -- src-tauri/src/commands/projects.rs` 只包含：新增 `ProjectDeployOptions`、拆出 `plan_project_deploy_with` 和 `ensure_deploy_row_usable`、新增测试。
- [x] 手动验证：在一台没有安装 Cline、Warp 和 Antigravity 的机器上（或者在测试 HOME 中），在一个仓库里用 sk-tui 部署到 `.agents/skills`，可以成功。同样的操作用 CLI（`projects deploy … --agent cline`）仍然报 “Agent is not installed”。

### 验收记录（2026-12-09，M6 实现）

与 M4、M5 一样在功能分支上开发，尚未提 PR。在 CNB 开发环境的 Linux 容器里验证：这台机器没有安装 Cline、Warp、Antigravity 和 GitLab Duo（`~/.cline`、`~/.warp`、`~/.gemini`、`~/.gitlab` 都不存在），正好是验收要求的那台机器。全程使用隔离的 HOME。

- 测试：`cargo test --bin sk-tui` 137 个全过（M5 时 104 个，M6 新增 33 个：U1/U2 在 `universal::tests`，U3 在 `backend::project::tests::the_universal_directory_is_selectable_and_deployable_without_a_reader`，U4/U5 在 `backend::global::tests::the_universal_directory_is_listed_first_when_an_owner_is_installed` / `…_needs_an_installed_and_enabled_owner`，另有 `D` 的状态机测试、`changeset::set_off`、显示排序、三种行的渲染、`wrap`、预览里的提示和页脚 `D`，以及全局模式下 `D` 之后真正执行的端到端测试 `d_drops_the_readers_own_copy_and_the_plan_runs_without_the_duplicate`）。lib 的 `project_plan_tests` 27 个全过：新增 L1–L3 对应 `an_undetected_universal_directory_passes_only_with_the_option_and_never_when_disabled`、`an_undetected_universal_directory_deploys_with_the_option`、`a_universal_directory_whose_readers_are_all_disabled_stays_refused`，原有 24 个未修改。CLI 25 个全过。lib 整体 713 过、7 忽略、1 失败，失败的是 `cli_bridge::tests::a_bridge_that_cannot_be_invalidated_blocks_the_publish`，在未改动的工作树上同样失败（stash 后验证过），与本次改动无关。
- 黄金对比：M1 的脚本，另加两条 `projects deploy … --agent cline` 和 `--agent warp --dry-run`（正是本次改动的路径），对比改动前后的 CLI：`GOLDEN: IDENTICAL`，两条新命令在前后都报 `Agent is not installed: cline` / `: warp`。
- `git diff -- src-tauri/src/commands/projects.rs`：`ProjectDeployOptions`、`plan_project_deploy` 改为包装、`plan_project_deploy_with`（原函数体）、`is_universal_dir`、`ensure_deploy_row_usable`、三个新测试；错误文案逐字未变。
- 真终端：`scripts/ci-verify-m6.sh`（与 M4/M5 的脚本同一套 pty 驱动，160×34，`RESULT: M6 acceptance PASS`）：
  - P（项目模式）：Targets 栏第一行 `▸ [ ] ★ .agents/skills (universal)`，第二行 `Antigravity/Cline/Warp/GitLab Duo`，第三行灰色 `No reader agent detected; deploying still works`（pane 宽 48，折成两行）。`x`、Tab、Space、`a`：预览里有 `+ alpha → <repo>/.agents/skills/alpha [link]` 和 #653 的提示；Enter 后 `<repo>/.agents/skills/alpha` 是指向库的链接，`projects show` 列出 alpha。随后 CLI `projects deploy <repo> beta --agent cline` 仍然报 `Agent is not installed: cline`，什么都没写。
  - G1（全局，没有 owner）：这一行带 `·`，排在 Claude Code、Codex、自定义 agent 之后、其他不可用行之前；第三行折成 `The global ~/.agents/skills needs Cline` / `or Warp installed and enabled`。光标移过去按 Space，状态栏整句显示同样的原因。
  - G2（全局，cline/warp 指向 `~/.agents/skills`，Codex 已装且 `~/.codex/skills` 里有 alpha）：`▸ [ ] ★ ~/.agents/skills (universal)`，第三行 `also read by: Codex`。只选它、勾 alpha、`a`：预览里有 `Codex will load alpha from both ~/.codex/skills and ~/.agents/skills.`，页脚有 `D drop duplicate copies`。按 `D` 后预览重新生成，多出 `~/.codex/skills (Codex)` 一组的 `− alpha`，页脚不再有 `D`。Enter 后 `Done +1 −1`：`~/.codex/skills/alpha` 没了，`~/.agents/skills/alpha` 在，CLI `skills list` 显示 alpha `deployed_to: ["cline", "warp"]`。
- clippy（`-D warnings`）：`src/bin/sk-tui/`、`workspace_ops.rs`、`tool_adapters.rs` 零告警；`commands/projects.rs` 的新增代码零告警（该文件原有的 7 处告警未动）。rustfmt：`src/bin/sk-tui/` 干净；lib 文件只让新增代码符合 rustfmt，没有格式化既有代码。

### 实现时决定的事项（与上文有出入，供 review）

1. **“放在第一位”是在显示排序里做的**：`model::target_display_order` 先按可选与否排，组内通用目录靠前，其余保持 snapshot 顺序；没有调整 `snapshot.targets` 本身。这样“默认选中第一个可选 target”仍是 `.claude/skills` 这类既有行为，圆点顺序、记住的 targets 也不受影响。
2. **`BatchPreview` 新增结构化的 `warnings: Vec<Warning>`**（`UniversalLinks`、`Duplicate(DuplicateWarning)`），文案没有写进 `notes: Vec<String>`：`D` 需要 `(own_target_id, skill_id)` 才能操作，而 backend 不知道界面语言，文案由 UI 用 `i18n` 生成。`notes` 保留不动（M4 的 preserved 提示）。
3. **通用行是 2–4 行**：标题、读取方，第三行起是灰色说明（项目模式未检测到读取方的提示、全局模式的“也会读取：…”、没有 owner 时的原因），按 pane 宽度折行。`ui/targets.rs` 因此按行高计算滚动，其他行仍是 2 行。预览里的提示同样折行（`ui::wrap`：中文按字、英文按词，词和它后面的标点不拆开）。预览页脚的 `D` 提示是 `D 去掉重复副本` / `D drop duplicate copies`，完整说明在帮助页。
4. **`global_universal` 识别通用目录有两条依据**：先按路径比较（`home.join(".agents/skills")` 与 target 的 `dir`，absolute 后比较，都存在时再 canonicalize）；找不到时，接受“定义为 `.agents/skills` 且没有路径覆盖的 adapter 实际解析到的目录”。原因：adapter 用 `dirs::home_dir()` 解析，和注入的 `home` 在测试里不是同一个（U5 按要求不设路径覆盖，否则永远识别不到）；生产里 `$HOME` 是软链接而目录还不存在时也会出现同样的分歧。`AgentFacts` 因此多了 `relative_skills_dir` 和 `has_path_override`。
5. **#653 提示的判断**：通用行、该组 `member_keys` 含 `antigravity`、有新增项、预估写入方式为 symlink（即“Antigravity 未安装或已禁用”）。preset 预览（部署）同样带这条提示。
6. **`D` 的语义**：对每条警告，在变更集中把 `(own_target_id, skill_id)` 置为 off（`Changeset::set_off`）：副本已在盘上就记 `Remove`，只是挂着 `Add` 就去掉那条 `Add`；然后重新生成预览。preset 预览里 `D` 无效，没有重复项时 `D` 也不做任何事。
7. 新增 `scripts/ci-verify-m6.sh`（一次性验收脚本，做法同 M4/M5 的脚本）。
