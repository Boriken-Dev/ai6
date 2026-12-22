//! `ai6ctl events --follow` against a gateway that stops and starts again: the reading goes on from
//! its cursor, so nothing is read twice and nothing in between is lost.

use std::io::{BufRead, BufReader};
use std::net::{SocketAddr, TcpListener};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::routing::any;

/// The following `ai6ctl`, ended with the test however it ends.
struct Follower(Child);

impl Drop for Follower {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The queries the stand-in was asked, in order.
type Asked = Arc<Mutex<Vec<String>>>;

/// One item, and the cursor that goes on after it; an empty page for a reader already there.
fn page(query: &str, asked_with: &str, id: &str, cursor: &str) -> String {
    let items = if query.contains(asked_with) {
        format!(
            r#"{{"id":"{id}","at":1.0,"kind":"lifecycle","action":"working","operation_id":"G"}}"#
        )
    } else {
        String::new()
    };
    format!(r#"{{"operation_id":"G","items":[{items}],"next_cursor":"{cursor}"}}"#)
}

/// A gateway on `address` that gives `id` and `cursor` to a read asked with `asked_with`. Dropping
/// what it returns ends it and every connection to it.
fn gateway(
    address: SocketAddr,
    asked: Asked,
    (asked_with, id, cursor): (&'static str, &'static str, &'static str),
) -> (tokio::runtime::Runtime, SocketAddr) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let answer = move |State(asked): State<Asked>, uri: axum::http::Uri| async move {
        let query = uri.query().unwrap_or_default().to_owned();
        let answer = page(&query, asked_with, id, cursor);
        asked.lock().unwrap().push(query);
        answer
    };
    let app = Router::new().fallback(any(answer)).with_state(asked);
    let listener = (0..100)
        .find_map(|_| {
            TcpListener::bind(address)
                .map_err(|_| std::thread::sleep(Duration::from_millis(50)))
                .ok()
        })
        .expect("the address is free again");
    let bound = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    runtime.spawn(async move {
        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
        axum::serve(listener, app).await.unwrap();
    });
    (runtime, bound)
}

#[test]
fn following_goes_on_from_its_cursor_over_a_restart_of_the_gateway() {
    let asked = Asked::default();
    let any_port = SocketAddr::from(([127, 0, 0, 1], 0));
    let (first, address) = gateway(any_port, asked.clone(), ("since=0", "event:a", "c1"));
    let child = Command::new(env!("CARGO_BIN_EXE_ai6ctl"))
        .args(["--server", &format!("http://{address}")])
        .args(["events", "--operation", "G", "--follow", "--since", "0"])
        .args(["--interval", "1", "-o", "json"])
        .env("UNEX_ACCESS_TOKEN", "fixture")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Follower(child);
    let mut out = BufReader::new(child.0.stdout.take().unwrap()).lines();
    let mut err = BufReader::new(child.0.stderr.take().unwrap()).lines();
    let mut until = |id: &str| {
        // A page comes every second while it waits: twenty without the item is a miss, not a wait.
        out.by_ref()
            .take(20)
            .map(|line| line.unwrap())
            .find(|line| line.contains(id))
            .unwrap_or_else(|| panic!("no {id} among what it read"))
    };
    until("event:a");
    first.shutdown_background();
    // It says so once, and waits.
    let away = err.next().unwrap().unwrap();
    assert!(away.starts_with("AWAY\t"), "{away}");

    asked.lock().unwrap().clear();
    let (second, _) = gateway(address, asked.clone(), ("after=c1", "event:b", "c2"));
    until("event:b");
    assert!(err.next().unwrap().unwrap().starts_with("BACK\t"));
    drop(child);
    let asked = asked.lock().unwrap().clone();
    assert!(
        asked[0].contains("after=c1") && !asked[0].contains("since="),
        "it goes on from where it stood: {asked:?}"
    );
    second.shutdown_background();
}

#[test]
fn a_refusal_ends_the_following() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new().fallback(any(|| async { axum::http::StatusCode::FORBIDDEN }));
    runtime.spawn(async move { axum::serve(listener, app).await.unwrap() });
    let output = Command::new(env!("CARGO_BIN_EXE_ai6ctl"))
        .args(["--server", &format!("http://{address}")])
        .args(["events", "--operation", "G", "--follow"])
        .env("UNEX_ACCESS_TOKEN", "fixture")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("403"));
}
