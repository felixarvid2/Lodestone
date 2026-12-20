//! Exercise the real kernel boundary in a disposable subprocess.
#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
use std::{fs, net::TcpListener, process::Command};

fn verify() {
    assert!(fs::File::open("/dev/null").is_err());
    assert!(
        fs::OpenOptions::new()
            .write(true)
            .open("/dev/null")
            .is_err()
    );
    assert!(TcpListener::bind("127.0.0.1:0").is_err());
    assert!(std::os::unix::net::UnixStream::pair().is_err());
    assert!(Command::new("/bin/true").status().is_err());
}
#[test]
fn kernel_and_descendants() {
    if std::env::var_os("LODE_SANDBOX_TEST_CHILD").is_some() {
        assert!(fs::File::open("/dev/null").is_ok());
        lode_sandbox::install().unwrap();
        verify();
        std::thread::spawn(verify).join().unwrap();
        return;
    }
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "kernel_and_descendants", "--nocapture"])
        .env("LODE_SANDBOX_TEST_CHILD", "1")
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");
}
