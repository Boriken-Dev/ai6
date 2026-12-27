//! A provider's fetch whose read is interrupted goes on waiting for its answer.
//!
//! Linux ends a socket read that has a timeout with `EINTR` when a signal reaches its thread, whatever the handler's
//! flags, and also when the process is stopped and continued, which is what this test does: it needs no handler. It has
//! a test binary of its own, with one test, since the stop reaches every thread of the process.
#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use std::io::{BufRead as _, BufReader, ErrorKind, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::time::{Duration, Instant};

use ai6::station::account_host::{FetchLimits, HostAudit, StationAccountHost};
use ai6::station::limits::AccountLimits;
use ai6_api::account::{AccountHostContext, HttpRequest};

const PATIENCE: Duration = Duration::from_secs(30);

/// Whether a thread of this process is blocked in the system call that reads a socket.
fn reading_a_socket() -> bool {
    let recvfrom = if cfg!(target_arch = "x86_64") {
        "45 "
    } else {
        "207 "
    };
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .filter_map(Result::ok)
        .filter_map(|task| std::fs::read_to_string(task.path().join("syscall")).ok())
        .any(|line| line.starts_with(recvfrom))
}

/// Stops and continues this process while a client waits for what this thread is about to send.
fn interrupt_the_waiting_client() {
    let deadline = Instant::now() + PATIENCE;
    while !reading_a_socket() {
        assert!(Instant::now() < deadline, "nobody waited");
        std::thread::sleep(Duration::from_millis(5));
    }
    let status = Command::new("sh")
        .args([
            "-c",
            "kill -s STOP \"$1\"; sleep 0.2; kill -s CONT \"$1\"",
            "sh",
            &std::process::id().to_string(),
        ])
        .status()
        .unwrap();
    assert!(status.success());
}

/// Accepts one connection, reads a request's head when `head` says so, and answers `reply` after an interruption.
fn serve(
    listener: TcpListener,
    head: bool,
    reply: &'static [u8],
) -> std::thread::JoinHandle<TcpStream> {
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        if head {
            let mut reader = BufReader::new(&stream);
            let mut read = String::new();
            while reader.read_line(&mut read).unwrap() > 0 && !read.ends_with("\r\n\r\n") {}
        }
        interrupt_the_waiting_client();
        // Gone when the client gave up, which its own result reports.
        let _ = (&stream).write_all(reply);
        stream
    })
}

#[test]
fn a_fetch_interrupted_by_stopping_the_process_still_gets_its_answer() {
    // The stop does interrupt a read with a timeout: a client that does not read again loses its answer.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut plain = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let served = serve(listener, false, b"ok");
    plain.set_read_timeout(Some(PATIENCE)).unwrap();
    let ended = plain.read(&mut [0; 2]).map_err(|error| error.kind());
    assert_eq!(ended, Err(ErrorKind::Interrupted));
    drop(served.join().unwrap());

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let served = serve(
        listener,
        true,
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
    );
    let host = StationAccountHost::new(
        AccountHostContext::new("station-test"),
        FetchLimits::from(&AccountLimits::default()),
        HostAudit::new("station-test", |_| Ok(()), || 0.0),
    )
    .origins([&address])
    .object();
    let answer = host
        .egress("")
        .unwrap()
        .fetch(HttpRequest::new("GET", address.as_str()));
    drop(served.join().unwrap());
    let answer = answer.map_err(|error| error.message().to_owned()).unwrap();
    assert_eq!(
        (answer.status, answer.body.as_slice()),
        (200, b"ok".as_slice())
    );
}
