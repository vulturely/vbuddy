pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let hub = super::configuration::hub()?;
    match std::env::args().nth(1).as_deref() {
        Some("init") => {
            let (family, device, credential) = hub.initialize().await?;
            println!(
                "{}",
                serde_json::json!({"family":family,"device":device,"credential":credential})
            );
        }
        #[cfg(feature = "remote-relay")]
        Some("pair-relay") => println!("{}", hub.relay_code().await?),
        Some("pair-phone") => println!("{}", hub.phone_code().await?),
        Some("list-phones") => {
            let phones = hub
                .phones()
                .await?
                .into_iter()
                .map(|phone| {
                    serde_json::json!({
                        "id": phone.id,
                        "paired_at": phone.paired,
                        "last_seen_at": phone.seen,
                        "expires_at": phone.expires,
                    })
                })
                .collect::<Vec<_>>();
            println!("{}", serde_json::Value::Array(phones));
        }
        Some("revoke-phone") => {
            hub.revoke_phone(
                std::env::args()
                    .nth(2)
                    .ok_or("Phone ID required")?
                    .parse()?,
            )
            .await?;
        }
        Some("revoke-phones") => hub.revoke_phones().await?,
        Some("enroll") => {
            use std::io::Read;
            let device = std::env::args()
                .nth(2)
                .ok_or("Device ID required")?
                .parse()?;
            let mut body = String::new();
            std::io::stdin().take(65537).read_to_string(&mut body)?;
            if body.len() > 65536 {
                return Err("Enrollment too large".into());
            }
            let samples = serde_json::from_str(&body)?;
            let id = hub.enroll(device, samples).await?;
            println!("Enrolled speaker {id}");
        }
        Some("serve") => super::run::serve(hub).await?,
        _ => {
            return Err(
                "Use init, pair-phone, list-phones, revoke-phone, revoke-phones or serve".into(),
            )
        }
    }
    Ok(())
}
