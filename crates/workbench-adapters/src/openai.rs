use async_trait::async_trait;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use tokio::sync::mpsc;
use workbench_core::util::{redact, remote_failure, transport_failure};
use workbench_core::{
    ChatDelta, ChatMessage, ChatModel, ChatRole, ChatToolCall, ChatTurn, Error, ModelConfig,
    Result, ToolDefinition,
};

/// OpenAI-compatible streaming chat completions. Works with OpenAI, vLLM,
/// Ollama's compatibility endpoint, and hosted gateways.
pub struct OpenAiChatModel {
    client: reqwest::Client,
    base_url: String,
    model: String,
    api_key: String,
}

impl OpenAiChatModel {
    pub fn new(config: &ModelConfig) -> Result<Self> {
        crate::crypto::install_provider();
        let client = reqwest::Client::builder()
            .timeout(config.timeout())
            .build()
            .map_err(|err| Error::Chat(format!("failed to build the model client: {err}")))?;
        Ok(Self {
            client,
            base_url: config.base_url().to_string(),
            model: config.model().to_string(),
            api_key: config.api_key().to_string(),
        })
    }
}

#[async_trait]
impl ChatModel for OpenAiChatModel {
    fn name(&self) -> &'static str {
        "openai-compatible"
    }

    async fn chat(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolDefinition>,
        deltas: mpsc::Sender<ChatDelta>,
    ) -> Result<ChatTurn> {
        let mut body = json!({
            "model": self.model,
            "messages": request_messages(&messages),
            "stream": true,
        });
        if !tools.is_empty() {
            body["tools"] = json!(tools
                .iter()
                .map(|tool| json!({
                    "type": "function",
                    "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": tool.input_schema,
                    }
                }))
                .collect::<Vec<_>>());
            body["tool_choice"] = json!("auto");
        }

        let response = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            .bearer_auth(&self.api_key)
            .json(&body)
            .send()
            .await
            .map_err(|err| {
                tracing::warn!(
                    error = %redact(&self.api_key, &err.to_string()),
                    "model request could not be sent"
                );
                Error::Chat(transport_failure("model", "chat request"))
            })?;

        let status = response.status();
        if !status.is_success() {
            let detail = response.text().await.unwrap_or_default();
            tracing::warn!(
                %status,
                body = %redact(&self.api_key, &truncate(&detail, 400)),
                "model rejected the request"
            );
            return Err(Error::Chat(remote_failure(
                "model",
                "chat request",
                &status.to_string(),
            )));
        }

        let mut stream = response.bytes_stream();
        let mut buffer: Vec<u8> = Vec::new();
        let mut text = String::new();
        let mut reasoning = String::new();
        let mut calls: BTreeMap<usize, PartialCall> = BTreeMap::new();

        'stream: while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|err| {
                tracing::warn!(
                    error = %redact(&self.api_key, &err.to_string()),
                    "model stream could not be read"
                );
                Error::Chat(transport_failure("model", "chat stream"))
            })?;
            buffer.extend_from_slice(&chunk);

            while let Some(position) = buffer.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = buffer.drain(..=position).collect();
                let line = String::from_utf8_lossy(&line);
                let line = line.trim_end_matches(['\r', '\n']);
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let data = data.trim();
                if data.is_empty() {
                    continue;
                }
                if data == "[DONE]" {
                    break 'stream;
                }

                let value: Value = serde_json::from_str(data)
                    .map_err(|err| Error::Chat(format!("invalid model event: {err}")))?;
                if let Some(error) = value.get("error") {
                    tracing::warn!(
                        error = %redact(&self.api_key, &truncate(&error.to_string(), 400)),
                        "model stream reported an error"
                    );
                    return Err(Error::Chat(remote_failure(
                        "model",
                        "chat stream",
                        "an error event",
                    )));
                }
                let Some(delta) = value
                    .get("choices")
                    .and_then(|choices| choices.get(0))
                    .and_then(|choice| choice.get("delta"))
                else {
                    continue;
                };

                let reasoning_delta = delta
                    .get("reasoning_content")
                    .or_else(|| delta.get("reasoning"))
                    .and_then(Value::as_str);
                if let Some(content) = reasoning_delta {
                    if !content.is_empty() {
                        reasoning.push_str(content);
                        if deltas
                            .send(ChatDelta::Reasoning(content.to_string()))
                            .await
                            .is_err()
                        {
                            return Ok(ChatTurn {
                                text,
                                reasoning,
                                tool_calls: Vec::new(),
                            });
                        }
                    }
                }

                if let Some(content) = delta.get("content").and_then(Value::as_str) {
                    if !content.is_empty() {
                        text.push_str(content);
                        if deltas
                            .send(ChatDelta::Text(content.to_string()))
                            .await
                            .is_err()
                        {
                            return Ok(ChatTurn {
                                text,
                                reasoning,
                                tool_calls: Vec::new(),
                            });
                        }
                    }
                }

                for (position, call) in delta
                    .get("tool_calls")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    let index = call
                        .get("index")
                        .and_then(Value::as_u64)
                        .map(|index| index as usize)
                        .unwrap_or(position);
                    let entry = calls.entry(index).or_default();
                    if let Some(id) = call.get("id").and_then(Value::as_str) {
                        entry.id = id.to_string();
                    }
                    if let Some(name) = call
                        .get("function")
                        .and_then(|function| function.get("name"))
                        .and_then(Value::as_str)
                    {
                        entry.name.push_str(name);
                    }
                    if let Some(arguments) = call
                        .get("function")
                        .and_then(|function| function.get("arguments"))
                        .and_then(Value::as_str)
                    {
                        entry.arguments.push_str(arguments);
                    }
                }
            }
        }

        let tool_calls = calls
            .into_iter()
            .filter_map(|(index, call)| {
                if call.name.is_empty() {
                    return None;
                }
                let id = if call.id.is_empty() {
                    format!("call_{index}")
                } else {
                    call.id
                };
                let arguments = serde_json::from_str(&call.arguments).unwrap_or_else(|_| json!({}));
                Some(ChatToolCall {
                    id,
                    name: call.name,
                    arguments,
                })
            })
            .collect();

        Ok(ChatTurn {
            text,
            reasoning,
            tool_calls,
        })
    }
}

#[derive(Default)]
struct PartialCall {
    id: String,
    name: String,
    arguments: String,
}

fn request_messages(messages: &[ChatMessage]) -> Vec<Value> {
    let mut out = Vec::new();
    for message in messages {
        match message.role {
            ChatRole::System | ChatRole::User => out.push(json!({
                "role": role_name(message.role),
                "content": message.text,
            })),
            ChatRole::Assistant => {
                let mut value = json!({
                    "role": "assistant",
                    "content": if message.text.is_empty() {
                        Value::Null
                    } else {
                        Value::String(message.text.clone())
                    },
                });
                if !message.tool_calls.is_empty() {
                    value["tool_calls"] = json!(message
                        .tool_calls
                        .iter()
                        .map(|call| json!({
                            "id": call.id,
                            "type": "function",
                            "function": {
                                "name": call.name,
                                "arguments": serde_json::to_string(&call.arguments)
                                    .unwrap_or_else(|_| "{}".to_string()),
                            }
                        }))
                        .collect::<Vec<_>>());
                }
                out.push(value);
            }
            ChatRole::Tool => {
                for result in &message.tool_results {
                    out.push(json!({
                        "role": "tool",
                        "tool_call_id": result.call_id,
                        "content": serde_json::to_string(&result.result)
                            .unwrap_or_else(|_| "{}".to_string()),
                    }));
                }
            }
        }
    }
    out
}

fn role_name(role: ChatRole) -> &'static str {
    match role {
        ChatRole::System => "system",
        ChatRole::User => "user",
        ChatRole::Assistant => "assistant",
        ChatRole::Tool => "tool",
    }
}

fn truncate(value: &str, max: usize) -> String {
    if value.len() <= max {
        return value.to_string();
    }
    let mut end = max;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &value[..end])
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{header, StatusCode};
    use axum::routing::post;
    use axum::Router;
    use std::time::Duration;

    async fn serve(body: String, status: StatusCode) -> String {
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move || {
                let body = body.clone();
                async move { (status, [(header::CONTENT_TYPE, "text/event-stream")], body) }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{address}/v1")
    }

    fn config(base_url: String) -> ModelConfig {
        ModelConfig::new(base_url, "test-model", "secret", Duration::from_secs(5))
    }

    #[tokio::test]
    async fn an_unreachable_model_names_the_call_and_never_the_url() {
        use crate::forgejo::tests::{assert_unreachable, refused_host};

        let (host, port) = refused_host().await;
        let model = OpenAiChatModel::new(&config(format!("{host}/v1"))).unwrap();
        let (tx, _rx) = mpsc::channel(16);
        let err = model.chat(Vec::new(), Vec::new(), tx).await.unwrap_err();
        assert!(matches!(err, Error::Chat(_)), "{err:?}");
        assert_unreachable(
            &err.to_string(),
            port,
            "model chat request could not be reached",
        );
    }

    #[tokio::test]
    async fn a_dropped_model_stream_names_the_call_and_never_the_url() {
        use crate::forgejo::tests::assert_self_authored;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 4096];
            let _ = socket.read(&mut request).await;
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n";
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(b"5\r\ndata:\r\n").await.unwrap();
            socket.flush().await.unwrap();
            // Close mid-body without the terminating chunk.
        });
        let model = OpenAiChatModel::new(&config(format!("http://{address}/v1"))).unwrap();
        let (tx, _rx) = mpsc::channel(16);
        let err = model.chat(Vec::new(), Vec::new(), tx).await.unwrap_err();
        assert!(matches!(err, Error::Chat(_)), "{err:?}");
        assert_self_authored(&err.to_string(), "model chat stream could not be reached");
        assert!(!err.to_string().contains("127.0.0.1"), "{err}");
        assert!(
            !err.to_string().contains(&address.port().to_string()),
            "{err}"
        );
    }

    #[tokio::test]
    async fn streams_text_and_assembles_tool_call_fragments() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Think\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"list_projects\",\"arguments\":\"{}\"}}]}}]}\n\n",
            "data: [DONE]\n\n",
        )
        .to_string();
        let base_url = serve(body, StatusCode::OK).await;
        let model = OpenAiChatModel::new(&config(base_url)).unwrap();

        let (tx, mut rx) = mpsc::channel(16);
        let turn = model.chat(Vec::new(), Vec::new(), tx).await.unwrap();

        let mut streamed = String::new();
        let mut streamed_reasoning = String::new();
        while let Some(delta) = rx.recv().await {
            match delta {
                ChatDelta::Text(text) => streamed.push_str(&text),
                ChatDelta::Reasoning(text) => streamed_reasoning.push_str(&text),
            }
        }
        assert_eq!(streamed, "Hello");
        assert_eq!(streamed_reasoning, "Think");
        assert_eq!(turn.text, "Hello");
        assert_eq!(turn.tool_calls.len(), 1);
        assert_eq!(turn.tool_calls[0].name, "list_projects");
        assert_eq!(turn.tool_calls[0].id, "call_1");
        assert_eq!(turn.tool_calls[0].arguments, json!({}));
    }

    #[tokio::test]
    async fn upstream_failure_is_a_chat_error() {
        let base_url = serve("nope".to_string(), StatusCode::INTERNAL_SERVER_ERROR).await;
        let model = OpenAiChatModel::new(&config(base_url)).unwrap();
        let (tx, _rx) = mpsc::channel(1);
        let err = model.chat(Vec::new(), Vec::new(), tx).await.unwrap_err();
        assert!(matches!(err, Error::Chat(_)));
        assert!(err.to_string().contains("500"), "{err}");
    }

    #[tokio::test]
    async fn upstream_rejection_carries_the_status_and_never_the_body() {
        use crate::forgejo::tests::{assert_self_authored, HOSTILE_BODY};

        let base_url = serve(HOSTILE_BODY.to_string(), StatusCode::UNPROCESSABLE_ENTITY).await;
        let model = OpenAiChatModel::new(&config(base_url)).unwrap();
        let (tx, _rx) = mpsc::channel(1);
        let err = model.chat(Vec::new(), Vec::new(), tx).await.unwrap_err();
        assert!(matches!(err, Error::Chat(_)), "{err:?}");
        assert_self_authored(
            &err.to_string(),
            "model chat request rejected with 422 Unprocessable Entity",
        );
    }

    #[tokio::test]
    async fn a_stream_error_event_never_reaches_the_error_text() {
        use crate::forgejo::tests::{assert_self_authored, HOSTILE_BODY};

        let body = format!("data: {{\"error\":{HOSTILE_BODY}}}\n\n");
        let base_url = serve(body, StatusCode::OK).await;
        let model = OpenAiChatModel::new(&config(base_url)).unwrap();
        let (tx, _rx) = mpsc::channel(1);
        let err = model.chat(Vec::new(), Vec::new(), tx).await.unwrap_err();
        assert!(matches!(err, Error::Chat(_)), "{err:?}");
        assert_self_authored(
            &err.to_string(),
            "model chat stream rejected with an error event",
        );
    }

    #[test]
    fn request_messages_map_tool_results() {
        let call = ChatToolCall {
            id: "call_1".into(),
            name: "list_projects".into(),
            arguments: json!({}),
        };
        let messages = vec![
            ChatMessage::system("rules"),
            ChatMessage::user("build"),
            ChatMessage::assistant("", vec![call.clone()]),
            ChatMessage::tool_results(vec![workbench_core::ChatToolResult {
                call_id: call.id,
                result: json!({"items": []}),
                is_error: false,
            }]),
        ];
        let mapped = request_messages(&messages);
        assert_eq!(mapped[0]["role"], "system");
        assert_eq!(
            mapped[2]["tool_calls"][0]["function"]["name"],
            "list_projects"
        );
        assert_eq!(mapped[3]["role"], "tool");
        assert_eq!(mapped[3]["tool_call_id"], "call_1");
        assert!(mapped[3]["content"].as_str().unwrap().contains("items"));
    }
}
