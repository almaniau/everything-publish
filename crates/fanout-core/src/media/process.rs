//! Start helper tools (ffprobe, ffmpeg) without flashing a console window.
//!
//! Release builds use the Windows GUI subsystem, so a console child process
//! would open its own console window unless it is created with
//! `CREATE_NO_WINDOW`. Every helper-tool launch goes through `quiet_command`.

use std::ffi::OsStr;

/// `CREATE_NO_WINDOW` process creation flag from `winbase.h`.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A `Command` for `program` that never opens a console window.
pub fn quiet_command(program: impl AsRef<OsStr>) -> tokio::process::Command {
    #[allow(unused_mut)]
    let mut cmd = tokio::process::Command::new(program);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn runs_the_program_and_captures_output() {
        #[cfg(windows)]
        let out = quiet_command("cmd").args(["/C", "echo ok"]).output().await;
        #[cfg(not(windows))]
        let out = quiet_command("sh").args(["-c", "echo ok"]).output().await;
        let out = out.expect("spawn");
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ok");
    }

    /// The child must not get a console window. `GetConsoleWindow` returns 0
    /// in a process created with `CREATE_NO_WINDOW`.
    #[cfg(windows)]
    #[tokio::test]
    async fn child_has_no_console_window() {
        let script = "Add-Type -Namespace W -Name K -MemberDefinition \
            '[DllImport(\"kernel32.dll\")] public static extern System.IntPtr GetConsoleWindow();'; \
            [W.K]::GetConsoleWindow().ToInt64()";
        let out = quiet_command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .output()
            .await
            .expect("spawn powershell");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0");
    }
}
