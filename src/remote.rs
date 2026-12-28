//! The agent socket (S-95): `--listen` answers JSON-RPC 2.0 requests about
//! the open sheets, `--remote` sends one. This module owns the wire: the
//! socket file, the lines, the error codes. `app::remote` owns the methods.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{LazyLock, OnceLock};

use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, oneshot, watch};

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
    /// The method failed: Polars could not read the rows.
    pub const FAILED: i32 = -32000;
    pub const NO_SHEET: i32 = -32002;
    pub const TIMEOUT: i32 = -32003;
    /// vdrs quit before it answered.
    pub const QUIT: i32 = -32004;
    /// Another program, such as `$EDITOR`, has the terminal.
    pub const AWAY: i32 = -32005;

    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

pub type Reply = Result<Value, RpcError>;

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
fn response(id: Value, reply: Reply) -> String {
    let body = match reply {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(e) => {
            let error = json!({"code": e.code, "message": e.message});
            json!({"jsonrpc": "2.0", "id": id, "error": error})
        }
    };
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
}
