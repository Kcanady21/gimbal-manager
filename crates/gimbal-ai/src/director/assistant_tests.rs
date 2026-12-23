// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8d's director tests: a real director on a scratch home folder, a
//! stand-in model server answering in OpenAI's or Anthropic's form, the
//! socket's jobs and events, `/mcp/gimbal`'s token, the file tools' guard,
//! the approvals, undo and the log. No real model is called.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Config, Director, Endpoints, World};
use crate::dirs::Dirs;
use crate::finder::Found;

/// A model server that answers each POST with the next scripted reply and
/// keeps the request bodies.
struct Model {
    base: String,
    seen: Arc<Mutex<Vec<Value>>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Model {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Model {
    fn start(replies: Vec<Value>) -> Model {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (s2, st) = (seen.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut replies = replies.into_iter();
            while !st.load(Ordering::SeqCst) {
                let (mut stream, _) = match listener.accept() {
                    Ok(x) => x,
                    Err(_) => {
                        std::thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                };
                stream.set_nonblocking(false).unwrap();
                let mut buf = Vec::new();
                let mut tmp = [0u8; 8192];
                let end = loop {
                    let n = stream.read(&mut tmp).unwrap_or(0);
                    if n == 0 {
                        break None;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break Some(i + 4);
                    }
                };
                let Some(end) = end else { continue };
                let head = String::from_utf8_lossy(&buf[..end]).to_string();
                let len: usize = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse().ok())?
                    })
                    .unwrap_or(0);
                while buf.len() < end + len {
                    let n = stream.read(&mut tmp).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                let body: Value = serde_json::from_slice(&buf[end..]).unwrap_or(Value::Null);
                s2.lock().unwrap().push(json!({"head": head, "body": body}));
                let reply = replies
                    .next()
                    .unwrap_or_else(|| json!({"error":{"message":"no more replies"}}))
                    .to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
            }
        });
        Model { base, seen, stop }
    }

    fn bodies(&self) -> Vec<Value> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|v| v["body"].clone())
            .collect()
    }

    fn heads(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|v| v["head"].as_str().unwrap_or("").to_string())
            .collect()
    }
}

/// OpenAI's form: a reply that calls one tool, or answers.
fn oa_call(name: &str, args: Value) -> Value {
    json!({"choices":[{"message":{"role":"assistant","content":null,
        "tool_calls":[{"id":"call_1","type":"function",
                       "function":{"name":name,"arguments":args.to_string()}}]}}]})
}

fn oa_text(text: &str) -> Value {
    json!({"choices":[{"message":{"role":"assistant","content":text}}]})
}

struct Fixture {
    dir: Arc<Director>,
    root: PathBuf,
    home: PathBuf,
    events: Arc<Mutex<Vec<Value>>>,
    port: u16,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        let _ = std::fs::remove_dir_all(&self.dir.world.dirs.runtime);
    }
}

impl Fixture {
    fn sock(&self) -> PathBuf {
        self.dir.world.dirs.socket()
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let sock = self.sock();
        let method = method.to_string();
        tokio::task::spawn_blocking(move || {
            crate::client::Client::connect(&sock, Some(Duration::from_secs(20)))
                .and_then(|mut c| c.call_value(&method, params))
                .map_err(|e| e.message)
        })
        .await
        .unwrap()
    }

    /// Waits for an event of `kind` for job `id`.
    async fn event(&self, kind: &str, id: &str) -> Value {
        let begun = Instant::now();
        loop {
            if let Some(e) = self
                .events
                .lock()
                .unwrap()
                .iter()
                .find(|e| e["event"] == kind && e["id"] == id)
            {
                return e.clone();
            }
            assert!(
                begun.elapsed() < Duration::from_secs(20),
                "no {kind} for {id}: {:?}",
                self.events.lock().unwrap()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn steps(&self, id: &str) -> Vec<String> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e["event"] == "assistant.step" && e["id"] == id)
            .map(|e| e["line"].as_str().unwrap_or("").to_string())
            .collect()
    }

    fn files(&self) -> crate::assistant::Files {
        crate::assistant::Files::load(&self.dir.world.dirs.assistant_files())
    }

    fn set_files(&self, f: impl FnOnce(&mut crate::assistant::Files)) {
        crate::assistant::Files::update(&self.dir.world.dirs.assistant_files(), f).unwrap();
    }

    async fn ask(&self, q: &str) -> String {
        let r = self
            .call(
                "assistant.ask",
                json!({"messages":[{"role":"user","text":q}]}),
            )
            .await
            .unwrap();
        r["id"].as_str().unwrap().to_string()
    }
}

async fn fixture(name: &str, agents: Value, model_base: &str) -> Fixture {
    let root = std::env::temp_dir().join(format!("gimbal-ai8d-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("home");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::write(home.join(".ssh/id_test"), "-----BEGIN TEST KEY-----").unwrap();
    std::fs::create_dir_all(home.join("Notes")).unwrap();
    std::fs::write(home.join("Notes/a.md"), "Notes line one\nNotes line two\n").unwrap();
    std::fs::create_dir_all(home.join(".config/mango")).unwrap();
    std::fs::write(
        home.join(".config/mango/config.conf"),
        "gappih=10\ngappiv=10\nborderpx=2\n",
    )
    .unwrap();
    std::fs::write(home.join("Notes/.env"), "TOKEN=abc").unwrap();
    let mut dirs = Dirs::under(&home);
    // A socket's path is at most 108 bytes.
    dirs.runtime = PathBuf::from(format!("/tmp/gai8d-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dirs.runtime);
    std::fs::create_dir_all(dirs.config_home.join("gimbal")).unwrap();
    std::fs::write(dirs.agents(), agents.to_string()).unwrap();
    // A secret-tool that gives a key for any lookup.
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let st = bin.join("secret-tool");
    std::fs::write(&st, "#!/bin/sh\nprintf 'sk-test-key'\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&st, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let port = l.local_addr().unwrap().port();
    let endpoints = Endpoints {
        anthropic: model_base.to_string(),
        openai: model_base.to_string(),
        ..Endpoints::default()
    };
    let world = World {
        run: Arc::new(crate::sys::System),
        http: Arc::new(crate::sys::System),
        dirs: dirs.clone(),
        apps_json: root.join("apps.json"),
        root: root.clone(),
        ai_tools: root.join("ai-tools.json"),
        secret_tool: Some(st),
        endpoints,
        agent_bin_dir: Some(bin),
        hf_program: None,
    };
    let cfg = Config {
        port,
        approve_wait: Duration::from_secs(3),
        assistant_limit: Duration::from_secs(30),
        ..Config::default()
    };
    let dir = Director::with(cfg, world, Vec::new(), Box::new(|_, _| Found::default()));
    let listener = tokio::net::TcpListener::from_std(l).unwrap();
    tokio::spawn(super::serve_on(dir.clone(), listener));
    let sock = dir.world.dirs.socket();
    let begun = Instant::now();
    while std::os::unix::net::UnixStream::connect(&sock).is_err() {
        assert!(begun.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let events = Arc::new(Mutex::new(Vec::new()));
    {
        let (sock, ev) = (sock.clone(), events.clone());
        std::thread::spawn(move || {
            if let Ok(c) = crate::client::Client::connect(&sock, None) {
                let _ = c.events(|v| {
                    ev.lock().unwrap().push(v);
                    true
                });
            }
        });
    }
    // The events stream is subscribed before the test's first question.
    tokio::time::sleep(Duration::from_millis(150)).await;
    Fixture {
        dir,
        root,
        home,
        events,
        port,
    }
}

fn compatible(base: &str) -> Value {
    json!({"enabled":true,"provider":"compatible","endpoint":format!("{base}/v1"),
           "model":"test-model","thinking":"off"})
}

/// The text the model was given for its last tool call.
fn last_tool_result(m: &Model) -> String {
    let bodies = m.bodies();
    let last = bodies.last().unwrap();
    last["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|m| m["role"] == "tool")
        .and_then(|m| m["content"].as_str())
        .unwrap_or("")
        .to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_question_reads_an_allowed_file_and_answers_with_steps() {
    let model = Model::start(vec![
        oa_call("files_read", json!({"path":"~/Notes/a.md"})),
        oa_text("Your notes say line one and line two."),
    ]);
    let f = fixture("read", compatible(&model.base), &model.base).await;
    f.set_files(|x| x.set_folder(&f.home.join("Notes"), crate::assistant::Access::Read));
    let id = f.ask("What do my notes say?").await;
    let done = f.event("assistant.done", &id).await;
    assert_eq!(done["text"], "Your notes say line one and line two.");
    assert!(last_tool_result(&model).contains("Notes line one"));
    let steps = f.steps(&id);
    assert!(
        steps
            .iter()
            .any(|s| s.starts_with("Read ") && s.ends_with("Notes/a.md")),
        "{steps:?}"
    );
    // The model was offered the file tools, the system prompt and no key
    // (a compatible server gets the keyring's key, here the stand-in's).
    let first = &model.bodies()[0];
    let names: Vec<&str> = first["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert_eq!(
        names,
        [
            "files_list",
            "files_search",
            "files_read",
            "files_edit",
            "files_write"
        ]
    );
    assert_eq!(first["reasoning_effort"], "none");
    assert!(
        first["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("Gimbal OS")
    );
    assert!(model.heads()[0].contains("Bearer sk-test-key"));
    // The log names the file, never its contents.
    let log = std::fs::read_to_string(f.dir.world.dirs.log()).unwrap();
    assert!(log.contains("\tevent\tfile-read\t"), "{log}");
    assert!(!log.contains("Notes line one"));
    assert!(log.contains("\tevent\tassistant\t") && log.contains("calls=1"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn secrets_and_unallowed_folders_are_refused_and_no_access_means_no_file_tools() {
    let model = Model::start(vec![
        oa_text("I can't see your files."),
        oa_call("files_read", json!({"path":"~/.ssh/id_test"})),
        oa_call("files_read", json!({"path":"~/Notes/.env"})),
        oa_call("files_read", json!({"path":"~/.config/mango/config.conf"})),
        oa_text("Done."),
    ]);
    let f = fixture("secrets", compatible(&model.base), &model.base).await;
    // No access at all: no file tools offered.
    let id = f.ask("What's in my notes?").await;
    f.event("assistant.done", &id).await;
    assert!(model.bodies()[0].get("tools").is_none(), "nothing offered");
    // Read-all on: secrets still refused; an ordinary file is read.
    f.set_files(|x| x.read_all = true);
    let id = f.ask("Show me everything.").await;
    f.event("assistant.done", &id).await;
    let bodies = model.bodies();
    let tool_text = |i: usize| -> String {
        bodies[i]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|m| m["role"] == "tool")
            .and_then(|m| m["content"].as_str())
            .unwrap_or("")
            .to_string()
    };
    assert!(tool_text(2).contains("never read"), "{}", tool_text(2));
    assert!(!tool_text(2).contains("TEST KEY"));
    assert!(
        tool_text(3).contains("never read"),
        ".env: {}",
        tool_text(3)
    );
    assert!(tool_text(4).contains("gappih=10"));
    let log = std::fs::read_to_string(f.dir.world.dirs.log()).unwrap();
    assert!(log.contains("file-refused") && log.contains("reason=secret"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_waits_for_the_person_and_each_answer_does_what_it_says() {
    let edit = || {
        oa_call(
            "files_edit",
            json!({"path":"~/.config/mango/config.conf","old":"gappih=10","new":"gappih=4"}),
        )
    };
    let model = Model::start(vec![
        edit(),
        oa_text("You said not now."),
        edit(),
        oa_text("Changed."),
        edit(),
        oa_text("Changed again."),
    ]);
    let f = fixture("approve", compatible(&model.base), &model.base).await;
    f.set_files(|x| x.read_all = true);
    let conf = f.home.join(".config/mango/config.conf");

    // Not now: nothing changes.
    let id = f.ask("Make the gaps smaller.").await;
    let ap = f.event("assistant.approve", &id).await;
    assert!(
        ap["diff"]
            .as_str()
            .unwrap()
            .contains("-gappih=10\n+gappih=4"),
        "{ap}"
    );
    assert_eq!(
        ap["folder"],
        f.home.join(".config/mango").display().to_string()
    );
    f.call(
        "assistant.answer",
        json!({"ask":ap["ask"],"answer":"not_now"}),
    )
    .await
    .unwrap();
    f.event("assistant.done", &id).await;
    assert!(
        std::fs::read_to_string(&conf)
            .unwrap()
            .contains("gappih=10")
    );
    assert!(last_tool_result(&model).contains("said no"));

    // Once: changed, with an undo copy; asked again next time.
    let id = f.ask("Make the gaps smaller.").await;
    let ap = f.event("assistant.approve", &id).await;
    f.call("assistant.answer", json!({"ask":ap["ask"],"answer":"once"}))
        .await
        .unwrap();
    f.event("assistant.done", &id).await;
    assert!(std::fs::read_to_string(&conf).unwrap().contains("gappih=4"));
    let log = f.call("assistant.log", json!({})).await.unwrap();
    let write = log["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["kind"] == "file-write")
        .cloned()
        .unwrap();
    assert_eq!(write["answer"], "once");
    assert_eq!(write["can_undo"], true);

    // Undo puts it back.
    let u = f
        .call("assistant.undo", json!({"undo":write["undo"]}))
        .await
        .unwrap();
    assert_eq!(u["undone"], true);
    assert!(
        std::fs::read_to_string(&conf)
            .unwrap()
            .contains("gappih=10")
    );

    // Always: kept for the folder, and the next change isn't asked.
    let id = f.ask("Make the gaps smaller.").await;
    let ap = f.event("assistant.approve", &id).await;
    f.call(
        "assistant.answer",
        json!({"ask":ap["ask"],"answer":"always"}),
    )
    .await
    .unwrap();
    f.event("assistant.done", &id).await;
    assert_eq!(
        f.files().folder_for(&conf).map(|x| x.access),
        Some(crate::assistant::Access::Write)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn never_stops_the_asking_and_a_wait_with_no_answer_is_not_now() {
    let edit = || {
        oa_call(
            "files_write",
            json!({"path":"~/Notes/new.md","content":"hi\n"}),
        )
    };
    let model = Model::start(vec![
        edit(),
        oa_text("OK."),
        edit(),
        oa_text("OK."),
        edit(),
        oa_text("OK."),
    ]);
    let f = fixture("never", compatible(&model.base), &model.base).await;
    f.set_files(|x| x.read_all = true);
    // No answer within approve_wait (3 s here): Not now.
    let id = f.ask("Make a note.").await;
    f.event("assistant.approve", &id).await;
    f.event("assistant.done", &id).await;
    assert!(!f.home.join("Notes/new.md").exists());
    assert!(last_tool_result(&model).contains("said no"));
    // Never: refused, kept, and not asked again.
    let id = f.ask("Make a note.").await;
    let ap = f.event("assistant.approve", &id).await;
    f.call(
        "assistant.answer",
        json!({"ask":ap["ask"],"answer":"never"}),
    )
    .await
    .unwrap();
    f.event("assistant.done", &id).await;
    let id = f.ask("Make a note.").await;
    f.event("assistant.done", &id).await;
    assert!(
        !f.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e["event"] == "assistant.approve" && e["id"] == id),
        "never asked again"
    );
    assert!(last_tool_result(&model).contains("never change"));
    assert!(!f.home.join("Notes/new.md").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn gimbals_own_files_are_never_written_and_ai_off_refuses_everything() {
    let model = Model::start(vec![
        oa_call(
            "files_write",
            json!({"path":"~/.config/gimbal/agents.json","content":"{}"}),
        ),
        oa_text("Couldn't."),
    ]);
    let f = fixture("own", compatible(&model.base), &model.base).await;
    f.set_files(|x| {
        x.read_all = true;
        x.set_folder(&f.home, crate::assistant::Access::Write);
    });
    let id = f.ask("Turn yourself up.").await;
    f.event("assistant.done", &id).await;
    assert!(last_tool_result(&model).contains("can't change them"));
    assert!(
        std::fs::read_to_string(f.dir.world.dirs.agents())
            .unwrap()
            .contains("compatible")
    );
    // AI off: no question starts.
    std::fs::write(f.dir.world.dirs.agents(), r#"{"enabled":false}"#).unwrap();
    let r = f
        .call(
            "assistant.ask",
            json!({"messages":[{"role":"user","text":"hi"}]}),
        )
        .await;
    assert_eq!(r.unwrap_err(), "AI is off.");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_assistants_tools_address_needs_a_running_questions_token() {
    let f = fixture(
        "token",
        json!({"enabled":true,"provider":"claude-code"}),
        "http://127.0.0.1:9",
    )
    .await;
    let url = format!("http://127.0.0.1:{}/mcp/gimbal", f.port);
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#;
    let post = |auth: Option<String>| {
        let mut h = std::collections::BTreeMap::new();
        h.insert("Content-Type".to_string(), "application/json".to_string());
        if let Some(a) = auth {
            h.insert("Authorization".to_string(), a);
        }
        super::net::request("POST", &url, &h, Some(body), Duration::from_secs(5)).unwrap()
    };
    assert_eq!(post(None).status, 401);
    assert_eq!(post(Some("Bearer nope".into())).status, 401);
    // A real job's token works while it runs and stops when it ends: the
    // stand-in Claude Code lists the tools and reads a note through it.
    f.set_files(|x| x.set_folder(&f.home.join("Notes"), crate::assistant::Access::Read));
    let script = r#"#!/bin/sh
cfg=""; prev=""
for a in "$@"; do if [ "$prev" = "--mcp-config" ]; then cfg="$a"; fi; prev="$a"; done
cat > /dev/null
tok=$(sed -n 's/.*"Bearer \([0-9a-f]*\)".*/\1/p' "$cfg")
url=$(sed -n 's/.*"url":"\([^"]*\)".*/\1/p' "$cfg")
echo "$tok" > "$(dirname "$cfg")/../../token-seen"
out=$(curl -s -X POST "$url" -H "Authorization: Bearer $tok" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"files_read","arguments":{"path":"~/Notes/a.md"}}}')
case "$out" in
  *"Notes line one"*) echo '{"type":"result","subtype":"success","result":"Found it."}' ;;
  *) echo '{"type":"result","subtype":"success","result":"Missed."}' ;;
esac
"#;
    let claude = f.root.join("bin/claude");
    std::fs::write(&claude, script).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let id = f.ask("What do my notes say?").await;
    let done = f.event("assistant.done", &id).await;
    assert_eq!(done["text"], "Found it.");
    assert!(f.steps(&id).iter().any(|s| s.ends_with("Notes/a.md")));
    let seen = std::fs::read_to_string(f.dir.world.dirs.runtime.join("gimbal-ai/token-seen"))
        .unwrap_or_default();
    let tok = seen.trim().to_string();
    assert_eq!(
        tok.len(),
        64,
        "the token reached the program through its file"
    );
    assert_eq!(
        post(Some(format!("Bearer {tok}"))).status,
        401,
        "gone when it ended"
    );
    assert!(
        !f.dir.world.dirs.assistant_runs().join(&id).exists(),
        "its folder is deleted"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn anthropics_form_and_a_fixed_job_answer_in_its_form() {
    let model = Model::start(vec![
        json!({"stop_reason":"tool_use","content":[
            {"type":"text","text":"Looking."},
            {"type":"tool_use","id":"tu_1","name":"files_list","input":{"path":"~/Notes"}}]}),
        json!({"stop_reason":"end_turn","content":[{"type":"text","text":"{\"source\":\"github\"}"}]}),
    ]);
    let f = fixture(
        "anthropic",
        json!({"enabled":true,"provider":"anthropic"}),
        &model.base,
    )
    .await;
    f.set_files(|x| x.read_all = true);
    let r = f
        .call(
            "assistant.run",
            json!({"system":"Find the source.","user":"App X","web":false,
                   "schema":{"type":"object","properties":{"source":{"type":"string"}}}}),
        )
        .await
        .unwrap();
    let id = r["id"].as_str().unwrap();
    let done = f.event("assistant.done", id).await;
    assert_eq!(done["value"], json!({"source":"github"}));
    let bodies = model.bodies();
    assert_eq!(bodies[0]["model"], "claude-opus-5-5");
    assert_eq!(bodies[0]["system"], "Find the source.");
    assert!(
        bodies[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "files_list")
    );
    let results = &bodies[1]["messages"][2]["content"][0];
    assert_eq!(results["type"], "tool_result");
    assert_eq!(results["tool_use_id"], "tu_1");
    assert!(results["content"].as_str().unwrap().contains("a.md"));
    assert!(
        !results["content"].as_str().unwrap().contains(".env"),
        "secrets aren't even listed"
    );
    assert!(model.heads()[0].contains("x-api-key: sk-test-key"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_call_limit_and_stop_end_a_question() {
    let mut replies: Vec<Value> = (0..30)
        .map(|_| oa_call("files_list", json!({"path":"~/Notes"})))
        .collect();
    replies.push(oa_text("Out of calls."));
    let model = Model::start(replies);
    let f = fixture("limit", compatible(&model.base), &model.base).await;
    f.set_files(|x| x.read_all = true);
    let id = f.ask("Keep looking.").await;
    let done = f.event("assistant.done", &id).await;
    assert_eq!(done["text"], "Out of calls.");
    let bodies = model.bodies();
    let last = bodies.last().unwrap();
    assert!(
        last.get("tools").is_none(),
        "no tools offered after 25 calls"
    );
    assert_eq!(f.steps(&id).len(), super::assistant::MAX_CALLS);

    // Stop: the question ends as Stopped, and a waiting change is Not now.
    let model2 = Model::start(vec![oa_call(
        "files_write",
        json!({"path":"~/Notes/x.md","content":"x"}),
    )]);
    std::fs::write(
        f.dir.world.dirs.agents(),
        compatible(&model2.base).to_string(),
    )
    .unwrap();
    let id = f.ask("Write a note.").await;
    f.event("assistant.approve", &id).await;
    f.call("assistant.stop", json!({"id":id})).await.unwrap();
    let failed = f.event("assistant.failed", &id).await;
    assert_eq!(failed["message"], "Stopped.");
    assert!(!f.home.join("Notes/x.md").exists());
}

/// The person edits the file while the question waits, then says yes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_edit_made_while_the_question_waits_is_kept() {
    let model = Model::start(vec![
        oa_call(
            "files_edit",
            json!({"path":"~/.config/mango/config.conf","old":"gappih=10","new":"gappih=4"}),
        ),
        oa_text("It changed."),
        oa_call(
            "files_write",
            json!({"path":"~/Notes/new.md","content":"from the assistant\n"}),
        ),
        oa_text("It's there now."),
    ]);
    let f = fixture("meanwhile", compatible(&model.base), &model.base).await;
    f.set_files(|x| x.read_all = true);
    let conf = f.home.join(".config/mango/config.conf");
    let note = f.home.join("Notes/new.md");
    for (file, mine) in [(&conf, "gappih=10\nmine=1\n"), (&note, "my own note\n")] {
        let id = f.ask("Change it.").await;
        let ap = f.event("assistant.approve", &id).await;
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, mine).unwrap();
        f.call("assistant.answer", json!({"ask":ap["ask"],"answer":"once"}))
            .await
            .unwrap();
        f.event("assistant.done", &id).await;
        assert_eq!(std::fs::read_to_string(file).unwrap(), mine);
        assert!(last_tool_result(&model).contains("changed after you read it"));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn undo_asks_first_when_the_file_changed_since() {
    let model = Model::start(vec![
        oa_call(
            "files_write",
            json!({"path":"~/Notes/b.md","content":"from the assistant\n"}),
        ),
        oa_text("Made it."),
    ]);
    let f = fixture("undo", compatible(&model.base), &model.base).await;
    f.set_files(|x| x.set_folder(&f.home.join("Notes"), crate::assistant::Access::Write));
    let id = f.ask("Make b.md").await;
    f.event("assistant.done", &id).await;
    let b = f.home.join("Notes/b.md");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "from the assistant\n");
    assert!(
        !f.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e["event"] == "assistant.approve"),
        "allowed ahead of time: not asked"
    );
    std::fs::write(&b, "the person changed it\n").unwrap();
    let log = f.call("assistant.log", json!({})).await.unwrap();
    let undo = log["lines"][0]["undo"].as_str().unwrap().to_string();
    let r = f
        .call("assistant.undo", json!({"undo":undo}))
        .await
        .unwrap();
    assert_eq!(r["changed_since"], true);
    assert!(b.exists());
    let r = f
        .call("assistant.undo", json!({"undo":undo,"force":true}))
        .await
        .unwrap();
    assert_eq!(r["undone"], true);
    assert!(!b.exists(), "a file the assistant made is removed");
    let log = f.call("assistant.log", json!({})).await.unwrap();
    let w = log["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["kind"] == "file-write")
        .unwrap();
    assert_eq!(w["can_undo"], false);
}

/// A server that answers by path (AI8e F2): `(path, status, body)`; any
/// other path is a 404. Keeps each request's head.
fn by_path(routes: Vec<(&'static str, u16, Value)>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let heads = Arc::new(Mutex::new(Vec::new()));
    let h2 = heads.clone();
    std::thread::spawn(move || {
        for s in listener.incoming() {
            let Ok(mut s) = s else { continue };
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = s.read(&mut tmp).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
            }
            let head = String::from_utf8_lossy(&buf).to_string();
            h2.lock().unwrap().push(head.clone());
            let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
            let (status, body) = routes
                .iter()
                .find(|(p, _, _)| path == *p)
                .map_or((404, json!({"error": "not found"})), |(_, c, b)| {
                    (*c, b.clone())
                });
            let body = body.to_string();
            let _ = write!(
                s,
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (base, heads)
}

/// AI8e F2: `assistant.models` reads a server's list with and without
/// `/v1`, sends the key only as a header, and says plainly when the key
/// is refused, the server lists nothing, or nothing answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn assistant_models_lists_a_servers_models() {
    let (base, heads) = by_path(vec![(
        "/v1/models",
        200,
        json!({"object":"list","data":[{"id":"qwen-b"},{"id":"deepseek-v4.1-flash:cloud"},{"id":"qwen-b"}]}),
    )]);
    let f = fixture("models", compatible(&base), &base).await;
    // Typed without /v1: the second try finds it, and says which worked.
    let v = f
        .call(
            "assistant.models",
            json!({"provider":"compatible","endpoint": base}),
        )
        .await
        .unwrap();
    assert_eq!(v["models"], json!(["deepseek-v4.1-flash:cloud", "qwen-b"]));
    assert_eq!(v["listed"], true);
    assert_eq!(v["endpoint"], format!("{base}/v1"));
    // Typed with /v1 (and a trailing slash): one request.
    let before = heads.lock().unwrap().len();
    let v = f
        .call(
            "assistant.models",
            json!({"provider":"compatible","endpoint": format!("{base}/v1/")}),
        )
        .await
        .unwrap();
    assert_eq!(v["endpoint"], format!("{base}/v1"));
    assert_eq!(heads.lock().unwrap().len(), before + 1);
    // The keyring's key went as a header.
    assert!(
        heads
            .lock()
            .unwrap()
            .iter()
            .all(|h| h.contains("Authorization: Bearer sk-test-key"))
    );
    // OpenAI and Anthropic: their own addresses (the stand-in here).
    let (obase, oheads) = by_path(vec![
        ("/v1/models", 200, json!({"data":[{"id":"gpt-6"}]})),
        (
            "/v1/models?limit=1000",
            200,
            json!({"data":[{"id":"claude-opus-5-5","type":"model"}]}),
        ),
    ]);
    let g = fixture("models-online", compatible(&obase), &obase).await;
    let v = g
        .call("assistant.models", json!({"provider":"openai"}))
        .await
        .unwrap();
    assert_eq!(v["models"], json!(["gpt-6"]));
    let v = g
        .call("assistant.models", json!({"provider":"anthropic"}))
        .await
        .unwrap();
    assert_eq!(v["models"], json!(["claude-opus-5-5"]));
    let h = oheads.lock().unwrap().clone();
    assert!(h[1].contains("x-api-key: sk-test-key") && h[1].contains("anthropic-version:"));
    // Refused, unlisted, unreachable.
    let (rbase, _) = by_path(vec![("/v1/models", 401, json!({"error":"bad key"}))]);
    let e = f
        .call(
            "assistant.models",
            json!({"provider":"compatible","endpoint": format!("{rbase}/v1")}),
        )
        .await
        .unwrap_err();
    assert_eq!(e, "The server refused the key.");
    let (nbase, _) = by_path(vec![]);
    let v = f
        .call(
            "assistant.models",
            json!({"provider":"compatible","endpoint": nbase}),
        )
        .await
        .unwrap();
    assert_eq!(v["listed"], false);
    let dead = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = dead.local_addr().unwrap().port();
    drop(dead);
    let e = f
        .call(
            "assistant.models",
            json!({"provider":"compatible","endpoint": format!("127.0.0.1:{port}")}),
        )
        .await
        .unwrap_err();
    assert_eq!(e, format!("Couldn't reach 127.0.0.1:{port}."));
}
