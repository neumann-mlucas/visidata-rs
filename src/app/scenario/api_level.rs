//! The API levels of the agent socket (S-112) and of Lua (S-16).

use serde_json::{Value, json};

use super::*;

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
/// a release with the methods, or Lua functions, `old` at `api`.
fn api_after(old: &Value, api: (u64, u64), new: &Value) -> (u64, u64) {
    if old == new {
        return api;
    }
    let kept = old.as_object().unwrap().iter().all(|(name, m)| {
        let Some(now) = new.get(name) else { return false };
        let params = |m: &Value| m["params"].as_object().cloned().unwrap_or_default();
        let (old, now) = (params(m), params(now));
        old.iter().all(|(p, about)| now.get(p) == Some(about))
            && now.iter().all(|(p, about)| old.contains_key(p) || about.get("required").is_none())
    });
    (api.0 + 1, if kept { api.1 } else { api.0 + 1 })
}

/// The API level grows with a change since the last release. `file` in
/// `tests/api/` holds the API of that release: its `version`, `api` levels and
/// `part`. The first run after a version bump fails, and `UPDATE_GOLDEN=1` then
/// writes the file.
fn check_api_level(file: &str, part: &str, api: &Value, now: &Value) {
    let path = format!("{}/tests/api/{file}", env!("CARGO_MANIFEST_DIR"));
    let released: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let level = |api: &Value| {
        let n = |k: &str| api[k].as_u64().unwrap();
        (n("level"), n("compatible"))
    };
    let (old, new) = (level(&released["api"]), level(api));
    let least = api_after(&released[part], old, now);
    // the test can't see every change, so a level may be higher than it asks for
    let next = old.0 + 1;
    assert!(
        (least.0..=next).contains(&new.0) && (least.1..=next).contains(&new.1),
        "API_LEVEL and API_COMPATIBLE are {new:?}; since the last release they need {least:?}"
    );
    let version = env!("CARGO_PKG_VERSION");
    if released["version"] == version {
        return;
    }
    assert!(
        std::env::var_os("UPDATE_GOLDEN").is_some(),
        "a new version: run UPDATE_GOLDEN=1 just test the_api_level, to record its API"
    );
    let new = json!({"version": version, "api": api, part: now});
    std::fs::write(path, format!("{}\n", serde_json::to_string_pretty(&new).unwrap())).unwrap();
}

/// The test can't see a changed answer key.
#[tokio::test(flavor = "multi_thread")]
async fn the_api_level_grows_when_the_methods_change() {
    let help = super::remote::rpc(&mut Harness::new(1).await, "help", json!({})).await.unwrap();
    check_api_level("released.json", "methods", &help["api"], &api_shape(&help["methods"]));
}

/// The names in the `vd` table. The test can't see a changed argument.
#[tokio::test(flavor = "multi_thread")]
async fn the_api_level_grows_when_the_lua_functions_change() {
    let mut h = Harness::new(1).await;
    h.load_lua(
        r#"vd.command("names", function()
             local names = {}
             local function add(t, prefix)
               for k, v in pairs(t) do
                 if type(v) == "function" then names[#names + 1] = prefix .. k
                 elseif v ~= vd.api then add(v, prefix .. k .. ".") end
               end
             end
             add(vd, "")
             vd.toast(vd.api.level .. " " .. vd.api.compatible .. " " .. table.concat(names, " "))
           end)"#,
    );
    h.ex("names").await;
    let text = h.app.toast.clone().unwrap();
    let mut words = text.split(' ');
    let mut number = || words.next().unwrap().parse::<u64>().unwrap();
    let api = json!({"level": number(), "compatible": number()});
    let names: Value = words.map(|name| (name.to_string(), json!({}))).collect();
    assert!(names["query"].is_object() && names["bar.titlebar"].is_object(), "{names}");
    check_api_level("released-lua.json", "functions", &api, &names);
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
    let lua = |new: Value| api_after(&json!({"bind": {}, "on": {}}), (4, 2), &new);
    assert_eq!(lua(json!({"bind": {}, "on": {}, "query": {}})), (5, 2));
    assert_eq!(lua(json!({"bind": {}, "query": {}})), (5, 5));
}
