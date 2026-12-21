//! Startup policy shared by the binaries that use mimalloc as their global allocator.

/// Restores transparent huge pages for the arena after mimalloc's startup constructor disables them.
/// Call at the start of each mimalloc binary's `main`, before spawning worker threads.
#[cfg(all(target_os = "linux", not(miri)))]
pub fn init_mimalloc() {
    // mimalloc-safe's `no_thp` feature sets `allow_thp = 0`, which disables THP for the whole process in
    // `_mi_prim_mem_init`. Keep that allocator option to avoid huge-page amplification on its heap, but
    // restore THP for the arena's `MADV_HUGEPAGE` chunks (notes/mem-no-thp.md). An explicit environment
    // override keeps mimalloc's choice.
    if std::env::var_os("MIMALLOC_ALLOW_THP").is_some() {
        return;
    }
    let zero: libc::c_ulong = 0;
    // SAFETY: PR_SET_THP_DISABLE takes integer arguments only and changes nothing but this process's THP flag.
    unsafe { libc::prctl(libc::PR_SET_THP_DISABLE, zero, zero, zero, zero) };
}

/// Restarts a lint run once with `MIMALLOC_ALLOW_THP=1` so that mimalloc's heap gets transparent huge pages too.
///
/// mimalloc reads its options in a constructor that runs before `main`, so the heap policy can only change by executing
/// this binary again with the variable set; the process keeps its id, arguments and standard streams. A lint run keeps
/// what it allocates until it exits, so the per-thread huge-page waste of notes/mem-no-thp.md costs it less than the
/// page faults it saves. Does nothing when `MIMALLOC_ALLOW_THP` is already set, which also stops the restarted process
/// from restarting again, or with `TSRS_LINT_HUGE_PAGES=0`. If the exec fails, the run continues on a 4 KiB-page heap.
///
/// Call right after `init_mimalloc`, which clears the THP-disable flag that the exec would otherwise carry over, and
/// before reading standard input or spawning threads.
#[cfg(all(target_os = "linux", not(miri)))]
pub fn restart_lint_with_huge_heap_pages() {
    use std::os::unix::process::CommandExt;
    if std::env::var_os("MIMALLOC_ALLOW_THP").is_some()
        || std::env::var_os("TSRS_LINT_HUGE_PAGES").is_some_and(|value| value == "0")
    {
        return;
    }
    let mut args = std::env::args_os();
    let Some(program) = args.next() else { return };
    // `/proc/self/exe` still opens this binary if an update has replaced its file since the process started.
    let _ = std::process::Command::new("/proc/self/exe")
        .arg0(program)
        .args(args)
        .env("MIMALLOC_ALLOW_THP", "1")
        .exec();
}

/// Transparent huge pages for every arena chunk of a one-shot lint run (`tsrs --lint`, `tsrs-lint`).
///
/// A lint run keeps what it parses until it exits, so region slabs get the huge-page advice of large thread-arena
/// chunks (`reserve::advise_huge_slabs`). `TSRS_LINT_HUGE_PAGES=0` keeps 4 KiB slabs. Call before the run allocates.
pub fn huge_pages_for_lint() {
    #[cfg(all(target_os = "linux", compressed_ptrs))]
    if std::env::var_os("TSRS_LINT_HUGE_PAGES").is_none_or(|value| value != "0") {
        crate::reserve::advise_huge_slabs();
    }
}
