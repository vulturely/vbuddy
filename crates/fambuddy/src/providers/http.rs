use crate::application::provider::{ApprovedQuestion, Provider};
use crate::domain::{ai_status::ProviderFailure, conversation::Exchange, AiConfig, Error};
use async_trait::async_trait;
use serde_json::{json, Value};

pub struct HttpProvider;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Protocol {
    OpenAi,
    Compatible,
    Claude,
    Gemini,
}

/// Vendor endpoints are fixed; OpenAI-compatible hosts need the device egress allowlist.
fn target(c: &AiConfig) -> Result<(Protocol, reqwest::Url), Error> {
    if c.model.is_empty()
        || c.model.len() > 100
        || !c
            .model
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._:/".contains(&b))
        || c.api_key.is_empty()
        || c.api_key.len() > 4096
    {
        return Err(Error::Provider);
    }
    // `fixed` vendor endpoints take no stored endpoint and need no egress allowlist entry.
    let (protocol, endpoint, fixed) = match c.provider.as_str() {
        "openai" => (
            Protocol::OpenAi,
            "https://api.openai.com/v1/chat/completions".to_owned(),
            true,
        ),
        "grok" => (
            Protocol::Compatible,
            "https://api.x.ai/v1/chat/completions".to_owned(),
            true,
        ),
        "claude" => (
            Protocol::Claude,
            "https://api.anthropic.com/v1/messages".to_owned(),
            true,
        ),
        // The model is a URL path segment here; refuse anything that could change the path.
        "gemini" if !c.model.contains(['/', ':']) && !c.model.contains("..") => (
            Protocol::Gemini,
            format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
                c.model
            ),
            true,
        ),
        "openai_compatible" => (Protocol::Compatible, c.endpoint.clone(), false),
        _ => return Err(Error::Provider),
    };
    let url = reqwest::Url::parse(&endpoint).map_err(|_| Error::Provider)?;
    if fixed {
        if !c.endpoint.is_empty() {
            return Err(Error::Provider);
        }
    } else {
        let allowed = std::env::var("FAMBUDDY_PROVIDER_HOSTS").unwrap_or_default();
        if !allowed
            .split(',')
            .map(str::trim)
            .any(|host| !host.is_empty() && Some(host) == url.host_str())
        {
            return Err(Error::Provider);
        }
    }
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port().is_some_and(|p| p != 443)
    {
        return Err(Error::Provider);
    }
    Ok((protocol, url))
}

pub fn destination(c: &AiConfig) -> Result<String, Error> {
    if c.answered_on_parent_device() {
        // No key, endpoint or model may be stored for parent-device AI.
        if !c.model.is_empty() || !c.endpoint.is_empty() || !c.api_key.is_empty() {
            return Err(Error::Provider);
        }
        return Ok("Family AI on a parent device".into());
    }
    let (_, url) = target(c)?;
    Ok(format!("{} | {}", url.as_str(), c.model))
}

/// The conversation so far, then the question, as alternating user and assistant
/// messages; the question is always the last user message.
pub(super) fn messages(history: &[Exchange], question: &str) -> Vec<Value> {
    history
        .iter()
        .flat_map(|exchange| {
            [
                json!({"role":"user","content":exchange.question}),
                json!({"role":"assistant","content":exchange.answer}),
            ]
        })
        .chain([json!({"role":"user","content":question})])
        .collect()
}

fn body(protocol: Protocol, model: &str, question: &str, history: &[Exchange]) -> Value {
    match protocol {
        Protocol::OpenAi => json!({
            "model":model,"store":false,"max_completion_tokens":1024,
            "messages":messages(history, question)
        }),
        Protocol::Compatible | Protocol::Claude => json!({
            "model":model,"max_tokens":1024,"messages":messages(history, question)
        }),
        // Gemini names the assistant "model" and nests text in parts.
        Protocol::Gemini => {
            let contents: Vec<Value> = history
                .iter()
                .flat_map(|exchange| {
                    [
                        json!({"role":"user","parts":[{"text":exchange.question}]}),
                        json!({"role":"model","parts":[{"text":exchange.answer}]}),
                    ]
                })
                .chain([json!({"role":"user","parts":[{"text":question}]})])
                .collect();
            json!({"contents":contents,"generationConfig":{"maxOutputTokens":1024}})
        }
    }
}

/// The answer in an OpenAI-compatible chat completion, as for a provider.
pub(super) fn compatible_answer(value: &Value) -> Result<String, Error> {
    answer_text(Protocol::Compatible, value)
}

fn answer_text(protocol: Protocol, value: &Value) -> Result<String, Error> {
    let text = match protocol {
        Protocol::OpenAi | Protocol::Compatible => {
            let message = &value["choices"][0]["message"];
            if message.get("tool_calls").is_some()
                || message.get("refusal").is_some_and(|v| !v.is_null())
                || value["choices"][0]["finish_reason"] != "stop"
            {
                return Err(Error::Provider);
            }
            message["content"].as_str().map(str::to_owned)
        }
        Protocol::Claude => {
            if value["stop_reason"] != "end_turn" {
                return Err(Error::Provider);
            }
            match value["content"].as_array().map(Vec::as_slice) {
                Some([block]) if block["type"] == "text" => {
                    block["text"].as_str().map(str::to_owned)
                }
                _ => return Err(Error::Provider),
            }
        }
        Protocol::Gemini => {
            if value.pointer("/promptFeedback/blockReason").is_some()
                || value["candidates"][0]["finishReason"] != "STOP"
            {
                return Err(Error::Provider);
            }
            let parts = value["candidates"][0]["content"]["parts"]
                .as_array()
                .ok_or(Error::Provider)?;
            Some(
                parts
                    .iter()
                    .filter(|part| part["thought"] != true)
                    .map(|part| part["text"].as_str().ok_or(Error::Provider))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(""),
            )
        }
    };
    let text = text.ok_or(Error::Provider)?;
    if text.trim().is_empty() || text.len() > 8000 {
        return Err(Error::Provider);
    }
    Ok(text)
}

#[async_trait]
impl Provider for HttpProvider {
    fn destination(&self, config: &AiConfig) -> Result<String, Error> {
        destination(config)
    }
    async fn answer(
        &self,
        config: AiConfig,
        question: ApprovedQuestion<'_>,
    ) -> Result<String, Error> {
        // Parent-device AI is answered by the approving parent app, never dispatched here.
        if config.answered_on_parent_device() {
            return Err(Error::Provider);
        }
        let (protocol, url) = target(&config)?;
        // No environment proxy, redirects, tools, attachments or retry; history is only
        // the speaker's approved conversation on this device.
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .map_err(|_| Error::Provider)?;
        let request = client.post(url).json(&body(
            protocol,
            &config.model,
            question.text,
            question.history,
        ));
        let request = match protocol {
            Protocol::OpenAi | Protocol::Compatible => request.bearer_auth(&config.api_key),
            Protocol::Claude => request
                .header("x-api-key", &config.api_key)
                .header("anthropic-version", "2023-06-01"),
            Protocol::Gemini => request.header("x-goog-api-key", &config.api_key),
        };
        let mut response = request.send().await.map_err(|error| {
            Error::ProviderFailed(if error.is_timeout() {
                ProviderFailure::Timeout
            } else {
                ProviderFailure::Unreachable
            })
        })?;
        if !response.status().is_success() {
            // Only the status is reported; the provider's response body is never shown.
            return Err(ProviderFailure::from_status(response.status().as_u16())
                .map_or(Error::Provider, Error::ProviderFailed));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Error::Provider)? {
            if bytes.len() + chunk.len() > 64_000 {
                return Err(Error::Provider);
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| Error::Provider)?;
        answer_text(protocol, &value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::PARENT_DEVICE;

    fn config(provider: &str, endpoint: &str) -> AiConfig {
        AiConfig {
            provider: provider.into(),
            model: "model-1".into(),
            endpoint: endpoint.into(),
            api_key: "sk-test".into(),
            ..AiConfig::default()
        }
    }

    #[test]
    fn vendor_endpoints_are_fixed_and_parent_device_holds_no_key() {
        assert!(destination(&config("openai", ""))
            .unwrap()
            .contains("api.openai.com"));
        assert!(destination(&config("claude", ""))
            .unwrap()
            .contains("api.anthropic.com"));
        assert!(destination(&config("grok", ""))
            .unwrap()
            .contains("api.x.ai"));
        assert!(destination(&config("gemini", ""))
            .unwrap()
            .contains("models/model-1:generateContent"));
        assert!(destination(&config("openai", "https://evil.example/v1")).is_err());
        assert!(destination(&config("vulture", "")).is_err());
        assert_eq!(
            destination(&AiConfig {
                provider: PARENT_DEVICE.into(),
                ..AiConfig::default()
            })
            .unwrap(),
            "Family AI on a parent device"
        );
        let mut keyed = config(PARENT_DEVICE, "");
        keyed.model.clear();
        assert!(
            destination(&keyed).is_err(),
            "parent-device AI must not store a key"
        );
        let mut bad_model = config("gemini", "");
        bad_model.model = "m/../x?key=1".into();
        assert!(destination(&bad_model).is_err());
        bad_model.model = "../../upload/v1beta/files".into();
        assert!(destination(&bad_model).is_err());
    }

    #[test]
    fn compatible_hosts_require_the_device_egress_allowlist() {
        // Without an allowlist entry, custom hosts are refused.
        assert!(destination(&config(
            "openai_compatible",
            "https://unlisted.example/v1/chat"
        ))
        .is_err());
        assert!(destination(&config("openai_compatible", "http://localhost:11434/v1")).is_err());
    }

    #[test]
    fn history_is_sent_as_alternating_turns_before_the_question() {
        let history = [
            Exchange {
                question: "What is a star?".into(),
                answer: "A ball of hot gas.".into(),
            },
            Exchange {
                question: "Is the sun one?".into(),
                answer: "Yes.".into(),
            },
        ];
        for protocol in [Protocol::OpenAi, Protocol::Compatible, Protocol::Claude] {
            let sent = body(protocol, "m", "How far is it?", &history);
            let roles: Vec<_> = sent["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["role"].as_str().unwrap().to_owned())
                .collect();
            assert_eq!(roles, ["user", "assistant", "user", "assistant", "user"]);
            assert_eq!(sent["messages"][0]["content"], "What is a star?");
            assert_eq!(sent["messages"][3]["content"], "Yes.");
            assert_eq!(sent["messages"][4]["content"], "How far is it?");
        }
        let gemini = body(Protocol::Gemini, "m", "How far is it?", &history);
        let contents = gemini["contents"].as_array().unwrap();
        assert_eq!(contents.len(), 5);
        assert_eq!(contents[1]["role"], "model");
        assert_eq!(contents[1]["parts"][0]["text"], "A ball of hot gas.");
        assert_eq!(contents[4]["role"], "user");
        assert_eq!(contents[4]["parts"][0]["text"], "How far is it?");
    }

    #[test]
    fn bodies_and_answers_follow_each_provider_protocol() {
        assert_eq!(body(Protocol::OpenAi, "m", "q", &[])["store"], false);
        assert_eq!(
            body(Protocol::Claude, "m", "q", &[])["messages"][0]["content"],
            "q"
        );
        assert_eq!(
            body(Protocol::Gemini, "m", "q", &[])["contents"][0]["parts"][0]["text"],
            "q"
        );
        let openai = json!({"choices":[{"finish_reason":"stop","message":{"content":"Hi"}}]});
        assert_eq!(answer_text(Protocol::OpenAi, &openai).unwrap(), "Hi");
        let tool = json!({"choices":[{"finish_reason":"stop","message":{"content":"Hi","tool_calls":[]}}]});
        assert!(answer_text(Protocol::OpenAi, &tool).is_err());
        let claude = json!({"stop_reason":"end_turn","content":[{"type":"text","text":"Hi"}]});
        assert_eq!(answer_text(Protocol::Claude, &claude).unwrap(), "Hi");
        assert!(answer_text(Protocol::Claude, &json!({"stop_reason":"refusal"})).is_err());
        let gemini = json!({"candidates":[{"finishReason":"STOP","content":{"parts":[{"text":"H"},{"text":"i"}]}}]});
        assert_eq!(answer_text(Protocol::Gemini, &gemini).unwrap(), "Hi");
        assert!(answer_text(
            Protocol::Gemini,
            &json!({"promptFeedback":{"blockReason":"SAFETY"}})
        )
        .is_err());
        let long =
            json!({"choices":[{"finish_reason":"stop","message":{"content":"x".repeat(8001)}}]});
        assert!(answer_text(Protocol::Compatible, &long).is_err());
    }
}
