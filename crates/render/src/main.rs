//! `mae-render`: renders one document to PDF in a sandbox (ADR-126).
//! See [`mae_render::command`] for the contract.

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::ExitCode::from(mae_render::command::main(&args))
}

/// The render needs a Unix process model and, to run at all, Linux's
/// sandbox (ADR-126 D4).
#[cfg(not(unix))]
fn main() -> std::process::ExitCode {
    eprintln!("mae-render: rendering needs Linux");
    std::process::ExitCode::from(3)
}
