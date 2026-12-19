//! The on-device AI's adapter: an OpenAI-compatible chat completion server (llama.cpp's
//! `llama-server`) on this device's loopback interface, never another host.
use crate::application::ports::local_ai::{LocalAi, LocalPrompt};
use crate::domain::Error;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;

/// The largest reply read from the local server.
const MAX_REPLY_BYTES: usize = 64_000;

pub struct LocalHttpAi {
    base: reqwest::Url,
    client: reqwest::Client,
}

impl LocalHttpAi {
    /// `http://127.0.0.1:<port>` (or `[::1]`): plain HTTP on loopback only, with an
    /// explicit port and nothing else in the address.
    pub fn new(address: &str) -> Result<Self, Error> {
        let base = reqwest::Url::parse(address).map_err(|_| Error::Provider)?;
        let loopback = base
            .host_str()
            .map(|host| host.trim_start_matches('[').trim_end_matches(']'))
            .and_then(|host| host.parse::<std::net::IpAddr>().ok())
            .is_some_and(|ip| ip.is_loopback());
        if base.scheme() != "http"
            || !loopback
            || base.port().is_none()
            || !base.username().is_empty()
            || base.password().is_some()
            || base.path() != "/"
            || base.query().is_some()
            || base.fragment().is_some()
        {
            return Err(Error::Provider);
        }
        // No proxy or redirects. The hub's time budget bounds an answer (a story's is the
        // longest, `STORY_TIME_BUDGET`); this is a backstop beyond it.
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(180))
            .build()
            .map_err(|_| Error::Provider)?;
        Ok(Self { base, client })
    }
    fn url(&self, path: &str) -> Result<reqwest::Url, Error> {
        self.base.join(path).map_err(|_| Error::Provider)
    }
}

/// No tools: the instructions, the conversation's earlier exchanges and the question.
fn body(prompt: &LocalPrompt<'_>) -> Value {
    let mut messages = vec![json!({"role": "system", "content": prompt.system})];
    messages.extend(super::http::messages(prompt.history, prompt.question));
    let mut body = json!({
        "model": "fambuddy-local",
        "stream": false,
        "max_tokens": prompt.max_tokens,
        "temperature": 0.3,
        "messages": messages
    });
    // llama-server holds a structured reply to the schema with a grammar.
    if let Some(schema) = prompt.format {
        body["response_format"] = json!({"type": "json_object", "schema": schema});
    }
    body
}

#[async_trait]
impl LocalAi for LocalHttpAi {
    async fn reply(&self, prompt: LocalPrompt<'_>) -> Result<String, Error> {
        let mut response = self
            .client
            .post(self.url("v1/chat/completions")?)
            .json(&body(&prompt))
            .send()
            .await
            .map_err(|_| Error::Provider)?;
        if !response.status().is_success() {
            return Err(Error::Provider);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Error::Provider)? {
            if bytes.len() + chunk.len() > MAX_REPLY_BYTES {
                return Err(Error::Provider);
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| Error::Provider)?;
        super::http::compatible_answer(&value)
    }
    async fn healthy(&self) -> bool {
        let Ok(url) = self.url("health") else {
            return false;
        };
        matches!(
            self.client
                .get(url)
                .timeout(Duration::from_secs(3))
                .send()
                .await,
            Ok(response) if response.status().is_success()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A one-request HTTP server on loopback that answers with `status` and `body`, and
    /// hands back the request it received.
    async fn serve(
        status: &'static str,
        body: String,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 4096];
            loop {
                let read = stream.read(&mut buffer).await.unwrap();
                request.extend_from_slice(&buffer[..read]);
                let text = String::from_utf8_lossy(&request);
                if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                    let length = head
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|value| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if rest.len() >= length {
                        break;
                    }
                }
                if read == 0 {
                    break;
                }
            }
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
            String::from_utf8(request).unwrap()
        });
        (address, task)
    }

    fn prompt() -> LocalPrompt<'static> {
        LocalPrompt {
            system: "Be kind.",
            question: "Why is the sky blue?",
            history: &[],
            max_tokens: 200,
            format: None,
        }
    }

    #[test]
    fn only_loopback_http_with_a_port_is_accepted() {
        for address in ["http://127.0.0.1:8095", "http://[::1]:8095/"] {
            assert!(LocalHttpAi::new(address).is_ok(), "{address}");
        }
        for address in [
            "https://127.0.0.1:8095",
            "http://127.0.0.1",
            "http://10.0.0.2:8095",
            "http://localhost:8095",
            "http://example.com:8095",
            "http://user@127.0.0.1:8095",
            "http://127.0.0.1:8095/v1",
            "http://127.0.0.1:8095/?x=1",
            "not a url",
        ] {
            assert!(LocalHttpAi::new(address).is_err(), "{address}");
        }
    }

    #[tokio::test]
    async fn asks_one_question_with_the_instructions_and_reads_the_answer() {
        let (address, request) = serve(
            "200 OK",
            json!({"choices":[{"finish_reason":"stop","message":{"content":"Sunlight scatters."}}]})
                .to_string(),
        )
        .await;
        let ai = LocalHttpAi::new(&address).unwrap();
        assert_eq!(ai.reply(prompt()).await.unwrap(), "Sunlight scatters.");
        let request = request.await.unwrap();
        assert!(request.starts_with("POST /v1/chat/completions HTTP/1.1"));
        let body: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(body["max_tokens"], 200);
        assert_eq!(body["stream"], false);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][0]["content"], "Be kind.");
        assert_eq!(body["messages"][1]["content"], "Why is the sky blue?");
        assert!(body.get("response_format").is_none());
        let schema = json!({"type": "object"});
        assert_eq!(
            super::body(&LocalPrompt {
                format: Some(&schema),
                ..prompt()
            })["response_format"],
            json!({"type": "json_object", "schema": {"type": "object"}})
        );
    }

    #[test]
    fn the_conversation_follows_the_instructions_and_precedes_the_question() {
        let history = [crate::domain::conversation::Exchange {
            question: "What is a rainbow?".into(),
            answer: "Light split into colours.".into(),
        }];
        let body = super::body(&LocalPrompt {
            history: &history,
            ..prompt()
        });
        let roles: Vec<_> = body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["role"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(roles, ["system", "user", "assistant", "user"]);
        assert_eq!(body["messages"][2]["content"], "Light split into colours.");
        assert_eq!(body["messages"][3]["content"], "Why is the sky blue?");
    }

    #[tokio::test]
    async fn cut_off_failed_or_missing_answers_are_errors() {
        let (address, _request) = serve(
            "200 OK",
            json!({"choices":[{"finish_reason":"length","message":{"content":"The sky"}}]})
                .to_string(),
        )
        .await;
        assert!(LocalHttpAi::new(&address)
            .unwrap()
            .reply(prompt())
            .await
            .is_err());
        let (address, _request) = serve("503 Service Unavailable", "{}".into()).await;
        assert!(LocalHttpAi::new(&address)
            .unwrap()
            .reply(prompt())
            .await
            .is_err());
        let (address, _request) = serve("200 OK", "x".repeat(MAX_REPLY_BYTES + 1)).await;
        assert!(LocalHttpAi::new(&address)
            .unwrap()
            .reply(prompt())
            .await
            .is_err());
        // Nothing listens on the port any more.
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        let ai = LocalHttpAi::new(&address).unwrap();
        assert!(ai.reply(prompt()).await.is_err());
        assert!(!ai.healthy().await);
    }

    #[tokio::test]
    async fn health_follows_the_server() {
        let (address, request) = serve("200 OK", json!({"status":"ok"}).to_string()).await;
        assert!(LocalHttpAi::new(&address).unwrap().healthy().await);
        assert!(request.await.unwrap().starts_with("GET /health HTTP/1.1"));
        let (address, _request) = serve("503 Service Unavailable", "{}".into()).await;
        assert!(!LocalHttpAi::new(&address).unwrap().healthy().await);
    }
}
