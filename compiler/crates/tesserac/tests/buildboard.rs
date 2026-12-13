mod support;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;
use support::*;

struct Service(Child);
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn listen(cmd: &mut Command, data: &Path) -> (Service, SocketAddr) {
    let mut server = Service(
        cmd.arg("127.0.0.1:0")
            .arg(data)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stdout = server.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let line = rx
        .recv_timeout(Duration::from_secs(15))
        .expect("server startup");
    let (_, address) = line.trim().split_once("http://").expect(&line);
    (server, address.parse().unwrap())
}

fn request(addr: SocketAddr, method: &str, path: &str, body: &str, status: u16) -> String {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (headers, content) = response.split_once("\r\n\r\n").expect(&response);
    assert!(
        headers.starts_with(&format!("HTTP/1.1 {status} ")),
        "{response}"
    );
    assert!(headers.contains("Content-Type: application/json"));
    assert!(headers.contains("X-Content-Type-Options: nosniff"));
    if method == "HEAD" {
        assert!(content.is_empty());
    } else {
        assert!(headers
            .lines()
            .any(|line| line == format!("Content-Length: {}", content.len())));
    }
    content.to_string()
}

#[test]
fn new_service_runs_outside_the_checkout() {
    let dir = Scratch::new("starter");
    let project = dir.0.join("test api");
    let create = || {
        let mut cmd = compiler();
        cmd.arg("new").arg(&project).arg("--server");
        cmd
    };
    success(&mut create());
    let (_server, addr) = listen(
        compiler()
            .current_dir(&project)
            .args(["run", "main.ter", "--"]),
        &dir.0,
    );
    assert_eq!(request(addr, "GET", "/health", "", 200), "{\"ok\":true}\n");
    assert_eq!(
        request(addr, "POST", "/echo", "hi!", 200),
        "{\"message\":\"hi!\"}\n"
    );
    std::fs::write(project.join("main.ter"), "// local edits").unwrap();
    assert!(!create().output().unwrap().status.success());
    assert_eq!(
        std::fs::read_to_string(project.join("main.ter")).unwrap(),
        "// local edits"
    );
}

#[test]
fn serve_update_and_restart_with_different_backends() {
    let dir = Scratch::new("buildboard");
    let app = "apps/buildboard.ter";
    let program = dir
        .0
        .join(format!("test program{}", std::env::consts::EXE_SUFFIX));
    success(compiler().args(["build", app, "-o"]).arg(&program));
    let (server, addr) = listen(compiler().args(["run", app, "--"]), &dir.0);
    assert_eq!(request(addr, "GET", "/health", "", 200), "{\"ok\":true}\n");
    request(addr, "GET", "/builds/tests", "", 404);
    request(addr, "PUT", "/builds/x/y", "passed", 400);
    request(addr, "PUT", "/builds/tests", "running", 200);
    let saved = request(addr, "PUT", "/builds/tests", "failed\r\nline \"1\"\nπ", 200);
    assert!(
        saved.starts_with(
            r#"{"job":"tests","status":"failed","detail":"line \"1\"\nπ","updated_ms":"#
        ),
        "{saved}"
    );
    request(addr, "PUT", "/builds/tests", "unknown", 400);
    request(addr, "PUT", "/builds/tests", &"a".repeat(2049), 413);
    assert_eq!(
        request(addr, "GET", "/builds/tests?view=ci", "", 200),
        saved
    );
    drop(server);

    let (server, addr) = listen(&mut Command::new(program), &dir.0);
    assert_eq!(request(addr, "GET", "/builds/tests", "", 200), saved);
    request(addr, "POST", "/builds/tests", "", 405);
    request(addr, "HEAD", "/health", "", 200);
    let passed = request(addr, "PUT", "/builds/tests", "passed", 200);
    assert!(passed.contains(r#""status":"passed""#));
    drop(server);

    let (_server, addr) = listen(compiler().args(["run", app, "--interpret", "--"]), &dir.0);
    assert_eq!(request(addr, "GET", "/builds/tests", "", 200), passed);
}
