//! Chats with Claude Code or Codex on the other computer (owner only), as the web viewer's
//! panel (`web/chats.js`). A chat belongs to that computer: it goes on when this viewer
//! leaves, and its questions come here as cards.

use std::collections::HashMap;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent as FieldEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde_json::{Value, json};

use super::ui::{self, I};
use crate::viewer::prefs::{self, ChatPrefs};

/// What the window around it does for the panel.
pub enum Ask {
    Close,
    Terminal,
    Toast(String),
}
impl EventEmitter<Ask> for ChatsView {}

/// (mode, what it means, its short name in a chat)
type Mode = (&'static str, &'static str, &'static str);
const CLAUDE_MODES: [Mode; 5] = [
    ("default", "Ask before acting", "Ask"),
    ("auto", "Auto (asks only when risky)", "Auto"),
    ("acceptEdits", "Accept edits, ask for the rest", "Accept edits"),
    ("plan", "Plan only", "Plan"),
    ("bypassPermissions", "Full access (never asks)", "Full access"),
];
/// The same choices, in what they mean to Codex.
const CODEX_MODES: [Mode; 5] = [
    ("default", "Ask before acting", "Ask"),
    ("auto", "Auto (Codex reviews risky steps itself)", "Auto"),
    ("acceptEdits", "Work in the folder, ask for the rest", "Work in folder"),
    ("plan", "Read only (changes nothing)", "Read only"),
    ("bypassPermissions", "Full access (never asks)", "Full access"),
];

struct Agent {
    short: &'static str,
    name: &'static str,
    sign_in: &'static str,
    modes: &'static [Mode],
}
const CLAUDE: Agent = Agent { short: "Claude", name: "Claude Code", sign_in: "claude auth login", modes: &CLAUDE_MODES };
const CODEX: Agent = Agent { short: "Codex", name: "Codex", sign_in: "codex login", modes: &CODEX_MODES };

fn agent(id: &str) -> &'static Agent {
    if id == "codex" { &CODEX } else { &CLAUDE }
}

fn mode_label(agent: &Agent, mode: &str) -> String {
    agent.modes.iter().find(|m| m.0 == mode).map_or(mode, |m| m.1).to_string()
}

/// How much of a turn shows. Questions and errors always do.
const STEPS: [(&str, &str); 3] = [("all", "All steps"), ("errors", "Errors only"), ("replies", "Replies only")];

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

fn duration(ms: u64) -> String {
    let s = (ms + 500) / 1000;
    if s < 60 { format!("{s}s") } else { format!("{}m {}s", s / 60, s % 60) }
}

/// A line of an open chat.
#[derive(Debug, PartialEq)]
enum Row {
    User(String),
    /// `last`: its final reply of the turn, the one "Replies only" keeps.
    Agent { text: String, last: bool },
    Tool { id: String, name: String, summary: String, running: bool, result: Option<(String, bool)>, open: bool },
    Ask { event: Value, verdict: Option<&'static str> },
    Note { text: String, bad: bool },
}

/// An open chat, built from its events.
#[derive(Default)]
struct Log {
    rows: Vec<Row>,
    /// The reply being written, as it streams.
    live: String,
    /// What it's doing now, for the status line.
    step: String,
    /// The last kept event shown.
    n: u64,
}

impl Log {
    /// Shows an event, unless it was already (one that came with the history too).
    fn event(&mut self, e: &Value) {
        if let Some(n) = e["n"].as_u64() {
            if n <= self.n {
                return;
            }
            self.n = n;
        }
        let text = || str_of(e, "text").to_string();
        match str_of(e, "kind") {
            "user" => self.rows.push(Row::User(text())),
            "delta" => self.live.push_str(str_of(e, "text")),
            "text" => {
                self.live.clear();
                self.rows.push(Row::Agent { text: text(), last: false });
            }
            "tool" => {
                self.live.clear();
                let (name, summary) = (str_of(e, "name").to_string(), str_of(e, "summary").to_string());
                self.step = format!("{name} {summary}").trim().to_string();
                self.rows.push(Row::Tool { id: str_of(e, "tool").to_string(), name, summary, running: true, result: None, open: false });
            }
            "toolResult" => {
                let tool = str_of(e, "tool");
                let found = self.rows.iter_mut().rev().find_map(|r| match r {
                    Row::Tool { id, running, result, .. } if !tool.is_empty() && id == tool => Some((running, result)),
                    _ => None,
                });
                if let Some((running, result)) = found {
                    *running = false;
                    let said = if str_of(e, "text").is_empty() { "(no output)".to_string() } else { text() };
                    *result = Some((said, e["error"].as_bool().unwrap_or(false)));
                }
            }
            "ask" => self.rows.push(Row::Ask { event: e.clone(), verdict: None }),
            "answered" => {
                for r in &mut self.rows {
                    if let Row::Ask { event, verdict } = r
                        && event["request"] == e["request"]
                    {
                        *verdict = Some(if e["cancelled"] == true { "Withdrawn" } else if e["allow"] == true { "Allowed" } else { "Denied" });
                    }
                }
            }
            "result" => {
                self.live.clear();
                self.step.clear();
                for r in &mut self.rows {
                    if let Row::Tool { running, .. } = r {
                        *running = false;
                    }
                }
                if let Some(Row::Agent { last, .. }) = self.rows.iter_mut().rev().find(|r| matches!(r, Row::User(_) | Row::Agent { .. })) {
                    *last = true;
                }
                let ok = e["ok"].as_bool().unwrap_or(false);
                let mut said = if ok { "Done".to_string() } else { format!("Stopped: {}", e["error"].as_str().unwrap_or("error")) };
                if let Some(ms) = e["ms"].as_u64() {
                    said += &format!(" · {}", duration(ms));
                }
                self.note(said, !ok);
            }
            "note" => self.note(text(), false),
            "error" => {
                self.live.clear();
                self.note(text(), true);
            }
            _ => {}
        }
    }

    fn note(&mut self, text: String, bad: bool) {
        self.rows.push(Row::Note { text, bad });
    }
}

/// Whether a row shows with that much of a turn wanted.
fn shows(row: &Row, steps: &str) -> bool {
    match (steps, row) {
        ("errors", Row::Tool { running, result, .. }) => *running || matches!(result, Some((_, true))),
        ("replies", Row::Tool { result, .. }) => matches!(result, Some((_, true))),
        ("replies", Row::Note { bad, .. }) => *bad,
        ("replies", Row::Agent { last, .. }) => *last,
        _ => true,
    }
}

/// What an agent wants to do, in full: (a heading, the text, whether it's added, taken away or neither).
fn describe(e: &Value) -> Vec<(String, String, Option<bool>)> {
    let i = &e["input"];
    let summary = str_of(e, "summary").to_string();
    if let Some(changes) = i["changes"].as_array() {
        if changes.is_empty() {
            return vec![(summary, String::new(), None)];
        }
        return changes
            .iter()
            .map(|c| {
                let (word, added) = match c["kind"]["type"].as_str() {
                    Some("add") => ("New: ", Some(true)),
                    Some("delete") => ("Delete: ", Some(false)),
                    _ => ("", None),
                };
                (format!("{word}{}", str_of(c, "path")), str_of(c, "diff").to_string(), added)
            })
            .collect();
    }
    if let Some(detail) = e["detail"].as_str().filter(|d| !d.is_empty()) {
        return vec![(String::new(), detail.to_string(), None)];
    }
    match str_of(e, "name") {
        "Bash" if i["command"].is_string() => vec![(String::new(), str_of(i, "command").to_string(), None)],
        "Edit" | "MultiEdit" if i["file_path"].is_string() => {
            let one = [i.clone()];
            let mut out = vec![(summary, String::new(), None)];
            for ed in i["edits"].as_array().map_or(&one[..], |e| e).iter().take(5) {
                for (key, added) in [("old_string", false), ("new_string", true)] {
                    if let Some(s) = ed[key].as_str().filter(|s| added || !s.is_empty()) {
                        out.push((String::new(), s.to_string(), Some(added)));
                    }
                }
            }
            out
        }
        "Write" if i["file_path"].is_string() => vec![(summary, str_of(i, "content").to_string(), Some(true))],
        "ExitPlanMode" if i["plan"].is_string() => vec![(String::new(), str_of(i, "plan").to_string(), None)],
        _ if !summary.is_empty() => vec![(summary, String::new(), None)],
        _ => Vec::new(),
    }
}

fn ready(p: &Value) -> bool {
    p["installed"] == true && p["signedIn"] == true
}

pub struct ChatsView {
    send: Box<dyn Fn(Value)>,
    /// The computer it's on, for what's remembered.
    dns: String,
    prefs: ChatPrefs,
    /// The panel is on screen.
    shown: bool,
    providers: Option<Vec<Value>>,
    checking: bool,
    chats: Vec<Value>,
    current: Option<u64>,
    settings: bool,
    log: Log,
    /// Events that came while its history was on its way.
    waiting: Option<Vec<Value>>,
    req: u32,
    /// The start asked for here, to open once it's started.
    started: Option<u32>,
    /// The chat that was open here, to open again once the list comes.
    reopen: Option<(u64, String)>,
    input: Entity<TextareaState>,
    /// What its field says when empty.
    hint: String,
    cwd: Entity<InputState>,
    /// Answers being written: a question's own words, or what to do instead.
    fields: HashMap<String, Entity<InputState>>,
    picks: HashMap<String, String>,
    scroll: ScrollHandle,
    _subs: Vec<Subscription>,
}

/// Where a question's answer is kept while it's written.
fn key(request: &str, question: &str) -> String {
    format!("{request}\n{question}")
}

impl ChatsView {
    pub fn new(send: impl Fn(Value) + 'static, dns: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prefs = prefs::load(&dns).chats.unwrap_or_default();
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 7).submit_on_enter(true).placeholder("What should it do?"));
        let folder = prefs.cwd.clone().unwrap_or_default();
        let cwd = cx.new(|cx| InputState::new(window, cx).placeholder("~ (home)").default_value(folder));
        let subs = vec![
            cx.subscribe_in(&input, window, |this, _, ev: &FieldEvent, window, cx| {
                if let FieldEvent::PressEnter { shift: false, .. } = ev {
                    this.submit(window, cx);
                }
            }),
            cx.subscribe(&cwd, |this, cwd, ev: &FieldEvent, cx| {
                if let FieldEvent::Change = ev {
                    let folder = cwd.read(cx).value().trim().to_string();
                    this.remember(|p| p.cwd = (!folder.is_empty()).then_some(folder));
                }
            }),
        ];
        Self {
            send: Box::new(send),
            dns,
            prefs,
            shown: false,
            providers: None,
            checking: false,
            chats: Vec::new(),
            current: None,
            settings: false,
            log: Log::default(),
            waiting: None,
            req: 0,
            started: None,
            reopen: None,
            input,
            hint: String::new(),
            cwd,
            fields: HashMap::new(),
            picks: HashMap::new(),
            scroll: ScrollHandle::new(),
            _subs: subs,
        }
    }

    fn send(&self, mut msg: Value) {
        msg["t"] = "chats".into();
        (self.send)(msg);
    }

    fn remember(&mut self, f: impl FnOnce(&mut ChatPrefs)) {
        let before = self.prefs.clone();
        f(&mut self.prefs);
        if self.prefs != before {
            let kept = self.prefs.clone();
            prefs::update(&self.dns, |p| p.chats = Some(kept));
        }
    }

    /// The panel was open here last time.
    pub fn was_open(&self) -> bool {
        self.prefs.open
    }

    /// A question is waiting for an answer.
    pub fn asking(&self) -> bool {
        self.chats.iter().any(|c| c["state"] == "asking")
    }

    /// What the toolbar's button is called: whichever agents are there.
    pub fn title(&self) -> &'static str {
        match self.chosen() {
            Some(p) if p["installed"] == true => {
                if self.usable().count() > 1 { "Claude and Codex" } else { agent(str_of(p, "id")).short }
            }
            _ => "Coding agent",
        }
    }

    pub fn set_shown(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = on;
        self.remember(|p| p.open = on);
        if on {
            self.input.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    /// A new session: start over. The host sends the list next.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        let title = self.current.and_then(|id| self.chat(id)).map(|c| str_of(c, "title").to_string());
        self.reopen = self.current.zip(title).or_else(|| self.prefs.chat.clone());
        self.home();
        self.chats.clear();
        self.providers = None;
        self.checking = false;
        self.check(false);
        cx.notify();
    }

    fn check(&mut self, refresh: bool) {
        if !std::mem::replace(&mut self.checking, true) {
            self.send(json!({ "op": "providers", "refresh": refresh }));
        }
    }

    fn chat(&self, id: u64) -> Option<&Value> {
        self.chats.iter().find(|c| c["id"] == id)
    }

    fn known(&self) -> impl Iterator<Item = &Value> {
        self.providers.iter().flatten().filter(|p| matches!(str_of(p, "id"), "claude" | "codex"))
    }

    fn usable(&self) -> impl Iterator<Item = &Value> {
        self.known().filter(|p| ready(p))
    }

    /// The agent a new chat goes to: the one chosen here, if it can be used, else one that can.
    fn chosen(&self) -> Option<&Value> {
        let saved = self.prefs.provider.as_deref();
        self.usable()
            .find(|p| p["id"].as_str() == saved)
            .or_else(|| self.usable().next())
            .or_else(|| self.known().find(|p| p["installed"] == true))
            .or_else(|| self.known().next())
    }

    /// Whose chat is open (or would be).
    fn agent(&self) -> &'static Agent {
        let open = self.current.and_then(|id| self.chat(id)).map(|c| str_of(c, "provider"));
        agent(open.or_else(|| self.chosen().map(|p| str_of(p, "id"))).unwrap_or_default())
    }

    fn home(&mut self) {
        self.current = None;
        self.log = Log::default();
        self.waiting = None;
        self.fields.clear();
        self.picks.clear();
    }

    fn open(&mut self, id: u64, cx: &mut Context<Self>) {
        self.home();
        self.current = Some(id);
        self.settings = false;
        self.waiting = Some(Vec::new());
        let title = self.chat(id).map(|c| str_of(c, "title").to_string()).unwrap_or_default();
        self.remember(|p| p.chat = Some((id, title)));
        self.send(json!({ "op": "history", "id": id }));
        cx.notify();
    }

    /// A permission mode or model for new chats with one agent.
    fn choice(&self, provider: &str, model: bool) -> Option<&String> {
        match (provider == "codex", model) {
            (false, false) => self.prefs.mode.as_ref(),
            (false, true) => self.prefs.model.as_ref(),
            (true, false) => self.prefs.codex_mode.as_ref(),
            (true, true) => self.prefs.codex_model.as_ref(),
        }
    }

    fn choose(&mut self, provider: &str, model: bool, value: String) {
        let codex = provider == "codex";
        self.remember(|p| {
            *match (codex, model) {
                (false, false) => &mut p.mode,
                (false, true) => &mut p.model,
                (true, false) => &mut p.codex_mode,
                (true, true) => &mut p.codex_model,
            } = Some(value)
        });
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        if let Some(id) = self.current {
            self.send(json!({ "op": "send", "id": id, "text": text }));
        } else {
            let Some(p) = self.usable().next().and(self.chosen()) else { return };
            let provider = str_of(p, "id").to_string();
            let model = self.choice(&provider, true).filter(|m| p["models"].as_array().into_iter().flatten().any(|o| o["value"] == **m)).cloned();
            let mode = self.choice(&provider, false).cloned().unwrap_or_else(|| "default".into());
            self.req += 1;
            self.started = Some(self.req);
            self.send(json!({ "op": "start", "provider": provider, "cwd": self.prefs.cwd.clone().unwrap_or_default(), "mode": mode, "model": model, "text": text, "req": self.req }));
        }
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    /// An event in the open chat, with the words for the ones that name the agent.
    fn show(&mut self, e: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let mut noted = e.clone();
        match str_of(e, "kind") {
            "init" => {
                let who = agent(str_of(e, "provider"));
                let mode = mode_label(who, str_of(e, "mode"));
                let on = if e["glass"] == "on" { "can use this computer" } else { "" };
                let bits: Vec<&str> = [who.name, str_of(e, "model"), str_of(e, "cwd"), &mode, on].into_iter().filter(|b| !b.is_empty()).collect();
                (noted["kind"], noted["text"]) = ("note".into(), bits.join(" · ").into());
                self.log.event(&noted);
                if e["glass"] == "off" {
                    self.log.note(format!("Glass’s tools didn’t start, so {} can’t see or use this computer’s screen in this chat.", who.short), true);
                }
                return;
            }
            "config" => {
                let what = match e["mode"].as_str() {
                    Some(m) => format!("Permissions: {}", mode_label(self.agent(), m)),
                    None => format!("Model: {}", str_of(e, "model")),
                };
                (noted["kind"], noted["text"]) = ("note".into(), format!("{what}{}", if e["next"] == true { ", from your next message" } else { "" }).into());
            }
            "ask" => {
                let request = str_of(e, "request");
                let mut field = |k: String, hint: &str| {
                    let hint = hint.to_string();
                    self.fields.entry(k).or_insert_with(|| cx.new(|cx| InputState::new(window, cx).placeholder(hint)));
                };
                match e["input"]["questions"].as_array().filter(|_| e["name"] == "AskUserQuestion") {
                    Some(qs) => {
                        for q in qs.iter().filter(|q| q["options"].as_array().is_none_or(|o| o.is_empty())) {
                            field(key(request, str_of(q, "question")), "Your answer");
                        }
                    }
                    None => field(key(request, ""), "Or say what to do instead"),
                }
            }
            _ => {}
        }
        self.log.event(&noted);
    }

    /// A `chats` message from the host.
    pub fn on_message(&mut self, msg: &Value, window: &mut Window, cx: &mut Context<Self>) {
        match str_of(msg, "op") {
            "providers" => {
                self.providers = msg["providers"].as_array().cloned();
                self.checking = false;
            }
            "list" => {
                self.chats = msg["chats"].as_array().cloned().unwrap_or_default();
                if let Some((id, title)) = self.reopen.take() {
                    // The same chat: numbers start over when Glass restarts.
                    if self.chat(id).is_some_and(|c| str_of(c, "title") == title) {
                        self.open(id, cx);
                    } else {
                        self.remember(|p| p.chat = None);
                    }
                }
                if self.current.is_some_and(|id| self.chat(id).is_none()) {
                    self.home();
                }
            }
            "started" => {
                if self.started.is_some() && msg["req"].as_u64() == self.started.map(u64::from) {
                    self.started = None;
                    if let Some(id) = msg["id"].as_u64() {
                        self.open(id, cx);
                    }
                }
            }
            "event" => {
                let (id, e) = (msg["id"].as_u64(), &msg["event"]);
                if e["kind"] == "ask" && (id != self.current || !self.shown || !window.is_window_active()) {
                    let c = id.and_then(|id| self.chat(id));
                    let who = agent(c.map(|c| str_of(c, "provider")).unwrap_or_default()).short;
                    let text = format!("{who} is asking: {}", c.map_or("a chat", |c| str_of(c, "title")));
                    if !window.is_window_active() {
                        crate::notify::notify("Glass", &text);
                    }
                    cx.emit(Ask::Toast(text));
                }
                if id.is_some() && id == self.current {
                    // Reading further up isn't interrupted.
                    let below = f32::from(self.scroll.max_offset().y + self.scroll.offset().y);
                    match &mut self.waiting {
                        Some(w) => w.push(e.clone()),
                        None => self.show(e, window, cx),
                    }
                    if below < 120. || e["kind"] == "user" {
                        self.scroll.scroll_to_bottom();
                    }
                }
            }
            "history" if msg["id"].as_u64() == self.current && self.current.is_some() => {
                self.log = Log::default();
                let later = self.waiting.take().unwrap_or_default();
                for e in msg["events"].as_array().into_iter().flatten().chain(&later) {
                    self.show(e, window, cx);
                }
                self.scroll.scroll_to_bottom();
            }
            "limits" => {
                let id = msg["provider"].as_str().unwrap_or("claude");
                let used = |l: &Value| l["used"].as_f64().unwrap_or(0.);
                let now = msg["limits"].as_array().cloned().unwrap_or_default();
                if let Some(p) = self.providers.iter_mut().flatten().find(|p| p["id"] == id) {
                    // Said once, as it gets close.
                    let was = p["limits"].as_array().cloned().unwrap_or_default();
                    if let Some(l) = now.iter().find(|l| used(l) >= 90. && !was.iter().any(|w| w["name"] == l["name"] && used(w) >= 90.)) {
                        cx.emit(Ask::Toast(format!("{}: {} limit {:.0}% used", agent(id).short, str_of(l, "name"), used(l))));
                    }
                    p["limits"] = now.into();
                }
            }
            "resync" => {
                if let Some(id) = self.current {
                    self.open(id, cx);
                }
                self.send(json!({ "op": "list" }));
            }
            _ => {}
        }
        self.sync_hint(window, cx);
        cx.notify();
    }

    fn sync_hint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = if self.current.is_none() && self.chosen().is_none() { "it" } else { self.agent().short };
        let hint = match self.current.and_then(|id| self.chat(id)) {
            Some(c) if c["state"] == "working" => format!("Add to what {name} is doing"),
            Some(_) => format!("Reply to {name}"),
            None => format!("What should {name} do?"),
        };
        if self.hint != hint {
            self.hint = hint.clone();
            self.input.update(cx, |s, cx| s.set_placeholder(hint, window, cx));
        }
    }

    // ---- Drawing ----

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.current.and_then(|id| self.chat(id));
        let title = match open {
            Some(c) => str_of(c, "title").to_string(),
            None if self.settings => "Settings".into(),
            None if self.usable().count() == 1 => self.agent().short.into(),
            None => "Chats".into(),
        };
        let busy = open.is_some_and(|c| c["state"] == "working" || c["state"] == "asking");
        let step = STEPS.iter().position(|s| Some(s.0) == self.prefs.steps.as_deref()).unwrap_or(0);
        h_flex()
            .flex_none()
            .h(super::text_size::pt(36.))
            .px_2()
            .gap_1()
            .when(self.current.is_some() || self.settings, |d| {
                d.child(Button::new("chats-back").xsmall().ghost().icon(I::ChevronLeft).accessibility_label("Back").tooltip("All chats").on_click(cx.listener(|this, _, window, cx| {
                    this.settings = false;
                    this.home();
                    this.remember(|p| p.chat = None);
                    this.sync_hint(window, cx);
                    cx.notify();
                })))
            })
            .child(div().pl_1().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(title))
            .when(self.current.is_some(), |d| {
                d.child(Button::new("chats-steps").xsmall().ghost().label(STEPS[step].1).tooltip("How much of its work shows").on_click(cx.listener(move |this, _, _, cx| {
                    this.remember(|p| p.steps = Some(STEPS[(step + 1) % STEPS.len()].0.into()));
                    cx.notify();
                })))
            })
            .when(busy, |d| {
                d.child(Button::new("chats-stop").xsmall().ghost().icon(I::Square).accessibility_label("Stop").tooltip("Stop what it's doing").on_click(cx.listener(|this, _, _, _| {
                    if let Some(id) = this.current {
                        this.send(json!({ "op": "interrupt", "id": id }));
                    }
                })))
            })
            .when(self.current.is_none() && !self.settings, |d| {
                d.child(Button::new("chats-settings").xsmall().ghost().icon(I::Settings).accessibility_label("Settings").tooltip("Settings").on_click(cx.listener(|this, _, _, cx| {
                    this.settings = true;
                    cx.notify();
                })))
            })
            .child(Button::new("chats-close").xsmall().ghost().icon(I::X).accessibility_label("Close").on_click(cx.listener(|_, _, _, cx| cx.emit(Ask::Close))))
    }

    fn card(&self, title: String, says: String, cx: &App) -> Div {
        let theme = cx.theme();
        v_flex()
            .p_3()
            .gap_1()
            .rounded(px(10.))
            .bg(theme.secondary)
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
            .child(div().text_xs().text_color(theme.muted_foreground).child(says))
    }

    /// An agent: whether it can be used here, and as whom.
    fn provider_card(&self, p: &Value, cx: &mut Context<Self>) -> Div {
        let who = agent(str_of(p, "id"));
        if p["installed"] != true {
            return self.card(format!("{} isn’t installed here.", who.name), "Install it on this computer, sign in, then check again.".into(), cx);
        }
        if p["signedIn"] != true {
            let says = p["error"].as_str().map_or_else(|| format!("Run {} in the Terminal, then check again.", who.sign_in), str::to_string);
            return self
                .card(format!("{} can’t be used here yet.", who.name), says, cx)
                .child(h_flex().pt_1().child(Button::new(SharedString::from(format!("chats-term-{}", who.short))).xsmall().label("Open Terminal").on_click(cx.listener(|_, _, _, cx| cx.emit(Ask::Terminal)))));
        }
        let account = [str_of(p, "plan"), str_of(p, "account")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        let says = if account.is_empty() { "Signed in on this computer".to_string() } else { format!("Uses this computer’s subscription: {account}") };
        let limits: Vec<&Value> = p["limits"].as_array().into_iter().flatten().collect();
        let near = limits.iter().any(|l| l["used"].as_f64().unwrap_or(0.) >= 90.);
        let used = limits.iter().map(|l| format!("{} {:.0}%", str_of(l, "name"), l["used"].as_f64().unwrap_or(0.))).collect::<Vec<_>>().join(" · ");
        let theme = cx.theme().clone();
        self.card(format!("{} {}", who.name, str_of(p, "version")).trim().to_string(), says, cx)
            .when(!used.is_empty(), |d| d.child(div().text_xs().text_color(if near { theme.danger } else { theme.muted_foreground }).child(format!("{used} used"))))
    }

    fn check_again(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        h_flex().child(
            Button::new("chats-again")
                .small()
                .ghost()
                .icon(I::RefreshCw)
                .label(if self.checking { "Checking…" } else { "Check again" })
                .disabled(self.checking)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.check(true);
                    cx.notify();
                })),
        )
    }

    /// A button with a menu of choices: (value, label).
    fn select(&self, id: String, label: String, options: Vec<(String, String)>, current: String, pick: impl Fn(&mut Self, String) + 'static, cx: &mut Context<Self>) -> AnyElement {
        let (view, pick) = (cx.entity(), std::rc::Rc::new(pick));
        Button::new(SharedString::from(id)).xsmall().outline().label(label).dropdown_caret(true).dropdown_menu(move |menu, _, _| {
            options.iter().fold(menu, |menu, (value, label)| {
                let (view, pick, value) = (view.clone(), pick.clone(), value.clone());
                menu.item(PopupMenuItem::new(label.clone()).checked(value == current).on_click(move |_, _, cx| {
                    view.update(cx, |v, cx| {
                        pick(v, value.clone());
                        cx.notify();
                    })
                }))
            })
        }).into_any_element()
    }

    fn settings_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let muted = cx.theme().muted_foreground;
        let field = |label: &'static str| div().w(super::text_size::pt(84.)).flex_none().text_xs().text_color(muted).child(label);
        let mut out = vec![h_flex().gap_2().child(field("Folder")).child(div().flex_1().child(Input::new(&self.cwd).small())).into_any_element()];
        let known: Vec<Value> = self.known().cloned().collect();
        for p in &known {
            let id = str_of(p, "id").to_string();
            out.push(self.provider_card(p, cx).into_any_element());
            if !ready(p) {
                continue;
            }
            let who = agent(&id);
            let mode = self.choice(&id, false).cloned().unwrap_or_else(|| "default".into());
            let modes = who.modes.iter().map(|m| (m.0.to_string(), m.1.to_string())).collect();
            let to = id.clone();
            out.push(h_flex().gap_2().child(field("Permissions")).child(self.select(format!("chats-mode-{id}"), mode_label(who, &mode), modes, mode, move |v, m| v.choose(&to, false, m), cx)).into_any_element());
            let models: Vec<(String, String)> = p["models"].as_array().into_iter().flatten().map(|m| (str_of(m, "value").to_string(), str_of(m, "name").to_string())).collect();
            if let Some(first) = models.first() {
                let model = self.choice(&id, true).and_then(|c| models.iter().find(|m| m.0 == *c)).unwrap_or(first).clone();
                let to = id.clone();
                out.push(h_flex().gap_2().child(field("Model")).child(self.select(format!("chats-model-{id}"), model.1, models, model.0, move |v, m| v.choose(&to, true, m), cx)).into_any_element());
            }
        }
        if self.providers.is_some() {
            out.push(self.check_again(cx).into_any_element());
        }
        out
    }

    fn home_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let mut out: Vec<AnyElement> = Vec::new();
        let names: Vec<&str> = self.usable().map(|p| agent(str_of(p, "id")).short).collect();
        if names.is_empty() {
            // What's in the way of a chat; the rest is in Settings.
            let here: Vec<Value> = self.known().filter(|p| p["installed"] == true).cloned().collect();
            if self.providers.is_none() {
                out.push(ui::note("Checking for agents on this computer…", cx));
            } else {
                if here.is_empty() {
                    let all: Vec<&str> = self.known().map(|p| agent(str_of(p, "id")).name).collect();
                    let what = if all.len() > 1 { "one" } else { "it" };
                    out.push(self.card(format!("{} isn’t installed here.", all.join(" or ")), format!("Install {what} on this computer, sign in, then check again."), cx).into_any_element());
                }
                out.extend(here.iter().map(|p| self.provider_card(p, cx).into_any_element()));
                out.push(self.check_again(cx).into_any_element());
            }
        } else if self.chats.is_empty() {
            out.push(ui::note(format!("Ask {} to do something on this computer.", names.join(" or ")), cx));
        }
        if !self.chats.is_empty() {
            out.push(div().px_1().text_xs().text_color(theme.muted_foreground).child("Chats on this computer").into_any_element());
        }
        for c in &self.chats {
            let id = c["id"].as_u64().unwrap_or(0);
            let (state, color) = match str_of(c, "state") {
                "working" => ("Working", theme.primary),
                "asking" => ("Needs you", theme.warning),
                "idle" => ("Ready", theme.success),
                _ => ("Ended", theme.muted_foreground),
            };
            out.push(
                h_flex()
                    .id(("chats-open", id))
                    .p_2()
                    .gap_2()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|d| d.bg(theme.secondary_hover))
                    .child(ui::dot(color))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().truncate().child(str_of(c, "title").to_string()))
                            .child(div().text_xs().truncate().text_color(theme.muted_foreground).child(format!("{} · {state} · {}", agent(str_of(c, "provider")).short, str_of(c, "cwd")))),
                    )
                    .child(Button::new(("chats-end", id)).xsmall().ghost().icon(I::X).accessibility_label("Close this chat").tooltip("Close this chat (ends the agent in it)").on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.send(json!({ "op": "close", "id": id }));
                    })))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open(id, cx);
                        this.sync_hint(window, cx);
                    }))
                    .into_any_element(),
            );
        }
        out
    }

    fn code(text: String, color: Option<Hsla>, cx: &App) -> Div {
        let theme = cx.theme();
        div().p_2().rounded(px(6.)).bg(color.map_or(theme.background, |c| c.opacity(0.12))).font_family(theme.mono_font_family.clone()).text_xs().child(text)
    }

    fn row(&self, i: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        match row {
            Row::User(text) => h_flex().justify_end().child(div().max_w(relative(0.85)).px_3().py_2().rounded(px(12.)).bg(theme.primary.opacity(0.18)).text_sm().child(text.clone())).into_any_element(),
            Row::Agent { text, .. } => div().text_sm().child(TextView::markdown(("chats-md", i), text.clone()).selectable(true)).into_any_element(),
            Row::Note { text, bad } => div().text_xs().text_color(if *bad { theme.danger } else { theme.muted_foreground }).child(text.clone()).into_any_element(),
            Row::Tool { name, summary, running, result, open, .. } => {
                let failed = matches!(result, Some((_, true)));
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .id(("chats-tool", i))
                            .gap_2()
                            .cursor_pointer()
                            .child(ui::dot(if failed { theme.danger } else if *running { theme.warning } else { theme.success }))
                            .child(div().flex_none().text_xs().font_weight(FontWeight::MEDIUM).child(name.clone()))
                            .child(div().flex_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(summary.clone()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(Row::Tool { open, .. }) = this.log.rows.get_mut(i) {
                                    *open = !*open;
                                    cx.notify();
                                }
                            })),
                    )
                    .children(result.as_ref().filter(|_| *open).map(|(text, _)| Self::code(text.clone(), failed.then_some(theme.danger), cx).id(("chats-out", i)).max_h(px(260.)).overflow_y_scroll()))
                    .into_any_element()
            }
            Row::Ask { event, verdict } => self.ask_card(i, event, *verdict, cx).into_any_element(),
        }
    }

    fn answer(&mut self, request: &str, allow: bool, more: Value) {
        let mut msg = json!({ "op": "answer", "id": self.current, "request": request, "allow": allow });
        for (k, v) in more.as_object().into_iter().flatten() {
            msg[k] = v.clone();
        }
        self.send(msg);
    }

    fn ask_card(&self, i: usize, e: &Value, verdict: Option<&'static str>, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let request = str_of(e, "request").to_string();
        let name = str_of(e, "name");
        let questions = e["input"]["questions"].as_array().filter(|_| name == "AskUserQuestion").cloned();
        let title = if name == "AskUserQuestion" { format!("{} has a question", self.agent().short) } else { format!("Allow {name}?") };
        let mut card = v_flex()
            .p_3()
            .gap_2()
            .rounded(px(10.))
            .border_1()
            .border_color(if verdict.is_none() { theme.warning } else { theme.border })
            .bg(theme.secondary)
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title));
        if questions.is_none() {
            if let Some(t) = e["title"].as_str().filter(|t| !t.is_empty()) {
                card = card.child(div().text_xs().text_color(theme.muted_foreground).child(t.to_string()));
            }
            for (n, (heading, text, added)) in describe(e).into_iter().enumerate() {
                let color = added.map(|a| if a { theme.success } else { theme.danger });
                card = card
                    .when(!heading.is_empty(), |d| d.child(div().text_xs().font_family(theme.mono_font_family.clone()).child(heading)))
                    .when(!text.is_empty(), |d| {
                        d.child(if name == "ExitPlanMode" {
                            div().text_sm().child(TextView::markdown(("chats-plan", i), text)).into_any_element()
                        } else {
                            Self::code(text, color, cx).id(SharedString::from(format!("chats-do-{i}-{n}"))).max_h(px(260.)).overflow_y_scroll().into_any_element()
                        })
                    });
            }
        }
        if let Some(v) = verdict {
            return card.child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme.muted_foreground).child(v));
        }
        let Some(questions) = questions else {
            let field = self.fields.get(&key(&request, "")).cloned();
            let (yes, no, note) = (request.clone(), request, field.clone());
            return card.children(field.map(|f| Input::new(&f).small())).child(
                h_flex()
                    .gap_2()
                    .child(Button::new(("chats-allow", i)).small().primary().label("Allow").on_click(cx.listener(move |this, _, _, _| this.answer(&yes, true, json!({})))))
                    .child(Button::new(("chats-deny", i)).small().ghost().label("Deny").on_click(cx.listener(move |this, _, _, cx| {
                        let note = note.as_ref().map(|f| f.read(cx).value().to_string()).unwrap_or_default();
                        this.answer(&no, false, json!({ "note": note }));
                    }))),
            );
        };
        let asked: Vec<String> = questions.iter().map(|q| str_of(q, "question").to_string()).collect();
        for (n, q) in questions.iter().enumerate() {
            let k = key(&request, &asked[n]);
            card = card.child(div().text_sm().child(asked[n].clone())).children(self.fields.get(&k).map(|f| Input::new(f).small()));
            for (m, o) in q["options"].as_array().into_iter().flatten().enumerate() {
                let label = str_of(o, "label").to_string();
                let picked = self.picks.get(&k) == Some(&label);
                let k = k.clone();
                card = card.child(
                    v_flex()
                        .id(SharedString::from(format!("chats-pick-{i}-{n}-{m}")))
                        .px_3()
                        .py_1p5()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if picked { theme.primary } else { theme.border })
                        .when(picked, |d| d.bg(theme.primary.opacity(0.12)))
                        .cursor_pointer()
                        .hover(|d| d.bg(theme.secondary_hover))
                        .child(div().text_sm().child(label.clone()))
                        .children(o["description"].as_str().map(|s| div().text_xs().text_color(theme.muted_foreground).child(s.to_string())))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.picks.insert(k.clone(), label.clone());
                            cx.notify();
                        })),
                );
            }
        }
        let (yes, no) = (request.clone(), request);
        card.child(
            h_flex()
                .gap_2()
                .child(Button::new(("chats-answer", i)).small().primary().label("Answer").on_click(cx.listener(move |this, _, _, cx| {
                    let mut answers = json!({});
                    for q in &asked {
                        let k = key(&yes, q);
                        let said = this.fields.get(&k).map(|f| f.read(cx).value().to_string()).filter(|s| !s.is_empty()).or_else(|| this.picks.get(&k).cloned());
                        if let Some(said) = said {
                            answers[q] = said.into();
                        }
                    }
                    this.answer(&yes, true, json!({ "answers": answers }));
                })))
                .child(Button::new(("chats-skip", i)).small().ghost().label("Skip").on_click(cx.listener(move |this, _, _, _| this.answer(&no, false, json!({}))))),
        )
    }

    /// Under a chat: its permissions and model, changeable while it works.
    fn chips(&self, c: &Value, cx: &mut Context<Self>) -> impl IntoElement {
        let id = c["id"].as_u64().unwrap_or(0);
        let who = agent(str_of(c, "provider"));
        let mode = str_of(c, "mode").to_string();
        let short = who.modes.iter().find(|m| m.0 == mode).map_or(mode.clone(), |m| m.2.to_string());
        let modes = who.modes.iter().map(|m| (m.0.to_string(), m.1.to_string())).collect();
        let model = c["model"].as_str().unwrap_or("default").to_string();
        let mut models: Vec<(String, String)> = self
            .known()
            .filter(|p| p["id"] == c["provider"])
            .flat_map(|p| p["models"].as_array().into_iter().flatten())
            .map(|m| (str_of(m, "value").to_string(), str_of(m, "name").to_string()))
            .collect();
        // Its model by its full name, when that isn't one of the choices.
        if c["model"].is_string() && !models.iter().any(|m| m.0 == model) {
            models.insert(0, (model.clone(), model.trim_start_matches("claude-").to_string()));
        }
        let named = models.iter().find(|m| m.0 == model).map_or(model.clone(), |m| m.1.clone());
        let many = models.len() > 1;
        h_flex()
            .gap_1()
            .child(self.select("chats-chip-mode".into(), short, modes, mode, move |v, m| v.send(json!({ "op": "configure", "id": id, "mode": m })), cx))
            .when(many, |d| d.child(self.select("chats-chip-model".into(), named, models, model, move |v, m| v.send(json!({ "op": "configure", "id": id, "model": m })), cx)))
    }
}

impl Render for ChatsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let open = self.current.and_then(|id| self.chat(id)).cloned();
        let steps = self.prefs.steps.clone().unwrap_or_default();
        let body: Vec<AnyElement> = if self.current.is_some() {
            let mut rows: Vec<AnyElement> = self.log.rows.iter().enumerate().filter(|(_, r)| shows(r, &steps)).map(|(i, r)| self.row(i, r, cx)).collect();
            if !self.log.live.is_empty() {
                rows.push(div().text_sm().child(self.log.live.clone()).into_any_element());
            }
            if rows.is_empty() {
                rows.push(ui::note(if self.waiting.is_some() { "Loading…" } else { "Nothing here yet." }, cx));
            }
            rows
        } else if self.settings {
            self.settings_page(cx)
        } else {
            self.home_page(cx)
        };
        let status = match open.as_ref().map(|c| str_of(c, "state")) {
            Some("asking") => "Waiting for your answer".to_string(),
            Some("working") if self.log.step.is_empty() => "Working…".into(),
            Some("working") => format!("Working · {}", self.log.step),
            _ => String::new(),
        };
        // Which agent a new chat goes to, when there's a choice.
        let usable: Vec<String> = self.usable().map(|p| str_of(p, "id").to_string()).collect();
        let chosen = self.chosen().map(|p| str_of(p, "id").to_string());
        let can_send = self.current.is_some() || !usable.is_empty();
        let pick = self.current.is_none() && !self.settings && usable.len() > 1;
        v_flex()
            .w(super::text_size::pt(360.))
            .flex_none()
            .h_full()
            .border_l_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(self.header(cx))
            .child(v_flex().id("chats-body").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).px_3().py_2().gap_3().children(body))
            .when(!self.settings, |d| {
                d.child(
                    v_flex()
                        .flex_none()
                        .p_2()
                        .gap_2()
                        .border_t_1()
                        .border_color(theme.border)
                        .when(!status.is_empty(), |d| d.child(div().px_1().text_xs().truncate().text_color(theme.muted_foreground).child(status)))
                        .when(pick, |d| {
                            d.child(h_flex().gap_1().children(usable.into_iter().map(|id| {
                                let on = chosen.as_deref() == Some(&id);
                                Button::new(SharedString::from(format!("chats-agent-{id}"))).xsmall().map(|b| if on { b.primary() } else { b.ghost() }).label(agent(&id).short).on_click(cx.listener(move |this, _, window, cx| {
                                    let id = id.clone();
                                    this.remember(|p| p.provider = Some(id));
                                    this.sync_hint(window, cx);
                                    cx.notify();
                                }))
                            })))
                        })
                        .child(
                            h_flex()
                                .items_end()
                                .gap_2()
                                .child(div().flex_1().min_w_0().child(Textarea::new(&self.input).small().disabled(!can_send)))
                                .child(Button::new("chats-send").small().primary().icon(I::Send).accessibility_label("Send").disabled(!can_send).on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))),
                        )
                        .children(open.as_ref().map(|c| self.chips(c, cx))),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Log, Row, Value, describe, json, shows};

    fn log(events: &[Value]) -> Log {
        let mut log = Log::default();
        events.iter().for_each(|e| log.event(e));
        log
    }

    #[test]
    fn a_turn_reads_as_messages_steps_and_an_answer() {
        let l = log(&[
            json!({ "n": 1, "kind": "user", "text": "hi" }),
            json!({ "kind": "delta", "text": "Look" }),
            json!({ "n": 2, "kind": "text", "text": "Looking." }),
            json!({ "n": 3, "kind": "tool", "tool": "t1", "name": "Bash", "summary": "ls" }),
            json!({ "n": 4, "kind": "ask", "request": "a", "name": "Bash" }),
            json!({ "n": 5, "kind": "answered", "request": "a", "allow": true }),
            json!({ "n": 6, "kind": "toolResult", "tool": "t1", "text": "" }),
            json!({ "n": 7, "kind": "text", "text": "All done." }),
            json!({ "n": 8, "kind": "result", "ok": true, "ms": 63_200 }),
        ]);
        assert_eq!(l.live, "");
        assert_eq!(l.step, "");
        assert_eq!(l.rows[2], Row::Tool { id: "t1".into(), name: "Bash".into(), summary: "ls".into(), running: false, result: Some(("(no output)".into(), false)), open: false });
        assert!(matches!(&l.rows[3], Row::Ask { verdict: Some("Allowed"), .. }));
        assert_eq!(l.rows[5], Row::Note { text: "Done · 1m 3s".into(), bad: false });
        // Replies only: what was asked, and the last thing said.
        let kept: Vec<bool> = l.rows.iter().map(|r| shows(r, "replies")).collect();
        assert_eq!(kept, [true, false, false, true, true, false]);
    }

    #[test]
    fn an_event_that_came_twice_shows_once() {
        let e = json!({ "n": 1, "kind": "user", "text": "hi" });
        assert_eq!(log(&[e.clone(), e]).rows.len(), 1);
    }

    #[test]
    fn a_question_shows_the_whole_edit() {
        let edit = json!({ "name": "Edit", "summary": "a.rs", "input": { "file_path": "a.rs", "old_string": "x", "new_string": "" } });
        assert_eq!(describe(&edit), [("a.rs".into(), "".into(), None), ("".into(), "x".into(), Some(false)), ("".into(), "".into(), Some(true))]);
        let codex = json!({ "input": { "changes": [{ "path": "b", "diff": "+1", "kind": { "type": "add" } }] } });
        assert_eq!(describe(&codex), [("New: b".into(), "+1".into(), Some(true))]);
    }
}
