//! Both ends of the Unix socket.

use std::io::{BufRead, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net as blocking;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Interest};
use tokio::net::UnixStream;
use tokio::net::unix::WriteHalf;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;

use super::{
    ADDRESS, AWAY, Call, Calls, Reply, Request, RpcError, SOCKET_VAR, Subscription, notification,
    read_request, response,
};

/// The bytes a socket path can have: `sun_path` without its final NUL.
const PATH_MAX: usize = if cfg!(target_os = "linux") { 107 } else { 103 };

/// The longest request line, its newline included.
const LINE_MAX: usize = 1 << 20;

/// The requests of one client without an answer. At the limit, vdrs reads the
/// next one when an answer went out.
const OPEN_MAX: usize = 16;

/// How soon a client that left is seen while nothing reads from it.
const HANG_UP_EVERY: Duration = Duration::from_millis(100);

/// How long a quitting vdrs waits for its last answers to go out.
const CLOSE_WAIT: Duration = Duration::from_millis(200);

/// The socket of a vdrs that listens. A drop removes its file.
pub struct Listener {
    path: PathBuf,
    socket: blocking::UnixListener,
    /// The user the socket file belongs to: the only one who may connect.
    owner: u32,
    /// Clients may run commands (`exec`).
    exec: bool,
    quit: watch::Sender<bool>,
}

impl Listener {
    /// Open the socket at `path`, by default `$XDG_RUNTIME_DIR/vdrs/<pid>.sock`.
    /// Replaces a socket file that no process answers on, and no other file.
    pub fn bind(path: Option<&Path>) -> Result<Self, String> {
        let path = match path {
            Some(p) => p.to_path_buf(),
            None => {
                let dir = runtime_dir().ok_or(
                    "--listen: XDG_RUNTIME_DIR is not set; give the path: --listen=<path>",
                )?;
                let made = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
                made.map_err(|e| format!("--listen: {}: {e}", dir.display()))?;
                dir.join(format!("{}.sock", std::process::id()))
            }
        };
        let shown = path.display();
        let len = path.as_os_str().len();
        if len > PATH_MAX {
            return Err(format!(
                "--listen: the socket path has {len} bytes, the limit is {PATH_MAX}: {shown}"
            ));
        }
        let fail = |e: std::io::Error| format!("--listen: {shown}: {e}");
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            if !meta.file_type().is_socket() {
                return Err(format!("--listen: {shown} exists and is not a socket"));
            }
            match blocking::UnixStream::connect(&path) {
                Ok(_) => return Err(format!("--listen: another process listens on {shown}")),
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                    std::fs::remove_file(&path).map_err(fail)?;
                }
                Err(e) => return Err(fail(e)),
            }
        }
        let socket = blocking::UnixListener::bind(&path).map_err(fail)?;
        // from here on a drop removes the file
        let mut listener =
            Self { path, socket, owner: 0, exec: false, quit: watch::Sender::new(false) };
        let own = |l: &Self| -> std::io::Result<u32> {
            std::fs::set_permissions(&l.path, std::fs::Permissions::from_mode(0o600))?;
            l.socket.set_nonblocking(true)?;
            Ok(std::fs::metadata(&l.path)?.uid())
        };
        listener.owner = own(&listener).map_err(|e| format!("--listen: {e}"))?;
        // a program that vdrs starts may run in another folder
        let address = std::path::absolute(&listener.path).map_err(|e| format!("--listen: {e}"))?;
        // set already: only a test listens twice
        let _ = ADDRESS.set(address);
        Ok(listener)
    }

    /// Whether clients may run commands; off by default.
    pub fn allow_exec(mut self, allow: bool) -> Self {
        self.exec = allow;
        self
    }

    pub fn allows_exec(&self) -> bool {
        self.exec
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Accept clients in the background. Needs a tokio runtime.
    pub fn serve(&self) -> std::io::Result<Calls> {
        let socket = tokio::net::UnixListener::from_std(self.socket.try_clone()?)?;
        let (calls, rx) = mpsc::channel(16);
        let (owner, mut quit) = (self.owner, self.quit.subscribe());
        tokio::spawn(async move {
            loop {
                let stream = tokio::select! {
                    _ = quit.changed() => return,
                    accepted = socket.accept() => match accepted {
                        Ok((stream, _)) => stream,
                        // out of file descriptors, say: no busy loop until one is free
                        Err(_) => {
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            continue;
                        }
                    },
                };
                if stream.peer_cred().is_ok_and(|c| may_connect(c.uid(), owner)) {
                    tokio::spawn(converse(stream, calls.clone(), quit.clone()));
                }
            }
        });
        Ok(rx)
    }

    /// Answer the calls still open with [`RpcError::QUIT`], then remove the file.
    pub async fn close(self) {
        self.quit.send_replace(true);
        let _ = tokio::time::timeout(CLOSE_WAIT, self.quit.closed()).await;
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn may_connect(peer: u32, owner: u32) -> bool {
    peer == owner
}

/// Answer one client's requests, each when its answer is ready, and tell it
/// what changed if it subscribed, until it leaves or vdrs quits.
async fn converse(
    mut stream: UnixStream,
    calls: mpsc::Sender<Call>,
    mut quit: watch::Receiver<bool>,
) {
    let (reader, mut writer) = stream.split();
    let mut reader = BufReader::new(reader);
    let mut subscription: Option<Subscription> = None;
    // a drop, when the client left, drops the reply channels: the app then
    // skips a command that waits
    let mut open = JoinSet::new();
    // no more requests and notifications, only the answers still open
    let mut last = false;
    // another event can interrupt a line that is half read
    let mut line = Vec::new();
    while !last || !open.is_empty() {
        let reads = !last && open.len() < OPEN_MAX;
        let mut limited = (&mut reader).take((LINE_MAX - line.len()) as u64);
        let changes = async {
            match &mut subscription {
                Some(s) => s.changes().await,
                None => std::future::pending().await,
            }
        };
        let out = tokio::select! {
            _ = quit.changed(), if !last => {
                last = true;
                continue;
            }
            Some(answered) = open.join_next() => {
                // only a panic, which the app shows
                let Ok((id, reply)) = answered else { return };
                let reply: Reply = reply;
                response(id, reply.map(|a| {
                    subscription = a.subscription.or(subscription.take());
                    a.result
                }))
            }
            changes = changes, if !last => match changes {
                Some(changes) => notification(changes),
                None => {
                    last = true;
                    continue;
                }
            },
            read = limited.read_until(b'\n', &mut line), if reads => {
                match read {
                    Ok(0) if line.is_empty() => {
                        last = true;
                        continue;
                    }
                    Ok(_) => {}
                    Err(_) => return,
                }
                // the rest of a longer line would read as requests
                last = line.len() == LINE_MAX && !line.ends_with(b"\n");
                let (id, sent) = if last {
                    let e = "the line is longer than 1 MiB";
                    (Value::Null, Err(RpcError::new(RpcError::INVALID_REQUEST, e)))
                } else {
                    let (id, request) = read_request(&line);
                    let sent = match request {
                        Ok(request) => send(request, &calls, quit.clone()).await,
                        Err(e) => Err(e),
                    };
                    (id, sent)
                };
                line.clear();
                match sent {
                    Ok(reply) => {
                        let quit = quit.clone();
                        open.spawn(async move { (id, wait(reply, quit).await) });
                        continue;
                    }
                    Err(e) => response(id, Err(e)),
                }
            }
            () = hung_up(&writer), if !reads => return,
        };
        if writer.write_all(out.as_bytes()).await.is_err() {
            return;
        }
    }
}

/// The client closed the connection, not only its sending side. A read tells
/// that too, but not while nothing reads.
async fn hung_up(writer: &WriteHalf<'_>) {
    // `ready` can't wait for this alone: a free buffer is ready as well
    while !writer.ready(Interest::WRITABLE).await.is_ok_and(|r| r.is_write_closed()) {
        tokio::time::sleep(HANG_UP_EVERY).await;
    }
}

/// vdrs quits, or another program has the terminal: the error for a request
/// that has no answer then. A command that got it did not run.
async fn stopped(mut quit: watch::Receiver<bool>) -> RpcError {
    let mut away = AWAY.subscribe();
    tokio::select! {
        _ = quit.wait_for(|q| *q) => RpcError::new(RpcError::QUIT, "vdrs quit"),
        _ = away.wait_for(|a| *a) => {
            RpcError::new(RpcError::AWAY, "another program has the terminal; ask again when it ends")
        }
    }
}

/// Hand `request` to the app. This keeps the requests of a client in order.
async fn send(
    request: Request,
    calls: &mpsc::Sender<Call>,
    quit: watch::Receiver<bool>,
) -> Result<oneshot::Receiver<Reply>, RpcError> {
    let (tx, rx) = oneshot::channel();
    tokio::select! {
        // first: no request goes to an app that is away
        biased;
        e = stopped(quit) => Err(e),
        sent = calls.send((request, tx)) => match sent {
            Ok(()) => Ok(rx),
            Err(_) => Err(RpcError::new(RpcError::QUIT, "vdrs quit")),
        }
    }
}

/// The app's answer to a request that [`send`] gave it.
async fn wait(mut reply: oneshot::Receiver<Reply>, quit: watch::Receiver<bool>) -> Reply {
    tokio::select! {
        // first: an `exec` that quits or starts `$EDITOR` was answered before that
        biased;
        r = &mut reply => r.unwrap_or_else(|_| Err(RpcError::new(RpcError::QUIT, "vdrs quit"))),
        e = stopped(quit) => reply.try_recv().unwrap_or(Err(e)),
    }
}

/// Where vdrs keeps its sockets: `$XDG_RUNTIME_DIR/vdrs`.
fn runtime_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty())?;
    Some(Path::new(&dir).join("vdrs"))
}

/// `vdrs --remote <method> [params]`: send one request and print the answer.
/// `subscribe` then prints what changed, until vdrs closes the connection.
/// Exits 0 with the result on stdout, 1 with the error object on stderr, and
/// 2 if no vdrs got the request.
pub fn call(server: Option<&Path>, method: &str, params: Option<&str>) -> ExitCode {
    match exchange(server, method, params) {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(error)) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
        Err(e) => {
            eprintln!("vdrs: --remote: {e}");
            ExitCode::from(2)
        }
    }
}

/// Print what the vdrs at `server` gives, or return its `error`.
fn exchange(
    server: Option<&Path>,
    method: &str,
    params: Option<&str>,
) -> Result<Result<(), Value>, String> {
    let params: Map<String, Value> = match (params, crate::app::plain_param(method)) {
        (None, _) => Map::new(),
        (Some(p), Some(name)) if !p.starts_with('{') => {
            [(name.to_string(), p.into())].into_iter().collect()
        }
        (Some(p), _) => {
            serde_json::from_str(p).map_err(|e| format!("params: a JSON object: {e}"))?
        }
    };
    let (path, mut stream) = connect(server)?;
    let lost = |e: std::io::Error| format!("{}: {e}", path.display());
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    stream.write_all(format!("{request}\n").as_bytes()).map_err(lost)?;
    let mut lines = std::io::BufReader::new(stream).lines();
    let mut next = || -> Result<Option<Value>, String> {
        let Some(line) = lines.next() else { return Ok(None) };
        let message = serde_json::from_str(&line.map_err(lost)?);
        message.map(Some).map_err(|e| format!("{}: {e}", path.display()))
    };
    let Some(mut answer) = next()? else {
        return Err(format!("{}: closed without an answer", path.display()));
    };
    if let Some(e) = answer.get_mut("error") {
        return Ok(Err(e.take()));
    }
    // a reader that left early (`| head`) is fine
    let mut read = writeln!(std::io::stdout(), "{}", answer["result"]).is_ok();
    while read && method == "subscribe" {
        let Some(notification) = next()? else { break };
        read = writeln!(std::io::stdout(), "{}", notification["params"]).is_ok();
    }
    Ok(Ok(()))
}

/// `server`, else `$VDRS_SOCKET`, else the only vdrs that listens in
/// [`runtime_dir`].
fn connect(server: Option<&Path>) -> Result<(PathBuf, blocking::UnixStream), String> {
    let named = server
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os(SOCKET_VAR).filter(|s| !s.is_empty()).map(PathBuf::from));
    if let Some(path) = named {
        return match blocking::UnixStream::connect(&path) {
            Ok(s) => Ok((path, s)),
            Err(e) => Err(format!("{}: {e}", path.display())),
        };
    }
    let files = runtime_dir().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten();
    let mut live: Vec<_> = files
        .filter_map(|f| {
            let path = f.ok()?.path();
            // a killed vdrs leaves a file that refuses
            let stream = blocking::UnixStream::connect(&path).ok()?;
            Some((path, stream))
        })
        .collect();
    match live.len() {
        0 => {
            Err("no vdrs listens; start one with --listen, or name it with --server=<path>".into())
        }
        1 => Ok(live.remove(0)),
        _ => {
            let mut paths: Vec<_> = live.iter().map(|(p, _)| p.display().to_string()).collect();
            paths.sort();
            Err(format!("several vdrs listen; pick one with --server=<path>: {}", paths.join(" ")))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn only_the_owner_connects() {
        assert!(may_connect(1000, 1000));
        assert!(!may_connect(1001, 1000));
        assert!(!may_connect(0, 1000));
    }

    #[test]
    fn the_socket_is_private_and_goes_with_its_listener() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let l = Listener::bind(Some(&path)).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        let e = Listener::bind(Some(&path)).err().unwrap();
        assert!(e.contains("another process listens"), "{e}");
        assert!(path.exists(), "a refused start keeps the other's socket");
        drop(l);
        assert!(!path.exists());
    }

    #[test]
    fn only_a_dead_socket_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let dead = dir.path().join("dead.sock");
        drop(blocking::UnixListener::bind(&dead).unwrap());
        assert!(dead.exists());
        Listener::bind(Some(&dead)).unwrap();
        let file = dir.path().join("sales.csv");
        std::fs::write(&file, "a\n1\n").unwrap();
        let e = Listener::bind(Some(&file)).err().unwrap();
        assert!(e.contains("not a socket"), "{e}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "a\n1\n");
    }

    #[test]
    fn a_long_path_names_the_limit() {
        let path = Path::new("/tmp").join("x".repeat(PATH_MAX));
        let e = Listener::bind(Some(&path)).err().unwrap();
        assert!(e.contains(&format!("the limit is {PATH_MAX}")), "{e}");
    }

    async fn ask(c: &mut BufReader<UnixStream>, line: &[u8]) -> Value {
        // a server that closes on a long line may do so before all of it is out
        let _ = c.write_all(line).await;
        let mut answer = String::new();
        c.read_line(&mut answer).await.unwrap();
        serde_json::from_str(&answer).unwrap()
    }

    /// While a program has the terminal, a request that waits and a new one
    /// both fail at once; after it, the same connection gets answers.
    #[tokio::test(flavor = "multi_thread")]
    async fn requests_fail_while_another_program_has_the_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let l = Listener::bind(Some(&path)).unwrap();
        let mut calls = l.serve().unwrap();
        let mut c = BufReader::new(UnixStream::connect(&path).await.unwrap());
        let state = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"state\"}\n";
        let waits = tokio::spawn(async move {
            let first = ask(&mut c, state).await;
            (first, c)
        });
        let (_, unanswered) = calls.recv().await.unwrap();
        let rt = tokio::runtime::Handle::current();
        let mut c = tokio::task::block_in_place(|| {
            crate::remote::while_away(|| {
                rt.block_on(async {
                    let (first, mut c) = waits.await.unwrap();
                    assert_eq!(first["error"]["code"], RpcError::AWAY);
                    let second = ask(&mut c, state).await;
                    assert_eq!(second["error"]["code"], RpcError::AWAY);
                    c
                })
            })
        });
        assert!(unanswered.is_closed());
        assert!(calls.try_recv().is_err(), "the second one never reached the app");
        let (answer, ()) = tokio::join!(ask(&mut c, state), async {
            let (r, reply) = calls.recv().await.unwrap();
            reply.send(Ok(json!(r.method).into())).unwrap();
        });
        assert_eq!(answer["result"], "state");
    }

    /// Lines on a connection to a listener whose app answers with the method.
    #[tokio::test]
    async fn a_connection_outlives_errors_but_not_a_long_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let l = Listener::bind(Some(&path)).unwrap();
        let mut calls = l.serve().unwrap();
        tokio::spawn(async move {
            while let Some((r, reply)) = calls.recv().await {
                if r.method == "hang" {
                    std::mem::forget(reply); // an app busy until it quits
                } else {
                    reply.send(Ok(json!(r.method).into())).unwrap();
                }
            }
        });
        let open = async || BufReader::new(UnixStream::connect(&path).await.unwrap());
        let mut c = open().await;
        assert_eq!(ask(&mut c, b"{\n").await["error"]["code"], RpcError::PARSE);
        let r = ask(&mut c, b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"state\"}\n").await;
        assert_eq!(r["result"], "state");
        let long = vec![b' '; LINE_MAX];
        assert_eq!(ask(&mut c, &long).await["error"]["code"], RpcError::INVALID_REQUEST);
        assert_eq!(c.read(&mut [0; 8]).await.unwrap(), 0, "closed");

        // quit: the open call gets its answer, the file goes
        let mut c = open().await;
        let hang = b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"hang\"}\n";
        let (r, ()) = tokio::join!(ask(&mut c, hang), async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            l.close().await;
        });
        assert_eq!((&r["id"], &r["error"]["code"]), (&json!(2), &json!(RpcError::QUIT)));
        assert!(!path.exists());
    }

    /// A connection to a listener whose app has the state `{"n": <number>}`.
    /// Send the numbers that follow through the `watch`.
    async fn subscribed(
        path: &Path,
        l: &Listener,
        count: Option<u64>,
    ) -> (BufReader<UnixStream>, watch::Sender<Arc<Value>>, Calls) {
        let mut calls = l.serve().unwrap();
        let states = watch::Sender::new(Arc::new(json!({"n": 0})));
        let mut c = BufReader::new(UnixStream::connect(path).await.unwrap());
        let subscribe = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"subscribe\"}\n";
        let (first, ()) = tokio::join!(ask(&mut c, subscribe), async {
            let (_, reply) = calls.recv().await.unwrap();
            let s = Subscription::new(states.subscribe(), None, count);
            reply.send(Ok(s.into())).unwrap();
        });
        assert_eq!(first["result"], json!({"n": 0}));
        (c, states, calls)
    }

    /// The next notification's `n`; `None` when the connection is closed.
    async fn next_n(c: &mut BufReader<UnixStream>) -> Option<Value> {
        let mut line = String::new();
        if c.read_line(&mut line).await.unwrap() == 0 {
            return None;
        }
        let mut v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!((&v["method"], v.get("id")), (&json!("changed"), None), "{v}");
        Some(v["params"]["n"].take())
    }

    #[tokio::test]
    async fn a_notification_does_not_break_a_half_read_request() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let l = Listener::bind(Some(&path)).unwrap();
        let (mut c, states, mut calls) = subscribed(&path, &l, None).await;
        c.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,").await.unwrap();
        // the server has the first half before the state changes
        tokio::time::sleep(Duration::from_millis(50)).await;
        states.send_replace(Arc::new(json!({"n": 1})));
        assert_eq!(next_n(&mut c).await, Some(json!(1)));
        c.write_all(b"\"method\":\"state\"}\n").await.unwrap();
        let (r, reply) = calls.recv().await.unwrap();
        // a change does not wait for the answer to an open request
        states.send_replace(Arc::new(json!({"n": 2})));
        assert_eq!(next_n(&mut c).await, Some(json!(2)));
        reply.send(Ok(json!(r.method).into())).unwrap();
        let answer = ask(&mut c, b"").await;
        assert_eq!((&answer["id"], &answer["result"]), (&json!(2), &json!("state")));
        l.close().await;
        assert_eq!(next_n(&mut c).await, None);
    }

    fn request(id: usize) -> Vec<u8> {
        format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"m{id}\"}}\n").into_bytes()
    }

    #[tokio::test]
    async fn answers_go_out_when_they_are_ready() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let l = Listener::bind(Some(&path)).unwrap();
        let mut calls = l.serve().unwrap();
        let mut c = BufReader::new(UnixStream::connect(&path).await.unwrap());
        for id in 0..=OPEN_MAX {
            c.write_all(&request(id)).await.unwrap();
        }
        let mut open = Vec::new();
        for id in 0..OPEN_MAX {
            let (r, reply) = calls.recv().await.unwrap();
            assert_eq!(r.method, format!("m{id}"), "in order");
            open.push(reply);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(calls.try_recv().is_err(), "over the limit");
        open.pop().unwrap().send(Ok(json!("last").into())).unwrap();
        let answer = ask(&mut c, b"").await;
        assert_eq!((&answer["id"], &answer["result"]), (&json!(OPEN_MAX - 1), &json!("last")));
        assert_eq!(calls.recv().await.unwrap().0.method, format!("m{OPEN_MAX}"));
    }

    /// Also at the limit, where nothing reads.
    #[tokio::test]
    async fn a_client_that_left_drops_its_requests() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let l = Listener::bind(Some(&path)).unwrap();
        let mut calls = l.serve().unwrap();
        for n in [1, OPEN_MAX] {
            let mut c = UnixStream::connect(&path).await.unwrap();
            let mut open = Vec::new();
            for id in 0..n {
                c.write_all(&request(id)).await.unwrap();
                open.push(calls.recv().await.unwrap().1);
            }
            drop(c);
            for reply in &mut open {
                tokio::time::timeout(Duration::from_secs(10), reply.closed()).await.unwrap();
            }
        }
    }

    /// `nc -N` closes its sending side after the request.
    #[tokio::test]
    async fn a_client_that_only_stops_sending_gets_its_answers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let l = Listener::bind(Some(&path)).unwrap();
        let mut calls = l.serve().unwrap();
        let mut c = BufReader::new(UnixStream::connect(&path).await.unwrap());
        c.write_all(&request(1)).await.unwrap();
        c.shutdown().await.unwrap();
        let (_, reply) = calls.recv().await.unwrap();
        tokio::time::sleep(HANG_UP_EVERY * 2).await;
        reply.send(Ok(json!("late").into())).unwrap();
        assert_eq!(ask(&mut c, b"").await["result"], "late");
        assert_eq!(c.read(&mut [0; 8]).await.unwrap(), 0, "closed");
    }

    #[tokio::test]
    async fn count_closes_the_connection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let l = Listener::bind(Some(&path)).unwrap();
        let (mut c, states, _calls) = subscribed(&path, &l, Some(2)).await;
        for n in 1..=2 {
            states.send_replace(Arc::new(json!({"n": n})));
            assert_eq!(next_n(&mut c).await, Some(json!(n)));
        }
        assert_eq!(next_n(&mut c).await, None);
        assert_eq!(states.receiver_count(), 0);
    }

    /// The states are larger than the socket's buffer, so the write to a
    /// client that doesn't read waits. It then skips to the newest state.
    #[tokio::test]
    async fn a_client_that_does_not_read_stops_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let l = Listener::bind(Some(&path)).unwrap();
        let (mut c, states, _calls) = subscribed(&path, &l, None).await;
        let big = "x".repeat(4 << 20);
        for n in 1..=5 {
            states.send_replace(Arc::new(json!({"n": n, "big": format!("{n}{big}")})));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(next_n(&mut c).await, Some(json!(1)));
        assert_eq!(next_n(&mut c).await, Some(json!(5)), "2 to 4 are skipped");
        states.send_replace(Arc::new(json!({"n": 6, "big": big})));
        tokio::time::sleep(Duration::from_millis(20)).await;
        let start = std::time::Instant::now();
        l.close().await;
        assert!(start.elapsed() < CLOSE_WAIT * 5, "{:?}", start.elapsed());
    }
}
