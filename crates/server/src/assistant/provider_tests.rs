use super::*;
use crate::provider::Provider;
use axum::{Router, http::Uri, routing::post};

#[tokio::test]
async fn multimodal_requests_and_responses_match_provider_contracts() {
    let service = Router::new().fallback(post(
            |uri: Uri, headers: HeaderMap, Json(body): Json<Value>| async move {
                let path = uri.path();
                let (answer, events, streaming) = if path.ends_with("/chat/completions") {
                    assert_eq!(uri.query(), Some("version=1"));
                    if path.starts_with("/openai") {
                        assert_eq!(headers["authorization"], "Bearer test-key");
                    } else {
                        assert!(!headers.contains_key("authorization"));
                    }
                    assert_eq!(body["model"], "feedback/test");
                    let turns = &body["messages"];
                    assert_eq!(turns[0]["content"], SYSTEM);
                    assert_eq!(turns[1]["content"][0]["text"], "Bericht");
                    assert_eq!(turns[1]["content"][1]["image_url"]["url"], "data:image/png;base64,cG5n");
                    assert_eq!(turns[2]["role"], "assistant");
                    assert_eq!(turns[3]["content"], "Antwort");
                    (json!({"choices":[{"message":{"content":"Danke"}}]}),
                     "data: {\"choices\":[{\"delta\":{\"content\":\"Danke\"}}]}\n\ndata: [DONE]\n\n", body["stream"] == true)
                } else if path == "/v1/messages" {
                    assert_eq!(uri.query(), Some("version=1"));
                    assert_eq!(headers["x-api-key"], "test-key");
                    assert_eq!(headers["anthropic-version"], "2023-06-01");
                    assert_eq!(body["model"], "feedback/test");
                    assert_eq!(body["system"], SYSTEM);
                    assert_eq!(body["messages"][0]["content"][0]["source"], json!({"type":"base64","media_type":"image/png","data":"cG5n"}));
                    assert_eq!(body["messages"][0]["content"][1]["text"], "Bericht");
                    assert_eq!(body["messages"][1]["role"], "assistant");
                    (json!({"content":[{"type":"text","text":"Danke"}]}),
                     "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Danke\"}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n", body["stream"] == true)
                } else {
                    let streaming = uri.query() == Some("alt=sse");
                    let method = if streaming { "streamGenerateContent" } else { "generateContent" };
                    assert_eq!(path, format!("/v1/projects/p/locations/global/publishers/google/models/feedback:{method}"));
                    assert_eq!(headers["x-goog-api-key"], "test-key");
                    assert_eq!(body["systemInstruction"]["parts"][0]["text"], SYSTEM);
                    assert_eq!(body["contents"][0]["parts"][0]["text"], "Bericht");
                    assert_eq!(body["contents"][0]["parts"][1]["inlineData"], json!({"mimeType":"image/png","data":"cG5n"}));
                    assert_eq!(body["contents"][1]["role"], "model");
                    (json!({"candidates":[{"content":{"parts":[{"text":"Danke"}]},"finishReason":"STOP"}]}),
                     "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Danke\"}]},\"finishReason\":\"STOP\"}]}\n\n", streaming)
                };
                if streaming { events.into_response() } else { Json(answer).into_response() }
            },
        ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    let client = reqwest::Client::new();
    let turns = [
        ("user", "Bericht"),
        ("assistant", "Frage"),
        ("user", "Antwort"),
    ];
    for path in [
        "/openai/v1/chat/completions?model=feedback%2Ftest&version=1",
        "/gateway/chat/completions?version=1&model=feedback%2Ftest",
        "/v1/messages?model=feedback%2Ftest&version=1",
        "/v1/projects/p/locations/global/publishers/google/models/feedback:generateContent",
    ] {
        let key = (!path.starts_with("/gateway")).then(|| "test-key".into());
        let provider = Provider::parse(&format!("{origin}{path}"), key).unwrap();
        for streaming in [false, true] {
            let response = provider
                .request(&client, SYSTEM, &turns, Some("cG5n"), streaming)
                .await
                .unwrap()
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
            let answer = if streaming {
                let (sender, _receiver) = mpsc::channel(8);
                read_stream(provider.protocol(), response, &sender)
                    .await
                    .ok()
                    .unwrap()
            } else {
                provider
                    .protocol()
                    .answer(&response.json().await.unwrap())
                    .unwrap()
            };
            assert_eq!(answer, "Danke");
        }
    }
    server.abort();
}

#[test]
fn rejects_invalid_endpoint_configuration() {
    for url in [
        "https://example.org/api/chat",
        "https://example.org/chat/completions",
        "https://example.org/v1/messages?model=",
        "https://example.org/v1/messages?model=a&model=b",
        "https://example.org/publishers/google/models/:generateContent",
        "https://api.openai.com/v1/chat/completions?model=feedback",
        "https://example.org/publishers/google/models/model:generateContent",
    ] {
        assert!(Provider::parse(url, None).is_err(), "{url}");
    }
}
