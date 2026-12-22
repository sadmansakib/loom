//! Request builders shared by the live provider modules.

use futures::StreamExt;
use loom_kernel::model::{Message, ModelError, ModelEvent, ModelRequest, ModelStream};
use loom_kernel::tool::ToolSpec;
use serde_json::json;

pub async fn collect(stream: ModelStream<'_>) -> Vec<Result<ModelEvent, ModelError>> {
    stream.collect().await
}

pub fn plain_request(model: &str, prompt: &str) -> ModelRequest {
    let message = Message::User {
        text: prompt.into(),
    };
    ModelRequest {
        max_tokens: Some(512),
        ..ModelRequest::new(model, vec![message])
    }
}

pub fn list_files_tool() -> ToolSpec {
    ToolSpec {
        name: "list_files".into(),
        description: "List file names in the current directory.".into(),
        parameters: json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
    }
}
