//! `mae-render`: renders one document to PDF in a sandbox (ADR-126).
//! See [`mae_render::command`] for the contract.

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::ExitCode::from(mae_render::command::main(&args))
}
