//! The agent socket (S-95): `--listen` answers JSON-RPC 2.0 requests about
//! the open sheets, `--remote` sends one. This module owns the wire: the
//! socket file, the lines, the error codes. `app::remote` owns the methods.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use serde_json::{Map, Value, json};
use tokio::sync::{Notify, mpsc, oneshot, watch};

#[cfg(all(unix, not(target_os = "emscripten")))]
mod socket;
#[cfg(all(unix, not(target_os = "emscripten")))]
pub use socket::{Listener, call};

/// Names the socket to `--remote`, and to the programs that vdrs starts.
const SOCKET_VAR: &str = "VDRS_SOCKET";

/// The absolute path of this process's socket, once it listens.
static ADDRESS: OnceLock<PathBuf> = OnceLock::new();

/// True while another program has the terminal: the app waits for it, so it
/// can't answer. A process has one terminal, hence a static.
static AWAY: LazyLock<watch::Sender<bool>> = LazyLock::new(|| watch::Sender::new(false));

/// A command that runs `program`, the user's own: it finds this vdrs through
/// `$VDRS_SOCKET`. Without `--listen` it inherits the variable as it is.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut c = Command::new(program);
    if let Some(path) = ADDRESS.get() {
        c.env(SOCKET_VAR, path);
    }
    c
}

/// A program that [`command`] starts has the environment variable `name`.
pub fn command_has_env(name: &str) -> bool {
    std::env::var_os(name).is_some() || (name == SOCKET_VAR && ADDRESS.get().is_some())
}

/// Run `f`, which gives the terminal to another program and waits for it.
/// Requests get [`RpcError::AWAY`] meanwhile: that program may be the one
/// that asks, and the two would wait for each other.
pub fn while_away<T>(f: impl FnOnce() -> T) -> T {
    AWAY.send_replace(true);
    let done = f();
    AWAY.send_replace(false);
    done
}

/// One call, with its envelope checked. The method may be unknown.
#[derive(Debug, PartialEq)]
pub struct Request {
    pub method: String,
    pub params: Map<String, Value>,
}

/// The `error` object of a JSON-RPC response.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
}

impl RpcError {
    pub const PARSE: i32 = -32700;
    pub const INVALID_REQUEST: i32 = -32600;
    pub const NO_METHOD: i32 = -32601;
    pub const INVALID_PARAMS: i32 = -32602;
    /// The method failed: Polars could not read the rows, or the command
    /// showed an error.
    pub const FAILED: i32 = -32000;
    pub const NO_SHEET: i32 = -32002;
    pub const TIMEOUT: i32 = -32003;
    /// vdrs quit before it answered.
    pub const QUIT: i32 = -32004;
    /// Another program, such as `$EDITOR`, has the terminal.
    pub const AWAY: i32 = -32005;
    /// A prompt or a question waits for the user, so no command can run.
    pub const BUSY: i32 = -32006;
    /// `exec` without `--allow-exec`.
    pub const NOT_ALLOWED: i32 = -32007;
    /// The sheet that `exec` names is not the active one.
    pub const NOT_ACTIVE: i32 = -32008;

    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

/// What a method gives: its result, and what follows on the connection.
#[derive(Debug)]
#[cfg_attr(not(unix), allow(dead_code))]
pub struct Answered {
    pub result: Value,
    pub subscription: Option<Subscription>,
}

impl From<Value> for Answered {
    fn from(result: Value) -> Self {
        Self { result, subscription: None }
    }
}

impl From<Subscription> for Answered {
    fn from(s: Subscription) -> Self {
        Self { result: Value::clone(&s.sent), subscription: Some(s) }
    }
}

pub type Reply = Result<Answered, RpcError>;

/// The events a client can fall behind before it misses some.
const EVENTS_MAX: usize = 64;

/// The clients that listen for events. Lua has no way to the app while it
/// runs, and a process has one socket, hence a static.
static LISTENING: Mutex<Vec<Weak<Events>>> = Mutex::new(Vec::new());

/// The events on their way to one client. Unlike states, two events can't
/// become one, so a slow client misses the oldest and is told how many.
#[derive(Debug)]
struct Events {
    /// The names that the client asked for.
    names: Vec<String>,
    waiting: Mutex<Waiting>,
    more: Notify,
}

#[derive(Debug, Default)]
struct Waiting {
    events: VecDeque<Value>,
    missed: u64,
}

/// No holder of these locks leaves half a change, so a panic of one is no harm.
fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Send the event `name` to the clients that asked for it (S-112), and count
/// them. Never waits.
pub fn send_event(name: &str, data: &Value) -> usize {
    let mut listening = locked(&LISTENING);
    listening.retain(|e| e.strong_count() > 0);
    let clients = listening.iter().filter_map(Weak::upgrade);
    let clients = clients.filter(|e| e.names.iter().any(|n| n == name));
    clients.map(|e| e.push(json!({"name": name, "data": data}))).count()
}

#[cfg_attr(not(unix), allow(dead_code))]
impl Events {
    /// Listen from now on, until the last `Arc` is gone.
    fn listen(names: Vec<String>) -> Arc<Self> {
        let events = Arc::new(Self { names, waiting: Mutex::default(), more: Notify::new() });
        locked(&LISTENING).push(Arc::downgrade(&events));
        events
    }

    fn push(&self, event: Value) {
        let mut w = locked(&self.waiting);
        if w.events.len() == EVENTS_MAX {
            w.events.pop_front();
            w.missed += 1;
        }
        w.events.push_back(event);
        drop(w);
        self.more.notify_one();
    }

    /// Wait for an event, or for the number of those missed before it.
    /// Cancel safe, as [`Subscription::next`].
    async fn next(&self) -> Value {
        loop {
            {
                let mut w = locked(&self.waiting);
                match std::mem::take(&mut w.missed) {
                    0 => {}
                    missed => return json!({"missed": missed}),
                }
                if let Some(event) = w.events.pop_front() {
                    return event;
                }
            }
            self.more.notified().await;
        }
    }
}

/// What vdrs tells a subscriber without a request.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(not(unix), allow(dead_code))]
pub struct Notification {
    /// `changed` or `event`.
    pub method: &'static str,
    pub params: Value,
}

/// What one client watches: the app's state (S-111), and events from Lua
/// (S-112). It compares states, so the app doesn't know which keys a client
/// watches, and a slow client skips states.
#[derive(Debug)]
#[cfg_attr(not(unix), allow(dead_code))]
pub struct Subscription {
    /// `None`: the client wants events only.
    states: Option<watch::Receiver<Arc<Value>>>,
    events: Option<Arc<Events>>,
    /// The state that the client knows.
    sent: Arc<Value>,
    /// The keys to watch, of the state and of its `active`; `None`: all.
    only: Option<Vec<String>>,
    /// Notifications still to send; `None`: no limit.
    left: Option<u64>,
}

#[cfg_attr(not(unix), allow(dead_code))]
impl Subscription {
    /// Starts at the state that `states` holds now. With `events`, names, and
    /// no `only`, it tells the events and no change.
    pub fn new(
        mut states: watch::Receiver<Arc<Value>>,
        only: Option<Vec<String>>,
        events: Option<Vec<String>>,
        count: Option<u64>,
    ) -> Self {
        let sent = Arc::clone(&states.borrow_and_update());
        let states = (only.is_some() || events.is_none()).then_some(states);
        Self { states, events: events.map(Events::listen), sent, only, left: count }
    }

    /// Wait for an event, or for a change that the client watches: the keys
    /// that changed, with their new values. `None` after the last one, or when
    /// the app is gone. Cancel safe: only the value returned can be lost.
    pub async fn next(&mut self) -> Option<Notification> {
        if self.left == Some(0) {
            return None;
        }
        let next = loop {
            let (states, events) = (&mut self.states, &self.events);
            let changed = async {
                match states {
                    Some(s) => s.changed().await.is_ok(),
                    None => std::future::pending().await,
                }
            };
            let event = async {
                match events {
                    Some(e) => e.next().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                params = event => break Notification { method: "event", params },
                app = changed => {
                    if !app {
                        return None;
                    }
                    if let Some(params) = self.step() {
                        break Notification { method: "changed", params };
                    }
                }
            }
        };
        self.left = self.left.map(|n| n - 1);
        Some(next)
    }

    /// Take the newest state: what the client is told about it, if anything.
    fn step(&mut self) -> Option<Value> {
        let new = Arc::clone(&self.states.as_mut()?.borrow_and_update());
        let old = std::mem::replace(&mut self.sent, new);
        self.since(&old)
    }

    /// The watched keys of `sent` that differ from `old`, and `active.id`.
    /// All of another active sheet's keys are new.
    fn since(&self, old: &Value) -> Option<Value> {
        let watches = |key: &str| self.only.as_ref().is_none_or(|o| o.iter().any(|k| k == key));
        let changed = |new: &Value, old: &Value, all: bool, any: bool| -> Map<String, Value> {
            (new.as_object().into_iter().flatten())
                .filter(|(k, v)| (all || watches(k)) && (any || old.get(k) != Some(v)))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        };
        let (now, before) = (&self.sent["active"], &old["active"]);
        let mut active = changed(now, before, watches("active"), now["id"] != before["id"]);
        let mut changes = changed(&self.sent, old, false, false);
        changes.remove("active");
        if active.is_empty() && changes.is_empty() {
            return None;
        }
        active.insert("id".into(), now["id"].clone());
        changes.insert("active".into(), Value::Object(active));
        Some(Value::Object(changes))
    }
}

/// A request on its way to the app, with the way back.
pub type Call = (Request, oneshot::Sender<Reply>);

/// The app's end of the socket.
pub type Calls = mpsc::Receiver<Call>;

/// The request in `line` and its `id`, or the error to answer with. The id
/// is null while the line has none.
#[cfg_attr(not(unix), allow(dead_code))]
fn read_request(line: &[u8]) -> (Value, Result<Request, RpcError>) {
    let invalid = |m: &str| Err(RpcError::new(RpcError::INVALID_REQUEST, m));
    let mut msg = match serde_json::from_slice(line) {
        Ok(Value::Object(m)) => m,
        Ok(Value::Array(_)) => return (Value::Null, invalid("no batches: send one request")),
        Ok(_) => return (Value::Null, invalid("a request is an object")),
        Err(e) => return (Value::Null, Err(RpcError::new(RpcError::PARSE, e.to_string()))),
    };
    let id = match msg.remove("id") {
        Some(id @ (Value::String(_) | Value::Number(_))) => id,
        _ => return (Value::Null, invalid("a request needs an id: a string or a number")),
    };
    if msg.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return (id, invalid("a request needs \"jsonrpc\": \"2.0\""));
    }
    let Some(Value::String(method)) = msg.remove("method") else {
        return (id, invalid("a request needs a method: a string"));
    };
    let params = match msg.remove("params") {
        None => Map::new(),
        Some(Value::Object(p)) => p,
        Some(_) => {
            let e = RpcError::new(RpcError::INVALID_PARAMS, "params is an object");
            return (id, Err(e));
        }
    };
    (id, Ok(Request { method, params }))
}

/// The response line for `reply`, its newline included.
#[cfg_attr(not(unix), allow(dead_code))]
fn response(id: Value, reply: Result<Value, RpcError>) -> String {
    let body = match reply {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(e) => {
            let error = json!({"code": e.code, "message": e.message});
            json!({"jsonrpc": "2.0", "id": id, "error": error})
        }
    };
    format!("{body}\n")
}

/// The line for a subscriber, its newline included.
#[cfg_attr(not(unix), allow(dead_code))]
fn notification(n: Notification) -> String {
    let body = json!({"jsonrpc": "2.0", "method": n.method, "params": n.params});
    format!("{body}\n")
}

/// Platforms without the socket: the same names, which only say so.
#[cfg(not(all(unix, not(target_os = "emscripten"))))]
mod unsupported {
    use super::Calls;
    use std::path::Path;
    use std::process::ExitCode;

    pub enum Listener {}

    impl Listener {
        pub fn bind(_: Option<&Path>) -> Result<Self, String> {
            Err("--listen: unix only".into())
        }

        pub fn allow_exec(self, _: bool) -> Self {
            self
        }

        pub fn allows_exec(&self) -> bool {
            match *self {}
        }

        pub fn path(&self) -> &Path {
            match *self {}
        }

        pub fn serve(&self) -> std::io::Result<Calls> {
            match *self {}
        }

        pub async fn close(self) {
            match self {}
        }
    }

    pub fn call(_: Option<&Path>, _: &str, _: Option<&str>) -> ExitCode {
        eprintln!("vdrs: --remote: unix only");
        ExitCode::from(2)
    }
}
#[cfg(not(all(unix, not(target_os = "emscripten"))))]
pub use unsupported::{Listener, call};

#[cfg(test)]
mod tests {
    use super::*;

    fn code(line: &str) -> (Value, i32) {
        let (id, r) = read_request(line.as_bytes());
        (id, r.unwrap_err().code)
    }

    #[test]
    fn a_request_is_checked_before_it_reaches_the_app() {
        let (id, r) = read_request(br#"{"jsonrpc":"2.0","id":7,"method":"state"}"#);
        assert_eq!(id, json!(7));
        assert_eq!(r.unwrap(), Request { method: "state".into(), params: Map::new() });
        assert_eq!(code("{"), (Value::Null, RpcError::PARSE));
        assert_eq!(code("3"), (Value::Null, RpcError::INVALID_REQUEST));
        assert_eq!(code("[]"), (Value::Null, RpcError::INVALID_REQUEST));
        let no_id = r#"{"jsonrpc":"2.0","method":"state"}"#;
        assert_eq!(code(no_id), (Value::Null, RpcError::INVALID_REQUEST));
        let old = r#"{"id":"a","method":"state"}"#;
        assert_eq!(code(old), (json!("a"), RpcError::INVALID_REQUEST));
        let no_method = r#"{"jsonrpc":"2.0","id":1}"#;
        assert_eq!(code(no_method), (json!(1), RpcError::INVALID_REQUEST));
        let list = r#"{"jsonrpc":"2.0","id":1,"method":"rows","params":[1]}"#;
        assert_eq!(code(list), (json!(1), RpcError::INVALID_PARAMS));
    }

    #[test]
    fn a_response_is_one_line() {
        let ok = response(json!(1), Ok(json!({"text": "a\nb"})));
        assert_eq!(ok, "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"text\":\"a\\nb\"}}\n");
        let err = response(Value::Null, Err(RpcError::new(-32601, "no method: x")));
        let v: Value = serde_json::from_str(&err).unwrap();
        assert_eq!(v["error"], json!({"code": -32601, "message": "no method: x"}));
    }

    fn state(id: u32, selected: u32, busy: &[&str]) -> Value {
        json!({"active": {"id": id, "name": "s", "selected": selected}, "busy": busy})
    }

    /// The notifications of a client that watches `only`, one per state.
    async fn notified(only: Option<&[&str]>, states: &[Value]) -> Vec<Value> {
        let tx = watch::Sender::new(Arc::new(state(1, 0, &[])));
        let only = only.map(|o| o.iter().map(|k| k.to_string()).collect());
        let mut s = Subscription::new(tx.subscribe(), only, None, None);
        let mut out = Vec::new();
        for state in states {
            tx.send_replace(Arc::new(state.clone()));
            // no change: the wait goes on
            tokio::select! {
                biased;
                n = s.next() => out.push(n.unwrap().params),
                () = std::future::ready(()) => {}
            }
        }
        drop(tx);
        assert_eq!(s.next().await, None);
        out
    }

    #[tokio::test]
    async fn a_subscriber_gets_the_watched_keys_that_changed() {
        let states = [state(1, 0, &[]), state(1, 2, &[]), state(1, 2, &["sort"]), state(5, 2, &[])];
        let all = [
            json!({"active": {"id": 1, "selected": 2}}),
            json!({"active": {"id": 1}, "busy": ["sort"]}),
            json!({"active": {"id": 5, "name": "s", "selected": 2}, "busy": []}),
        ];
        assert_eq!(notified(None, &states).await, all);
        let selected = [
            json!({"active": {"id": 1, "selected": 2}}),
            json!({"active": {"id": 5, "selected": 2}}),
        ];
        assert_eq!(notified(Some(&["selected"]), &states).await, selected);
        let id = [json!({"active": {"id": 5}})];
        assert_eq!(notified(Some(&["id"]), &states).await, id);
        let busy = [
            json!({"active": {"id": 1}, "busy": ["sort"]}),
            json!({"active": {"id": 5}, "busy": []}),
        ];
        assert_eq!(notified(Some(&["busy"]), &states).await, busy);
        let active = [
            json!({"active": {"id": 1, "selected": 2}}),
            json!({"active": {"id": 5, "name": "s", "selected": 2}}),
        ];
        assert_eq!(notified(Some(&["active"]), &states).await, active);
    }

    /// The names here are this test's own: [`LISTENING`] is one per process.
    #[tokio::test]
    async fn a_listener_gets_its_events_and_the_number_it_missed() {
        let tx = watch::Sender::new(Arc::new(state(1, 0, &[])));
        let names = |n: &[&str]| Some(n.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        let event = |params| Some(Notification { method: "event", params });
        let send = |name, n: usize| send_event(name, &json!(n));
        assert_eq!(send("missed-a", 0), 0);

        let mut a = Subscription::new(tx.subscribe(), None, names(&["missed-a"]), None);
        let watched = names(&["selected"]);
        let mut both =
            Subscription::new(tx.subscribe(), watched, names(&["missed-a", "missed-b"]), Some(2));
        // `a` gave no `only`, so it hears no change
        tx.send_replace(Arc::new(state(1, 2, &[])));
        assert_eq!(both.next().await.unwrap().method, "changed");
        assert_eq!((send("missed-b", 7), send("missed-c", 7)), (1, 0));
        assert_eq!(both.next().await, event(json!({"name": "missed-b", "data": 7})));
        assert_eq!(both.next().await, None, "`count` is reached");
        drop(both);

        for n in 0..EVENTS_MAX + 2 {
            assert_eq!(send("missed-a", n), 1);
        }
        assert_eq!(a.next().await, event(json!({"missed": 2})));
        for n in 2..EVENTS_MAX + 2 {
            assert_eq!(a.next().await, event(json!({"name": "missed-a", "data": n})));
        }
        drop(a);
        assert_eq!(send("missed-a", 0), 0);
    }
}
