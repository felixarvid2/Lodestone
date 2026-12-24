//! Linux renderer lockdown. Call once at process entry, before receiving any
//! document or starting any worker. Never continue on a seccomp failure.
//!
//! [`confine_service`] is the weaker one of the network services, which need sockets, the
//! resolver's settings and the certificates of the system, and nothing else of the user's.
#[derive(Debug, Clone, Copy)]
pub struct Protection {
    pub landlock: bool,
    /// The kernel holds the process to [`MAX_THREADS`]. Else whoever started it has to watch.
    pub threads: bool,
}

/// Most threads of a renderer at a time. A page uses a few tens: the engine's own, and those of
/// its workers.
pub const MAX_THREADS: u64 = 512;

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub use linux::{confine_service, install};

#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
pub fn install() -> Result<Protection, String> {
    Err("isolated rendering requires Linux x86-64 or AArch64".into())
}

#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
pub fn confine_service() -> Result<Protection, String> {
    install()
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod linux {
    use super::*;
    use landlock::{
        ABI, Access, AccessFs, AccessNet, Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus,
        Scope, path_beneath_rules,
    };
    use rustix::process::{self, Resource, Rlimit};
    use seccompiler::{
        BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
        SeccompRule,
    };
    use std::collections::BTreeMap;

    fn error(e: impl std::fmt::Display) -> String {
        format!("renderer sandbox: {e}")
    }
    fn limit(resource: Resource, n: u64) -> Result<(), String> {
        let old = process::getrlimit(resource);
        let max = old.maximum.unwrap_or(n).min(n);
        process::setrlimit(
            resource,
            Rlimit {
                current: Some(old.current.unwrap_or(max).min(max)),
                maximum: Some(max),
            },
        )
        .map_err(error)
    }
    /// Limits the threads of this process, which has one so far. The kernel counts all processes
    /// of a user together, but in a user namespace of its own a process counts alone (Linux
    /// 5.14). Whether it does is tried out: not so on older kernels, for the superuser, and where
    /// new namespaces are denied.
    fn limit_threads() -> bool {
        #[expect(deprecated, reason = "sound for all flags but CLONE_FILES")]
        let own = rustix::thread::unshare(rustix::thread::UnshareFlags::NEWUSER);
        if own.is_err() {
            return false;
        }
        // The namespace gives rights within it. None is needed.
        let none = rustix::thread::CapabilitySet::empty();
        let _ = rustix::thread::set_capabilities(
            None,
            rustix::thread::CapabilitySets {
                effective: none,
                permitted: none,
                inheritable: none,
            },
        );
        let old = process::getrlimit(Resource::Nproc);
        let set = |current, maximum| {
            process::setrlimit(Resource::Nproc, Rlimit { current, maximum }).is_ok()
        };
        let starts = || {
            let thread = std::thread::Builder::new().spawn(|| ());
            thread.is_ok_and(|t| t.join().is_ok())
        };
        let max = Some(old.maximum.map_or(MAX_THREADS, |m| m.min(MAX_THREADS)));
        let alone = set(Some(1), old.maximum) && !starts() && set(max, old.maximum) && starts();
        if alone && set(max, max) {
            return true;
        }
        set(old.current, old.maximum);
        false
    }
    fn rule(args: &[(u8, u64, u64)]) -> Result<SeccompRule, String> {
        let tests = args
            .iter()
            .map(|&(i, mask, value)| {
                SeccompCondition::new(
                    i,
                    SeccompCmpArgLen::Qword,
                    SeccompCmpOp::MaskedEq(mask),
                    value,
                )
                .map_err(error)
            })
            .collect::<Result<Vec<_>, _>>()?;
        SeccompRule::new(tests).map_err(error)
    }
    fn program() -> Result<BpfProgram, String> {
        use libc::*;
        // No path, socket, device, fd transfer, process control, executable
        // memory or namespace operations. Inherited descriptors other than
        // the IPC pipes cannot be used, even as the backing of a mapping.
        let mut calls: BTreeMap<i64, Vec<SeccompRule>> = [
            SYS_exit,
            SYS_exit_group,
            SYS_rt_sigaction,
            SYS_rt_sigprocmask,
            SYS_rt_sigreturn,
            SYS_sigaltstack,
            SYS_futex,
            SYS_sched_yield,
            SYS_clock_gettime,
            SYS_clock_nanosleep,
            SYS_nanosleep,
            SYS_gettimeofday,
            SYS_getpid,
            SYS_gettid,
            SYS_getrandom,
            SYS_brk,
            SYS_munmap,
            SYS_mremap,
            SYS_madvise,
            SYS_set_robust_list,
            SYS_set_tid_address,
            SYS_rseq,
            SYS_sched_getaffinity,
            SYS_restart_syscall,
        ]
        .into_iter()
        .map(|n| (n, vec![]))
        .collect();
        for n in [SYS_read, SYS_readv] {
            calls.insert(n, vec![rule(&[(0, u64::MAX, 0)])?]);
        }
        for n in [SYS_write, SYS_writev] {
            calls.insert(
                n,
                vec![rule(&[(0, u64::MAX, 1)])?, rule(&[(0, u64::MAX, 2)])?],
            );
        }
        let no_exec = (2, PROT_EXEC as u64, 0);
        calls.insert(SYS_mprotect, vec![rule(&[no_exec])?]);
        calls.insert(
            SYS_mmap,
            vec![rule(&[
                no_exec,
                (
                    3,
                    (MAP_ANONYMOUS | MAP_PRIVATE | MAP_SHARED) as u64,
                    (MAP_ANONYMOUS | MAP_PRIVATE) as u64,
                ),
            ])?],
        );
        // glibc retries clone3 with clone on ENOSYS. Accept a pthread only.
        let flags = CLONE_VM
            | CLONE_FS
            | CLONE_FILES
            | CLONE_SIGHAND
            | CLONE_THREAD
            | CLONE_SYSVSEM
            | CLONE_SETTLS
            | CLONE_PARENT_SETTID
            | CLONE_CHILD_CLEARTID;
        calls.insert(SYS_clone, vec![rule(&[(0, u64::MAX, flags as u64)])?]);
        // pthread_getattr_np queries the calling process's stack limit.
        calls.insert(
            SYS_prlimit64,
            vec![rule(&[(0, u64::MAX, 0), (2, u64::MAX, 0)])?],
        );
        let arch = std::env::consts::ARCH.try_into().map_err(error)?;
        SeccompFilter::new(
            calls,
            SeccompAction::Errno(ENOSYS as u32),
            SeccompAction::Allow,
            arch,
        )
        .map_err(error)?
        .try_into()
        .map_err(error)
    }

    /// What a network service reads: the resolver's settings and name service modules, and the
    /// certificates. `/run` has what `/etc/resolv.conf` often links to.
    const SERVICE_READS: [&str; 11] = [
        "/etc",
        "/usr",
        "/lib",
        "/lib64",
        "/nix/store",
        "/run/systemd/resolve",
        "/run/resolvconf",
        "/run/NetworkManager",
        "/run/connman",
        "/var/lib/ca-certificates",
        "/dev/urandom",
    ];

    /// Calls that a network service never makes and that would reach other processes or widen
    /// what it may do.
    fn service_program() -> Result<BpfProgram, String> {
        use libc::*;
        let mut calls: BTreeMap<i64, Vec<SeccompRule>> = [
            SYS_execve,
            SYS_execveat,
            SYS_ptrace,
            SYS_process_vm_readv,
            SYS_process_vm_writev,
            SYS_pidfd_open,
            SYS_pidfd_getfd,
            SYS_io_uring_setup,
            SYS_bpf,
            SYS_perf_event_open,
            SYS_userfaultfd,
            SYS_unshare,
            SYS_setns,
            SYS_mount,
            SYS_umount2,
            SYS_pivot_root,
            SYS_chroot,
            SYS_add_key,
            SYS_request_key,
            SYS_keyctl,
        ]
        .into_iter()
        .map(|n| (n, vec![]))
        .collect();
        // Only the internet, and netlink, where the resolver asks which addresses this machine
        // has. Local sockets lead to the display server, the session bus and agents that hold
        // keys. The resolver does without its caching daemons.
        let other = [AF_INET, AF_INET6, AF_NETLINK]
            .map(|family| {
                let (int, not) = (SeccompCmpArgLen::Dword, SeccompCmpOp::Ne);
                SeccompCondition::new(0, int, not, family as u64).map_err(error)
            })
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
        calls.insert(SYS_socket, vec![SeccompRule::new(other).map_err(error)?]);
        let arch = std::env::consts::ARCH.try_into().map_err(error)?;
        SeccompFilter::new(
            calls,
            SeccompAction::Allow,
            SeccompAction::Errno(EPERM as u32),
            arch,
        )
        .map_err(error)?
        .try_into()
        .map_err(error)
    }

    /// The lockdown of a process that parses what servers send: no new programs, no writes to
    /// files, no reads of the user's files, and no local sockets. The network stays open.
    pub fn confine_service() -> Result<Protection, String> {
        let bpf = service_program()?;
        limit(Resource::Core, 0)?;
        limit(Resource::Fsize, 0)?;
        process::set_dumpable_behavior(process::DumpableBehavior::NotDumpable).map_err(error)?;
        rustix::thread::set_no_new_privs(true).map_err(error)?;
        let reads = AccessFs::ReadFile | AccessFs::ReadDir;
        let ll = Ruleset::default()
            .handle_access(AccessFs::from_all(ABI::V6))
            .and_then(|r| r.scope(Scope::from_all(ABI::V6)))
            .and_then(|r| r.create())
            .and_then(|r| r.add_rules(path_beneath_rules(SERVICE_READS, reads)))
            .and_then(|r| r.restrict_self())
            .map_err(error)?;
        seccompiler::apply_filter_all_threads(&bpf).map_err(error)?;
        Ok(Protection {
            landlock: ll.ruleset != RulesetStatus::NotEnforced,
            threads: false,
        })
    }

    pub fn install() -> Result<Protection, String> {
        let bpf = program()?;
        let threads = limit_threads();
        limit(Resource::As, 2 << 30)?;
        limit(Resource::Nofile, 32)?;
        limit(Resource::Core, 0)?;
        limit(Resource::Fsize, 0)?;
        process::set_dumpable_behavior(process::DumpableBehavior::NotDumpable).map_err(error)?;
        rustix::thread::set_no_new_privs(true).map_err(error)?;
        // An empty allowlist denies all handled rights. Landlock is an
        // additional layer. Kernels without the LSM still get the exact same
        // mandatory syscall filter.
        let ll = Ruleset::default()
            .handle_access(AccessFs::from_all(ABI::V6))
            .and_then(|r| r.handle_access(AccessNet::from_all(ABI::V6)))
            .and_then(|r| r.create())
            .and_then(|r| r.restrict_self())
            .map_err(error)?;
        seccompiler::apply_filter_all_threads(&bpf).map_err(error)?;
        Ok(Protection {
            landlock: ll.ruleset != RulesetStatus::NotEnforced,
            threads,
        })
    }
}
