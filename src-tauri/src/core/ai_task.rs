use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

use chrono::Utc;
use serde::Serialize;

use super::ai_organization::{
    AiSettings, build_analysis_prompt, load_ai_settings, load_organization_file,
    lock_ai_organization_writes, merge_analysis, parse_analysis_response, write_organization_file,
};
use super::ai_provider::{BATCH_SIZE, configured_model};
use super::error::{AppError, ErrorKind};
use super::skill_store::{SkillRecord, SkillStore};

pub const AI_TASK_UPDATED_EVENT: &str = "ai-task-updated";

static NEXT_TASK_SEQUENCE: AtomicU64 = AtomicU64::new(0);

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
    pub total_skills: usize,
    pub analyzed_skills: usize,
    pub total_items: usize,
    pub processed_items: usize,
    pub total_batches: usize,
    pub completed_batches: usize,
    pub percent: u8,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub error: Option<String>,
}

impl Default for AiTaskSnapshot {
    fn default() -> Self {
        Self {
            task_id: None,
            status: AiTaskStatus::Idle,
            cancel_requested: false,
            total_skills: 0,
            analyzed_skills: 0,
            total_items: 0,
            processed_items: 0,
            total_batches: 0,
            completed_batches: 0,
            percent: 0,
            started_at: None,
            finished_at: None,
            error: None,
        }
    }
}

type Emitter = Arc<dyn Fn(AiTaskSnapshot) + Send + Sync>;

struct Inner {
    snapshot: AiTaskSnapshot,
    cancel_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
    resume_ids: Vec<String>,
    emitter: Option<Emitter>,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            snapshot: AiTaskSnapshot::default(),
            cancel_flag: None,
            resume_ids: Vec::new(),
            emitter: None,
        }
    }
}

pub struct AiTaskManager {
    inner: Mutex<Inner>,
}

impl Default for AiTaskManager {
    fn default() -> Self {
        Self::new()
    }
}

fn now_millis() -> i64 {
    Utc::now().timestamp_millis()
}

fn running_error() -> AppError {
    AppError::invalid_input("已有 AI 分析任务正在运行")
}

impl AiTaskManager {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
        }
    }

    fn lock_inner(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn snapshot(&self) -> AiTaskSnapshot {
        self.lock_inner().snapshot.clone()
    }

    pub fn cancel(&self) -> AiTaskSnapshot {
        let (snapshot, emitter) = {
            let mut inner = self.lock_inner();
            if inner.snapshot.status != AiTaskStatus::Running {
                return inner.snapshot.clone();
            }
            inner.snapshot.cancel_requested = true;
            if let Some(flag) = &inner.cancel_flag {
                flag.store(true, Ordering::SeqCst);
            }
            let snapshot = inner.snapshot.clone();
            let emitter = inner.emitter.clone();
            (snapshot, emitter)
        };
        if let Some(emit) = emitter {
            emit(snapshot.clone());
        }
        snapshot
    }

    pub fn start<F, E>(
        self: &Arc<Self>,
        store: Arc<SkillStore>,
        force: bool,
        provider: F,
        emit_callback: E,
    ) -> Result<AiTaskSnapshot, AppError>
    where
        F: Fn(&AiSettings, &str, Option<&std::sync::atomic::AtomicBool>) -> Result<String, AppError>
            + Send
            + 'static,
        E: Fn(AiTaskSnapshot) + Send + Sync + 'static,
    {
        {
            let inner = self.lock_inner();
            if inner.snapshot.status == AiTaskStatus::Running {
                return Err(running_error());
            }
        }

        let settings = load_ai_settings(&store)?;
        if !settings.enabled {
            return Err(AppError::invalid_input(
                "AI 技能整理未启用，请先在设置中启用 AI 技能整理并配置模型",
            ));
        }
        let todo = store.get_all_skills().map_err(AppError::db)?;
        let file = load_organization_file()?;
        let now = now_millis();

        let (running, cancel, previous, plan, todo_ids) = {
            let mut inner = self.lock_inner();
            if inner.snapshot.status == AiTaskStatus::Running {
                return Err(running_error());
            }
            let analyzed_skills = todo
                .iter()
                .filter(|skill| file.skills.contains_key(&skill.id))
                .count();
            let plan: Vec<SkillRecord> = if force {
                todo.clone()
            } else {
                let resume: HashSet<&str> =
                    inner.resume_ids.iter().map(String::as_str).collect();
                todo.iter()
                    .filter(|skill| {
                        resume.contains(skill.id.as_str())
                            || !file.skills.contains_key(&skill.id)
                    })
                    .cloned()
                    .collect()
            };
            let total_skills = todo.len();
            let total_items = plan.len();
            let total_batches = total_items.div_ceil(BATCH_SIZE);
            let sequence = NEXT_TASK_SEQUENCE.fetch_add(1, Ordering::SeqCst) + 1;
            let running = AiTaskSnapshot {
                task_id: Some(format!("ai-{now}-{sequence}")),
                status: AiTaskStatus::Running,
                cancel_requested: false,
                total_skills,
                analyzed_skills,
                total_items,
                processed_items: 0,
                total_batches,
                completed_batches: 0,
                percent: 0,
                started_at: Some(now),
                finished_at: None,
                error: None,
            };
            let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let emitter: Emitter = Arc::new(emit_callback);
            let previous = (
                inner.snapshot.clone(),
                inner.cancel_flag.clone(),
                inner.resume_ids.clone(),
                inner.emitter.clone(),
            );
            inner.snapshot = running.clone();
            inner.cancel_flag = Some(Arc::clone(&cancel));
            if force {
                inner.resume_ids.clear();
            }
            inner.emitter = Some(Arc::clone(&emitter));
            let todo_ids = todo.iter().map(|skill| skill.id.clone()).collect::<Vec<_>>();
            (running, cancel, previous, plan, todo_ids)
        };

        let manager = Arc::clone(self);
        let worker_cancel = Arc::clone(&cancel);
        let spawn_result = thread::Builder::new()
            .name("ai-task-worker".to_string())
            .spawn(move || {
                manager.emit_running();
                manager.run_worker(
                    settings,
                    todo_ids,
                    plan,
                    provider,
                    worker_cancel,
                );
            });
        if let Err(err) = spawn_result {
            let mut inner = self.lock_inner();
            let (snapshot, flag, resume_ids, emitter) = previous;
            inner.snapshot = snapshot;
            inner.cancel_flag = flag;
            inner.resume_ids = resume_ids;
            inner.emitter = emitter;
            return Err(AppError::internal(format!(
                "无法启动 AI 分析后台任务：{err}"
            )));
        }
        Ok(running)
    }

    fn emit_running(&self) {
        let (snapshot, emitter) = {
            let inner = self.lock_inner();
            (inner.snapshot.clone(), inner.emitter.clone())
        };
        if let Some(emit) = emitter {
            emit(snapshot);
        }
    }

    fn run_worker<F>(
        &self,
        settings: AiSettings,
        todo_ids: Vec<String>,
        plan: Vec<SkillRecord>,
        provider: F,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) where
        F: Fn(&AiSettings, &str, Option<&std::sync::atomic::AtomicBool>) -> Result<String, AppError>,
    {
        let total_items = plan.len();
        let mut remaining = plan.clone();
        let mut completed_batches = 0usize;

        let batches: Vec<Vec<SkillRecord>> = plan
            .chunks(BATCH_SIZE)
            .map(|chunk| chunk.to_vec())
            .collect();
        for batch in batches {
            if cancel.load(Ordering::SeqCst) {
                self.finish(
                    AiTaskStatus::Cancelled,
                    None,
                    &remaining,
                );
                return;
            }
            let prompt_skills: Vec<_> = batch
                .iter()
                .map(|skill| super::ai_organization::AiPromptSkill {
                    id: skill.id.clone(),
                    name: skill.name.clone(),
                    description: skill.description.clone().unwrap_or_default(),
                })
                .collect();
            let prompt = build_analysis_prompt(&settings.custom_prompt, &prompt_skills);
            let response = provider(&settings, &prompt, Some(cancel.as_ref()));
            if cancel.load(Ordering::SeqCst) {
                self.finish(AiTaskStatus::Cancelled, None, &remaining);
                return;
            }
            let raw = match response {
                Ok(raw) => raw,
                Err(err) if err.kind == ErrorKind::Cancelled => {
                    self.finish(AiTaskStatus::Cancelled, None, &remaining);
                    return;
                }
                Err(err) => {
                    self.finish(AiTaskStatus::Failed, Some(err.message), &remaining);
                    return;
                }
            };
            let batch_ids: Vec<String> = batch.iter().map(|skill| skill.id.clone()).collect();
            let parsed = match parse_analysis_response(&raw, &batch_ids) {
                Ok(items) => items,
                Err(err) => {
                    self.finish(AiTaskStatus::Failed, Some(err.message), &remaining);
                    return;
                }
            };
            if cancel.load(Ordering::SeqCst) {
                self.finish(AiTaskStatus::Cancelled, None, &remaining);
                return;
            }

            let model = configured_model(&settings);
            let now = now_millis();
            let save_result: Result<(Vec<String>, usize), AppError> = (|| {
                let _guard = lock_ai_organization_writes();
                let mut file = load_organization_file()?;
                merge_analysis(&mut file, &parsed, &model, now);
                write_organization_file(&file)?;
                let saved_ids = parsed.iter().map(|item| item.id.clone()).collect();
                let analyzed = todo_ids
                    .iter()
                    .filter(|id| file.skills.contains_key(id.as_str()))
                    .count();
                Ok((saved_ids, analyzed))
            })();
            let (saved_ids, analyzed_skills) = match save_result {
                Ok(result) => result,
                Err(err) => {
                    self.finish(AiTaskStatus::Failed, Some(err.message), &remaining);
                    return;
                }
            };
            remaining.retain(|skill| !saved_ids.contains(&skill.id));
            let processed_items = total_items.saturating_sub(remaining.len());
            completed_batches += 1;
            let percent = if total_items == 0 {
                100
            } else {
                (processed_items.saturating_mul(100) / total_items).min(100) as u8
            };
            let snapshot = {
                let mut inner = self.lock_inner();
                inner.snapshot.status = AiTaskStatus::Running;
                inner.snapshot.processed_items = processed_items;
                inner.snapshot.completed_batches = completed_batches;
                inner.snapshot.analyzed_skills = analyzed_skills;
                inner.snapshot.percent = percent;
                inner.snapshot.error = None;
                inner.snapshot.clone()
            };
            self.emit_from_lock_free(snapshot);
        }

        if remaining.is_empty() {
            self.finish(AiTaskStatus::Completed, None, &remaining);
        } else if cancel.load(Ordering::SeqCst) {
            self.finish(AiTaskStatus::Cancelled, None, &remaining);
        } else {
            self.finish(
                AiTaskStatus::Failed,
                Some(format!(
                    "有 {} 个技能未返回有效的分析结果，已完成的结果已保存，可重试未完成项",
                    remaining.len()
                )),
                &remaining,
            );
        }
    }

    fn emit_from_lock_free(&self, snapshot: AiTaskSnapshot) {
        let emitter = self.lock_inner().emitter.clone();
        if let Some(emit) = emitter {
            emit(snapshot);
        }
    }

    fn finish(
        &self,
        status: AiTaskStatus,
        error: Option<String>,
        remaining: &[SkillRecord],
    ) {
        let (snapshot, emitter) = {
            let mut inner = self.lock_inner();
            inner.snapshot.status = status;
            inner.snapshot.error = error;
            inner.snapshot.finished_at = Some(now_millis());
            inner.snapshot.cancel_requested = false;
            if status == AiTaskStatus::Completed {
                inner.snapshot.percent = 100;
                inner.resume_ids.clear();
            } else {
                inner.resume_ids = remaining.iter().map(|skill| skill.id.clone()).collect();
            }
            inner.cancel_flag = None;
            (inner.snapshot.clone(), inner.emitter.clone())
        };
        if let Some(emit) = emitter {
            emit(snapshot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ai_organization::{
        AiSettings, DEFAULT_AI_PROMPT, load_organization_file, save_ai_settings,
    };
    use crate::core::error::ErrorKind;
    use crate::core::skill_store::{SkillRecord, SkillStore};
    use crate::core::{ai_task, central_repo};
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::time::{Duration, Instant};
    use tempfile::{TempDir, tempdir};

    struct TestRepo {
        _lock: MutexGuard<'static, ()>,
        _tmp: TempDir,
        store: Arc<SkillStore>,
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            central_repo::set_test_base_dir_override(None);
        }
    }

    fn test_repo() -> TestRepo {
        let lock = central_repo::test_base_dir_lock();
        let tmp = tempdir().unwrap();
        let base = tmp.path().join("repo");
        central_repo::set_test_base_dir_override(Some(base.clone()));
        std::fs::create_dir_all(central_repo::skills_dir()).unwrap();
        let store = Arc::new(SkillStore::new(&base.join("test.db")).unwrap());
        TestRepo {
            _lock: lock,
            _tmp: tmp,
            store,
        }
    }

    fn sample_settings() -> AiSettings {
        AiSettings {
            enabled: true,
            provider: "deepseek".to_string(),
            base_url: String::new(),
            model: "deepseek-chat".to_string(),
            api_key: "sk-fake-key".to_string(),
            cli_command: String::new(),
            custom_prompt: DEFAULT_AI_PROMPT.to_string(),
            has_api_key: true,
        }
    }

    fn enable(store: &SkillStore) {
        save_ai_settings(store, &sample_settings()).unwrap();
    }

    fn skill_record(id: &str, name: &str) -> SkillRecord {
        SkillRecord {
            id: id.to_string(),
            name: name.to_string(),
            description: Some(format!("用于测试的 AI 技能描述 {id}")),
            source_type: "import".to_string(),
            source_ref: None,
            source_ref_resolved: None,
            source_subpath: None,
            source_branch: None,
            source_revision: None,
            remote_revision: None,
            central_path: format!("/tmp/{id}"),
            content_hash: None,
            enabled: true,
            created_at: 1,
            updated_at: 1,
            status: "ok".to_string(),
            update_status: "local_only".to_string(),
            last_checked_at: None,
            last_check_error: None,
        }
    }

    fn seed_skills(store: &SkillStore, count: usize) {
        for i in 1..=count {
            let id = format!("skill-{i:02}");
            store
                .insert_skill(&skill_record(&id, &format!("技能 {i:02}")))
                .unwrap();
        }
    }

    fn prompt_ids(prompt: &str) -> Vec<String> {
        prompt
            .lines()
            .filter_map(|line| line.trim().strip_prefix("- id: ").map(str::to_string))
            .collect()
    }

    fn response_for_ids_with_category(ids: &[String], category: &str) -> String {
        let items: Vec<_> = ids
            .iter()
            .enumerate()
            .map(|(index, id)| {
                json!({
                    "id": id,
                    "category": category,
                    "score": 80 + (index % 10),
                    "summary": "用于处理文档的技能摘要",
                    "reason": "通用性强，适用场景明确"
                })
            })
            .collect();
        json!({ "items": items }).to_string()
    }

    fn response_for_prompt(prompt: &str) -> String {
        response_for_ids_with_category(&prompt_ids(prompt), "文档处理")
    }

    fn emitter(tx: &Sender<AiTaskSnapshot>) -> impl Fn(AiTaskSnapshot) + Send + Sync + 'static {
        let tx = tx.clone();
        move |snapshot| {
            let _ = tx.send(snapshot);
        }
    }

    fn wait_for(
        rx: &Receiver<AiTaskSnapshot>,
        label: &str,
        predicate: impl Fn(&AiTaskSnapshot) -> bool,
    ) -> AiTaskSnapshot {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let snapshot = rx
                .recv_timeout(remaining)
                .unwrap_or_else(|err| panic!("timed out waiting for {label}: {err}"));
            if predicate(&snapshot) {
                return snapshot;
            }
        }
    }

    fn wait_for_status(
        rx: &Receiver<AiTaskSnapshot>,
        status: AiTaskStatus,
        label: &str,
    ) -> AiTaskSnapshot {
        wait_for(rx, label, |snapshot| snapshot.status == status)
    }

    fn idle_snapshot() -> AiTaskSnapshot {
        AiTaskSnapshot {
            task_id: None,
            status: AiTaskStatus::Idle,
            cancel_requested: false,
            total_skills: 0,
            analyzed_skills: 0,
            total_items: 0,
            processed_items: 0,
            total_batches: 0,
            completed_batches: 0,
            percent: 0,
            started_at: None,
            finished_at: None,
            error: None,
        }
    }

    #[test]
    fn start_returns_running_snapshot_and_emits_completion() {
        let repo = test_repo();
        seed_skills(&repo.store, 2);
        enable(&repo.store);
        let manager = Arc::new(ai_task::AiTaskManager::new());
        let (tx, rx) = mpsc::channel();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release = Arc::new(Mutex::new(Some(release_rx)));
        let provider = move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
            let _ = entered_tx.send(());
            if let Some(rx) = release.lock().unwrap().take() {
                rx.recv().unwrap();
            }
            Ok(response_for_prompt(prompt))
        };

        let initial = manager
            .start(Arc::clone(&repo.store), false, provider, emitter(&tx))
            .unwrap();
        assert_eq!(initial.status, AiTaskStatus::Running);
        assert!(!initial.cancel_requested);
        assert!(initial.task_id.as_deref().is_some_and(|id| id.starts_with("ai-")));
        assert_eq!(initial.total_skills, 2);
        assert_eq!(initial.total_items, 2);
        assert_eq!(initial.total_batches, 1);
        assert_eq!(initial.processed_items, 0);
        assert_eq!(initial.completed_batches, 0);
        assert_eq!(initial.percent, 0);
        assert!(initial.started_at.is_some());
        assert!(initial.finished_at.is_none());
        assert!(initial.error.is_none());
        let wire = serde_json::to_value(&initial).unwrap();
        for key in [
            "taskId",
            "status",
            "cancelRequested",
            "totalSkills",
            "analyzedSkills",
            "totalItems",
            "processedItems",
            "totalBatches",
            "completedBatches",
            "percent",
            "startedAt",
            "finishedAt",
            "error",
        ] {
            assert!(wire.get(key).is_some(), "missing camelCase field {key}: {wire}");
        }
        assert_eq!(wire["status"], "running");

        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        release_tx.send(()).unwrap();
        let completed = wait_for_status(&rx, AiTaskStatus::Completed, "completed task");
        assert_eq!(completed.total_skills, 2);
        assert_eq!(completed.analyzed_skills, 2);
        assert_eq!(completed.total_items, 2);
        assert_eq!(completed.processed_items, 2);
        assert_eq!(completed.total_batches, 1);
        assert_eq!(completed.completed_batches, 1);
        assert_eq!(completed.percent, 100);
        assert!(completed.error.is_none());
        assert!(completed.finished_at.is_some());
        assert_eq!(serde_json::to_value(&completed).unwrap()["status"], "completed");

        let file = load_organization_file().unwrap();
        assert_eq!(file.skills.len(), 2);
        assert!(file.skills.contains_key("skill-01"));
        assert!(file.skills.contains_key("skill-02"));
    }

    #[test]
    fn start_rejects_concurrent_run_without_second_provider_call() {
        let repo = test_repo();
        seed_skills(&repo.store, 2);
        enable(&repo.store);
        let manager = Arc::new(ai_task::AiTaskManager::new());
        let (tx, rx) = mpsc::channel();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release = Arc::new(Mutex::new(Some(release_rx)));
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_in_provider = Arc::clone(&calls);
        let provider = move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
            calls_in_provider.fetch_add(1, Ordering::SeqCst);
            let _ = entered_tx.send(());
            if let Some(rx) = release.lock().unwrap().take() {
                rx.recv().unwrap();
            }
            Ok(response_for_prompt(prompt))
        };
        let initial = manager
            .start(Arc::clone(&repo.store), false, provider, emitter(&tx))
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();

        let second_calls = Arc::new(AtomicUsize::new(0));
        let second_counter = Arc::clone(&second_calls);
        let err = manager
            .start(
                Arc::clone(&repo.store),
                false,
                move |_settings: &AiSettings, _prompt: &str, _cancel: Option<&AtomicBool>| {
                    second_counter.fetch_add(1, Ordering::SeqCst);
                    Ok(String::new())
                },
                emitter(&tx),
            )
            .unwrap_err();
        assert_eq!(err.kind, ErrorKind::InvalidInput);
        assert!(err.message.contains("正在运行"), "unexpected error: {}", err.message);
        assert_eq!(second_calls.load(Ordering::SeqCst), 0);
        let during = manager.snapshot();
        assert_eq!(during.task_id, initial.task_id);
        assert_eq!(during.status, AiTaskStatus::Running);
        assert_eq!(during.processed_items, 0);

        release_tx.send(()).unwrap();
        let completed = wait_for_status(&rx, AiTaskStatus::Completed, "first task completion");
        assert_eq!(completed.task_id, initial.task_id);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(load_organization_file().unwrap().skills.len(), 2);
    }

    #[test]
    fn cancel_discards_in_flight_batch_and_resume_plan_runs_it() {
        let repo = test_repo();
        seed_skills(&repo.store, 21);
        enable(&repo.store);
        let manager = Arc::new(ai_task::AiTaskManager::new());
        let (tx, rx) = mpsc::channel();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release = Arc::new(Mutex::new(Some(release_rx)));
        let provider = move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
            let _ = entered_tx.send(());
            if let Some(rx) = release.lock().unwrap().take() {
                rx.recv().unwrap();
            }
            Ok(response_for_prompt(prompt))
        };

        let initial = manager
            .start(Arc::clone(&repo.store), false, provider, emitter(&tx))
            .unwrap();
        assert_eq!(initial.total_items, 21);
        assert_eq!(initial.total_batches, 2);
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let cancelling = manager.cancel();
        assert_eq!(cancelling.status, AiTaskStatus::Running);
        assert!(cancelling.cancel_requested);
        release_tx.send(()).unwrap();
        let cancelled = wait_for_status(&rx, AiTaskStatus::Cancelled, "cancelled task");
        assert_eq!(cancelled.processed_items, 0);
        assert_eq!(cancelled.completed_batches, 0);
        assert_eq!(cancelled.analyzed_skills, 0);
        assert!(load_organization_file().unwrap().skills.is_empty());

        let resume_calls = Arc::new(AtomicUsize::new(0));
        let calls = Arc::clone(&resume_calls);
        let resumed = manager
            .start(
                Arc::clone(&repo.store),
                false,
                move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(response_for_prompt(prompt))
                },
                emitter(&tx),
            )
            .unwrap();
        assert_eq!(resumed.status, AiTaskStatus::Running);
        assert_eq!(resumed.total_items, 21);
        assert_eq!(resumed.total_batches, 2);
        let completed = wait_for_status(&rx, AiTaskStatus::Completed, "resumed task");
        assert_eq!(completed.processed_items, 21);
        assert_eq!(completed.total_items, 21);
        assert_eq!(completed.completed_batches, 2);
        assert_eq!(completed.analyzed_skills, 21);
        assert_eq!(completed.percent, 100);
        assert_eq!(resume_calls.load(Ordering::SeqCst), 2);
        assert_eq!(load_organization_file().unwrap().skills.len(), 21);
    }

    #[test]
    fn force_cancel_with_existing_results_resumes_all_unprocessed() {
        let repo = test_repo();
        seed_skills(&repo.store, 2);
        enable(&repo.store);
        let manager = Arc::new(ai_task::AiTaskManager::new());
        let (tx, rx) = mpsc::channel();

        manager
            .start(
                Arc::clone(&repo.store),
                false,
                |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                    Ok(response_for_ids_with_category(&prompt_ids(prompt), "旧分类"))
                },
                emitter(&tx),
            )
            .unwrap();
        wait_for_status(&rx, AiTaskStatus::Completed, "initial task");
        let old_file = load_organization_file().unwrap();
        assert_eq!(old_file.skills.len(), 2);
        assert_eq!(old_file.skills["skill-01"].category, "旧分类");

        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release = Arc::new(Mutex::new(Some(release_rx)));
        let forced_provider =
            move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                let _ = entered_tx.send(());
                if let Some(rx) = release.lock().unwrap().take() {
                    rx.recv().unwrap();
                }
                Ok(response_for_ids_with_category(&prompt_ids(prompt), "新分类"))
            };
        manager
            .start(Arc::clone(&repo.store), true, forced_provider, emitter(&tx))
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let cancelling = manager.cancel();
        assert_eq!(cancelling.status, AiTaskStatus::Running);
        assert!(cancelling.cancel_requested);
        release_tx.send(()).unwrap();
        let cancelled = wait_for_status(&rx, AiTaskStatus::Cancelled, "forced cancellation");
        assert_eq!(cancelled.processed_items, 0);
        assert_eq!(cancelled.total_items, 2);
        assert_eq!(cancelled.analyzed_skills, 2);
        assert_eq!(cancelled.percent, 0);
        let preserved = load_organization_file().unwrap();
        assert_eq!(preserved.skills.len(), 2);
        assert_eq!(preserved.skills["skill-01"].category, "旧分类");
        assert_eq!(preserved.skills["skill-02"].category, "旧分类");

        let calls = Arc::new(AtomicUsize::new(0));
        let calls_in_provider = Arc::clone(&calls);
        let prompts = Arc::new(Mutex::new(Vec::<String>::new()));
        let prompts_in_provider = Arc::clone(&prompts);
        let resumed = manager
            .start(
                Arc::clone(&repo.store),
                false,
                move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                    calls_in_provider.fetch_add(1, Ordering::SeqCst);
                    prompts_in_provider.lock().unwrap().push(prompt.to_string());
                    Ok(response_for_ids_with_category(&prompt_ids(prompt), "续跑分类"))
                },
                emitter(&tx),
            )
            .unwrap();
        assert_eq!(resumed.total_items, 2);
        let completed = wait_for_status(&rx, AiTaskStatus::Completed, "forced resume");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(prompt_ids(&prompts.lock().unwrap()[0]), vec!["skill-01", "skill-02"]);
        assert_eq!(completed.total_items, 2);
        assert_eq!(completed.processed_items, 2);
        assert_eq!(completed.completed_batches, 1);
        assert_eq!(completed.analyzed_skills, 2);
        assert_eq!(completed.percent, 100);
        let updated = load_organization_file().unwrap();
        assert_eq!(updated.skills.len(), 2);
        assert_eq!(updated.skills["skill-01"].category, "续跑分类");
        assert_eq!(updated.skills["skill-02"].category, "续跑分类");
    }

    #[test]
    fn partial_batch_counts_only_saved_items_and_fails_then_retries_missing() {
        let repo = test_repo();
        seed_skills(&repo.store, 2);
        enable(&repo.store);
        let manager = Arc::new(ai_task::AiTaskManager::new());
        let (tx, rx) = mpsc::channel();

        manager
            .start(
                Arc::clone(&repo.store),
                false,
                |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                    let ids = prompt_ids(prompt);
                    Ok(response_for_ids_with_category(&ids[..1], "文档处理"))
                },
                emitter(&tx),
            )
            .unwrap();
        let failed = wait_for_status(&rx, AiTaskStatus::Failed, "partial batch failure");
        assert_eq!(failed.total_items, 2);
        assert_eq!(failed.processed_items, 1);
        assert_eq!(failed.completed_batches, 1);
        assert_eq!(failed.total_batches, 1);
        assert_eq!(failed.percent, 50);
        assert_eq!(failed.analyzed_skills, 1);
        assert!(
            failed.error.as_deref().is_some_and(|message| message.contains("1 个技能未返回")),
            "unexpected error: {:?}",
            failed.error
        );
        let partial = load_organization_file().unwrap();
        assert_eq!(partial.skills.len(), 1);
        assert!(partial.skills.contains_key("skill-01"));

        let prompts = Arc::new(Mutex::new(Vec::<String>::new()));
        let captured = Arc::clone(&prompts);
        let resumed = manager
            .start(
                Arc::clone(&repo.store),
                false,
                move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                    captured.lock().unwrap().push(prompt.to_string());
                    Ok(response_for_prompt(prompt))
                },
                emitter(&tx),
            )
            .unwrap();
        assert_eq!(resumed.total_items, 1);
        let completed = wait_for_status(&rx, AiTaskStatus::Completed, "partial retry");
        assert_eq!(completed.total_items, 1);
        assert_eq!(completed.processed_items, 1);
        assert_eq!(completed.completed_batches, 1);
        assert_eq!(completed.total_batches, 1);
        assert_eq!(completed.analyzed_skills, 2);
        assert_eq!(completed.percent, 100);
        let retry_prompts = prompts.lock().unwrap();
        assert_eq!(retry_prompts.len(), 1);
        let retry_ids = prompt_ids(&retry_prompts[0]);
        assert_eq!(retry_ids, vec!["skill-02"]);
        drop(retry_prompts);
        assert_eq!(load_organization_file().unwrap().skills.len(), 2);
    }

    #[test]
    fn cancel_between_batches_preserves_saved_batch_and_marks_cancelled() {
        let repo = test_repo();
        seed_skills(&repo.store, 21);
        enable(&repo.store);
        let manager = Arc::new(ai_task::AiTaskManager::new());
        let (tx, rx) = mpsc::channel();
        let call_index = Arc::new(AtomicUsize::new(0));
        let call_counter = Arc::clone(&call_index);
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release = Arc::new(Mutex::new(release_rx));
        let provider = move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
            let index = call_counter.fetch_add(1, Ordering::SeqCst);
            if index > 0 {
                let _ = entered_tx.send(());
                release.lock().unwrap().recv().unwrap();
            }
            Ok(response_for_prompt(prompt))
        };
        manager
            .start(Arc::clone(&repo.store), false, provider, emitter(&tx))
            .unwrap();
        let progress = wait_for(
            &rx,
            "first batch progress",
            |snapshot| {
                snapshot.status == AiTaskStatus::Running
                    && snapshot.processed_items == 20
                    && snapshot.completed_batches == 1
            },
        );
        assert_eq!(progress.percent, 95);
        assert_eq!(progress.analyzed_skills, 20);
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let cancelling = manager.cancel();
        assert_eq!(cancelling.status, AiTaskStatus::Running);
        assert!(cancelling.cancel_requested);
        assert_eq!(cancelling.processed_items, 20);
        assert_eq!(cancelling.completed_batches, 1);
        release_tx.send(()).unwrap();
        let cancelled = wait_for_status(&rx, AiTaskStatus::Cancelled, "between-batch cancel");
        assert_eq!(cancelled.processed_items, 20);
        assert_eq!(cancelled.completed_batches, 1);
        assert_eq!(cancelled.analyzed_skills, 20);
        assert_eq!(cancelled.percent, 95);
        assert!(cancelled.error.is_none());
        let saved = load_organization_file().unwrap();
        assert_eq!(saved.skills.len(), 20);
        assert!(!saved.skills.contains_key("skill-21"));

        let retry_prompts = Arc::new(Mutex::new(Vec::<String>::new()));
        let captured = Arc::clone(&retry_prompts);
        let resumed = manager
            .start(
                Arc::clone(&repo.store),
                false,
                move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                    captured.lock().unwrap().push(prompt.to_string());
                    Ok(response_for_prompt(prompt))
                },
                emitter(&tx),
            )
            .unwrap();
        assert_eq!(resumed.total_items, 1);
        let completed = wait_for_status(&rx, AiTaskStatus::Completed, "remaining batch");
        assert_eq!(completed.total_items, 1);
        assert_eq!(completed.processed_items, 1);
        assert_eq!(completed.completed_batches, 1);
        assert_eq!(completed.analyzed_skills, 21);
        assert_eq!(completed.percent, 100);
        assert_eq!(prompt_ids(&retry_prompts.lock().unwrap()[0]), vec!["skill-21"]);
        assert_eq!(load_organization_file().unwrap().skills.len(), 21);
    }

    #[test]
    fn save_ai_settings_not_blocked_during_provider_call_and_custom_prompt_preserved() {
        let repo = test_repo();
        seed_skills(&repo.store, 21);
        enable(&repo.store);
        let manager = Arc::new(ai_task::AiTaskManager::new());
        let (tx, rx) = mpsc::channel();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release = Arc::new(Mutex::new(Some(release_rx)));
        let calls = Arc::new(AtomicUsize::new(0));
        let call_counter = Arc::clone(&calls);
        let provider = move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
            call_counter.fetch_add(1, Ordering::SeqCst);
            let _ = entered_tx.send(());
            if let Some(rx) = release.lock().unwrap().take() {
                rx.recv().unwrap();
            }
            Ok(response_for_prompt(prompt))
        };
        manager
            .start(Arc::clone(&repo.store), false, provider, emitter(&tx))
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();

        let store_for_save = Arc::clone(&repo.store);
        let (saved_tx, saved_rx) = mpsc::channel();
        let saver = std::thread::spawn(move || {
            let updated = AiSettings {
                custom_prompt: "NEW-CUSTOM".to_string(),
                ..sample_settings()
            };
            let result = save_ai_settings(&store_for_save, &updated);
            let _ = saved_tx.send(result);
        });
        let save_result = saved_rx
            .recv_timeout(Duration::from_millis(500))
            .expect("save_ai_settings was blocked by the provider call");
        assert!(save_result.is_ok(), "save failed: {:?}", save_result.err());
        saver.join().unwrap();

        release_tx.send(()).unwrap();
        let completed = wait_for_status(&rx, AiTaskStatus::Completed, "settings interleaving");
        assert_eq!(completed.processed_items, 21);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let file = load_organization_file().unwrap();
        assert_eq!(file.custom_prompt, "NEW-CUSTOM");
        assert_eq!(file.skills.len(), 21);
    }

    #[test]
    fn resume_filters_deleted_skills_and_adds_new_missing_skills() {
        let repo = test_repo();
        seed_skills(&repo.store, 2);
        enable(&repo.store);
        let manager = Arc::new(ai_task::AiTaskManager::new());
        let (tx, rx) = mpsc::channel();
        manager
            .start(
                Arc::clone(&repo.store),
                false,
                |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                    Ok(response_for_prompt(prompt))
                },
                emitter(&tx),
            )
            .unwrap();
        wait_for_status(&rx, AiTaskStatus::Completed, "initial completion");

        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release = Arc::new(Mutex::new(Some(release_rx)));
        let forced_provider =
            move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                let _ = entered_tx.send(());
                if let Some(rx) = release.lock().unwrap().take() {
                    rx.recv().unwrap();
                }
                Ok(response_for_prompt(prompt))
            };
        manager
            .start(Arc::clone(&repo.store), true, forced_provider, emitter(&tx))
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let _ = manager.cancel();
        release_tx.send(()).unwrap();
        wait_for_status(&rx, AiTaskStatus::Cancelled, "forced cancel");

        repo.store.delete_skill("skill-02").unwrap();
        repo.store
            .insert_skill(&skill_record("skill-c", "技能 C"))
            .unwrap();
        let prompts = Arc::new(Mutex::new(Vec::<String>::new()));
        let captured = Arc::clone(&prompts);
        let resumed = manager
            .start(
                Arc::clone(&repo.store),
                false,
                move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                    captured.lock().unwrap().push(prompt.to_string());
                    Ok(response_for_prompt(prompt))
                },
                emitter(&tx),
            )
            .unwrap();
        assert_eq!(resumed.total_skills, 2);
        assert_eq!(resumed.total_items, 2);
        let completed = wait_for_status(&rx, AiTaskStatus::Completed, "filtered resume");
        assert_eq!(completed.total_items, 2);
        assert_eq!(completed.processed_items, 2);
        assert_eq!(completed.analyzed_skills, 2);
        assert_eq!(completed.percent, 100);
        let captured_prompts = prompts.lock().unwrap();
        assert_eq!(captured_prompts.len(), 1);
        let mut ids = prompt_ids(&captured_prompts[0]);
        ids.sort();
        assert_eq!(ids, vec!["skill-01", "skill-c"]);
        assert!(!captured_prompts[0].contains("skill-02"));
        drop(captured_prompts);
        let file = load_organization_file().unwrap();
        assert!(file.skills.contains_key("skill-01"));
        assert!(file.skills.contains_key("skill-c"));
    }

    #[test]
    fn disabled_settings_are_rejected_without_starting_task() {
        let repo = test_repo();
        seed_skills(&repo.store, 2);
        let manager = Arc::new(ai_task::AiTaskManager::new());
        let (tx, rx) = mpsc::channel();
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let err = manager
            .start(
                Arc::clone(&repo.store),
                false,
                move |_settings: &AiSettings, _prompt: &str, _cancel: Option<&AtomicBool>| {
                    counter.fetch_add(1, Ordering::SeqCst);
                    Ok(String::new())
                },
                emitter(&tx),
            )
            .unwrap_err();
        assert_eq!(err.kind, ErrorKind::InvalidInput);
        assert!(err.message.contains("启用"), "unexpected error: {}", err.message);
        assert_eq!(manager.snapshot(), idle_snapshot());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    }

    #[test]
    fn empty_plan_completes_without_provider_call() {
        let repo = test_repo();
        seed_skills(&repo.store, 2);
        enable(&repo.store);
        let manager = Arc::new(ai_task::AiTaskManager::new());
        let (tx, rx) = mpsc::channel();
        let calls = Arc::new(AtomicUsize::new(0));
        let first_calls = Arc::clone(&calls);
        manager
            .start(
                Arc::clone(&repo.store),
                false,
                move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                    first_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(response_for_prompt(prompt))
                },
                emitter(&tx),
            )
            .unwrap();
        wait_for_status(&rx, AiTaskStatus::Completed, "first completion");
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let second_calls = Arc::clone(&calls);
        let second = manager
            .start(
                Arc::clone(&repo.store),
                false,
                move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                    second_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(response_for_prompt(prompt))
                },
                emitter(&tx),
            )
            .unwrap();
        assert_eq!(second.total_items, 0);
        assert_eq!(second.total_batches, 0);
        let completed = wait_for_status(&rx, AiTaskStatus::Completed, "empty plan completion");
        assert_eq!(completed.total_items, 0);
        assert_eq!(completed.total_batches, 0);
        assert_eq!(completed.processed_items, 0);
        assert_eq!(completed.completed_batches, 0);
        assert_eq!(completed.percent, 100);
        assert_eq!(completed.analyzed_skills, 2);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn new_manager_after_restart_starts_idle_and_does_not_inherit_resume_plan() {
        let repo = test_repo();
        seed_skills(&repo.store, 2);
        enable(&repo.store);
        let manager1 = Arc::new(ai_task::AiTaskManager::new());
        let (tx, rx) = mpsc::channel();
        manager1
            .start(
                Arc::clone(&repo.store),
                false,
                |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                    Ok(response_for_prompt(prompt))
                },
                emitter(&tx),
            )
            .unwrap();
        wait_for_status(&rx, AiTaskStatus::Completed, "manager1 initial completion");
        assert_eq!(load_organization_file().unwrap().skills.len(), 2);

        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release = Arc::new(Mutex::new(Some(release_rx)));
        let forced_provider =
            move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                let _ = entered_tx.send(());
                if let Some(rx) = release.lock().unwrap().take() {
                    rx.recv().unwrap();
                }
                Ok(response_for_prompt(prompt))
            };
        manager1
            .start(Arc::clone(&repo.store), true, forced_provider, emitter(&tx))
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let _ = manager1.cancel();
        release_tx.send(()).unwrap();
        wait_for_status(&rx, AiTaskStatus::Cancelled, "manager1 forced cancel");

        let manager2 = Arc::new(ai_task::AiTaskManager::new());
        assert_eq!(manager2.snapshot(), idle_snapshot());
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let second = manager2
            .start(
                Arc::clone(&repo.store),
                false,
                move |_settings: &AiSettings, prompt: &str, _cancel: Option<&AtomicBool>| {
                    counter.fetch_add(1, Ordering::SeqCst);
                    Ok(response_for_prompt(prompt))
                },
                emitter(&tx),
            )
            .unwrap();
        assert_eq!(second.total_items, 0);
        let completed = wait_for_status(&rx, AiTaskStatus::Completed, "manager2 empty plan");
        assert_eq!(completed.total_items, 0);
        assert_eq!(completed.processed_items, 0);
        assert_eq!(completed.analyzed_skills, 2);
        assert_eq!(completed.percent, 100);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(load_organization_file().unwrap().skills.len(), 2);
    }
}
