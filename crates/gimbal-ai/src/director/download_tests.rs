// SPDX-License-Identifier: GPL-3.0-or-later
//! AI6 + AI7's director parts: `hf.repo` against a fake Hub, and the
//! download jobs with a stand-in `hf` (a script whose behaviour each test
//! picks): progress, Pause and Resume, a stall retried without Xet, a
//! failure in words, Cancel, the space check, a restart, and the token
//! kept off the command line. The real scanner finds the finished model.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Config, Director, Endpoints, World, download};

struct H {
    root: PathBuf,
    dir: Arc<Director>,
    models: PathBuf,
    src: PathBuf,
}

impl Drop for H {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl H {
    fn mode(&self, m: &str) {
        std::fs::write(self.root.join("mode"), m).unwrap();
    }
    fn hf_log(&self) -> String {
        std::fs::read_to_string(self.root.join("hf.log")).unwrap_or_default()
    }
    fn size(&self) -> u64 {
        std::fs::metadata(&self.src).unwrap().len()
    }
    fn start(&self, files: Value) -> Result<Value, super::Fail> {
        download::start(
            &self.dir,
            &json!({"repo": "tester/test-model-GGUF", "revision": "abc123",
                    "files": files, "folder": self.models, "title": "Test · 4-bit",
                    "then": {"context": 8192}}),
        )
    }
    fn one_file(&self) -> Value {
        json!([{"path": "test-model-Q4_K_M.gguf", "bytes": self.size()}])
    }
    fn job(&self, id: u64) -> download::Job {
        download::list(&self.dir)
            .as_array()
            .unwrap()
            .iter()
            .map(|j| serde_json::from_value::<download::Job>(j.clone()).unwrap())
            .find(|j| j.job == id)
            .expect("the job is listed")
    }
    fn until(&self, id: u64, what: &str, ok: impl Fn(&download::Job) -> bool) -> download::Job {
        let begun = Instant::now();
        loop {
            let j = self.job(id);
            if ok(&j) {
                return j;
            }
            assert!(
                begun.elapsed() < Duration::from_secs(20),
                "{what}: still {} ({:?}); hf saw:\n{}",
                j.state,
                j.message,
                self.hf_log()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn harness(name: &str, hub: Option<String>) -> H {
    let root = std::env::temp_dir().join(format!("gimbal-ai7-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("sys-root/proc")).unwrap();
    std::fs::write(
        root.join("sys-root/proc/meminfo"),
        "MemTotal: 33554432 kB\nMemAvailable: 30000000 kB\n",
    )
    .unwrap();
    std::fs::write(
        root.join("sys-root/proc/cpuinfo"),
        "processor : 0\nmodel name : Test\nflags : avx2\n",
    )
    .unwrap();
    let mut dirs = crate::dirs::Dirs::under(&root.join("home"));
    dirs.runtime = root.join("run");
    std::fs::create_dir_all(dirs.config_home.join("gimbal")).unwrap();
    std::fs::write(dirs.agents(), r#"{"enabled": true}"#).unwrap();
    // A small real GGUF for the stand-in to "download".
    let src = root.join("src.gguf");
    std::fs::write(
        &src,
        crate::gguf::test_file::model("Test Model", "llama", 15, 4096, 200_000),
    )
    .unwrap();
    // The stand-in `hf`: argv, the token's presence and Xet go to hf.log;
    // `mode` picks what it does.
    let script = format!(
        r#"#!/usr/bin/env bash
mode=$(cat '{root}/mode' 2>/dev/null)
dir="$7"; file="$3"
echo "argv=$* token=${{HF_TOKEN:+set}} xet_off=${{HF_HUB_DISABLE_XET:-0}} hp=${{HF_XET_HIGH_PERFORMANCE:-}}" >> '{root}/hf.log'
mkdir -p "$dir/.cache/huggingface/download" "$(dirname "$dir/$file")"
inc="$dir/.cache/huggingface/download/$$.incomplete"
case "$mode" in
  fail) echo "huggingface_hub.errors.GatedRepoError: 401 Client Error. Cannot access gated repo" >&2; exit 1 ;;
  stall) if [ "${{HF_HUB_DISABLE_XET:-0}}" != 1 ]; then head -c 1000 /dev/zero > "$inc"; exec sleep 30; fi ;;
esac
delay=0.02; [ "$mode" = slow ] && delay=0.3
size=$(stat -c %s '{src}')
for i in 1 2 3 4 5 6 7 8 9 10; do head -c $((size*i/10)) '{src}' > "$inc"; sleep $delay; done
mv "$inc" "$dir/$file"
"#,
        root = root.display(),
        src = src.display()
    );
    let hf = root.join("hf");
    std::fs::write(&hf, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hf, std::fs::Permissions::from_mode(0o755)).unwrap();
    let secret = root.join("secret-tool");
    std::fs::write(
        &secret,
        "#!/usr/bin/env bash\n[ \"$5\" = huggingface ] && [ -f \"$(dirname \"$0\")/token\" ] && cat \"$(dirname \"$0\")/token\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o755)).unwrap();
    let rec = Arc::new(crate::sys::Recorded::new(&root.join("rec")));
    std::fs::create_dir_all(&rec.root).unwrap();
    let world = World {
        run: rec.clone(),
        http: rec,
        dirs,
        apps_json: root.join("apps.json"),
        root: root.join("sys-root"),
        ai_tools: root.join("ai-tools.json"),
        secret_tool: Some(secret),
        endpoints: Endpoints {
            hf: hub.unwrap_or_else(|| "http://127.0.0.1:9".into()),
            ..Endpoints::default()
        },
        agent_bin_dir: None,
        hf_program: Some(hf),
    };
    let cfg = Config {
        stall_after: Duration::from_millis(700),
        download_poll: Duration::from_millis(25),
        ..Config::default()
    };
    let dir = Director::with(cfg, world, Vec::new(), super::real_scanner());
    let models = root.join("Models");
    H {
        root,
        dir,
        models,
        src,
    }
}

#[test]
fn a_download_finishes_and_the_scan_finds_the_model() {
    let h = harness("ok", None);
    let id = h.start(h.one_file()).unwrap()["job"].as_u64().unwrap();
    let j = h.until(id, "done", |j| j.state == "done");
    assert_eq!(j.bytes, h.size());
    let target = h.models.join("test-model-GGUF");
    assert_eq!(j.target, target);
    assert!(target.join("test-model-Q4_K_M.gguf").is_file());
    assert!(target.join(download::MARKER).is_file());
    // No leftover partial copies.
    let partials: Vec<_> = std::fs::read_dir(target.join(".cache/huggingface/download"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "incomplete"))
        .collect();
    assert!(partials.is_empty());
    // The folder joined the models folders and the model was found.
    assert!(
        h.dir.settings_now().has(&h.models) || {
            crate::settings::Settings::load(&h.dir.world.dirs.settings()).has(&h.models)
        }
    );
    assert_eq!(j.models.len(), 1, "{j:?}");
    // The tier's starting context was set.
    let s = crate::settings::Settings::load(&h.dir.world.dirs.settings());
    assert_eq!(s.model(&j.models[0]).context, Some(8192));
    // hf ran with Xet in high-performance mode and the revision; no token
    // was set because the keyring has none.
    let log = h.hf_log();
    assert!(log.contains("--revision abc123"), "{log}");
    assert!(log.contains("hp=1") && log.contains("xet_off=0") && !log.contains("token=set"));
    let text = std::fs::read_to_string(h.dir.world.dirs.log()).unwrap();
    assert!(
        text.contains("download-started") && text.contains("download-done"),
        "{text}"
    );
    // Nothing is left to come back after a restart.
    assert!(!h.dir.world.dirs.downloads().exists());
}

#[test]
fn the_token_goes_to_hfs_environment_never_its_arguments_or_the_log() {
    let h = harness("token", None);
    std::fs::write(h.root.join("token"), "hf_secret_test_token").unwrap();
    let id = h.start(h.one_file()).unwrap()["job"].as_u64().unwrap();
    h.until(id, "done", |j| j.state == "done");
    let log = h.hf_log();
    assert!(log.contains("token=set"), "{log}");
    assert!(!log.contains("hf_secret_test_token"));
    let text = std::fs::read_to_string(h.dir.world.dirs.log()).unwrap();
    assert!(!text.contains("hf_secret_test_token"));
}

#[test]
fn pause_resume_and_a_restart_shows_it_paused() {
    let h = harness("pause", None);
    h.mode("slow");
    let id = h.start(h.one_file()).unwrap()["job"].as_u64().unwrap();
    h.until(id, "some bytes", |j| j.bytes > 0);
    download::pause(&h.dir, &json!({"job": id})).unwrap();
    let j = h.until(id, "paused", |j| j.state == "paused");
    assert_eq!(j.speed, 0);
    // Kept for a restart: a new director lists it as Paused.
    assert!(h.dir.world.dirs.downloads().exists());
    let again = Director::with(
        Config::default(),
        World {
            run: h.dir.world.run.clone(),
            http: h.dir.world.http.clone(),
            dirs: h.dir.world.dirs.clone(),
            apps_json: h.dir.world.apps_json.clone(),
            root: h.dir.world.root.clone(),
            ai_tools: h.dir.world.ai_tools.clone(),
            secret_tool: h.dir.world.secret_tool.clone(),
            endpoints: Endpoints::default(),
            agent_bin_dir: None,
            hf_program: h.dir.world.hf_program.clone(),
        },
        Vec::new(),
        super::real_scanner(),
    );
    let listed = download::list(&again);
    assert_eq!(listed[0]["state"], "paused");
    assert_eq!(listed[0]["job"], id);
    // Resume carries on to the end (the file in progress starts over).
    h.mode("ok");
    download::resume(&h.dir, &json!({"job": id})).unwrap();
    h.until(id, "done after resume", |j| j.state == "done");
}

#[test]
fn a_stall_is_tried_again_without_xet() {
    let h = harness("stall", None);
    h.mode("stall");
    let id = h.start(h.one_file()).unwrap()["job"].as_u64().unwrap();
    h.until(id, "done", |j| j.state == "done");
    let log = h.hf_log();
    let runs: Vec<&str> = log.lines().collect();
    assert_eq!(runs.len(), 2, "{log}");
    assert!(runs[0].contains("xet_off=0") && runs[1].contains("xet_off=1"));
    let text = std::fs::read_to_string(h.dir.world.dirs.log()).unwrap();
    assert!(
        text.contains("download-retry") && text.contains("stalled"),
        "{text}"
    );
}

#[test]
fn a_failure_is_said_in_plain_words_after_one_retry() {
    let h = harness("fail", None);
    h.mode("fail");
    let id = h.start(h.one_file()).unwrap()["job"].as_u64().unwrap();
    let j = h.until(id, "failed", |j| j.state == "failed");
    assert!(
        j.message
            .as_deref()
            .unwrap_or("")
            .contains("needs a sign-in"),
        "{j:?}"
    );
    assert_eq!(h.hf_log().lines().count(), 2);
    let text = std::fs::read_to_string(h.dir.world.dirs.log()).unwrap();
    assert!(text.contains("download-failed"));
}

#[test]
fn cancel_deletes_only_what_it_fetched() {
    let h = harness("cancel", None);
    h.mode("slow");
    // Something of the person's own in the models folder stays.
    std::fs::create_dir_all(&h.models).unwrap();
    std::fs::write(h.models.join("mine.gguf"), "keep").unwrap();
    let id = h.start(h.one_file()).unwrap()["job"].as_u64().unwrap();
    h.until(id, "some bytes", |j| j.bytes > 0);
    download::cancel(&h.dir, &json!({"job": id})).unwrap();
    h.until(id, "cancelled", |j| j.state == "cancelled");
    assert!(!h.models.join("test-model-GGUF").exists());
    assert!(h.models.join("mine.gguf").is_file());
}

#[test]
fn not_enough_room_bad_paths_and_a_taken_folder() {
    let h = harness("checks", None);
    let e = h
        .start(json!([{"path": "huge.gguf", "bytes": 4_000_000_000_000_000_000u64}]))
        .unwrap_err();
    assert_eq!(e.code, "space");
    assert!(e.message.contains("isn't room"), "{}", e.message);
    let e = h
        .start(json!([{"path": "../evil.gguf", "bytes": 1}]))
        .unwrap_err();
    assert_eq!(e.code, "bad");
    // A folder of the same name with someone else's files: owner-name.
    std::fs::create_dir_all(h.models.join("test-model-GGUF")).unwrap();
    std::fs::write(h.models.join("test-model-GGUF/x"), "x").unwrap();
    assert_eq!(
        download::target_for(&h.models, "tester/test-model-GGUF"),
        h.models.join("tester-test-model-GGUF")
    );
}

type Answer = (&'static str, u16, Vec<(&'static str, String)>, String);

/// A fake Hub: canned answers by the longest matching path prefix. `make`
/// gets the fake's own address (for `Link` headers).
fn fake_hub(make: impl FnOnce(&str) -> Vec<Answer>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let answers = make(&base);
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap_or(0);
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
            let found = answers
                .iter()
                .filter(|(p, ..)| path.starts_with(p))
                .max_by_key(|(p, ..)| p.len());
            let (status, headers, body) = match found {
                Some((_, st, h, b)) => (*st, h.clone(), b.clone()),
                None => (404, Vec::new(), "{}".into()),
            };
            let mut w = s;
            let mut text = format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (k, v) in headers {
                text.push_str(&format!("{k}: {v}\r\n"));
            }
            text.push_str("\r\n");
            text.push_str(&body);
            let _ = w.write_all(text.as_bytes());
        }
    });
    base
}

#[test]
fn a_gated_repo_and_one_that_isnt_there() {
    let base =
        fake_hub(|_| {
            vec![
            (
                "/api/models/acme/m-GGUF",
                200,
                vec![],
                json!({"id": "acme/m-GGUF", "sha": "c0ffee", "gated": "manual"}).to_string(),
            ),
            (
                "/api/models/acme/m-GGUF/tree/c0ffee",
                200,
                vec![],
                json!([
                    {"type": "file", "path": "LICENSE.txt", "size": 7000},
                    {"type": "file", "path": "model.safetensors", "lfs": {"size": 3_000_000_000u64}}
                ])
                .to_string(),
            ),
            // Gated repos keep their licence public (step 0, Dec 17): the
            // licence sorts first in the row, so the check must ask about
            // the model file.
            ("/acme/m-GGUF/resolve/c0ffee/LICENSE.txt", 206, vec![], "x".into()),
            (
                "/acme/m-GGUF/resolve/",
                401,
                vec![("X-Error-Code", "GatedRepo".into())],
                "{}".into(),
            ),
            (
                "/api/models/nobody/none",
                401,
                vec![],
                "{\"error\":\"Invalid username or password.\"}".into(),
            ),
        ]
        });
    let h = harness("gated", Some(base));
    let v = download::repo(
        &h.dir,
        &json!({"text": "https://huggingface.co/acme/m-GGUF"}),
    )
    .unwrap();
    assert_eq!(v["revision"], "c0ffee");
    assert_eq!(v["gated"], true);
    assert_eq!(v["access"], "needs_token", "{v}");
    assert_eq!(v["rows"][0]["files"][0]["path"], "LICENSE.txt");
    // With a token the Hub doesn't accept: rejected, not "needs a sign-in".
    std::fs::write(h.root.join("token"), "hf_wrong").unwrap();
    let v = download::repo(&h.dir, &json!({"text": "acme/m-GGUF", "fresh": true})).unwrap();
    assert_eq!(v["access"], "token_rejected");
    let none = download::repo(&h.dir, &json!({"text": "nobody/none"})).unwrap();
    assert!(
        none["problem"]
            .as_str()
            .unwrap()
            .contains("no model called nobody/none"),
        "{none}"
    );
    assert_eq!(none["rows"], json!([]));
    let e = download::repo(&h.dir, &json!({"text": "https://example.com/x"})).unwrap_err();
    assert!(e.message.contains("Paste a Hugging Face link"));
}

#[test]
fn a_second_page_is_followed_and_rows_carry_their_fit() {
    let base = fake_hub(|base| {
        vec![
            (
                "/api/models/acme/m-GGUF",
                200,
                vec![],
                json!({"id": "acme/m-GGUF", "sha": "c0ffee", "gated": false}).to_string(),
            ),
            (
                "/api/models/acme/m-GGUF/tree/c0ffee?recursive=true",
                200,
                vec![(
                    "Link",
                    format!("<{base}/api/models/acme/m-GGUF/tree/c0ffee?cursor=2>; rel=\"next\""),
                )],
                json!([
                    {"type": "file", "path": "m-Q4_K_M-00001-of-00002.gguf", "lfs": {"size": 3_000_000_000u64}},
                    {"type": "directory", "path": "MTP", "size": 0}
                ])
                .to_string(),
            ),
            (
                "/api/models/acme/m-GGUF/tree/c0ffee?cursor=2",
                200,
                vec![],
                json!([
                    {"type": "file", "path": "m-Q4_K_M-00002-of-00002.gguf", "lfs": {"size": 2_000_000_000u64}},
                    {"type": "file", "path": "mmproj-F16.gguf", "lfs": {"size": 500_000_000u64}},
                    {"type": "file", "path": "m-Q8_0.gguf", "lfs": {"size": 40_000_000_000u64}}
                ])
                .to_string(),
            ),
        ]
    });
    let h = harness("pages", Some(base));
    let v = download::repo(&h.dir, &json!({"text": "acme/m-GGUF"})).unwrap();
    let rows = v["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{v}");
    assert_eq!(rows[0]["quant"], "Q4_K_M");
    assert_eq!(rows[0]["files"].as_array().unwrap().len(), 3);
    assert_eq!(rows[0]["bytes"], 5_500_000_000u64);
    assert!(rows[0]["mmproj"].as_bool().unwrap());
    // 32 GB of RAM, no graphics card: 5.5 GB fits on the processor; 40 GB
    // doesn't.
    assert_eq!(rows[0]["fit"], "partly");
    assert_eq!(rows[0]["fit_words"], "fits, on the processor");
    assert_eq!(rows[1]["fit"], "no");
    assert!(v.get("access").is_none());
    assert_eq!(v["engine_hint"], "llama-cpp");
}

#[test]
fn recommend_reads_this_computer_and_the_hidden_switch() {
    let h = harness("recommend", None);
    let v = download::recommend(&h.dir);
    // 32 GB, no graphics card, AVX2: tier 2a.
    assert_eq!(v["recommendation"]["tier"], "2a", "{v}");
    assert_eq!(
        v["recommendation"]["why"],
        "32 GB of memory and no graphics card of its own"
    );
    assert_eq!(v["hidden"], false);
    assert!(v["recommendation"]["installed"].is_null());
}
