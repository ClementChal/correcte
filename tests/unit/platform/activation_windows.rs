use super::{Identity, can_retry_launch, connect, listen_or_activate_at, wide};
use std::{
    env,
    process::{self, Command, Stdio},
    sync::Barrier,
    thread,
    time::{Duration, Instant},
};

fn test_pipe(label: &str) -> String {
    format!(r"\\.\pipe\Correcte-test-{}-{label}", process::id())
}

#[test]
fn simultaneous_launches_produce_one_listener_and_coalesce_requests() {
    let identity = Identity::current().unwrap();
    let name = test_pipe("simultaneous");
    let barrier = Barrier::new(10);
    let listeners = thread::scope(|scope| {
        let handles = (0..10)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    listen_or_activate_at(&name, &identity).unwrap()
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().unwrap())
            .collect::<Vec<_>>()
    });
    let [listener] = listeners.as_slice() else {
        panic!("expected exactly one listener");
    };
    assert!(listener.activation_pending().unwrap());
    assert!(!listener.activation_pending().unwrap());
}

#[test]
fn disconnected_client_does_not_activate_or_block_the_next_launch() {
    let identity = Identity::current().unwrap();
    let name = test_pipe("disconnect");
    let listener = listen_or_activate_at(&name, &identity).unwrap().unwrap();
    drop(connect(&wide(&name)).unwrap());
    assert!(!listener.activation_pending().unwrap());
    assert!(listen_or_activate_at(&name, &identity).unwrap().is_none());
    assert!(listener.activation_pending().unwrap());
}

#[test]
fn abrupt_exit_releases_the_exclusive_pipe() {
    let name = test_pipe("abrupt");
    let mut server = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "platform::activation::windows::tests::activation_test_server",
        ])
        .env("CORRECTE_TEST_ACTIVATION_PIPE", &name)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let identity = Identity::current().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let pipe = loop {
        if let Ok(pipe) = connect(&wide(&name)) {
            break pipe;
        }
        assert!(Instant::now() < deadline, "test server did not start");
        thread::sleep(Duration::from_millis(10));
    };
    let pid = identity.verified_server(&pipe).unwrap().pid();
    server.kill().unwrap();
    server.wait().unwrap();
    drop(server);
    let stale = identity.verified_server_at_pid(&pipe, pid).err().unwrap();
    assert_eq!(stale.kind(), std::io::ErrorKind::ConnectionAborted);
    assert!(can_retry_launch(&stale));
    assert!(!can_retry_launch(&std::io::Error::from(
        std::io::ErrorKind::PermissionDenied
    )));
    drop(pipe);
    assert!(listen_or_activate_at(&name, &identity).unwrap().is_some());
}

#[test]
fn activation_test_server() {
    if let Ok(name) = env::var("CORRECTE_TEST_ACTIVATION_PIPE") {
        let identity = Identity::current().unwrap();
        let _listener = listen_or_activate_at(&name, &identity).unwrap().unwrap();
        thread::park_timeout(Duration::from_secs(15));
    }
}
