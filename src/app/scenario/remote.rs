//! S-95: what the agent socket answers. `tests/remote.rs` covers the socket.

use serde_json::{Value, json};

use super::*;
use crate::app::remote::PUBLISH_EVERY;
use crate::remote::{Reply, Request, RpcError, Subscription};

fn ask(h: &mut Harness, method: &str, params: Value) -> tokio::sync::oneshot::Receiver<Reply> {
    let Value::Object(params) = params else { panic!("params: an object") };
    let (tx, rx) = tokio::sync::oneshot::channel();
    h.app.on_rpc((Request { method: method.into(), params }, tx));
    rx
}

async fn call(h: &mut Harness, method: &str, params: Value) -> Reply {
    ask(h, method, params).await.unwrap()
}

async fn rpc(h: &mut Harness, method: &str, params: Value) -> Result<Value, RpcError> {
    call(h, method, params).await.map(|a| a.result)
}

async fn subscribe(h: &mut Harness, params: Value) -> Subscription {
    call(h, "subscribe", params).await.unwrap().subscription.unwrap()
}

/// What `s` is told once the last draw is due, as the tick of `App::run`
/// sends it; null if nothing.
async fn changes(h: &mut Harness, s: &mut Subscription) -> Value {
    tokio::time::sleep(PUBLISH_EVERY).await;
    h.app.publish_state();
    tokio::select! {
        biased;
        n = s.next() => n.unwrap().params,
        () = std::future::ready(()) => Value::Null,
    }
}

async fn code(h: &mut Harness, method: &str, params: Value) -> i32 {
    rpc(h, method, params).await.unwrap_err().code
}

async fn topics(h: &mut Harness, topic: &str) -> Vec<Value> {
    let help = rpc(h, "help", json!({"topic": topic})).await.unwrap();
    help["topics"].as_array().unwrap().clone()
}

const SALES: &[u8] = b"id,city,amt\n3,Oslo,1.5\n1,,2\n2,Rome,x\n";

#[tokio::test(flavor = "multi_thread")]
async fn help_starts_short_and_explains_a_topic() {
    let mut h = csv(SALES).await;
    let all = rpc(&mut h, "help", json!({})).await.unwrap();
    let commands = all["commands"].as_array().unwrap();
    assert!(commands.contains(&json!("filter-expr")), "{all}");
    assert!(all["text"].as_str().unwrap().contains("never follow"));
    assert!(all.to_string().len() < 13_000, "{} bytes", all.to_string().len());

    let sort = topics(&mut h, "sort").await;
    assert_eq!(sort[0]["kind"], "command");
    assert!(sort[0]["usage"].as_str().unwrap().starts_with(":sort "), "{sort:?}");
    // an action without a key still says how to run it, and that works
    let accepted = crate::exline::command_names();
    for name in all["actions"].as_array().unwrap() {
        let name = name.as_str().unwrap();
        assert!(accepted.iter().any(|n| n.replace('_', "-") == name), ":{name}");
    }
    assert_eq!(topics(&mut h, "dedupe-rows").await[0]["usage"], ":dedupe-rows");
    // a key finds what it runs, a name takes `_` and `:`, a word searches
    let by_key = topics(&mut h, "[").await;
    assert!(by_key[0]["keys"]["["].is_string(), "{by_key:?}");
    assert_eq!(topics(&mut h, ":filter_expr").await, topics(&mut h, "filter-expr").await);
    assert!(topics(&mut h, "frequency").await.len() > 1);
    for bad in ["no such thing", "", ":"] {
        assert_eq!(code(&mut h, "help", json!({"topic": bad})).await, RpcError::INVALID_PARAMS);
    }
}

/// `help` describes each parameter as the method takes it: its default and
/// its limits work, and one past a limit doesn't.
#[tokio::test(flavor = "multi_thread")]
async fn help_describes_the_methods_as_they_are() {
    let mut h = csv(SALES).await;
    let all = rpc(&mut h, "help", json!({})).await.unwrap();
    assert_eq!(all["api"], json!({"level": 1, "compatible": 1}));
    let methods = all["methods"].as_object().unwrap();
    assert_eq!(
        methods.keys().collect::<Vec<_>>(),
        ["help", "state", "rows", "subscribe", "exec", "input"]
    );
    let limit = json!({
        "type": "integer", "min": 0, "max": 1000, "default": 50, "text": "rows to read"
    });
    assert_eq!(methods["rows"]["params"]["limit"], limit);
    // `exec` and `input` have their own tests
    for (method, about) in methods.iter().filter(|(m, _)| *m != "exec" && *m != "input") {
        rpc(&mut h, method, json!({})).await.unwrap();
        assert_eq!(code(&mut h, method, json!({"nope": 1})).await, RpcError::INVALID_PARAMS);
        for (name, p) in about["params"].as_object().unwrap() {
            let (good, bad) = match p["type"].as_str().unwrap() {
                "integer" => {
                    let good = p.get("default").or(p.get("min")).unwrap();
                    let past = p.get("max").map(|m| json!(m.as_u64().unwrap() + 1));
                    let bad = [Some(json!(-1)), Some(json!("1")), past];
                    (vec![good.clone(), p.get("max").unwrap_or(good).clone()], bad)
                }
                "boolean" => (vec![json!(true), json!(false)], [Some(json!("true")), None, None]),
                "string" => (vec![json!("sort")], [Some(json!(1)), None, None]),
                "list of strings" => {
                    (vec![json!(["id"])], [Some(json!([])), Some(json!([1])), None])
                }
                other => panic!("{method} {name}: {other}"),
            };
            // null is as if it weren't there
            for v in good.into_iter().chain([Value::Null]) {
                let r = rpc(&mut h, method, json!({name: v})).await;
                assert!(r.is_ok(), "{method} {name}={v}: {r:?}");
            }
            for v in bad.into_iter().flatten() {
                let e = rpc(&mut h, method, json!({name: v})).await.unwrap_err();
                assert!(e.message.starts_with(&format!("{name}: ")), "{method} {v}: {e:?}");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn help_knows_the_users_commands_but_not_the_seed() {
    let mut h = csv(SALES).await;
    h.load_lua(
        r#"vd.option("fake_seed", "s3cret")
           vd.command("tidy-up", function() end, { help = "Trim every name" })"#,
    );
    let tidy = topics(&mut h, "tidy-up").await;
    assert_eq!(tidy[0]["text"], "Trim every name");
    let seed = topics(&mut h, "fake_seed").await;
    assert_eq!((&seed[0]["kind"], seed[0].get("value")), (&json!("option"), None));
    let every = rpc(&mut h, "help", json!({"topic": "seed"})).await.unwrap();
    assert!(!every.to_string().contains("s3cret"));
}

#[tokio::test(flavor = "multi_thread")]
async fn state_is_what_the_user_sees() {
    let mut h = csv(SALES).await;
    h.keys("# s j l").await;
    h.ex("sort -id").await;
    h.ex("filter city o").await;
    h.keys("l -").await;
    let state = rpc(&mut h, "state", json!({})).await.unwrap();
    let active = &state["active"];
    let sheet = h.app.sheets.active();
    assert_eq!(state["sheets"].as_array().unwrap().last().unwrap()["id"], sheet.id);
    assert_eq!(active["columns"][0], json!({"name": "id", "dtype": "i64", "hidden": false}));
    assert_eq!(active["columns"][2]["hidden"], true, "{active}");
    assert_eq!(active["sort"], json!([{"column": "id", "desc": true}]));
    assert_eq!(active["filter"], json!(["city~o"]));
    assert_eq!(active["selected"], 1);
    let row = active["cursor"]["row"].as_u64().unwrap();
    assert!(h.screen().contains(&format!(" row {row}/")), "{active}\n{}", h.screen());
    assert_eq!(active["cursor"]["column"], h.current_column());
}

#[tokio::test(flavor = "multi_thread")]
async fn rows_are_the_cells_on_the_screen() {
    let mut h = csv(SALES).await;
    h.keys("# l l %").await;
    let all = rpc(&mut h, "rows", json!({})).await.unwrap();
    assert_eq!(all["columns"], json!(["id", "city", "amt"]));
    let shown = json!([["3", "Oslo", "1.5"], ["1", null, "2.0"], ["2", "Rome", "#ERR"]]);
    assert_eq!(all["rows"], shown);
    assert_eq!((&all["offset"], &all["total"]), (&json!(0), &json!(3)));
    h.ex("sort id").await;
    let some = json!({"columns": ["city", "id"], "offset": 1, "limit": 5});
    let some = rpc(&mut h, "rows", some).await.unwrap();
    assert_eq!(some["rows"], json!([["Rome", "2"], ["Oslo", "3"]]));
    let past = rpc(&mut h, "rows", json!({"offset": 9})).await.unwrap();
    assert_eq!(past["rows"], json!([]));
    for selected in [false, true] {
        let last = json!({"offset": i64::MAX, "selected": selected});
        assert_eq!(rpc(&mut h, "rows", last).await.unwrap()["rows"], json!([]));
        let wraps = json!({"offset": u64::MAX, "selected": selected});
        assert_eq!(code(&mut h, "rows", wraps).await, RpcError::INVALID_PARAMS);
    }
}

/// pandas writes its index without a name; error rows use the same name.
#[tokio::test(flavor = "multi_thread")]
async fn a_column_without_a_name_is_a_column() {
    let mut h = csv(b",id\nx,1\ny,2\n").await;
    let state = rpc(&mut h, "state", json!({})).await.unwrap();
    let first = json!({"name": "", "dtype": "str", "hidden": false});
    assert_eq!(state["active"]["columns"][0], first);
    let all = rpc(&mut h, "rows", json!({})).await.unwrap();
    assert_eq!(all["columns"], json!(["", "id"]));
    assert_eq!(all["rows"], json!([["x", "1"], ["y", "2"]]));
    let one = rpc(&mut h, "rows", json!({"columns": [""]})).await.unwrap();
    assert_eq!(one["rows"], json!([["x"], ["y"]]));
}

#[tokio::test(flavor = "multi_thread")]
async fn rows_far_down_leave_the_view_alone() {
    let mut h = Harness::new(20_000).await;
    h.ex("sort -id").await;
    let (before, window) = (h.screen(), h.app.sheets.active().view.window_offset);
    let far = json!({"offset": 15_000, "limit": 1000, "columns": ["id"]});
    let far = rpc(&mut h, "rows", far).await.unwrap();
    let rows = far["rows"].as_array().unwrap();
    assert_eq!((rows.len(), &far["total"]), (1000, &json!(20_000)));
    let id = |v: &Value| v[0].as_str().unwrap().replace(',', "").parse::<i64>().unwrap();
    assert_eq!(id(&rows[0]) - id(&rows[999]), 999);
    h.app.draw(&mut h.term).unwrap();
    assert_eq!((h.screen(), h.app.sheets.active().view.window_offset), (before, window));
}

#[tokio::test(flavor = "multi_thread")]
async fn rows_can_be_the_selected_ones() {
    let mut h = csv(SALES).await;
    let none = rpc(&mut h, "rows", json!({"selected": true})).await.unwrap();
    assert_eq!((&none["rows"], &none["total"]), (&json!([]), &json!(0)));
    h.keys("s j j s").await;
    h.ex("sort id").await;
    let ask = json!({"selected": true, "columns": ["id"]});
    let two = rpc(&mut h, "rows", ask.clone()).await.unwrap();
    assert_eq!((&two["rows"], &two["total"]), (&json!([["2"], ["3"]]), &json!(2)));
    // a selected row that the filter hides is not in the view
    h.ex("filter city Rome").await;
    let one = rpc(&mut h, "rows", ask).await.unwrap();
    assert_eq!((&one["rows"], &one["total"]), (&json!([["2"]]), &json!(1)));
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_calls_say_what_is_wrong() {
    let mut h = csv(SALES).await;
    h.ex("hide city").await;
    assert_eq!(code(&mut h, "eval", json!({})).await, RpcError::NO_METHOD);
    for method in ["rows", "state"] {
        assert_eq!(code(&mut h, method, json!({"sheet": 99})).await, RpcError::NO_SHEET);
    }
    let bad = [
        ("rows", json!({"columns": ["nope"]})),
        ("rows", json!({"columns": ["city"]})),
        ("rows", json!({"columns": []})),
        ("rows", json!({"columns": "id"})),
        ("rows", json!({"limit": -1})),
        ("rows", json!({"limit": 1001})),
        ("rows", json!({"selected": 1})),
        ("rows", json!({"timeout_ms": 0})),
        ("rows", json!({"ofset": 3})),
        ("state", json!({"shet": 0})),
    ];
    for (method, params) in bad {
        let e = rpc(&mut h, method, params.clone()).await.unwrap_err();
        assert_eq!(e.code, RpcError::INVALID_PARAMS, "{params}: {e:?}");
    }
    let hidden = rpc(&mut h, "rows", json!({"columns": ["city"]})).await.unwrap_err();
    assert_eq!(hidden.message, "the column is hidden: city");
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_rows_time_out() {
    let mut h = Harness::new(50_000).await;
    h.ex("sort -name").await;
    let ask = json!({"selected": true, "limit": 1000, "timeout_ms": 1});
    let e = rpc(&mut h, "rows", ask).await.unwrap_err();
    assert_eq!(e.code, RpcError::TIMEOUT, "{e:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn error_rows_show_in_every_column_but_their_mark_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.jsonl");
    std::fs::write(&path, "{\"a\": 1}\n3\n").unwrap();
    let mut h = csv(SALES).await;
    h.ex(&format!("open {}", path.display())).await;
    let all = rpc(&mut h, "rows", json!({"columns": ["a"]})).await.unwrap();
    assert_eq!(all["rows"], json!([["1"], ["#ERR"]]));
    let state = rpc(&mut h, "state", json!({})).await.unwrap();
    assert_eq!(state["active"]["columns"].as_array().unwrap().len(), 1, "{state}");
}

/// Each change on the screen gives a subscriber the keys it changed.
#[tokio::test(flavor = "multi_thread")]
async fn a_subscriber_hears_what_the_user_does() {
    let keys = |v: &Value| -> Vec<String> {
        v.as_object().into_iter().flatten().map(|(k, _)| k.clone()).collect()
    };
    let mut h = csv(SALES).await;
    let mut s = subscribe(&mut h, json!({})).await;
    let source = h.app.sheets.active().id;
    let steps: [(&str, &[&str]); 9] = [
        ("j", &["cursor", "id"]),
        ("l", &["cursor", "id"]),
        ("s", &["cursor", "selected", "id"]),
        ("e <C-u> 9 <CR>", &["data", "id"]),
        ("U", &["data", "id"]),
        ("[", &["cursor", "sort", "id"]),
        ("-", &["cursor", "columns", "id"]),
        // an open prompt changes only `mode`, beside `active`
        ("|", &["id"]),
        ("<Esc>", &["id"]),
    ];
    for (ks, want) in steps {
        h.keys(ks).await;
        let c = changes(&mut h, &mut s).await;
        assert_eq!(keys(&c["active"]), want, "{ks}: {c}");
    }
    h.ex("filter city o").await;
    let c = changes(&mut h, &mut s).await;
    assert_eq!(
        (keys(&c), &c["active"]["filter"]),
        (names(&["sheets", "active"]), &json!(["city~o"]))
    );

    // another active sheet: the whole of it, and the same on the way back
    h.keys("F").await;
    for sheets in [2, 1] {
        let c = changes(&mut h, &mut s).await;
        let state = rpc(&mut h, "state", json!({})).await.unwrap();
        assert_eq!(c["sheets"].as_array().unwrap().len(), sheets, "{c}");
        assert_eq!(c["active"], state["active"]);
        assert_eq!(c["active"]["id"] == source, sheets == 1, "{c}");
        if sheets == 2 {
            h.keys("q").await;
        }
    }
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subscriber_watches_only_the_keys_it_names() {
    let mut h = csv(SALES).await;
    let e = rpc(&mut h, "subscribe", json!({"only": ["selected", "nope"]})).await.unwrap_err();
    assert_eq!(e.code, RpcError::INVALID_PARAMS);
    assert!(e.message.contains("nope") && e.message.contains("cursor"), "{e:?}");

    let mut s = subscribe(&mut h, json!({"only": ["selected"], "count": 1})).await;
    h.keys("j").await;
    assert_eq!(changes(&mut h, &mut s).await, Value::Null);
    h.keys("s").await;
    assert_eq!(changes(&mut h, &mut s).await, json!({"active": {"selected": 1, "id": 0}}));
    assert_eq!(s.next().await, None, "`count` is reached");
}

/// A key that the user bound calls the client that listens (S-112).
#[tokio::test(flavor = "multi_thread")]
async fn a_lua_function_sends_an_event() {
    let mut h = csv(SALES).await;
    h.load_lua(
        r#"vd.bind("sheet", "<F9>", function()
             local s = vd.sheet()
             local data = { city = s.value, columns = s.column_names, row = s.cursor.row }
             vd.toast("heard by " .. vd.rpcnotify("review", data))
           end)
           vd.command("bad", function(what)
             local loop = {}; loop.loop = loop
             local bad = { fn = print, loop = loop, hole = { 1, nil, 3 }, mixed = { 1, a = 2 },
               nan = 0 / 0, bytes = "\xff" }
             vd.rpcnotify("review", bad[what])
           end)"#,
    );
    h.keys("l <F9>").await;
    assert_eq!(h.app.toast.as_deref(), Some("heard by 0"));
    let mut s = subscribe(&mut h, json!({"events": ["review"]})).await;
    let mut other = subscribe(&mut h, json!({"events": ["other"]})).await;
    h.keys("<F9>").await;
    assert_eq!(h.app.toast.as_deref(), Some("heard by 1"));
    let data = json!({"city": "Oslo", "columns": ["id", "city", "amt"], "row": 1});
    let event = json!({"name": "review", "data": data});
    assert_eq!(changes(&mut h, &mut s).await, event);
    for bad in ["fn", "loop", "hole", "mixed", "nan", "bytes"] {
        h.ex(&format!("bad {bad}")).await;
        let toast = h.app.toast.clone().unwrap_or_default();
        assert!(toast.contains("vd.rpcnotify: data: "), "{bad}: {toast}");
    }
    assert_eq!(changes(&mut h, &mut s).await, Value::Null);
    assert_eq!(changes(&mut h, &mut other).await, Value::Null);
}

/// A burst of draws gives at most one state per [`PUBLISH_EVERY`], and the
/// tick sends the last one.
#[tokio::test(flavor = "multi_thread")]
async fn the_last_state_of_a_burst_is_sent() {
    let mut h = Harness::new(50).await;
    let mut s = subscribe(&mut h, json!({"only": ["cursor"]})).await;
    h.keys("j j j j j j j j j").await;
    let c = changes(&mut h, &mut s).await;
    assert_eq!(c["active"]["cursor"]["row"], 10, "{c}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subscriber_hears_a_tailed_file_grow() {
    use std::io::Write;
    let mut h = Harness::new(3).await;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.jsonl");
    std::fs::write(&p, "{\"a\":1}\n").unwrap();
    h.ex(&format!("tail {}", p.display())).await;
    let mut s = subscribe(&mut h, json!({"only": ["data", "rows"]})).await;
    let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
    writeln!(f, "{{\"a\":2}}").unwrap();
    drop(f);
    h.app.on_tail_tick();
    h.pump().await;
    let c = changes(&mut h, &mut s).await;
    assert_eq!(c["active"]["rows"], 2, "{c}");
    assert!(c["active"]["data"].is_number(), "{c}");
}

/// Send `exec`; `h.pump` runs it, as the loop of `App::run` does.
fn send(h: &mut Harness, command: &str) -> tokio::sync::oneshot::Receiver<Reply> {
    ask(h, "exec", json!({"command": command}))
}

async fn exec(h: &mut Harness, command: &str) -> Result<Value, RpcError> {
    let rx = send(h, command);
    h.pump().await;
    rx.await.unwrap().map(|a| a.result)
}

async fn may_exec() -> Harness {
    let mut h = csv(SALES).await;
    h.app.execs.allowed = true;
    h
}

#[tokio::test(flavor = "multi_thread")]
async fn exec_needs_the_users_permission() {
    let mut h = csv(SALES).await;
    let e = rpc(&mut h, "exec", json!({"command": "sort id"})).await.unwrap_err();
    assert_eq!(e.code, RpcError::NOT_ALLOWED);
    assert!(e.message.contains("--allow-exec"), "{e:?}");
    assert_eq!(code(&mut h, "input", json!({"keys": "j"})).await, RpcError::NOT_ALLOWED);
    let text = |v: Value| v["text"].as_str().unwrap().to_string();
    let help = text(rpc(&mut h, "help", json!({})).await.unwrap());
    assert!(help.contains("You can't change anything") && !help.contains("exec"), "{help}");

    h.app.execs.allowed = true;
    let help = rpc(&mut h, "help", json!({})).await.unwrap();
    let command = &help["methods"]["exec"]["params"]["command"];
    assert_eq!(command["required"], true, "{help}");
    let help = text(help);
    assert!(!help.contains("You can't change anything") && help.contains("`exec"), "{help}");
    for bad in [json!(null), json!(""), json!(" "), json!(1)] {
        let bad = json!({"command": bad});
        let e = rpc(&mut h, "exec", bad.clone()).await.unwrap_err();
        assert_eq!(e.code, RpcError::INVALID_PARAMS, "{bad}");
        assert!(e.message.starts_with("command: "), "{bad}: {e:?}");
    }
}

/// The answer comes after the jobs, in order, so a read then sees the result.
#[tokio::test(flavor = "multi_thread")]
async fn exec_runs_a_command_and_answers_when_it_ended() {
    let mut h = may_exec().await;
    let sorts = send(&mut h, "sort id");
    let counts = send(&mut h, ":freq-col");
    h.pump().await;
    assert_eq!(sorts.await.unwrap().unwrap().result["mode"], "normal");
    counts.await.unwrap().unwrap();
    let state = rpc(&mut h, "state", json!({})).await.unwrap();
    assert_eq!(state["sheets"].as_array().unwrap().len(), 2, "{state}");

    h.keys("q").await;
    let rows = rpc(&mut h, "rows", json!({"columns": ["id"]})).await.unwrap();
    assert_eq!(rows["rows"], json!([["1"], ["2"], ["3"]]), "{rows}");
    // the messages of the command only
    let said = exec(&mut h, "undo").await.unwrap();
    assert_eq!(said["output"], h.app.toast.clone().unwrap_or_default());
    let rows = rpc(&mut h, "rows", json!({"columns": ["id"]})).await.unwrap();
    assert_eq!(rows["rows"], json!([["3"], ["1"], ["2"]]), "{rows}");
}

#[tokio::test(flavor = "multi_thread")]
async fn exec_answers_a_failed_command_with_its_error() {
    let mut h = may_exec().await;
    for bad in ["no-such-command", "sort nope", "filter-expr )("] {
        let e = exec(&mut h, bad).await.unwrap_err();
        assert_eq!(e.code, RpcError::FAILED, "{bad}");
        assert_eq!(Some(&e.message), h.app.toast.as_ref(), "{bad}");
        assert!(!e.message.is_empty() && !e.message.contains("not run"), "{bad}: {e:?}");
    }
    // the same error again is an error again, and the next command runs
    assert!(exec(&mut h, "sort nope").await.is_err());
    assert!(exec(&mut h, "sort id").await.is_ok());
}

/// An edit of a sheet that takes none.
#[tokio::test(flavor = "multi_thread")]
async fn exec_answers_a_refused_edit_with_its_error() {
    let mut h = may_exec().await;
    exec(&mut h, "freq-col").await.unwrap();
    let e = exec(&mut h, "addcol-incr").await.unwrap_err();
    assert_eq!(e.code, RpcError::FAILED, "{e:?}");
}

/// `$EDITOR` takes the terminal before the command is done: no answer could
/// go out until it ends.
#[tokio::test(flavor = "multi_thread")]
async fn exec_says_when_its_job_still_runs() {
    let mut h = may_exec().await;
    let answer = send(&mut h, "freq-col");
    h.app.pump_execs();
    assert!(!h.app.idle(), "the job runs");
    h.app.terminal_requests.push_back(TerminalRequest::Suspend);
    h.app.pump_execs();
    assert_eq!(answer.await.unwrap().unwrap().result["done"], false);
    h.app.terminal_requests.clear();
    h.pump().await;
    assert_eq!(exec(&mut h, "sort id").await.unwrap()["done"], true);
}

/// The user can change the sheet after the client read its id.
#[tokio::test(flavor = "multi_thread")]
async fn exec_runs_on_the_sheet_it_names_or_not_at_all() {
    let mut h = may_exec().await;
    let source = rpc(&mut h, "state", json!({})).await.unwrap()["active"].clone();
    let freq = exec(&mut h, "freq-col").await.unwrap()["sheet"].clone();
    assert_eq!(freq, h.app.sheets.active().id);
    let state = rpc(&mut h, "state", json!({"sheet": source["id"]})).await.unwrap();
    assert_eq!((&state["sheet"], &state["active"]["id"]), (&source, &freq));

    let on = |sheet: &Value| json!({"command": "sort -id", "sheet": sheet});
    let stale = ask(&mut h, "exec", on(&source["id"]));
    h.pump().await;
    let e = stale.await.unwrap().unwrap_err();
    assert_eq!(e.code, RpcError::NOT_ACTIVE);
    assert!(e.message.contains(&format!("(id {freq})")), "{e:?}");
    assert!(h.app.sheets.iter().all(|s| s.view.sort.iter().all(|k| k.column != "id")));
    h.keys("q").await;
    let runs = ask(&mut h, "exec", on(&source["id"]));
    h.pump().await;
    assert_eq!(runs.await.unwrap().unwrap().result["sheet"], source["id"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn exec_takes_one_line() {
    let mut h = may_exec().await;
    let e = rpc(&mut h, "exec", json!({"command": "sort id\nhide id"})).await.unwrap_err();
    assert_eq!(e.code, RpcError::INVALID_PARAMS);
    assert!(e.message.contains("one command per request"), "{e:?}");
    exec(&mut h, "sort id\n").await.unwrap();
}

/// The same message twice is two messages.
#[tokio::test(flavor = "multi_thread")]
async fn each_message_has_its_number() {
    let mut h = may_exec().await;
    for _ in 0..STATUS_KEEP + 2 {
        assert!(exec(&mut h, "sort nope").await.is_err());
    }
    let state = rpc(&mut h, "state", json!({})).await.unwrap();
    let numbers: Vec<u64> =
        state["statuses"].as_array().unwrap().iter().map(|s| s["n"].as_u64().unwrap()).collect();
    assert!(numbers.windows(2).all(|n| n[0] + 1 == n[1]), "{numbers:?}");
    assert!(numbers[9] > STATUS_KEEP as u64, "{numbers:?}");
}

/// Only the user answers a prompt or a question. `state` says one waits.
#[tokio::test(flavor = "multi_thread")]
async fn exec_leaves_a_question_to_the_user() {
    let mut h = may_exec().await;
    let asked = exec(&mut h, "addcol-shell echo hi").await.unwrap();
    assert_eq!(asked["mode"], "confirm", "a shell command asks first: {asked}");
    assert!(asked["output"].as_str().unwrap().contains("echo hi"), "{asked}");
    assert_eq!(rpc(&mut h, "state", json!({})).await.unwrap()["mode"], "confirm");
    let mut s = subscribe(&mut h, json!({"only": ["mode"]})).await;
    let e = exec(&mut h, "sort id").await.unwrap_err();
    assert_eq!(e.code, RpcError::BUSY);
    h.keys("n").await;
    assert_eq!(
        changes(&mut h, &mut s).await,
        json!({"mode": "normal", "active": {"id": h.app.sheets.active().id}})
    );

    h.keys("/").await;
    assert_eq!(rpc(&mut h, "state", json!({})).await.unwrap()["mode"], "input");
    assert_eq!(exec(&mut h, "sort id").await.unwrap_err().code, RpcError::BUSY);
    h.keys("<Esc>").await;
    assert!(
        rpc(&mut h, "state", json!({})).await.unwrap()["active"]["sort"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

/// `y` answers the question of an `exec`, and a prompt takes text.
#[tokio::test(flavor = "multi_thread")]
async fn input_types_as_the_user_does() {
    let mut h = may_exec().await;
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.csv");
    std::fs::write(&out, "old").unwrap();
    let save = format!("save {}", out.display());
    for (keys, saved) in [("n", false), ("y", true)] {
        assert_eq!(exec(&mut h, &save).await.unwrap()["mode"], "confirm");
        let typed = rpc(&mut h, "input", json!({"keys": keys})).await.unwrap();
        assert_eq!(typed, json!({"mode": "normal"}));
        h.pump().await;
        assert_eq!(std::fs::read_to_string(&out).unwrap() != "old", saved, "{keys}");
    }
    let typed = rpc(&mut h, "input", json!({"keys": ":sort -id"})).await.unwrap();
    assert_eq!(typed["mode"], "input");
    rpc(&mut h, "input", json!({"keys": "<CR>"})).await.unwrap();
    h.pump().await;
    let rows = rpc(&mut h, "rows", json!({"columns": ["id"]})).await.unwrap();
    assert_eq!(rows["rows"], json!([["3"], ["2"], ["1"]]));

    // a bad name anywhere types nothing; a space is a key
    let before = h.screen();
    for bad in ["j<Nope>", ""] {
        assert_eq!(code(&mut h, "input", json!({"keys": bad})).await, RpcError::INVALID_PARAMS);
    }
    h.app.draw(&mut h.term).unwrap();
    assert_eq!(h.screen(), before);
    rpc(&mut h, "input", json!({"keys": " "})).await.unwrap();
}

/// `input` does not wait behind the `exec` that runs.
#[tokio::test(flavor = "multi_thread")]
async fn input_cancels_the_job_of_an_exec() {
    let mut h = may_exec().await;
    let answer = send(&mut h, "dedupe-rows");
    h.app.pump_execs();
    assert!(!h.app.busy.is_empty(), "the job runs");
    rpc(&mut h, "input", json!({"keys": "<C-c>"})).await.unwrap();
    h.pump().await;
    let answer = answer.await.unwrap().unwrap().result;
    assert!(answer["output"].as_str().unwrap().contains("cancelled"), "{answer}");
}

/// The user's `.` and macro have only what the user did; the log has all.
#[tokio::test(flavor = "multi_thread")]
async fn exec_is_not_the_users_command() {
    let mut h = may_exec().await;
    h.keys("s").await;
    let steps = |h: &Harness| h.app.recording.as_ref().map(|r| r.steps.len());
    let repeat = format!("{:?}", h.app.last_action);
    h.app.recording = Some(Default::default());
    exec(&mut h, "sort id").await.unwrap();
    assert_eq!(steps(&h), Some(0));
    assert_eq!(format!("{:?}", h.app.last_action), repeat);
    h.app.recording = None;
    exec(&mut h, "cmdlog-sheet").await.unwrap();
    assert!(h.screen().contains("sort +id"), "{}", h.screen());
}

/// A client that left does not get its command run.
#[tokio::test(flavor = "multi_thread")]
async fn exec_of_a_client_that_left_does_not_run() {
    let mut h = may_exec().await;
    drop(send(&mut h, "freq-col"));
    h.pump().await;
    assert_eq!(
        rpc(&mut h, "state", json!({})).await.unwrap()["sheets"].as_array().unwrap().len(),
        1
    );
}

/// The `methods` of `help` without the texts, which may change freely.
fn api_shape(methods: &Value) -> Value {
    let mut methods = methods.clone();
    for m in methods.as_object_mut().unwrap().values_mut() {
        m.as_object_mut().unwrap().remove("text");
        for p in m["params"].as_object_mut().unwrap().values_mut() {
            p.as_object_mut().unwrap().remove("text");
        }
    }
    methods
}

/// The lowest API level and oldest compatible level that `new` may have after
/// a release with the methods `old` at `api`.
fn api_after(old: &Value, api: (u64, u64), new: &Value) -> (u64, u64) {
    if old == new {
        return api;
    }
    let kept = old.as_object().unwrap().iter().all(|(name, m)| {
        let Some(now) = new.get(name) else { return false };
        let (old, now) = (m["params"].as_object().unwrap(), now["params"].as_object().unwrap());
        old.iter().all(|(p, about)| now.get(p) == Some(about))
            && now.iter().all(|(p, about)| old.contains_key(p) || about.get("required").is_none())
    });
    (api.0 + 1, if kept { api.1 } else { api.0 + 1 })
}

/// `tests/api/released.json` is the API of the last release. The first run
/// after a version bump fails, and `UPDATE_GOLDEN=1` then writes the file.
#[tokio::test(flavor = "multi_thread")]
async fn the_api_level_grows_when_the_methods_change() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/api/released.json");
    let released: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let help = rpc(&mut csv(SALES).await, "help", json!({})).await.unwrap();
    let level = |v: &Value| {
        let n = |k: &str| v["api"][k].as_u64().unwrap();
        (n("level"), n("compatible"))
    };
    let (old, now, methods) = (level(&released), level(&help), api_shape(&help["methods"]));
    let least = api_after(&released["methods"], old, &methods);
    // the test can't see answers, so a level may be higher than the methods ask for
    let next = old.0 + 1;
    assert!(
        (least.0..=next).contains(&now.0) && (least.1..=next).contains(&now.1),
        "API_LEVEL and API_COMPATIBLE are {now:?}; since the last release they need {least:?}"
    );
    if released["version"] == help["version"] {
        return;
    }
    assert!(
        std::env::var_os("UPDATE_GOLDEN").is_some(),
        "a new version: run UPDATE_GOLDEN=1 just test the_api_level, to record its API"
    );
    let new = json!({"version": help["version"], "api": help["api"], "methods": methods});
    std::fs::write(path, format!("{}\n", serde_json::to_string_pretty(&new).unwrap())).unwrap();
}

#[test]
fn a_change_that_breaks_a_client_raises_the_compatible_level() {
    let old = json!({"rows": {"params": {"limit": {"type": "integer", "max": 9}}}});
    let with = |method: &str, param: &str, about: Value| {
        let mut new = old.clone();
        new[method]["params"][param] = about;
        new
    };
    let after = |new: Value| api_after(&old, (4, 2), &new);
    assert_eq!(after(old.clone()), (4, 2));
    assert_eq!(after(with("rows", "sheet", json!({"type": "integer"}))), (5, 2));
    assert_eq!(after(with("exec", "line", json!({"type": "string", "required": true}))), (5, 2));
    assert_eq!(after(with("rows", "sheet", json!({"type": "string", "required": true}))), (5, 5));
    assert_eq!(after(with("rows", "limit", json!({"type": "integer", "max": 8}))), (5, 5));
    assert_eq!(after(json!({"rows": {"params": {}}})), (5, 5));
    assert_eq!(after(json!({})), (5, 5));
}
