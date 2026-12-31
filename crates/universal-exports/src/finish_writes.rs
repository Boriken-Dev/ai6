//! A person's write is carried through though the connection that asked for it ends: what follows
//! the store (the audit record, the sealing of what was written) is not lost with the answer.

use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// Runs a write under `/v1/user/` on a task of its own; everything else ends with its connection.
pub(crate) async fn finish_writes(request: Request, next: Next) -> Response {
    let reads = matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if reads || !request.uri().path().starts_with("/v1/user/") {
        return next.run(request).await;
    }
    tokio::spawn(next.run(request))
        .await
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use axum::Router;
    use axum::routing::post;
    use tokio::io::AsyncWriteExt;
    use tokio::sync::Notify;

    use super::finish_writes;

    #[tokio::test]
    async fn a_write_goes_on_when_its_caller_has_left() {
        let (begun, may_end, ended) = (
            Arc::new(Notify::new()),
            Arc::new(Notify::new()),
            Arc::new(Notify::new()),
        );
        let (says, waits, tells) = (begun.clone(), may_end.clone(), ended.clone());
        let write = move || async move {
            says.notify_one();
            waits.notified().await;
            tells.notify_one();
        };
        let app = Router::new()
            .route("/v1/user/write", post(write))
            .layer(axum::middleware::from_fn(finish_writes));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        let mut caller = tokio::net::TcpStream::connect(address).await.unwrap();
        caller
            .write_all(b"POST /v1/user/write HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
        begun.notified().await;
        drop(caller);
        // Time for the server to see that the connection is gone.
        tokio::time::sleep(Duration::from_millis(200)).await;
        may_end.notify_one();
        tokio::time::timeout(Duration::from_secs(30), ended.notified())
            .await
            .expect("the write ends");
    }
}
