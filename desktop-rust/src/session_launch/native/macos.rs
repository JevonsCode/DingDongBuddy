//! Finder paths and client URLs must never be interpreted interchangeably.
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSString, NSURL};
use std::path::Path;

pub(super) fn protocol(scheme: &str) -> bool {
    if !matches!(scheme, "codex" | "claude" | "cursor") {
        return false;
    }
    autoreleasepool(|_| {
        NSURL::URLWithString(&NSString::from_str(&format!("{scheme}://"))).is_some_and(|url| {
            NSWorkspace::sharedWorkspace()
                .URLForApplicationToOpenURL(&url)
                .is_some()
        })
    })
}

pub(super) fn bundled_codex() -> Option<std::path::PathBuf> {
    autoreleasepool(|_| {
        let url = NSURL::URLWithString(&NSString::from_str("codex://threads/"))?;
        let application = NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&url)?;
        if !application.isFileURL() {
            return None;
        }
        let bundle = objc2_foundation::NSBundle::bundleWithURL(&application)?;
        let identifier = bundle.bundleIdentifier()?.to_string();
        super::bundled::codex(Path::new(&application.path()?.to_string()), &identifier)
    })
}

pub(super) fn open_client(url: &str) -> bool {
    autoreleasepool(|_| {
        let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) else {
            return false;
        };
        let workspace = NSWorkspace::sharedWorkspace();
        workspace.URLForApplicationToOpenURL(&url).is_some() && workspace.openURL(&url)
    })
}

pub(super) fn open_folder(directory: &Path) -> bool {
    let Some(path) = directory.to_str() else {
        return false;
    };
    // A nil selection opens the folder itself, including names with spaces
    // and URL punctuation. Never ask Launch Services to run an app bundle.
    autoreleasepool(|_| {
        NSWorkspace::sharedWorkspace()
            .selectFile_inFileViewerRootedAtPath(None, &NSString::from_str(path))
    })
}
