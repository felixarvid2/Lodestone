//! Linux renderer lockdown. Call once at process entry, before receiving any
//! document or starting any worker. Never continue on a seccomp failure.
#[derive(Debug, Clone, Copy)]
pub struct Protection {
    pub landlock: bool,
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub use linux::install;

#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
pub fn install() -> Result<Protection, String> {
    Err("isolated rendering requires Linux x86-64 or AArch64".into())
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod linux {
    use super::*;
    use landlock::{ABI, Access, AccessFs, AccessNet, Ruleset, RulesetAttr, RulesetStatus};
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

    pub fn install() -> Result<Protection, String> {
        let bpf = program()?;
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
        })
    }
}
