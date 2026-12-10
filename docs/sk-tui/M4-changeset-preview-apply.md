# M4 变更集、计划预览与执行

**PR**：PR-C　**前置**：M3　**REVIEW 深度**：Deep（会写入和删除用户文件）

## 目标

用户在 Skills 栏勾选，勾选结果先进入**变更集**。按 `a` 后，用 dry-run 生成**计划预览**；确认后才真正写盘。写盘全部通过 `workspace_ops`，因此复制还是链接、冲突拒绝、未同步副本保护、审计日志，都与 CLI 完全一致。

## 硬性规则

1. **TUI 不自己写文件，也不自己写审计日志**。部署和撤销只能调用下面列出的函数。
2. 任何写盘之前，必须先给用户看过对应的预览，并得到确认。
3. 预览之后、执行时，`workspace_ops` 会重新规划一次。如果状态在这期间变了（例如冲突是后来才出现的），以执行时的结果为准，并把错误如实告诉用户。**不要**为了让执行通过而自动加上 `force`。

## 1. 变更集（`sk-tui/changeset.rs`，纯逻辑）

```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op { Add, Remove }

#[derive(Default)]
pub struct Changeset { items: BTreeMap<(String /*target id*/, String /*skill id*/), Op> }

impl Changeset {
    pub fn pending(&self, target: &str, skill: &str) -> Option<Op>;
    /// Effective state = pending op if any, else the snapshot cell.
    pub fn effective(&self, row: &SkillRow, target: &str) -> bool;
    /// Space on a skill with `targets` selected (see semantics below).
    pub fn toggle(&mut self, row: &SkillRow, targets: &[&TargetRow]);
    pub fn batches(&self, snapshot: &Snapshot) -> Vec<Batch>;
    pub fn counts(&self) -> (usize /*adds*/, usize /*removes*/);
    /// Drop items the new snapshot already reflects: Add on a Deployed cell,
    /// Remove on an Absent cell. Used after execute and after refresh.
    pub fn reconcile(&mut self, snapshot: &Snapshot);
    pub fn is_empty(&self) -> bool;
    pub fn clear(&mut self);
}

pub struct Batch {
    pub target_id: String,
    pub deploy_keys: Vec<String>,  // 部署用，取自 TargetRow.deploy_keys
    pub member_keys: Vec<String>,  // 全局模式撤销用，取自 TargetRow.member_keys
    pub add: Vec<String>,          // skill id，排序
    pub remove: Vec<String>,
}
```

### `toggle` 的语义

切换只在两个状态之间来回：所选 targets **全部有**，或**全部没有**。同时保持变更集中的条目最少：

- 如果所选 targets 上这个 skill 的 effective 状态全部为 true，就把它们都变成 false：
  - snapshot 中已部署的格：记为 `Remove`。
  - 只是挂着 `Add` 的格：删除这条 pending 记录。
- 否则，把 effective 为 false 的格都变成 true：
  - snapshot 中已部署、但挂着 `Remove` 的格：删除这条 pending 记录。
  - 其余的格：记为 `Add`。

处于禁用槽（`enabled == false`）的已部署副本也算“已部署”。对它执行 Remove 时，由 `plan_project_undeploy` 负责找到它。

### 显示

- Skills 栏的汇总标记和圆点都按 effective 状态计算。pending 的格用颜色或符号区分：`+`（待新增）、`−`（待移除）。
- 页脚显示 `待执行 +3 −1`。如果有 pending 项落在当前未选中的 targets 上，再加一句“（含 2 项在未选中的 target 上）”。

## 2. Backend 新增的方法

```rust
pub trait Backend {
    // … M3 中已有的方法
    fn preview(&self, batches: &[Batch]) -> Preview;                 // 不返回 Err，错误写入各个 BatchPreview
    fn execute(&self, plan: &ExecutePlan) -> Outcome;
    fn load_last_targets(&self) -> Vec<String>;
    fn save_last_targets(&self, target_ids: &[String]);
}

pub struct Preview { pub batches: Vec<BatchPreview> }
pub struct BatchPreview {
    pub target_id: String,
    pub target_label: String,
    pub creates: Vec<(String /*skill*/, PathBuf)>,
    pub already: Vec<String>,
    pub removes: Vec<PlannedRemoval>,     // skill, path, sync_status, safe
    pub not_deployed: Vec<String>,
    pub conflicts: Vec<(PathBuf, String)>,// 来自 AppError::TargetConflict 的 details
    pub error: Option<String>,            // 其他错误
    pub notes: Vec<String>,               // 提示信息（例如全局撤销时内容会被保留；M6 的重复加载警告）
}
impl BatchPreview { pub fn is_blocked(&self) -> bool { !self.conflicts.is_empty() || self.error.is_some() } }

pub struct ExecutePlan {
    pub batches: Vec<Batch>,                  // 已经去掉用户选择跳过的部分
    pub force_remove_targets: BTreeSet<String>, // 用户明确同意强制删除的 target（仅项目模式）
}
pub struct Outcome {
    pub done: Vec<(String, String)>,          // 已完成的 (target, skill)
    pub failed: Option<(String /*target*/, String /*message*/)>,
}
```

## 3. 项目模式的实现（`backend/project.rs`）

`project_ref` 一律传 `record.id`，skill 引用一律传 skill id，避免按名称解析时出现歧义。

| 步骤 | 调用 | 说明 |
|---|---|---|
| 新增的预览 | `workspace_ops::deploy_to_project(store, &record.id, &batch.add, None, &batch.deploy_keys, /*dry_run*/ true)` | `Ok(report)`：`report.targets` 中 `result == "would_create"` 的项放进 `creates`，`"already_deployed"` 的放进 `already`。`Err(e)`：如果 `e.downcast_ref::<AppError>()` 的 `kind == ErrorKind::TargetConflict`，从 `details.conflicts` 中取出 path 和 reason 放进 `conflicts`；其他错误放进 `error` |
| 移除的预览 | `commands::projects::plan_project_undeploy(store, &record.id, &batch.remove, &batch.deploy_keys)` | 直接用这份计划：每一项都带 `safe` 和 `sync_status`，比 dry-run 返回的错误信息更完整 |
| 执行移除 | `workspace_ops::undeploy_from_project(store, &record.id, &ids, None, &batch.deploy_keys, force, false)` | `force = force_remove_targets.contains(target_id)` |
| 执行新增 | `workspace_ops::deploy_to_project(store, &record.id, &batch.add, None, &batch.deploy_keys, false)` | |

## 4. 全局模式的实现（`backend/global.rs`）

| 步骤 | 调用 | 说明 |
|---|---|---|
| 新增的预览 | `workspace_ops::run_skill_deployment(store, &batch.add, &batch.deploy_keys, true, true)` | dry-run 时会执行 `preflight_add_skills_to_tools`；冲突的处理方式与项目模式相同。`creates` 的路径从 snapshot 计算：`target.dir.join(sync_engine::target_dir_name(&row.central_path, &row.name))`。snapshot 中已部署的放进 `already` |
| 移除的预览 | 不调用 API，直接从 snapshot 列出 `removes`（path 取自 `DeployedCell.path`，`safe = true`） | 加一条 note：“与部署记录不一致的内容不会被删除，会被保留（preserved）” |
| 执行移除 | `workspace_ops::run_skill_deployment(store, &batch.remove, &batch.member_keys, false, false)` | 传入**全部**成员 key，以便把未安装成员的旧记录也清理掉。如果 `report.preserved` 不为空，在结果中展示出来 |
| 执行新增 | `workspace_ops::run_skill_deployment(store, &batch.add, &batch.deploy_keys, true, false)` | |

## 5. 执行顺序与失败处理

- 按 batch 的顺序执行。每个 batch 内**先移除、后新增**。
- **遇到第一个错误就停止**。`Outcome.done` 记录已经完成的部分，`failed` 记录失败的 target 和错误信息。
- 执行结束后，无论成功还是失败：
  1. 重新加载 snapshot。
  2. 调用 `changeset.reconcile(&snapshot)`。已经生效的项会被丢弃，未完成的项保留在变更集中，方便用户重试。
     **不要**只依据 `Outcome.done` 来判断哪些完成了：全局部署被拒绝时，`scenario_service::refusals_to_error` 的语义是“其余部分已经执行”，`Err` 并不代表什么都没做。以磁盘和数据库的实际状态为准。
  3. 如果至少有一项成功，调用 `save_last_targets(selected_targets)`。
  4. 弹出结果框，显示完成了多少新增和移除、失败信息（原样展示错误文本，其中包含被拒绝的路径），以及全局撤销中被保留的 `preserved` 路径。
- 执行是阻塞调用。`App` 先设置 `modal = Working`，并把任务放进 `pending_job`。事件循环会**先画出“执行中…”这一帧，再执行任务**，执行完再画一次：

  ```text
  loop { draw(); if let Some(job) = app.take_job() { app.run_job(job); continue; } handle(event::read()?) }
  ```

## 6. 预览弹窗（`ui/preview.rs`）

```text
┌ 计划预览 ───────────────────────────────────────────────────────────────┐
│ .claude/skills  (Claude Code)                                            │
│   + brainstorming      → ~/code/foo/.claude/skills/brainstorming  [link] │
│   = code-review        已存在                                            │
│   − old-skill          ~/code/foo/.claude/skills/old-skill   ⚠ project_newer │
│ .agents/skills  (Antigravity / Cline / Warp / GitLab Duo)                │
│   ✗ pdf-tools          冲突：该位置已有其他内容（不是这个库 skill）      │
├──────────────────────────────────────────────────────────────────────────┤
│ 1 个 target 有冲突，无法执行。  s 跳过有冲突的 target   Esc 返回           │
└──────────────────────────────────────────────────────────────────────────┘
```

- `[link]` 或 `[copy]` 按以下方式预估：项目模式下，同步设置为 symlink 时显示 link。**例外**：Antigravity 已安装并启用、且读取该目录时，显示 copy，这与 `commands::projects::project_sync_mode` 的规则一致。该函数是私有的，**不要**改成 pub 来调用，在 TUI 中按同样的规则判断：所在组的 `member_keys` 包含 `antigravity`，并且在 `list_tool_info` 中 antigravity 已安装、已启用。这只是**展示用的预估**，实际写入仍以 `apply_project_deploy` 为准。全局模式下用 `sync_engine::sync_mode_for_tool`。
- 按键：
  - **没有阻塞项**：`Enter` 执行，`Esc` 返回。
  - **有阻塞项**：不能按 Enter。`s` 只执行没有阻塞的 batch；`Esc` 返回。
  - **项目模式下有 `safe == false` 的移除项**：按 Enter 后，先弹出第二个确认框，列出这些副本，并说明“这些副本含有库中没有的内容，删除后无法恢复”。按 `F`（大写，避免误触）强制删除，相应的 target 加入 `force_remove_targets`；按 `s` 跳过这些 skill，从对应 batch 的 `remove` 中去掉凡是有不安全副本的 skill id；按 `Esc` 取消。这一流程与桌面端 `confirmUnsyncedRemoval` 的“先确认再删除”一致。
- 预览过长时可以滚动，用 `↑↓` 和 `PgUp/PgDn`。

## 7. 记住上次选中的 targets

| 模式 | settings 键 | 值 |
|---|---|---|
| 项目 | `project_last_used_export_agents:<project_id>`（**与桌面端 `ProjectDetail.tsx` 中的键相同**） | target id 组成的 JSON 数组，也就是组的 key |
| 全局 | `tui_last_used_global_targets` | target id 组成的 JSON 数组 |

- 启动时读取，只保留当前可选的 targets。读不到或结果为空时，默认选中第一个可选的 target。
- 读写分别用 `store.get_setting` 和 `store.set_setting`。读写失败时静默忽略，不影响主流程。

## 8. 退出和刷新时的保护

- 变更集不为空时按 `q`、`Esc` 或 `Ctrl-C`：弹出 ConfirmQuit（“有 N 项未执行的变更，确定退出？y/N”）。
- 按 `r` 时不需要确认。刷新后调用 `changeset.reconcile(&snapshot)`，丢弃已经生效的 pending 项。

## 9. 测试

### 纯逻辑（`changeset.rs`）

- 单个 target：Absent 切换后变为 Add，再切换一次后 pending 被清除。
- 两个 targets，其中一个已部署：切换后只有未部署的那个变为 Add；再切换一次后，两个 targets 的格都是 Remove 或清除状态。
- 一个格是 Deployed 并挂着 Remove，切换后 pending 被清除，恢复原状态。
- `batches()`：按 target 分组；add 和 remove 都排好序；没有变更的 target 不生成 batch。
- `reconcile()`：Add 的格变成 Deployed 后，该项被丢弃；Remove 的格变成 Absent 后，该项被丢弃；其他项保留。

### 项目模式端到端（临时 store、自定义 agent，参照 M3 的 fixture）

| # | 场景 | 断言 |
|---|---|---|
| P1 | 新增 demo，sync_mode 为空（默认 symlink） | 预览的 creates 中包含正确路径；执行后该路径是指向库中目录的链接；snapshot 中为 Deployed；Unix 上 `classify_target` 返回 `LinkToSource` |
| P2 | 设置 `sync_mode = "copy"` 后新增 | 执行后是真实目录，内容与库一致 |
| P3 | 预先在目标路径放一个不相关的目录 | 预览被阻塞，conflicts 中包含该路径；不执行；文件系统没有变化 |
| P4 | 以复制方式部署后修改工作区中的副本，再移除 | 预览中 `safe == false`；不 force 执行时，execute 返回 failed，副本仍在；force 执行后副本被删除 |
| P5 | 两个 batch，第二个会失败（预览后再人为制造冲突） | 第一个 batch 已完成，第二个失败；变更集中只剩第二个 batch 的项 |
| P6 | 执行成功后 | `project_last_used_export_agents:<id>` 中写入了所选 target id |

### 全局模式端到端

| # | 场景 | 断言 |
|---|---|---|
| G1 | 两个自定义 agent 共用一个 skills_dir，新增 demo | `store.get_all_targets()` 中两个 key 都有 status 为 ok 的记录；目录中只有一个条目 |
| G2 | 再把它移除 | 两条记录都被删除，目录中的条目也被删除 |
| G3 | 目标位置已有一个不相关的目录 | 预览被阻塞，conflicts 不为空 |

## 验收标准

- [ ] 以上测试全部通过；三个平台的 CI 通过，Windows 上会用到 junction 和复制的路径。
- [ ] 手动验证（在 PR 中附录屏）：在一个临时仓库中，用 sk-tui 给 `.claude/skills` 部署 2 个 skill，再移除 1 个。之后：
  - `skills-manager-cli --json projects show <repo>` 的结果与之一致；
  - 如果手边有桌面端，桌面端显示的状态也与之一致。
- [ ] 代码中不直接调用 `std::fs` 的写入或删除函数。PR 描述中附上 `grep -rn "fs::remove\|fs::write\|create_dir" src-tauri/src/bin/sk-tui` 的结果，应当为空，测试代码除外。
