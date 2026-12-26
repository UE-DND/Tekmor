use super::resolve_link_target;
use crate::error::{ErrorCode, OchetosError, Result};
use std::fs;
#[cfg(target_os = "windows")]
use std::os::windows::fs::FileTypeExt as _;
use std::path::{Path, PathBuf};

/// Embedded Agent Skill main markdown file (`skills/ochetos/SKILL.md`).
pub const SKILL_MD: &str = include_str!("../../../../skills/ochetos/SKILL.md");

/// Embedded Agent Skill CLI contract reference (`skills/ochetos/references/cli-contract.md`).
pub const SKILL_CONTRACT_MD: &str =
    include_str!("../../../../skills/ochetos/references/cli-contract.md");

/// Standard user-level installation destinations for the Ochetos Agent Skill link.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SkillTarget {
    /// Shared agent skills directory.
    Agents,
    /// Claude skills directory.
    Claude,
    /// Codex skills directory.
    Codex,
}

/// Resolves the default link path for `target` under the user's home directory.
pub fn skill_target_dir(target: SkillTarget) -> Result<PathBuf> {
    let base = directories::BaseDirs::new()
        .map(|d| d.home_dir().to_path_buf())
        .ok_or_else(|| OchetosError::coded(ErrorCode::Io, "cli.missingSkillHome"))?;
    let root = match target {
        SkillTarget::Agents => ".agents",
        SkillTarget::Claude => ".claude",
        SkillTarget::Codex => ".codex",
    };
    let base = base.join(root);
    check_dir(&base)?;
    Ok(base.join("skills/ochetos"))
}

/// Locates the bundled `skills/ochetos` directory shipped alongside the running executable.
pub fn bundled_skill_dir() -> Result<Option<PathBuf>> {
    let current = dunce::canonicalize(std::env::current_exe()?)?;
    let exe_dir = current
        .parent()
        .ok_or_else(|| OchetosError::tr("core.cli.invalidInstallPath"))?;
    let mut candidates = Vec::with_capacity(3);
    #[cfg(target_os = "macos")]
    if let Some(contents) = exe_dir.parent() {
        candidates.push(contents.join("Resources/skills/ochetos"));
    }
    #[cfg(target_os = "windows")]
    {
        candidates.push(exe_dir.join("skills/ochetos"));
        if let Some(app_root) = exe_dir.parent() {
            candidates.push(app_root.join("skills/ochetos"));
        }
    }
    #[cfg(debug_assertions)]
    candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/ochetos"));

    for candidate in candidates {
        if has_bundled_skill_files(&candidate)? {
            return Ok(Some(dunce::canonicalize(candidate)?));
        }
    }
    Ok(None)
}

fn has_bundled_skill_files(dir: &Path) -> Result<bool> {
    for rel in ["SKILL.md", "references/cli-contract.md"] {
        match fs::metadata(dir.join(rel)) {
            Ok(meta) if meta.is_file() => {}
            Ok(_) => return Ok(false),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(false);
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(true)
}

/// Observed link status of the bundled Agent Skill in a target directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkillInstallStatus {
    /// Expected bundled skill directory was not found alongside the running executable.
    BundledNotFound,
    /// No entry exists at `link` yet.
    NotInstalled { link: PathBuf, bundled: PathBuf },
    /// `link` is a symlink/junction resolving to the current `bundled` directory.
    Installed { link: PathBuf, target: PathBuf },
    /// `link` is a symlink/junction pointing elsewhere or dangling.
    Conflicting {
        link: PathBuf,
        target: PathBuf,
        bundled: PathBuf,
        dangling: bool,
    },
    /// A file, file link, or real directory occupies the destination.
    Occupied { link: PathBuf, is_dir: bool },
}

/// Checks whether `link` is absent, linked to `expected_target`, conflicting, or occupied.
pub fn skill_install_status(link: &Path, expected_target: &Path) -> Result<SkillInstallStatus> {
    check_parent_dir(link)?;
    let expected = canonical_or_self(expected_target)?;
    let meta = match fs::symlink_metadata(link) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(SkillInstallStatus::NotInstalled {
                link: link.to_path_buf(),
                bundled: expected,
            });
        }
        Err(e) => return Err(e.into()),
    };
    if is_redirected(&meta) {
        let raw = fs::read_link(link)?;
        #[cfg(target_os = "windows")]
        if !meta.file_type().is_symlink_dir() {
            return Ok(SkillInstallStatus::Occupied {
                link: link.to_path_buf(),
                is_dir: false,
            });
        }
        let resolved = resolve_link_target(link, &raw)?;
        let dangling = match fs::metadata(link) {
            Ok(info) if !info.is_dir() => {
                return Ok(SkillInstallStatus::Occupied {
                    link: link.to_path_buf(),
                    is_dir: false,
                });
            }
            Ok(_) => false,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                true
            }
            Err(e) => return Err(e.into()),
        };
        if !dangling && resolved == expected {
            return Ok(SkillInstallStatus::Installed {
                link: link.to_path_buf(),
                target: expected,
            });
        }
        return Ok(SkillInstallStatus::Conflicting {
            link: link.to_path_buf(),
            target: resolved,
            bundled: expected,
            dangling,
        });
    }
    Ok(SkillInstallStatus::Occupied {
        link: link.to_path_buf(),
        is_dir: meta.is_dir(),
    })
}

fn canonical_or_self(path: &Path) -> Result<PathBuf> {
    match dunce::canonicalize(path) {
        Ok(canonical) => Ok(canonical),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(dunce::simplified(path).to_path_buf())
        }
        Err(e) => Err(e.into()),
    }
}

fn is_redirected(meta: &fs::Metadata) -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt as _;
        meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
    }
    #[cfg(target_os = "macos")]
    meta.file_type().is_symlink()
}

fn check_parent_dir(link: &Path) -> Result<()> {
    let absolute = std::path::absolute(link)?;
    if absolute.file_name().is_none()
        || absolute
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(OchetosError::tr("core.cli.invalidInstallPath"));
    }
    for parent in absolute
        .ancestors()
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        #[cfg(target_os = "macos")]
        if matches!(parent.to_str(), Some("/var" | "/tmp" | "/etc")) {
            // macOS exposes these system directories through aliases into /private.
            continue;
        }
        check_dir(parent)?;
    }
    Ok(())
}

fn check_dir(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if is_redirected(&meta) => {
            return Err(OchetosError::coded_args(
                ErrorCode::InvalidConfig,
                "core.skill.targetIsSymlink",
                &[&path.display().to_string()],
            ));
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(OchetosError::coded_args(
                ErrorCode::InvalidConfig,
                "core.cli.targetOccupied",
                &[&path.display().to_string()],
            ));
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    Ok(())
}

fn occupied_error(path: &Path, is_dir: bool) -> OchetosError {
    let key = if is_dir {
        "core.skill.targetIsDirectory"
    } else {
        "core.skill.targetOccupied"
    };
    OchetosError::coded_args(
        ErrorCode::InvalidConfig,
        key,
        &[&path.display().to_string()],
    )
}

/// Reads the default link and its bundled resource on the calling thread.
pub fn default_skill_status() -> Result<SkillInstallStatus> {
    let Some(source) = bundled_skill_dir()? else {
        return Ok(SkillInstallStatus::BundledNotFound);
    };
    skill_install_status(&skill_target_dir(SkillTarget::Agents)?, &source)
}

/// Resolves the installation resource required by the CLI.
pub fn require_bundled_skill() -> Result<PathBuf> {
    bundled_skill_dir()?
        .ok_or_else(|| OchetosError::coded(ErrorCode::ToolMissing, "settings.skill.bundledMissing"))
}

impl SkillInstallStatus {
    fn paths(&self) -> Result<(&Path, &Path)> {
        match self {
            Self::Installed { link, target } => Ok((link, target)),
            Self::NotInstalled { link, bundled } | Self::Conflicting { link, bundled, .. } => {
                Ok((link, bundled))
            }
            Self::Occupied { link, is_dir } => Err(occupied_error(link, *is_dir)),
            Self::BundledNotFound => Err(OchetosError::tr("settings.skill.bundledMissing")),
        }
    }

    pub(super) fn preflight(&self) -> Result<()> {
        let (link, source) = self.paths()?;
        self.verify(link, source)?;
        probe_parent_writable(link)
    }

    fn verify(&self, link: &Path, source: &Path) -> Result<()> {
        if !has_bundled_skill_files(source)? || skill_install_status(link, source)? != *self {
            return Err(changed());
        }
        Ok(())
    }

    pub(super) fn apply_link(&self, install: bool) -> Result<()> {
        let (link, source) = self.paths()?;
        match (install, self) {
            (true, Self::NotInstalled { .. }) => {
                self.verify(link, source)?;
                if let Some(parent) = link.parent() {
                    fs::create_dir_all(parent)?;
                }
                check_parent_dir(link)?;
                create_dir_link(source, link)
            }
            (true, Self::Installed { .. }) | (false, Self::NotInstalled { .. }) => {
                self.verify(link, source)
            }
            (_, Self::Installed { .. } | Self::Conflicting { .. }) => {
                check_parent_dir(link)?;
                let raw = fs::read_link(link)?;
                self.verify(link, source)?;
                replace_link(link, &raw, || {
                    if install {
                        create_dir_link(source, link)
                    } else {
                        Ok(())
                    }
                })
            }
            _ => Err(changed()),
        }
    }
}

fn changed() -> OchetosError {
    OchetosError::coded(ErrorCode::InvalidConfig, "core.skill.changed")
}

fn probe_parent_writable(link: &Path) -> Result<()> {
    let mut existing = link
        .parent()
        .ok_or_else(|| OchetosError::coded(ErrorCode::Io, "cli.missingSkillHome"))?;
    while !existing.try_exists()? {
        existing = existing
            .parent()
            .ok_or_else(|| OchetosError::coded(ErrorCode::Io, "cli.missingSkillHome"))?;
    }
    let probe = existing.join(format!(".ochetos-check-{}", uuid::Uuid::new_v4()));
    drop(fs::File::create_new(&probe)?);
    fs::remove_file(probe)?;
    Ok(())
}

/// Links a bundled directory, requiring explicit permission to replace a conflicting link.
pub fn install_skill(link: &Path, source: &Path, force: bool) -> Result<()> {
    let state = skill_install_status(link, source)?;
    if let SkillInstallStatus::Conflicting { target, .. } = &state
        && !force
    {
        return Err(conflict(link, target));
    }
    state.apply_link(true)
}

fn conflict(link: &Path, target: &Path) -> OchetosError {
    OchetosError::coded_args(
        ErrorCode::InvalidConfig,
        "core.skill.conflicting",
        &[&link.display().to_string(), &target.display().to_string()],
    )
}

/// Removes the managed link, or an explicitly selected conflicting directory link with `force`.
pub fn uninstall_skill(link: &Path, source: &Path, force: bool) -> Result<bool> {
    let state = skill_install_status(link, source)?;
    match &state {
        SkillInstallStatus::NotInstalled { .. } => return Ok(false),
        SkillInstallStatus::Conflicting { target, .. } if !force => {
            return Err(conflict(link, target));
        }
        _ => {}
    }
    state.apply_link(false)?;
    Ok(true)
}

/// Installer cleanup skips entries that belong to another installation.
pub fn uninstall_skill_if_target(link: &Path, source: &Path) -> Result<bool> {
    let state = skill_install_status(link, source)?;
    if !matches!(state, SkillInstallStatus::Installed { .. }) {
        return Ok(false);
    }
    state.apply_link(false)?;
    Ok(true)
}

// Keep the original entry in the same directory so relative targets retain their meaning.
fn replace_link(link: &Path, raw: &Path, replace: impl FnOnce() -> Result<()>) -> Result<()> {
    let backup = link.with_file_name(format!(".ochetos-link-{}", uuid::Uuid::new_v4()));
    rename_exclusive(link, &backup)?;
    let result = (|| {
        if fs::read_link(&backup)? != raw {
            return Err(changed());
        }
        replace()
    })();
    if let Err(error) = result {
        rename_exclusive(&backup, link).map_err(|restore| {
            OchetosError::tr_args(
                "core.skill.restoreFailed",
                &[
                    &error.to_string(),
                    &backup.display().to_string(),
                    &restore.to_string(),
                ],
            )
        })?;
        return Err(error);
    }
    remove_dir_link(&backup, raw).map_err(|e| {
        OchetosError::tr_args(
            "core.skill.cleanupFailed",
            &[&backup.display().to_string(), &e.to_string()],
        )
    })
}

#[cfg(target_os = "macos")]
fn rename_exclusive(from: &Path, to: &Path) -> Result<()> {
    use std::ffi::CString;
    let from = CString::new(from.as_os_str().as_encoded_bytes()).map_err(|_| changed())?;
    let to = CString::new(to.as_os_str().as_encoded_bytes()).map_err(|_| changed())?;
    // SAFETY: Both C strings remain alive throughout the call. RENAME_EXCL protects an occupied destination.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn rename_exclusive(from: &Path, to: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_RENAME_INFO,
        FileRenameInfo, SetFileInformationByHandle,
    };
    let file = fs::OpenOptions::new()
        .access_mode(DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(from)?;
    let name: Vec<u16> = std::path::absolute(to)?.as_os_str().encode_wide().collect();
    let length = u32::try_from(std::mem::size_of_val(name.as_slice())).map_err(|_| changed())?;
    let offset = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let size = (offset + length as usize).max(size_of::<FILE_RENAME_INFO>());
    let mut buffer = vec![0usize; size.div_ceil(size_of::<usize>())];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: The zeroed, aligned buffer holds the header and all UTF-16 units. Zero flags forbid replacement.
    unsafe {
        (*info).FileNameLength = length;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            buffer.as_mut_ptr().cast::<u8>().add(offset).cast(),
            name.len(),
        );
        if SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            u32::try_from(size).map_err(|_| changed())?,
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn create_dir_link(target: &Path, link: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, link)?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn remove_dir_link(link: &Path, raw: &Path) -> Result<()> {
    if fs::read_link(link)? != raw {
        return Err(changed());
    }
    fs::remove_file(link)?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn create_dir_link(target: &Path, link: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_REPARSE_POINT;
    use windows_sys::Win32::System::SystemServices::IO_REPARSE_TAG_MOUNT_POINT;

    // UTF-16 code units for `\\?\` and `\??\`.
    const VERBATIM_PREFIX: [u16; 4] = [0x005C, 0x005C, 0x003F, 0x005C];
    const NT_PREFIX: [u16; 4] = [0x005C, 0x003F, 0x003F, 0x005C];
    const MAX_REPARSE_BUFFER: usize = 16 * 1024;

    let raw_target: Vec<u16> = target.as_os_str().encode_wide().collect();
    let print_name = raw_target
        .strip_prefix(&VERBATIM_PREFIX)
        .unwrap_or(&raw_target);
    let mut substitute = Vec::with_capacity(NT_PREFIX.len() + print_name.len());
    substitute.extend_from_slice(&NT_PREFIX);
    substitute.extend_from_slice(print_name);

    let sub_bytes = u16::try_from(substitute.len() * 2)
        .map_err(|_| OchetosError::coded(ErrorCode::InvalidArgs, "core.cli.invalidInstallPath"))?;
    let print_bytes = u16::try_from(print_name.len() * 2)
        .map_err(|_| OchetosError::coded(ErrorCode::InvalidArgs, "core.cli.invalidInstallPath"))?;
    let reparse_data_len = 8u16
        .checked_add(sub_bytes)
        .and_then(|n| n.checked_add(2))
        .and_then(|n| n.checked_add(print_bytes))
        .and_then(|n| n.checked_add(2))
        .ok_or_else(|| {
            OchetosError::coded(ErrorCode::InvalidArgs, "core.cli.invalidInstallPath")
        })?;
    let total_len = 8usize + usize::from(reparse_data_len);
    if total_len > MAX_REPARSE_BUFFER {
        return Err(OchetosError::coded(
            ErrorCode::InvalidArgs,
            "core.cli.invalidInstallPath",
        ));
    }
    let print_offset = sub_bytes + 2;
    let mut buf = Vec::with_capacity(total_len);
    buf.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    buf.extend_from_slice(&reparse_data_len.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // Reserved
    buf.extend_from_slice(&0u16.to_le_bytes()); // SubstituteNameOffset
    buf.extend_from_slice(&sub_bytes.to_le_bytes()); // SubstituteNameLength
    buf.extend_from_slice(&print_offset.to_le_bytes()); // PrintNameOffset
    buf.extend_from_slice(&print_bytes.to_le_bytes()); // PrintNameLength
    for unit in &substitute {
        buf.extend_from_slice(&unit.to_le_bytes());
    }
    buf.extend_from_slice(&0u16.to_le_bytes());
    for unit in print_name {
        buf.extend_from_slice(&unit.to_le_bytes());
    }
    buf.extend_from_slice(&0u16.to_le_bytes());

    let buf_len = u32::try_from(buf.len())
        .map_err(|_| OchetosError::coded(ErrorCode::InvalidArgs, "core.cli.invalidInstallPath"))?;
    let link_wide: Vec<u16> = link.as_os_str().encode_wide().chain([0]).collect();

    fs::create_dir(link)?;
    let cleanup = std::mem::DropGuard::new(link, |path| {
        let _ = fs::remove_dir(path);
    });
    // SAFETY: `link_wide` is NUL-terminated; `OPEN_EXISTING` opens the directory we just created
    // so `FSCTL_SET_REPARSE_POINT` can turn it into an NTFS mount point.
    let handle = unsafe {
        CreateFileW(
            link_wide.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut returned = 0u32;
    // SAFETY: `handle` is valid and `buf` holds a well-formed `REPARSE_DATA_BUFFER` of `buf_len` bytes.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            FSCTL_SET_REPARSE_POINT,
            buf.as_ptr().cast(),
            buf_len,
            std::ptr::null_mut(),
            0,
            &raw mut returned,
            std::ptr::null_mut(),
        )
    };
    let io_err = (ok == 0).then(std::io::Error::last_os_error);
    // SAFETY: `handle` was acquired by `CreateFileW` above and is closed exactly once.
    let closed = unsafe { CloseHandle(handle) };
    let close_err = (closed == 0).then(std::io::Error::last_os_error);
    if let Some(err) = io_err {
        return Err(err.into());
    }
    if let Some(err) = close_err {
        return Err(err.into());
    }
    std::mem::DropGuard::dismiss(cleanup);
    Ok(())
}

#[cfg(target_os = "windows")]
fn remove_dir_link(link: &Path, raw: &Path) -> Result<()> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_TAG_INFO, FILE_DISPOSITION_INFO,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, FileAttributeTagInfo, FileDispositionInfo, GetFileInformationByHandleEx,
        SetFileInformationByHandle,
    };
    use windows_sys::Win32::System::SystemServices::{
        IO_REPARSE_TAG_MOUNT_POINT, IO_REPARSE_TAG_SYMLINK,
    };
    let file = fs::OpenOptions::new()
        .access_mode(DELETE | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(link)?;
    let handle = file.as_raw_handle();
    let mut tag = FILE_ATTRIBUTE_TAG_INFO {
        FileAttributes: 0,
        ReparseTag: 0,
    };
    // SAFETY: The file owns the handle and the output buffer matches FileAttributeTagInfo.
    if unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileAttributeTagInfo,
            (&raw mut tag).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    if tag.FileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0
        || !matches!(
            tag.ReparseTag,
            IO_REPARSE_TAG_SYMLINK | IO_REPARSE_TAG_MOUNT_POINT
        )
        || fs::read_link(link)? != raw
    {
        return Err(changed());
    }
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    // SAFETY: The validated reparse point remains open without delete sharing until disposition is set.
    if unsafe {
        SetFileInformationByHandle(
            handle,
            FileDispositionInfo,
            (&raw const disposition).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_source(root: &Path, name: &str) -> PathBuf {
        let dir = root.join(name);
        fs::create_dir_all(dir.join("references")).unwrap();
        fs::write(dir.join("SKILL.md"), "skill").unwrap();
        fs::write(dir.join("references/cli-contract.md"), "contract").unwrap();
        dir
    }

    #[test]
    fn skill_link_tracks_absent_installed_conflicting_dangling_and_occupied() {
        let root = std::env::temp_dir().join(format!("ochetos-skill-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = fs::remove_dir_all(dir);
        });
        let bundled = dunce::canonicalize(make_source(&root, "bundled")).unwrap();
        let other = dunce::canonicalize(make_source(&root, "other")).unwrap();
        let link = root.join("agents/skills/ochetos");

        assert_eq!(
            skill_install_status(&link, &bundled).unwrap(),
            SkillInstallStatus::NotInstalled {
                link: link.clone(),
                bundled: bundled.clone(),
            }
        );

        install_skill(&link, &bundled, false).unwrap();
        assert_eq!(
            skill_install_status(&link, &bundled).unwrap(),
            SkillInstallStatus::Installed {
                link: link.clone(),
                target: bundled.clone(),
            }
        );
        // Repeat install targeting the same bundle is idempotent.
        install_skill(&link, &bundled, false).unwrap();

        #[cfg(target_os = "macos")]
        {
            // Relative symlink resolving to the same directory counts as installed.
            fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink("../../bundled", &link).unwrap();
            assert_eq!(
                skill_install_status(&link, &bundled).unwrap(),
                SkillInstallStatus::Installed {
                    link: link.clone(),
                    target: bundled.clone(),
                }
            );
        }

        // Conflicting link requires `force` to replace and leaves the previous target intact.
        assert_eq!(
            install_skill(&link, &other, false).unwrap_err().code(),
            ErrorCode::InvalidConfig
        );
        assert_eq!(
            skill_install_status(&link, &other).unwrap(),
            SkillInstallStatus::Conflicting {
                link: link.clone(),
                target: bundled.clone(),
                bundled: other.clone(),
                dangling: false,
            }
        );
        install_skill(&link, &other, true).unwrap();
        assert_eq!(
            skill_install_status(&link, &other).unwrap(),
            SkillInstallStatus::Installed {
                link: link.clone(),
                target: other.clone(),
            }
        );
        assert!(bundled.join("SKILL.md").is_file());

        // Dangling link reports conflicting and can be relinked with `force`.
        let temp_target = dunce::canonicalize(make_source(&root, "temp-target")).unwrap();
        install_skill(&link, &temp_target, true).unwrap();
        fs::remove_dir_all(&temp_target).unwrap();
        assert_eq!(
            skill_install_status(&link, &bundled).unwrap(),
            SkillInstallStatus::Conflicting {
                link: link.clone(),
                target: temp_target,
                bundled: bundled.clone(),
                dangling: true,
            }
        );
        install_skill(&link, &bundled, true).unwrap();
        assert_eq!(
            skill_install_status(&link, &bundled).unwrap(),
            SkillInstallStatus::Installed {
                link: link.clone(),
                target: bundled.clone(),
            }
        );

        // `uninstall_skill_if_target` skips links pointing elsewhere.
        assert!(!uninstall_skill_if_target(&link, &other).unwrap());
        assert!(uninstall_skill_if_target(&link, &bundled).unwrap());
        assert!(bundled.join("SKILL.md").is_file());
        assert!(!uninstall_skill(&link, &bundled, false).unwrap());

        // Real directory (legacy copy) and regular file are reported occupied and never overwritten.
        let legacy_dir = root.join("legacy-dir");
        fs::create_dir_all(&legacy_dir).unwrap();
        fs::write(legacy_dir.join("notes.md"), "keep").unwrap();
        assert_eq!(
            skill_install_status(&legacy_dir, &bundled).unwrap(),
            SkillInstallStatus::Occupied {
                link: legacy_dir.clone(),
                is_dir: true,
            }
        );
        assert_eq!(
            install_skill(&legacy_dir, &bundled, true)
                .unwrap_err()
                .code(),
            ErrorCode::InvalidConfig
        );
        assert_eq!(
            uninstall_skill(&legacy_dir, &bundled, false)
                .unwrap_err()
                .code(),
            ErrorCode::InvalidConfig
        );
        assert_eq!(
            fs::read_to_string(legacy_dir.join("notes.md")).unwrap(),
            "keep"
        );

        let file_slot = root.join("file-slot");
        fs::write(&file_slot, "keep").unwrap();
        assert_eq!(
            skill_install_status(&file_slot, &bundled).unwrap(),
            SkillInstallStatus::Occupied {
                link: file_slot.clone(),
                is_dir: false,
            }
        );
        assert_eq!(
            install_skill(&file_slot, &bundled, true)
                .unwrap_err()
                .code(),
            ErrorCode::InvalidConfig
        );
        assert_eq!(
            uninstall_skill(&file_slot, &bundled, false)
                .unwrap_err()
                .code(),
            ErrorCode::InvalidConfig
        );
        assert_eq!(fs::read_to_string(&file_slot).unwrap(), "keep");
    }

    #[test]
    fn stale_confirmation_preserves_the_new_link() {
        let root = std::env::temp_dir().join(format!("ochetos-skill-{}", uuid::Uuid::new_v4()));
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = fs::remove_dir_all(dir);
        });
        let bundled = make_source(&root, "bundled");
        let other = make_source(&root, "other");
        let link = root.join("link");
        install_skill(&link, &bundled, false).unwrap();
        let confirmed = skill_install_status(&link, &bundled).unwrap();
        install_skill(&link, &other, true).unwrap();
        assert_eq!(
            confirmed.apply_link(false).unwrap_err().code(),
            ErrorCode::InvalidConfig
        );
        let conflict = skill_install_status(&link, &bundled).unwrap();
        let third = make_source(&root, "third");
        install_skill(&link, &third, true).unwrap();
        assert_eq!(
            conflict.apply_link(true).unwrap_err().code(),
            ErrorCode::InvalidConfig
        );
        assert_eq!(
            dunce::canonicalize(&link).unwrap(),
            dunce::canonicalize(&third).unwrap()
        );
    }

    #[test]
    fn failed_replacement_restores_the_original_directory_link() {
        let root = std::env::temp_dir().join(format!("ochetos-skill-{}", uuid::Uuid::new_v4()));
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = fs::remove_dir_all(dir);
        });
        let source = make_source(&root, "source");
        let link = root.join("link");
        #[cfg(target_os = "macos")]
        std::os::unix::fs::symlink("source", &link).unwrap();
        #[cfg(target_os = "windows")]
        install_skill(&link, &source, false).unwrap();
        let raw = fs::read_link(&link).unwrap();
        let err = replace_link(&link, &raw, || {
            create_dir_link(&source, &link.join("missing/new"))
        })
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::Io);
        assert_eq!(fs::read_link(&link).unwrap(), raw);
        assert_eq!(
            dunce::canonicalize(&link).unwrap(),
            dunce::canonicalize(&source).unwrap()
        );
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    }

    #[test]
    fn rollback_preserves_a_concurrent_entry_and_keeps_the_original_link_recoverable() {
        let root = std::env::temp_dir().join(format!("ochetos-skill-{}", uuid::Uuid::new_v4()));
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = fs::remove_dir_all(dir);
        });
        let source = make_source(&root, "source");
        let link = root.join("link");
        install_skill(&link, &source, false).unwrap();
        let raw = fs::read_link(&link).unwrap();
        let result = replace_link(&link, &raw, || {
            fs::write(&link, "concurrent")?;
            Err(changed())
        });
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&link).unwrap(), "concurrent");
        let backup = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path != &source && path != &link)
            .unwrap();
        assert_eq!(fs::read_link(backup).unwrap(), raw);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn redirected_parent_cannot_read_create_or_remove_external_skill() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("ochetos-redirect-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = fs::remove_dir_all(dir);
        });
        let bundled = make_source(&root, "bundled");
        let external = make_source(&root, "other/ochetos");
        let nested = make_source(&root, "other/inner/target");
        let nested_link = root.join("other/inner/ochetos");
        symlink(&nested, &nested_link).unwrap();
        symlink(root.join("other"), root.join("skills")).unwrap();
        let alias = root.join("skills/ochetos");
        let redirected = root.join("skills/inner/ochetos");
        assert_eq!(
            uninstall_skill(&redirected, &bundled, true)
                .unwrap_err()
                .code(),
            ErrorCode::InvalidConfig
        );
        assert_eq!(
            install_skill(&redirected, &bundled, true)
                .unwrap_err()
                .code(),
            ErrorCode::InvalidConfig
        );
        assert_eq!(fs::read_link(&nested_link).unwrap(), nested);

        assert_eq!(
            skill_install_status(&alias, &bundled).unwrap_err().code(),
            ErrorCode::InvalidConfig
        );
        assert_eq!(
            install_skill(&alias, &bundled, true).unwrap_err().code(),
            ErrorCode::InvalidConfig
        );
        assert_eq!(
            uninstall_skill(&alias, &bundled, false).unwrap_err().code(),
            ErrorCode::InvalidConfig
        );
        assert_eq!(
            fs::read_to_string(external.join("SKILL.md")).unwrap(),
            "skill"
        );
    }
}
