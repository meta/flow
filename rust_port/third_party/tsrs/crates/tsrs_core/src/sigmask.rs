// The signal mask of child processes. Go's runtime starts every child with the signal mask the process started with
// (the fork hook's msigrestore in runtime/proc.go). The command line blocks SIGINT and SIGTERM in every thread so
// that one thread takes them with sigwait (tsrs_cli signals.rs), and a child inherits the mask of the thread that
// starts it, so each spawn unblocks them again.

#[cfg(unix)]
use std::sync::atomic::{AtomicU64, Ordering};

// One bit per signal number the process blocked in every thread that was not blocked when it started.
#[cfg(unix)]
static BLOCKED_BY_PROCESS: AtomicU64 = AtomicU64::new(0);

/// Records that this process blocks `signals` in every thread although they were not blocked when it started.
#[cfg(unix)]
pub fn blocked_by_process(signals: &[i32]) {
    let bits = signals
        .iter()
        .filter(|&&sig| (1..64).contains(&sig))
        .fold(0, |bits, &sig| bits | (1u64 << sig));
    // Set at startup, before any child is spawned; nothing is published through it.
    BLOCKED_BY_PROCESS.fetch_or(bits, Ordering::Relaxed);
}

/// Makes `command` start its child with the signal mask the process started with.
#[cfg_attr(
    not(unix),
    expect(clippy::needless_pass_by_ref_mut, reason = "only Unix has signal masks to restore")
)]
pub fn restore_in_child(command: &mut std::process::Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;

        // See `blocked_by_process`.
        let bits = BLOCKED_BY_PROCESS.load(Ordering::Relaxed);
        if bits == 0 {
            return;
        }
        // SAFETY: between fork and exec the closure calls only sigemptyset, sigaddset and sigprocmask, which are
        // async-signal-safe and change only the child's own signal mask.
        unsafe {
            command.pre_exec(move || {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&raw mut set);
                for sig in 1..64 {
                    if bits & (1u64 << sig) != 0 {
                        libc::sigaddset(&raw mut set, sig);
                    }
                }
                libc::sigprocmask(libc::SIG_UNBLOCK, &raw const set, std::ptr::null_mut());
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    let _ = command;
}
