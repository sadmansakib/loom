//! Request builders, SSE bodies, and event assertions shared by every
//! provider module.

use futures::StreamExt;
use loom_kernel::model::{
    Message, ModelError, ModelEvent, ModelRequest, ModelResponse, ModelStream,
};
use serde_json::Value;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub type Events = [Result<ModelEvent, ModelError>];

/// A minimal user request for `model`.
pub fn request(model: &str) -> ModelRequest {
    ModelRequest::new(model, vec![Message::User { text: "hi".into() }])
}

pub fn data_event(payload: &Value) -> String {
    payload.to_string()
}

/// Joins events into an SSE body, one `data:` frame each.
pub fn sse(events: &[String]) -> String {
    let mut body = String::new();
    for event in events {
        body.push_str("data: ");
        body.push_str(event);
        body.push_str("\n\n");
    }
    body
}

/// The terminator as an event, for use inside [`sse`].
pub fn done_event() -> String {
    "[DONE]".into()
}

/// The terminator as a finished frame, for appending to an [`sse`] body.
pub fn done_frame() -> String {
    "data: [DONE]\n\n".into()
}

pub async fn mount_sse(server: &MockServer, body: String) {
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(
            // set_body_raw, not insert_header + set_body_string: the
            // latter's text/plain would override the header, which the
            // content-type gate rejects.
            ResponseTemplate::new(200).set_body_raw(body.into_bytes(), "text/event-stream"),
        )
        .mount(server)
        .await;
}

pub async fn collect(stream: ModelStream<'_>) -> Vec<Result<ModelEvent, ModelError>> {
    stream.collect().await
}

pub fn expect_completed(events: &Events) -> ModelResponse {
    match events.last() {
        Some(Ok(ModelEvent::Completed(response))) => response.clone(),
        other => panic!("expected a completed response, got {other:?}"),
    }
}

pub fn expect_error(events: &Events) -> &ModelError {
    match events.last() {
        Some(Err(error)) => error,
        other => panic!("expected an error, got {other:?}"),
    }
}

pub fn joined_text(events: &Events) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            Ok(ModelEvent::TextDelta(delta)) => Some(delta.as_str()),
            _ => None,
        })
        .collect()
}
