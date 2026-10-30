//! Separate robot process and parent protocol CLI, sharing generated v1 contracts.
use crate::{
    application::{Error, Event, ParentCommand, ParentResult, SimulatorService},
    storage::file_credentials::FileCredentialRepository,
};
use std::{path::Path, time::Duration};
use tokio::io::{AsyncBufReadExt, BufReader};

fn arg(args: &[String], n: usize) -> Result<&str, Error> {
    args.get(n)
        .map(String::as_str)
        .ok_or_else(|| "Missing argument; see docs/fambud-device.md".into())
}

fn render(event: Event) {
    match event {
        Event::Prompt(prompt) => println!("Prompt: {prompt}"),
        Event::Stopped => println!("Quiz stopped, completed or expired."),
        Event::GatewayUnavailable(code) => {
            eprintln!("Gateway unavailable or access denied ({code}); reconnecting in 5 seconds.")
        }
        Event::AcknowledgementUnavailable(code) => eprintln!("Acknowledgement unavailable: {code}"),
        Event::NoActivePrompt => println!("No active prompt. Waiting for gateway."),
        Event::Expired => println!("Command expired."),
        Event::Learning { event, result } => println!("Learning event {event}: {result}"),
        Event::Completed => println!("Quiz completed."),
        Event::AnswerUnavailable(code) => {
            eprintln!("Answer not confirmed ({code}); poll will recover the current position.")
        }
    }
}

fn parent_command(mode: &str, args: &[String]) -> Result<ParentCommand, Error> {
    Ok(match mode {
        "token" => ParentCommand::Token {
            profile: arg(args, 2)?.into(),
        },
        "list" => ParentCommand::List {
            profile: arg(args, 2)?.into(),
        },
        "issue" => ParentCommand::Issue {
            target: arg(args, 2)?.into(),
            practice: arg(args, 3)?.into(),
            version: arg(args, 4)?.parse()?,
        },
        "cancel" => ParentCommand::Cancel {
            command: arg(args, 2)?.into(),
        },
        "revoke" => ParentCommand::Revoke {
            device: arg(args, 2)?.into(),
        },
        _ => {
            return Err(
                "Use token/list/issue/cancel/revoke/pair/run; see docs/fambud-device.md".into(),
            )
        }
    })
}

pub async fn run() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().collect();
    let endpoint =
        std::env::var("VULTURE_ROBOT_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:50051".into());
    let mut service = SimulatorService::new(&endpoint, FileCredentialRepository)?;
    let mode = arg(&args, 1)?;
    if mode == "pair" {
        let token = std::env::var("VULTURE_ROBOT_PAIRING_TOKEN")?;
        let path = Path::new(arg(&args, 2)?);
        let display_name = args
            .get(3)
            .cloned()
            .unwrap_or_else(|| "FamBud simulator".into());
        let device = service.pair(token, path, display_name).await?;
        println!(
            "Paired {}. Credential saved privately to {}.",
            device,
            path.display()
        );
        return Ok(());
    }
    if mode != "run" {
        let token = std::env::var("VULTURE_PARENT_SESSION")?;
        match service
            .parent_command(&token, parent_command(mode, &args)?)
            .await?
        {
            ParentResult::Token { token, expires_at } => println!("{token}\nExpires: {expires_at}"),
            ParentResult::Devices(devices) => {
                for device in devices {
                    println!(
                        "{} {} connected={} battery={:?} firmware={} revoked={}",
                        device.id,
                        device.display_name,
                        device.connected,
                        device.battery_percent,
                        device.firmware,
                        device.revoked
                    );
                }
            }
            ParentResult::Issued {
                command,
                expires_at,
            } => println!("Command {command} queued; expires {expires_at}"),
            ParentResult::Done => {}
        }
        return Ok(());
    }
    let mut session = service.start(Path::new(arg(&args, 2)?))?;
    let mut input = BufReader::new(tokio::io::stdin()).lines();
    let mut ticks = tokio::time::interval(Duration::from_secs(5));
    println!("FamBud display quiz ready. Type answers; /quit exits. Parent cancellation is checked every 5 seconds.");
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = ticks.tick() => service.poll(&mut session, render).await?,
            line = input.next_line() => {
                let Some(answer) = line? else { break; };
                if answer == "/quit" { break; }
                service.answer(&mut session, answer, render).await?;
            }
        }
    }
    Ok(())
}
