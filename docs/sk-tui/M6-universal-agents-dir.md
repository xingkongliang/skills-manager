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

- [ ] 测试通过；CLI 的测试和黄金对比（M1 的脚本）结果不变。
- [ ] `git diff feat/sk-tui -- src-tauri/src/commands/projects.rs` 只包含：新增 `ProjectDeployOptions`、拆出 `plan_project_deploy_with` 和 `ensure_deploy_row_usable`、新增测试。
- [ ] 手动验证：在一台没有安装 Cline、Warp 和 Antigravity 的机器上（或者在测试 HOME 中），在一个仓库里用 sk-tui 部署到 `.agents/skills`，可以成功。同样的操作用 CLI（`projects deploy … --agent cline`）仍然报 “Agent is not installed”。
