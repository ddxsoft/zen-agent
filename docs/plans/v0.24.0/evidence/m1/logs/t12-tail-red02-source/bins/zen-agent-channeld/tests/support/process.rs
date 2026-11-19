//! Only owned test children: private hidden Windows consoles, bounded probes,
//! native signals, and forced termination solely as failure cleanup.
#![allow(dead_code)]
use anyhow::{ensure, Context, Result};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub fn address() -> Result<String> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .to_string())
}
pub fn http() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_millis(80))
        .timeout(Duration::from_secs(5))
        .build()?)
}
pub fn write_config(
    path: &Path,
    endpoint: &str,
    health: &str,
    webhook: &str,
    secret_ref: &str,
    mail: bool,
) -> Result<()> {
    let quote = |s: &str| serde_json::to_string(s).unwrap();
    std::fs::write(
        path,
        format!(
            r#"
[service]
grpc_endpoint = {}
channel_bridge_secret_ref = {}
connect_timeout_ms = 300
request_timeout_ms = 2000
[health]
enabled = true
listen_addr = {}
[feishu_webhook]
enabled = {}
listen_addr = {}
path = "/webhook/feishu"
[email_poll]
enabled = {mail}
interval_ms = 50
checkpoint_path = {}
[supervision]
initial_backoff_ms = 25
max_backoff_ms = 100
health_log_interval_ms = 50
"#,
            quote(endpoint),
            quote(secret_ref),
            quote(health),
            !mail,
            quote(webhook),
            quote(&path.with_extension("cursor").to_string_lossy())
        ),
    )?;
    Ok(())
}
pub async fn check_config(exe: &Path, config: &Path) -> Result<serde_json::Value> {
    let output = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::process::Command::new(exe)
            .args(["check-config", "--config"])
            .arg(config)
            .kill_on_drop(true)
            .output(),
    )
    .await??;
    ensure!(
        output.status.success(),
        "check-config failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}
pub struct Process {
    #[cfg(windows)]
    handle: isize,
    #[cfg(not(windows))]
    child: std::process::Child,
    pub pid: u32,
    stdout: PathBuf,
    stderr: PathBuf,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
    fn GetExitCodeProcess(handle: isize, code: *mut u32) -> i32;
    fn TerminateProcess(handle: isize, code: u32) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn SetConsoleCtrlHandler(handler: *const std::ffi::c_void, add: i32) -> i32;
}

#[cfg(windows)]
#[test]
fn native_console_spawn_helper() -> Result<()> {
    if std::env::var_os("T44_NATIVE_START").is_none() {
        return Ok(());
    }
    let exe = PathBuf::from(std::env::var_os("T44_START_EXE").context("missing owned executable")?);
    let config =
        PathBuf::from(std::env::var_os("T44_START_CONFIG").context("missing owned config")?);
    let logs = PathBuf::from(std::env::var_os("T44_START_LOGS").context("missing owned logs")?);
    let child = Process::start(&exe, &config, &logs)?;
    std::fs::write(logs.join("owned.pid"), child.pid.to_string())?;
    // Parent opens its own handle; exiting this isolated launcher must not run
    // the failure-cleanup Drop for the successfully handed-off child.
    std::mem::forget(child);
    Ok(())
}

impl Process {
    pub fn start(exe: &Path, config: &Path, logs: &Path) -> Result<Self> {
        std::fs::create_dir_all(logs)?;
        let stdout = logs.join("stdout.log");
        let stderr = logs.join("stderr.log");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
                PROCESS_TERMINATE,
            };
            if std::env::var_os("T44_NATIVE_START").is_none() {
                // The terminal runner can inherit CTRL_C ignore into libtest.
                // Reset it only in an isolated launcher, never in the test
                // parent's console or the developer's terminal.
                let mut launcher = std::process::Command::new(std::env::current_exe()?)
                    .args([
                        "--exact",
                        "owned_process::native_console_spawn_helper",
                        "--nocapture",
                    ])
                    .env("T44_NATIVE_START", "1")
                    .env("T44_START_EXE", exe)
                    .env("T44_START_CONFIG", config)
                    .env("T44_START_LOGS", logs)
                    .creation_flags(0x08000000)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::fs::File::create(logs.join("launcher.log"))?)
                    .stderr(std::fs::File::create(logs.join("launcher-error.log"))?)
                    .spawn()?;
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                loop {
                    if let Some(status) = launcher.try_wait()? {
                        ensure!(
                            status.success(),
                            "owned launcher failed: {} {}",
                            std::fs::read_to_string(logs.join("launcher.log")).unwrap_or_default(),
                            std::fs::read_to_string(logs.join("launcher-error.log"))
                                .unwrap_or_default()
                        );
                        break;
                    }
                    if std::time::Instant::now() >= deadline {
                        let _ = launcher.kill();
                        let _ = launcher.wait();
                        anyhow::bail!("owned launcher deadline");
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                let pid = std::fs::read_to_string(logs.join("owned.pid"))?.parse()?;
                let handle = unsafe {
                    OpenProcess(
                        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE,
                        0,
                        pid,
                    )
                };
                ensure!(
                    !handle.is_null(),
                    "owned child handle: {}",
                    std::io::Error::last_os_error()
                );
                return Ok(Self {
                    handle: handle as isize,
                    pid,
                    stdout,
                    stderr,
                });
            }
            std::env::remove_var("T44_NATIVE_START");
            ensure!(
                unsafe { SetConsoleCtrlHandler(std::ptr::null(), 0) } != 0,
                "launcher Ctrl+C reset: {}",
                std::io::Error::last_os_error()
            );
        }
        let out = std::fs::File::create(&stdout)?;
        let err = std::fs::File::create(&stderr)?;
        #[cfg(windows)]
        {
            use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
            use windows_sys::Win32::{
                Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT},
                System::Threading::{
                    CreateProcessW, CREATE_NEW_CONSOLE, PROCESS_INFORMATION, STARTF_USESHOWWINDOW,
                    STARTF_USESTDHANDLES, STARTUPINFOW,
                },
            };
            let executable: Vec<_> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
            // Windows filenames cannot contain quotes; these two arguments end
            // in filenames, so quoting cannot consume a trailing path separator.
            let mut command: Vec<_> = format!(
                "\"{}\" serve --config \"{}\"",
                exe.display(),
                config.display()
            )
            .encode_utf16()
            .chain(Some(0))
            .collect();
            ensure!(
                !executable[..executable.len() - 1].contains(&0)
                    && !command[..command.len() - 1].contains(&0),
                "NUL in child path"
            );
            let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
            startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
            startup.dwFlags = STARTF_USESHOWWINDOW | STARTF_USESTDHANDLES;
            startup.wShowWindow = 0; // SW_HIDE: never open an interactive window.
            startup.hStdOutput = out.as_raw_handle();
            startup.hStdError = err.as_raw_handle();
            let mut info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
            unsafe {
                ensure!(
                    SetHandleInformation(
                        out.as_raw_handle(),
                        HANDLE_FLAG_INHERIT,
                        HANDLE_FLAG_INHERIT
                    ) != 0
                        && SetHandleInformation(
                            err.as_raw_handle(),
                            HANDLE_FLAG_INHERIT,
                            HANDLE_FLAG_INHERIT
                        ) != 0,
                    "log handle inheritance: {}",
                    std::io::Error::last_os_error()
                );
                ensure!(
                    CreateProcessW(
                        executable.as_ptr(),
                        command.as_mut_ptr(),
                        std::ptr::null(),
                        std::ptr::null(),
                        1,
                        CREATE_NEW_CONSOLE,
                        std::ptr::null(),
                        std::ptr::null(),
                        &startup,
                        &mut info
                    ) != 0,
                    "owned child start: {}",
                    std::io::Error::last_os_error()
                );
                CloseHandle(info.hThread as isize);
            }
            Ok(Self {
                handle: info.hProcess as isize,
                pid: info.dwProcessId,
                stdout,
                stderr,
            })
        }
        #[cfg(not(windows))]
        {
            let child = std::process::Command::new(exe)
                .args(["serve", "--config"])
                .arg(config)
                .env("NO_COLOR", "1")
                .stdin(std::process::Stdio::null())
                .stdout(out)
                .stderr(err)
                .spawn()?;
            Ok(Self {
                pid: child.id(),
                child,
                stdout,
                stderr,
            })
        }
    }
    pub fn logs(&self) -> String {
        format!(
            "{}\n{}",
            std::fs::read_to_string(&self.stdout).unwrap_or_default(),
            std::fs::read_to_string(&self.stderr).unwrap_or_default()
        )
    }
    fn exit_code(&mut self) -> Result<Option<u32>> {
        #[cfg(windows)]
        unsafe {
            match WaitForSingleObject(self.handle, 0) {
                258 => Ok(None),
                0 => {
                    let mut code = 0;
                    ensure!(
                        GetExitCodeProcess(self.handle, &mut code) != 0,
                        "child status unavailable"
                    );
                    Ok(Some(code))
                }
                _ => anyhow::bail!("child wait failed"),
            }
        }
        #[cfg(not(windows))]
        {
            Ok(self
                .child
                .try_wait()?
                .map(|s| s.code().unwrap_or(-1) as u32))
        }
    }
    pub fn running(&mut self) -> Result<()> {
        ensure!(
            self.exit_code()?.is_none(),
            "owned child exited before readiness: {}",
            self.logs()
        );
        Ok(())
    }
    pub async fn health(
        &mut self,
        address: &str,
        status: u16,
        state: &str,
    ) -> Result<serde_json::Value> {
        let client = http()?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
        let mut last = String::new();
        loop {
            self.running()?;
            if let Ok(reply) = client
                .get(format!("http://{address}/health"))
                .timeout(Duration::from_millis(300))
                .send()
                .await
            {
                let actual = reply.status().as_u16();
                last = reply.text().await?;
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&last) {
                    if actual == status && value["service_connection_state"] == state {
                        return Ok(value);
                    }
                }
            }
            ensure!(
                tokio::time::Instant::now() < deadline,
                "health deadline; last={last}; logs={}",
                self.logs()
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
    pub async fn stop(&mut self, signal: &str) -> Result<()> {
        self.running()?;
        #[cfg(windows)]
        {
            ensure!(
                signal == "INT",
                "Windows test supports native Console Ctrl+C only"
            );
            use std::os::windows::process::CommandExt;
            let script = r#"
$ErrorActionPreference='Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class T44Console {
 [DllImport("kernel32.dll")] public static extern bool FreeConsole();
 [DllImport("kernel32.dll",SetLastError=true)] public static extern bool AttachConsole(uint pid);
 [DllImport("kernel32.dll")] public static extern uint GetConsoleProcessList(uint[] ids,uint size);
 [DllImport("kernel32.dll")] public static extern bool SetConsoleCtrlHandler(IntPtr handler,bool add);
 [DllImport("kernel32.dll")] public static extern bool GenerateConsoleCtrlEvent(uint kind,uint group);
}
'@
[void][T44Console]::FreeConsole()
if(-not [T44Console]::AttachConsole([uint32]$env:T44_OWNED_PID)){throw 'owned_console_unavailable'}
try {
 $ids=New-Object uint32[] 16
 $count=[T44Console]::GetConsoleProcessList($ids,16)
 if($count -ne 2 -or $ids[0..($count-1)] -notcontains [uint32]$env:T44_OWNED_PID -or $ids[0..($count-1)] -notcontains [uint32]$PID){throw 'console_not_isolated'}
 if(-not [T44Console]::SetConsoleCtrlHandler([IntPtr]::Zero,$true)){throw 'helper_handler'}
 if(-not [T44Console]::GenerateConsoleCtrlEvent(0,0)){throw 'native_ctrl_c_failed'}
 Start-Sleep -Milliseconds 100
} finally {[void][T44Console]::FreeConsole()}
"#;
            let mut command = tokio::process::Command::new(
                PathBuf::from(std::env::var_os("SystemRoot").context("SystemRoot absent")?)
                    .join("System32/WindowsPowerShell/v1.0/powershell.exe"),
            );
            command.as_std_mut().creation_flags(0x08000000); // CREATE_NO_WINDOW
            let output = tokio::time::timeout(
                Duration::from_secs(15),
                command
                    .args(["-NoProfile", "-NonInteractive", "-Command", script])
                    .env("T44_OWNED_PID", self.pid.to_string())
                    .kill_on_drop(true)
                    .output(),
            )
            .await??;
            ensure!(
                output.status.success(),
                "native Ctrl+C helper: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        #[cfg(unix)]
        {
            extern "C" {
                fn kill(pid: i32, signal: i32) -> i32;
            }
            let signal = match signal {
                "INT" => 2,
                "TERM" => 15,
                _ => anyhow::bail!("unsupported test signal"),
            };
            ensure!(
                unsafe { kill(self.pid as i32, signal) } == 0,
                "owned signal failed: {}",
                std::io::Error::last_os_error()
            );
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
        loop {
            if let Some(code) = self.exit_code()? {
                ensure!(
                    code == 0,
                    "native shutdown exit={code}; logs={}",
                    self.logs()
                );
                ensure!(
                    self.logs().contains("shutdown_requested=true"),
                    "missing graceful completion: {}",
                    self.logs()
                );
                println!(
                    "T44 owned_pid={} native_signal={signal} exit=0 graceful=true",
                    self.pid
                );
                return Ok(());
            }
            ensure!(
                tokio::time::Instant::now() < deadline,
                "shutdown deadline: {}",
                self.logs()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if WaitForSingleObject(self.handle, 0) == 258 {
                TerminateProcess(self.handle, 1);
                WaitForSingleObject(self.handle, 5000);
            }
            CloseHandle(self.handle);
        }
        #[cfg(not(windows))]
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
