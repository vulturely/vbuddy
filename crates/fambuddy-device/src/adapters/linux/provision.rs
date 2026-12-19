//! Linux administrator process, account, DNS and entropy adapters.
use crate::{application::ports::deployment::DeploymentHost, domain::deployment::*, Result};
use std::os::unix::process::CommandExt;
use std::{
    fs::File,
    io::{Read, Write},
    net::{IpAddr, ToSocketAddrs},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
pub struct LinuxDeploymentHost;
static INTERRUPTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
extern "C" fn interrupted(_signal: libc::c_int) {
    INTERRUPTED.store(true, std::sync::atomic::Ordering::Release);
}
struct UpgradeInterruptGuard {
    interrupt: libc::sighandler_t,
    terminate: libc::sighandler_t,
}
impl UpgradeInterruptGuard {
    fn install() -> Result<Self> {
        INTERRUPTED.store(false, std::sync::atomic::Ordering::Release);
        let interrupt =
            unsafe { libc::signal(libc::SIGINT, interrupted as *const () as libc::sighandler_t) };
        let terminate = unsafe {
            libc::signal(
                libc::SIGTERM,
                interrupted as *const () as libc::sighandler_t,
            )
        };
        if interrupt == libc::SIG_ERR || terminate == libc::SIG_ERR {
            return Err("Cannot install upgrade interruption handlers".into());
        }
        Ok(Self {
            interrupt,
            terminate,
        })
    }
}
impl Drop for UpgradeInterruptGuard {
    fn drop(&mut self) {
        unsafe {
            libc::signal(libc::SIGINT, self.interrupt);
            libc::signal(libc::SIGTERM, self.terminate);
        }
        INTERRUPTED.store(false, std::sync::atomic::Ordering::Release);
    }
}
fn check_interrupted() -> Result<()> {
    if INTERRUPTED.swap(false, std::sync::atomic::Ordering::AcqRel) {
        Err("Upgrade interrupted; restoring previous installation".into())
    } else {
        Ok(())
    }
}
const MAX_OUTPUT: usize = 262144;
fn drain(mut source: impl Read) -> Result<Vec<u8>> {
    let mut body = vec![];
    let mut chunk = [0; 8192];
    let mut oversized = false;
    loop {
        let count = source.read(&mut chunk)?;
        if count == 0 {
            break;
        }
        if body.len() + count <= MAX_OUTPUT {
            body.extend_from_slice(&chunk[..count])
        } else {
            oversized = true;
        }
    }
    if oversized {
        return Err("Native command output exceeded limit".into());
    }
    Ok(body)
}
fn terminate(child: &mut std::process::Child) {
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}
impl DeploymentHost for LinuxDeploymentHost {
    fn choose_network(&self, choices: &[String]) -> Result<usize> {
        let terminal = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty")
            .map_err(|_| "Multiple LANs found; use a terminal or pass --interface for unattended installation")?;
        let mut input = std::io::BufReader::new(terminal.try_clone()?);
        crate::cli::network::select(&mut input, &mut { terminal }, choices)
    }

    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput> {
        check_interrupted()?;
        let mut command = Command::new(&spec.program);
        command
            .args(&spec.args)
            .stdin(if spec.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        if let Some(path) = &spec.cwd {
            command.current_dir(path);
        }
        let mut child = command.spawn()?;
        let output = child.stdout.take().ok_or("Missing command stdout")?;
        let errors = child.stderr.take().ok_or("Missing command stderr")?;
        let out = thread::spawn(move || drain(output));
        let err = thread::spawn(move || drain(errors));
        let input = spec.stdin.clone();
        let writer = child.stdin.take().map(|mut sink| {
            thread::spawn(move || -> Result<()> {
                if let Some(body) = input {
                    sink.write_all(&body)?;
                }
                Ok(())
            })
        });
        let deadline = Instant::now() + spec.timeout;
        let outcome: Result<std::process::ExitStatus> = (|| loop {
            check_interrupted()?;
            if let Some(status) = child.try_wait()? {
                break Ok(status);
            }
            if Instant::now() >= deadline {
                break Err("Native command deadline exceeded".into());
            }
            thread::sleep(Duration::from_millis(10));
        })();
        // One-shot administrator commands must not leave descendants holding pipes
        // open after their parent exits, bypassing the command deadline.
        terminate(&mut child);
        let stdout = out.join().map_err(|_| "Command stdout reader failed")??;
        let stderr = err.join().map_err(|_| "Command stderr reader failed")??;
        if let Some(writer) = writer {
            writer.join().map_err(|_| "Command stdin writer failed")??;
        }
        let status = outcome?;
        check_interrupted()?;
        if !status.success() && !spec.allow_failure {
            return Err(format!("Native command {} failed ({status})", spec.program).into());
        }
        Ok(CommandOutput {
            success: status.success(),
            stdout,
            stderr,
        })
    }
    fn resolve(&self, host: &str, port: u16, _transport: Transport) -> Result<Vec<IpAddr>> {
        Ok((host, port)
            .to_socket_addrs()?
            .map(|address| address.ip())
            .collect())
    }
    fn account(&self, name: &str) -> Result<Account> {
        let output = self.run(
            &CommandSpec::new("getent")
                .arg("passwd")
                .arg(name)
                .with_timeout(5),
        )?;
        let text = String::from_utf8(output.stdout)?;
        let parts = text.trim().split(':').collect::<Vec<_>>();
        if parts.len() < 7 || parts[0] != name {
            return Err("Invalid dedicated account record".into());
        }
        Ok(Account {
            uid: parts[2].parse()?,
            gid: parts[3].parse()?,
        })
    }
    fn effective_uid(&self) -> u32 {
        unsafe { libc::geteuid() }
    }
    fn random_key(&self) -> Result<[u8; 32]> {
        let mut key = [0; 32];
        File::open("/dev/urandom")?.read_exact(&mut key)?;
        Ok(key)
    }
    fn available(&self, program: &str) -> bool {
        std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|directory| {
                let candidate = directory.join(program);
                candidate.is_file() && {
                    use std::os::unix::fs::PermissionsExt;
                    candidate
                        .metadata()
                        .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
                }
            })
        })
    }
}
/// Native replacement for the old embedded interpreter TCP-isolation probe.
pub fn tcp_probe(address: &str, port: u16) -> Result<()> {
    let address = address.parse::<IpAddr>()?;
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::new(address, port),
        Duration::from_secs(1),
    )?;
    Ok(())
}
/// Root entrypoint holds the process-scoped exclusive lock across every upgrade step.
pub fn upgrade(options: &UpgradeOptions) -> Result<UpgradeOutcome> {
    let _interrupt = UpgradeInterruptGuard::install()?;
    let repository = crate::repositories::installation::InstallationRepository::new(
        InstallationPaths::default(),
    );
    let _lock = repository.upgrade_lock()?;
    crate::application::services::deployment::upgrade::upgrade(
        &repository,
        &LinuxDeploymentHost,
        options,
    )
}
impl crate::application::ports::update::UpdateHost for LinuxDeploymentHost {
    fn pause(&self, duration: Duration) -> Result<()> {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            check_interrupted()?;
            thread::sleep(Duration::from_millis(100).min(deadline - Instant::now()));
        }
        check_interrupted()
    }
}
/// The upgrade lock, or `None` while an install or another update holds it.
fn upgrade_lock_unless_held(
    installation: &crate::repositories::installation::InstallationRepository,
) -> Result<Option<crate::repositories::installation::UpgradeLock>> {
    match installation.upgrade_lock() {
        Ok(lock) => Ok(Some(lock)),
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::WouldBlock) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}
/// Root updater entrypoint: holds the upgrade lock for the whole check, download, wait
/// and install, verifying releases against the release key built into this binary.
/// `None` when an install or another update holds the lock: that one installs the
/// release itself, and the timer checks again later.
pub fn update(check_only: bool) -> Result<Option<crate::domain::update::UpdateStatus>> {
    update_installation(
        &crate::repositories::installation::InstallationRepository::new(
            InstallationPaths::default(),
        ),
        check_only,
    )
}
/// `update` for one installation.
fn update_installation(
    installation: &crate::repositories::installation::InstallationRepository,
    check_only: bool,
) -> Result<Option<crate::domain::update::UpdateStatus>> {
    let _interrupt = UpgradeInterruptGuard::install()?;
    let Some(_lock) = upgrade_lock_unless_held(installation)? else {
        return Ok(None);
    };
    let updater = crate::application::services::deployment::update::Updater {
        installation,
        updates: &crate::repositories::update::FileUpdateRepository {
            paths: Default::default(),
        },
        host: &LinuxDeploymentHost,
        key: crate::domain::update::RELEASE_PUBLIC_KEY,
        patience: Default::default(),
    };
    updater.execute(check_only).map(Some)
}
pub fn provision(options: &ProvisionOptions) -> Result<String> {
    let repository = crate::repositories::installation::InstallationRepository::new(
        InstallationPaths::default(),
    );
    crate::application::services::deployment::provision::provision(
        &repository,
        &LinuxDeploymentHost,
        options,
    )
}
pub fn verify_installation() -> Result<String> {
    let repository = crate::repositories::installation::InstallationRepository::new(
        InstallationPaths::default(),
    );
    crate::application::services::deployment::verification::verify_installation(
        &repository,
        &LinuxDeploymentHost,
    )
}
pub fn voice_model(directory: &Path, download: bool) -> Result<std::path::PathBuf> {
    let repository = crate::repositories::models::FileModelRepository;
    if download {
        crate::application::services::deployment::models::download_voice(
            &repository,
            &LinuxDeploymentHost,
            directory,
        )
    } else {
        crate::application::services::deployment::models::validate_voice(&repository, directory)
    }
}
pub fn install_models(directory: &Path) -> Result<Vec<String>> {
    crate::application::services::deployment::models::install_models(
        &crate::repositories::models::FileModelRepository,
        &LinuxDeploymentHost,
        directory,
    )
}

pub fn install_system(repo: &Path, options: &ProvisionOptions) -> Result<String> {
    let repository = crate::repositories::installation::InstallationRepository::new(
        InstallationPaths::default(),
    );
    crate::application::services::deployment::provision::install_system(
        &repository,
        &LinuxDeploymentHost,
        repo,
        options,
    )
}
/// One-command install or upgrade (`install-system --auto`), holding the upgrade lock
/// and restoring on interruption like `upgrade`.
pub fn auto_install(
    options: &crate::domain::hardware::AutoOptions,
    progress: &mut dyn std::io::Write,
) -> Result<String> {
    let _interrupt = UpgradeInterruptGuard::install()?;
    let repository = crate::repositories::installation::InstallationRepository::new(
        InstallationPaths::default(),
    );
    let _lock = repository.upgrade_lock()?;
    crate::application::services::deployment::auto::run(
        &repository,
        &LinuxDeploymentHost,
        options,
        progress,
    )
}
pub fn screen(enable: bool) -> Result<String> {
    let repository = crate::repositories::installation::InstallationRepository::new(
        InstallationPaths::default(),
    );
    crate::application::services::deployment::screen::set(&repository, &LinuxDeploymentHost, enable)
}
pub fn install_firewall(
    networks: &[String],
    providers: &[std::net::IpAddr],
    output: &Path,
) -> Result<()> {
    let repository = crate::repositories::installation::InstallationRepository::new(
        InstallationPaths::default(),
    );
    crate::application::services::deployment::firewall::install(
        &repository,
        &LinuxDeploymentHost,
        networks,
        providers,
        output,
    )
}

#[cfg(test)]
#[path = "../../tests/linux/upgrade_interrupt.rs"]
mod tests;
