//! Private test children only. Windows signals are scoped to a hidden console
//! containing exactly the owned service and the signal sender.
use anyhow::{ensure, Context, Result};
use std::{
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

pub struct OwnedService {
    pub pid: u32,
    logs: PathBuf,
    #[cfg(windows)]
    handle: isize,
    #[cfg(not(windows))]
    child: std::process::Child,
}

#[cfg(not(windows))]
fn command(
    exe: &Path,
    profile: &Path,
    address: &str,
    logs: &Path,
    stack_probe: Option<(&str, &str)>,
) -> Result<Command> {
    let mut command = Command::new(exe);
    command
        .args(["serve", "--profile-dir"])
        .arg(profile)
        .args(["--bind-address", address]);
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("ZEN_AGENT_") {
            command.env_remove(key);
        }
    }
    configure_stack_probe(&mut command, stack_probe);
    command
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(logs.join("stdout.log"))?)
        .stderr(std::fs::File::create(logs.join("stderr.log"))?);
    Ok(command)
}

fn configure_stack_probe(command: &mut Command, probe: Option<(&str, &str)>) {
    if let Some((path, bytes)) = probe {
        command
            .env("ZEN_STACK_PROBE_PATH", path)
            .env("ZEN_STACK_PROBE_BYTES", bytes)
            .env_remove("RUST_MIN_STACK");
    }
}

impl OwnedService {
    pub fn start(profile: &Path, address: &str, logs: &Path) -> Result<Self> {
        Self::start_with_stack_probe(profile, address, logs, None)
    }

    pub fn start_with_stack_probe(
        profile: &Path,
        address: &str,
        logs: &Path,
        stack_probe: Option<(&str, &str)>,
    ) -> Result<Self> {
        std::fs::create_dir_all(logs)?;
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
                PROCESS_TERMINATE,
            };
            let mut launcher = Command::new(std::env::current_exe()?);
            launcher
                .args([
                    "--exact",
                    "owned_process::spawn_in_private_console",
                    "--nocapture",
                ])
                .env("T54_NATIVE_PROFILE", profile)
                .env("T54_NATIVE_ADDRESS", address)
                .env("T54_NATIVE_LOGS", logs)
                .creation_flags(0x08000000)
                .stdin(Stdio::null())
                .stdout(std::fs::File::create(logs.join("launcher.log"))?)
                .stderr(std::fs::File::create(logs.join("launcher-error.log"))?);
            for (key, _) in std::env::vars_os() {
                if key.to_string_lossy().starts_with("ZEN_AGENT_") {
                    launcher.env_remove(key);
                }
            }
            configure_stack_probe(&mut launcher, stack_probe);
            let mut launcher = launcher.spawn()?;
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(status) = launcher.try_wait()? {
                    ensure!(
                        status.success(),
                        "owned launcher failed: {}",
                        std::fs::read_to_string(logs.join("launcher-error.log"))
                            .unwrap_or_default()
                    );
                    break;
                }
                if Instant::now() >= deadline {
                    let _ = launcher.kill();
                    let _ = launcher.wait();
                    anyhow::bail!("owned launcher timeout");
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let record: serde_json::Value =
                serde_json::from_slice(&std::fs::read(logs.join("owned-process.json"))?)?;
            let pid = record["pid"].as_u64().context("owned PID missing")? as u32;
            let handle = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE,
                    0,
                    pid,
                )
            };
            ensure!(
                !handle.is_null(),
                "owned child open failed: {}",
                std::io::Error::last_os_error()
            );
            // Bind the native handle to the exact process created by our launcher,
            // rejecting a recycled PID before it can become a termination target.
            let created = creation_time(handle as isize);
            if created.as_ref().ok().copied() != record["created"].as_u64()
                || record["created"].as_u64().is_none()
            {
                unsafe {
                    CloseHandle(handle as isize);
                }
                anyhow::bail!("owned process creation-time mismatch");
            }
            Ok(Self {
                pid,
                logs: logs.into(),
                handle: handle as isize,
            })
        }
        #[cfg(not(windows))]
        {
            let child = command(
                Path::new(env!("CARGO_BIN_EXE_zen-agent-service")),
                profile,
                address,
                logs,
                stack_probe,
            )?
            .spawn()?;
            Ok(Self {
                pid: child.id(),
                logs: logs.into(),
                child,
            })
        }
    }

    pub fn running(&mut self) -> Result<bool> {
        #[cfg(windows)]
        {
            Ok(unsafe { WaitForSingleObject(self.handle, 0) } == 258)
        }
        #[cfg(not(windows))]
        {
            Ok(self.child.try_wait()?.is_none())
        }
    }

    pub fn diagnostics(&self) -> String {
        ["stdout.log", "stderr.log"]
            .iter()
            .map(|name| {
                let raw = std::fs::read_to_string(self.logs.join(name)).unwrap_or_default();
                raw.chars()
                    .rev()
                    .take(2000)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub async fn crash(&mut self) -> Result<u32> {
        #[cfg(windows)]
        {
            ensure!(
                unsafe { TerminateProcess(self.handle, 9) } != 0,
                "owned terminate failed"
            );
            ensure!(
                unsafe { WaitForSingleObject(self.handle, 5000) } == 0,
                "owned forced exit timeout"
            );
            let mut code = 0;
            ensure!(
                unsafe { GetExitCodeProcess(self.handle, &mut code) } != 0 && code != 0,
                "forced exit must not be graceful"
            );
            Ok(code)
        }
        #[cfg(not(windows))]
        {
            self.child.kill()?;
            let status = self.child.wait()?;
            ensure!(!status.success());
            Ok(status.code().unwrap_or(9) as u32)
        }
    }

    pub async fn shutdown(&mut self) -> Result<()> {
        #[cfg(windows)]
        {
            let script = r#"
$ErrorActionPreference='Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class T54PrivateConsole {
 [DllImport("kernel32.dll")] public static extern bool FreeConsole();
 [DllImport("kernel32.dll",SetLastError=true)] public static extern bool AttachConsole(uint pid);
 [DllImport("kernel32.dll")] public static extern uint GetConsoleProcessList(uint[] ids,uint size);
 [DllImport("kernel32.dll")] public static extern bool SetConsoleCtrlHandler(IntPtr handler,bool add);
 [DllImport("kernel32.dll")] public static extern bool GenerateConsoleCtrlEvent(uint kind,uint group);
}
'@
[void][T54PrivateConsole]::FreeConsole()
if(-not [T54PrivateConsole]::AttachConsole([uint32]$env:T54_OWNED_PID)){throw 'private_console_unavailable'}
try {
 $ids=New-Object uint32[] 16
 $count=[T54PrivateConsole]::GetConsoleProcessList($ids,16)
 if($count -ne 2 -or $ids[0..($count-1)] -notcontains [uint32]$env:T54_OWNED_PID -or $ids[0..($count-1)] -notcontains [uint32]$PID){throw 'console_not_isolated'}
 if(-not [T54PrivateConsole]::SetConsoleCtrlHandler([IntPtr]::Zero,$true)){throw 'signal_handler_failed'}
 if(-not [T54PrivateConsole]::GenerateConsoleCtrlEvent(0,0)){throw 'ctrl_c_failed'}
 Start-Sleep -Milliseconds 100
} finally {[void][T54PrivateConsole]::FreeConsole()}
"#;
            let powershell =
                PathBuf::from(std::env::var_os("SystemRoot").context("SystemRoot missing")?)
                    .join("System32/WindowsPowerShell/v1.0/powershell.exe");
            let mut sender = tokio::process::Command::new(powershell);
            sender
                .args(["-NoProfile", "-NonInteractive", "-Command", script])
                .env("T54_OWNED_PID", self.pid.to_string())
                .creation_flags(0x08000000)
                .kill_on_drop(true);
            let output = tokio::time::timeout(Duration::from_secs(15), sender.output()).await??;
            ensure!(
                output.status.success(),
                "private Ctrl+C sender: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        #[cfg(unix)]
        {
            let status = Command::new("kill")
                .args(["-INT", &self.pid.to_string()])
                .status()?;
            ensure!(status.success(), "owned SIGINT failed");
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.running()? {
            ensure!(
                Instant::now() < deadline,
                "owned graceful exit timeout: {}",
                self.diagnostics()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let code = self.exit_status()?.code();
        ensure!(
            code == Some(0),
            "graceful exit={code:?}: {}",
            self.diagnostics()
        );
        Ok(())
    }

    pub fn exit_status(&mut self) -> Result<ExitStatus> {
        #[cfg(windows)]
        {
            use std::os::windows::process::ExitStatusExt;

            let mut code = 0;
            ensure!(
                unsafe { GetExitCodeProcess(self.handle, &mut code) } != 0,
                "owned child exit code unavailable"
            );
            Ok(ExitStatus::from_raw(code))
        }
        #[cfg(not(windows))]
        {
            Ok(self.child.wait()?)
        }
    }
}

impl Drop for OwnedService {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if WaitForSingleObject(self.handle, 0) == 258 {
                TerminateProcess(self.handle, 9);
                WaitForSingleObject(self.handle, 5000);
            }
            CloseHandle(self.handle);
        }
        #[cfg(not(windows))]
        {
            if self.child.try_wait().ok().flatten().is_none() {
                let _ = self.child.kill();
            }
            let _ = self.child.wait();
        }
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
    fn GetExitCodeProcess(handle: isize, code: *mut u32) -> i32;
    fn TerminateProcess(handle: isize, code: u32) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn SetHandleInformation(handle: isize, mask: u32, flags: u32) -> i32;
    fn SetConsoleCtrlHandler(handler: *const std::ffi::c_void, add: i32) -> i32;
    fn GetProcessTimes(
        handle: isize,
        created: *mut u64,
        exited: *mut u64,
        kernel: *mut u64,
        user: *mut u64,
    ) -> i32;
}

#[cfg(windows)]
fn creation_time(handle: isize) -> Result<u64> {
    let (mut created, mut exited, mut kernel, mut user) = (0_u64, 0_u64, 0_u64, 0_u64);
    ensure!(
        unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) } != 0,
        "owned creation-time query"
    );
    Ok(created)
}

#[cfg(windows)]
#[test]
fn spawn_in_private_console() -> Result<()> {
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, CREATE_NEW_CONSOLE, PROCESS_INFORMATION, STARTF_USESHOWWINDOW,
        STARTF_USESTDHANDLES, STARTUPINFOW,
    };
    let Some(profile) = std::env::var_os("T54_NATIVE_PROFILE") else {
        return Ok(());
    };
    let address = std::env::var("T54_NATIVE_ADDRESS")?;
    let logs = PathBuf::from(std::env::var_os("T54_NATIVE_LOGS").context("native logs missing")?);
    std::env::remove_var("T54_NATIVE_PROFILE");
    std::env::remove_var("T54_NATIVE_ADDRESS");
    std::env::remove_var("T54_NATIVE_LOGS");
    ensure!(
        unsafe { SetConsoleCtrlHandler(std::ptr::null(), 0) } != 0,
        "private launcher reset Ctrl+C"
    );
    let exe = Path::new(env!("CARGO_BIN_EXE_zen-agent-service"));
    let executable: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut args: Vec<u16> = format!(
        "\"{}\" serve --profile-dir \"{}\" --bind-address {}",
        exe.display(),
        Path::new(&profile).display(),
        address
    )
    .encode_utf16()
    .chain(Some(0))
    .collect();
    ensure!(
        !args[..args.len() - 1].contains(&0),
        "NUL in owned arguments"
    );
    let stdout = std::fs::File::create(logs.join("stdout.log"))?;
    let stderr = std::fs::File::create(logs.join("stderr.log"))?;
    let stdin = std::fs::File::open("NUL")?;
    for handle in [
        stdout.as_raw_handle(),
        stderr.as_raw_handle(),
        stdin.as_raw_handle(),
    ] {
        ensure!(
            unsafe { SetHandleInformation(handle as isize, 1, 1) } != 0,
            "owned log handle inheritance"
        );
    }
    let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
    startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    startup.dwFlags = STARTF_USESHOWWINDOW | STARTF_USESTDHANDLES;
    startup.wShowWindow = 0;
    startup.hStdOutput = stdout.as_raw_handle();
    startup.hStdError = stderr.as_raw_handle();
    startup.hStdInput = stdin.as_raw_handle();
    let mut process: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    ensure!(
        unsafe {
            CreateProcessW(
                executable.as_ptr(),
                args.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                CREATE_NEW_CONSOLE,
                std::ptr::null(),
                std::ptr::null(),
                &startup,
                &mut process,
            )
        } != 0,
        "owned native start: {}",
        std::io::Error::last_os_error()
    );
    unsafe {
        CloseHandle(process.hThread as isize);
    }
    let created = match creation_time(process.hProcess as isize) {
        Ok(created) => created,
        Err(error) => {
            unsafe {
                TerminateProcess(process.hProcess as isize, 9);
                WaitForSingleObject(process.hProcess as isize, 5000);
                CloseHandle(process.hProcess as isize);
            }
            return Err(error);
        }
    };
    let record = serde_json::json!({"pid":process.dwProcessId,"created":created,"executable":exe});
    if let Err(error) = std::fs::write(
        logs.join("owned-process.json"),
        serde_json::to_vec(&record)?,
    ) {
        unsafe {
            TerminateProcess(process.hProcess as isize, 9);
            WaitForSingleObject(process.hProcess as isize, 5000);
            CloseHandle(process.hProcess as isize);
        }
        return Err(error.into());
    }
    unsafe {
        CloseHandle(process.hProcess as isize);
    }
    Ok(())
}
