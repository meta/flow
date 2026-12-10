/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

#[derive(Debug)]
pub enum ErrorStatus {
    NotInstalled { path: String },
    Errored(String),
}

pub(crate) enum Env {
    Extend(Vec<(String, String)>),
}

pub(crate) async fn exec(
    env: Option<Env>,
    cwd: Option<&str>,
    cmd: &str,
    args: &[&str],
) -> Result<String, ErrorStatus> {
    exec_impl(env, cwd, cmd, args, None).await
}

pub(crate) async fn exec_with_deadline(
    env: Option<Env>,
    cwd: Option<&str>,
    cmd: &str,
    args: &[&str],
    deadline: std::time::Instant,
) -> Result<String, ErrorStatus> {
    exec_impl(env, cwd, cmd, args, Some(deadline)).await
}

async fn exec_impl(
    env: Option<Env>,
    cwd: Option<&str>,
    cmd: &str,
    args: &[&str],
    deadline: Option<std::time::Instant>,
) -> Result<String, ErrorStatus> {
    if deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline) {
        return Err(ErrorStatus::Errored(format!("{cmd} exceeded its deadline")));
    }
    let mut command = tokio::process::Command::new(cmd);
    command.kill_on_drop(deadline.is_some());
    command.args(args);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    if let Some(Env::Extend(vars)) = env {
        let mut env_map: std::collections::HashMap<String, String> = std::env::vars().collect();
        for (k, v) in vars {
            env_map.insert(k, v);
        }
        command.envs(env_map);
    }
    let output = match match deadline {
        Some(deadline) => tokio::time::timeout_at(deadline.into(), command.output())
            .await
            .map_err(|_| ErrorStatus::Errored(format!("{cmd} exceeded its deadline")))?,
        None => command.output().await,
    } {
        Ok(output) => output,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let path = std::env::var("PATH").unwrap_or_else(|_| "(not set)".to_string());
            return Err(ErrorStatus::NotInstalled { path });
        }
        Err(e) => {
            return Err(ErrorStatus::Errored(format!(
                "{} failed to execute: {}",
                cmd, e
            )));
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let status = output.status;

    if status.success() {
        return Ok(stdout);
    }
    if status.code() == Some(127) {
        let path = std::env::var("PATH").unwrap_or_else(|_| "(not set)".to_string());
        return Err(ErrorStatus::NotInstalled { path });
    }
    if let Some(code) = status.code() {
        let msg = format!("{} exited code {}, stderr = {:?}", cmd, code, stderr);
        return Err(ErrorStatus::Errored(msg));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            let signal_name = string_of_signal(signal);
            let msg = format!("{} signaled with {} signal", cmd, signal_name);
            return Err(ErrorStatus::Errored(msg));
        }
    }
    let msg = format!("{} terminated abnormally", cmd);
    Err(ErrorStatus::Errored(msg))
}

fn string_of_signal(signal: i32) -> String {
    match signal {
        1 => "SIGHUP".to_string(),
        2 => "SIGINT".to_string(),
        3 => "SIGQUIT".to_string(),
        4 => "SIGILL".to_string(),
        5 => "SIGTRAP".to_string(),
        6 => "SIGABRT".to_string(),
        7 => "SIGBUS".to_string(),
        8 => "SIGFPE".to_string(),
        9 => "SIGKILL".to_string(),
        10 => "SIGUSR1".to_string(),
        11 => "SIGSEGV".to_string(),
        12 => "SIGUSR2".to_string(),
        13 => "SIGPIPE".to_string(),
        14 => "SIGALRM".to_string(),
        15 => "SIGTERM".to_string(),
        _ => format!("signal {}", signal),
    }
}

pub fn split_null_terminated_lines(content: &str) -> Vec<&str> {
    let lines: Vec<&str> = content.split('\x00').collect();
    match lines.last() {
        Some(&"") => lines[..lines.len() - 1].to_vec(),
        _ => lines,
    }
}

#[cfg(test)]
mod deadline_tests {
    use super::*;

    struct Heartbeat(std::path::PathBuf);

    impl Heartbeat {
        fn new() -> Self {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("flow-vcs-deadline-{}-{nonce}", std::process::id()));
            std::fs::create_dir(&path).expect("create test directory");
            Self(path)
        }

        async fn started(&self) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            loop {
                match tokio::fs::read_to_string(self.0.join("heartbeat")).await {
                    Ok(value) if value.trim().parse::<u64>().is_ok_and(|value| value > 1) => return,
                    Ok(_) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => panic!("heartbeat read failed: {err}"),
                }
                assert!(std::time::Instant::now() < deadline, "child did not start");
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }

        async fn stopped(&self) {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let before = tokio::fs::read_to_string(self.0.join("heartbeat"))
                .await
                .expect("child heartbeat");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            let after = tokio::fs::read_to_string(self.0.join("heartbeat"))
                .await
                .expect("child heartbeat");
            assert_eq!(before, after, "cancelled process is still running");
        }

        fn launch(
            &self,
            deadline: std::time::Instant,
        ) -> tokio::task::JoinHandle<Result<String, ErrorStatus>> {
            let executable = std::env::current_exe().expect("test executable");
            let path = self.0.to_string_lossy().into_owned();
            tokio::spawn(async move {
                exec_with_deadline(
                    Some(Env::Extend(vec![(
                        "FLOW_VCS_DEADLINE_TEST_CHILD".to_owned(),
                        path,
                    )])),
                    None,
                    &executable.to_string_lossy(),
                    &[
                        "--exact",
                        "vcs_utils::deadline_tests::deadline_child_process",
                        "--nocapture",
                    ],
                    deadline,
                )
                .await
            })
        }
    }

    impl Drop for Heartbeat {
        fn drop(&mut self) {
            std::fs::write(self.0.join("stop"), "").expect("stop test child if still alive");
            std::fs::remove_dir_all(&self.0).expect("remove test directory");
        }
    }

    #[test]
    fn deadline_child_process() {
        if let Some(path) = std::env::var_os("FLOW_VCS_DEADLINE_TEST_CHILD") {
            let path = std::path::PathBuf::from(path);
            for tick in 0..1500 {
                if path.join("stop").exists() {
                    break;
                }
                std::fs::write(path.join("heartbeat"), tick.to_string()).expect("write heartbeat");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        } else {
            assert!(std::env::var_os("FLOW_VCS_DEADLINE_TEST_CHILD").is_none());
        }
    }

    #[tokio::test]
    async fn deadline_bounds_and_cancels_child_process() {
        let heartbeat = Heartbeat::new();
        let task = heartbeat.launch(std::time::Instant::now() + std::time::Duration::from_secs(2));
        heartbeat.started().await;
        match task.await.expect("deadline task completes") {
            Err(ErrorStatus::Errored(message)) => {
                assert!(message.contains("deadline"), "{message}")
            }
            other => panic!("hung child must time out, got {other:?}"),
        }
        heartbeat.stopped().await;
    }

    #[tokio::test]
    async fn outer_cancellation_terminates_child_before_inner_deadline() {
        let heartbeat = Heartbeat::new();
        let task = heartbeat.launch(std::time::Instant::now() + std::time::Duration::from_secs(10));
        heartbeat.started().await;
        task.abort();
        assert!(task.await.expect_err("outer task cancelled").is_cancelled());
        heartbeat.stopped().await;
    }
}
