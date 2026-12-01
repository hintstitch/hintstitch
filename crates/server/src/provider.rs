//! Translation between visitor turns and the configured inference endpoint.
use anyhow::{Context, Result, bail, ensure};
use reqwest::{Client, RequestBuilder, Url};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Chat,
    Anthropic,
    Vertex,
}

pub struct Provider {
    protocol: Protocol,
    url: Url,
    model: Option<String>,
    key: Option<String>,
}

impl Provider {
    pub fn parse(raw: &str, key: Option<String>) -> Result<Self> {
        let mut url = Url::parse(raw).context("invalid HINTSTITCH_AI_URL")?;
        ensure!(
            matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none(),
            "HINTSTITCH_AI_URL must be an HTTP(S) endpoint without credentials or fragment"
        );
        let path = url.path();
        let vertex_model = path
            .rsplit_once("/publishers/google/models/")
            .and_then(|(_, model_method)| model_method.split_once(':'))
            .is_some_and(|(model, method)| {
                !model.is_empty()
                    && !model.contains('/')
                    && matches!(method, "generateContent" | "streamGenerateContent")
            });
        let protocol = if path.ends_with("/chat/completions") {
            Protocol::Chat
        } else if path.ends_with("/v1/messages") {
            Protocol::Anthropic
        } else if vertex_model {
            Protocol::Vertex
        } else {
            bail!(
                "unsupported HINTSTITCH_AI_URL path: expected /chat/completions, /v1/messages or a Vertex Gemini generateContent endpoint"
            );
        };
        let mut model = None;
        let mut query = Vec::new();
        for (name, value) in url.query_pairs() {
            if name == "model" {
                ensure!(
                    model.is_none() && !value.trim().is_empty(),
                    "HINTSTITCH_AI_URL requires a single nonempty model parameter"
                );
                model = Some(value.into_owned());
            } else if protocol != Protocol::Vertex || name != "alt" {
                query.push((name.into_owned(), value.into_owned()));
            }
        }
        url.set_query(None);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        ensure!(
            model.is_some() == (protocol != Protocol::Vertex),
            "set model in the HINTSTITCH_AI_URL query for chat endpoints and in the path for Vertex"
        );
        let key = key.filter(|s| !s.is_empty());
        if protocol == Protocol::Vertex && key.is_none() {
            let host = url.host_str().unwrap();
            ensure!(
                url.scheme() == "https"
                    && (host == "aiplatform.googleapis.com"
                        || host.ends_with("-aiplatform.googleapis.com")),
                "Vertex service account authentication requires a Google Vertex HTTPS endpoint"
            );
        }
        if matches!(url.host_str(), Some("api.openai.com" | "api.anthropic.com")) {
            ensure!(
                key.is_some(),
                "HINTSTITCH_AI_KEY is required for the configured endpoint"
            );
        }
        Ok(Self {
            protocol,
            url,
            model,
            key,
        })
    }

    pub async fn request(
        &self,
        client: &Client,
        system: &str,
        turns: &[(&str, &str)],
        png: Option<&str>,
        stream: bool,
    ) -> Result<RequestBuilder> {
        let (request, payload) = self.prepare(client, system, turns, png, stream).await?;
        Ok(request.json(&payload))
    }

    pub(crate) async fn prepare(
        &self,
        client: &Client,
        system: &str,
        turns: &[(&str, &str)],
        png: Option<&str>,
        stream: bool,
    ) -> Result<(RequestBuilder, Value)> {
        let mut url = self.url.clone();
        if self.protocol == Protocol::Vertex {
            let method = if stream {
                "streamGenerateContent"
            } else {
                "generateContent"
            };
            let path = format!("{}:{method}", url.path().rsplit_once(':').unwrap().0);
            url.set_path(&path);
            if stream {
                url.query_pairs_mut().append_pair("alt", "sse");
            }
        }
        let mut request = client.post(url).timeout(Duration::from_secs(240));
        let mut messages = Vec::new();
        if self.protocol == Protocol::Chat {
            messages.push(json!({"role":"system","content":system}));
        }
        for (i, &(role, text)) in turns.iter().enumerate() {
            let image = png.filter(|_| i == 0);
            messages.push(match self.protocol {
                Protocol::Chat => match image {
                    Some(data) => json!({"role":role,"content":[{"type":"text","text":text},{"type":"image_url","image_url":{"url":format!("data:image/png;base64,{data}")}}]}),
                    None => json!({"role":role,"content":text}),
                },
                Protocol::Anthropic => match image {
                    Some(data) => json!({"role":role,"content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":data}},{"type":"text","text":text}]}),
                    None => json!({"role":role,"content":text}),
                },
                Protocol::Vertex => {
                    let mut parts = vec![json!({"text":text})];
                    if let Some(data) = image { parts.push(json!({"inlineData":{"mimeType":"image/png","data":data}})); }
                    json!({"role":if role=="assistant" {"model"} else {"user"},"parts":parts})
                }
            });
        }
        let payload = match self.protocol {
            Protocol::Chat => {
                if let Some(key) = &self.key {
                    request = request.bearer_auth(key);
                }
                json!({"model":self.model,"messages":messages,"stream":stream})
            }
            Protocol::Anthropic => {
                if let Some(key) = &self.key {
                    request = request.header("x-api-key", key);
                }
                request = request.header("anthropic-version", "2023-06-01");
                json!({"model":self.model,"system":system,"messages":messages,"stream":stream,"max_tokens":512})
            }
            Protocol::Vertex => {
                if let Some(key) = &self.key {
                    request = request.header("x-goog-api-key", key);
                } else {
                    // Cloud Run's metadata service returns a current token on each turn.
                    let token: Value = client.get("http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token")
                        .header("Metadata-Flavor","Google").timeout(Duration::from_secs(5)).send().await?.error_for_status()?.json().await?;
                    request = request.bearer_auth(
                        token["access_token"]
                            .as_str()
                            .context("missing service account token")?,
                    );
                }
                json!({"systemInstruction":{"parts":[{"text":system}]},"contents":messages})
            }
        };
        Ok((request, payload))
    }

    pub fn protocol(&self) -> Protocol {
        self.protocol
    }
}

fn parts_text(parts: &Value) -> String {
    parts
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["thought"] != true && p["type"].as_str().is_none_or(|t| t == "text"))
        .filter_map(|p| p["text"].as_str())
        .collect()
}

impl Protocol {
    pub fn answer(self, body: &Value) -> Result<String> {
        ensure!(body.get("error").is_none(), "provider error");
        Ok(match self {
            Self::Chat => body["choices"][0]["message"]["content"]
                .as_str()
                .context("missing content")?
                .to_owned(),
            Self::Anthropic => parts_text(&body["content"]),
            Self::Vertex => parts_text(&body["candidates"][0]["content"]["parts"]),
        })
    }

    pub fn event(self, data: &str) -> Result<(String, bool)> {
        if self == Self::Chat && data == "[DONE]" {
            return Ok((String::new(), true));
        }
        let v: Value = serde_json::from_str(data)?;
        ensure!(
            v.get("error").is_none() && v["type"] != "error",
            "provider stream error"
        );
        Ok(match self {
            Self::Chat => (
                v["choices"][0]["delta"]["content"]
                    .as_str()
                    .unwrap_or_default()
                    .into(),
                false,
            ),
            Self::Anthropic => (
                v["delta"]["text"].as_str().unwrap_or_default().into(),
                v["type"] == "message_stop",
            ),
            Self::Vertex => (
                self.answer(&v)?,
                v["candidates"][0]["finishReason"].is_string(),
            ),
        })
    }
}
