use crate::{
    application::{
        ports::runtime::{CaptureHost, MicrophoneInput, RecognizerInput, Speaker},
        services::{
            capture::{recognize, WakeSession},
            enrollment,
        },
    },
    domain::configuration::Configuration,
};
use serde_json::{json, Value};
use std::time::Duration;
fn allowed(settings: &Value) -> bool {
    settings["authenticated"] == true && settings["muted"] == false && settings["paused"] != true
}
pub fn run(
    config: &Configuration,
    recognizer: &mut impl RecognizerInput,
    host: &mut impl CaptureHost,
) -> crate::Result<()> {
    let mut wake = WakeSession::default();
    let mut microphone = None;
    let mut current = Value::Null;
    let mut refreshed = host.now() - Duration::from_secs(1);
    let mut utterance = host.now();
    // The parent's enrollment request this process last acted on: each is answered once.
    let mut enrolled: Option<String> = None;
    while host.running() {
        let step = (|| -> crate::Result<()> {
            if host.now().saturating_duration_since(refreshed) >= Duration::from_millis(250) {
                current = host.request(&json!({"action":"settings"}))?;
                refreshed = host.now();
            }
            if let Some(request) = enrollment::requested(&current, enrolled.as_deref()) {
                microphone = None;
                wake.reset();
                enrolled = Some(request.clone());
                enrollment::answer(host, recognizer, &request)?;
                refreshed = host.now() - Duration::from_secs(1);
                return Ok(());
            }
            if !allowed(&current) {
                microphone = None;
                recognizer.reset();
                if current["muted"] != false {
                    wake.reset();
                }
                host.wait(Duration::from_millis(50));
                return Ok(());
            }
            if microphone.is_none() {
                microphone = host.open_microphone()?;
                utterance = host.now();
                recognizer.reset();
            }
            let Some(mic) = microphone.as_mut() else {
                host.wait(Duration::from_millis(50));
                return Ok(());
            };
            let Some(pcm) = mic.read()? else {
                return Ok(());
            };
            if let Some(talk) = current["talk"].as_str() {
                use base64::Engine;
                host.request(
                &json!({"action":"talk","session":talk,"pcm":base64::engine::general_purpose::STANDARD.encode(pcm)}),
            )?;
                return Ok(());
            }
            if host.now().saturating_duration_since(utterance) > Duration::from_secs(15) {
                recognizer.reset();
                wake.reset();
                utterance = host.now();
                return Ok(());
            }
            let Some(result) = recognizer.accept(&pcm)? else {
                return Ok(());
            };
            utterance = host.now();
            let voices = host.request(&json!({"action":"voices"}))?;
            let speakers: Vec<Speaker> = serde_json::from_value(voices["voices"].clone())?;
            let Some(recognized) = recognize(&result, &speakers, config.speaker_similarity) else {
                wake.reset();
                return Ok(());
            };
            let Some(phrase) = current["wake_word"].as_str() else {
                wake.reset();
                return Ok(());
            };
            let Some(event) = wake.accept(recognized, phrase, host.now()) else {
                return Ok(());
            };
            if event.cue
                && (current["voice_feedback"] != false || current["display_enabled"] == true)
            {
                microphone = None;
                recognizer.reset();
                let response = host.request(&json!({"action":"wake","speaker":event.speaker}))?;
                recognizer.reset();
                let fresh = host.request(&json!({"action":"settings"}))?;
                if !allowed(&fresh)
                    || fresh["talk"].is_string()
                    || fresh["wake_word"] != current["wake_word"]
                    || (response["announced"] != true && response["listening"] != true)
                {
                    wake.reset();
                    return Ok(());
                }
                current = fresh;
                refreshed = host.now();
            }
            if event.question.is_empty() {
                wake.rearm(event.speaker, event.wake_word, host.now());
                return Ok(());
            }
            host.request(
            &json!({"action":"submit","speaker":event.speaker,"turn":uuid::Uuid::new_v4().to_string(),"session":uuid::Uuid::new_v4().to_string(),"text":event.question}),
        )?;
            Ok(())
        })();
        if step.is_err() {
            microphone = None;
            wake.reset();
            recognizer.reset();
            current = Value::Null;
            refreshed = host.now() - Duration::from_secs(1);
            host.wait(Duration::from_secs(1));
        }
    }
    Ok(())
}
