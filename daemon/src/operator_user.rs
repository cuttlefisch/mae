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
pub fn name() -> String {
    pick(
        std::env::var("SUDO_USER").ok().as_deref(),
        effective_account,
    )
}

/// `sudo_user` when it is a plausible login name, else `account()`.
fn pick(sudo_user: Option<&str>, account: impl FnOnce() -> String) -> String {
    match sudo_user {
        Some(s) if plausible(s) => s.to_string(),
        _ => account(),
    }
}

/// Whether `s` can be a login name as an operator record shows it: ASCII
/// letters, digits and `. _ @ $ - \` (local, `user@domain` and
/// `DOMAIN\user` directory names), at most [`MAX_NAME_BYTES`]. Anything else
/// (a space, a colon, quotes, a control or invisible character) could forge
/// structure in a log line or an `operator:<name>` id, or spoof one on a
/// screen, and is not recorded. The operator socket checks the name the CLI
/// sends it the same way.
pub fn plausible(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_NAME_BYTES
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._@$-\\".contains(c))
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
            return shown(name.to_str().ok(), &format!("uid{uid}"));
        }
        format!("uid{uid}")
    }
    #[cfg(not(unix))]
    {
        shown(std::env::var("USERNAME").ok().as_deref(), "unknown")
    }
}

/// An account name as a record may show it: `name` when it is
/// [`plausible`], else `placeholder` (`uid<n>`), so every name this module
/// returns passes the check the operator socket applies to it.
fn shown(name: Option<&str>, placeholder: &str) -> String {
    name.filter(|n| plausible(n))
        .map_or_else(|| placeholder.to_string(), str::to_string)
}

#[cfg(test)]
mod tests {
    use super::{pick, plausible, shown};

    const ACCOUNT: &str = "mae-daemon-svc";

    fn account() -> String {
        ACCOUNT.into()
    }

    /// The account fallback passes the socket's check too: a passwd name no
    /// login-name check accepts (a space, a non-ASCII letter) is recorded as
    /// its uid, never sent to be refused. Kills the fallback unchecked.
    #[test]
    fn an_account_name_the_socket_would_refuse_becomes_its_uid() {
        assert_eq!(shown(Some("svc-mae"), "uid997"), "svc-mae");
        for odd in ["svc daemon", "Jos\u{e9}", "a:b"] {
            let got = shown(Some(odd), "uid997");
            assert_eq!(got, "uid997", "{odd:?}");
            assert!(plausible(&got));
        }
        assert_eq!(shown(None, "uid997"), "uid997");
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
        let long = "a".repeat(65);
        let forged = [
            "adm-lucia\nkind=person",
            "adm lucia",
            "operator:local",
            "\tadm",
            "adm\"lucia",
            "adm=lucia",
            "adm\u{202E}aicul",
            "adm\u{200B}lucia",
            "admluc\u{ed}a",
            long.as_str(),
        ];
        for f in forged {
            assert_eq!(pick(Some(f), account), ACCOUNT, "{f:?}");
        }
        let longest = "a".repeat(64);
        let names = [
            "lucia.garcia@corp.example",
            "CORP\\lucia",
            "svc_backup$",
            "adm-lucia",
            longest.as_str(),
        ];
        for n in names {
            assert_eq!(pick(Some(n), account), n);
        }
    }
}
