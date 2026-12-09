# M3 TUI 骨架（只读）

**PR**：PR-C　**前置**：M2　**REVIEW 深度**：Standard

## 目标

完成终端界面框架。用户可以浏览：

- **Targets**：目录组，以及每组对应的 agent 和状态。
- **Skills**：库中的 skill，以及它们在所选 targets 上的部署状态。
- **工作区独有的 skill**：存在于工作区、但不在库中的 skill。

本阶段**不写入任何东西**。唯一的例外是 M2 中已经实现的注册流程。

## 1. 终端生命周期（`main.rs`）

- 这项检查必须放在 `Args::parse()` **之后**：桌面端发布桥接副本时（M8），会在非终端环境下运行 `sk-tui --version` 来校验副本，这个调用必须成功。
- 用 `std::io::IsTerminal` 检查 stdout。如果不是终端，打印以下内容后以退出码 2 退出：
  `sk-tui needs an interactive terminal; use skills-manager-cli for scripts`。
- 用 ratatui 自带的 `ratatui::init()` / `ratatui::restore()` 管理终端。它们会处理 raw mode、alternate screen，并安装 panic hook。如果 M0 选定的 ratatui 版本没有这两个函数，就自己实现：进入时开启 raw mode 和 alternate screen；panic hook 中先恢复终端，再调用原来的 hook。
- 正常退出、`?` 传播出来的错误、panic 这三种情况下，终端都要恢复。M3 的手动验收会专门测 panic 的情况。
- 事件循环：同步阻塞地调用 `event::read()`。`Resize` 事件只触发重绘。**不引入 async runtime**。

## 2. Backend 抽象（`sk-tui/backend/mod.rs`）

M3 只定义下面两个方法。M4 和 M5 会在此基础上增加方法。

```rust
pub trait Backend {
    fn mode(&self) -> &ModeInfo;
    fn snapshot(&self) -> anyhow::Result<Snapshot>;
}

pub enum ModeInfo {
    Global { home: PathBuf },
    Project { record: ProjectRecord, via_ancestor: bool },
}
```

`App` 只持有 `Box<dyn Backend>`，这样可以在测试中替换成 fake 实现。

## 3. 数据模型（`sk-tui/model.rs`）

```rust
pub struct Snapshot {
    pub sync_mode: SyncModeLabel,        // store.get_setting("sync_mode")：None 或 "symlink" → Symlink，"copy" → Copy
    pub targets: Vec<TargetRow>,
    pub skills: Vec<SkillRow>,           // 库中的 skill，按名称排序（不区分大小写）
    pub project_only: Vec<ProjectOnlyRow>, // 仅项目模式
    pub presets: Vec<PresetRow>,         // M5 使用，M3 先加载
}

pub struct TargetRow {
    pub id: String,                  // 见下文“id 规则”
    pub dir: PathBuf,                // 绝对路径
    pub dir_label: String,           // 项目模式：".claude/skills"；全局模式："~/.claude/skills"
    pub member_keys: Vec<String>,    // 以此目录为主目录的所有 agent
    pub member_names: Vec<String>,
    pub deploy_keys: Vec<String>,    // 调用部署 API 时传入的 key（见下文）
    pub installed: bool,
    pub enabled: bool,
    pub selectable: bool,
    pub unavailable: Option<Unavailable>, // NotInstalled | Disabled | (M6) UniversalNeedsOwner
    pub is_universal: bool,          // M6 设置；M3 一律为 false
    pub extra_readers: Vec<String>,  // M6 设置；M3 为空
    pub category: ToolCategory,
}

pub struct SkillRow {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub source_type: String,
    pub central_path: PathBuf,       // M4 计算目标目录名时使用：sync_engine::target_dir_name
    pub cells: BTreeMap<String /* TargetRow.id */, Cell>,
}

pub enum Cell { Absent, Deployed(DeployedCell) }

pub struct DeployedCell {
    pub path: PathBuf,
    pub sync_status: Option<String>, // 仅项目模式："in_sync" | "project_newer" | "center_newer" | "diverged"
    pub enabled: bool,               // 项目模式：false 表示在 *-disabled 目录中；全局模式恒为 true
    pub link: LinkKind,              // Link | Copy | ForeignLink | Unknown
}

pub struct PresetRow { pub id: String, pub name: String, pub skill_ids: Vec<String> }
pub struct ProjectOnlyRow { pub name: String, pub relative_path: String, pub target_id: String, pub path: PathBuf }
```

`LinkKind` 由 `app_lib::core::sync_engine::classify_target(&path, Some(&central_path))` 得出：`LinkToSource` 为 Link，`RealDir` 为 Copy，`ForeignLink` 为 ForeignLink，其他情况或出错为 Unknown。**不要**自己用 `is_symlink` 判断，因为 Windows junction 的处理以 sync_engine 为准。

## 4. 两种模式的 snapshot 怎么构建

### 项目模式（`backend/project.rs`）

```text
groups = commands::projects::project_agent_groups(store, &record)              // key, shared_by, skills_root
rows   = commands::projects::get_project_agent_targets_internal(store, id)     // key, display_name, installed, enabled
infos  = tool_service::list_tool_info(store)                                   // 把 shared_by 映射为显示名称
for g in groups:
   row = rows 中 key == g.key 的那一项
   TargetRow {
     id = g.key,
     dir = g.skills_root,
     dir_label = 相对 record.path 的路径（strip_prefix 失败时用绝对路径），
     member_keys = g.shared_by,
     deploy_keys = vec![g.key],          // 项目 API 内部会把同目录的 agent 归到同一组
     installed = row.installed, enabled = row.enabled,
     selectable = installed && enabled,
     unavailable = !installed → NotInstalled；!enabled → Disabled
   }
variants = commands::projects::get_project_skills_internal(store, id)          // 每份副本一项
library  = store.get_all_skills()；tags = store.get_tags_map()
对每个库中的 skill s 和每个 target t：
   如果 variants 中有一项满足 v.agent == t.id && v.center_skill_id == Some(s.id)，该格为 Deployed
   （sync_status 和 enabled 取自这一项；link 由 classify_target(v.path, s.central_path) 判定）
   否则为 Absent
project_only = variants 中 in_center == false 的项
```

`linked` 类型的工作区只有一个组，上面的 API 已经处理好了，无需特殊处理。

### 全局模式（`backend/global.rs`）

```text
infos   = tool_service::list_tool_info(store)        // key, display_name, installed, enabled, skills_dir, category
按物理目录把 infos 分组：key 为 dunce::canonicalize(skills_dir)，失败时退回 skills_dir 原值
   组内顺序与 infos 的顺序相同；组 id 取组内第一个成员的 key
   deploy_keys = 组内 installed && enabled 的成员
   selectable  = !deploy_keys.is_empty()
   installed   = 组内有任一成员已安装；enabled = 组内有任一已安装成员已启用
   dir_label   = 把 home 前缀替换为 "~"
targets = store.get_all_targets()                     // SkillTargetRecord：skill_id、tool、target_path、mode、status
单元格 (s, t)：存在 r.skill_id == s.id && r.status == "ok" && r.tool ∈ t.member_keys 时为 Deployed
   link 来自 r.mode（"symlink" → Link，"copy" → Copy）；sync_status = None
```

> 为什么按目录分组：Cline 和 Warp 共用 `~/.agents/skills`，Amp 和 Replit 共用 `~/.config/agents/skills`。在 TUI 中把同一个物理目录分成两行显示，会让用户以为能单独控制其中一个。M4 部署时会把 `deploy_keys` 全部传入，`scenario_service` 中已有的共享目录逻辑保证只写一次，同时为每个 key 都写入记录，桌面端看到的状态也就一致。

## 5. 布局（`sk-tui/ui/`）

```text
┌ sk-tui · 工作区 foo  ~/code/foo  (经由上级目录)   同步方式: symlink ─────────────┐
│ Targets (2/9 已选)         │ Skills  128                                          │
│ ▸[x] .claude/skills        │   [x] brainstorming            ●●                    │
│      Claude Code       12  │   [-] code-review              ●○   ↑项目更新         │
│  [x] .agents/skills        │ ▸ [ ] pdf-tools                ○○                    │
│      Antigravity/Cline/…  3│   …                                                  │
│  [ ] .cursor/skills        │ ── 仅在工作区（未入库） 2 ──────────────────────────  │
│      Cursor             0  │   my-local-skill   .claude/skills                    │
│  ·  .kiro/skills  未安装   │                                                      │
├────────────────────────────┴──────────────────────────────────────────────────────┤
│ Tab 切换  ↑↓ 移动  Space 选择 target  x 只选当前  r 刷新  ? 帮助  q 退出          │
└───────────────────────────────────────────────────────────────────────────────────┘
```

- **Targets 栏**：宽度约 32%，最少 28 列。可选的行排在前面；不可选的行置灰，排在后面，并标出原因（未安装或已禁用）。每行右侧显示已部署的 skill 数。
- **Skills 栏**：
  - 左侧的汇总标记只统计**当前选中的 targets**：全部已部署为 `[x]`，部分为 `[-]`，都没有为 `[ ]`。
  - 右侧的圆点按选中 target 的顺序，每个 target 一个：●（已部署）、○（未部署）、◌（已部署但处于禁用槽）。
  - 状态标记：只要选中 target 中有任一副本不是 in_sync，就显示一个标记，优先级为 diverged > project_newer > center_newer。文案分别是 `≠分歧`、`↑项目更新`、`↓库更新`。
  - 没有选中任何 target 时，Skills 栏只显示提示：“在左侧用 Space 选择要配置的 target”。
- **页眉**：显示模式、路径、`via_ancestor` 标记、同步方式。
- 写入方式（link 或 copy）的预估在 M4 中实现，M3 不显示。规则见 M4 第 6 节。
- 终端小于 60×15 时，只显示“终端太小”。

## 6. 按键表（完整列出，标注实现阶段，避免后面冲突）

| 键 | 作用 | 阶段 |
|---|---|---|
| `Tab` / `Shift-Tab` | 在 Targets、Skills、(M5) Presets 之间切换焦点 | M3 |
| `↑` `↓` / `k` `j`，`PgUp` `PgDn`，`g` `G` | 移动、翻页、到顶、到底 | M3 |
| `Space`（Targets 栏） | 选中或取消当前 target（不可选的行不响应，并在状态栏说明原因） | M3 |
| `x`（Targets 栏） | 只选中当前 target，取消其他所有选择 | M3 |
| `r` | 重新加载 snapshot（M4 起会同时 reconcile 变更集） | M3 |
| `q` / `Ctrl-C` | 退出（变更集不为空时先确认） | M3 |
| `Esc` | 关闭弹窗；没有弹窗时与 `q` 相同 | M3 |
| `Space`（Skills 栏） | 把当前 skill 加入或移出变更集 | M4 |
| `a` | 预览变更集，确认后执行 | M4 |
| `c` | 清空变更集 | M4 |
| `p` | 焦点切到 Presets，或打开 preset 列表 | M5 |
| `/` | 搜索 skill | M7 |
| `t` | 按标签筛选 | M7 |
| `Enter`（Skills 栏） | 查看 skill 详情 | M7 |
| `?` | 帮助（M3 先给一个列出上表的简版） | M3 / M7 |

## 7. App 状态机（`sk-tui/app.rs`）

```rust
pub struct App {
    backend: Box<dyn Backend>,
    snapshot: Snapshot,
    focus: Pane,                      // Targets | Skills | Presets(M5)
    target_cursor: usize,
    skill_cursor: usize,
    selected_targets: Vec<String>,    // 有序，按 snapshot.targets 的顺序
    modal: Option<Modal>,             // Help | ConfirmQuit | (M4) Preview …
    status: Option<StatusMsg>,        // 底部一行提示，下次按键时清除
    lang: Lang,
    should_quit: bool,
}
impl App {
    pub fn new(backend: Box<dyn Backend>, lang: Lang) -> anyhow::Result<Self>;
    pub fn on_key(&mut self, key: KeyEvent);       // 唯一的输入入口
    pub fn render(&self, f: &mut Frame);           // 委托给 ui::*
}
```

- 初始选中的 targets 在 M4 中会改为“上次使用的 targets”。M3 默认选中**第一个可选的 target**。
- `on_key` 不能 panic。所有 `Result` 错误都转成 `status`，显示在底部。

## 8. 测试

- **Snapshot 构建测试**，使用真实 backend 和临时 store：
  - **项目模式**：参照 CLI `project_tests::fixture()` 的写法：用一个自定义 agent，`project_relative_skills_dir = ".test/skills"`，库中放一个 skill `demo`。先调用 `workspace_ops::deploy_to_project` 把 demo 部署进去，再构建 snapshot。期望：`.test/skills` 这一行可选，demo 在该 target 上是 Deployed，`sync_status == "in_sync"`。再在工作区里手动建一个不在库中的 skill，它应该出现在 `project_only` 中。
  - **全局模式**：设两个自定义 agent，`skills_dir` 指向**同一个**临时目录；用 `run_skill_deployment` 部署后，再构建 snapshot。期望：两个 agent 合成一行，`deploy_keys` 中两个 key 都有，demo 为 Deployed。
- **界面测试**：用 `ratatui::backend::TestBackend` 渲染到 100×30 的缓冲区，对缓冲区文本做 `contains` 断言，不做逐字快照：
  - 页眉中有工作区名称。
  - 不可选的行带有“未安装”字样。
  - 没有选中 target 时，显示选择提示。
  - 在 50×10 的缓冲区中，显示“终端太小”。
- **按键测试**：用 fake backend 构造 `App`，依次发送按键，检查 `selected_targets`、`focus` 和 cursor 的变化。确认在不可选的行上按 `Space` 不会改变选择，而是出现状态提示。

## 验收标准

- [x] 在一个真实仓库和主目录中分别运行 `sk-tui`，都能正常显示和导航。在 PR 中附两张截图或 asciinema 录屏。
- [x] 在 `App::on_key` 中临时加一行 `panic!`（只为本次验证，不要提交）：退出后终端恢复正常，没有残留 raw mode。
- [x] 运行期间没有任何文件写入：用 `find <repo> -newer <stamp>` 在操作前后对比。
- [x] 测试通过，clippy 无警告。

### 验收记录（2026-12-09 review）

M3 与 M2 同在 `bcf0a36` 提交，无 PR；需要真终端的验收项在 CNB 云端 pty 里执行（build `cnb-5ao-1k9cdnqgd`，临时分支 `tui/m3-verify`，脚本 `scripts/ci-verify-m3.sh`；脚本自身问题的修复重跑为 build `cnb-t4m-1k9cd7dbv`，两次的会话录屏都在 build 日志里）：

- 显示与导航：在隔离 HOME 的 fixture（已注册仓库 + 5 个自定义 agent，其中两个共用同一目录 + 2 个库 skill + 1 个仅工作区 skill）上，分别从仓库目录（项目模式）和主目录（全局模式）启动 sk-tui，逐键发送 j / Space / r / Tab / ? / q 后退出码 0。pty 录屏（ANSI 原始捕获）显示：页眉、Targets/Skills 两栏、圆点与汇总标记、仅工作区分区、帮助弹窗均正常渲染；光标移动、选择切换（标题计数 1→2→1）、`r` 的 Reloaded 状态都可见；不可选行置灰并标出原因（窄栏内截断为 `not in…`）。全局模式里 `~/.agents/skills` 由 Cline/Warp/两个自定义 agent 合成一行的分组也得到实证。
- panic 恢复：在 `App::on_key` 临时插入 `panic!`（验证后用字节比对 + root 侧 `git diff` 双重确认已还原、工作区干净）后按任意键：进程以 101 退出，panic 消息与 backtrace 到达终端，`stty -a` 与干净 pty 完全一致（isig/icanon/echo 全部恢复，无 raw mode 残留）。
- 无写入：两种模式下 `find <repo> -newer <stamp>` 为空，所有 agent skill 目录同样为空。信息项：`~/.skills-manager/` 下的 db 与 lock 文件 mtime 变化，属 store 启动路径（CLI 每次调用同样发生），不是 TUI 写入。
- 测试与 clippy：CNB Linux `cargo test` 绿（lib 718 中 711 过 7 忽略、sk-tui 34 全过、CLI 25 全过）；clippy 的 33 条警告全部位于 M0–M3 未触碰的既有 lib 文件（见 M0-findings），`src/bin/sk-tui/` 与 `workspace_ops.rs` 为零。
