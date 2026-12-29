//! Reads what is left of a request body that the handler did not read.
//!
//! Many requests are answered without reading their body, such as `markAllRead`
//! or anything refused with 401 or 403. Closing a connection while body bytes
//! are unread or still arriving resets it, at least on Windows, and the client
//! then loses the response.
use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::header;
use axum::middleware::Next;
use axum::response::Response;
use futures_util::StreamExt as _;
use http_body::{Body as HttpBody, Frame, SizeHint};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

/// Beyond these the connection is closed as before, so that a refused request
/// cannot keep the server reading.
const MAX_DRAINED: usize = 2 * 1024 * 1024;
const MAX_DRAIN_TIME: Duration = Duration::from_secs(10);

pub async fn drain_body_middleware(req: Request, next: Next) -> Response {
    // With `Expect`, the client holds the body back until asked for it, and
    // reading it would ask.
    if req.headers().contains_key(header::EXPECT) || req.body().is_end_stream() {
        return next.run(req).await;
    }
    next.run(req.map(|body| Body::new(DrainOnDrop { body: Some(body), finished: false }))).await
}

struct DrainOnDrop {
    /// Only `None` once dropped.
    body: Option<Body>,
    finished: bool,
}

impl HttpBody for DrainOnDrop {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let Some(body) = self.body.as_mut() else { return Poll::Ready(None) };
        let frame = Pin::new(body).poll_frame(cx);
        if matches!(frame, Poll::Ready(None | Some(Err(_)))) {
            self.finished = true;
        }
        frame
    }

    fn is_end_stream(&self) -> bool {
        self.body.as_ref().is_none_or(|body| body.is_end_stream())
    }

    fn size_hint(&self) -> SizeHint {
        self.body.as_ref().map_or_else(SizeHint::default, |body| body.size_hint())
    }
}

impl Drop for DrainOnDrop {
    fn drop(&mut self) {
        let Some(body) = self.body.take() else { return };
        if self.finished || body.is_end_stream() {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        runtime.spawn(tokio::time::timeout(MAX_DRAIN_TIME, async move {
            let mut data = body.into_data_stream();
            let mut drained = 0;
            while let Some(Ok(chunk)) = data.next().await {
                drained += chunk.len();
                if drained > MAX_DRAINED {
                    break;
                }
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::post;
    use axum::Router;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    /// Sends the body after the headers, as many clients do, to a handler that
    /// does not read it, and returns what the client gets back.
    async fn answer_without_reading(length: usize) -> String {
        let app = Router::new()
            .route("/", post(|| async { "done" }))
            .layer(axum::middleware::from_fn(drain_body_middleware));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
        let head = format!("POST / HTTP/1.1\r\nHost: test\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
        client.write_all(head.as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        client.write_all(&vec![b'x'; length]).await.expect("the body is accepted");
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut response = String::new();
        client.read_to_string(&mut response).await.expect("the connection is not reset");
        response
    }

    #[tokio::test]
    async fn an_unread_body_does_not_reset_the_connection() {
        for length in [2, 512 * 1024] {
            let response = answer_without_reading(length).await;
            assert!(response.starts_with("HTTP/1.1 200"), "{length}: {response}");
            assert!(response.ends_with("done"), "{length}: {response}");
        }
    }
}
