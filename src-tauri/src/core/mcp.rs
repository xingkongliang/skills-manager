//! MCP server catalog and per-agent configuration management.
//!
//! Fork addition (not in upstream skills-manager v1.48.0): skills-manager only
//! manages SKILL.md folders. This module adds a unified MCP catalog stored in
//! the library base dir (`mcp.servers.json`) and applies/removes catalog
//! entries into the MCP configs of the agents it knows:
//!
//! - `claude_code`  `~/.claude.json` → `mcpServers` (JSON)
//! - `zcode`        `~/.zcode/cli/config.json` → `mcp.servers` (JSON)
//! - `antigravity`  `~/.gemini/config/mcp_config.json` → `mcpServers` (JSON, `serverUrl` for http)
//! - `codex`        `~/.codex/config.toml` → `[mcp_servers.<name>]` (TOML)
//!
//! For Codex native entries the definition is never rewritten: we only toggle
//! `enabled = true|false`. Entries that did not exist are created as tables and
//! remembered in `mcp.state.json` so `remove` can delete them again.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use toml_edit::{value, Array, DocumentMut, Item, Table};

pub const CATALOG_FILE: &str = "mcp.servers.json";
pub const STATE_FILE: &str = "mcp.state.json";
pub const BACKUP_DIR: &str = "mcp-backups";

// ── data model ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct McpServer {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// "stdio" | "http" | "sse"
    #[serde(default)]
    pub transport: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    /// Extra codex-only keys (enabled, env_vars, startup_timeout_sec, …)
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct McpCatalog {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub servers: BTreeMap<String, McpServer>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct McpState {
    #[serde(default = "default_state_version")]
    pub version: u32,
    /// Codex tables created by us (safe to delete on `mcp remove`)
    #[serde(default)]
    pub codex_managed: Vec<String>,
}

fn default_state_version() -> u32 {
    1
}

pub struct McpTarget {
    pub agent: &'static str,
    pub format: &'static str,
    pub config_rel: &'static str,
    pub pointer: &'static [&'static str],
}

pub fn targets() -> Vec<McpTarget> {
    vec![
        McpTarget {
            agent: "claude_code",
            format: "claude-json",
            config_rel: ".claude.json",
            pointer: &["mcpServers"],
        },
        McpTarget {
            agent: "zcode",
            format: "zcode-json",
            config_rel: ".zcode/cli/config.json",
            pointer: &["mcp", "servers"],
        },
        McpTarget {
            agent: "antigravity",
            format: "antigravity-json",
            config_rel: ".gemini/config/mcp_config.json",
            pointer: &["mcpServers"],
        },
        McpTarget {
            agent: "codex",
            format: "codex-toml",
            config_rel: ".codex/config.toml",
            pointer: &[],
        },
    ]
}

fn home() -> PathBuf {
    dirs::home_dir().expect("Cannot determine home directory")
}

fn find_target(agent: &str) -> Result<McpTarget> {
    let key = agent.trim();
    targets()
        .into_iter()
        .find(|t| t.agent == key)
        .ok_or_else(|| {
            let known: Vec<&str> = targets().iter().map(|t| t.agent).collect();
            anyhow!(
                "agent `{key}` has no MCP config known to skills-manager (supported: {})",
                known.join(", ")
            )
        })
}

// ── catalog / state IO ──────────────────────────────────────────────────────

pub fn load_catalog(path: &Path) -> Result<McpCatalog> {
    if !path.exists() {
        bail!(
            "MCP catalog not found: {} (create mcp.servers.json in the library folder or pass --mcp-catalog)",
            path.display()
        );
    }
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let catalog: McpCatalog =
        serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
    Ok(catalog)
}

pub fn load_state(base_dir: &Path) -> McpState {
    let path = base_dir.join(STATE_FILE);
    fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<McpState>(&t).ok())
        .map(|mut s| {
            if s.version == 0 {
                s.version = 1;
            }
            s
        })
        .unwrap_or_default()
}

fn save_state(base_dir: &Path, state: &McpState) -> Result<()> {
    fs::create_dir_all(base_dir)?;
    let text = serde_json::to_string_pretty(state)? + "\n";
    fs::write(base_dir.join(STATE_FILE), text)?;
    Ok(())
}

fn backup_file(base_dir: &Path, path: &Path) -> Result<Option<String>> {
    if !path.exists() {
        return Ok(None);
    }
    let dir = base_dir.join(BACKUP_DIR);
    fs::create_dir_all(&dir)?;
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let fname = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".into());
    let dst = dir.join(format!("{secs}-{fname}"));
    fs::copy(path, &dst).with_context(|| format!("backup {} -> {}", path.display(), dst.display()))?;
    Ok(Some(dst.to_string_lossy().into_owned()))
}

// ── server normalisation & per-format serialisation ─────────────────────────

fn transport_of(s: &McpServer) -> &str {
    if !s.transport.is_empty() {
        s.transport.as_str()
    } else if s.url.is_some() {
        "http"
    } else {
        "stdio"
    }
}

fn summary_of(s: &McpServer) -> String {
    let tr = transport_of(s);
    if tr == "http" || tr == "sse" {
        s.url.clone().unwrap_or_default()
    } else {
        let mut parts = vec![s.command.clone().unwrap_or_default()];
        parts.extend(s.args.iter().cloned());
        parts.join(" ")
    }
}

/// Canonical entry written into Claude / ZCode / Antigravity JSON configs.
pub fn to_agent_entry(server: &McpServer, format: &str) -> Value {
    let tr = transport_of(server);
    match format {
        "claude-json" | "zcode-json" => {
            if tr == "http" || tr == "sse" {
                json!({"type": tr, "url": server.url.clone().unwrap_or_default()})
            } else {
                let mut m = Map::new();
                m.insert("type".into(), json!("stdio"));
                m.insert(
                    "command".into(),
                    json!(server.command.clone().unwrap_or_default()),
                );
                m.insert("args".into(), json!(&server.args));
                if !server.env.is_empty() {
                    m.insert("env".into(), json!(&server.env));
                }
                Value::Object(m)
            }
        }
        "antigravity-json" => {
            if tr == "http" || tr == "sse" {
                json!({"serverUrl": server.url.clone().unwrap_or_default()})
            } else {
                let mut m = Map::new();
                m.insert(
                    "command".into(),
                    json!(server.command.clone().unwrap_or_default()),
                );
                m.insert("args".into(), json!(&server.args));
                if !server.env.is_empty() {
                    m.insert("env".into(), json!(&server.env));
                }
                Value::Object(m)
            }
        }
        _ => Value::Null,
    }
}

/// Compare entries ignoring cosmetic differences (empty env/args, implied stdio type).
fn norm_entry(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        if o.get("env")
            .and_then(|e| e.as_object())
            .map(|e| e.is_empty())
            .unwrap_or(false)
        {
            o.remove("env");
        }
        if o.get("args")
            .and_then(|a| a.as_array())
            .map(|a| a.is_empty())
            .unwrap_or(false)
        {
            o.remove("args");
        }
        if o.contains_key("command") && !o.contains_key("type") {
            o.insert("type".into(), json!("stdio"));
        }
    }
    v
}

// ── JSON configs ────────────────────────────────────────────────────────────

fn load_json(path: &Path) -> Result<Value> {
    if !path.exists() {
        return Ok(json!({}));
    }
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(&text).with_context(|| format!("parse JSON {}", path.display()))
}

fn get_entries<'a>(root: &'a Value, pointer: &[&str]) -> Option<&'a Map<String, Value>> {
    let mut cur = root;
    for key in pointer {
        cur = cur.as_object()?.get(*key)?;
    }
    cur.as_object()
}

fn ensure_entries_mut<'a>(
    root: &'a mut Value,
    pointer: &[&str],
) -> Result<&'a mut Map<String, Value>> {
    let mut cur = root;
    for key in pointer {
        if !cur.is_object() {
            *cur = json!({});
        }
        let obj = cur.as_object_mut().unwrap();
        if !obj.contains_key(*key) {
            obj.insert((*key).to_string(), json!({}));
        }
        cur = obj.get_mut(*key).unwrap();
    }
    if !cur.is_object() {
        *cur = json!({});
    }
    Ok(cur.as_object_mut().unwrap())
}

fn apply_json_file(
    base_dir: &Path,
    path: &Path,
    format: &str,
    pointer: &[&str],
    catalog: &McpCatalog,
    names: &[String],
    dry_run: bool,
) -> Result<AgentOpReport> {
    let mut root = load_json(path)?;
    let mut rep = AgentOpReport {
        config_path: path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let mut to_set: Vec<(String, Value)> = Vec::new();
    for name in names {
        let Some(server) = catalog.servers.get(name) else {
            rep.missing_in_catalog.push(name.clone());
            continue;
        };
        let entry = to_agent_entry(server, format);
        let cur = get_entries(&root, pointer).and_then(|m| m.get(name.as_str()));
        match cur {
            Some(old) if norm_entry(old) == norm_entry(&entry) => rep.unchanged.push(name.clone()),
            Some(_) => to_set.push((name.clone(), entry)),
            None => {
                rep.added.push(name.clone());
                to_set.push((name.clone(), entry));
            }
        }
    }
    // `updated` = changed existing definitions (added ones already reported)
    rep.updated = to_set
        .iter()
        .map(|(n, _)| n.clone())
        .filter(|n| !rep.added.contains(n))
        .collect();

    if !to_set.is_empty() {
        rep.changed = true;
        if !dry_run {
            rep.backup = backup_file(base_dir, path)?;
            {
                let map = ensure_entries_mut(&mut root, pointer)?;
                for (n, v) in to_set {
                    map.insert(n, v);
                }
            }
            let text = serde_json::to_string_pretty(&root)? + "\n";
            fs::write(path, text).with_context(|| format!("write {}", path.display()))?;
        }
    }
    Ok(rep)
}

fn remove_json_file(
    base_dir: &Path,
    path: &Path,
    pointer: &[&str],
    names: &[String],
    dry_run: bool,
) -> Result<AgentOpReport> {
    let mut rep = AgentOpReport {
        config_path: path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    if !path.exists() {
        rep.not_present = names.to_vec();
        return Ok(rep);
    }
    let mut root = load_json(path)?;
    let present: Vec<String> = get_entries(&root, pointer)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let mut removed: Vec<String> = Vec::new();
    for n in names {
        if present.contains(n) {
            removed.push(n.clone());
        } else {
            rep.not_present.push(n.clone());
        }
    }
    if !removed.is_empty() {
        rep.changed = true;
        rep.removed = removed.clone();
        if !dry_run {
            rep.backup = backup_file(base_dir, path)?;
            {
                let map = ensure_entries_mut(&mut root, pointer)?;
                for n in &removed {
                    map.remove(n);
                }
            }
            let text = serde_json::to_string_pretty(&root)? + "\n";
            fs::write(path, text).with_context(|| format!("write {}", path.display()))?;
        }
    }
    Ok(rep)
}

// ── Codex TOML ──────────────────────────────────────────────────────────────

fn parse_toml_doc(text: &str) -> Result<DocumentMut> {
    if text.trim().is_empty() {
        return Ok(DocumentMut::new());
    }
    text.parse::<DocumentMut>()
        .map_err(|e| anyhow!("parse TOML failed: {e}"))
}

fn json_to_toml_item(v: &Value) -> Option<Item> {
    match v {
        Value::Null => None,
        Value::Bool(b) => Some(value(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(value(i))
            } else {
                n.as_f64().map(value)
            }
        }
        Value::String(s) => Some(value(s.as_str())),
        Value::Array(a) => {
            let mut arr = Array::new();
            for x in a {
                match x {
                    Value::String(s) => arr.push(s.as_str()),
                    Value::Bool(b) => arr.push(*b),
                    Value::Number(n) => {
                        if let Some(i) = n.as_i64() {
                            arr.push(i);
                        } else if let Some(f) = n.as_f64() {
                            arr.push(f);
                        }
                    }
                    _ => {}
                }
            }
            Some(value(arr))
        }
        Value::Object(_) => None,
    }
}

fn codex_server_table(server: &McpServer) -> Table {
    let mut tbl = Table::new();
    let tr = transport_of(server);
    if tr == "http" || tr == "sse" {
        if tr == "sse" {
            tbl.insert("type", value("sse"));
        }
        tbl.insert("url", value(server.url.clone().unwrap_or_default()));
    } else {
        tbl.insert(
            "command",
            value(server.command.clone().unwrap_or_default()),
        );
        let mut arr = Array::new();
        for a in &server.args {
            arr.push(a.as_str());
        }
        tbl.insert("args", value(arr));
    }
    for (k, v) in &server.extra {
        if let Some(item) = json_to_toml_item(v) {
            tbl.insert(k, item);
        }
    }
    if tr == "stdio" && !server.env.is_empty() {
        let mut env = Table::new();
        for (k, v) in &server.env {
            env.insert(k, value(v.as_str()));
        }
        tbl.insert("env", Item::Table(env));
    }
    tbl
}

fn codex_enabled_of(item: &Item) -> bool {
    item.as_table()
        .and_then(|t| t.get("enabled"))
        .and_then(|e| e.as_value())
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

/// Does an existing codex table already describe `server`? (Semantic compare;
/// formatting/decor in `config.toml` is ignored so re-applying stays a no-op.)
fn codex_matches(item: &Item, server: &McpServer) -> bool {
    let Some(t) = item.as_table() else {
        return false;
    };
    let tr = transport_of(server);
    for (k, v) in t.iter() {
        match k {
            "command" => {
                if tr != "stdio"
                    || v.as_str() != Some(server.command.as_deref().unwrap_or(""))
                {
                    return false;
                }
            }
            "args" => {
                if tr != "stdio" {
                    return false;
                }
                let Some(arr) = v.as_array() else {
                    return false;
                };
                let got: Vec<String> = arr
                    .iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect();
                if got != server.args {
                    return false;
                }
            }
            "url" => {
                if tr == "stdio" || v.as_str() != Some(server.url.as_deref().unwrap_or("")) {
                    return false;
                }
            }
            "type" => {
                if tr != "sse" || v.as_str() != Some("sse") {
                    return false;
                }
            }
            "env" => {
                let Some(et) = v.as_table() else {
                    return false;
                };
                let got: BTreeMap<String, String> = et
                    .iter()
                    .filter_map(|(ek, ev)| ev.as_str().map(|s| (ek.to_string(), s.to_string())))
                    .collect();
                if got != server.env {
                    return false;
                }
            }
            other => {
                let Some(exp) = server.extra.get(other).and_then(json_to_toml_item) else {
                    return false;
                };
                let mut d_exp = DocumentMut::new();
                d_exp["t"] = exp;
                let mut d_old = DocumentMut::new();
                d_old["t"] = v.clone();
                if d_exp.to_string() != d_old.to_string() {
                    return false;
                }
            }
        }
    }
    if tr == "stdio" {
        if !t.contains_key("command") || !t.contains_key("args") {
            return false;
        }
        if !server.env.is_empty() && !t.contains_key("env") {
            return false;
        }
    } else {
        if !t.contains_key("url") {
            return false;
        }
        if tr == "sse" && !t.contains_key("type") {
            return false;
        }
    }
    server.extra.keys().all(|k| t.contains_key(k.as_str()))
}

fn apply_codex_file(
    base_dir: &Path,
    path: &Path,
    catalog: &McpCatalog,
    names: &[String],
    dry_run: bool,
) -> Result<AgentOpReport> {
    let existed = path.exists();
    let text = if existed {
        fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?
    } else {
        String::new()
    };
    let mut doc = parse_toml_doc(&text)?;
    let mut state = load_state(base_dir);
    let mut rep = AgentOpReport {
        config_path: path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let mut mutated = false;
    let mut state_dirty = false;

    for name in names {
        let exists = doc
            .get("mcp_servers")
            .and_then(|i| i.as_table())
            .map(|t| t.contains_key(name.as_str()))
            .unwrap_or(false);
        if exists {
            let managed = state.codex_managed.contains(name);
            if managed {
                let Some(server) = catalog.servers.get(name) else {
                    rep.missing_in_catalog.push(name.clone());
                    continue;
                };
                // our own table: refresh definition from catalog
                let old = doc["mcp_servers"][name.as_str()].clone();
                let fresh = Item::Table(codex_server_table(server));
                if codex_matches(&old, server) {
                    rep.unchanged.push(name.clone());
                } else {
                    doc["mcp_servers"][name.as_str()] = fresh;
                    rep.updated.push(name.clone());
                    mutated = true;
                }
            } else {
                // native entry: only flip `enabled`
                let on = codex_enabled_of(&doc["mcp_servers"][name.as_str()]);
                if on {
                    rep.unchanged.push(name.clone());
                } else {
                    if let Some(tbl) = doc["mcp_servers"][name.as_str()].as_table_mut() {
                        tbl.insert("enabled", value(true));
                        rep.updated.push(name.clone());
                        mutated = true;
                    }
                }
            }
        } else {
            let Some(server) = catalog.servers.get(name) else {
                rep.missing_in_catalog.push(name.clone());
                continue;
            };
            if !doc.contains_key("mcp_servers") {
                doc["mcp_servers"] = Item::Table(Table::new());
            }
            let root = doc["mcp_servers"]
                .as_table_mut()
                .ok_or_else(|| anyhow!("`mcp_servers` in {} is not a table", path.display()))?;
            root.insert(name.as_str(), Item::Table(codex_server_table(server)));
            rep.added.push(name.clone());
            mutated = true;
            if !state.codex_managed.contains(name) {
                state.codex_managed.push(name.clone());
                state_dirty = true;
            }
        }
    }

    if mutated {
        rep.changed = true;
        if !dry_run {
            rep.backup = if existed {
                backup_file(base_dir, path)?
            } else {
                None
            };
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(path, doc.to_string()).with_context(|| format!("write {}", path.display()))?;
        }
    }
    if state_dirty && !dry_run {
        state.version = 1;
        save_state(base_dir, &state)?;
    }
    Ok(rep)
}

fn remove_codex_file(
    base_dir: &Path,
    path: &Path,
    names: &[String],
    dry_run: bool,
) -> Result<AgentOpReport> {
    let mut rep = AgentOpReport {
        config_path: path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    if !path.exists() {
        rep.not_present = names.to_vec();
        return Ok(rep);
    }
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let mut doc = parse_toml_doc(&text)?;
    let mut state = load_state(base_dir);
    let mut mutated = false;
    let mut state_dirty = false;

    for name in names {
        let exists = doc
            .get("mcp_servers")
            .and_then(|i| i.as_table())
            .map(|t| t.contains_key(name.as_str()))
            .unwrap_or(false);
        if !exists {
            rep.not_present.push(name.clone());
            continue;
        }
        if state.codex_managed.contains(name) {
            if let Some(tbl) = doc.get_mut("mcp_servers").and_then(|i| i.as_table_mut()) {
                tbl.remove(name.as_str());
                rep.removed.push(name.clone());
                mutated = true;
            }
            state.codex_managed.retain(|n| n != name);
            state_dirty = true;
        } else {
            // native entry: disable instead of deleting the user's definition
            let on = codex_enabled_of(&doc["mcp_servers"][name.as_str()]);
            if on {
                if let Some(tbl) = doc["mcp_servers"][name.as_str()].as_table_mut() {
                    tbl.insert("enabled", value(false));
                    rep.disabled.push(name.clone());
                    mutated = true;
                }
            } else {
                rep.unchanged.push(name.clone());
            }
        }
    }

    if mutated {
        rep.changed = true;
        if !dry_run {
            rep.backup = backup_file(base_dir, path)?;
            fs::write(path, doc.to_string()).with_context(|| format!("write {}", path.display()))?;
        }
    }
    if state_dirty && !dry_run {
        state.version = 1;
        save_state(base_dir, &state)?;
    }
    Ok(rep)
}

// ── reports & reading status ────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Default)]
pub struct AgentOpReport {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub agent: String,
    pub config_path: String,
    pub changed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub updated: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchanged: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_present: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_in_catalog: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct AgentMcpStatus {
    pub agent: String,
    pub format: String,
    pub config_path: String,
    pub exists: bool,
    /// all server names present in the config
    pub servers: Vec<String>,
    /// present and enabled (codex `enabled = false` excluded)
    pub enabled: Vec<String>,
    /// present names that are not in the catalog
    pub unknown: Vec<String>,
}

fn read_agent_status(target: &McpTarget, path: &Path, catalog: &McpCatalog) -> AgentMcpStatus {
    let mut st = AgentMcpStatus {
        agent: target.agent.to_string(),
        format: target.format.to_string(),
        config_path: path.to_string_lossy().into_owned(),
        exists: path.exists(),
        ..Default::default()
    };
    if target.format == "codex-toml" {
        let Ok(text) = fs::read_to_string(path) else {
            return st;
        };
        let Ok(doc) = parse_toml_doc(&text) else {
            return st;
        };
        if let Some(tbl) = doc.get("mcp_servers").and_then(|i| i.as_table()) {
            for (name, item) in tbl.iter() {
                st.servers.push(name.to_string());
                if codex_enabled_of(item) {
                    st.enabled.push(name.to_string());
                }
            }
        }
    } else {
        let Ok(root) = load_json(path) else {
            return st;
        };
        if let Some(map) = get_entries(&root, target.pointer) {
            for name in map.keys() {
                st.servers.push(name.clone());
                st.enabled.push(name.clone());
            }
        }
    }
    st.servers.sort();
    st.enabled.sort();
    st.unknown = st
        .servers
        .iter()
        .filter(|n| !catalog.servers.contains_key(n.as_str()))
        .cloned()
        .collect();
    st
}

pub fn list_status(catalog: &McpCatalog) -> Vec<AgentMcpStatus> {
    targets()
        .iter()
        .map(|t| read_agent_status(t, &home().join(t.config_rel), catalog))
        .collect()
}

fn mask_url(url: &str) -> String {
    if let Ok(re) = regex::Regex::new(r"(?i)([?&](?:key|token|apikey|access_token)=)[^&]+") {
        re.replace_all(url, "${1}***").into_owned()
    } else {
        url.to_string()
    }
}

// ── public payload builders used by the CLI ─────────────────────────────────

pub fn catalog_path(base_dir: &Path, override_path: Option<&Path>) -> PathBuf {
    override_path
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| base_dir.join(CATALOG_FILE))
}

pub fn list_payload(catalog: &McpCatalog) -> Value {
    let status = list_status(catalog);
    let servers: Vec<Value> = catalog
        .servers
        .iter()
        .map(|(key, s)| {
            let enabled: Vec<String> = status
                .iter()
                .filter(|st| st.enabled.iter().any(|n| n == key))
                .map(|st| st.agent.clone())
                .collect();
            json!({
                "name": key,
                "description": s.description,
                "transport": transport_of(s),
                "summary": summary_of(s),
                "tags": s.tags,
                "enabled_agents": enabled,
            })
        })
        .collect();
    json!({
        "count": catalog.servers.len(),
        "servers": servers,
        "agents": status,
    })
}

pub fn show_payload(catalog: &McpCatalog, name: &str, reveal: bool) -> Result<Value> {
    let Some(s) = catalog.servers.get(name) else {
        bail!(
            "unknown MCP server `{name}` (known: {})",
            catalog
                .servers
                .keys()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        );
    };
    let status = list_status(catalog);
    let enabled: Vec<String> = status
        .iter()
        .filter(|st| st.enabled.iter().any(|n| n == name))
        .map(|st| st.agent.clone())
        .collect();
    let mut v = serde_json::to_value(s)?;
    if !reveal {
        if let Some(env) = v.get_mut("env").and_then(|e| e.as_object_mut()) {
            for (_, val) in env.iter_mut() {
                *val = json!("<hidden>");
            }
        }
        if let Some(url) = v.get("url").and_then(|u| u.as_str()) {
            let masked = mask_url(url);
            v["url"] = json!(masked);
        }
    }
    v["name"] = json!(name);
    v["transport"] = json!(transport_of(s));
    v["summary"] = json!(summary_of(s));
    v["enabled_agents"] = json!(enabled);
    Ok(v)
}

pub fn status_payload(catalog: &McpCatalog, agent: Option<&str>) -> Result<Value> {
    let all = list_status(catalog);
    match agent {
        Some(a) => {
            find_target(a)?;
            Ok(serde_json::to_value(
                all.into_iter().find(|s| s.agent == a.trim()).unwrap(),
            )?)
        }
        None => Ok(serde_json::to_value(all)?),
    }
}

fn run_op(
    base_dir: &Path,
    catalog: &McpCatalog,
    agent: &str,
    names: &[String],
    dry_run: bool,
    remove: bool,
) -> Result<AgentOpReport> {
    let target = find_target(agent)?;
    let path = home().join(target.config_rel);
    let mut rep = if target.format == "codex-toml" {
        if remove {
            remove_codex_file(base_dir, &path, names, dry_run)?
        } else {
            apply_codex_file(base_dir, &path, catalog, names, dry_run)?
        }
    } else if remove {
        remove_json_file(base_dir, &path, target.pointer, names, dry_run)?
    } else {
        apply_json_file(
            base_dir,
            &path,
            target.format,
            target.pointer,
            catalog,
            names,
            dry_run,
        )?
    };
    rep.agent = target.agent.to_string();
    Ok(rep)
}

pub fn apply(
    base_dir: &Path,
    catalog: &McpCatalog,
    agent: &str,
    names: &[String],
    dry_run: bool,
) -> Result<AgentOpReport> {
    run_op(base_dir, catalog, agent, names, dry_run, false)
}

pub fn remove(
    base_dir: &Path,
    catalog: &McpCatalog,
    agent: &str,
    names: &[String],
    dry_run: bool,
) -> Result<AgentOpReport> {
    run_op(base_dir, catalog, agent, names, dry_run, true)
}

// ── tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample_catalog() -> McpCatalog {
        let raw = r#"{
          "version": 1,
          "servers": {
            "figma": {"name":"figma","description":"Figma MCP","transport":"http","url":"https://mcp.figma.com/mcp"},
            "docx-tool": {"name":"docx-tool","transport":"stdio","command":"uvx","args":["demo"],"env":{"TOKEN":"x"}},
            "sse-tool": {"name":"sse-tool","transport":"sse","url":"https://example.test/sse"}
          }
        }"#;
        serde_json::from_str(raw).unwrap()
    }

    #[test]
    fn serialises_entries_per_agent_format() {
        let c = sample_catalog();
        let v = to_agent_entry(&c.servers["figma"], "claude-json");
        assert_eq!(v["type"], "http");
        assert_eq!(v["url"], "https://mcp.figma.com/mcp");

        let v = to_agent_entry(&c.servers["docx-tool"], "claude-json");
        assert_eq!(v["type"], "stdio");
        assert_eq!(v["command"], "uvx");
        assert_eq!(v["env"]["TOKEN"], "x");

        let v = to_agent_entry(&c.servers["figma"], "antigravity-json");
        assert_eq!(v["serverUrl"], "https://mcp.figma.com/mcp");
        assert!(v.get("type").is_none());
        assert!(v.get("url").is_none());
    }

    #[test]
    fn json_apply_is_idempotent_and_remove_deletes() {
        let dir = tempdir().unwrap();
        let base = dir.path().join("library");
        fs::create_dir_all(&base).unwrap();
        let cfg = dir.path().join("claude.json");
        fs::write(&cfg, r#"{"theme":"dark","mcpServers":{"native":{"type":"stdio","command":"n"}}}"#)
            .unwrap();
        let catalog = sample_catalog();
        let names = vec!["figma".to_string(), "docx-tool".to_string()];

        let rep = apply_json_file(&base, &cfg, "claude-json", &["mcpServers"], &catalog, &names, false).unwrap();
        assert!(rep.changed);
        assert_eq!(rep.added.len(), 2);
        let saved: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(saved["theme"], "dark");
        assert_eq!(saved["mcpServers"]["native"]["command"], "n");
        assert_eq!(saved["mcpServers"]["figma"]["type"], "http");

        // second apply: nothing changes, no new backup
        let rep2 = apply_json_file(&base, &cfg, "claude-json", &["mcpServers"], &catalog, &names, false).unwrap();
        assert!(!rep2.changed);
        assert_eq!(rep2.unchanged.len(), 2);
        assert!(rep2.backup.is_none());

        let rem = remove_json_file(&base, &cfg, &["mcpServers"], &names, false).unwrap();
        assert_eq!(rem.removed.len(), 2);
        let saved: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
        assert!(saved["mcpServers"].get("figma").is_none());
        assert_eq!(saved["mcpServers"]["native"]["command"], "n");

        // removing again reports not_present
        let rem2 = remove_json_file(&base, &cfg, &["mcpServers"], &names, false).unwrap();
        assert_eq!(rem2.not_present.len(), 2);
        assert!(!rem2.changed);
    }

    #[test]
    fn antigravity_uses_server_url_and_nested_pointer() {
        let dir = tempdir().unwrap();
        let base = dir.path().join("library");
        fs::create_dir_all(&base).unwrap();
        let cfg = dir.path().join("config.json");
        fs::write(&cfg, r#"{"mcp":{"servers":{"old":{"type":"http","url":"https://x"}}}}"#).unwrap();
        let catalog = sample_catalog();
        let names = vec!["figma".to_string()];
        apply_json_file(&base, &cfg, "zcode-json", &["mcp", "servers"], &catalog, &names, false).unwrap();
        let saved: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(saved["mcp"]["servers"]["figma"]["type"], "http");
        assert_eq!(saved["mcp"]["servers"]["old"]["url"], "https://x");
    }

    #[test]
    fn codex_apply_creates_managed_table_and_keeps_native_defs() {
        let dir = tempdir().unwrap();
        let base = dir.path().join("library");
        fs::create_dir_all(&base).unwrap();
        let cfg = dir.path().join("config.toml");
        fs::write(
            &cfg,
            "[model]\nname = \"x\"\n\n[mcp_servers.native]\ncommand = \"cmd\"\n\n[mcp_servers.off]\ncommand = \"c2\"\nenabled = false\n",
        )
        .unwrap();
        let catalog = sample_catalog();
        let names = vec!["figma".to_string(), "docx-tool".to_string(), "off".to_string()];

        let rep = apply_codex_file(&base, &cfg, &catalog, &names, false).unwrap();
        assert!(rep.changed);
        assert_eq!(rep.added, vec!["figma".to_string(), "docx-tool".to_string()]);
        assert_eq!(rep.updated, vec!["off".to_string()]);
        assert!(rep.unchanged.is_empty());
        let state = load_state(&base);
        assert_eq!(state.codex_managed, vec!["figma".to_string(), "docx-tool".to_string()]);

        let saved = fs::read_to_string(&cfg).unwrap();
        let doc: DocumentMut = saved.parse().unwrap();
        let tbl = doc.get("mcp_servers").and_then(|i| i.as_table()).unwrap();
        assert!(tbl.contains_key("figma"));
        assert!(tbl.contains_key("docx-tool"));
        let docx = tbl.get("docx-tool").expect("docx-tool table");
        assert_eq!(docx["env"]["TOKEN"].as_str(), Some("x"));
        let off = tbl.get("off").expect("off table");
        assert_eq!(off["enabled"].as_value().and_then(|v| v.as_bool()), Some(true));
        assert_eq!(off["command"].as_str(), Some("c2"));
        assert_eq!(doc["model"]["name"].as_str(), Some("x"));

        // idempotent
        let rep2 = apply_codex_file(&base, &cfg, &catalog, &names, false).unwrap();
        assert!(!rep2.changed);

        // removing managed table deletes it, removing native only disables it
        let rem = remove_codex_file(&base, &cfg, &["figma".to_string(), "native".to_string()], false).unwrap();
        assert_eq!(rem.removed, vec!["figma".to_string()]);
        assert_eq!(rem.disabled, vec!["native".to_string()]);
        let doc: DocumentMut = fs::read_to_string(&cfg).unwrap().parse().unwrap();
        let tbl = doc.get("mcp_servers").and_then(|i| i.as_table()).unwrap();
        assert!(!tbl.contains_key("figma"));
        let native = tbl.get("native").expect("native table");
        assert_eq!(native["enabled"].as_value().and_then(|v| v.as_bool()), Some(false));
        assert_eq!(native["command"].as_str(), Some("cmd"));
        assert_eq!(load_state(&base).codex_managed, vec!["docx-tool".to_string()]);
    }

    #[test]
    fn codex_sse_writes_type_and_masks_url_in_show() {
        let c = sample_catalog();
        let tbl = codex_server_table(&c.servers["sse-tool"]);
        assert_eq!(tbl["type"].as_str(), Some("sse"));
        assert_eq!(tbl["url"].as_str(), Some("https://example.test/sse"));
        let u = mask_url("https://x/y?key=secret&a=1");
        assert_eq!(u, "https://x/y?key=***&a=1");
    }

    #[test]
    fn show_payload_hides_env_unless_revealed() {
        let c = sample_catalog();
        let hidden = show_payload(&c, "docx-tool", false).unwrap();
        assert_eq!(hidden["env"]["TOKEN"], "<hidden>");
        let shown = show_payload(&c, "docx-tool", true).unwrap();
        assert_eq!(shown["env"]["TOKEN"], "x");
        assert!(show_payload(&c, "nope", false).is_err());
    }

}
