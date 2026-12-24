# AI 技能分析后台任务与百炼 CLI 截断修复 — 设计文档

日期：2026-12-24
状态：待用户确认
选择方案：B（后端单任务管理器 + 事件推送）

## 1. 背景与问题

当前在「我的技能」里点击「开始 AI 分类」时，前端调用同步命令 `organize_skills`。后端在 `spawn_blocking` 中按每批 20 个技能循环调用 AI 服务并逐批写入 `ai-organization.json`，整轮完成后才返回。826 个技能等于 42 批，期间：

- 页面停留在「正在分析…」，切换到其他页面后，`AiSkillGroups` 卸载，用户看不到进度，也无法再次进入查看或停止；
- 无法主动停止任务，只能等待所有批次完成或应用退出；
- 本机使用百炼 CLI（`bl`，模型 `deepseek-v4.1-flash-1214`）时，默认 `--max-tokens 4096` 被 `reasoning_content` 推理过程耗尽，最终 `choices[0].message.content` 为空、`finish_reason="length"`，解析器只报「bailian-cli 输出中没有有效的文本内容」。

已用本机前 20 个真实技能复现：默认参数返回空 `content`、`finish_reason="length"`；追加 `--enable-thinking false --max-tokens 8192` 后返回完整 20 条 JSON（`finish_reason="stop"`，可正常解析）。

## 2. 目标与非目标

### 目标

1. AI 分类任务由后端持有并执行，切换页面不中断、不丢失进度；同时只运行一个分析任务。
2. 左侧菜单栏底部（设置上方）固定显示「AI 任务」入口；运行中显示实时百分比，点击在右侧主区域打开「任务」页。
3. 任务页展示进度条、状态、已处理项/批次数、已分析技能数、开始时间，并提供「停止任务」；失败或取消后可继续未完成项。
4. 修复百炼 CLI 分析失败，并让截断/空内容的错误信息可操作。
5. 补齐后端与前端自动化测试，完成构建与本地试用版更新。

### 非目标

- 不做多任务队列、历史任务列表或跨重启的任务快照恢复。应用退出会终止当前进程内任务；已写入的分类结果保留，重启后在 AI 分类页显示「继续分析」。
- 不改变分类提示词、评分规则、响应 JSON 结构、分组算法和已有 `ai-organization.json` 格式。
- 不修改其他 AI 服务商的默认参数或设置表单。
- 不新增依赖（优先复用现有 Tauri 事件、lucide 图标和 Tailwind 设计 token）。
- 不新增全局键盘快捷键。需求中的「任务窗口快捷键」按可点击的固定快捷入口实现；若确需键盘组合键，需另行确认。

## 3. 根因与 CLI 修复

位置：`src-tauri/src/core/ai_provider.rs`。

1. `cli_command_args("bailian-cli", ...)` 固定追加 `--enable-search false`，但未关闭思考、未设置输出上限。默认值下模型把 4096 token 全部用于 `reasoning_content`，`content` 为空。
2. `extract_cli_output("bailian-cli", stdout)` 只接受 `content`、`choices[0].message.content` 或递归找到的 `content`/`text` 字符串；找不到时统一报「输出中没有有效的文本内容」，没有区分截断。

修复：

- 百炼 CLI 参数固定追加 `--enable-thinking false --max-tokens 8192`（放在 `--enable-search false` 后、可选 `--model` 前）。对所有百炼 CLI 调用生效（包括连接测试），不新增设置项。
- `extract_cli_output` 在找不到有效文本时读取 `/choices/0/finish_reason`：
  - 若 `finish_reason == "length"`：返回明确错误，例如「bailian-cli 返回被截断：模型输出达到长度上限，未生成最终分析结果（finish_reason=length），请关闭思考模式或提高 --max-tokens」。
  - 其他情况保留无有效文本的错误，可附带安全的 `finish_reason` 值，但不输出 `reasoning_content` 或原始响应。
- 更新现有参数与解析单元测试；新增截断空内容的错误测试。

## 4. 后端架构：单任务管理器

### 4.1 组件

新增 `src-tauri/src/core/ai_task.rs`（或等价模块），由 Tauri 在 `lib.rs` 中 `.manage(Arc<AiTaskManager>)`：

- `AiTaskManager`：`Mutex<TaskState>` 保存最近一次任务快照、当前取消标志 `Arc<AtomicBool>`、最近一次失败/取消任务的内存续跑计划（剩余技能 ID 列表），以及单调递增的 `revision` 与 `task_id`。续跑计划不持久化，应用重启即清空。
- 后台工作线程：`start_ai_organization` 校验后立即返回快照，线程逐批调用 provider，每批写入组织文件后更新并广播进度；不再让命令等待整轮结束。
- 事件：每次快照变化，通过 `AppHandle::emit("ai-task-updated", &snapshot)` 通知前端。

### 4.2 快照模型（Rust 字段使用 serde camelCase）

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `revision` | number | 每次状态变化递增；前端只接受不比当前更旧的快照，解决命令返回值与事件乱序 |
| `taskId` | number \| null | 本次任务编号；idle 为 null |
| `status` | `"idle" \| "running" \| "completed" \| "failed" \| "cancelled"` | 当前/最近任务状态；idle 表示本次应用运行中尚未启动过任务 |
| `force` | boolean | 本次是否强制重新分析 |
| `cancelRequested` | boolean | 是否已请求停止（进程仍在收尾时为 true） |
| `totalSkills` | number | 启动时的技能总数 |
| `analyzedSkills` | number | 启动时技能中当前已有分析结果的数量（按保存后的结果数统计；强制重跑时旧结果仍在，所以一开始通常等于 `totalSkills`） |
| `totalItems` | number | 本次运行 todo 中的技能数（含续跑计划中的剩余项；非强制首次运行只算未分析项） |
| `processedItems` | number | 本次运行已成功保存的技能数；部分成功的批次只按实际保存条数递增 |
| `totalBatches` | number | `ceil(totalItems / 20)` |
| `completedBatches` | number | provider 返回至少一条有效结果并成功保存的批次数（部分成功批次也计 1 次） |
| `percent` | number | 本次运行进度整数 0–100；`totalItems > 0` 时为 `floor(processedItems * 100 / totalItems)`（completed 为 100），`totalItems == 0` 且 completed 为 100，其余为 0 |
| `startedAt` / `finishedAt` | number \| null | 毫秒时间戳 |
| `error` | string \| null | 可安全展示给用户的失败原因 |

初始 idle 快照所有计数为 0、`taskId`/时间/error 为 null。进度百分比只表示本次运行；例如强制重跑时 `processedItems` 从 0 增长，而 `analyzedSkills` 可能一开始就等于 `totalSkills`。

### 4.3 命令

在 `src-tauri/src/commands/ai_organization.rs` 注册：

- `start_ai_organization(force: bool, app: AppHandle, state: State<Arc<AiTaskManager>>, store: State<Arc<SkillStore>>) -> Result<AiTaskSnapshot, AppError>`
  - 校验设置启用（否则直接返回错误，不创建任务）；若已有 running 任务返回明确错误，不启动第二个。
  - 读取启动时的设置快照与技能列表；计算 todo：
    - `force=true`：全部当前技能（新计划，不沿用旧续跑计划）。
    - `force=false` 且存在内存续跑计划：取「续跑计划中仍存在的技能」与「`ai-organization.json` 中尚无结果的技能」的并集，按当前技能列表顺序去重；这样强制重跑中断后只补本轮尚未成功保存的技能，不重跑已完成项。
    - `force=false` 且无续跑计划：只取当前未分析的技能。
    - 应用重启后续跑计划为空：若上次强制运行中断，所有技能仍有旧结果，AI 分类页保持「重新分析」；任务页为 idle，不会虚假承诺继续。
  - 创建 running 快照并立即返回、发出事件；随后在线程中执行。
  - `todo` 为空时直接转为 completed（percent=100）、清空续跑计划，不调用 provider。
- `get_ai_task(state: State<Arc<AiTaskManager>>) -> AiTaskSnapshot`：返回当前快照，供应用启动时同步。
- `cancel_ai_task(state: State<Arc<AiTaskManager>>) -> AiTaskSnapshot`：将当前任务取消标志置 true，更新 `cancelRequested=true` 并发出事件；若当前无 running 任务则幂等返回当前快照，不报错。
- 旧 `organize_skills` 命令及前端 `organizeSkills` API 由上述接口取代；相关测试与调用点同步迁移。

### 4.4 批次循环、持久化与取消

- 复用 `build_analysis_prompt`、`parse_analysis_response`、`merge_analysis`、`write_organization_file`，保持每批至少解析出一条有效结果后立即落盘的语义。
- 部分批次结果：现有 `parse_analysis_response` 允许模型只返回部分有效技能（忽略缺失、重复或字段无效的条目）。任务按实际有效结果保存并仅将 `processedItems` 增加实际保存条数；`completedBatches` 加 1；缺失 ID 不计入已处理，也不伪造结果。继续处理后续批次；全部批次跑完后若 `processedItems < totalItems`，任务必须转为 `failed`（error 说明还有多少技能未返回有效结果），并把所有尚未成功保存的 todo ID 写入内存续跑计划，不能静默标记 completed。若某批一条有效结果都没有，`parse_analysis_response` 直接报错，该批不保存，任务 failed，当前批与后续批 ID 进入续跑计划。
- 完成判定：仅当本次 todo 的每个技能都已成功保存（`processedItems == totalItems`）才转为 `completed`、percent=100 并清空续跑计划；`totalItems == 0` 视为已完成。
- 任务线程在每次调用 provider 前检查取消标志；取消后不再发起下一批。
- 取消感知的 CLI 执行：为现有 20ms 轮询的 CLI 等待逻辑增加可选的 `Arc<AtomicBool>` 检查。检测到取消时杀死子进程组并回收，返回 `AppError::cancelled("AI 分析任务已停止")`。连接测试等旧调用保持原超时行为。
- HTTP provider 的请求本身不可中途打断：取消后要等当前请求返回或超时；期间任务保持 running + `cancelRequested=true`，前端显示「正在停止…」。返回后若已请求取消，则丢弃该批结果并进入 cancelled。
- 每批 provider 返回后先检查取消；只有未被取消且解析、合并、写入成功后才增加 `processedItems`（按实际保存条数）/`completedBatches`、更新 `analyzedSkills` 与 `percent` 并发事件。
- 任一批失败或被取消：保存已完成批次，任务分别转为 failed/cancelled，记录安全错误文本（取消为明确文案），`finishedAt` 更新并广播；把尚未成功保存的 todo ID 存入内存续跑计划，之后 `start(false)` 只处理这些剩余项（以及期间新增的未分析项）。
- 应用退出：内存中的 running 任务与续跑计划直接消失；已保存批次保留在 `ai-organization.json`，下次打开 AI 分类页按实际已分析数量决定「继续分析」或「重新分析」。

### 4.5 并发与锁

- 单任务管理器保证同一时刻只有一个分析任务；并发 `start` 被拒绝，第二个请求不得调用 provider。
- 不使用整轮持久的 `lock_ai_organization_writes()`：设置保存在分析期间也可能发生，不能等待数分钟。
- 每批的读-改-写（加载最新组织文件、`merge_analysis`、原子写入）以及 `save_ai_settings` 继续由该写锁保护；provider 请求在锁外执行。进入写锁后重新加载最新文件，以保留运行期间可能更新的 `customPrompt` 等字段。
- 任务使用启动时的设置快照调用 provider；运行期间保存的新设置从下一次任务生效，不影响当前批次。
- 原 `organize_with` 的并发/每批落盘/失败保留前批/设置保存等测试语义必须继续被新实现覆盖（可改造为共享逐批执行器并由任务管理器调用）。

## 5. 前端架构与交互

### 5.1 全局任务上下文

新增 `src/context/AiTaskContext.tsx`，在 `App.tsx` 的 `AppProvider` 内、`Layout` 外包一层 `AiTaskProvider`：

- 挂载时先监听 `ai-task-updated` 事件，再调用 `getAiTask()` 获取初始快照；用 `revision` 忽略过期响应。
- 暴露 `{ task, loading, startTask(force), cancelTask() }`；`startTask`/`cancelTask` 调 Tauri 命令，返回值与事件都经 revision 校验后写入状态。命令本身失败（如未启用设置）向调用方抛错，后台运行失败通过 failed 快照传播。
- 页面切换不卸载 Provider，因此任务状态与进度跨路由保留；权威状态始终在后端。

`src/lib/tauri.ts` 增加 `AiTaskSnapshot` 类型与 `getAiTask` / `startAiOrganization` / `cancelAiTask`，移除 `organizeSkills`。

### 5.2 左侧固定入口

`src/components/Sidebar.tsx` 底部 Settings 上方增加固定任务链接（有分隔线，不随项目/预设列表滚动）：

- 图标 + 文案「AI 任务」/ `AI Tasks`，整行可点击，进入 `/tasks`；当前在 `/tasks` 时沿用现有激活样式和 `aria-current="page"`。
- 右侧徽标显示状态：running 显示 `{percent}%`；completed 显示 `100%`；failed 显示「失败」；cancelled 显示「已停止」；idle 不显示（或显示 `—`，实现计划固定）。运行中可配小旋转/脉冲指示。
- 入口和徽标使用 `useAiTask()`，不在 Sidebar 内自行调用后端 API。窄宽度下文字截断，徽标不换行。

### 5.3 任务页 `/tasks`（右侧主区域）

新增 `src/views/AiTasks.tsx`，在 `App.tsx` 注册路由，沿用 `Layout` 的右侧滚动区：

- 标题「AI 任务」+ 一句说明（分析在后台运行，切换页面不会中断）。
- 核心面板：状态标签、大号 `{percent}%`、进度条（`role="progressbar"`，aria-valuemin=0、aria-valuemax=100、aria-valuenow=percent），以及「已处理 processedItems / totalItems 项 · 已完成 completedBatches / totalBatches 批」「已分析技能 analyzedSkills / totalSkills」「开始时间（本地化显示）」。失败/停止时保留已完成计数；无任务时隐藏/显示空态。
- 按状态展示操作：
  - **running**：显示「停止任务」按钮（Square 图标）；`cancelRequested` 时禁用并显示「正在停止…」；说明「已完成批次会自动保存，可稍后继续」。
  - **failed**：错误提示（带 `role="alert"`），若仍有未处理项（`processedItems < totalItems`）显示「重试未完成项」调用 `startTask(false)`，续跑本轮尚未成功保存的技能；调用失败显示页面内错误。
  - **cancelled**：提示「任务已停止，已完成的结果已保存」；若仍有未完成项显示「继续未完成项」调用 `startTask(false)`。
  - **completed**：完成提示 + 主按钮「查看 AI 分类」，导航到 `/my-skills?group=ai`。
  - **idle**：空态图标/文案「暂无 AI 分析任务」+ 次按钮「前往 AI 分类」，导航到 `/my-skills?group=ai`。
- 首次 `loading` 显示加载态；事件更新实时刷新无需轮询。

### 5.4 AI 分类页联动

- `MySkills` 初始化 `aiGrouping` 时识别查询参数 `?group=ai`，确保任务页「查看 AI 分类」直接打开 AI 分组视图（手动切换到其他分组/来源时保持现有行为）。
- `AiSkillGroups` 改从 `useAiTask()` 启动任务和读取当前进度：
  - 无运行任务且 mode 存在时按钮沿用「开始 AI 分类/继续分析/重新分析」；点击调用 `startTask(mode === "reanalyze")`，按钮立即进入分析中状态。
  - running（无论从哪个页面启动）时按钮禁用并显示「AI 分析中 {percent}%」；已有开始命令错误显示沿用现有错误提示；后台任务失败通过任务快照/任务页展示，不再依赖同步命令 reject。
  - 当任务从 running 变为终态（completed/failed/cancelled）时重新调用 `getAiOrganization()` 刷新已分析数量与分组；若当前正在分页/筛选下启动，保持现有 skills 入参。需要避免因任务快照变化导致的重复刷新。
- 已有 `AiSkillGroups`、`MySkills` 测试更新为使用任务上下文 mock；保持原有加载失败、重试、权限与分组渲染断言。

### 5.5 文案

在 `src/i18n/zh.json` 与 `en.json` 增加 `tasks.*`（标题、说明、状态、统计、按钮、空态、错误）与 `sidebar.aiTasks`，并调整 `ai.analyzing` 等带百分比的插值文案；保证两种语言键一致，不出现硬编码中文。

## 6. 测试与验收

### 6.1 后端测试

- `cli_command_args`：百炼参数包含 `--enable-thinking false --max-tokens 8192 --enable-search false`，可选 `--model` 位置正确；其他 CLI provider 参数不回归。
- `extract_cli_output`：正常 content/choices 解析不变；空 content + `finish_reason=length` 返回截断提示；非 JSON、空字符串、空 content 非截断仍报错且不泄露 reasoning 内容。
- 任务管理器（用 mock provider 闭包/通道，不发真实网络请求）：
  - start 立即返回 running；阻塞 provider 时快照可查询、可收到进度事件；每批持久化后 `processedItems`/`completedBatches`/`percent` 单调递增；结束 completed 100%。
  - 并发 start 被拒绝且 provider 只被调用一次。
  - 取消：请求取消后当前 CLI 等待循环杀进程组并返回 cancelled；不再调用下一批；已保存批次保留；丢弃未保存的当前批。HTTP 模拟请求返回后观察到取消并进入 cancelled。
  - 失败：中途批次失败后 failed 快照含安全错误、之前批次已落盘；再次 `start(false)` 只处理剩余项（包括被取消/失败的强制重跑未完成项）。
  - 部分返回：20 项批次只返回 5 条有效结果时保存这 5 条、`processedItems += 5`、`completedBatches += 1` 并继续下批；所有批次结束后未覆盖全部 todo 则 failed 并保留未返回 ID 的续跑计划；`start(false)` 只请求缺失项；不能出现 completed 但 `processedItems < totalItems`。
  - `todo` 为空时立即 completed、不调用 provider；未启用设置时 start 报错且不创建 running 快照。
  - 长时间 provider 调用期间 `save_ai_settings` 不被整轮写锁阻塞；每批保存保留新 customPrompt。
- 迁移/更新原 `organize_with` 相关测试，保持每批落盘、坏批次前批保留、并发不双跑、设置保存不覆盖分析结果等语义。

### 6.2 前端测试（Vitest + Testing Library）

- `AiTaskContext`：监听事件、初始 `getAiTask`、事件先于 get 返回时不回退旧 revision、start/cancel 返回值更新、组件卸载清理监听。
- `Sidebar`：任务入口固定显示、运行百分比/失败/停止徽标、点击导航到 `/tasks`、当前路由激活态。
- `AiTasks`：idle/loading/running/completed/failed/cancelled 各状态渲染；停止调用 `cancelAiTask`；失败/取消继续调用 `startTask(false)`；完成后导航 `/my-skills?group=ai`；进度条 aria 属性。
- `AiSkillGroups` / `MySkills`：通过任务上下文启动（含 force 重分析）、运行中禁用显示百分比、终态刷新 organization view、`?group=ai` 初始化 AI 分组；保留原有测试覆盖。

### 6.3 构建与手工验收

1. `cargo test`（在 `src-tauri`）与前端测试（`npm test -- --run` 或项目现有命令，以 `package.json` 为准）全部通过；`npm run build`/`cargo check` 通过。
2. 构建本地试用 `.app`（`SkillsManagerAIDev.app`）并安装到本地可运行位置，重启应用。
3. 使用本机百炼 CLI 实测：在「我的技能」开始 AI 分类后立即切换到其他页面，左侧入口显示运行百分比且持续增长；点击打开 `/tasks` 查看进度；点击停止，进程在短时间内终止、任务显示已停止、已完成批次保留；再次继续分析仅处理未完成项；最终完成 100% 且 AI 分组正常显示。若完整 826 个技能耗时较长，至少验证多批进度、停止、继续和一次完整小批量/全量运行，并如实报告覆盖范围。

## 7. 影响文件（预期）

- 后端：`src-tauri/src/core/ai_provider.rs`、新增 `src-tauri/src/core/ai_task.rs`、`src-tauri/src/core/mod.rs`、`src-tauri/src/commands/ai_organization.rs`、`src-tauri/src/lib.rs`（manage + invoke_handler）。
- 前端：`src/lib/tauri.ts`、新增 `src/context/AiTaskContext.tsx`、`src/App.tsx`、`src/components/Sidebar.tsx`、`src/components/AiSkillGroups.tsx`、`src/views/MySkills.tsx`、新增 `src/views/AiTasks.tsx`、`src/i18n/zh.json`、`src/i18n/en.json` 及对应测试。
- 文档/发布：本设计文档、实施计划；不改数据库 schema，不改远端仓库。

## 8. 风险与边界

- 百分比按批次内技能数估算（批内无流式细分），每批 20 个技能完成才跳变；界面同时显示项数与批次数，避免误解。
- 取消 HTTP 请求无法即时中断，可能停在「正在停止…」直到请求超时；CLI 取消是即时的，符合本机百炼使用场景。
- 运行期间更改设置不会影响当前任务，避免半途更换模型/提示词造成结果不一致。
- 应用退出/崩溃后无活动任务恢复，但每批已落盘，不会丢失已完成分析结果。
- 强制重跑被中断后，续跑计划仅保存在当前进程内存；应用重启后无法继续该轮剩余强制项，只能从 AI 分类页重新选择「重新分析」（旧结果与新结果可能混合，直到再次完成全量分析）。
