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

/// Runs the test `name` of this file again in a process of its own.
fn alone(name: &str, body: fn()) {
    if std::env::var_os("LODE_SANDBOX_TEST_CHILD").is_some() {
        return body();
    }
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("LODE_SANDBOX_TEST_CHILD", "1")
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");
}

#[test]
fn a_network_service_has_the_network_and_nothing_of_the_user() {
    alone(
        "a_network_service_has_the_network_and_nothing_of_the_user",
        || {
            // This program itself is a file of the user.
            let secret = std::env::current_exe().unwrap();
            assert!(fs::File::open(&secret).is_ok());
            let landlock = lode_sandbox::confine_service().unwrap().landlock;
            let check = move || {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                let port = listener.local_addr().unwrap().port();
                std::net::TcpStream::connect(("localhost", port)).unwrap();
                assert!(fs::read("/etc/hosts").is_ok());
                assert!(std::os::unix::net::UnixDatagram::unbound().is_err());
                assert!(Command::new("/bin/true").status().is_err());
                if landlock {
                    assert!(fs::File::open(&secret).is_err());
                    let new = std::env::temp_dir().join("lode-sandbox-new");
                    assert!(fs::File::create(new).is_err());
                    assert!(fs::read_dir("/").is_err());
                }
            };
            std::thread::spawn(check).join().unwrap();
        },
    );
}
