//! The offline text reader for reading a page held up to the camera (docs/local-ai.md,
//! "Reading with the camera"): Debian's Tesseract with English data, installed from the
//! system's signed package archive only where the hardware plan has a camera, then
//! checked to run and to have its English data.
use crate::{
    application::ports::deployment::DeploymentHost, domain::deployment::CommandSpec, Result,
};

/// The reader and its English data.
pub const PACKAGES: [&str; 2] = ["tesseract-ocr", "tesseract-ocr-eng"];
/// Where the package puts the reader; the capture process runs exactly this.
pub const PROGRAM: &str = "/usr/bin/tesseract";

/// Installs the reader and checks that it lists its English data. Safe to repeat.
pub fn prepare<H: DeploymentHost>(host: &H) -> Result<()> {
    let apt = |action: &str| {
        let mut command = CommandSpec::new("env")
            .arg("DEBIAN_FRONTEND=noninteractive")
            .arg("apt-get")
            .arg("-qq")
            .arg(action)
            .with_timeout(1800);
        if action == "install" {
            command = command.arg("-y").arg("--no-install-recommends");
            for package in PACKAGES {
                command = command.arg(package);
            }
        }
        host.run(&command)
    };
    apt("update")?;
    apt("install")?;
    let languages = host.run(
        &CommandSpec::new(PROGRAM)
            .arg("--list-langs")
            .with_timeout(30),
    )?;
    let listed = String::from_utf8_lossy(&languages.stdout)
        .lines()
        .chain(String::from_utf8_lossy(&languages.stderr).lines())
        .any(|line| line.trim() == "eng");
    if !listed {
        return Err("The text reader has no English data".into());
    }
    Ok(())
}
