//! System and session power actions on Windows.

use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, GetLastError, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Power::{
    GetPwrCapabilities, SYSTEM_POWER_CAPABILITIES, SetSuspendState,
};
use windows::Win32::System::Shutdown::{
    EWX_FORCEIFHUNG, EWX_LOGOFF, EWX_POWEROFF, EWX_REBOOT, EXIT_WINDOWS_FLAGS, ExitWindowsEx,
    LockWorkStation, SHUTDOWN_REASON,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::w;

pub fn lock() -> Result<(), &'static str> {
    unsafe { LockWorkStation() }.map_err(|_| "Could not lock the session")
}

pub fn signout() -> Result<(), &'static str> {
    unsafe { ExitWindowsEx(EWX_LOGOFF, SHUTDOWN_REASON(0)) }.map_err(|_| "Could not sign out")
}

pub fn sleep() -> Result<(), &'static str> {
    if !enable_shutdown_privilege() {
        return Err("Could not sleep (permission denied)");
    }
    if unsafe { SetSuspendState(false, false, false) } {
        Ok(())
    } else {
        Err("Could not sleep")
    }
}

pub fn hibernate() -> Result<(), &'static str> {
    let mut capabilities = SYSTEM_POWER_CAPABILITIES::default();
    if !unsafe { GetPwrCapabilities(&mut capabilities) } {
        return Err("Could not check if hibernation is available");
    }
    if !capabilities.SystemS4 || !capabilities.HiberFilePresent {
        return Err("Hibernation is unavailable or disabled in Windows");
    }
    if !enable_shutdown_privilege() {
        return Err("Could not hibernate (permission denied)");
    }
    if unsafe { SetSuspendState(true, false, false) } {
        Ok(())
    } else {
        Err("Could not hibernate")
    }
}

pub fn restart() -> Result<(), &'static str> {
    exit_windows(
        EWX_REBOOT | EWX_FORCEIFHUNG,
        "Could not restart (permission denied)",
        "Could not restart",
    )
}

pub fn shutdown() -> Result<(), &'static str> {
    exit_windows(
        EWX_POWEROFF | EWX_FORCEIFHUNG,
        "Could not shut down (permission denied)",
        "Could not shut down",
    )
}

fn exit_windows(
    flags: EXIT_WINDOWS_FLAGS,
    denied: &'static str,
    failed: &'static str,
) -> Result<(), &'static str> {
    if !enable_shutdown_privilege() {
        return Err(denied);
    }
    unsafe { ExitWindowsEx(flags, SHUTDOWN_REASON(0)) }.map_err(|_| failed)
}

/// Grant `SeShutdownPrivilege` to the current process token. Best-effort; returns
/// whether the adjustment call succeeded.
fn enable_shutdown_privilege() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .is_err()
        {
            return false;
        }

        let mut luid = LUID::default();
        let looked_up = LookupPrivilegeValueW(None, w!("SeShutdownPrivilege"), &mut luid).is_ok();

        let ok = looked_up && {
            let privileges = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            AdjustTokenPrivileges(token, false, Some(&privileges), 0, None, None).is_ok()
                && GetLastError() == ERROR_SUCCESS
        };

        let _ = CloseHandle(token);
        ok
    }
}
