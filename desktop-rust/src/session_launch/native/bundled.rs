//! macOS GUI processes often have no user CLI directories on PATH.
use std::path::{Path, PathBuf};

const PATHS: [&str; 2] = [
    "Contents/Resources/codex-cli/bin/codex",
    "Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
];

pub(super) fn executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    meta.is_file()
}

pub(super) fn codex(bundle: &Path, identifier: &str) -> Option<PathBuf> {
    if identifier != "com.openai.codex" || !bundle.is_absolute() {
        return None;
    }
    let root = bundle.canonicalize().ok()?;
    PATHS.iter().find_map(|name| {
        let path = root.join(name).canonicalize().ok()?;
        (path.starts_with(&root) && executable(&path)).then_some(path)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn resolves_both_layouts_inside_registered_bundle_only() -> anyhow::Result<()> {
        for suffix in PATHS {
            let folder = tempfile::tempdir()?;
            let app = folder.path().join("桌面 客户端.app");
            let file = app.join(suffix);
            fs::create_dir_all(file.parent().unwrap())?;
            assert!(codex(&app, "com.openai.codex").is_none());
            fs::write(&file, b"# inert fixture")?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::{PermissionsExt, symlink};
                fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
                assert!(codex(&app, "com.openai.codex").is_none());
                fs::set_permissions(&file, fs::Permissions::from_mode(0o700))?;
                let external = folder.path().join("external");
                fs::rename(&file, &external)?;
                symlink(&external, &file)?;
                assert!(codex(&app, "com.openai.codex").is_none());
                fs::remove_file(&file)?;
                fs::rename(external, &file)?;
            }
            assert!(codex(&app, "example.invalid").is_none());
            assert_eq!(codex(&app, "com.openai.codex"), Some(file.canonicalize()?));
        }
        Ok(())
    }
}
