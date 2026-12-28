//! `:addcol-shell` (S-99): one shell command per row, its cells as arguments.

use std::collections::HashSet;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Commands that run at once (VisiData's `max_threads`).
const WORKERS: usize = 10;

/// A command with its cell references replaced by positional parameters.
#[derive(Debug, PartialEq)]
pub struct Template {
    /// The `sh` text: column `columns[i]` is `${i+1}`.
    pub script: String,
    pub columns: Vec<String>,
}

/// The quotes around a point of a command.
#[derive(Clone, Copy, PartialEq)]
enum Quote {
    /// Plain text, or inside `$( )`, `( )` or backticks.
    None,
    Double,
    /// `$(( ))`: `sh` takes no quotes there.
    Arith,
}

impl Template {
    /// `$name` and `${two words}` become the cell of that column. Text in
    /// single quotes stays as it is, for `awk '{print $1}'`. A name that is
    /// no column stays for the shell if `is_env` knows it; else it's an error.
    ///
    /// The cells never join the command text, so a wrong guess about the
    /// quotes can split a value into words but can't run it.
    pub fn parse(
        command: &str,
        is_column: impl Fn(&str) -> bool,
        is_env: impl Fn(&str) -> bool,
    ) -> Result<Self, String> {
        let mut out = Self { script: String::new(), columns: Vec::new() };
        // each open quote or bracket, with the text that closes it
        let mut open: Vec<(Quote, &str)> = Vec::new();
        let mut rest = command;
        while let Some(c) = rest.chars().next() {
            let quote = open.last().map_or(Quote::None, |o| o.0);
            let mut take = c.len_utf8();
            if let Some((_, end)) = open.last().filter(|(_, end)| rest.starts_with(end)) {
                take = end.len();
                open.pop();
            } else if c == '\\' {
                take += rest[take..].chars().next().map_or(0, char::len_utf8);
            } else if c == '\'' && quote == Quote::None {
                take = rest[1..].find('\'').map_or(rest.len(), |i| i + 2);
            } else if c == '"' {
                open.push((Quote::Double, "\""));
            } else if c == '`' {
                open.push((Quote::None, "`"));
            } else if rest.starts_with("$((") {
                take = 3;
                open.push((Quote::Arith, "))"));
            } else if rest.starts_with("$(") {
                take = 2;
                open.push((Quote::None, ")"));
            } else if c == '(' && quote != Quote::Double {
                open.push((quote, ")"));
            } else if c == '$'
                && let Some((name, len)) = reference(rest)
            {
                take = len;
                if is_column(name) {
                    let i = out.columns.iter().position(|c| c == name).unwrap_or_else(|| {
                        out.columns.push(name.to_string());
                        out.columns.len() - 1
                    });
                    let n = i + 1;
                    out.script += &match quote {
                        Quote::None => format!("\"${{{n}}}\""),
                        Quote::Double | Quote::Arith => format!("${{{n}}}"),
                    };
                    rest = &rest[take..];
                    continue;
                }
                // `${HOME%/}`, `${#HOME}`: the shell's own forms
                let var = name.trim_start_matches(['#', '!']);
                let var = &var[..word_len(var)];
                if !is_env(var) {
                    return Err(format!("no column or environment variable: {name}"));
                }
            }
            out.script += &rest[..take];
            rest = &rest[take..];
        }
        Ok(out)
    }
}

fn word_len(s: &str) -> usize {
    s.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(s.len())
}

/// The name in the `$name` or `${name}` that `s` starts with, and the length
/// of the whole reference. `None` for `$?`, `$$` and a lone `$`.
fn reference(s: &str) -> Option<(&str, usize)> {
    if let Some(inner) = s.strip_prefix("${") {
        let end = inner.find('}')?;
        let name = &inner[..end];
        return name.contains(char::is_alphanumeric).then_some((name, end + 3));
    }
    let n = word_len(&s[1..]);
    (n > 0).then(|| (&s[1..=n], n + 1))
}

/// The commands of one job: kills them and stops new ones when dropped.
pub struct KillOnDrop(Arc<Running>);

/// What the workers of one job share.
#[derive(Default)]
pub struct Running {
    state: Mutex<State>,
    /// Wakes workers that wait for their start time.
    stop: Condvar,
}

#[derive(Default)]
struct State {
    stopped: bool,
    /// Commands not reaped yet, each the leader of its process group.
    pids: HashSet<u32>,
    /// No command starts before this.
    next_start: Option<Instant>,
}

impl KillOnDrop {
    pub fn new() -> (Self, Arc<Running>) {
        let running = Arc::new(Running::default());
        (Self(running.clone()), running)
    }
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.stopped = true;
        kill(state.pids.iter());
        self.0.stop.notify_all();
    }
}

/// Kill the process groups `pids` lead.
fn kill<'a>(pids: impl Iterator<Item = &'a u32>) {
    let groups: Vec<String> = pids.map(|p| format!("-{p}")).collect();
    if !groups.is_empty() {
        let mut sh = Command::new("sh");
        sh.args(["-c", "kill -s KILL -- \"$@\"", "sh"]).args(groups);
        let _ = sh.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

impl Running {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Run `script` once per item of `rows`, the item's texts as `$1`, `$2`…
    /// `Ok`: the standard output without its last line break. `Err`: the
    /// first line of standard error, or the exit status. Commands start at
    /// least `delay` apart.
    pub fn run(
        &self,
        script: &str,
        rows: &[Vec<String>],
        delay: Duration,
    ) -> Result<Vec<Result<String, String>>, String> {
        let next = AtomicUsize::new(0);
        let work = || {
            let mut done = Vec::new();
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(args) = rows.get(i) else { return Some(done) };
                self.wait_turn(delay)?;
                done.push((i, self.run_one(script, args)));
            }
        };
        let done = std::thread::scope(|sc| {
            let workers: Vec<_> = (0..WORKERS.min(rows.len())).map(|_| sc.spawn(work)).collect();
            workers.into_iter().map(|w| w.join().ok().flatten()).collect::<Option<Vec<_>>>()
        });
        let mut done = done.ok_or("stopped")?.concat();
        done.sort_by_key(|(i, _)| *i);
        Ok(done.into_iter().map(|(_, r)| r).collect())
    }

    /// Wait until the next command may start; `None` once the job stopped.
    fn wait_turn(&self, delay: Duration) -> Option<()> {
        let mut state = self.lock();
        if !delay.is_zero() {
            let now = Instant::now();
            let at = state.next_start.map_or(now, |t| t.max(now));
            state.next_start = Some(at + delay);
            state = self
                .stop
                .wait_timeout_while(state, at - now, |s| !s.stopped)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        (!state.stopped).then_some(())
    }

    fn run_one(&self, script: &str, args: &[String]) -> Result<String, String> {
        let mut cmd = crate::remote::command("sh");
        cmd.args(["-c", script, "sh"]).args(args);
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        // its own group, so a stop also kills what the command started
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let child = cmd.spawn().map_err(|e| e.to_string())?;
        let pid = child.id();
        {
            let mut state = self.lock();
            state.pids.insert(pid);
            if state.stopped {
                kill([pid].iter());
            }
        }
        let out = child.wait_with_output();
        self.lock().pids.remove(&pid);
        let out = out.map_err(|e| e.to_string())?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let line = err.lines().find(|l| !l.trim().is_empty());
            return Err(line.map_or_else(|| out.status.to_string(), String::from));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let text = text.strip_suffix('\n').unwrap_or(&text);
        Ok(text.strip_suffix('\r').unwrap_or(text).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(command: &str) -> Result<(String, Vec<String>), String> {
        let column = |n: &str| ["x", "two words", "1"].contains(&n);
        Template::parse(command, column, |n| n == "HOME").map(|t| (t.script, t.columns))
    }

    #[test]
    fn references_become_quoted_parameters() {
        for (command, script) in [
            ("echo $x", r#"echo "${1}""#),
            ("echo $x$x.txt", r#"echo "${1}""${1}".txt"#),
            (r#"echo "a $x b""#, r#"echo "a ${1} b""#),
            (r#"echo "$(echo $x) $x""#, r#"echo "$(echo "${1}") ${1}""#),
            (r#"echo "`echo $x`""#, r#"echo "`echo "${1}"`""#),
            ("echo $(( ($x + 1) * 2 ))", "echo $(( (${1} + 1) * 2 ))"),
            (r"echo \$x $x", r#"echo \$x "${1}""#),
            ("awk '{print $1, $y}' $x", r#"awk '{print $1, $y}' "${1}""#),
            (r#"echo "it's $x""#, r#"echo "it's ${1}""#),
            ("echo é$x", r#"echo é"${1}""#),
            ("(echo $x)", r#"(echo "${1}")"#),
        ] {
            assert_eq!(parse(command), Ok((script.into(), vec!["x".into()])), "{command}");
        }
        assert_eq!(
            parse("echo ${two words} $x $1").unwrap(),
            (
                r#"echo "${1}" "${2}" "${3}""#.into(),
                vec!["two words".into(), "x".into(), "1".into()]
            )
        );
        for same in ["ls $HOME ${HOME%/} ${#HOME} $? $$ $", "echo 'open", "echo \\"] {
            assert_eq!(parse(same), Ok((same.into(), vec![])));
        }
    }

    #[test]
    fn unknown_names_are_errors() {
        for (command, name) in [("echo $nope", "nope"), ("echo ${x%.txt}", "x%.txt"), ("$2", "2")] {
            let want = format!("no column or environment variable: {name}");
            assert_eq!(parse(command), Err(want), "{command}");
        }
    }

    #[test]
    fn results_keep_row_order_and_failures() {
        let (_kill, running) = KillOnDrop::new();
        let rows: Vec<Vec<String>> = (0..30).map(|i| vec![i.to_string()]).collect();
        let script = r#"[ "$1" != 7 ] || { echo; echo bad >&2; exit 3; }; echo "$1"; echo"#;
        let got = running.run(script, &rows, Duration::ZERO).unwrap();
        for (i, r) in got.iter().enumerate() {
            let want = if i == 7 { Err("bad".to_string()) } else { Ok(format!("{i}\n")) };
            assert_eq!(*r, want);
        }
        let quiet = running.run("exit 3", &rows[..1], Duration::ZERO).unwrap();
        assert!(quiet[0].as_ref().is_err_and(|e| e.contains('3')), "{quiet:?}");
    }

    #[test]
    fn delay_spaces_the_starts() {
        let (_kill, running) = KillOnDrop::new();
        let start = Instant::now();
        running.run(":", &vec![vec![]; 4], Duration::from_millis(50)).unwrap();
        assert!(start.elapsed() >= Duration::from_millis(150), "{:?}", start.elapsed());
    }

    /// A drop kills the commands and what they started, and starts no more.
    #[test]
    fn a_drop_kills_the_commands() {
        let dir = tempfile::tempdir().unwrap();
        let mark = dir.path().join("mark").to_string_lossy().into_owned();
        let (kill, running) = KillOnDrop::new();
        let rows = vec![vec![mark.clone()]; 50];
        let start = Instant::now();
        std::thread::scope(|sc| {
            let job = sc.spawn(|| {
                running.run("echo >> \"$1\"; sleep 60; echo late", &rows, Duration::ZERO)
            });
            while std::fs::read(&mark).map_or(0, |b| b.len()) < WORKERS {
                std::thread::sleep(Duration::from_millis(5));
            }
            drop(kill);
            assert!(job.join().unwrap().is_err());
        });
        assert!(start.elapsed() < Duration::from_secs(30));
        assert_eq!(std::fs::read(&mark).unwrap().len(), WORKERS);
    }
}
