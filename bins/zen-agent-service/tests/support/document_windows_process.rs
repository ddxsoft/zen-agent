//! Start only this gate's service in an isolated hidden console so Ctrl+C
//! cannot reach the developer's terminal or other applications.
use super::*;
#[link(name = "kernel32")]
extern "system" {
    fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
    fn GetExitCodeProcess(handle: isize, code: *mut u32) -> i32;
    fn TerminateProcess(handle: isize, code: u32) -> i32;
    fn CloseHandle(handle: isize) -> i32;
}
pub struct HiddenService {
    pid: u32,
    handle: isize,
}
impl Drop for HiddenService {
    fn drop(&mut self) {
        unsafe {
            if WaitForSingleObject(self.handle, 0) == 258 {
                TerminateProcess(self.handle, 1);
                WaitForSingleObject(self.handle, 5000);
            }
            CloseHandle(self.handle);
        }
    }
}
fn powershell() -> tokio::process::Command {
    let mut command = tokio::process::Command::new(
        PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32/WindowsPowerShell/v1.0/powershell.exe"),
    );
    command
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .kill_on_drop(true);
    command
}
impl HiddenService {
    pub async fn start(f: &Product) -> Result<Self> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::Threading::{
            CreateProcessW, CREATE_NEW_CONSOLE, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION,
            STARTF_USESHOWWINDOW, STARTUPINFOW,
        };
        let executable: Vec<u16> = std::ffi::OsStr::new(env!("CARGO_BIN_EXE_zen-agent-service"))
            .encode_wide()
            .chain(Some(0))
            .collect();
        let mut command: Vec<u16> = format!(
            "\"{}\" serve --profile-dir \"{}\"",
            env!("CARGO_BIN_EXE_zen-agent-service"),
            f.base.layout.profile_dir.display()
        )
        .encode_utf16()
        .chain(Some(0))
        .collect();
        let mut environment: std::collections::BTreeMap<std::ffi::OsString, std::ffi::OsString> =
            std::env::vars_os().collect();
        environment.insert(
            "R3_TEST_MODEL_TOKEN".into(),
            "synthetic-fixture-token".into(),
        );
        let mut block = Vec::<u16>::new();
        for (name, value) in environment {
            block.extend(name.encode_wide());
            block.push('=' as u16);
            block.extend(value.encode_wide());
            block.push(0);
        }
        block.push(0);
        let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
        startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        startup.dwFlags = STARTF_USESHOWWINDOW;
        startup.wShowWindow = 0;
        let mut process: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        ensure!(
            unsafe {
                CreateProcessW(
                    executable.as_ptr(),
                    command.as_mut_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                    CREATE_NEW_CONSOLE | CREATE_UNICODE_ENVIRONMENT,
                    block.as_ptr().cast(),
                    std::ptr::null(),
                    &startup,
                    &mut process,
                )
            } != 0,
            "live.hidden_create:{}",
            std::io::Error::last_os_error()
        );
        unsafe { CloseHandle(process.hThread as isize) };
        let pid = process.dwProcessId;
        let handle = process.hProcess as isize;
        let service = Self { pid, handle };
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_millis(500))
            .build()?;
        for _ in 0..240 {
            ensure!(
                unsafe { WaitForSingleObject(handle, 0) } == 258,
                "live.hidden_exited"
            );
            if client
                .get(format!("http://{}/health/ready", f.base.http))
                .send()
                .await
                .is_ok_and(|r| r.status() == 200)
            {
                return Ok(service);
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        anyhow::bail!("live.hidden_readiness")
    }
    pub async fn ctrl_c(&self) -> Result<()> {
        let script = r#"
$ErrorActionPreference='Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class OwnedDocumentConsole {
 [DllImport("kernel32.dll",SetLastError=true)] public static extern bool FreeConsole();
 [DllImport("kernel32.dll",SetLastError=true)] public static extern bool AttachConsole(uint pid);
 [DllImport("kernel32.dll")] public static extern uint GetConsoleProcessList(uint[] ids,uint size);
 [DllImport("kernel32.dll")] public static extern bool SetConsoleCtrlHandler(IntPtr handler,bool add);
 [DllImport("kernel32.dll",SetLastError=true)] public static extern bool GenerateConsoleCtrlEvent(uint kind,uint group);
}
'@
[void][OwnedDocumentConsole]::FreeConsole()
if(-not [OwnedDocumentConsole]::AttachConsole([uint32]$env:ZEN_DOCUMENT_TEST_PID)){throw 'owned_console_unavailable'}
try {
 $ids=New-Object uint32[] 16
 $count=[OwnedDocumentConsole]::GetConsoleProcessList($ids,16)
 if($count -ne 2 -or $ids[0..($count-1)] -notcontains [uint32]$env:ZEN_DOCUMENT_TEST_PID -or $ids[0..($count-1)] -notcontains [uint32]$PID){throw 'console_not_isolated'}
 if(-not [OwnedDocumentConsole]::SetConsoleCtrlHandler([IntPtr]::Zero,$true)){throw 'helper_handler'}
 if(-not [OwnedDocumentConsole]::GenerateConsoleCtrlEvent(0,0)){throw 'ctrl_c_failed'}
 Start-Sleep -Milliseconds 100
} finally {[void][OwnedDocumentConsole]::FreeConsole()}
"#;
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(15),
            powershell()
                .arg(script)
                .env("ZEN_DOCUMENT_TEST_PID", self.pid.to_string())
                .output(),
        )
        .await??;
        ensure!(
            output.status.success(),
            "live.ctrl_c:{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }
    pub async fn wait(&self) -> Result<()> {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if unsafe { WaitForSingleObject(self.handle, 0) } == 0 {
                    let mut code = 0;
                    ensure!(
                        unsafe { GetExitCodeProcess(self.handle, &mut code) } != 0 && code == 0,
                        "live.signal_exit:{code}"
                    );
                    return Ok::<_, anyhow::Error>(());
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .context("live.shutdown_deadline")?
    }
}
