//! ADR-126 D4's escape tests. Linux only: the sandbox is Landlock and
//! seccomp. The cases are in `sandbox_escape/linux.rs`.

#[cfg(target_os = "linux")]
#[path = "sandbox_escape/linux.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    println!("sandbox_escape: Linux only (Landlock and seccomp)");
}
