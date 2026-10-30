pub mod network;
pub fn run(args: Vec<String>) -> crate::Result<()> {
    if args.is_empty() || matches!(args[0].as_str(), "--help" | "help") {
        println!("Buddy native device: agent, capture, enroll, display, synthesize, provision, upgrade, update, screen, verify-installed, voice-model, install-models, install-system, firewall, indicator, benchmark-voice, benchmark-recognition");
        return Ok(());
    }
    #[cfg(all(feature = "linux", target_os = "linux"))]
    {
        linux::run(args)
    }
    #[cfg(not(all(feature = "linux", target_os = "linux")))]
    {
        Err("This native host command requires the linux feature on Linux. Android/iOS hosts supply native platform adapters.".into())
    }
}

#[cfg(all(feature = "linux", target_os = "linux"))]
mod linux;
