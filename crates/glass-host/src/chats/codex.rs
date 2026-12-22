//! Codex, headless: the person's own `codex app-server`, with its own sign-in (ChatGPT or
//! an API key), speaking JSON-RPC a line at a time on stdin and stdout.
//!
//! We ask it to open a thread, then start a turn for each message (or steer the one under
//! way). It tells us what it does (`item/started`, `item/completed`, `turn/completed`) and
//! asks before what the permissions don't cover (`…/requestApproval`,
//! `mcpServer/elicitation/request`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use super::{GLASS_SERVER, Limit, Model, Out, Provider, clip, clip_value, result_text};

/// How long the sign-in check may take (its first start can be slow).
const PROBE_TIMEOUT: Duration = Duration::from_secs(25);

/// For tests: a stand-in for `codex`.
const PATH_ENV: &str = "GLASS_CODEX_PATH";

/// Where Codex's installers put it, and the one inside the ChatGPT and Codex apps.
fn candidates() -> Vec<PathBuf> {
    let home = crate::home();
    if cfg!(windows) {
        return vec![
            home.join(r"AppData\Local\Programs\OpenAI\Codex\bin\codex.exe"),
            home.join(r"AppData\Roaming\npm\codex.cmd"),
        ];
    }
    let mut v = vec![
        home.join(".local/bin/codex"),
        home.join(".npm-global/bin/codex"),
        home.join(".bun/bin/codex"),
        "/opt/homebrew/bin/codex".into(),
        "/usr/local/bin/codex".into(),
        "/usr/bin/codex".into(),
    ];
    if cfg!(target_os = "macos") {
        // The app is named either way, and older ones keep it straight in Resources.
        for inside in ["codex-cli/bin/codex", "codex"] {
            for app in ["ChatGPT", "Codex"] {
                v.push(format!("/Applications/{app}.app/Contents/Resources/{inside}").into());
            }
        }
    }
    v
}

/// The `codex` to run, if it's installed.
pub(crate) fn executable() -> Option<PathBuf> {
    super::programs::find("codex", PATH_ENV, candidates())
}

pub(super) fn command(exe: &Path, cwd: &Path) -> Command {
    let mut c = super::programs::command(exe, cwd);
    c.arg("app-server");
    c
}

/// What a permission mode means to Codex: when it asks, who answers, and what its sandbox
/// lets through without asking.
struct Policy {
    approval: &'static str,
    reviewer: &'static str,
    sandbox: &'static str,
}

fn policy(mode: &str) -> Policy {
    let (approval, reviewer, sandbox) = match mode {
        // Codex's own reviewer answers instead of you.
        "auto" => ("on-request", "auto_review", "workspace-write"),
        // Works in the folder; asks for anything beyond it.
        "acceptEdits" => ("on-request", "user", "workspace-write"),
        // Nothing to ask: what isn't reading is refused.
        "plan" => ("never", "user", "read-only"),
        "bypassPermissions" => ("never", "user", "danger-full-access"),
        // Asks before every command that isn't known to only read, and every edit.
        _ => ("untrusted", "user", "workspace-write"),
    };
    Policy { approval, reviewer, sandbox }
}

/// Where the turn under way is.
#[derive(Debug, PartialEq)]
enum Turn {
    None,
    /// Asked for; `stop`: end it as soon as it has an id.
    Starting { stop: bool },
    On(String),
}

/// What a request of ours was, for when its answer comes.
enum Sent {
    Initialize,
    Thread,
    Turn,
    Steer(String),
    Limits,
    Other,
}

/// One chat's side of the conversation with its `codex app-server`.
pub(super) struct Session {
    cwd: PathBuf,
    glass: Option<PathBuf>,
    mode: String,
    model: Option<String>,
    /// The mode or model changed since the thread was opened: say so with the next turn.
    changed: bool,
    /// The sandbox Codex gave a thread that may write to its folder (with the person's own
    /// extra folders), to go back to.
    workspace: Option<Value>,
    /// The thread to pick up again.
    resume: Option<String>,
    thread: Option<String>,
    /// The thread was asked for and hasn't come yet; `stop`: don't start on it.
    opening: bool,
    stop: bool,
    turn: Turn,
    /// Said while it couldn't be passed on yet.
    queue: Vec<String>,
    next: u64,
    sent: HashMap<String, Sent>,
    /// What each edit changes, by item: its approval request doesn't say.
    edits: HashMap<String, Value>,
    /// Tool rows shown.
    shown: HashSet<String>,
    /// Its model, until we've said the chat began (we wait for Glass's tools first).
    began: Option<Option<String>>,
    /// Whether Glass's tools started: `connected` or `failed`.
    tools: Option<&'static str>,
    lines: Vec<String>,
}

impl Session {
    pub fn new(cwd: &Path, mode: &str, model: Option<&str>, resume: Option<&str>, glass: Option<PathBuf>) -> Self {
        let mut s = Session {
            cwd: cwd.into(),
            tools: glass.is_none().then_some("failed"),
            glass,
            mode: mode.into(),
            model: model.map(str::to_owned),
            changed: false,
            workspace: None,
            resume: resume.map(str::to_owned),
            thread: None,
            opening: true,
            stop: false,
            turn: Turn::None,
            queue: Vec::new(),
            next: 1,
            sent: HashMap::new(),
            edits: HashMap::new(),
            shown: HashSet::new(),
            began: None,
            lines: Vec::new(),
        };
        s.request("initialize", initialize(), Sent::Initialize);
        s
    }

    /// What there is to write to it.
    pub fn take_lines(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lines)
    }

    fn request(&mut self, method: &str, params: Value, what: Sent) {
        let id = format!("glass-{}", self.next);
        self.next += 1;
        self.lines.push(json!({"method": method, "id": id, "params": params}).to_string());
        self.sent.insert(id, what);
    }

    fn open_thread(&mut self) {
        self.opening = true;
        let p = policy(&self.mode);
        let mut params = json!({
            "cwd": self.cwd,
            "approvalPolicy": p.approval,
            "approvalsReviewer": p.reviewer,
            "sandbox": p.sandbox,
        });
        if let Some(m) = &self.model {
            params["model"] = json!(m);
        }
        if let Some(exe) = &self.glass {
            // Under this name it stands in for an entry of your own, so the tools aren't there twice.
            params["config"] = json!({format!("mcp_servers.{GLASS_SERVER}"): {"command": exe, "args": ["mcp"]}});
        }
        self.changed = false;
        match &self.resume {
            Some(id) => {
                params["threadId"] = json!(id);
                self.request("thread/resume", params, Sent::Thread);
            }
            None => self.request("thread/start", params, Sent::Thread),
        }
    }

    fn start_turn(&mut self, texts: Vec<String>) {
        let Some(thread) = &self.thread else { return };
        let mut params = json!({"threadId": thread, "input": input(&texts)});
        if std::mem::take(&mut self.changed) {
            let p = policy(&self.mode);
            params["approvalPolicy"] = json!(p.approval);
            params["approvalsReviewer"] = json!(p.reviewer);
            params["sandboxPolicy"] = match p.sandbox {
                "read-only" => json!({"type": "readOnly", "networkAccess": false}),
                "danger-full-access" => json!({"type": "dangerFullAccess"}),
                _ => self.workspace.clone().unwrap_or_else(|| {
                    json!({
                        "type": "workspaceWrite",
                        "writableRoots": [],
                        "networkAccess": false,
                        "excludeTmpdirEnvVar": false,
                        "excludeSlashTmp": false,
                    })
                }),
            };
            if let Some(m) = &self.model {
                params["model"] = json!(m);
            }
        }
        self.turn = Turn::Starting { stop: false };
        self.request("turn/start", params, Sent::Turn);
    }

    /// Says `text`: a new turn, or more for the one under way.
    pub fn say(&mut self, text: &str) {
        if self.thread.is_none() {
            self.stop = false;
            self.queue.push(text.into());
            if !self.opening {
                self.open_thread();
            }
            return;
        }
        match &self.turn {
            Turn::None => self.start_turn(vec![text.into()]),
            Turn::Starting { .. } => self.queue.push(text.into()),
            Turn::On(turn) => {
                let params = json!({"threadId": self.thread, "expectedTurnId": turn, "input": input(&[text.into()])});
                self.request("turn/steer", params, Sent::Steer(text.into()));
            }
        }
    }

    pub fn interrupt(&mut self) {
        self.queue.clear();
        if self.thread.is_none() {
            self.stop = true;
            return;
        }
        match &mut self.turn {
            Turn::None => {}
            Turn::Starting { stop } => *stop = true,
            Turn::On(turn) => {
                let params = json!({"threadId": self.thread, "turnId": turn});
                self.request("turn/interrupt", params, Sent::Other);
            }
        }
    }

    /// Codex takes these up with the next turn.
    pub fn configure(&mut self, mode: Option<&str>, model: Option<&str>) {
        if let Some(m) = mode {
            self.mode = m.into();
        }
        if let Some(m) = model {
            self.model = Some(m.into());
        }
        // A thread that isn't open yet opens with them, unless it was asked for already.
        self.changed = self.thread.is_some() || self.sent.values().any(|s| matches!(s, Sent::Thread));
    }

    /// Answers an `Ask`; `asked` is its `input`.
    pub fn answer(&mut self, asked: &Value, allow: bool, answers: Option<&Value>, note: Option<&str>) {
        // Its "no" can't say why, so that goes along as a message, before it carries on.
        if !allow
            && let Some(note) = note.map(str::trim).filter(|n| !n.is_empty())
        {
            self.say(&format!("The user said no: {note}"));
        }
        let decision = if allow { "accept" } else { "decline" };
        let result = match asked["kind"].as_str() {
            Some("tool") => json!({"action": decision, "content": allow.then(|| json!({})), "_meta": null}),
            Some("access") => {
                let granted: serde_json::Map<_, _> = asked["permissions"]
                    .as_object()
                    .filter(|_| allow)
                    .into_iter()
                    .flatten()
                    .filter(|(_, v)| !v.is_null())
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                json!({"permissions": granted, "scope": "turn"})
            }
            Some("questions") => {
                let picked: serde_json::Map<_, _> = asked["questions"]
                    .as_array()
                    .filter(|_| allow)
                    .into_iter()
                    .flatten()
                    .filter_map(|q| {
                        let answer = answers?.get(q["question"].as_str()?)?.as_str().filter(|a| !a.is_empty())?;
                        Some((q["id"].as_str()?.to_owned(), json!({"answers": [answer]})))
                    })
                    .collect();
                json!({"answers": picked})
            }
            _ => json!({"decision": decision}),
        };
        self.lines.push(json!({"id": asked["id"], "result": result}).to_string());
    }

    /// Asks for the subscription's limits.
    fn ask_limits(&mut self) {
        self.request("account/rateLimits/read", Value::Null, Sent::Limits);
    }

    /// Reads one line of its output.
    pub fn read(&mut self, line: &str) -> Vec<Out> {
        let Ok(m) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        match (m["method"].as_str(), m.get("id")) {
            (Some(method), Some(id)) => self.asked(method, id, &m["params"]),
            (Some(method), None) => self.told(method, &m["params"]),
            (None, Some(id)) => match id.as_str().and_then(|id| self.sent.remove(id)) {
                Some(what) => self.answered(what, &m),
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// The answer to a request of ours.
    fn answered(&mut self, what: Sent, m: &Value) -> Vec<Out> {
        let error = m.get("error").map(|e| e["message"].as_str().unwrap_or("Codex said no.").to_owned());
        let r = &m["result"];
        match (what, error) {
            (Sent::Initialize, None) => {
                self.lines.push(json!({"method": "initialized"}).to_string());
                self.open_thread();
                Vec::new()
            }
            (Sent::Initialize | Sent::Thread, Some(e)) => {
                self.opening = false;
                self.queue.clear();
                vec![failed(&e)]
            }
            (Sent::Thread, None) => {
                self.opening = false;
                self.thread = r["thread"]["id"].as_str().map(str::to_owned);
                self.resume = self.thread.clone();
                if r["sandbox"]["type"] == "workspaceWrite" {
                    self.workspace = Some(r["sandbox"].clone());
                }
                self.began = Some(r["model"].as_str().map(str::to_owned));
                let mut outs = self.begin(false);
                if std::mem::take(&mut self.stop) {
                    self.queue.clear();
                    outs.extend(self.begin(true));
                    outs.push(interrupted());
                } else if !self.queue.is_empty() {
                    let texts = std::mem::take(&mut self.queue);
                    self.start_turn(texts);
                }
                outs
            }
            (Sent::Turn, None) => {
                if let Some(id) = r["turn"]["id"].as_str() {
                    self.turn_is(id);
                }
                Vec::new()
            }
            (Sent::Turn, Some(e)) => {
                self.turn = Turn::None;
                self.queue.clear();
                vec![failed(&e)]
            }
            // The turn ended first, or can't take more: it's for the next one.
            (Sent::Steer(text), Some(_)) => {
                if self.turn == Turn::None {
                    self.start_turn(vec![text]);
                    return vec![Out::Busy];
                }
                self.queue.push(text);
                Vec::new()
            }
            (Sent::Limits, None) => {
                let l = limits(r);
                if l.is_empty() { Vec::new() } else { vec![Out::Limits(l)] }
            }
            _ => Vec::new(),
        }
    }

    /// The turn we asked for has an id: what waited for it can go.
    fn turn_is(&mut self, id: &str) {
        let Turn::Starting { stop } = self.turn else { return };
        self.turn = Turn::On(id.into());
        if stop {
            self.interrupt();
        }
        for text in std::mem::take(&mut self.queue) {
            self.say(&text);
        }
    }

    /// Says the chat began, once we know about Glass's tools (or can't wait: `now`).
    fn begin(&mut self, now: bool) -> Vec<Out> {
        if self.tools.is_none() && !now {
            return Vec::new();
        }
        let Some(model) = self.began.take() else { return Vec::new() };
        let glass = Some(self.tools.unwrap_or("pending").to_owned());
        vec![Out::Init { session: self.thread.clone().unwrap_or_default(), model, glass }]
    }

    /// Something it tells us.
    fn told(&mut self, method: &str, p: &Value) -> Vec<Out> {
        let item = &p["item"];
        // A subagent's edits, too: it may ask about them.
        if item["type"] == "fileChange"
            && let Some(id) = item["id"].as_str()
        {
            self.edits.insert(id.into(), item["changes"].clone());
        }
        if method == "serverRequest/resolved" {
            return vec![Out::Cancel(p["requestId"].to_string())];
        }
        // A subagent's own steps: starting it and its end are enough.
        if let (Some(theirs), Some(ours)) = (p["threadId"].as_str(), &self.thread)
            && theirs != ours
        {
            return Vec::new();
        }
        match method {
            "mcpServer/startupStatus/updated" if p["name"] == GLASS_SERVER => {
                self.tools = match p["status"].as_str() {
                    Some("ready") => Some("connected"),
                    Some("failed" | "cancelled") => Some("failed"),
                    _ => self.tools,
                };
                self.begin(false)
            }
            "turn/started" => {
                let Some(id) = p["turn"]["id"].as_str() else { return Vec::new() };
                // One it began by itself.
                if self.turn == Turn::None {
                    self.turn = Turn::On(id.into());
                    return vec![Out::Busy];
                }
                self.turn_is(id);
                Vec::new()
            }
            "item/agentMessage/delta" => p["delta"].as_str().map(|d| Out::Delta(d.into())).into_iter().collect(),
            "item/started" => {
                let mut outs = self.begin(true);
                outs.extend(self.row(item));
                outs
            }
            "item/completed" => {
                let mut outs = self.begin(true);
                outs.extend(self.finished(item));
                outs
            }
            "model/rerouted" => {
                let s = |k: &str| p[k].as_str().unwrap_or("another model").to_owned();
                vec![note(format!("Codex used {} instead of {}.", s("toModel"), s("fromModel")))]
            }
            "turn/completed" => {
                let turn = &p["turn"];
                self.turn = Turn::None;
                self.edits.clear();
                self.shown.clear();
                let mut outs = self.begin(true);
                let why = turn["error"]["message"].as_str().map(plain_error);
                outs.push(Out::Done(json!({
                    "kind": "result",
                    "ok": turn["status"] == "completed",
                    "error": match turn["status"].as_str() {
                        Some("completed") => None,
                        Some("interrupted") => Some("Interrupted".into()),
                        _ => Some(why.unwrap_or_else(|| "Codex couldn’t finish".into())),
                    },
                    "ms": turn["durationMs"],
                })));
                self.ask_limits();
                if !self.queue.is_empty() {
                    let texts = std::mem::take(&mut self.queue);
                    self.start_turn(texts);
                    outs.push(Out::Busy);
                }
                outs
            }
            _ => Vec::new(),
        }
    }

    /// A tool's row, once.
    fn row(&mut self, item: &Value) -> Vec<Out> {
        let (Some(id), Some((name, summary, input))) = (item["id"].as_str(), tool(item)) else {
            return Vec::new();
        };
        if !self.shown.insert(id.into()) {
            return Vec::new();
        }
        vec![Out::Event(json!({"kind": "tool", "tool": id, "name": name, "summary": summary, "input": clip_value(&input)}))]
    }

    fn finished(&mut self, item: &Value) -> Vec<Out> {
        match item["type"].as_str() {
            Some("agentMessage" | "plan") => match item["text"].as_str().filter(|t| !t.trim().is_empty()) {
                Some(text) => vec![Out::Event(json!({"kind": "text", "text": text}))],
                None => Vec::new(),
            },
            Some("contextCompaction") => vec![note("Earlier messages were summarized to make room.".into())],
            _ => {
                let mut outs = self.row(item);
                if self.shown.contains(item["id"].as_str().unwrap_or_default()) {
                    let (error, text) = outcome(item);
                    outs.push(Out::Event(json!({"kind": "toolResult", "tool": item["id"], "error": error, "text": text})));
                }
                outs
            }
        }
    }

    /// Something it asks us.
    fn asked(&mut self, method: &str, id: &Value, p: &Value) -> Vec<Out> {
        let request = id.to_string();
        let reason = p["reason"].as_str();
        // `detail`: all of what it asks for, where a line about it wouldn't do.
        let ask = |name: &str, title: Option<&str>, summary: String, input: Value, detail: Option<String>, asked: Value| {
            let mut asked = asked;
            asked["id"] = id.clone();
            let event = json!({
                "kind": "ask",
                "request": request,
                "name": name,
                "title": title,
                "summary": summary,
                "input": clip_value(&input),
                "detail": detail.map(|d| clip(&d)),
            });
            vec![Out::Ask { request: request.clone(), event, input: asked }]
        };
        match method {
            "item/commandExecution/requestApproval" => {
                let net = &p["networkApprovalContext"];
                if let Some(host) = net["host"].as_str() {
                    let host = format!("{host} ({})", net["protocol"].as_str().unwrap_or("network"));
                    return ask("Network access", reason, host.clone(), json!({"host": host}), Some(host), json!({"kind": "command"}));
                }
                let command = unwrap_shell(p["command"].as_str().unwrap_or_default());
                let typing = p["kind"] == "writeStdin";
                let title = reason.or(typing.then_some("Type into a command that’s running"));
                ask("Shell", title, first_line(&command), json!({"command": command}), Some(command.clone()), json!({"kind": "command"}))
            }
            "item/fileChange/requestApproval" => {
                let changes = p["itemId"].as_str().and_then(|i| self.edits.get(i)).cloned().unwrap_or(json!([]));
                let summary = match p["grantRoot"].as_str() {
                    Some(root) => format!("Anything in {}", super::short_str(root)),
                    None => paths(&changes),
                };
                ask("Edit", reason, summary, json!({"changes": changes}), None, json!({"kind": "edit"}))
            }
            "item/permissions/requestApproval" => {
                let wanted = &p["permissions"];
                let detail = serde_json::to_string_pretty(wanted).unwrap_or_default();
                ask("More access", reason, String::new(), wanted.clone(), Some(detail), json!({"kind": "access", "permissions": wanted}))
            }
            "mcpServer/elicitation/request" => {
                let server = p["serverName"].as_str().unwrap_or("MCP");
                let message = p["message"].as_str();
                if p["_meta"]["codex_approval_kind"] == "mcp_tool_call" {
                    let name = format!("{server}: {}", p["_meta"]["tool_name"].as_str().unwrap_or("tool"));
                    let args = &p["_meta"]["tool_params"];
                    let detail = args.as_object().filter(|o| !o.is_empty()).and_then(|o| serde_json::to_string_pretty(o).ok());
                    return ask(&name, p["_meta"]["tool_description"].as_str(), brief(args), args.clone(), detail, json!({"kind": "tool"}));
                }
                // A yes or no; anything to fill in or open needs Codex's own window.
                if p["mode"] == "form" && p["requestedSchema"]["properties"].as_object().is_none_or(|o| o.is_empty()) {
                    return ask(server, message, String::new(), json!({}), None, json!({"kind": "tool"}));
                }
                self.lines.push(json!({"id": id, "result": {"action": "decline", "content": null, "_meta": null}}).to_string());
                vec![note(format!("{server} asked for something Glass can’t show, so it was turned down: {}", message.unwrap_or("no details")))]
            }
            "item/tool/requestUserInput" => {
                let questions = &p["questions"];
                // An answer is kept with the chat, so not for a password.
                if questions.as_array().into_iter().flatten().any(|q| q["isSecret"] == true) {
                    self.lines.push(json!({"id": id, "result": {"answers": {}}}).to_string());
                    return vec![note("Codex asked for something secret, which Glass doesn’t pass on. Give it to Codex on the computer.".into())];
                }
                ask("AskUserQuestion", None, String::new(), json!({"questions": questions}), None, json!({"kind": "questions", "questions": questions}))
            }
            _ => {
                self.lines.push(json!({"id": id, "error": {"code": -32601, "message": "Not supported in Glass"}}).to_string());
                Vec::new()
            }
        }
    }
}

fn initialize() -> Value {
    json!({"clientInfo": {"name": "glass", "title": "Glass", "version": env!("CARGO_PKG_VERSION")}, "capabilities": null})
}

fn input(texts: &[String]) -> Value {
    texts.iter().map(|t| json!({"type": "text", "text": t, "text_elements": []})).collect()
}

fn note(text: String) -> Out {
    Out::Event(json!({"kind": "note", "text": text}))
}

/// The words in an error: the service's own come as JSON.
fn plain_error(e: &str) -> String {
    let json = serde_json::from_str::<Value>(e).unwrap_or_default();
    json["error"]["message"].as_str().unwrap_or(e).to_owned()
}

fn failed(why: &str) -> Out {
    Out::Done(json!({"kind": "result", "ok": false, "error": plain_error(why), "ms": null}))
}

fn interrupted() -> Out {
    failed("Interrupted")
}

fn first_line(s: &str) -> String {
    let line = s.lines().next().unwrap_or_default();
    if line.chars().count() > 200 { format!("{}…", line.chars().take(200).collect::<String>()) } else { line.into() }
}

/// `/bin/zsh -lc 'ls -la'` is `ls -la`; anything less plain stays as it is, since this is
/// what's shown for approval.
fn unwrap_shell(command: &str) -> String {
    let inner = || {
        let (shell, rest) = command.split_once(" -lc ")?;
        if !matches!(shell.rsplit('/').next()?, "zsh" | "bash" | "sh") || shell.contains(char::is_whitespace) {
            return None;
        }
        let inner = rest.strip_prefix('\'')?.strip_suffix('\'')?;
        (!inner.contains('\'')).then(|| inner.to_owned())
    };
    inner().unwrap_or_else(|| command.into())
}

/// A tool's arguments on a line: `x: 1, y: 2`.
fn brief(args: &Value) -> String {
    let parts = args.as_object().into_iter().flatten().map(|(k, v)| match v {
        Value::String(s) => format!("{k}: {s}"),
        v => format!("{k}: {v}"),
    });
    first_line(&parts.collect::<Vec<_>>().join(", "))
}

fn paths(changes: &Value) -> String {
    let mut all = changes.as_array().into_iter().flatten().filter_map(|c| c["path"].as_str());
    let first = all.next().map(super::short_str).unwrap_or_default();
    match all.count() {
        0 => first,
        n => format!("{first} and {n} more"),
    }
}

/// The row for an item that's a tool: its name, a line about it, and its input.
fn tool(item: &Value) -> Option<(String, String, Value)> {
    let s = |k: &str| item[k].as_str().unwrap_or_default();
    Some(match item["type"].as_str()? {
        "commandExecution" => {
            let command = unwrap_shell(s("command"));
            ("Shell".into(), first_line(&command), json!({"command": command}))
        }
        "fileChange" => ("Edit".into(), paths(&item["changes"]), json!({"changes": item["changes"]})),
        "mcpToolCall" => (format!("{}: {}", s("server"), s("tool")), brief(&item["arguments"]), item["arguments"].clone()),
        "webSearch" => {
            let what = [&item["query"], &item["action"]["url"]].into_iter().filter_map(Value::as_str).find(|q| !q.is_empty());
            ("Web search".into(), first_line(what.unwrap_or_default()), json!({}))
        }
        "collabAgentToolCall" => ("Subagent".into(), first_line(item["prompt"].as_str().unwrap_or(s("tool"))), json!({})),
        "imageView" => ("View image".into(), super::short_str(s("path")), json!({})),
        "imageGeneration" => ("Generate image".into(), first_line(s("revisedPrompt")), json!({})),
        _ => return None,
    })
}

/// How a tool went: whether it failed, and what it gave back.
fn outcome(item: &Value) -> (bool, String) {
    let status = item["status"].as_str().unwrap_or("completed");
    if status == "declined" {
        return (true, "Not done: it wasn’t allowed.".into());
    }
    let text = match item["type"].as_str() {
        Some("commandExecution") => clip(item["aggregatedOutput"].as_str().unwrap_or_default()),
        Some("mcpToolCall") => match item["error"]["message"].as_str() {
            Some(e) => clip(e),
            None => result_text(&item["result"]["content"]),
        },
        Some("fileChange") if status == "completed" => "Saved".into(),
        _ => String::new(),
    };
    let code = item["exitCode"].as_i64().filter(|c| *c != 0);
    let text = match code {
        Some(c) if text.is_empty() => format!("Exit code {c}"),
        _ => text,
    };
    (status == "failed" || code.is_some(), text)
}

/// How much of each limit is used, from `account/rateLimits/read` (none with an API key).
fn limits(r: &Value) -> Vec<Limit> {
    ["primary", "secondary"]
        .iter()
        .filter_map(|k| {
            let w = &r["rateLimits"][*k];
            let name = match w["windowDurationMins"].as_u64() {
                Some(10080) => "Weekly".into(),
                Some(m) if m >= 1440 => format!("{}-day", m / 1440),
                Some(m) if m >= 60 => format!("{}-hour", m / 60),
                Some(m) => format!("{m}-minute"),
                None => "Limit".into(),
            };
            Some(Limit { name, used: w["usedPercent"].as_f64()?, resets: None })
        })
        .collect()
}

/// A ChatGPT plan's name for people.
fn plan(account: &Value) -> Option<String> {
    let plan = match account["type"].as_str()? {
        "apiKey" => return Some("API key".into()),
        "amazonBedrock" => return Some("Amazon Bedrock".into()),
        "chatgpt" => account["planType"].as_str().unwrap_or_default(),
        _ => return None,
    };
    let name = match plan {
        "free" => " Free",
        "go" => " Go",
        "plus" => " Plus",
        p if p.starts_with("pro") => " Pro",
        p if p.starts_with("team") => " Team",
        p if p.contains("business") => " Business",
        p if p.starts_with("ent") => " Enterprise",
        p if p.starts_with("edu") => " Edu",
        _ => "",
    };
    Some(format!("ChatGPT{name}"))
}

/// Is `codex` installed, and whose subscription would it use? Starts it just long enough
/// to answer (no model call).
pub(super) async fn probe() -> Provider {
    let mut p = Provider { id: "codex", name: "Codex", ..Default::default() };
    let Some(exe) = executable() else {
        p.error = Some("Codex isn't installed on this computer.".into());
        return p;
    };
    p.installed = true;
    let mut child = match command(&exe, &crate::home()).stderr(Stdio::null()).spawn() {
        Ok(c) => c,
        Err(e) => {
            p.error = Some(format!("Couldn't start {}: {e}", exe.display()));
            return p;
        }
    };
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return p;
    };
    let mut got: HashMap<String, Value> = HashMap::new();
    let ask = async {
        let say = [
            json!({"method": "initialize", "id": "initialize", "params": initialize()}),
            json!({"method": "initialized"}),
            json!({"method": "account/read", "id": "account", "params": {}}),
            json!({"method": "model/list", "id": "models", "params": {}}),
            json!({"method": "config/read", "id": "config", "params": {}}),
            json!({"method": "account/rateLimits/read", "id": "limits", "params": null}),
        ];
        for m in &say {
            stdin.write_all(format!("{m}\n").as_bytes()).await.ok()?;
        }
        let mut lines = BufReader::new(stdout).lines();
        while got.len() < 5 {
            let line = lines.next_line().await.ok()??;
            let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
            if let (Some(id), None) = (m["id"].as_str(), m.get("method")) {
                got.insert(id.into(), m);
            }
        }
        Some(())
    };
    let done = tokio::time::timeout(PROBE_TIMEOUT, ask).await;
    let _ = child.start_kill();
    let _ = child.wait().await;
    // The rest is a nicety; whose account it is, isn't.
    if !got.contains_key("account") {
        p.error = Some(match done {
            Err(_) => "Codex took too long to answer.".into(),
            _ => "Codex stopped before saying who it's signed in as. It may need an update.".into(),
        });
        return p;
    }
    read_probe(&mut p, &got);
    p
}

/// Fills in the account, version, models and limits from the answers.
fn read_probe(p: &mut Provider, got: &HashMap<String, Value>) {
    let result = |k: &str| got.get(k).map(|m| m["result"].clone()).unwrap_or_default();
    // "glass/0.179.0 (Mac OS …) …"
    p.version = result("initialize")["userAgent"]
        .as_str()
        .and_then(|a| a.split_once('/')?.1.split_whitespace().next())
        .map(str::to_owned);
    let who = result("account");
    if let Some(e) = got["account"]["error"]["message"].as_str() {
        p.error = Some(e.into());
        return;
    }
    p.account = who["account"]["email"].as_str().map(str::to_owned);
    p.plan = plan(&who["account"]);
    p.signed_in = who["account"].is_object() || who["requiresOpenaiAuth"] == false;
    if !p.signed_in {
        p.error = Some("Codex isn't signed in here. Run `codex login` in the Terminal, or sign in to the ChatGPT app.".into());
    }
    p.models = result("models")["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["hidden"] != true)
        .filter_map(|m| {
            let value = m["model"].as_str()?.to_owned();
            Some(Model { name: m["displayName"].as_str().unwrap_or(&value).into(), value, description: m["description"].as_str().map(str::to_owned) })
        })
        .collect();
    // First the one a chat gets when you don't choose: from Codex's settings, or its own default.
    let default = result("config")["config"]["model"].as_str().map(str::to_owned).or_else(|| {
        result("models")["data"].as_array()?.iter().find(|m| m["isDefault"] == true)?["model"].as_str().map(str::to_owned)
    });
    if let Some(d) = default {
        let mut first = match p.models.iter().position(|m| m.value == d) {
            Some(i) => p.models.remove(i),
            None => Model { value: d.clone(), name: d, description: None },
        };
        first.name.push_str(" (default)");
        p.models.insert(0, first);
    }
    p.limits = limits(&result("limits"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(s: &mut Session) -> Vec<Value> {
        s.take_lines().iter().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
    fn answer(s: &mut Session, id: &Value, result: Value) -> Vec<Out> {
        s.read(&json!({"id": id, "result": result}).to_string())
    }
    fn tell(s: &mut Session, method: &str, params: Value) -> Vec<Out> {
        s.read(&json!({"method": method, "params": params}).to_string())
    }
    fn session(mode: &str) -> Session {
        Session::new(Path::new("/x"), mode, None, None, Some("/glass".into()))
    }
    /// A session whose thread is open, after its first message.
    fn open(mode: &str) -> Session {
        let mut s = session(mode);
        s.say("hi");
        let id = sent(&mut s)[0]["id"].clone();
        answer(&mut s, &id, json!({}));
        let start = sent(&mut s).pop().unwrap();
        assert_eq!(start["method"], "thread/start");
        answer(&mut s, &start["id"], json!({"thread": {"id": "t"}, "model": "gpt", "sandbox": {"type": "workspaceWrite", "writableRoots": ["/kept"]}}));
        s
    }
    /// And its first turn under way.
    fn working(mode: &str) -> Session {
        let mut s = open(mode);
        let turn = sent(&mut s).pop().unwrap();
        assert_eq!(turn["method"], "turn/start");
        answer(&mut s, &turn["id"], json!({"turn": {"id": "u"}}));
        s
    }

    #[test]
    fn opens_a_thread_and_waits_for_glass() {
        let mut s = session("default");
        s.say("hi");
        let first = sent(&mut s);
        assert_eq!(first.len(), 1, "nothing before it has answered");
        answer(&mut s, &first[0]["id"], json!({}));
        let next = sent(&mut s);
        assert_eq!(next[0]["method"], "initialized");
        let p = &next[1]["params"];
        assert_eq!((p["approvalPolicy"].as_str(), p["sandbox"].as_str()), (Some("untrusted"), Some("workspace-write")));
        assert_eq!(p["config"]["mcp_servers.glass"], json!({"command": "/glass", "args": ["mcp"]}));
        assert!(p.get("model").is_none(), "Codex's own default");
        assert!(answer(&mut s, &next[1]["id"], json!({"thread": {"id": "t"}, "model": "gpt"})).is_empty());
        assert_eq!(sent(&mut s)[0]["params"]["input"][0]["text"], "hi");
        let outs = tell(&mut s, "mcpServer/startupStatus/updated", json!({"threadId": "t", "name": "glass", "status": "ready"}));
        assert_eq!(outs, vec![Out::Init { session: "t".into(), model: Some("gpt".into()), glass: Some("connected".into()) }]);
    }

    #[test]
    fn picks_a_thread_up_again() {
        let mut s = Session::new(Path::new("/x"), "plan", Some("gpt-small"), Some("old"), None);
        let id = sent(&mut s)[0]["id"].clone();
        answer(&mut s, &id, json!({}));
        let r = sent(&mut s).pop().unwrap();
        assert_eq!((r["method"].as_str(), r["params"]["threadId"].as_str()), (Some("thread/resume"), Some("old")));
        assert_eq!((r["params"]["approvalPolicy"].as_str(), r["params"]["sandbox"].as_str()), (Some("never"), Some("read-only")));
        assert_eq!(r["params"]["model"], "gpt-small");
        let outs = s.read(&json!({"id": r["id"], "error": {"message": "no rollout found"}}).to_string());
        assert!(matches!(&outs[..], [Out::Done(e)] if e["ok"] == false && e["error"] == "no rollout found"));
        // Another message tries again.
        s.say("hello?");
        assert_eq!(sent(&mut s)[0]["method"], "thread/resume");
    }

    #[test]
    fn a_message_mid_turn_steers_it() {
        let mut s = working("default");
        s.say("also this");
        let steer = sent(&mut s).pop().unwrap();
        assert_eq!((steer["method"].as_str(), steer["params"]["expectedTurnId"].as_str()), (Some("turn/steer"), Some("u")));
        // It had just ended: the message starts a turn instead.
        let outs = tell(&mut s, "turn/completed", json!({"threadId": "t", "turn": {"id": "u", "status": "completed", "durationMs": 5}}));
        assert!(matches!(&outs[..], [Out::Init { .. }, Out::Done(e)] if e["ok"] == true && e["ms"] == 5));
        assert_eq!(sent(&mut s)[0]["method"], "account/rateLimits/read");
        let outs = s.read(&json!({"id": steer["id"], "error": {"message": "no active turn to steer"}}).to_string());
        assert_eq!(outs, vec![Out::Busy]);
        let again = sent(&mut s).pop().unwrap();
        assert_eq!((again["method"].as_str(), again["params"]["input"][0]["text"].as_str()), (Some("turn/start"), Some("also this")));
    }

    #[test]
    fn stops_even_before_the_turn_has_an_id() {
        let mut s = open("default");
        let turn = sent(&mut s).pop().unwrap();
        s.interrupt();
        assert!(sent(&mut s).is_empty());
        answer(&mut s, &turn["id"], json!({"turn": {"id": "u"}}));
        let stop = sent(&mut s).pop().unwrap();
        assert_eq!((stop["method"].as_str(), stop["params"]["turnId"].as_str()), (Some("turn/interrupt"), Some("u")));
        // Or before there's a thread: it never starts.
        let mut s = session("default");
        s.say("hi");
        s.interrupt();
        let id = sent(&mut s)[0]["id"].clone();
        answer(&mut s, &id, json!({}));
        let start = sent(&mut s).pop().unwrap();
        let outs = answer(&mut s, &start["id"], json!({"thread": {"id": "t"}, "model": "gpt"}));
        assert!(matches!(outs.last(), Some(Out::Done(e)) if e["error"] == "Interrupted"));
        assert!(sent(&mut s).is_empty());
    }

    #[test]
    fn new_permissions_go_with_the_next_turn() {
        let mut s = working("default");
        s.configure(Some("plan"), None);
        assert!(sent(&mut s).is_empty());
        tell(&mut s, "turn/completed", json!({"threadId": "t", "turn": {"status": "completed"}}));
        s.say("next");
        let p = sent(&mut s).pop().unwrap()["params"].clone();
        assert_eq!((p["approvalPolicy"].as_str(), p["sandboxPolicy"]["type"].as_str()), (Some("never"), Some("readOnly")));
        // Back again, with the person's own extra folders.
        tell(&mut s, "turn/completed", json!({"threadId": "t", "turn": {"status": "completed"}}));
        s.configure(Some("acceptEdits"), Some("gpt-small"));
        s.say("next");
        let p = sent(&mut s).pop().unwrap()["params"].clone();
        assert_eq!((p["approvalPolicy"].as_str(), p["model"].as_str()), (Some("on-request"), Some("gpt-small")));
        assert_eq!(p["sandboxPolicy"]["writableRoots"], json!(["/kept"]));
    }

    #[test]
    fn asks_and_answers() {
        let mut s = working("default");
        let ask = json!({"method": "item/commandExecution/requestApproval", "id": 0, "params": {"threadId": "t", "itemId": "c", "command": "/bin/zsh -lc 'touch a'"}});
        let outs = s.read(&ask.to_string());
        let [Out::Ask { request, event, input }] = &outs[..] else { panic!("{outs:?}") };
        assert_eq!((request.as_str(), event["detail"].as_str()), ("0", Some("touch a")));
        s.answer(input, true, None, None);
        assert_eq!(sent(&mut s), vec![json!({"id": 0, "result": {"decision": "accept"}})]);
        // A no with a reason: the reason goes first, so it's there when Codex carries on.
        s.answer(input, false, None, Some("use b"));
        let lines = sent(&mut s);
        assert_eq!(lines[0]["params"]["input"][0]["text"], "The user said no: use b");
        assert_eq!(lines[1], json!({"id": 0, "result": {"decision": "decline"}}));
        assert_eq!(tell(&mut s, "serverRequest/resolved", json!({"threadId": "t", "requestId": 0})), vec![Out::Cancel("0".into())]);
    }

    #[test]
    fn an_edit_shows_what_it_changes() {
        let mut s = working("default");
        let changes = json!([{"path": "/etc/a", "kind": {"type": "add"}, "diff": "x"}, {"path": "/etc/b", "kind": {"type": "add"}, "diff": "y"}]);
        // A subagent's: no row for it, but its question still says what it's about.
        assert!(tell(&mut s, "item/started", json!({"threadId": "sub", "item": {"type": "fileChange", "id": "e", "changes": changes}})).is_empty());
        let outs = s.read(&json!({"method": "item/fileChange/requestApproval", "id": 1, "params": {"threadId": "sub", "itemId": "e"}}).to_string());
        let [Out::Ask { event, .. }] = &outs[..] else { panic!("{outs:?}") };
        assert_eq!(event["summary"], "/etc/a and 1 more");
        assert_eq!(event["input"]["changes"], changes);
    }

    #[test]
    fn tools_questions_and_access() {
        let mut s = working("default");
        let mut ask = |method: &str, params: Value| {
            let outs = s.read(&json!({"method": method, "id": "q", "params": params}).to_string());
            let input = outs.iter().find_map(|o| if let Out::Ask { input, .. } = o { Some(input.clone()) } else { None });
            (outs, input, s.take_lines())
        };
        let tool = json!({"serverName": "glass", "mode": "form", "requestedSchema": {"properties": {}}, "_meta": {"codex_approval_kind": "mcp_tool_call", "tool_name": "click", "tool_params": {"x": 1, "y": 2}}});
        let (outs, tool, _) = ask("mcpServer/elicitation/request", tool);
        assert!(matches!(&outs[..], [Out::Ask { event, .. }] if event["name"] == "glass: click" && event["summary"] == "x: 1, y: 2"));
        // A form can't be shown, so it's turned down, and says so.
        let (outs, none, lines) = ask("mcpServer/elicitation/request", json!({"serverName": "s", "mode": "form", "message": "Your name?", "requestedSchema": {"properties": {"name": {}}}}));
        assert!(none.is_none() && matches!(&outs[..], [Out::Event(e)] if e["kind"] == "note"));
        assert!(lines[0].contains("decline"));
        let (_, access, _) = ask("item/permissions/requestApproval", json!({"permissions": {"network": {"enabled": true}, "fileSystem": null}}));
        let (_, question, _) = ask("item/tool/requestUserInput", json!({"questions": [{"id": "q1", "question": "Which?", "options": [{"label": "A"}]}]}));
        let (_, secret, lines) = ask("item/tool/requestUserInput", json!({"questions": [{"id": "q1", "question": "Password?", "isSecret": true}]}));
        assert!(secret.is_none() && lines[0].contains(r#""answers":{}"#));
        let (_, _, lines) = ask("item/tool/call", json!({}));
        assert!(lines[0].contains("error"));
        let mut reply = |asked: &Option<Value>, allow: bool, answers: Option<Value>| {
            s.answer(asked.as_ref().unwrap(), allow, answers.as_ref(), None);
            sent(&mut s).pop().unwrap()["result"].clone()
        };
        assert_eq!(reply(&tool, true, None), json!({"action": "accept", "content": {}, "_meta": null}));
        assert_eq!(reply(&tool, false, None)["action"], "decline");
        assert_eq!(reply(&access, true, None), json!({"permissions": {"network": {"enabled": true}}, "scope": "turn"}));
        assert_eq!(reply(&access, false, None)["permissions"], json!({}));
        assert_eq!(reply(&question, true, Some(json!({"Which?": "A"})))["answers"], json!({"q1": {"answers": ["A"]}}));
        assert_eq!(reply(&question, false, None)["answers"], json!({}));
    }

    #[test]
    fn shows_what_it_ran() {
        let mut s = working("default");
        let mut item = json!({"type": "commandExecution", "id": "c", "command": "/bin/zsh -lc 'false'", "status": "inProgress"});
        let outs = tell(&mut s, "item/started", json!({"threadId": "t", "item": item}));
        assert!(matches!(&outs[..], [Out::Init { .. }, Out::Event(e)] if e["name"] == "Shell" && e["summary"] == "false"));
        item["status"] = json!("failed");
        item["exitCode"] = json!(1);
        let outs = tell(&mut s, "item/completed", json!({"threadId": "t", "item": item}));
        assert_eq!(outs, vec![Out::Event(json!({"kind": "toolResult", "tool": "c", "error": true, "text": "Exit code 1"}))]);
        assert!(tell(&mut s, "item/completed", json!({"threadId": "t", "item": {"type": "reasoning", "id": "r"}})).is_empty());
    }

    #[test]
    fn an_error_is_its_words() {
        let mut s = working("default");
        let turn = json!({"status": "failed", "error": {"message": r#"{"type":"error","error":{"message":"No such model."}}"#}});
        let outs = tell(&mut s, "turn/completed", json!({"threadId": "t", "turn": turn}));
        assert!(matches!(outs.last(), Some(Out::Done(e)) if e["error"] == "No such model."));
        assert_eq!(plain_error("usage limit reached"), "usage limit reached");
    }

    #[test]
    fn a_command_is_only_shortened_when_thats_exact() {
        assert_eq!(unwrap_shell("/bin/zsh -lc 'ls -la'"), "ls -la");
        for odd in ["/bin/zsh -lc \"it's\"", "/bin/zsh -lc 'a' ; rm 'b'", "/tmp/evil -lc 'ls'", "/a b/sh -lc 'ls'"] {
            assert_eq!(unwrap_shell(odd), odd);
        }
    }

    #[test]
    fn signed_in_or_not() {
        let got = |account: Value| {
            HashMap::from([
                ("initialize".to_owned(), json!({"result": {"userAgent": "glass/0.179.0 (Mac OS 26) x"}})),
                ("account".to_owned(), json!({"result": account})),
                ("models".to_owned(), json!({"result": {"data": [{"model": "a", "displayName": "A", "isDefault": true}, {"model": "b", "displayName": "B"}, {"model": "h", "hidden": true}]}})),
                ("config".to_owned(), json!({"result": {"config": {"model": "b"}}})),
                ("limits".to_owned(), json!({"result": {"rateLimits": {"primary": {"usedPercent": 3, "windowDurationMins": 300}, "secondary": {"usedPercent": 26, "windowDurationMins": 10080}}}})),
            ])
        };
        let mut p = Provider::default();
        read_probe(&mut p, &got(json!({"account": {"type": "chatgpt", "email": "a@b.c", "planType": "plus"}, "requiresOpenaiAuth": true})));
        assert!(p.signed_in);
        assert_eq!((p.version.as_deref(), p.plan.as_deref()), (Some("0.179.0"), Some("ChatGPT Plus")));
        assert_eq!(p.models.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["B (default)", "A"]);
        assert_eq!(p.limits.iter().map(|l| (l.name.as_str(), l.used)).collect::<Vec<_>>(), [("5-hour", 3.0), ("Weekly", 26.0)]);
        let mut p = Provider::default();
        read_probe(&mut p, &got(json!({"account": null, "requiresOpenaiAuth": true})));
        assert!(!p.signed_in && p.error.is_some());
        let mut p = Provider::default();
        read_probe(&mut p, &got(json!({"account": null, "requiresOpenaiAuth": false})));
        assert!(p.signed_in, "a provider of its own");
    }
}
