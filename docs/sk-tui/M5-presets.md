# M5 Preset

**PR**：PR-C　**前置**：M4　**REVIEW 深度**：Deep

## 目标

和桌面端的 PresetBar 一样，可以把某个 preset 的全部 skill **一次性部署到所选 targets**，也可以把它们**从所选 targets 中撤销**。

preset 操作**不经过变更集**，而是立即进入专门的预览，确认后执行。这与桌面端点击 preset 的交互，以及 CLI 的 `projects deploy --preset` / `presets deploy` 都一致；全局模式下的审计日志也与它们相同（`deploy_preset` 和 `undeploy_preset`）。

## 1. 界面

- `p`：把焦点切到 Presets 栏。窗口较矮时（高度小于 30 行），改为打开一个 preset 列表弹窗。
- Presets 栏放在 Skills 栏下方，固定 6 行高。每行显示：
  ```text
  ▸ Web Dev        12 个 skill   所选 targets：8/12
  ```
  `8/12` 的含义：preset 中有 12 个 skill，其中 8 个已经在**全部**所选 targets 上部署（按 snapshot 计算，不考虑 pending）。
- 焦点在 Presets 栏时可用的按键：

  | 键 | 作用 |
  |---|---|
  | `Enter` 或 `d` | 部署到所选 targets，进入预览 |
  | `u` | 从所选 targets 撤销，进入预览 |
  | `v` | 查看成员：弹出 skill 列表，每个 skill 带上它在所选 targets 上的圆点状态 |

- **前置条件**：
  - 变更集不为空时，拒绝执行 preset 操作，状态栏提示“请先执行（a）或清空（c）待执行的变更”。这样可以避免两种操作混在一起。
  - 没有选中 target 时，提示先选择 target。
  - preset 没有任何 skill 时，提示“preset 为空”。CLI 在这种情况下会报 `preset has no skills`。

## 2. Backend 新增的方法

```rust
pub struct PresetRequest {
    pub preset_id: String,
    pub deploy: bool,                 // true 为部署，false 为撤销
    pub targets: Vec<String>,         // 选中的 target id
}

pub trait Backend {
    // … M3 和 M4 中已有的方法
    fn preset_preview(&self, req: &PresetRequest) -> Preview;   // 沿用 M4 的 Preview 结构
    fn preset_execute(&self, req: &PresetRequest, force_remove: bool) -> Outcome;
}
```

## 3. 项目模式

把所有选中 targets 的 `deploy_keys` 合并、去重，作为 `agents`，**一次调用**覆盖所有 targets。这与 CLI 的 `--agent a --agent b` 一样，只要有一个冲突，整批都会被拒绝。

| 步骤 | 调用 |
|---|---|
| 部署预览 | `workspace_ops::deploy_to_project(store, &record.id, &[], Some(&preset_id), &agents, true)`。`report.targets` 中每一项都带 `agent`（组的 key），按它把结果分到各个 BatchPreview。冲突的处理与 M4 相同 |
| 撤销预览 | `commands::projects::plan_project_undeploy(store, &record.id, &skill_ids, &agents)`，其中 `skill_ids` 来自 `store.get_skill_ids_for_scenario(&preset_id)`。`safe` 的处理与 M4 相同 |
| 执行部署 | `workspace_ops::deploy_to_project(…, Some(&preset_id), &agents, false)` |
| 执行撤销 | `workspace_ops::undeploy_from_project(…, Some(&preset_id), &agents, force, false)`。如果有 `safe == false` 的项，与 M4 一样，需要先在二次确认中按 `F` |

> `preset` 参数既可以是 id 也可以是名称；这里一律传 id，避免重名时出现歧义（`resolve_scenario` 接受 id）。

## 4. 全局模式

- **部署**：`agents` = 所有选中 targets 的 `deploy_keys` 的并集。
- **撤销**：`agents` = 所有选中 targets 的 `member_keys` 的并集。

| 步骤 | 调用 |
|---|---|
| 部署预览 | `workspace_ops::run_preset_deployment(store, &preset_id, &agents, true, true)`。dry-run 时会执行 preflight，冲突的处理与 M4 相同。`creates` 和 `already` 由 snapshot 加 preset 成员计算 |
| 撤销预览 | 从 snapshot 列出这些 targets 上已部署的 preset 成员，并加上 preserved 的说明（与 M4 相同） |
| 执行 | `workspace_ops::run_preset_deployment(store, &preset_id, &agents, deploy, false)` |

> **注意**：不要传空的 `agents`。`select_preset_agents` 在 `requested` 为空时，会自动选中“所有已安装、已启用的 Coding agent”，这样会越过用户的选择。如果合并后的 `agents` 为空，直接在前置条件里拒绝。

## 5. 执行之后

与 M4 相同：重新加载 snapshot，调用 `reconcile`（变更集本来就是空的，这一步不会有影响），保存上次选中的 targets，然后弹出结果框。

**不改变“当前激活的 preset”**。部署和撤销都是叠加式的，与 CLI 的 `presets deploy/undeploy` 一致。**不要**调用 `apply`、`deactivate` 这类会切换激活 preset 的旧接口。

## 6. 测试

| # | 模式 | 场景 | 断言 |
|---|---|---|---|
| R1 | 项目 | 有两个 targets（两个自定义 agent，分别对应 `.a/skills` 和 `.b/skills`），preset 中有 2 个 skill，执行部署 | 两个目录中各有 2 个条目；预览中 creates 有 4 项，并且正确地分在两个 target 下 |
| R2 | 项目 | 其中一个 target 上已有一个冲突的目录 | 预览被阻塞，执行后两个 targets 都没有写入，即整批被拒绝 |
| R3 | 项目 | 部署后再撤销 | 条目被删除；preset 的成员关系不变（`get_skill_ids_for_scenario` 返回的结果不变） |
| R4 | 全局 | 部署到一个共享目录 | 两个 key 都有记录；`store.list_audit(None)` 中出现 action 为 `deploy_preset` 的条目 |
| R5 | 任意 | 变更集不为空时按 `d` | 状态提示出现；不调用 backend（用 fake backend 计数验证） |
| R6 | 任意 | 选中的 targets 的 `deploy_keys` 合并后为空 | 被拒绝，不调用 backend |

## 验收标准

- [ ] 测试通过。
- [ ] 手动验证：在临时仓库中对两个 targets 部署某个 preset，然后运行 `skills-manager-cli --json projects show <repo>`，结果与之一致。再撤销，目录中只剩下不属于该 preset 的 skill。
