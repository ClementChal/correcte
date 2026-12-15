use super::ManagedChild;
use std::{
    env,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn command() -> Command {
    let mut command = Command::new(env::var_os("COMSPEC").expect("Windows command interpreter"));
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

#[test]
fn suspended_child_resumes_inside_its_job() {
    let mut child = ManagedChild::spawn(command().args(["/D", "/C", "exit 37"])).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().unwrap() {
            assert_eq!(status.code(), Some(37));
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("child did not finish");
}

#[test]
fn terminating_a_job_reaps_the_running_child() {
    let mut child =
        ManagedChild::spawn(command().args(["/D", "/C", "ping -n 120 127.0.0.1"])).unwrap();
    assert!(child.try_wait().unwrap().is_none());
    child.terminate_and_wait().unwrap();
    assert!(child.try_wait().unwrap().is_some());
    child.terminate_and_wait().unwrap();
}

#[test]
fn dropping_a_job_terminates_descendants() {
    use std::{fs, os::windows::io::AsRawHandle};
    use windows_sys::Win32::{
        Foundation::WAIT_OBJECT_0,
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };

    let directory = tempfile::tempdir().unwrap();
    let pid_path = directory.path().join("descendant.pid");
    let mut command = Command::new(env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "platform::child_process::windows::tests::descendant_test_parent",
        ])
        .env("CORRECTE_TEST_DESCENDANT_PID", &pid_path)
        .stdout(Stdio::null());
    let parent = ManagedChild::spawn(&mut command).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let descendant = loop {
        if let Some(pid) = fs::read_to_string(&pid_path)
            .ok()
            .and_then(|text| text.parse().ok())
        {
            // SAFETY: OpenProcess looks up the child PID and returns an owned handle.
            let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
            break super::owned_handle(handle).unwrap();
        }
        assert!(
            Instant::now() < deadline,
            "test parent did not report a descendant"
        );
        thread::sleep(Duration::from_millis(10));
    };
    drop(parent);
    // SAFETY: The handle remains open until the wait returns.
    let result = unsafe { WaitForSingleObject(descendant.as_raw_handle(), 5_000) };
    assert_eq!(result, WAIT_OBJECT_0);
}

#[test]
fn descendant_test_parent() {
    if let Some(pid_path) = env::var_os("CORRECTE_TEST_DESCENDANT_PID") {
        let mut descendant = command()
            .args(["/D", "/C", "ping -n 120 127.0.0.1"])
            .spawn()
            .unwrap();
        publish_pid(std::path::Path::new(&pid_path), descendant.id());
        descendant.wait().unwrap();
    }
}

#[test]
fn abrupt_editor_exit_reaps_a_managed_child() {
    assert_abrupt_editor_exit_reaps_child("managed");
}

#[test]
fn abrupt_editor_exit_reaps_a_child_before_its_individual_job_assignment() {
    assert_abrupt_editor_exit_reaps_child("suspended");
}

fn assert_abrupt_editor_exit_reaps_child(mode: &str) {
    use std::{fs, os::windows::io::AsRawHandle};
    use windows_sys::Win32::{
        Foundation::WAIT_OBJECT_0,
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };

    let directory = tempfile::tempdir().unwrap();
    let pid_path = directory.path().join("child.pid");
    let mut supervisor = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "platform::child_process::windows::tests::editor_job_test_supervisor",
        ])
        .env("CORRECTE_TEST_EDITOR_JOB_PID", &pid_path)
        .env("CORRECTE_TEST_EDITOR_JOB_MODE", mode)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let worker = loop {
        if let Some(pid) = fs::read_to_string(&pid_path)
            .ok()
            .and_then(|text| text.parse().ok())
        {
            // SAFETY: OpenProcess looks up the child PID and returns an owned handle.
            let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
            break super::owned_handle(handle);
        }
        if Instant::now() >= deadline {
            break Err(std::io::Error::from(std::io::ErrorKind::TimedOut));
        }
        thread::sleep(Duration::from_millis(10));
    };
    supervisor.kill().unwrap();
    supervisor.wait().unwrap();
    let worker = worker.expect("supervisor did not report a live child");
    // SAFETY: The handle remains open until the wait returns.
    let result = unsafe { WaitForSingleObject(worker.as_raw_handle(), 5_000) };
    assert_eq!(result, WAIT_OBJECT_0);
}

#[test]
fn editor_job_test_supervisor() {
    use std::{os::windows::process::CommandExt, path::Path};
    use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};

    let Some(pid_path) = env::var_os("CORRECTE_TEST_EDITOR_JOB_PID") else {
        return;
    };
    let pid_path = Path::new(&pid_path);
    let mut child_command = command();
    child_command.args(["/D", "/C", "ping -n 120 127.0.0.1"]);
    if env::var("CORRECTE_TEST_EDITOR_JOB_MODE").unwrap() == "managed" {
        let child = ManagedChild::spawn(&mut child_command).unwrap();
        publish_pid(pid_path, child.id());
        thread::park_timeout(Duration::from_secs(15));
        drop(child);
    } else {
        super::ensure_editor_job().unwrap();
        let mut child = child_command
            .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        publish_pid(pid_path, child.id());
        thread::park_timeout(Duration::from_secs(15));
        child.kill().unwrap();
        child.wait().unwrap();
    }
}

fn publish_pid(path: &std::path::Path, pid: u32) {
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, pid.to_string()).unwrap();
    std::fs::rename(temporary, path).unwrap();
}
