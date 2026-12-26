use super::{CliInstallStatus, OchetosError, Result};
use crate::error::ErrorCode;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, REG_EXPAND_SZ, REG_VALUE_TYPE, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ,
    RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use windows::core::{PCWSTR, w};

const ENV_KEY: PCWSTR = w!("SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment");
const ADD: PCWSTR = w!("--register-system-cli");
const REMOVE: PCWSTR = w!("--unregister-system-cli");

fn invalid_path() -> OchetosError {
    OchetosError::coded(
        crate::error::ErrorCode::InvalidArgs,
        "core.cli.invalidInstallPath",
    )
}
fn win_error(e: &windows::core::Error) -> OchetosError {
    OchetosError::Io(e.to_string())
}

fn decode_utf16_z(data: &[u16]) -> Result<String> {
    let path = String::from_utf16(data.strip_suffix(&[0]).ok_or_else(invalid_path)?)
        .map_err(|_| invalid_path())?;
    if path.contains('\0') {
        return Err(invalid_path());
    }
    Ok(path)
}

fn expand_env(src: &str) -> Result<String> {
    let wide: Vec<u16> = src.encode_utf16().chain([0]).collect();
    let mut dst = Vec::new();
    loop {
        // SAFETY: `wide` is NUL-terminated and `dst` is writable for its full length.
        let needed = unsafe {
            ExpandEnvironmentStringsW(
                PCWSTR(wide.as_ptr()),
                (!dst.is_empty()).then_some(dst.as_mut_slice()),
            )
        };
        if needed == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let needed = needed as usize;
        if needed <= dst.len() {
            return decode_utf16_z(&dst[..needed]);
        }
        dst.resize(needed, 0);
    }
}

fn read_path(expand: bool) -> Result<(String, REG_VALUE_TYPE)> {
    // Environment variables are limited to 32,767 UTF-16 units including the terminator.
    let mut buffer = vec![0u16; 32768];
    let mut size = u32::try_from(size_of_val(buffer.as_slice())).map_err(|_| invalid_path())?;
    let mut kind = REG_VALUE_TYPE::default();
    // Always pass RRF_NOEXPAND: RegGetValueW leaves a stale pcbData and trailing bytes when
    // expanding a REG_EXPAND_SZ value whose expanded form is shorter than its raw form.
    // SAFETY: size is the writable byte capacity. Keep unexpanded %variables% and the registry type.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            ENV_KEY,
            w!("Path"),
            RRF_NOEXPAND | RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            Some(&raw mut kind),
            Some(buffer.as_mut_ptr().cast()),
            Some(&raw mut size),
        )
    }
    .ok()
    .map_err(|e| win_error(&e))?;
    if !size.is_multiple_of(2) {
        return Err(invalid_path());
    }
    let path = decode_utf16_z(&buffer[..size as usize / 2])?;
    let path = if expand && kind == REG_EXPAND_SZ {
        expand_env(&path)?
    } else {
        path
    };
    Ok((path, kind))
}

fn same_entry(entry: &str, bin: &str) -> bool {
    entry
        .trim()
        .trim_matches('"')
        .trim_end_matches('\\')
        .eq_ignore_ascii_case(bin)
}

pub(super) fn status(bundled: PathBuf) -> Result<CliInstallStatus> {
    let (path, _) = read_path(true)?;
    resolve(&path, bundled)
}

fn resolve(path: &str, bundled: PathBuf) -> Result<CliInstallStatus> {
    let bin = bundled
        .parent()
        .and_then(Path::to_str)
        .ok_or_else(invalid_path)?;
    for entry in path.split(';') {
        if same_entry(entry, bin) {
            return Ok(CliInstallStatus::Installed {
                path: bundled.clone(),
                target: bundled,
            });
        }
        let dir = Path::new(entry.trim().trim_matches('"'));
        if !dir.is_absolute() {
            continue;
        }
        let candidate = dir.join("ochetos.exe");
        match std::fs::metadata(&candidate) {
            Ok(meta) if meta.is_file() => {
                return Ok(CliInstallStatus::Conflicting { target: candidate });
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(CliInstallStatus::NotInstalled { bundled })
}

fn edited_path(path: &str, bin: &str, enable: bool) -> String {
    if enable {
        if path.split(';').any(|entry| same_entry(entry, bin)) {
            return path.to_owned();
        }
        let separator = if path.is_empty() || path.ends_with(';') {
            ""
        } else {
            ";"
        };
        format!("{path}{separator}{bin}")
    } else {
        path.split(';')
            .filter(|entry| !same_entry(entry, bin))
            .collect::<Vec<_>>()
            .join(";")
    }
}

fn update(enable: bool) -> Result<()> {
    // Derive the only permitted directory from the elevated image, never from caller input.
    let exe = super::cli_executable_path()?.ok_or_else(invalid_path)?;
    let bin = exe
        .parent()
        .and_then(Path::to_str)
        .ok_or_else(invalid_path)?;
    if bin.contains([';', '%']) {
        return Err(invalid_path());
    }
    let (path, kind) = read_path(false)?;
    if enable && let CliInstallStatus::Conflicting { target } = status(exe.clone())? {
        return Err(OchetosError::tr_args(
            "settings.cli.conflicting",
            &[&target.display().to_string()],
        ));
    }
    let new = edited_path(&path, bin, enable);
    if new == path {
        return Ok(());
    }
    let data: Vec<u16> = new.encode_utf16().chain([0]).collect();
    if data.len() > 32767 {
        return Err(OchetosError::coded(
            crate::error::ErrorCode::InvalidConfig,
            "settings.cli.pathLong",
        ));
    }
    let bytes = u32::try_from(size_of_val(data.as_slice())).map_err(|_| invalid_path())?;
    // SAFETY: data is NUL-terminated and bytes covers exactly the initialized UTF-16 units.
    unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            ENV_KEY,
            w!("Path"),
            kind.0,
            Some(data.as_ptr().cast()),
            bytes,
        )
    }
    .ok()
    .map_err(|e| win_error(&e))?;
    // SAFETY: the Environment string is static. Notification is best effort after committing PATH.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("Environment").as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            2000,
            None,
        )
    };
    Ok(())
}

// A standard user may supply another account's credentials to uninstall.
// Compare the desktop shell's profile to the account running Setup before any user cleanup.
fn matches_desktop_profile() -> Result<bool> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Security::TOKEN_QUERY;
    use windows::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Shell::GetUserProfileDirectoryW;
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
    use windows::core::PWSTR;
    let mut pid = 0;
    let mut token = HANDLE::default();
    let mut profile = vec![0u16; 32768];
    let mut len = u32::try_from(profile.len()).map_err(|_| invalid_path())?;
    // SAFETY: only query the interactive shell. Output pointers refer to live storage,
    // len is the buffer capacity in UTF-16 units, and each acquired handle is closed once.
    unsafe {
        let desktop = GetShellWindow();
        if desktop.is_invalid() || GetWindowThreadProcessId(desktop, Some(&raw mut pid)) == 0 {
            return Ok(false);
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .map_err(|e| win_error(&e))?;
        let opened = OpenProcessToken(process, TOKEN_QUERY, &raw mut token);
        CloseHandle(process).map_err(|e| win_error(&e))?;
        opened.map_err(|e| win_error(&e))?;
        let read = GetUserProfileDirectoryW(token, Some(PWSTR(profile.as_mut_ptr())), &raw mut len);
        CloseHandle(token).map_err(|e| win_error(&e))?;
        read.map_err(|e| win_error(&e))?;
    }
    let end = profile
        .iter()
        .position(|&c| c == 0)
        .ok_or_else(invalid_path)?;
    let home = std::ffi::OsString::from_wide(&profile[..end]);
    Ok(!home.is_empty()
        && std::env::var_os("USERPROFILE").as_ref() == Some(&home)
        && directories::BaseDirs::new().is_some_and(|d| d.home_dir() == Path::new(&home)))
}

/// Handles the installer's profile check and fixed elevation requests before initializing GPUI.
#[must_use]
pub fn handle_installer_request() -> Option<i32> {
    let enable = match std::env::args_os().nth(1)?.to_str()? {
        "--check-interactive-profile" => {
            return Some(i32::from(!matches!(matches_desktop_profile(), Ok(true))));
        }
        "--register-system-cli" => true,
        "--unregister-system-cli" => false,
        _ => return None,
    };
    Some(match update(enable) {
        Ok(()) => 0,
        Err(e) => match e.code() {
            ErrorCode::InvalidArgs => 2,
            ErrorCode::InvalidConfig => 3,
            ErrorCode::Io => 4,
            _ => 1,
        },
    })
}

pub(super) fn change(bundled: &Path, enable: bool) -> Result<()> {
    let exe: Vec<_> = std::env::current_exe()?
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: u32::try_from(size_of::<SHELLEXECUTEINFOW>()).map_err(|_| invalid_path())?,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: if enable { ADD } else { REMOVE },
        ..Default::default()
    };
    // SAFETY: the executable buffer and both literal arguments live through ShellExecuteExW.
    unsafe { ShellExecuteExW(&raw mut info) }.map_err(|e| {
        if e.code() == ERROR_CANCELLED.to_hresult() {
            OchetosError::Cancelled
        } else {
            win_error(&e)
        }
    })?;
    let handle = info.hProcess;
    if handle.is_invalid() {
        return Err(OchetosError::tr("settings.cli.pathFailed"));
    }
    let mut exit = 1;
    // SAFETY: the process handle is owned until CloseHandle and exit is writable.
    let result = unsafe {
        let wait = WaitForSingleObject(handle, 30_000);
        let code = if wait == WAIT_OBJECT_0 {
            GetExitCodeProcess(handle, &raw mut exit).map(|()| Some(exit))
        } else {
            Ok(None)
        };
        CloseHandle(handle).map_err(|e| win_error(&e))?;
        code.map_err(|e| win_error(&e))?
    };
    // A broadcast after committing PATH may outlast the wait. Verify the actual registration.
    let registered = if enable {
        matches!(
            status(bundled.to_path_buf())?,
            CliInstallStatus::Installed { .. }
        )
    } else {
        let bin = bundled
            .parent()
            .and_then(Path::to_str)
            .ok_or_else(invalid_path)?;
        read_path(false)?
            .0
            .split(';')
            .any(|entry| same_entry(entry, bin))
    };
    if registered == enable {
        return Ok(());
    }
    Err(OchetosError::tr(match result {
        None => "settings.cli.pathTimeout",
        Some(2) => "core.cli.invalidInstallPath",
        Some(3) => "settings.cli.pathLong",
        Some(4) => "settings.cli.pathRegistry",
        _ => "settings.cli.pathFailed",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expand_env_and_read_path_handle_shorter_expanded_values() {
        let system_root = std::env::var("SystemRoot").unwrap();
        let system_drive = std::env::var("SystemDrive").unwrap();
        assert_eq!(
            expand_env(r"%SystemRoot%\system32;%SystemDrive%\Tools").unwrap(),
            format!(r"{system_root}\system32;{system_drive}\Tools")
        );
        assert_eq!(expand_env("").unwrap(), "");
        assert_eq!(
            expand_env("%OCHETOS_UNSET_VAR_CHECK%").unwrap(),
            "%OCHETOS_UNSET_VAR_CHECK%"
        );

        let (raw, kind) = read_path(false).unwrap();
        let (expanded, expanded_kind) = read_path(true).unwrap();
        assert_eq!(kind, expanded_kind);
        assert!(!raw.contains('\0'));
        assert!(!expanded.contains('\0'));
        if kind == REG_EXPAND_SZ {
            assert_eq!(expanded, expand_env(&raw).unwrap());
        } else {
            assert_eq!(expanded, raw);
        }
        assert!(decode_utf16_z(&[u16::from(b'a'), 0, u16::from(b'b'), 0]).is_err());
        assert!(decode_utf16_z(&[u16::from(b'a')]).is_err());
    }

    #[test]
    fn path_edits_preserve_unexpanded_variables_and_neighboring_entries() {
        let bin = r"C:\Ochetos\bin";
        let path = r#"%SystemRoot%;C:\Ochetos\bin2;"c:\ochetos\bin\";D:\Other"#;
        assert_eq!(edited_path(path, bin, true), path);
        assert_eq!(
            edited_path(path, bin, false),
            r"%SystemRoot%;C:\Ochetos\bin2;D:\Other"
        );
        assert_eq!(
            edited_path("%SystemRoot%;", bin, true),
            r"%SystemRoot%;C:\Ochetos\bin"
        );
    }
}
