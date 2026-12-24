//! The limit on a renderer's threads. Without the test harness, which runs a test on a second
//! thread: a renderer locks itself down while it has one.
#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
fn main() {}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn main() {
    use std::os::unix::{fs::PermissionsExt, process::CommandExt};
    use std::process::Command;

    const CHILD: &str = "LODE_SANDBOX_TEST_CHILD";
    let most = lode_sandbox::MAX_THREADS as usize;
    if std::env::var_os(CHILD).is_some() {
        let limited = lode_sandbox::install().unwrap().threads;
        // This thread counts too.
        let expected = if limited { most - 1 } else { most + 50 };
        assert_eq!(started(most + 50), expected, "limited: {limited}");
        // Those that ended make room.
        assert_eq!(started(8), 8);
        println!("limited: {limited}");
        return;
    }
    let run = |command: &mut Command| {
        let out = command.env(CHILD, "1").current_dir("/").output()?;
        assert!(out.status.success(), "{out:?}");
        print!("{}", String::from_utf8_lossy(&out.stdout));
        Ok::<_, std::io::Error>(())
    };
    let program = std::env::current_exe().unwrap();
    run(&mut Command::new(&program)).unwrap();
    // The superuser has no limit, so it lets another user try. Anyone else may not.
    let copy = std::env::temp_dir().join(format!("lode-threads-{}", std::process::id()));
    std::fs::copy(&program, &copy).unwrap();
    std::fs::set_permissions(&copy, PermissionsExt::from_mode(0o755)).unwrap();
    let other = run(Command::new(&copy).uid(65534));
    println!("as another user: {other:?}");
    std::fs::remove_file(copy).unwrap();
}

/// How many threads can be started, up to `most`, while all of them live.
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn started(most: usize) -> usize {
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().unwrap();
    let waiting: Vec<_> = (0..most)
        .map_while(|_| {
            let gate = gate.clone();
            let thread = std::thread::Builder::new().stack_size(64 << 10);
            thread.spawn(move || drop(gate.read())).ok()
        })
        .collect();
    drop(closed);
    let started = waiting.len();
    waiting.into_iter().for_each(|t| t.join().unwrap());
    started
}
