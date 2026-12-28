//! Both ends of the Unix socket.

use std::io::{BufRead, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net as blocking;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot, watch};

use super::{ADDRESS, AWAY, Call, Calls, RpcError, SOCKET_VAR, read_request, response};

/// The bytes a socket path can have: `sun_path` without its final NUL.
const PATH_MAX: usize = if cfg!(target_os = "linux") { 107 } else { 103 };

/// The longest request line, its newline included.
const LINE_MAX: usize = 1 << 20;

/// How long a quitting vdrs waits for its last answers to go out.
const CLOSE_WAIT: Duration = Duration::from_millis(200);

/// The socket of a vdrs that listens. A drop removes its file.
pub struct Listener {
    path: PathBuf,
    socket: blocking::UnixListener,
    /// The user the socket file belongs to: the only one who may connect.
    owner: u32,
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
        let mut listener = Self { path, socket, owner: 0, quit: watch::Sender::new(false) };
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

/// Answer one client's requests in turn, until it leaves or vdrs quits.
async fn converse(
    mut stream: UnixStream,
    calls: mpsc::Sender<Call>,
    mut quit: watch::Receiver<bool>,
) {
    let (reader, mut writer) = stream.split();
    let mut reader = BufReader::new(reader);
    let mut away = AWAY.subscribe();
    loop {
        let mut line = Vec::new();
        let mut limited = (&mut reader).take(LINE_MAX as u64);
        tokio::select! {
            _ = quit.changed() => return,
            read = limited.read_until(b'\n', &mut line) => match read {
                Ok(1..) => {}
                Ok(0) | Err(_) => return,
            },
        }
        // the rest of a longer line would read as requests
        let too_long = line.len() == LINE_MAX && !line.ends_with(b"\n");
        let answer = if too_long {
            let e = RpcError::new(RpcError::INVALID_REQUEST, "the line is longer than 1 MiB");
            response(Value::Null, Err(e))
        } else {
            let (id, request) = read_request(&line);
            let reply = match request {
                Ok(request) => {
                    let (tx, rx) = oneshot::channel();
                    let asked = async {
                        calls.send((request, tx)).await.ok()?;
                        rx.await.ok()
                    };
                    let gone = || Err(RpcError::new(RpcError::QUIT, "vdrs quit"));
                    let left = async { away.wait_for(|a| *a).await.is_ok() };
                    tokio::select! {
                        // `left` before `asked`: no request goes to an app that is away
                        biased;
                        _ = quit.changed() => gone(),
                        _ = left => {
                            let e = "another program has the terminal; ask again when it ends";
                            Err(RpcError::new(RpcError::AWAY, e))
                        }
                        r = asked => r.unwrap_or_else(gone),
                    }
                }
                Err(e) => Err(e),
            };
            response(id, reply)
        };
        if writer.write_all(answer.as_bytes()).await.is_err() || too_long || *quit.borrow() {
            return;
        }
    }
}

/// Where vdrs keeps its sockets: `$XDG_RUNTIME_DIR/vdrs`.
fn runtime_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty())?;
    Some(Path::new(&dir).join("vdrs"))
}

/// `vdrs --remote <method> [params]`: send one request and print the answer.
/// Exits 0 with the result on stdout, 1 with the error object on stderr, and
/// 2 if no vdrs got the request.
pub fn call(server: Option<&Path>, method: &str, params: Option<&str>) -> ExitCode {
    match exchange(server, method, params) {
        Ok(Ok(result)) => {
            // a reader that left early (`| head`) is fine
            let _ = writeln!(std::io::stdout(), "{result}");
            ExitCode::SUCCESS
        }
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

/// The `result`, or the `error`, that the vdrs at `server` gives.
fn exchange(
    server: Option<&Path>,
    method: &str,
    params: Option<&str>,
) -> Result<Result<Value, Value>, String> {
    let params: Map<String, Value> = match params {
        None => Map::new(),
        Some(p) => serde_json::from_str(p).map_err(|e| format!("params: a JSON object: {e}"))?,
    };
    let (path, mut stream) = connect(server)?;
    let lost = |e: std::io::Error| format!("{}: {e}", path.display());
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    stream.write_all(format!("{request}\n").as_bytes()).map_err(lost)?;
    let mut line = String::new();
    std::io::BufReader::new(stream).read_line(&mut line).map_err(lost)?;
    if line.is_empty() {
        return Err(format!("{}: closed without an answer", path.display()));
    }
    let mut answer: Value =
        serde_json::from_str(&line).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(match answer.get_mut("error") {
        Some(e) => Err(e.take()),
        None => Ok(answer["result"].take()),
    })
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
            reply.send(Ok(json!(r.method))).unwrap();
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
                    reply.send(Ok(json!(r.method))).unwrap();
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
}
