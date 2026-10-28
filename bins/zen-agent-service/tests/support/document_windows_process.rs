//! Start only this gate's service in an isolated hidden console so Ctrl+C
//! cannot reach the developer's terminal or other applications.
use super::*;
#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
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
        let output = tokio::time::timeout(std::time::Duration::from_secs(15), powershell()
            .arg(r#"$ErrorActionPreference='Stop'; $p=Start-Process -FilePath $env:ZEN_DOCUMENT_TEST_EXE -ArgumentList @('serve','--profile-dir',('"'+$env:ZEN_DOCUMENT_TEST_PROFILE+'"')) -WindowStyle Hidden -RedirectStandardOutput $env:ZEN_DOCUMENT_TEST_STDOUT -RedirectStandardError $env:ZEN_DOCUMENT_TEST_STDERR -PassThru; $p.Id"#)
            .env("ZEN_DOCUMENT_TEST_EXE", env!("CARGO_BIN_EXE_zen-agent-service"))
            .env("ZEN_DOCUMENT_TEST_PROFILE", &f.base.layout.profile_dir)
            .env("ZEN_DOCUMENT_TEST_STDOUT", f.base.layout.profile_dir.join("signal-stdout.log"))
            .env("ZEN_DOCUMENT_TEST_STDERR", f.base.layout.profile_dir.join("signal-stderr.log"))
            .env("R3_TEST_MODEL_TOKEN", "synthetic-fixture-token").output()).await??;
        ensure!(
            output.status.success(),
            "live.hidden_start:{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let pid = std::str::from_utf8(&output.stdout)?.trim().parse()?;
        let handle = unsafe { OpenProcess(0x00101001, 0, pid) };
        ensure!(handle != 0, "live.hidden_process_handle");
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
