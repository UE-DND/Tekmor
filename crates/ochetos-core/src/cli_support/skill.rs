use crate::cube_installation::atomic_write_bytes;
use crate::error::{ErrorCode, OchetosError, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// Embedded Agent Skill main markdown file (`skills/ochetos/SKILL.md`).
pub const SKILL_MD: &str = include_str!("../../../../skills/ochetos/SKILL.md");

/// Embedded Agent Skill CLI contract reference (`skills/ochetos/references/cli-contract.md`).
pub const SKILL_CONTRACT_MD: &str =
    include_str!("../../../../skills/ochetos/references/cli-contract.md");

/// Standard user-level installation destinations for the embedded Agent Skill.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SkillTarget {
    /// Shared agent skills directory.
    Agents,
    /// Claude skills directory.
    Claude,
    /// Codex skills directory.
    Codex,
}

/// Resolves the default directory for `target` under the user's home directory.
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

/// Observed installation status of the embedded Agent Skill in a target directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkillInstallStatus {
    /// Neither embedded skill file exists yet.
    NotInstalled { dir: PathBuf },
    /// Both embedded skill files exist and match the current app bundle.
    Installed { dir: PathBuf },
    /// One or both skill files exist with different content or a missing companion file.
    Outdated { dir: PathBuf },
}

fn read_skill_file(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !is_redirected(&meta) => Ok(Some(fs::read(path)?)),
        Ok(_) => Err(OchetosError::coded_args(
            ErrorCode::InvalidConfig,
            "core.skill.notFile",
            &[&path.display().to_string()],
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Checks both managed files. An unreadable file must never trigger automatic repair.
pub fn skill_install_status(dir: &Path) -> Result<SkillInstallStatus> {
    check_skill_dirs(dir)?;
    let skill = read_skill_file(&dir.join("SKILL.md"))?;
    let contract = read_skill_file(&dir.join("references/cli-contract.md"))?;
    let dir = dir.to_path_buf();
    Ok(match (skill.as_deref(), contract.as_deref()) {
        (None, None) => SkillInstallStatus::NotInstalled { dir },
        (Some(a), Some(b)) if a == SKILL_MD.as_bytes() && b == SKILL_CONTRACT_MD.as_bytes() => {
            SkillInstallStatus::Installed { dir }
        }
        _ => SkillInstallStatus::Outdated { dir },
    })
}

/// Overwrites only previously installed skill files on the first launch of a newer version.
pub fn sync_skill_on_upgrade(dir: &Path) -> Result<SkillInstallStatus> {
    let status = skill_install_status(dir)?;
    if matches!(status, SkillInstallStatus::Outdated { .. }) {
        install_skill(dir, true)?;
        return Ok(SkillInstallStatus::Installed {
            dir: dir.to_path_buf(),
        });
    }
    Ok(status)
}

fn is_redirected(meta: &std::fs::Metadata) -> bool {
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

fn check_skill_dirs(dir: &Path) -> Result<()> {
    if let Some(parent) = dir.parent() {
        check_dir(parent)?;
    }
    check_dir(dir)?;
    check_dir(&dir.join("references"))
}

fn check_dir(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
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

/// Both files are checked before either is changed. Keep the previous contract
/// until the skill entry point has been committed.
fn edit_files(dir: &Path, install: bool, force: bool) -> Result<bool> {
    check_skill_dirs(dir)?;
    let skill = dir.join("SKILL.md");
    let contract = dir.join("references/cli-contract.md");
    let old_skill = read_skill_file(&skill)?;
    let old_contract = read_skill_file(&contract)?;
    let present = old_skill.is_some() || old_contract.is_some();
    if install && !force && present {
        return Err(OchetosError::coded_args(
            ErrorCode::InvalidConfig,
            "core.skill.alreadyExists",
            &[&dir.display().to_string()],
        ));
    }
    let new_contract = install.then_some(SKILL_CONTRACT_MD.as_bytes());
    let new_skill = install.then_some(SKILL_MD.as_bytes());
    let changed = old_contract.as_deref() != new_contract;
    if changed {
        write_or_remove(&contract, new_contract)?;
    }
    if old_skill.as_deref() != new_skill
        && let Err(e) = write_or_remove(&skill, new_skill)
    {
        if changed && let Err(rollback) = write_or_remove(&contract, old_contract.as_deref()) {
            return Err(OchetosError::tr_args(
                "core.skill.rollback",
                &[&e.to_string(), &rollback.to_string()],
            ));
        }
        return Err(e);
    }
    Ok(present)
}

fn write_or_remove(path: &Path, bytes: Option<&[u8]>) -> Result<()> {
    match bytes {
        Some(data) => atomic_write_bytes(path, data),
        None => Ok(fs::remove_file(path)?),
    }
}

/// Check access before requesting permission to change the system command.
pub(super) fn preflight(dir: &Path, install: bool) -> Result<()> {
    let status = skill_install_status(dir)?;
    if !install && matches!(status, SkillInstallStatus::NotInstalled { .. }) {
        return Ok(());
    }
    for parent in [dir, &dir.join("references")] {
        let mut existing = parent;
        while !existing.try_exists()? {
            existing = existing
                .parent()
                .ok_or_else(|| OchetosError::tr("cli.missingSkillHome"))?;
        }
        let probe = existing.join(format!(".ochetos-check-{}", uuid::Uuid::new_v4()));
        drop(fs::File::create_new(&probe)?);
        fs::remove_file(probe)?;
    }
    Ok(())
}

/// Installs the two managed files and preserves all other directory entries.
pub fn install_skill(dir: &Path, force: bool) -> Result<Vec<PathBuf>> {
    edit_files(dir, true, force)?;
    Ok(vec![
        dir.join("SKILL.md"),
        dir.join("references/cli-contract.md"),
    ])
}

/// Removes only managed files and prunes empty directories after successful removal.
pub fn uninstall_skill(dir: &Path) -> Result<bool> {
    let removed = edit_files(dir, false, true)?;
    if removed {
        remove_dir_if_empty(&dir.join("references"))?;
        remove_dir_if_empty(dir)?;
    }
    Ok(removed)
}

fn remove_dir_if_empty(dir: &Path) -> Result<()> {
    match std::fs::remove_dir(dir) {
        Ok(()) => Ok(()),
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Ok(())
        }
        Err(err) => Err(OchetosError::Io(err.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    #[test]
    fn redirected_parent_and_file_cannot_modify_external_skill() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("ochetos-redirect-{}", uuid::Uuid::new_v4()));
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = fs::remove_dir_all(dir);
        });
        let external = root.join("other/ochetos");
        fs::create_dir_all(&external).unwrap();
        let file = external.join("SKILL.md");
        fs::write(&file, "outside").unwrap();
        symlink(root.join("other"), root.join("skills")).unwrap();
        let alias = root.join("skills/ochetos");
        let direct = root.join("direct");
        fs::create_dir(&direct).unwrap();
        symlink(&file, direct.join("SKILL.md")).unwrap();
        for dir in [alias, direct] {
            assert_eq!(
                sync_skill_on_upgrade(&dir).unwrap_err().code(),
                ErrorCode::InvalidConfig
            );
            assert_eq!(
                uninstall_skill(&dir).unwrap_err().code(),
                ErrorCode::InvalidConfig
            );
            assert_eq!(fs::read_to_string(&file).unwrap(), "outside");
            assert!(!external.join("references").exists());
        }
    }

    #[test]
    fn upgrade_repairs_partial_install_and_overwrites_only_managed_files() {
        let root = std::env::temp_dir().join(format!("ochetos-upgrade-{}", uuid::Uuid::new_v4()));
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = std::fs::remove_dir_all(dir);
        });
        assert_eq!(
            sync_skill_on_upgrade(&root).unwrap(),
            SkillInstallStatus::NotInstalled { dir: root.clone() }
        );
        assert!(!root.exists());
        std::fs::create_dir_all(root.join("references")).unwrap();
        let custom = root.join("references/notes.md");
        let contract = root.join("references/cli-contract.md");
        std::fs::write(&custom, "preserve").unwrap();
        std::fs::write(&contract, "user edits").unwrap();
        sync_skill_on_upgrade(&root).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("SKILL.md")).unwrap(),
            SKILL_MD
        );
        assert_eq!(
            std::fs::read_to_string(&contract).unwrap(),
            SKILL_CONTRACT_MD
        );
        assert_eq!(std::fs::read_to_string(&custom).unwrap(), "preserve");
        uninstall_skill(&root).unwrap();
        sync_skill_on_upgrade(&root).unwrap();
        assert!(!contract.exists() && !root.join("SKILL.md").exists());
        assert_eq!(std::fs::read_to_string(custom).unwrap(), "preserve");
    }

    #[test]
    fn failed_skill_read_does_not_overwrite_the_other_file() {
        let root = std::env::temp_dir().join(format!("ochetos-read-{}", uuid::Uuid::new_v4()));
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = std::fs::remove_dir_all(dir);
        });
        std::fs::create_dir_all(root.join("references/cli-contract.md")).unwrap();
        let skill = root.join("SKILL.md");
        std::fs::write(&skill, "original").unwrap();
        assert_eq!(
            sync_skill_on_upgrade(&root).unwrap_err().code(),
            ErrorCode::InvalidConfig
        );
        assert_eq!(std::fs::read_to_string(skill).unwrap(), "original");
    }

    #[test]
    fn skill_install_status_tracks_absent_current_and_modified_files() {
        let root = std::env::temp_dir().join(format!("ochetos-skill-{}", uuid::Uuid::new_v4()));
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = std::fs::remove_dir_all(dir);
        });
        assert_eq!(
            skill_install_status(&root).unwrap(),
            SkillInstallStatus::NotInstalled { dir: root.clone() }
        );
        install_skill(&root, false).unwrap();
        assert_eq!(
            skill_install_status(&root).unwrap(),
            SkillInstallStatus::Installed { dir: root.clone() }
        );
        std::fs::write(root.join("SKILL.md"), b"custom").unwrap();
        assert_eq!(
            skill_install_status(&root).unwrap(),
            SkillInstallStatus::Outdated { dir: root }
        );
    }

    #[test]
    fn uninstall_skill_removes_managed_files_prunes_empty_dirs_and_keeps_custom_files() {
        let root = std::env::temp_dir().join(format!("ochetos-skill-rm-{}", uuid::Uuid::new_v4()));
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = std::fs::remove_dir_all(dir);
        });
        assert!(!uninstall_skill(&root).unwrap());

        install_skill(&root, false).unwrap();
        assert!(uninstall_skill(&root).unwrap());
        assert!(!root.exists());

        install_skill(&root, false).unwrap();
        let custom = root.join("notes.md");
        std::fs::write(&custom, b"user").unwrap();
        assert!(uninstall_skill(&root).unwrap());
        assert!(!root.join("SKILL.md").exists());
        assert!(!root.join("references").exists());
        assert_eq!(std::fs::read(&custom).unwrap(), b"user");

        #[cfg(target_os = "macos")]
        {
            let link_dir = root.join("linked-skill");
            let real_dir = root.join("real-skill");
            install_skill(&real_dir, false).unwrap();
            std::os::unix::fs::symlink(&real_dir, &link_dir).unwrap();
            std::fs::write(real_dir.join("SKILL.md"), "external").unwrap();
            assert_eq!(
                sync_skill_on_upgrade(&link_dir).unwrap_err().code(),
                ErrorCode::InvalidConfig
            );
            assert_eq!(
                std::fs::read_to_string(real_dir.join("SKILL.md")).unwrap(),
                "external"
            );
            let err = uninstall_skill(&link_dir).unwrap_err();
            assert_eq!(err.code(), ErrorCode::InvalidConfig);
            assert!(real_dir.join("SKILL.md").is_file());
        }
    }
}
