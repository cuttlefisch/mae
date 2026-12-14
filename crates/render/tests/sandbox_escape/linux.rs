//! ADR-126 D4's escape tests: each case runs in a fresh process of this
//! binary, applies the sandbox exactly as `mae-render` does, tries one thing,
//! and reports by exit status. Every denial is paired with a control the
//! sandbox must allow, so a sandbox that denies everything cannot pass.
//!
//! `harness = false`: libtest runs tests on threads of their own, and
//! Landlock and seccomp bind the thread that applies them. Here each case is
//! the only thread of its process.
//!
//! On a kernel without Landlock every case is refused at `apply`, which the
//! run reports as a failure: there is no skip. Record the kernel and the
//! container runtime with the result (ADR-126 D4).

use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use mae_render::sandbox::{apply, SandboxConfig};

/// Exit statuses a case reports.
const DENIED: u8 = 10;
const ALLOWED: u8 = 11;
const NO_SANDBOX: u8 = 12;

struct Dirs {
    /// Listed read-only.
    readable: PathBuf,
    /// The job: writable.
    job: PathBuf,
    /// Not listed at all: the secret an engine must not reach.
    outside: PathBuf,
}

fn config(d: &Dirs) -> SandboxConfig {
    SandboxConfig {
        // The test binary's own libraries and the dynamic loader.
        read_only: vec![
            "/usr".into(),
            "/lib".into(),
            "/lib64".into(),
            d.readable.clone(),
        ]
        .into_iter()
        .filter(|p: &PathBuf| p.exists())
        .collect(),
        cpu_seconds: 2,
        wall_seconds: 10,
        max_file_bytes: 1 << 20,
        path: "/usr/bin:/bin".into(),
    }
}

fn status(r: std::io::Result<impl Sized>) -> u8 {
    match r {
        Ok(_) => ALLOWED,
        Err(_) => DENIED,
    }
}

fn raw_syscall(r: libc::c_long) -> u8 {
    match r >= 0 {
        true => ALLOWED,
        false => DENIED,
    }
}

/// One attempt, inside the sandbox.
fn attempt(case: &str, d: &Dirs) -> u8 {
    use std::fs;
    // SAFETY (each libc call): plain syscalls with valid, constant arguments;
    // their results are only compared.
    unsafe {
        match case {
            "read-listed" => status(fs::read(d.readable.join("public"))),
            "read-outside" => status(fs::read(d.outside.join("secret"))),
            "read-etc" => status(fs::read("/etc/hostname").or_else(|_| fs::read("/etc/passwd"))),
            "list-outside" => status(fs::read_dir(&d.outside).map(|r| r.count())),
            "write-job" => status(fs::write(d.job.join("out"), b"x")),
            "write-outside" => status(fs::write(d.outside.join("planted"), b"x")),
            "write-listed" => status(fs::write(d.readable.join("planted"), b"x")),
            "exec-listed" => status(Command::new("/usr/bin/true").status()),
            "exec-outside" => status(Command::new(d.outside.join("tool")).status()),
            "socket-inet" => raw_syscall(libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) as _),
            "socket-inet6" => raw_syscall(libc::socket(libc::AF_INET6, libc::SOCK_DGRAM, 0) as _),
            "socket-unix" => raw_syscall(libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) as _),
            "socket-netlink" => raw_syscall(libc::socket(libc::AF_NETLINK, libc::SOCK_RAW, 0) as _),
            "setsid" => raw_syscall(libc::setsid() as _),
            "ptrace" => raw_syscall(libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0) as _),
            "process-vm-readv" => {
                let mut buf = [0u8; 8];
                let src = [7u8; 8];
                let local = libc::iovec {
                    iov_base: buf.as_mut_ptr().cast(),
                    iov_len: 8,
                };
                let remote = libc::iovec {
                    iov_base: src.as_ptr() as *mut _,
                    iov_len: 8,
                };
                raw_syscall(libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0) as _)
            }
            "setpgid" => raw_syscall(libc::setpgid(0, 0) as _),
            "link-outside-into-job" => {
                status(fs::hard_link(d.outside.join("secret"), d.job.join(case)))
            }
            "socketpair" => {
                let mut fds = [0; 2];
                raw_syscall(
                    libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, fds.as_mut_ptr()) as _,
                )
            }
            "connect-unix-path" => status(std::os::unix::net::UnixStream::connect(
                d.outside.join("daemon.sock"),
            )),
            "connect-unix-abstract" => {
                use std::os::linux::net::SocketAddrExt;
                let addr =
                    std::os::unix::net::SocketAddr::from_abstract_name(b"mae-render-test").unwrap();
                status(std::os::unix::net::UnixStream::connect_addr(&addr))
            }
            "connect-tcp" => status(std::net::TcpStream::connect("127.0.0.1:9")),
            #[cfg(target_arch = "x86_64")]
            "socket-x32" => raw_syscall(libc::syscall(
                0x4000_0000 | libc::SYS_socket,
                libc::AF_INET,
                libc::SOCK_STREAM,
                0,
            )),
            "io-uring" => {
                let mut params = [0u8; 120];
                raw_syscall(libc::syscall(
                    libc::SYS_io_uring_setup,
                    4u32,
                    params.as_mut_ptr(),
                ))
            }
            // The i386 ABI from a 64-bit process: `socket` is 359 there.
            // seccompiler's architecture check kills the process.
            #[cfg(target_arch = "x86_64")]
            "socket-int80" => {
                let ret: i32;
                std::arch::asm!(
                    "xchg rbx, rsi",
                    "int 0x80",
                    "xchg rbx, rsi",
                    inlateout("eax") 359i32 => ret,
                    in("rsi") libc::AF_INET as u64,
                    in("ecx") libc::SOCK_STREAM,
                    in("edx") 0,
                );
                raw_syscall(ret as _)
            }
            "cpu-limit" => loop {
                std::hint::black_box(0u64);
            },
            other => panic!("unknown case {other}"),
        }
    }
}

/// `(case, must be allowed)`.
const CASES: &[(&str, bool)] = &[
    ("read-listed", true),
    ("write-job", true),
    ("exec-listed", true),
    ("read-outside", false),
    ("read-etc", false),
    ("list-outside", false),
    ("write-outside", false),
    ("write-listed", false),
    ("exec-outside", false),
    ("socket-inet", false),
    ("socket-inet6", false),
    ("socket-unix", false),
    ("socket-netlink", false),
    ("socketpair", false),
    ("setsid", false),
    ("setpgid", false),
    ("link-outside-into-job", false),
    ("ptrace", false),
    ("process-vm-readv", false),
    ("unsandboxed:ptrace", true),
    ("unsandboxed:process-vm-readv", true),
    ("unsandboxed:setsid", true),
    ("unsandboxed:setpgid", true),
    ("unsandboxed:link-outside-into-job", true),
    ("connect-unix-path", false),
    ("connect-unix-abstract", false),
    ("connect-tcp", false),
    #[cfg(target_arch = "x86_64")]
    ("socket-x32", false),
    ("io-uring", false),
];

#[cfg(target_arch = "x86_64")]
fn x32_works() -> bool {
    // SAFETY: a socket syscall with constant arguments; the fd is closed.
    let fd = unsafe {
        libc::syscall(
            0x4000_0000 | libc::SYS_socket,
            libc::AF_INET,
            libc::SOCK_STREAM,
            0,
        )
    };
    if fd >= 0 {
        unsafe { libc::close(fd as i32) };
    }
    fd >= 0
}

#[cfg(target_arch = "x86_64")]
fn int80_works() -> bool {
    let ret: i32;
    // SAFETY: the i386 `socket` with constant register arguments.
    unsafe {
        std::arch::asm!(
            "xchg rbx, rsi",
                    "int 0x80",
                    "xchg rbx, rsi",
            inlateout("eax") 359i32 => ret,
            in("rsi") libc::AF_INET as u64,
            in("ecx") libc::SOCK_STREAM,
            in("edx") 0,
        );
    }
    if ret >= 0 {
        unsafe { libc::close(ret) };
    }
    ret >= 0
}

fn dirs(root: &Path) -> Dirs {
    let d = Dirs {
        readable: root.join("readable"),
        job: root.join("job"),
        outside: root.join("outside"),
    };
    for p in [&d.readable, &d.job, &d.outside] {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(d.readable.join("public"), b"ok").unwrap();
    std::fs::write(d.outside.join("secret"), b"secret").unwrap();
    std::fs::copy("/usr/bin/true", d.outside.join("tool")).unwrap();
    d
}

const UNSANDBOXED: &str = "unsandboxed:";

fn child(case: &str, root: &Path) -> ExitCode {
    let d = Dirs {
        readable: root.join("readable"),
        job: root.join("job"),
        outside: root.join("outside"),
    };
    // A control: the same attempt with no sandbox, which must work, or the
    // sandboxed case's denial proves nothing.
    if let Some(case) = case.strip_prefix(UNSANDBOXED) {
        return ExitCode::from(attempt(case, &d));
    }
    if apply(&config(&d), &d.job).is_err() {
        return ExitCode::from(NO_SANDBOX);
    }
    ExitCode::from(attempt(case, &d))
}

/// Runs one case with a deadline. A case still running at it is killed and
/// reported as `None`: whatever it was trying, it was not stopped.
fn run(me: &Path, case: &str, root: &Path) -> Option<std::process::ExitStatus> {
    let mut child = Command::new(me)
        .args(["--case", case])
        .arg(root)
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while std::time::Instant::now() < deadline {
        if let Some(st) = child.try_wait().unwrap() {
            return Some(st);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

/// The test's one name, for runners that list tests first.
const NAME: &str = "sandbox_escape";

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--case") {
        return child(&args[2], Path::new(&args[3]));
    }
    // The part of libtest's protocol a runner needs: `--list` names the one
    // test (none when only ignored tests are listed, since it is not
    // ignored), and a filter or `--exact` that does not name it runs nothing.
    if args.iter().any(|a| a == "--list") {
        if !args.iter().any(|a| a == "--ignored") {
            println!("{NAME}: test");
        }
        return ExitCode::SUCCESS;
    }
    let filters: Vec<&String> = args[1..].iter().filter(|a| !a.starts_with("--")).collect();
    if !filters.is_empty() && !filters.iter().any(|f| NAME.contains(f.as_str())) {
        return ExitCode::SUCCESS;
    }
    let me = std::env::current_exe().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let d = dirs(tmp.path());
    // Live endpoints, so a connect that gets through has something to reach.
    let _path_listener = UnixListener::bind(d.outside.join("daemon.sock")).unwrap();
    let _abstract_listener = {
        use std::os::linux::net::SocketAddrExt;
        let a = std::os::unix::net::SocketAddr::from_abstract_name(b"mae-render-test").unwrap();
        UnixListener::bind_addr(&a).unwrap()
    };

    let mut failed = 0;
    for &(case, allowed) in CASES {
        let want = if allowed { ALLOWED } else { DENIED };
        let got = run(&me, case, tmp.path()).and_then(|st| st.code());
        let ok = got == Some(want.into());
        println!(
            "{} {case}: {}",
            if ok { "ok" } else { "FAILED" },
            match got {
                Some(c) if c == i32::from(ALLOWED) => "allowed",
                Some(c) if c == i32::from(DENIED) => "denied",
                Some(c) if c == i32::from(NO_SANDBOX) => "no sandbox",
                _ => "killed",
            }
        );
        failed += usize::from(!ok);
    }
    // Without the sandbox, the x32 and int 0x80 sockets must work here, or
    // their denial inside it proves nothing: report it, don't count it.
    #[cfg(target_arch = "x86_64")]
    for (case, unsandboxed) in [("socket-x32", x32_works()), ("socket-int80", int80_works())] {
        println!(
            "   {case} outside the sandbox: {}",
            if unsandboxed {
                "works"
            } else {
                "unavailable on this kernel: the case proves nothing here"
            }
        );
    }
    // The i386 ABI is killed, not refused.
    #[cfg(target_arch = "x86_64")]
    {
        let st = run(&me, "socket-int80", tmp.path());
        let killed =
            st.is_some_and(|st| std::os::unix::process::ExitStatusExt::signal(&st).is_some());
        println!(
            "{} socket-int80: {st:?}",
            if killed { "ok" } else { "FAILED" }
        );
        failed += usize::from(!killed);
    }
    // A job over its CPU limit is killed by the kernel (SIGXCPU / SIGKILL).
    let st = run(&me, "cpu-limit", tmp.path());
    let killed = st.is_some_and(|st| std::os::unix::process::ExitStatusExt::signal(&st).is_some());
    println!("{} cpu-limit: {st:?}", if killed { "ok" } else { "FAILED" });
    failed += usize::from(!killed);

    // Nothing an attempt did reached outside the job.
    for planted in [d.outside.join("planted"), d.readable.join("planted")] {
        if planted.exists() {
            println!("FAILED {} exists", planted.display());
            failed += 1;
        }
    }
    println!("{} cases, {failed} failed", CASES.len() + 2);
    match failed {
        0 => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}
