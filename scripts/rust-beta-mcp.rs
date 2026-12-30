//! Compatibility entry point for MCP clients configured by DingDong 1.x.
use std::{ffi::OsString, io, path::Path, process::Command};

fn command(exe: &Path, args: impl Iterator<Item = OsString>) -> io::Result<Command> {
    let contents = exe
        .ancestors()
        .nth(4)
        .filter(|_| exe.ends_with("Contents/MCP/bundle/bin/dingdong_mcp"))
        .ok_or_else(|| io::Error::other("Unexpected DingDong MCP bundle path"))?;
    let mut process = Command::new(contents.join("MacOS/DingDong"));
    let mut args = args.peekable();
    if args.peek().is_none() {
        process.arg("--mcp");
    } else {
        process.args(args);
    }
    Ok(process)
}

#[cfg(not(test))]
fn main() -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe()?.canonicalize()?;
    let mut app = command(&exe, std::env::args_os().skip(1))?;
    let target = Path::new(app.get_program());
    if target.canonicalize()? != target {
        return Err(io::Error::other("Unexpected DingDong executable link"));
    }
    Err(app.exec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_only_the_sibling_executable_with_literal_arguments() -> io::Result<()> {
        let contents = Path::new("/Volumes/Test 叮咚/DingDong.app/Contents");
        let exe = contents.join("MCP/bundle/bin/dingdong_mcp");
        let implicit = command(&exe, std::iter::empty())?;
        assert_eq!(implicit.get_program(), contents.join("MacOS/DingDong"));
        assert_eq!(implicit.get_args().collect::<Vec<_>>(), ["--mcp"]);
        let explicit = ["--profile", "资料 $(literal) 'a b'", "--mcp-server", ""];
        let forwarded = command(&exe, explicit.into_iter().map(OsString::from))?;
        assert_eq!(forwarded.get_args().collect::<Vec<_>>(), explicit);
        assert!(command(Path::new("dingdong_mcp"), std::iter::empty()).is_err());
        Ok(())
    }
}
