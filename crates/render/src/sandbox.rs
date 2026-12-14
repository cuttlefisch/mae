//! The operating-system sandbox every render runs in (ADR-126 D4).
//!
//! `mae-render` applies it to itself, before it runs any engine, and the
//! engines inherit it. It needs no privilege and no namespace, since the
//! renderer runs nested in an unprivileged container:
//! - `no_new_privs`;
//! - **Landlock**: the paths the operator lists are readable (and
//!   executable), the job directory is writable, nothing else is reachable.
//!   Where the kernel has ABI 4, TCP bind and connect are refused; from ABI
//!   6, abstract Unix sockets and signals outside the sandbox are too. Those
//!   two are defence in depth.
//! - **seccomp**: `socket`, `socketpair` and io_uring (which can open
//!   sockets without `socket`) fail with `EPERM`, for every family. This is
//!   the network boundary: Landlock does not confine connecting to a Unix
//!   socket by path.
//! - **resource limits**: CPU time and file size. Memory and process count
//!   are the container's cgroup's: `RLIMIT_AS` breaks pandoc's runtime, which
//!   reserves a large address space, and `RLIMIT_NPROC` counts every process
//!   of the user, the client's own included.
//!
//! [`apply`] fails closed: a sandbox it cannot establish is an error, and the
//! render does not run.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Failure;

/// The operator's sandbox settings, in `[sandbox]` of the export config.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxConfig {
    /// Readable and executable: the engines, their libraries, the TeX tree,
    /// and the profiles' files. Depends on the image, so it is never
    /// guessed: the operator lists it.
    pub read_only: Vec<PathBuf>,
    /// CPU seconds for the whole render.
    #[serde(default = "default_cpu_seconds")]
    pub cpu_seconds: u64,
    /// Wall-clock seconds for the whole render.
    #[serde(default = "default_wall_seconds")]
    pub wall_seconds: u64,
    /// The largest file any engine may write.
    #[serde(default = "default_max_file_bytes")]
    pub max_file_bytes: u64,
    /// `PATH` for the engines.
    #[serde(default = "default_path")]
    pub path: String,
}

fn default_path() -> String {
    "/usr/local/bin:/usr/bin:/bin".into()
}

fn default_cpu_seconds() -> u64 {
    120
}
fn default_wall_seconds() -> u64 {
    180
}
fn default_max_file_bytes() -> u64 {
    512 << 20
}

/// What was in force, reported with the render's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enforced {
    /// The Landlock ABI the kernel reported.
    pub landlock_abi: i32,
    /// Landlock's own status: `full` or `partial` (fewer rights handled than
    /// asked, on an older ABI; filesystem reads and writes are always
    /// handled).
    pub landlock: String,
    pub tcp_refused_by_landlock: bool,
    pub scoped_by_landlock: bool,
    pub socket_filter: bool,
}

/// The paths a sandbox is built from, checked before anything is applied:
/// every one absolute and existing.
pub fn check_paths(config: &SandboxConfig, job: &Path) -> Result<(), Failure> {
    if config.read_only.is_empty() {
        return Err(Failure::config("[sandbox] read_only lists no path"));
    }
    for p in config
        .read_only
        .iter()
        .chain(std::iter::once(&job.to_path_buf()))
    {
        if !p.is_absolute() || !p.exists() {
            return Err(Failure::config(format!(
                "sandbox path {} is not an existing absolute path",
                p.display()
            )));
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use landlock::{
        path_beneath_rules, Access, AccessFs, AccessNet, Ruleset, RulesetAttr, RulesetCreatedAttr,
        RulesetStatus, Scope, ABI,
    };
    use seccompiler::{BpfProgram, SeccompAction, SeccompFilter, TargetArch};

    fn no_sandbox(what: impl std::fmt::Display) -> Failure {
        Failure::NoSandbox {
            message: what.to_string(),
        }
    }

    /// What Landlock reports, as the render accepts it: enforced fully, or
    /// partially (an older ABI handles fewer rights; filesystem reads and
    /// writes are handled from ABI 1). Not enforced is no sandbox.
    pub fn enforcement(status: RulesetStatus) -> Result<&'static str, Failure> {
        match status {
            RulesetStatus::FullyEnforced => Ok("full"),
            RulesetStatus::PartiallyEnforced => Ok("partial"),
            RulesetStatus::NotEnforced => Err(no_sandbox("landlock is not enforced")),
        }
    }

    /// The kernel's Landlock ABI, or why there is none.
    pub fn landlock_abi() -> Result<i32, Failure> {
        // SAFETY: the documented version query: a null attribute, size 0.
        let v = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                std::ptr::null::<libc::c_void>(),
                0usize,
                1u32, // LANDLOCK_CREATE_RULESET_VERSION
            )
        };
        match v {
            v if v >= 1 => Ok(v as i32),
            _ => Err(no_sandbox(format!(
                "the kernel has no Landlock: {}",
                std::io::Error::last_os_error()
            ))),
        }
    }

    const DENIED: &[i64] = &[
        libc::SYS_socket,
        libc::SYS_socketpair,
        libc::SYS_io_uring_setup,
        libc::SYS_io_uring_enter,
        libc::SYS_io_uring_register,
        // Leaving the process group would outlive the wall-clock kill.
        libc::SYS_setsid,
        libc::SYS_setpgid,
        // The engines share the child's Landlock domain, which lets them
        // trace it: refused, so none can rewrite the child's verdict.
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
    ];

    #[cfg(target_arch = "x86_64")]
    const ARCH: TargetArch = TargetArch::x86_64;
    #[cfg(target_arch = "aarch64")]
    const ARCH: TargetArch = TargetArch::aarch64;

    fn socket_filter() -> Result<BpfProgram, Failure> {
        let rules = DENIED.iter().map(|&nr| (nr, vec![])).collect();
        let program = SeccompFilter::new(
            rules,
            SeccompAction::Allow,
            SeccompAction::Errno(libc::EPERM as u32),
            ARCH,
        )
        .and_then(BpfProgram::try_from)
        .map_err(|e| no_sandbox(format!("seccomp filter: {e}")))?;
        Ok([x32_refusal(), program].concat())
    }

    /// x86_64's x32 ABI numbers its system calls with bit 30 set
    /// (`__X32_SYSCALL_BIT`) under the same audit architecture, so a filter
    /// that matches `SYS_socket` alone lets `0x40000000 | SYS_socket`
    /// through where the kernel has x32 enabled: measured, by the escape
    /// test, on a distribution kernel. seccompiler does not handle it
    /// (libseccomp does), so every x32 call is refused before its program
    /// runs. BPF jumps are relative, so prepending leaves its program
    /// intact. A wrong architecture (`int 0x80`) is already killed by it.
    #[cfg(target_arch = "x86_64")]
    fn x32_refusal() -> BpfProgram {
        let insn = |code: u32, jt: u8, jf: u8, k: u32| seccompiler::sock_filter {
            code: code as u16,
            jt,
            jf,
            k,
        };
        vec![
            // A = seccomp_data.nr (offset 0)
            insn(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0),
            // if (A & X32_BIT) fall through to the refusal, else skip it
            insn(
                libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K,
                0,
                1,
                0x4000_0000,
            ),
            insn(
                libc::BPF_RET | libc::BPF_K,
                0,
                0,
                libc::SECCOMP_RET_ERRNO | libc::EPERM as u32,
            ),
        ]
    }

    #[cfg(not(target_arch = "x86_64"))]
    fn x32_refusal() -> BpfProgram {
        Vec::new()
    }

    fn set_limit(resource: libc::__rlimit_resource_t, value: u64) -> Result<(), Failure> {
        let lim = libc::rlimit {
            rlim_cur: value,
            rlim_max: value,
        };
        // SAFETY: a plain setrlimit on this process with a valid struct.
        match unsafe { libc::setrlimit(resource, &lim) } {
            0 => Ok(()),
            _ => Err(no_sandbox(format!(
                "setrlimit: {}",
                std::io::Error::last_os_error()
            ))),
        }
    }

    /// Restricts this process, and everything it starts afterwards, to the
    /// sandbox. Irreversible. Fails closed.
    pub fn apply(config: &SandboxConfig, job: &Path) -> Result<Enforced, Failure> {
        check_paths(config, job)?;
        let abi_n = landlock_abi()?;
        let abi = ABI::V6;
        let fs_read = AccessFs::from_read(abi);
        let status = Ruleset::default()
            .handle_access(AccessFs::from_all(abi))
            .and_then(|r| r.handle_access(AccessNet::from_all(abi)))
            .and_then(|r| r.scope(Scope::from_all(abi)))
            .and_then(|r| r.create())
            .and_then(|r| r.add_rules(path_beneath_rules(&config.read_only, fs_read)))
            .and_then(|r| r.add_rules(path_beneath_rules([job], AccessFs::from_all(abi))))
            .and_then(|r| {
                r.add_rules(path_beneath_rules(
                    ["/dev/null"],
                    AccessFs::ReadFile | AccessFs::WriteFile,
                ))
            })
            .and_then(|r| r.restrict_self())
            .map_err(|e| no_sandbox(format!("landlock: {e}")))?;
        let landlock = enforcement(status.ruleset)?;
        if !status.no_new_privs {
            return Err(no_sandbox("no_new_privs is not set"));
        }
        seccompiler::apply_filter(&socket_filter()?)
            .map_err(|e| no_sandbox(format!("seccomp: {e}")))?;
        set_limit(libc::RLIMIT_CPU, config.cpu_seconds)?;
        set_limit(libc::RLIMIT_FSIZE, config.max_file_bytes)?;
        set_limit(libc::RLIMIT_CORE, 0)?;
        Ok(Enforced {
            landlock_abi: abi_n,
            landlock: landlock.into(),
            tcp_refused_by_landlock: abi_n >= 4,
            scoped_by_landlock: abi_n >= 6,
            socket_filter: true,
        })
    }
}

#[cfg(target_os = "linux")]
pub use linux::{apply, enforcement, landlock_abi};

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use landlock::RulesetStatus;

    #[test]
    fn a_ruleset_the_kernel_does_not_enforce_is_no_sandbox() {
        assert!(matches!(
            enforcement(RulesetStatus::NotEnforced),
            Err(Failure::NoSandbox { .. })
        ));
        assert_eq!(enforcement(RulesetStatus::FullyEnforced), Ok("full"));
        assert_eq!(enforcement(RulesetStatus::PartiallyEnforced), Ok("partial"));
    }

    #[test]
    fn a_missing_or_relative_path_is_refused_before_anything_is_applied() {
        let job = std::env::temp_dir();
        let cfg = |read_only: Vec<PathBuf>| SandboxConfig {
            read_only,
            cpu_seconds: 1,
            wall_seconds: 1,
            max_file_bytes: 1,
            path: String::new(),
        };
        assert!(check_paths(&cfg(vec![]), &job).is_err());
        assert!(check_paths(&cfg(vec!["usr".into()]), &job).is_err());
        assert!(check_paths(&cfg(vec!["/no/such/path/here".into()]), &job).is_err());
        assert!(check_paths(&cfg(vec!["/usr".into()]), Path::new("job")).is_err());
        assert!(check_paths(&cfg(vec!["/usr".into()]), &job).is_ok());
    }
}

/// Elsewhere there is no sandbox, so there is no render (ADR-126 D4):
/// development renders in the container image.
#[cfg(not(target_os = "linux"))]
pub fn apply(_: &SandboxConfig, _: &Path) -> Result<Enforced, Failure> {
    Err(Failure::NoSandbox {
        message: "rendering needs Linux's Landlock and seccomp".into(),
    })
}
