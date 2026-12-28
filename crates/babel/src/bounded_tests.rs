//! Timeouts and output bounds, through the public executor.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::execute::{BabelExecutor, ExecResult};
use crate::{HeaderArgs, SrcBlock};

fn block(language: &str, header_args: HeaderArgs, body: &str) -> SrcBlock {
    SrcBlock {
        name: None,
        language: language.to_string(),
        header_args,
        body: body.to_string(),
        line_range: (0, 2),
        body_char_range: (0, body.len()),
    }
}

fn session_block(name: &str, body: &str) -> SrcBlock {
    let args = HeaderArgs {
        session: Some(name.to_string()),
        ..HeaderArgs::default()
    };
    block("bash", args, body)
}

fn executor(timeout_secs: u64) -> BabelExecutor {
    let mut executor = BabelExecutor::new();
    executor.shell_env_enabled = false;
    executor.sessions.shell_env_enabled = false;
    executor.timeout_secs = timeout_secs;
    executor
}

fn test_dir(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("mae-babel-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("test dir");
    dir
}

fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .expect("kill")
        .success()
}

/// A background child keeps the output pipes open after the shell has exited:
/// the timeout covers that too, and kills it.
#[test]
fn a_background_child_holding_the_pipes_is_bounded_and_killed() {
    let dir = test_dir("background");
    let started = Instant::now();
    let result = executor(1).execute_block(
        &block(
            "bash",
            HeaderArgs::default(),
            "sleep 8 & echo $! > pid; echo hi",
        ),
        &dir,
        &[],
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "took {:?}",
        started.elapsed()
    );
    match result {
        ExecResult::Error(e) => assert!(e.contains("timed out"), "{e}"),
        other => panic!("expected a timeout, got {other:?}"),
    }
    let pid = std::fs::read_to_string(dir.join("pid")).expect("pid");
    let gone = Instant::now() + Duration::from_secs(2);
    while alive(pid.trim()) && Instant::now() < gone {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(pid.trim()), "the background child survived");
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

/// A compiler that never finishes is stopped too.
#[test]
fn a_hung_compiler_is_bounded() {
    use std::os::unix::fs::PermissionsExt;
    let dir = test_dir("compiler");
    let compiler = dir.join("slow-cc.sh");
    std::fs::write(&compiler, "#!/bin/sh\nexec sleep 8\n").expect("script");
    std::fs::set_permissions(&compiler, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let args = HeaderArgs {
        cmd: Some(compiler.to_string_lossy().into_owned()),
        ..HeaderArgs::default()
    };
    let started = Instant::now();
    let result = executor(1).execute_block(
        &block("c", args, "int main(void){ return 0; } /* hung compiler */"),
        &dir,
        &[],
    );
    assert!(
        started.elapsed() < Duration::from_secs(7),
        "took {:?}",
        started.elapsed()
    );
    match result {
        ExecResult::Error(e) => assert!(e.contains("timed out"), "{e}"),
        other => panic!("expected a timeout, got {other:?}"),
    }
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn a_session_that_timed_out_is_replaced_on_the_next_run() {
    let mut executor = executor(1);
    let first = executor.execute_block(
        &session_block("after-timeout", "sleep 30"),
        Path::new("/tmp"),
        &[],
    );
    assert!(matches!(first, ExecResult::Error(_)), "{first:?}");
    executor.timeout_secs = 10;
    match executor.execute_block(
        &session_block("after-timeout", "echo back"),
        Path::new("/tmp"),
        &[],
    ) {
        ExecResult::Output(s) => assert!(s.contains("back"), "{s:?}"),
        other => panic!("the session stayed stuck: {other:?}"),
    }
}

/// A block's own output cannot be taken for the end marker.
#[test]
fn output_resembling_an_end_marker_does_not_truncate_the_result() {
    let body = format!(
        "echo __MAE_SENTINEL_{}___END\necho after-$((6 * 7))",
        std::process::id()
    );
    match executor(10).execute_block(&session_block("marker", &body), Path::new("/tmp"), &[]) {
        // Not `after-$((6 * 7))`: an interactive shell echoes its input to stderr.
        ExecResult::Output(s) => assert!(s.contains("after-42"), "{s:?}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn session_output_is_capped() {
    let mut executor = executor(20);
    executor.max_output_bytes = 200;
    let body = "for i in $(seq 1 2000); do echo line$i; echo err$i >&2; done";
    match executor.execute_block(&session_block("cap", body), Path::new("/tmp"), &[]) {
        ExecResult::Output(s) => {
            assert!(s.len() < 800, "{} bytes", s.len());
            assert!(s.contains("... (output truncated)"), "{s:?}");
        }
        other => panic!("{other:?}"),
    }
}
