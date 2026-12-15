// SPDX-License-Identifier: GPL-3.0-or-later
//! AI8b's sandbox tests that actually run bubblewrap and pasta. Each is
//! skipped with a line when bwrap or pasta isn't found (as in check.sh's
//! shell without them).

use std::io::{BufRead, Read};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

use gimbal_ai::tools::sandbox::{self, SandboxPaths, SandboxSpec};
use gimbal_ai::tools::{GrantedFolder, Grants};

fn find_prog(env: &str, name: &str) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(env).filter(|v| !v.is_empty()) {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

fn setup(name: &str) -> Option<(SandboxPaths, PathBuf, PathBuf)> {
    let bwrap = find_prog("GIMBAL_BWRAP", "bwrap");
    let pasta = find_prog("GIMBAL_PASTA", "pasta");
    let ip = find_prog("GIMBAL_IP", "ip");
    let (Some(bwrap), Some(pasta), Some(ip)) = (bwrap, pasta, ip) else {
        eprintln!("skipping sandbox test {name}: bwrap, pasta or ip isn't installed");
        return None;
    };
    let root =
        std::env::temp_dir().join(format!("gimbal-ai8b-sandbox-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("home");
    let tool_dir = home.join(".local/share/gimbal-ai/tools/t");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::create_dir_all(home.join("Documents/Notes")).unwrap();
    std::fs::create_dir_all(&tool_dir).unwrap();
    std::fs::write(home.join(".ssh/id_test"), "TOP-SECRET").unwrap();
    std::fs::write(home.join(".claude.json"), "SECRET-CLAUDE").unwrap();
    std::fs::write(home.join("Documents/Notes/note.txt"), "hello notes").unwrap();
    let resolv = root.join("generated.resolv.conf");
    let mut paths = match sandbox::real_paths(&tool_dir, &resolv) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("skipping sandbox test {name}: {e}");
            return None;
        }
    };
    paths.bwrap = bwrap;
    paths.pasta = pasta;
    paths.ip = ip;
    if let Some(sh) = find_prog("GIMBAL_SH", "sh") {
        paths.sh = sh;
    }
    Some((paths, home, tool_dir))
}

fn run_with(
    paths: &SandboxPaths,
    home: &Path,
    tool_dir: &Path,
    grants: Grants,
    script: &str,
    runtime_dir: Option<PathBuf>,
) -> (bool, String) {
    let spec = SandboxSpec {
        tool_dir: tool_dir.to_path_buf(),
        real_home: home.to_path_buf(),
        grants,
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        env: Default::default(),
        desktop_socket: None,
        bind_program: None,
        runtime_dir,
    };
    let cmd = sandbox::sandbox_command(paths, &spec);
    let mut c = Command::new(&cmd.argv[0]);
    c.args(&cmd.argv[1..]).env_clear();
    for (k, v) in &cmd.env {
        c.env(k, v);
    }
    let out = c.output().expect("spawn sandbox");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

fn run(
    paths: &SandboxPaths,
    home: &Path,
    tool_dir: &Path,
    grants: Grants,
    script: &str,
) -> (bool, String) {
    run_with(paths, home, tool_dir, grants, script, None)
}

#[test]
fn secrets_stay_hidden_and_grants_work() {
    let Some((paths, home, tool_dir)) = setup("secrets") else {
        return;
    };
    let grants = Grants {
        folders: vec![GrantedFolder {
            path: home.display().to_string(),
            write: false,
        }],
        ..Default::default()
    };
    let script = format!(
        "echo own > \"$HOME/own.txt\"; cat \"{home}/Documents/Notes/note.txt\"; if [ -z \"$(cat \"{home}/.ssh/id_test\" 2>/dev/null)\" ]; then echo HIDDEN_SSH; else echo LEAK_SSH; fi; if [ -z \"$(cat \"{home}/.claude.json\" 2>/dev/null)\" ]; then echo HIDDEN_CLAUDE; else echo LEAK_CLAUDE; fi",
        home = home.display()
    );
    let (ok, out) = run(&paths, &home, &tool_dir, grants, &script);
    assert!(ok, "{out}");
    assert!(out.contains("hello notes"), "{out}");
    assert!(out.contains("HIDDEN_SSH"), "{out}");
    assert!(out.contains("HIDDEN_CLAUDE"), "{out}");
    assert!(
        tool_dir.join("home/own.txt").exists(),
        "own folder wasn't writable: {out}"
    );
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn a_granted_folder_is_read_only_unless_granted_write() {
    let Some((paths, home, tool_dir)) = setup("write") else {
        return;
    };
    let notes = home.join("Documents/Notes");
    let ro = Grants {
        folders: vec![GrantedFolder {
            path: notes.display().to_string(),
            write: false,
        }],
        ..Default::default()
    };
    let script = format!(
        "echo changed > \"{}/note.txt\" 2>/dev/null && echo WROTE || echo REFUSED",
        notes.display()
    );
    let (ok, out) = run(&paths, &home, &tool_dir, ro, &script);
    assert!(ok, "{out}");
    assert!(out.contains("REFUSED"), "{out}");
    let rw = Grants {
        folders: vec![GrantedFolder {
            path: notes.display().to_string(),
            write: true,
        }],
        ..Default::default()
    };
    let (ok, out) = run(&paths, &home, &tool_dir, rw, &script);
    assert!(ok, "{out}");
    assert!(out.contains("WROTE"), "{out}");
    assert_eq!(
        std::fs::read_to_string(notes.join("note.txt"))
            .unwrap()
            .trim(),
        "changed"
    );
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn a_local_server_is_blocked_and_reachable_with_the_grant() {
    let Some((paths, home, tool_dir)) = setup("network") else {
        return;
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop2 = stop.clone();
    let t = std::thread::spawn(move || {
        let mut accepted = 0;
        while !stop2.load(std::sync::atomic::Ordering::SeqCst) || accepted == 0 {
            if let Ok((mut s, _)) = listener.accept() {
                let mut buf = [0u8; 200];
                let _ = s.read(&mut buf);
                let _ = std::io::Write::write_all(
                    &mut s,
                    b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\nok",
                );
                accepted += 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        accepted
    });
    let script = format!(
        "python3 -c 'import socket; s=socket.socket(); s.settimeout(2); e=s.connect_ex((\"127.0.0.1\",{port})); print(\"CONNECTED\" if e==0 else f\"BLOCKED {{e}}\")'"
    );
    let (ok, out) = run(&paths, &home, &tool_dir, Grants::default(), &script);
    assert!(ok, "{out}");
    assert!(out.contains("BLOCKED"), "{out}");
    let grant = Grants {
        local_network: true,
        ..Default::default()
    };
    let (ok, out) = run(&paths, &home, &tool_dir, grant, &script);
    assert!(ok, "{out}");
    assert!(out.contains("CONNECTED"), "{out}");
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let n = t.join().unwrap();
    assert!(n >= 1);
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn a_private_address_fails_at_once() {
    let Some((paths, home, tool_dir)) = setup("private") else {
        return;
    };
    let script = "python3 -c 'import socket,time; t=time.time(); s=socket.socket(); s.settimeout(2); e=s.connect_ex((\"192.168.1.1\",80)); print(e, round(time.time()-t,2))'".to_string();
    let (ok, out) = run(&paths, &home, &tool_dir, Grants::default(), &script);
    assert!(ok, "{out}");
    let e: i32 = out
        .split_whitespace()
        .next()
        .and_then(|x| x.parse().ok())
        .unwrap_or(0);
    let secs: f64 = out
        .split_whitespace()
        .nth(1)
        .and_then(|x| x.parse().ok())
        .unwrap_or(9.0);
    assert_ne!(e, 0, "192.168.1.1 connected: {out}");
    assert!(secs < 2.0, "took {secs}s: {out}");
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn dns_and_an_outside_https_request_work() {
    let Some((paths, home, tool_dir)) = setup("dns") else {
        return;
    };
    let script = "python3 -c 'import socket,urllib.request; print(socket.getaddrinfo(\"registry.modelcontextprotocol.io\",443)[0][4][0]); r=urllib.request.urlopen(\"https://registry.modelcontextprotocol.io/v0.1/servers?limit=1\",timeout=15); print(\"HTTPS\",r.status)'".to_string();
    let (ok, out) = run(&paths, &home, &tool_dir, Grants::default(), &script);
    if !ok {
        eprintln!("skipping dns test: offline ({out})");
        let _ = std::fs::remove_dir_all(home.parent().unwrap());
        return;
    }
    assert!(out.contains("HTTPS 200"), "{out}");
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn dns_works_with_a_resolver_in_a_blocked_range() {
    let Some((paths, home, tool_dir)) = setup("blocked-dns") else {
        return;
    };
    let root = home.parent().unwrap().to_path_buf();
    let server = root.join("dns_server.py");
    std::fs::write(
        &server,
        r#"import socket,struct,sys
addr=sys.argv[1]
s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM)
s.bind((addr,53))
while True:
    data,peer=s.recvfrom(4096)
    tid=data[:2]; q=data[12:]
    end=q.find(b'\0')
    if end<0: continue
    name=q[:end+1]; rest=q[end+1:]
    hdr=tid+struct.pack('!HHHHH',0x8180,1,1,0,0)
    ans=b'\xc0\x0c'+struct.pack('!HHIH',1,1,60,4)+bytes([203,0,113,7])
    s.sendto(hdr+name+rest[:4]+ans,peer)
"#,
    )
    .unwrap();
    let query = root.join("query.py");
    std::fs::write(
        &query,
        r#"import socket,struct,random,sys
resolv=open(sys.argv[1]).read()
server=[l.split()[1] for l in resolv.splitlines() if l.startswith('nameserver')][0]
s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); s.settimeout(5)
hdr=struct.pack('!HHHHHH',random.randint(0,65535),0x0100,1,0,0,0)
q=b'\x08testname\x07example\x03com\x00'+struct.pack('!HH',1,1)
s.sendto(hdr+q,(server,53))
try:
 d,_=s.recvfrom(2048)
 print('ANSWER',d[-4:])
except Exception as e: print('ERR',repr(e))
"#,
    )
    .unwrap();
    let script = root.join("netns.sh");
    let ip = paths.ip.display();
    let pasta = paths.pasta.display();
    let resolv_path = paths.generated_resolv.display();
    let sh = paths.sh.display();
    std::fs::write(
        &script,
        format!(
            r#"set -e
{ip} link set lo up
{ip} addr add 100.64.0.1/32 dev lo
python3 {server} 100.64.0.1 >/dev/null 2>&1 &
SPID=$!
trap 'kill $SPID 2>/dev/null || true' EXIT
sleep 0.3
{ip} route add default dev lo || true
{pasta} -q --config-net --no-map-gw -T none -U none --dns-forward 192.0.2.3 --dns-host 100.64.0.1 -- {sh} -c 'python3 {query} {resolv}'
"#,
            server = server.display(),
            query = query.display(),
            resolv = resolv_path,
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new("unshare").args(["-Urn"]).arg(&script).output();
    match out {
        Ok(o) if o.status.success() => {
            let text = String::from_utf8_lossy(&o.stdout);
            assert!(
                text.contains("ANSWER"),
                "{text}{}",
                String::from_utf8_lossy(&o.stderr)
            );
        }
        Ok(o) => {
            eprintln!(
                "skipping blocked-range DNS test: userns unavailable ({})",
                String::from_utf8_lossy(&o.stderr)
            );
        }
        Err(e) => eprintln!("skipping blocked-range DNS test: {e}"),
    }
    let _ = std::fs::remove_dir_all(&root);
    let _ = &tool_dir;
}

#[test]
fn a_tool_cannot_rewrite_its_own_pin() {
    let Some((paths, home, tool_dir)) = setup("pin") else {
        return;
    };
    let original = r#"{"pin":"local:abc123"}"#;
    std::fs::write(tool_dir.join("pin.json"), original).unwrap();
    let script = "if (echo changed > pin.json) 2>/dev/null; then echo WROTE; else echo REFUSED; fi; cat pin.json";
    let (ok, out) = run(&paths, &home, &tool_dir, Grants::default(), script);
    assert!(ok, "{out}");
    assert!(out.contains("REFUSED"), "{out}");
    assert!(out.contains("local:abc123"), "{out}");
    assert_eq!(
        std::fs::read_to_string(tool_dir.join("pin.json")).unwrap(),
        original
    );
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn a_tool_listening_inside_does_not_open_a_port_on_the_host() {
    let Some((paths, home, tool_dir)) = setup("ports") else {
        return;
    };
    let mut chosen = None;
    for port in 13500..13600u16 {
        if let Ok(l) = TcpListener::bind(("127.0.0.1", port)) {
            drop(l);
            chosen = Some(port);
            break;
        }
    }
    let Some(port) = chosen else {
        eprintln!("skipping port test: no free port in 13500-13599");
        let _ = std::fs::remove_dir_all(home.parent().unwrap());
        return;
    };
    let spec = SandboxSpec {
        tool_dir: tool_dir.clone(),
        real_home: home.clone(),
        grants: Grants::default(),
        program: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            format!(
                "python3 -c 'import socket,time; s=socket.socket(); s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1); s.bind((\"0.0.0.0\",{port})); s.listen(); print(\"READY\",flush=True); time.sleep(1)'"
            ),
        ],
        env: Default::default(),
        desktop_socket: None,
        bind_program: None,
        runtime_dir: None,
    };
    let cmd = sandbox::sandbox_command(&paths, &spec);
    let mut c = Command::new(&cmd.argv[0]);
    c.args(&cmd.argv[1..]).env_clear();
    for (k, v) in &cmd.env {
        c.env(k, v);
    }
    c.stdout(std::process::Stdio::piped());
    c.stderr(std::process::Stdio::piped());
    let mut child = c.spawn().expect("spawn sandbox");
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::BufReader::new(stderr).read_to_string(&mut s);
    });
    let line = rx
        .recv_timeout(std::time::Duration::from_secs(15))
        .unwrap_or_default();
    assert!(line.contains("READY"), "sandbox didn't listen: {line}");
    let ss = Command::new("ss").args(["-ltn"]).output();
    if let Ok(o) = ss {
        let text = String::from_utf8_lossy(&o.stdout);
        let listening = text.lines().skip(1).any(|l| {
            l.split_whitespace()
                .nth(3)
                .is_some_and(|a| a.ends_with(&format!(":{port}")))
        });
        assert!(!listening, "the host is listening on {port}:\n{text}");
    }
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", port)).is_err(),
        "the host can reach port {port}"
    );
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn the_runtime_folder_stays_hidden_even_when_granted() {
    let Some((paths, home, tool_dir)) = setup("runtime") else {
        return;
    };
    let runtime = home.parent().unwrap().join("run/user/1000");
    std::fs::create_dir_all(runtime.join("gimbal-ai")).unwrap();
    std::fs::write(runtime.join("bus"), "dbus").unwrap();
    std::fs::write(runtime.join("gimbal-ai/control.sock"), "sock").unwrap();
    let grants = Grants {
        folders: vec![GrantedFolder {
            path: runtime.display().to_string(),
            write: false,
        }],
        ..Default::default()
    };
    let script = format!(
        "if [ -e {rt}/bus ] || [ -e {rt}/gimbal-ai/control.sock ]; then echo VISIBLE; ls -la {rt}; else echo HIDDEN; fi",
        rt = runtime.display()
    );
    let (ok, out) = run_with(
        &paths,
        &home,
        &tool_dir,
        grants,
        &script,
        Some(runtime.clone()),
    );
    assert!(ok, "{out}");
    assert!(out.contains("HIDDEN"), "{out}");
    assert!(!out.contains("VISIBLE"), "{out}");
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}
