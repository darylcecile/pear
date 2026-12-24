use super::*;
use std::{
    io::{BufRead, BufReader},
    net::{Shutdown, SocketAddr, TcpStream},
    process::{Child, Stdio},
    sync::mpsc,
    thread,
    time::Instant,
};

struct Service(Child);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn request(address: SocketAddr, input: &[u8], status: &str, body: &str) {
    let timeout = Duration::from_secs(3);
    let mut socket = TcpStream::connect_timeout(&address, timeout).unwrap();
    socket.set_read_timeout(Some(timeout)).unwrap();
    socket.set_write_timeout(Some(timeout)).unwrap();
    socket.write_all(input).unwrap();
    if !input.ends_with(b"\r\n\r\n") {
        socket.shutdown(Shutdown::Write).unwrap();
    }
    let mut response = String::new();
    socket.take(4096).read_to_string(&mut response).unwrap();
    let (headers, content) = response.split_once("\r\n\r\n").unwrap();
    assert_eq!(
        headers.lines().next().unwrap(),
        format!("HTTP/1.1 {status}")
    );
    assert!(headers.lines().any(|line| line == "Connection: close"));
    assert!(
        headers
            .lines()
            .any(|line| line == format!("Content-Length: {}", body.len()))
    );
    assert_eq!(content, body);
}

#[test]
fn compiled_web_service_routes_multiple_clients_and_bounds_input() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/web/main.pr");
    let source = SourceFile::new(path.to_string_lossy(), fs::read_to_string(&path).unwrap());
    let program = pear_parser::parse(&source).unwrap();
    let entry = ModuleUnit { source, program };
    let modules = pear_checker::load_modules(&entry, &[]).unwrap();
    let program = pear_checker::check(entry, modules);
    assert!(program.is_ok(), "{:#?}", program.diagnostics);
    let result = CheckResult {
        program,
        proofs: vec![],
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    };
    let directory = Directory::new();
    let artifact = pear_backend::compile(&result, &directory.options(Target::Native)).unwrap();
    let mut command = Command::new(artifact.path);
    let mut service = Service(command.stdout(Stdio::piped()).spawn().unwrap());
    let stdout = service.0.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if sender.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    let url = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
    let address: SocketAddr = url.strip_prefix("http://").unwrap().parse().unwrap();
    assert!(address.ip().is_loopback() && address.port() != 0);

    // The CRLF pairs straddle the server's 512-byte read boundary.
    let mut split = String::from("GET / HTTP/1.1\r\nHost: local\r\nX-Padding: ");
    split.push_str(&"x".repeat(510 - split.len()));
    split.push_str("\r\n\r\n");
    request(address, split.as_bytes(), "200 OK", "Hello, 🍐!\n");
    request(
        address,
        b"GET / HTTP/1.1\r\n",
        "400 Bad Request",
        "Bad request\n",
    );
    request(
        address,
        b"GET / HTTP/1.1\r\nHost: local\r\nTransfer-Encoding: chunked\r\n\r\n",
        "400 Bad Request",
        "Bad request\n",
    );
    request(
        address,
        &[b'x'; 4096],
        "431 Request Header Fields Too Large",
        "Request limit exceeded\n",
    );
    request(
        address,
        b"GET /other HTTP/1.1\r\nHost: local\r\n\r\n",
        "404 Not Found",
        "Not found\n",
    );
    request(
        address,
        b"GET /health HTTP/1.1\r\nHost: local\r\n\r\n",
        "200 OK",
        "ok\n",
    );
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(status) = service.0.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        assert!(Instant::now() < deadline, "service failed to stop");
        thread::sleep(Duration::from_millis(10));
    }
}
