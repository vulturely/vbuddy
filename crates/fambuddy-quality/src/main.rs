fn main() -> std::process::ExitCode {
    match fambuddy_quality::cli::run(std::env::args().skip(1).collect()) {
        Ok(true) => std::process::ExitCode::SUCCESS,
        Ok(false) => std::process::ExitCode::FAILURE,
        Err(error) => {
            eprintln!("Quality gate failed: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
