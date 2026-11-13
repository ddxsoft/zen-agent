//! Private directory ACL helper retained by document live.
use anyhow::{ensure, Result};
use std::path::Path;

#[cfg(unix)]
pub fn protect(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}
#[cfg(windows)]
pub fn protect(path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{SetFileSecurityW, DACL_SECURITY_INFORMATION};
    let owner = zen_agent_adapters::inspect_docker_service_root_policy(path)?.service_identity;
    let sddl: Vec<_> = format!("D:P(A;OICI;FA;;;{owner})")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut descriptor = std::ptr::null_mut();
    ensure!(
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        } != 0,
        "live.private_acl_unavailable"
    );
    let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let success = unsafe { SetFileSecurityW(wide.as_ptr(), DACL_SECURITY_INFORMATION, descriptor) };
    unsafe { LocalFree(descriptor) };
    ensure!(success != 0, "live.private_acl_unavailable");
    Ok(())
}
