//! Who ran an operator command, as the daemon records it on every operator
//! act (the review log, the activity record, the binding log, seed
//! attestations and imports).
//!
//! An operator runs the command as the daemon's own account through `sudo`,
//! on their own admin account (owner, 2026-12-07): `sudo` sets `SUDO_USER` to
//! that account, and its log, kept apart from the daemon, is the proof (ENS
//! op.exp.8). The record names that person. Without `sudo` the record names
//! the account the command runs as, read from the effective uid, never from
//! `$USER`, which the caller sets freely.
//!
//! `SUDO_USER` is a claim, not proof: whoever can run commands as the
//! daemon's account can set it. The sudo log decides; this names whom to look
//! for in it. A login shell reached through `sudo -i` or `su -` keeps no
//! `SUDO_USER`, so run each command through `sudo -u <account>` directly.

/// Longest name kept, in bytes: a POSIX login name is far shorter.
const MAX_NAME_BYTES: usize = 64;

/// The operator's name: `SUDO_USER` when `sudo` set one, else the effective
/// account's.
pub(crate) fn name() -> String {
    pick(
        std::env::var("SUDO_USER").ok().as_deref(),
        effective_account,
    )
}

/// `sudo_user` when it is a plausible login name, else `account()`. A value
/// with a control character, a space or a colon, or over the length, is no
/// login name and is not recorded (it would forge structure in a log line or
/// an `operator:<name>` id).
fn pick(sudo_user: Option<&str>, account: impl FnOnce() -> String) -> String {
    match sudo_user {
        Some(s) if plausible(s) => s.to_string(),
        _ => account(),
    }
}

fn plausible(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_NAME_BYTES
        && !s
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == ':')
}

/// The name of the effective uid, or `uid<n>`.
fn effective_account() -> String {
    #[cfg(unix)]
    {
        let uid = unsafe { libc::geteuid() };
        let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
        let mut buf = vec![0 as libc::c_char; 4096];
        let mut out: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: getpwuid_r writes only into `pw` and `buf`, both owned here
        // and sized as passed; `out` is null or points at `pw`.
        let rc = unsafe { libc::getpwuid_r(uid, &mut pw, buf.as_mut_ptr(), buf.len(), &mut out) };
        if rc == 0 && !out.is_null() && !pw.pw_name.is_null() {
            // SAFETY: pw_name is a NUL-terminated string inside `buf`.
            let name = unsafe { std::ffi::CStr::from_ptr(pw.pw_name) };
            if let Ok(n) = name.to_str() {
                return n.to_string();
            }
        }
        format!("uid{uid}")
    }
    #[cfg(not(unix))]
    {
        std::env::var("USERNAME").unwrap_or_else(|_| "unknown".into())
    }
}

#[cfg(test)]
mod tests {
    use super::pick;

    const ACCOUNT: &str = "mae-daemon-svc";

    fn account() -> String {
        ACCOUNT.into()
    }

    /// `sudo -u <account>` by a named admin records the admin; no `sudo`
    /// records the account. Kills ignoring `SUDO_USER`, and recording it
    /// when absent or empty.
    #[test]
    fn sudo_names_the_person_and_its_absence_the_account() {
        assert_eq!(pick(Some("adm-lucia"), account), "adm-lucia");
        assert_eq!(pick(None, account), ACCOUNT);
        assert_eq!(pick(Some(""), account), ACCOUNT);
    }

    /// A value no login name can be is never recorded: it could forge a log
    /// line or an `operator:` id. Kills dropping any one of the checks.
    #[test]
    fn a_value_that_is_no_login_name_falls_back_to_the_account() {
        for forged in [
            "adm-lucia\nkind=person",
            "adm lucia",
            "operator:local",
            "\tadm",
            &"a".repeat(65),
        ] {
            assert_eq!(pick(Some(forged), account), ACCOUNT, "{forged:?}");
        }
        assert_eq!(pick(Some(&"a".repeat(64)), account), "a".repeat(64));
    }
}
