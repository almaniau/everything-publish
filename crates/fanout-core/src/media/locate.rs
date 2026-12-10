//! Find ffmpeg and ffprobe: user-configured path, bundled sidecar, or `PATH`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::error::{CoreError, CoreResult};
use crate::settings::FfmpegSource;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Ffmpeg,
    Ffprobe,
}

impl Tool {
    pub fn file_name(self) -> String {
        let base = match self {
            Tool::Ffmpeg => "ffmpeg",
            Tool::Ffprobe => "ffprobe",
        };
        format!("{base}{}", std::env::consts::EXE_SUFFIX)
    }
}

/// Where to look. `path_env` is the `PATH` value (injected for tests); `bundled_dir` is the
/// sidecar folder when the build ships one.
#[derive(Debug, Clone, Copy)]
pub struct Search<'a> {
    pub source: FfmpegSource,
    pub custom_ffmpeg: Option<&'a str>,
    pub path_env: Option<&'a OsStr>,
    pub bundled_dir: Option<&'a Path>,
}

pub fn locate(tool: Tool, search: &Search<'_>) -> CoreResult<PathBuf> {
    let name = tool.file_name();
    let found = match search.source {
        FfmpegSource::Custom => {
            let ffmpeg = search
                .custom_ffmpeg
                .filter(|p| !p.trim().is_empty())
                .ok_or_else(|| CoreError::NotFound("No custom ffmpeg path is set. Choose one in Settings.".into()))?;
            let ffmpeg = PathBuf::from(ffmpeg);
            let candidate = match tool {
                Tool::Ffmpeg => ffmpeg,
                Tool::Ffprobe => ffmpeg.with_file_name(&name),
            };
            is_executable(&candidate).then_some(candidate)
        }
        FfmpegSource::Bundled => in_dir(search.bundled_dir, &name),
        FfmpegSource::System => on_path(search.path_env, &name),
        FfmpegSource::Auto => in_dir(search.bundled_dir, &name).or_else(|| on_path(search.path_env, &name)),
    };
    found.ok_or_else(|| {
        CoreError::NotFound(format!(
            "{name} was not found. Install ffmpeg or choose its location in Settings."
        ))
    })
}

fn in_dir(dir: Option<&Path>, name: &str) -> Option<PathBuf> {
    dir.map(|d| d.join(name)).filter(|p| is_executable(p))
}

fn on_path(path_env: Option<&OsStr>, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path_env?)
        .map(|d| d.join(name))
        .find(|p| is_executable(p))
}

fn is_executable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::fs;

    fn make_tool(dir: &Path, tool: Tool, executable: bool) -> PathBuf {
        let p = dir.join(tool.file_name());
        fs::write(&p, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if executable { 0o755 } else { 0o644 };
            fs::set_permissions(&p, fs::Permissions::from_mode(mode)).unwrap();
        }
        #[cfg(not(unix))]
        let _ = executable;
        p
    }

    fn search(source: FfmpegSource) -> Search<'static> {
        Search {
            source,
            custom_ffmpeg: None,
            path_env: None,
            bundled_dir: None,
        }
    }

    #[test]
    fn custom_path_uses_sibling_ffprobe() {
        let dir = tempfile::tempdir().unwrap();
        let ffmpeg = make_tool(dir.path(), Tool::Ffmpeg, true);
        let ffprobe = make_tool(dir.path(), Tool::Ffprobe, true);
        let custom = ffmpeg.to_string_lossy().to_string();
        let s = Search {
            custom_ffmpeg: Some(&custom),
            ..search(FfmpegSource::Custom)
        };
        assert_eq!(locate(Tool::Ffmpeg, &s).unwrap(), ffmpeg);
        assert_eq!(locate(Tool::Ffprobe, &s).unwrap(), ffprobe);
    }

    #[test]
    fn custom_without_path_or_missing_file_is_not_found() {
        assert!(matches!(
            locate(Tool::Ffmpeg, &search(FfmpegSource::Custom)),
            Err(CoreError::NotFound(_))
        ));
        let s = Search {
            custom_ffmpeg: Some("/definitely/not/here/ffmpeg"),
            ..search(FfmpegSource::Custom)
        };
        assert!(matches!(locate(Tool::Ffprobe, &s), Err(CoreError::NotFound(_))));
    }

    #[test]
    fn system_searches_path_in_order() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let expected = make_tool(b.path(), Tool::Ffprobe, true);
        let path_env = std::env::join_paths([a.path(), b.path()]).unwrap();
        let s = Search {
            path_env: Some(&path_env),
            ..search(FfmpegSource::System)
        };
        assert_eq!(locate(Tool::Ffprobe, &s).unwrap(), expected);
        let empty = OsString::new();
        let s = Search {
            path_env: Some(&empty),
            ..search(FfmpegSource::System)
        };
        assert!(matches!(locate(Tool::Ffprobe, &s), Err(CoreError::NotFound(_))));
    }

    #[cfg(unix)]
    #[test]
    fn non_executable_files_on_path_are_skipped() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        make_tool(a.path(), Tool::Ffmpeg, false);
        let expected = make_tool(b.path(), Tool::Ffmpeg, true);
        let path_env = std::env::join_paths([a.path(), b.path()]).unwrap();
        let s = Search {
            path_env: Some(&path_env),
            ..search(FfmpegSource::System)
        };
        assert_eq!(locate(Tool::Ffmpeg, &s).unwrap(), expected);
    }

    #[test]
    fn bundled_requires_a_sidecar_and_auto_falls_back_to_path() {
        assert!(matches!(
            locate(Tool::Ffmpeg, &search(FfmpegSource::Bundled)),
            Err(CoreError::NotFound(_))
        ));
        let (bundle, sys) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let on_path = make_tool(sys.path(), Tool::Ffmpeg, true);
        let path_env = std::env::join_paths([sys.path()]).unwrap();
        let auto = Search {
            path_env: Some(&path_env),
            bundled_dir: Some(bundle.path()),
            ..search(FfmpegSource::Auto)
        };
        assert_eq!(locate(Tool::Ffmpeg, &auto).unwrap(), on_path);
        let bundled = make_tool(bundle.path(), Tool::Ffmpeg, true);
        assert_eq!(
            locate(Tool::Ffmpeg, &auto).unwrap(),
            bundled,
            "bundled wins in auto mode"
        );
    }
}
