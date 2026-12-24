# AI 分类后台任务与百炼 CLI 修复 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 让“开始 AI 分类”在后台持续推进、切换页面不中断；左侧菜单底部始终提供 AI 任务入口与实时百分比，右侧任务页可查看进度并停止任务；修复百炼 CLI 因 `--max-tokens 4096` 被 reasoning 占满而返回空 `content` 的失败。

**Architecture:** Rust 端新增单任务 `AiTaskManager`（内存快照 + 取消标志 + 续跑计划），命令 `start_ai_organization` 立即返回并在后台线程按现有 20 条/批调用 provider、解析并逐批落盘，通过 `ai-task-updated` 事件推送快照。前端 `AiTaskProvider` 订阅事件维护全局状态，`Sidebar` 固定入口 + `/tasks` 任务页读取同一状态；`AiSkillGroups` 只负责发起任务和展示现有分组，不再自己执行分析。

**Tech Stack:** Rust / Tauri 2、Tokio/标准线程、`reqwest`、React 19、TypeScript、Vite、React Router 7、i18next、Vitest + Testing Library、Tailwind design tokens。

**Spec:** [2026-12-24-ai-task-background-design.md](../specs/2026-12-24-ai-task-background-design.md)（已获用户批准，commit `ef2a94a`）。实现与本计划冲突时以 spec 为准并先修订文档。

---

## Global Constraints

- 工作目录：`/Users/yangu/Documents/deepseek-harness/skill-manager`。实现分支 `feat/ai-task-background`（从含设计文档提交的 `ef2a94a` 切出）；实施期间不要直接改 `main`，最终通过 PR 合并到 `upstream/main`（`xingkongliang/skills-manager`）。
- 不新增任何 npm / Cargo 依赖；复用现有 stack（Rust 标准线程、`chrono`、`serde`、`reqwest`，前端 React 19、lucide-react、i18next、react-router-dom）。
- 所有用户可见文案同时写 `src/i18n/zh.json` 与 `src/i18n/en.json`，保持 key 对称；`node scripts/check-i18n.mjs` 必须通过。
- 只使用现有设计 tokens（`bg-surface`、`text-muted`、`bg-accent`、`border-border-subtle` 等）和既有 `app-*` utility class；不写裸十六进制颜色，不破坏 `node scripts/check-ui-spec.mjs`。
- 安全与数据：不打印、不持久化 API Key 或 `reasoning_content` 原文；错误信息只暴露 provider 名、`finish_reason` 等诊断；provider 调用不得持有 `lock_ai_organization_writes()`；每批 `merge_analysis + write_organization_file` 必须在该写锁内完成原子读写；取消只杀本次 CLI 子进程组，绝不杀无关进程。
- 任务状态只在内存中（应用重启清空快照和续跑计划），不引入新数据库、队列、多任务并行或跨重启恢复；已落盘的分类结果继续由 `ai-organization.json` 保存。
- TDD：每个行为改动先写失败测试并运行确认按预期失败，再写最小实现使测试通过；不删除、不弱化既有断言来“变绿”。既有测试若因 API 替换需要改写，必须迁移其场景覆盖。
- 仓库 `.gitignore` 忽略 `docs`；只对当前 spec/plan 文件使用 `git add -f docs/superpowers/...`，不要加其他忽略文件（`.cache`、`.npm-cache`、`.prototype`、`LocalApps`、构建产物等）。
- 完成声明前运行真实验证命令并阅读完整结果；失败或未覆盖项如实报告。

## Review Focus (expected failure modes / regression risks)

| # | 风险 / 输入类 | 预期行为 | 负责测试 |
|---|---|---|---|
| 1 | 同一任务被快速点击、并发命令启动两次 | 仅第一个 provider pass 运行；第二个请求立即返回 `Err(InvalidInput)` 且不覆盖 Running 进度、不产生第二份写入。前端运行中禁用按钮且按钮点击幂等。 | Task 2 `start_rejects_concurrent_run`；Task 3/4 按钮运行态禁用测试 |
| 2 | 取消与当前批 provider 返回/落盘竞态 | 若取消在当前批保存前被观察到，丢弃该批不写盘、不计数，状态 `cancelled` 且该批+后续都在续跑计划；若已进入保存临界区，允许该批完整落盘并计数，随后 `cancelled`，未处理批进入续跑计划；整轮最后一批已保存完时以 `completed` 为准。 | Task 2 `cancel_discards_in_flight_batch_and_resume_plan_runs_it`、`cancel_between_batches_preserves_saved_batch_and_marks_cancelled` |
| 3 | 强制重分析中断后，技能被删除或新增 | 续跑计划只保留当前库仍存在的 ID；同时并入当前组织文件缺失的新技能；已删除技能不调用 provider。 | Task 2 `force_cancel_with_existing_results_resumes_all_unprocessed`、`resume_filters_deleted_skills_and_adds_new_missing_skills` |
| 4 | provider 只返回部分有效项或整批畸形 | 每批只计实际有效保存条数；部分批次仍 `completedBatches += 1`；全部批次跑完若仍有计划内 ID 未保存，终态必须 `failed`（不能 100% completed），续跑只处理缺失 ID。 | Task 2 `partial_batch_counts_only_saved_items_and_fails_then_retries_missing` |
| 5 | 前端初始 `getAiTask` / `start` 响应晚于更新的 `ai-task-updated` 事件到达 | 旧响应不得覆盖较新事件快照（用事件版本号/序号防回退）；任务结束事件后 AI 分组页重新拉取分析结果。 | Task 3 `AiTaskContext.test.tsx` stale initial load 测试；Task 4 terminal task 刷新测试 |

---

## 目标架构与共享约定（4 个实现任务都必须遵守）

### 后端数据契约（`src-tauri/src/core/ai_task.rs`）

```rust
pub const AI_TASK_UPDATED_EVENT: &str = "ai-task-updated";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AiTaskStatus {
    Idle,
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTaskSnapshot {
    pub task_id: Option<String>,
    pub status: AiTaskStatus,
    pub cancel_requested: bool,
    pub total_skills: usize,      // 当前库内技能总数（任务启动时冻结）
    pub analyzed_skills: usize,   // 上述技能中已有有效分析结果的个数
    pub total_items: usize,       // 本次计划处理的技能数
    pub processed_items: usize,   // 本次已有效落盘的技能数
    pub total_batches: usize,     // ceil(total_items / 20)
    pub completed_batches: usize, // 至少成功保存 1 条有效结果的批次数
    pub percent: u8,              // floor(processed_items * 100 / total_items)；空 plan 为 100
    pub started_at: Option<i64>,  // Unix ms
    pub finished_at: Option<i64>,
    pub error: Option<String>,
}
```

初始快照：`taskId=null, status=idle, cancelRequested=false, totalSkills=0, analyzedSkills=0, totalItems=0, processedItems=0, totalBatches=0, completedBatches=0, percent=0, startedAt=null, finishedAt=null, error=null`。

`AiTaskManager` 公开接口（命令层只依赖这些）：

```rust
pub struct AiTaskManager { /* Mutex<Inner> 内部实现自定 */ }

impl AiTaskManager {
    pub fn new() -> Self;
    pub fn snapshot(&self) -> AiTaskSnapshot;
    pub fn cancel(&self) -> AiTaskSnapshot;
    pub fn start<F, E>(
        self: &Arc<Self>,
        store: Arc<SkillStore>,
        force: bool,
        provider: F,
        emit: E,
    ) -> Result<AiTaskSnapshot, AppError>
    where
        F: Fn(&AiSettings, &str, Option<&AtomicBool>) -> Result<String, AppError> + Send + 'static,
        E: Fn(AiTaskSnapshot) + Send + Sync + 'static;
}
impl Default for AiTaskManager { fn default() -> Self { Self::new() } }
```

`provider` 依赖注入用于单测（不启动真实 `bl`）；生产命令传 `call_provider_blocking_cancellable`。`emit` 单测里用 `mpsc::Sender<AiTaskSnapshot>`，生产用 `AppHandle::emit`。命令层和测试都必须使用上面的 camelCase 序列化字段名。

### 后端任务生命周期（Task 2 的权威规则）

1. **启动校验（不改变旧快照）**：先看锁内 `status == running` → `Err(AppError::invalid_input("已有 AI 分析任务正在运行"))`。随后读取 `load_ai_settings(&store)` 与 `store.get_all_skills()`；`!settings.enabled` → `Err(AppError::invalid_input("AI 技能整理未启用，请先在设置中启用 AI 技能整理并配置模型"))`。再次短暂加锁：若此时已 running → 同样报并发错误；否则生成 `taskId`（如 `format!("ai-{}", Utc::now().timestamp_millis())`，测试唯一性可加原子计数），设置 Running 状态并立刻释放锁，然后启动后台线程。空设置校验失败时快照保持之前的值（不把旧的 completed/failed 清成 idle）。
2. **续跑计划选择**：`todo` = 启动时 `store.get_all_skills()`（冻结有序列表）。`load_organization_file(&store)` 取已有分析（只读，不写盘）。`force=true` → `plan = todo` 全部。`force=false` → 计划 ID 集合 = (`resume_ids ∩ todo ids`) ∪ (`todo ids \ file.skills keys`)；按 `todo` 顺序生成 `plan`。`resume_ids` 是 manager 内存中最近一次 failed/cancelled 任务未成功保存的计划 ID；completed 或空 plan 清空它；新 `force=true` 丢弃旧计划。应用重启/新建 manager 后 `resume_ids` 为空。
3. **初始 Running 快照**：`task_id` 新值，`total_skills = todo.len()`，`analyzed_skills = todo 中已在 file.skills 里的数量`，`total_items = plan.len()`，`processed_items=0`，`total_batches = plan.len().div_ceil(BATCH_SIZE)`，`completed_batches=0`，`percent = 0`（总项为 0 时终态直接 completed 且 `percent=100`），`started_at=now_ms`，`finished_at=null`，`error=null`，`cancel_requested=false`。先把状态写成 Running 再启动线程；线程开始后可 emit 一次 Running。
4. **空计划**：不调用 provider，直接 Completed：`total_items=0,total_batches=0,processed_items=0,completed_batches=0,percent=100,analyzed_skills` 按已有 file 统计，`finished_at=now`，清空 `resume_ids`，emit。
5. **逐批处理**：加载一次 `custom_prompt = load_ai_settings(&store)?.custom_prompt`（或初始 settings）和初始 `settings`；每批从 `todo` 中按 plan ID 顺序取最多 `BATCH_SIZE=20` 个 `SkillRecord`，`build_analysis_prompt(&batch_skills, &custom_prompt)`。循环入口和每次 provider 返回后、保存前都要检查 `cancel.load(Ordering::SeqCst)`（以及 provider 返回的 `Err` 是否 `ErrorKind::Cancelled`）：
   - 若在调用 provider 前已取消：不调用 provider，立即把剩余（当前批及之后）记为未完成 → `Cancelled`。
   - provider 返回 `Err(Cancelled)` 或返回时取消标志已置位：丢弃该批结果不写盘、不计 processed/completedBatches，当前批及后续全留在未完成集合 → `Cancelled`。
   - provider 返回其他 `Err`：当前批及后续留在未完成集合，保留已保存前批，状态 `Failed`，`error = err.message`。
   - `parse_analysis_response(&raw, &valid_batch_ids)` 返回 `Err`：当前批不保存，当前批+后续留未完成，状态 `Failed`，`error = err.message`。
   - 解析成功后、进入保存前再次检查取消标志；若已取消：丢弃整批（不部分保存），当前批+后续留未完成 → `Cancelled`。
   - 否则获取 `lock_ai_organization_writes()`，**在锁内重新 `load_organization_file(&store)`**（不能沿用请求前的旧副本，以免覆盖期间 `save_ai_settings` 更新的 `custom_prompt` 或别处写入），`merge_analysis(&mut file, &parsed_items, &model, now)`，`write_organization_file(&store, &file)`，释放锁。把本批实际返回的有效条目（`parsed_items` 中的 id）从 `remaining` 集合移除；`processed_items = plan.len() - remaining.len()`；`completed_batches += 1`；`analyzed_skills = plan 中其 id 存在于最新 file.skills 的数量`；`percent = floor(processed_items*100 / plan.len())`；保留旧 `error=null`；emit Running 更新（字段 `status=running`）。部分批次缺的 ID 不从 `remaining` 移除；后续批照常继续。
6. **终态**：全部批循环结束后：
   - `remaining` 为空 → `Completed`：`percent=100`，`finished_at=now`，`error=null`，`resume_ids` 清空，emit。
   - `remaining` 非空且是取消路径 → `Cancelled`：`finished_at=now`，`error=null`（或固定 `"AI 分析任务已停止"` 可接受但不要当错误弹窗；首选用 `None`），`resume_ids = remaining 按 plan 原顺序的 id 列表`，emit。
   - `remaining` 非空且自然跑完所有批（部分有效）→ `Failed`：`finished_at=now`，`error = format!("有 {} 个技能未返回有效的分析结果，已完成的结果已保存，可重试未完成项", remaining.len())`，`resume_ids = remaining 按 plan 顺序的 id 列表`，emit。不能写成 Completed 或 100%。
   - 非取消类 provider/解析错误 → `Failed` 同上，`error` 用原始错误消息，`resume_ids = 当前批+后续 plan 顺序`。
7. **取消命令语义**：`cancel()` 加状态锁。若 `status != Running`：原样返回当前快照（幂等，不改状态/不发事件）。若 Running：`cancel_requested=true`，`cancel_flag.store(true, Ordering::SeqCst)`，复制当前 Running 快照并释放状态锁后 emit 该快照，返回它。`cancel()` 不获取组织文件写锁、不等待 provider 返回。`AI_TASK_UPDATED_EVENT` 的终态事件由 worker 发出。
8. **锁顺序/阻塞**：状态锁只在读改内存字段时短暂持有；绝不在状态锁内调用 `provider`、`emit`、等待组织写锁或做文件 IO。worker 只持有组织写锁做单批读改写。`save_ai_settings` 可在一个批 provider 调用阻塞期间正常返回；worker 下一批落盘会重读文件保留新 `custom_prompt`。`start` 的 provider/emit 回调存到 manager，供 `cancel()` emit Running 快照；新任务启动时替换旧回调，终态后不要求清空。
9. **不保留旧整轮锁**：删除 `ai_provider::organize_with`（及仅测试它的旧测试）；不再有整个任务持写锁的实现。`commands/ai_organization.rs` 删除 `organize_skills` 命令，只保留新的三个命令。

### 前端数据契约（Task 3）

`src/lib/tauri.ts` 新增（camelCase 与后端一致）：

```ts
export type AiTaskStatus = "idle" | "running" | "completed" | "failed" | "cancelled";

export interface AiTaskSnapshot {
  taskId: string | null;
  status: AiTaskStatus;
  cancelRequested: boolean;
  totalSkills: number;
  analyzedSkills: number;
  totalItems: number;
  processedItems: number;
  totalBatches: number;
  completedBatches: number;
  percent: number;
  startedAt: number | null;
  finishedAt: number | null;
  error: string | null;
}

export function getAiTask(): Promise<AiTaskSnapshot>;          // invoke("get_ai_task")
export function startAiOrganization(force: boolean): Promise<AiTaskSnapshot>; // invoke("start_ai_organization", { force })
export function cancelAiTask(): Promise<AiTaskSnapshot>;       // invoke("cancel_ai_task")
```

事件名常量 `AI_TASK_UPDATED_EVENT = "ai-task-updated"`；使用 `@tauri-apps/api/event` 的 `listen<AiTaskSnapshot>(AI_TASK_UPDATED_EVENT, ({ payload }) => ...)`。Task 3 暂时保留旧 `organizeSkills` 导出以免 Task 3 中途破坏尚未迁移的 `AiSkillGroups`；Task 4 迁移完成后删除它。

`AiTaskContext` 暴露：

```ts
type AiTaskContextValue = {
  task: AiTaskSnapshot | null; // 尚未加载到快照时为 null
  loading: boolean;
  actionError: string | null;
  refresh: () => Promise<void>;
  start: (force: boolean) => Promise<void>; // 内部捕获并设置 actionError，不向调用方抛
  cancel: () => Promise<void>;              // 同上
};
```

Provider 规则：挂载时先订阅 `listen("ai-task-updated", handler)`，再调用 `getAiTask()`；用递增的事件版本号 `eventVersionRef`：每次事件 handler 执行 `eventVersionRef.current += 1; setTask(payload)`。所有异步响应（初始 `getAiTask`、`startAiOrganization`、`cancelAiTask`）在发起前记录 `versionAtRequest = eventVersionRef.current`，resolve 后仅当版本未变才 `setTask(snapshot)`；这样较早请求的迟到结果不会覆盖较新的推送事件。`start(force)` / `cancel()` 开始时清空 `actionError`，catch 用 `err instanceof Error ? err.message : String(err)` 设置 `actionError`；`refresh()` 同样按版本保护。卸载时 unmount 标志阻止 setState，并调用 `listen` 返回的 unlisten。`useAiTask()` 在无 Provider 时抛出明确错误（测试需要包 Provider 或 mock hook）。

---

## Task 1: 百炼 CLI 默认参数修复 + 可取消运行器

**Files:**
- Modify: `src-tauri/src/core/ai_provider.rs`
- Test: 同文件内 `#[cfg(test)] mod tests`

**依赖：** 无，最先做。
**对应 spec 章节：** 4.1 CLI 参数、4.2 错误诊断、4.3 取消运行器。

- [ ] **Step 1: 写失败测试**

在 `ai_provider.rs` tests 模块中：
1. 更新 `cli_command_args_match_supported_cli_contracts` 的 Bailian 期望：参数序列必须包含连续片段 `["--enable-thinking", "false", "--max-tokens", "8192"]`，位于 `["--enable-search", "false"]` 之后、`--model` 之前；非 Bailian provider 不新增这两个参数（若原测试只测 Bailian，补一个参数不变量断言 `!args.contains("--enable-thinking")` 对 deepseek 等）。
2. 新增 `extract_cli_output_reports_truncated_bailian_response`：`provider = "bailian-cli"`，stdout `{"choices":[{"finish_reason":"length","message":{"content":"","reasoning_content":"SECRET-REASONING"}}]}` → `Err`，`err.message` 包含 `"截断"`、`"finish_reason=length"`、`"--max-tokens"`，且**不包含** `"SECRET-REASONING"`。另测 `finish_reason="stop"` 且 content 空 → `Err` 包含 `"finish_reason=stop"`。保留并扩展原 `extract_cli_output_parses_bailian_json_and_rejects_empty` 对正常/空值的覆盖。
3. 新增 `#[cfg(unix)]` 测试 `cli_cancellation_kills_process_group_and_reports_cancelled`：用 `write_script` 写 `#!/bin/sh\nsleep 20\n`；`Arc<AtomicBool>` 初始 false；启动线程调用新的 `run_cli_with_timeout_cancellable("custom-cli", script, &["hi".to_string()], "", Duration::from_secs(5), Some(cancel.as_ref()))`；主线程 sleep 150ms 后 `cancel.store(true, Ordering::SeqCst)`；`join` 断言 `err.kind == ErrorKind::Cancelled`、消息包含 `"停止"`、总耗时 `< 2s`（不要用太紧的 1s 以免 CI 抖动）。再补一个取消标志开始前已为 true 的用例，断言快速返回 Cancelled 且不启动脚本（可在脚本里写 marker 文件验证未创建）。
4. 新增 `#[cfg(unix)]` 测试 `http_call_observes_cancelled_flag_after_response`（可选但推荐）：用现有本地 HTTP stub 模式或构造 `AiSettings` 指向 stub，取消标志在请求处理期间置 true，断言 `call_provider_blocking_cancellable` 返回 `ErrorKind::Cancelled` 且不是 Ok。

- [ ] **Step 2: 运行测试确认失败**

Run:
```bash
cargo test --manifest-path src-tauri/Cargo.toml core::ai_provider::tests
```
Expected: 新测试编译失败（缺少 `run_cli_with_timeout_cancellable` / `call_provider_blocking_cancellable`）或断言失败（Bailian 参数不匹配、截断消息是旧“没有有效的文本内容”）。不能因为旧测试无关失败就继续，先记录失败输出。

- [ ] **Step 3: 最小实现**

在 `src-tauri/src/core/ai_provider.rs`：
1. `cli_command_args` Bailian 分支追加 `--enable-thinking false --max-tokens 8192`（在 `--enable-search false` 后、`--model` 前）。
2. `extract_cli_output`：`bailian-cli` 且取到空文本时，读取 `/choices/0/finish_reason`（JSON 字符串；解析失败则当作无 finish_reason）。若 `finish_reason == "length"` 返回 `AppError::network` 或 `AppError::invalid_input`（任一种非 Cancelled 错误都可）message：`"百炼 CLI 返回被截断（finish_reason=length），没有有效文本内容；请确认已启用 --enable-thinking false 且 --max-tokens 足够生成完整结果"`；否则 `format!("百炼 CLI 输出中没有有效的文本内容（finish_reason={}）", finish_reason.unwrap_or("unknown"))`。不得出现 `reasoning_content` 或原始响应全文。非 Bailian provider 保持原有错误文案/行为。
3. 可取消 CLI：新增
```rust
pub(crate) fn run_cli_with_timeout_cancellable(
    provider: &str, program: &str, args: &[String], api_key: &str,
    timeout: Duration, cancel: Option<&AtomicBool>,
) -> Result<String, AppError>
```
内部按现有 `run_cli_with_timeout` 查找 PATH 后调用新增的 `run_cli_with_timeout_in_cancellable(..., search_path, cancel)`；保留旧 `run_cli_with_timeout` / `run_cli_with_timeout_in` 6 参数签名，委托给新函数并传 `None`（已有超时/孙进程测试不得改断言语义）。在 spawn 前检查 `cancel`（已置位返回 `AppError::cancelled("AI 分析任务已停止")`）；读取循环每次 `Ok(None)` 后先检查 cancel，再检查 deadline；一旦取消/超时都 `kill_process_group(pgid)` + `child.kill()` + `child.wait()` 后返回 Cancelled/超时错误。不要改变现有 20ms 轮询和 stderr 读取线程。
4. 可取消 provider：新增
```rust
pub fn call_provider_blocking_cancellable(
    settings: &AiSettings, prompt: &str, cancel: Option<&AtomicBool>,
) -> Result<String, AppError>
```
复用 `call_provider_blocking` 的请求构造/CLI/HTTP 逻辑（可把公用逻辑抽到内部 `call_provider_blocking_with_cancel(..., Option<&AtomicBool>)`，旧 `call_provider_blocking` 委托 `None` 以保留现有 1122-1258 行测试）。CLI 分支传 `cancel` 给 `run_cli_with_timeout_cancellable`；HTTP 分支在拿到并解析响应文本后若 `cancel.map_or(false, |f| f.load(Ordering::SeqCst))` 返回 `AppError::cancelled("AI 分析任务已停止")`。
5. 仅做本任务必要改动，不动 `organize_with`（Task 2 移除）。

- [ ] **Step 4: 运行测试确认通过**

Run:
```bash
cargo test --manifest-path src-tauri/Cargo.toml core::ai_provider::tests
```
Expected: 全部通过（含旧超时、孙进程、HTTP/CLI provider 测试）。

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/core/ai_provider.rs
git commit -m "fix(ai): make bailian CLI analysis reliable and cancellable"
```

**Done:** Bailian 默认参数固定为 thinking off + 8192 tokens；空 content 有可诊断且不泄漏 reasoning 的错误；CLI 可在 2 秒内按取消标志终止进程组并返回 Cancelled；旧 provider API 与测试保持通过。

---

## Task 2: 后端单任务管理器、命令与事件

**Files:**
- Create: `src-tauri/src/core/ai_task.rs`
- Modify: `src-tauri/src/core/mod.rs`（`pub mod ai_task;`）
- Modify: `src-tauri/src/core/ai_provider.rs`（删除 `organize_with` 及仅测试它的测试；保留 `BATCH_SIZE` 等共享项）
- Modify: `src-tauri/src/core/ai_organization.rs`（移除指向 `organize_with` 的注释引用，如有）
- Modify: `src-tauri/src/core/ai_organization.rs` 或 `core/mod.rs` 视现有模块可见性确认无需改动
- Modify: `src-tauri/src/commands/ai_organization.rs`（移除 `organize_skills`，新增 `start_ai_organization` / `get_ai_task` / `cancel_ai_task`）
- Modify: `src-tauri/src/lib.rs`（`.manage(Arc::new(AiTaskManager::new()))`、注册 3 个命令）

**依赖：** Task 1（`call_provider_blocking_cancellable` 与可取消 runner 存在）。
**对应 spec 章节：** 4.1、4.3、4.4、5.1、5.2、6.1。

- [ ] **Step 1: 写失败测试（`ai_task.rs` 内 `#[cfg(test)] mod tests`）**

先写结构/行为测试，使用真实临时 `SkillStore` + 假 provider（不联网、不调用 `bl`）。已有 `ai_provider.rs::tests` 的辅助函数是测试模块私有；在 `ai_task.rs` tests 自建最小辅助（`tempfile::TempDir` + 现有 `SkillStore` 初始化方式，`seed` 可用 `SkillRecord` 构造 + `store.insert_skill`，参照 `ai_provider.rs` 1330-1407；`enable` 调 `save_ai_settings` 设置 `enabled=true`, `provider="deepseek"`, `model="deepseek-chat"` 或结构体默认后改字段；响应构造用 `serde_json::json!` 按有效 ID 生成合法 JSON）。测试统一用 emitter mpsc 通道 + `recv_timeout(Duration::from_secs(5))` 等待期望状态，避免 sleep 轮询。必须覆盖以下用例（名称固定，便于评审核对）：

1. `start_returns_running_snapshot_and_emits_completion`：2 个技能；provider 用 `(Arc<Mutex<Option<Sender<()>>>>)` 或 barrier 在第一批阻塞；`start(false)` 返回的初始快照 `status==Running`, `totalSkills=2`, `totalItems=2`, `totalBatches=1`, `processedItems=0`, `percent=0`；释放 provider 后从 emit 通道等到 `Completed`，断言 `processedItems=2, completedBatches=1, percent=100, analyzedSkills=2, error=None`，磁盘 `load_organization_file` 有 2 条有效分析。
2. `start_rejects_concurrent_run_without_second_provider_call`：第一个 provider 阻塞；第二个 `start(false)` 立即 `Err`，`err.kind == ErrorKind::InvalidInput` 且 message 包含 `"正在运行"`；释放后第一任务完成，provider 调用计数 == 1，emit 中的进度从未被第二请求重置。
3. `cancel_discards_in_flight_batch_and_resume_plan_runs_it`：21 个技能（2 批）；provider 第一调用阻塞；start(false) 后 `cancel()` 返回 Running 且 `cancelRequested=true`；释放 provider 返回合法 20 条（返回时取消已置位）；等待 `Cancelled` 事件，断言 `processedItems=0, completedBatches=0`，磁盘无分析；随后 `start(false)` 用立即返回合法 JSON 的 provider，完成后 `processedItems=21, totalItems=21, completedBatches=2, analyzedSkills=21, percent=100`（证明全部 21 个都在续跑计划且没有丢第一/二批）。
4. `force_cancel_with_existing_results_resumes_all_unprocessed`：2 个技能先 `start(false)` 正常完成（磁盘 2 条旧结果）；再 `start(true)` 用阻塞 provider，cancel 后释放合法结果（被丢弃）→ 等 `Cancelled`：`processedItems=0`，磁盘仍有旧 2 条结果、`analyzedSkills=2`；第三次 `start(false)` 用计数/校验 prompt 的 provider，必须实际调用 provider 处理这 2 个技能并最终 `Completed`（`totalItems=2, processedItems=2`），证明强制重分析失败后不会因旧结果存在而跳过。
5. `partial_batch_counts_only_saved_items_and_fails_then_retries_missing`：2 个技能同批；provider 第一次只返回第 1 个技能的有效 JSON；等 `Failed`：`totalItems=2, processedItems=1, completedBatches=1, totalBatches=1, percent=50, analyzedSkills=1`，`error` 包含 `"1 个技能未返回"`，磁盘 1 条；第二次 `start(false)` provider 返回剩余技能 JSON，断言第二次 prompt 只包含缺失技能（可通过捕获 prompt 字符串检查），最终 `Completed` `totalItems=1, processedItems=1, analyzedSkills=2, percent=100`，磁盘 2 条。
6. `cancel_between_batches_preserves_saved_batch_and_marks_cancelled`：21 个技能；provider 第一调用立即返回合法 20 条，第二调用阻塞；等 emit 出现 Running `processedItems=20, completedBatches=1, percent=95`；调用 `cancel()` 后释放第二调用（或阻塞直到看到 cancel 再返回合法结果）；等 `Cancelled`：`processedItems=20, completedBatches=1, analyzedSkills=20, percent=95`，磁盘 20 条；再 `start(false)` 只处理剩余 1 个并 `Completed` 21/21。
7. `save_ai_settings_not_blocked_during_provider_call_and_custom_prompt_preserved`：21 个技能；provider 第一批阻塞；另起线程调用 `save_ai_settings(&store, ...)`（保持 `enabled=true`，把 `custom_prompt` 改为 `"NEW-CUSTOM"`），断言该线程在 500ms 内返回 Ok（写锁未被整轮占用）；然后释放 provider，等任务 `Completed`，重读 `load_organization_file` 断言 `custom_prompt == "NEW-CUSTOM"` 且 21 条分析都在（批次落盘重读了最新文件，没覆盖 prompt）。
8. `resume_filters_deleted_skills_and_adds_new_missing_skills`：先 2 个技能 A/B 完成；用 force 启动并 cancel 得到 resume 计划 [A,B]（provider 阻塞后丢弃），`store.delete_skill(B)` 并 `store.insert_skill(C)`；再 `start(false)` 捕获 prompt，最终 `Completed` `totalItems=2, processedItems=2, analyzedSkills=2`，prompt 包含 A 和 C、不含 B；磁盘有 A/C（可有 B 的旧条目，不要求删除旧条目）。
9. `disabled_settings_are_rejected_without_starting_task`：settings.enabled=false；start 返回 `Err(InvalidInput)` 包含 `"启用"`；`snapshot().status` 保持 `Idle`；provider 调用计数 0；无 emit。
10. `empty_plan_completes_without_provider_call`：先完成一次任务；再次 `start(false)` 立即/很快到 Completed，`totalItems=0, totalBatches=0, processedItems=0, percent=100`，provider 调用次数未增加。
11. `new_manager_after_restart_starts_idle_and_does_not_inherit_resume_plan`：manager1 先用正常 `start(false)` 完成 2 个技能（磁盘已有旧结果），再用 force 启动并在 provider 阻塞时 cancel，留下 resume 计划 [A,B]；新建 `AiTaskManager::new()` 共享同一 repository/store（模拟应用重启）；`snapshot()` 为 Idle 默认值；manager2 `start(false)` provider 计数 0，直接 Completed `totalItems=0`（因为磁盘 2 条旧结果仍在且新 manager 无 resume 计划）；验证计划确实不持久化。

写完后先跑 `cargo test --manifest-path src-tauri/Cargo.toml core::ai_task::tests` 确认编译失败（模块/类型不存在），再开始实现。

- [ ] **Step 2: 实现 `AiTaskManager`**

按“后端数据契约/任务生命周期”实现，额外注意：
- 状态内部可用 `snapshot: AiTaskSnapshot`, `cancel_flag: Option<Arc<AtomicBool>>`, `resume_ids: Vec<String>`, `emitter: Option<Arc<dyn Fn(AiTaskSnapshot) + Send + Sync>>`。`Arc<dyn Fn>` 需要 `E: Fn + Send + Sync + 'static` 时用 `Arc::new(emit)` 存。
- `emit` 调用前释放状态锁（克隆出 `Arc<dyn Fn...>`）；`cancel()` 在状态锁内复制快照和 emitter，释放锁后 emit 再返回。
- 后台线程用 `std::thread::Builder::new().name("ai-task-worker".into()).spawn(...)`；若 spawn 失败要把状态恢复并返回 AppError（不要在 Running 中悬挂）。线程内错误捕获保证最终一定有终态；用 RAII guard 或在闭包末尾统一 finalize。
- 任务计划 `todo` 是 `store.get_all_skills()` 冻结拷贝；`total_skills` 冻结为 `todo.len()`；批次由 `plan.chunks(BATCH_SIZE)`（或索引切片）决定；provider 输入是 `build_analysis_prompt(&batch_skills, &custom_prompt)`。
- 保存批次时调用 `lock_ai_organization_writes()` 得到 guard，作用域内 `let mut file = load_organization_file(&store)?`、`merge_analysis(...)`、`write_organization_file(&store, &file)?`；离开作用域释放 guard 后再短暂锁状态更新并 emit。
- `remaining` 用 `BTreeSet<String>` 或按 plan 顺序维护列表，最终 `resume_ids` 必须按 plan 原顺序。`processed_items = plan.len() - remaining.len()`；不要在保存前提前从 remaining 删除。
- `cancel()` 幂等：无运行任务返回当前快照不变；不要清 `actionError` 属于前端职责。
- 注意 worker 遇到 provider 返回 `Err` 后不能继续后续批；只有解析成功但部分项缺失时才继续下一批并在最后判定 Failed。
- 如某批 `parse_analysis_response` 成功但 `parsed.is_empty()` 实际不会发生（函数会 Err），仍按防御逻辑当失败处理。

- [ ] **Step 3: 迁移/删除旧同步流程与接入 Tauri**

1. 从 `ai_provider.rs` 删除 `organize_with` 及 tests 中只调用它的测试（`organize_with_*` / 并发 organize、以及仅依赖它的 save-settings 测试）；在 `ai_task.rs` 对应测试里已经覆盖其语义（逐批落盘、坏批保留、禁用、并发、设置写锁）。保留 `BATCH_SIZE`、`call_provider_blocking*`、`build_analysis_prompt` 及其它测试。
2. `commands/ai_organization.rs` 删除 `organize_skills`；新增（具体 Tauri State 调用按现有 `list_skills` 等命令风格）：
```rust
#[tauri::command]
pub async fn start_ai_organization(
    app: AppHandle,
    force: bool,
    store: State<'_, Arc<SkillStore>>,
    manager: State<'_, Arc<AiTaskManager>>,
) -> Result<AiTaskSnapshot, AppError> {
    let store = Arc::clone(store.inner());
    let manager = Arc::clone(manager.inner());
    let app_for_events = app.clone();
    manager.start(
        store,
        force,
        |settings, prompt, cancel| crate::core::ai_provider::call_provider_blocking_cancellable(settings, prompt, cancel),
        move |snapshot| { let _ = app_for_events.emit(AI_TASK_UPDATED_EVENT, snapshot); },
    )
}
#[tauri::command]
pub fn get_ai_task(manager: State<'_, Arc<AiTaskManager>>) -> AiTaskSnapshot { manager.snapshot() }
#[tauri::command]
pub fn cancel_ai_task(manager: State<'_, Arc<AiTaskManager>>) -> AiTaskSnapshot { manager.cancel() }
```
（函数可 async 或 sync；如项目约定 command 都为 async，则 `get_ai_task`/`cancel_ai_task` 可保持 sync，Tauri 2 都支持。导入 `tauri::{AppHandle, Emitter, State}`，`crate::core::ai_task::{AI_TASK_UPDATED_EVENT, AiTaskManager, AiTaskSnapshot}`。检查 `commands/ai_organization.rs` 中 `AppError`/其它 imports 是否有多余未用导致 warning。）
3. `lib.rs`：在 `run()` 构建 Tauri Builder 前 `let ai_task_manager = std::sync::Arc::new(core::ai_task::AiTaskManager::new());`，在 `.manage(store)` 附近加 `.manage(ai_task_manager)`；`generate_handler!` 删除 `organize_skills`，加入 `commands::ai_organization::start_ai_organization`, `get_ai_task`, `cancel_ai_task`。确认没有其他模块引用 `organize_with` / `organize_skills`（`rg 'organize_with|organize_skills' src-tauri/src` 只应剩无或迁移注释）。

- [ ] **Step 4: 运行后端测试验证**

Run:
```bash
cargo test --manifest-path src-tauri/Cargo.toml
```
Expected: 全部现有测试 + `ai_task` 11 个场景通过；无 ignored 新增。再运行 `cargo check --manifest-path src-tauri/Cargo.toml` 确认命令签名/导入无 warning/error（忽略项目原有 warning，但新增 warning 要修）。

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/core/ai_task.rs src-tauri/src/core/mod.rs src-tauri/src/core/ai_provider.rs src-tauri/src/core/ai_organization.rs src-tauri/src/commands/ai_organization.rs src-tauri/src/lib.rs
git commit -m "feat(ai): run skill analysis as a cancellable background task"
```

**Done:** 后端可启动/查询/取消单任务，事件推进，逐批不阻塞设置保存，部分批次不虚报完成，续跑计划覆盖强制重分析、删除/新增技能和重启语义；旧同步整轮锁链路已移除。

---

## Task 3: 前端任务 Context、侧边栏入口与 `/tasks` 任务页

**Files:**
- Modify: `src/lib/tauri.ts`（新增 AiTask 类型/API/事件常量；保留旧 `organizeSkills` 至 Task 4 再删）
- Create: `src/context/AiTaskContext.tsx`
- Create: `src/context/AiTaskContext.test.tsx`
- Create: `src/components/AiTaskLink.tsx`
- Create: `src/components/AiTaskLink.test.tsx`
- Create: `src/views/AiTasks.tsx`
- Create: `src/views/AiTasks.test.tsx`
- Modify: `src/components/Sidebar.tsx`（底部 Settings 区域上方渲染 `<AiTaskLink />`）
- Modify: `src/App.tsx`（`AiTaskProvider` 包在 `BrowserRouter` 内、`Routes` 外；Layout 内增加 `<Route path="/tasks" element={<AiTasks />} />`）
- Modify: `src/i18n/zh.json`, `src/i18n/en.json`

**依赖：** Task 2 接口契约（可与 Task 2 并行开发前端 mock，但集成测试等 Task 2 可用；本计划顺序执行）。
**对应 spec 章节：** 4.5、5.3、5.4、6.2。

- [ ] **Step 1: 先写失败测试**

1. `src/context/AiTaskContext.test.tsx`：`vi.mock("../lib/tauri", ...)` mock `getAiTask/startAiOrganization/cancelAiTask`；`vi.mock("@tauri-apps/api/event", ...)` mock `listen` 保存事件 handler 并返回 `vi.fn()` unlisten（参考 `src/context/AppContext.test.tsx` 的 `mocks.listeners` 模式）。用 `mount/cleanup` 渲染一个消费 `useAiTask()` 的探针组件（显示 `task?.status`, `task?.percent`, `actionError`, 按钮调用 `start`/`cancel`）。测试：
   - 初始 `getAiTask` 返回 idle/running 后显示；`listen` 注册的事件名是 `ai-task-updated`；unmount 调用 unlisten。
   - 触发事件 handler（payload `{...snapshot, status:"running", percent:40}`）后 UI 更新为 running/40；无需重新 `getAiTask`。
   - **stale 竞态**：让 `getAiTask` 返回一个手动控制的 deferred promise；在它 resolve 前触发事件 payload `percent:60,status:"running"`；随后 resolve 初始 promise 为 `percent:10`；断言界面保持 60，不被旧响应覆盖。再测 `start` 的返回 promise 晚于一个更新事件 resolve 时不回退。
   - `start(true)` 调用 `startAiOrganization(true)`（verify）；reject 时 `actionError` 等于错误消息；再次调用开始时清除旧错误；resolve 且无更新事件时更新 task。
   - `cancel()` 调用 `cancelAiTask()`；reject 设置 `actionError`。
   - 无 Provider 使用 `useAiTask` 抛错（可单独 render 断言）。
2. `src/components/AiTaskLink.test.tsx`：mock `useAiTask`（或包真实 Provider + mock API）；用 `MemoryRouter` 渲染，测试：
   - running snapshot `percent:40`：链接文本包含“AI 任务”和“40%”，`getByRole("link")` href 为 `/tasks`，存在 `role="progressbar"` 且 `aria-valuenow=40`；当前路由 `/tasks` 时 `aria-current="page"`。
   - idle/completed/failed：链接仍存在（非 running 不显示百分比/progressbar）；failed 也不显示 running 的进度条。
   - `zh` locale 默认断言中文；补一个 English i18n key 存在性由 `npm run lint` 的 check-i18n 保证（测试不要依赖切换 i18n 全局）。
3. `src/views/AiTasks.test.tsx`：mock `useAiTask`（或真实 Provider+mock API），`MemoryRouter initialEntries={["/tasks"]}` + `Routes` 中 `/tasks` 渲染 `<AiTasks />`、`/my-skills` 渲染一个输出 `location.search` 的占位组件。测试：
   - running 40% 显示状态、40%、`已处理 8 / 20 个技能` 类似文案（用 i18n 默认实际文案断言关键数字/部分）、Stop 按钮可点击并调用 `cancel()`；`cancelRequested=true` 时显示正在停止且 Stop `disabled`。
   - completed 100% 不显示 Stop，点击“前往 AI 分类”后占位组件显示 `search === "?group=ai"`。
   - failed 显示 `task.error`；cancelled 显示已停止；idle 显示空态提示；`actionError` 存在于错误区域。

Run: `npx vitest run src/context/AiTaskContext.test.tsx src/components/AiTaskLink.test.tsx src/views/AiTasks.test.tsx`
Expected: 失败（模块/组件/API 尚不存在）。

- [ ] **Step 2: 实现 API 与 Context**

1. `src/lib/tauri.ts` 加契约中的类型、`AI_TASK_UPDATED_EVENT`、`getAiTask/startAiOrganization/cancelAiTask`；保留旧 `organizeSkills`。确保 `invoke` 与项目现有调用一致（`invoke<AiTaskSnapshot>("start_ai_organization", { force })`）。
2. `src/context/AiTaskContext.tsx` 严格实现事件版本号保护：`const eventVersionRef = useRef(0)`；事件 handler `eventVersionRef.current += 1; setTask(payload)`；`refresh` 发起前 `const v = eventVersionRef.current`，resolve 后 `if (eventVersionRef.current === v) setTask(snapshot)`；`start`/`cancel` 同样，且 `setLoading`/`setActionError` 遵循未卸载。订阅挂载 effect：`let disposed=false; let unlisten: (()=>void)|undefined; (async()=>{ unlisten = await listen<AiTaskSnapshot>(AI_TASK_UPDATED_EVENT, ({payload})=>{ if(disposed)return; ... }); if(disposed){ unlisten(); return; } await refreshInternal... })(); return ()=>{ disposed=true; unlisten?.(); }`（注意先注册 handler 再初始 `get`，确保 get 填缺的事件不丢；为防事件在 `listen` Promise resolve 前到达——该库不会派发，但测试 mock 可能同步调用 handler，确保 handler 在 `await listen` 前通过外层函数定义可被调用）。`refresh` 也要在 `loading` 状态上正确切换但不要卸载后 setState。导出 `AiTaskProvider`、`useAiTask`、类型；避免 Fast Refresh lint 问题（若 eslint 要求组件文件和 hook 同文件可忽略该规则；参照项目其他 context 文件结构）。
3. `src/App.tsx` 引入 `AiTaskProvider` 与 `AiTasks`，位置：`<BrowserRouter><AiTaskProvider><Routes>...</Routes><HelpDialog/>... </AiTaskProvider></BrowserRouter>`，新增路由 `/tasks`。检查 App 测试是否因 Provider 初始 get/listen 需要 mock，必要时在对应测试 mock `../lib/tauri` 的 `getAiTask` 和 event `listen`（先读 `src/App.test.tsx` 等现有测试）。

Run: `npx vitest run src/context/AiTaskContext.test.tsx` → 通过。

- [ ] **Step 3: 实现 Sidebar 入口和 Task 页面**

1. `src/components/AiTaskLink.tsx`：默认导出/具名导出 `AiTaskLink`，无 props（或 `className?`）；用 `useAiTask`、`useLocation`、`Link`、`useTranslation`、lucide 图标（如 `ListTodo`, `CheckCircle2`, `AlertCircle`）。结构与样式：
   - 外层可为一个 `<div>`；`<Link to="/tasks" aria-current={active ? "page" : undefined} className={cn("flex items-center gap-2.5 px-2.5 py-[7px] rounded-md text-[14px] leading-5 font-medium transition-colors outline-none", active ? "bg-surface-active text-primary" : "text-tertiary hover:text-secondary hover:bg-surface-hover")}>`；图标、`<span className="min-w-0 flex-1 truncate">{t("sidebar.aiTask")}</span>`，仅 `running` 时右侧 `%` 数字 `tabular-nums text-accent`；非 running 可按 status 显示小图标（completed CheckCircle2 用 accent，failed AlertCircle 用 warning token，不引入新颜色名，若不确定用 `text-muted`）。
   - running 时在 Link 下方放进度条 `<div role="progressbar" aria-label={t("sidebar.aiTask")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={task.percent} className="mx-2.5 mt-1 h-1 overflow-hidden rounded-full bg-surface-hover"><div className="h-full rounded-full bg-accent transition-[width]" style={{ width: `${task.percent}%` }} /></div>`。避免值越界，可 `Math.min(100, Math.max(0, task.percent))`。
2. `src/components/Sidebar.tsx`：在 618-645 的 bottom `div` 内，Settings `<Link>` 前加 `<AiTaskLink />`（保持 border-t 只出现一次；如果需要在两者间加 `space-y-1`）。确保移动端点击任务链接后不残留 drawer？Sidebar 是固定宽度栏；无需额外状态（除非现有移动端 overlay 有关闭函数，检查后按现有 Settings 链接模式处理，未关闭也行）。
3. `src/views/AiTasks.tsx`：默认/具名导出 `AiTasks`。用 `useAiTask`、`useNavigate`、`useTranslation`。页面在 Layout 滚动区，最大宽度与现有 view 对齐（如 `mx-auto w-full max-w-3xl p-6`，具体沿用 Settings 等页面容器 class）。包含：
   - `h1` `t("aiTasks.title")`、说明 `t("aiTasks.subtitle")`。
   - 主卡片 `app-panel`（如项目有该 class，否则用 Settings 页面卡片材质 class）内：状态 badge（`app-badge` + 状态色 token，运行 accent、完成 accent、失败 warning/danger 现有 token；不要裸颜色）；大号百分比 `{task?.percent ?? 0}%`；`role="progressbar"` `aria-valuenow` 与宽度百分比（与侧边栏一致语义）；running 时显示统计行：`t("aiTasks.processed", { processed: task.processedItems, total: task.totalItems })`、`t("aiTasks.batches", { done: task.completedBatches, total: task.totalBatches })`、`t("aiTasks.analyzed", { analyzed: task.analyzedSkills, total: task.totalSkills })`；`startedAt`/`finishedAt` 仅存在时显示格式化时间（可用 `new Date(ms).toLocaleTimeString()`，不要写测试依赖时区）；`cancelRequested` running 时显示 `t("aiTasks.cancelling")` 且 Stop disabled。
   - Stop 按钮：`type="button"`，running 时显示，`disabled={task.cancelRequested || pending}`，点击 `await cancel()`（本地 pending 可省略但可防连点）；class 使用 `app-button-secondary` 或既有 danger button tokens。无运行任务时不显示停止按钮。
   - 非 running（idle/completed/failed/cancelled）主操作按钮/链接：`t("aiTasks.goToAi")` → `navigate("/my-skills?group=ai")`。
   - 错误：若 `actionError` 非空显示 `role="alert"`；若 `task?.status === "failed"` 且 `task.error` 显示错误文本；完成/取消/空态分别显示对应说明 `t("aiTasks.completedHint")`/`cancelledHint`/`idleHint`。`task===null` 或 loading 显示加载占位（`t("ai.loading")`）。
4. i18n：两边都加 `sidebar.aiTask`、`aiTasks.{title,subtitle,status.{idle,running,completed,failed,cancelled},processed,batches,analyzed,cancelling,stop,goToAi,completedHint,cancelledHint,idleHint,failedHint}` 及需要的时间 labels。中文自然文案（如 “AI 任务”、“AI 分类任务”、“后台分类正在进行，可自由切换页面”、“已处理 {{processed}} / {{total}} 个技能”、“已完成 {{done}} / {{total}} 批”），English 完整对应。检查 `scripts/check-i18n.mjs` 允许嵌套/占位符格式。

- [ ] **Step 4: 运行前端测试、构建与 lint**

Run:
```bash
npx vitest run src/context/AiTaskContext.test.tsx src/components/AiTaskLink.test.tsx src/views/AiTasks.test.tsx
npm run build
npm run lint
```
Expected: 新测试全过；`tsc -b && vite build` 成功；lint 三个脚本（eslint、check-ui-spec、check-i18n）通过。若 App 现有测试因 Provider 报错，先读该测试并补 mock，保证全量测试仍通过。跑一次 `npm test` 确认除 Task 4 待迁移的旧 `AiSkillGroups` 测试外没有其他回归（Task 3 保留旧 API，因此全量应仍通过；若旧测试因 Sidebar 新增入口失败，按新文案更新该测试而不是删断言）。

- [ ] **Step 5: Commit**

```bash
git add src/lib/tauri.ts src/context/AiTaskContext.tsx src/context/AiTaskContext.test.tsx src/components/AiTaskLink.tsx src/components/AiTaskLink.test.tsx src/components/Sidebar.tsx src/views/AiTasks.tsx src/views/AiTasks.test.tsx src/App.tsx src/i18n/zh.json src/i18n/en.json
# 若 App 现有测试有 mock 更新，也一并 add
git commit -m "feat(ai): add persistent task entry and task page"
```

**Done:** 任意页面侧边栏底部可见 AI 任务入口；运行中展示实时百分比和进度条；`/tasks` 可查看完整进度、停止（含停止中禁用）及跳转 `/my-skills?group=ai`；Context 抗旧响应覆盖并可单测。

---

## Task 4: AI 分组页接入后台任务与 `?group=ai` 深链

**Files:**
- Modify: `src/components/AiSkillGroups.tsx`
- Modify: `src/components/AiSkillGroups.test.tsx`
- Modify: `src/views/MySkills.tsx`
- Modify: `src/views/MySkills.test.tsx`
- Modify: `src/lib/tauri.ts`（删除旧 `organizeSkills` API）
- Modify: `src/i18n/zh.json`, `src/i18n/en.json`（`ai.taskRunningHint`, `ai.openTask` 等）

**依赖：** Task 3（`useAiTask`、API、路由入口）。
**对应 spec 章节：** 5.3、5.4、6.2。

- [ ] **Step 1: 先写/改失败测试**

1. `src/components/AiSkillGroups.test.tsx`：**先完整读该 502 行测试**，保留所有与加载/渲染/分组相关断言，只迁移受 `organizeSkills` → `useAiTask` 影响的用例。新增/调整：
   - 用 `vi.mock("../context/AiTaskContext", ...)` 提供可变的 `mockTask`、`mockStart = vi.fn()`、`mockActionError`（hoisted 对象，`vi.mock` 工厂返回 `useAiTask: () => ({ task: mockTask, actionError: mockActionError, start: mockStart, cancel: vi.fn(), refresh: vi.fn(), loading: false })`）。现有测试通常重置 `mockTask = idleSnapshot`。
   - 保留三态按钮测试：view 缺分析时点击调用 `start(false)`；有未分析但有已分析时 `continue` 调用 `start(false)`；全部分析过 `reanalyze` 调用 `start(true)`。
   - 新增：`task.status="running", percent=40` 时按钮 disabled、不因点击再调 `start`；显示运行提示（含 `40%` 与 `/tasks` 链接）。
   - 新增：`actionError="已有 AI 分析任务正在运行"` 时显示错误；`task.status="failed", task.error="..."` 时显示任务失败文本（`actionError` 优先显示）；点击按钮仍可用（非 running）并再次调用 `start`。
   - 新增：任务状态从 running 变 completed 时 `getAiOrganization` 再次被调用并渲染新分组（可通过 mock 返回值变化 + `rerender` 或改 mockTask 后 rerender 触发，等待 UI 更新）；running→failed 也应重新拉取（部分结果已落盘）。
   - 验证初始已 terminal（completed）挂载时只做初始 `getAiOrganization`（不额外重复拉取，因为 handledTerminalRef 初始化策略）。
2. `src/views/MySkills.test.tsx`：读现有文件（约 334 行）。更新 `react-router-dom` mock，新增 hoisted `mockLocation = { pathname: "/my-skills", search: "" }`，`useLocation: () => mockLocation`，保留 `useNavigate` mock。因为 MySkills 渲染 `AiSkillGroups`（会 `useAiTask`），mock `../context/AiTaskContext` 的 `useAiTask` 返回 idle + `start: vi.fn()` 等，或按测试需要设置 running。新增/更新：
   - 默认搜索空时 AI 分组不显示；`mockLocation.search="?group=ai"` 初始渲染即显示 AI 分组（通过 mock `getAiOrganization` 返回 `{enabled:false}` 或空状态文案断言，沿用现有 AI 测试的 setup）。
   - 已渲染无 AI 分组时改变 `mockLocation.search="?group=ai"` 并触发 rerender → AI 分组显示；点击 toolbar 的 AI 分组按钮仍能切换开/关。
   - 既有 `organize_skills` invoke mock 改为 `get_ai_organization`（如果旧测试仅验证打开 AI 分组），确保没有仍在等待 `organize_skills`。
3. Run: `npx vitest run src/components/AiSkillGroups.test.tsx src/views/MySkills.test.tsx` → 预期失败（旧实现仍调 `organizeSkills`/未读 query/未连接 context）。

- [ ] **Step 2: 改 `AiSkillGroups.tsx`**

- 保留 `view/loading/loadFailed/loadDetail/reloadKey` 与现有加载 effect（`getAiOrganization`）。删除 `analyzing/analyzeFailed/analyzeDetail/analyzeSeq/analyzingRef` 等局部任务状态；改为 `const { task, start, actionError } = useAiTask();`（另取 `refresh` 不需要）。`const running = task?.status === "running"; const mode = view ? analyzeModeFor(view) : null;` 按钮 disabled 条件包含 `!view || running || mode === null`（沿用原禁用条件）。
- `handleAnalyze = () => { if (!view || running || !mode) return; void start(mode === "reanalyze"); }`（`start` 不抛错；错误通过 `actionError`）。不要自己 `try/catch` 或设置 `start` 第二个参数。
- 错误展示：`const errorText = actionError ?? (task?.status === "failed" ? task.error : null);` 放原 `analyzeFailed` 位置/样式（检查原 JSX 中 `analyzeFailed` 的渲染，保留 `role="alert"` 或原有可访问性；不要同时显示两个错误框）。若没有任何错误不渲染。
- 运行中状态行：在按钮附近（或错误上方）显示 `task.status==="running"` 时的提示：`t("ai.taskRunningHint", { percent: task.percent })` 以及 `<Link to="/tasks" className="...">{t("ai.openTask")}</Link>`（lucide 图标可选，沿用 accent 文本 token）。保证切换页面回来仍能展示当前任务。
- 任务终态刷新分析结果：
```ts
const terminalKey =
  task && task.status !== "running" && task.finishedAt != null
    ? `${task.taskId ?? ""}:${task.finishedAt}`
    : null;
const handledTerminalRef = useRef<string | null>(terminalKey);
useEffect(() => {
  if (!terminalKey || handledTerminalRef.current === terminalKey) return;
  handledTerminalRef.current = terminalKey;
  setReloadKey((k) => k + 1);
}, [terminalKey]);
```
（首次渲染就处于 completed/failed/cancelled 时 `handledTerminalRef` 初始化为该 key，后续 effect 不重复拉取；初始 `view` 的加载 effect 按 `reloadKey` 拉新数据。若任务 running 时完成 → terminalKey 变化 → reloadKey+1 → `getAiOrganization` 再次调用。`failed`/`cancelled` 也刷新以展示已保存部分。不要把这个 effect 写成依赖整个 task 对象导致每次事件重复 reload。）
- 按钮文案：沿用现有 `t(mode === "reanalyze" ? "ai.reanalyze" : mode === "continue" ? "ai.continue" : "ai.start")`，加载/运行中可显示现有 `ai.analyzing` 或保持文案但 disabled；读原有按钮测试保证文案预期。检查没有遗留 `api.organizeSkills` 引用。

- [ ] **Step 3: 改 `MySkills.tsx` 深链与移除旧 API**

1. 在 `MySkills` 函数组件顶部（`useApp()` 之后、`useState` 前/附近）：
```ts
const location = useLocation();
const locationGroup = new URLSearchParams(location.search).get("group") === "ai";
const [aiGrouping, setAiGrouping] = useState(locationGroup);
...
useEffect(() => {
  if (locationGroup) {
    setGroupBySource(false);
    setAiGrouping(true);
  }
}, [locationGroup]);
```
（import `useLocation` 与现有 `useNavigate` 同一行；`useState(post)` 惰性初值保证直接载入 `/my-skills?group=ai` 时首帧就是 AI 分组。若原文件已使用 `useLocation` 则复用，不重复声明。注意现有 `groupBySource` state 与 `setGroupBySource` 已存在；effect 放所有 hook 的合法位置，不要放条件分支。）
2. `src/lib/tauri.ts` 用 `rg -n 'organizeSkills' src` 确认仅剩定义/旧测试；删除 `organizeSkills` 函数（保留 `getAiOrganization`、`AiOrganizationView` 等）。删除后全仓库 `rg organizeSkills` 应为 0。
3. i18n：中英文都加 `ai.taskRunningHint`（如 “AI 正在后台分析，已完成 {{percent}}%，切换页面不会中断。” / “AI is analyzing in the background ({{percent}}% complete). You can switch pages without interrupting it.”）、`ai.openTask`（“查看任务” / “View task”）。已有 `ai.start/continue/reanalyze/analyzing` 复用。

- [ ] **Step 4: 运行前端全量检查**

Run:
```bash
npx vitest run src/components/AiSkillGroups.test.tsx src/views/MySkills.test.tsx
npm test
npm run lint
npm run build
```
Expected: 全部通过，无针对旧 `organizeSkills` 的残留测试/引用；lint 三脚本通过；tsc/vite build 成功。

- [ ] **Step 5: Commit**

```bash
git add src/components/AiSkillGroups.tsx src/components/AiSkillGroups.test.tsx src/views/MySkills.tsx src/views/MySkills.test.tsx src/lib/tauri.ts src/i18n/zh.json src/i18n/en.json
git commit -m "feat(ai): connect AI grouping to background task"
```

**Done:** AI 分组页按钮启动后台任务而不自行阻塞；运行中禁用重复启动并显示百分比/任务页链接；失败/取消显示状态且可继续；任务结束自动刷新分组；`/my-skills?group=ai` 直接进入 AI 分组；旧 `organizeSkills` 链路无引用。

---

## Task 5: 全量验证、真实百炼端到端、构建本地试用版与合并到上游

**Files:**
- 仅必要时修测试/文档/构建配置；通常无源码改动。可更新 `docs/superpowers/ledgers/...`（不提交）。

**依赖：** Task 1–4 全部完成且独立审查通过。
**对应 spec 章节：** 6、7、8。

- [ ] **Step 1: 完整自动化验证（记录真实输出）**

Run（全部在最终代码上执行，不用缓存结果）：
```bash
git status -sb
cargo test --manifest-path src-tauri/Cargo.toml
cargo check --manifest-path src-tauri/Cargo.toml
npm test
npm run lint
npm run build
git diff --check
```
Expected: 所有测试/构建/lint 通过；若存在与本次无关且基线已失败的检查，记录具体命令/错误并对照基线，不谎报通过。另跑：
```bash
rg -n 'organize_with|organizeSkills|organize_skills' src src-tauri
```
Expected: 仅可能剩 spec/plan 文档或不含这些符号；代码中无旧同步路径引用。

- [ ] **Step 2: 请求最终独立代码审查**

用 `requesting-code-review` 的流程派发**未参与实现的 fresh subagent**（只读审查）：提供 spec/plan、`git diff upstream/main...HEAD`、全量验证命令输出；要求重点检查：后端锁顺序/取消竞态、部分批次与续跑计划、事件序列化字段、前端 stale 响应保护、任务终态刷新、i18n/无障碍、是否有未使用旧 API。审查 findings 全部修复并重新跑相关测试；修复提交后再请该 reviewer 复核直到 pass。不要把未通过评审的代碼合并。

- [ ] **Step 3: 构建并启动本地开发/试用环境，真实百炼 E2E**

1. 检查本地试用配置存在：`src-tauri/tauri.local.conf.json`；构建：
```bash
npx tauri build --config src-tauri/tauri.local.conf.json --bundles app
```
Expected: 产物 `src-tauri/target/release/bundle/macos/SkillsManagerAIDev.app`；若 DMG/bundle 因沙箱权限失败，只构建 `--bundles app`（不需要 DMG）；不要影响 `/Applications/skills-manager.app`。
2. 若需要更新本地试用副本：`rm -rf LocalApps/SkillsManagerAIDev.app && ditto src-tauri/target/release/bundle/macos/SkillsManagerAIDev.app LocalApps/SkillsManagerAIDev.app`，用 `codesign --verify --deep --strict LocalApps/SkillsManagerAIDev.app` 验证；启动试运行可用 `open LocalApps/SkillsManagerAIDev.app` 或后台运行 `npm run tauri dev`（用 `run_in_background`，不要前台阻塞）。若试用 bundle id 缺真实百炼配置，优先用现有开发配置/应用数据（不要打印 API Key）；必要时通过 UI Settings 配置 provider=`bailian-cli`, CLI=`bl`, model=`deepseek-v4.1-flash-1214`（参考现有 `~/.local/bin/bl` PATH 已修复），不修改用户原数据库备份以外的东西。
3. 用 CUA（先加载 `computer-use` 技能并遵守权限/前台规则）在真实 UI 里验证完整链路，或若 CUA 不可用则如实报告并至少做后端真实 provider 分批调用脚本验证：
   - 打开“我的技能”→ 点击 AI 分组 → 点击“开始 AI 分类”；立即切换到另一个页面（如设置/首页），观察左侧底部“AI 任务”入口仍显示且进度百分比/进度条递增；过程中不出现 `分析失败：bailian-cli 输出中没有有效的文本内容`。
   - 点击侧边栏“AI 任务”进入 `/tasks`，核对已处理/总项、批次、已分析数量与百分比；点击“停止”按钮，确认在合理时间（<几秒）内变为“已停止”（CLI 运行中应接近即时），任务页停止按钮消失/禁用，部分已保存进度保留。
   - 点击“前往 AI 分类”回到 `/my-skills?group=ai` 并看到 AI 分组；点击“继续”确认后台从剩余项继续（不会从 0 重跑已完成项；若库量为 826，可观察一个批次推进后按需再次停止，不必为了测试跑完整个大库；若时间/费用允许可跑完一次并验证 100%）。任务全量完成的验收可以先用 mock/单测覆盖，真实 UI 至少覆盖开始、切页、百分比、停止、续跑。
   - 关闭测试时启动的应用/后台任务，记录实际证据（截图/进度文本/命令输出）；不要留下孤儿 `bl`/sleep 进程（`pgrep -fl 'bl|skills-manager'` 检查）。

- [ ] **Step 4: 提交、推送、PR 合并到主项目**

1. 确认分支 `feat/ai-task-background` 上所有改动已 commit、`git status -sb` 干净（计划/设计文档改动已 `git add -f` 提交；忽略产物未跟踪）。
2. 推送 fork：`git push -u origin feat/ai-task-background`（origin 是 `Eason0315/skills-manager.git`）。
3. 用 `gh pr create --repo xingkongliang/skills-manager --base main --head Eason0315:feat/ai-task-background --title "feat: run AI skill analysis as a background task" --body "...summary + tests + real E2E evidence..."` 创建 PR；等待 checks（若有）或用 `gh pr view --json statusCheckRollup,mergeable` 确认；审查评论若有真实问题先修。
4. 用户原始目标包含“提交到主项目合并”；在验证和 review 通过后合并：`gh pr merge <number> --repo xingkongliang/skills-manager --squash --admin`（若权限/仓库规则不允许 auto-merge，记录真实原因并请求用户代为合并，不伪称已合并）。确认 PR state MERGED、`git ls-remote upstream refs/heads/main` 含合并 commit。
5. 同步本地：`git fetch upstream`；`git switch main`；`git merge --ff-only upstream/main`（本地 main 曾被移到 origin/main，应可快进）；把合并后的 main 推回 fork：`git push origin main`；删除远端 feature 分支（可选 `git push origin --delete feat/ai-task-background`）。不要使用 force push。

- [ ] **Step 5: 收尾证据与状态**

最终回复必须包含：功能实现摘要；全量自动化验证命令与关键结果（真实通过/失败）；真实百炼 E2E 证据（截屏/进度/停止/续跑或说明未完成）；PR 链接与合并状态（或阻塞原因）；本地试用/开发环境如何启动和打开；分支/工作区状态；未覆盖项/风险。更新 timeline 树全部任务为 done（带证据）并调用 `timeline_pull` 确认无遗漏；遵循 `verification-before-completion` 与 `finishing-a-development-branch`。

**Done:** 自动化全绿（或如实记录失败）、独立审查通过、真实百炼流程验证过后台切页/百分比/停止/续跑、本地试用 app 构建/可启动、PR 已合并且本地/远端同步。
