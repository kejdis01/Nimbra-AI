//! Finding a provider's program as an absolute path, without a shell and without the system's
//! own search (which on Windows looks in Nimbra's folder first).
//!
//! An npm install leaves a `.cmd` script, which would run through `cmd.exe` and have its
//! arguments parsed again. It is never run: it is read for the program it starts, and that
//! is run directly instead (with `node.exe` for a script).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::provider::AiError;

/// What to run: a program, or a script and the node that runs it.
#[derive(Debug, Clone, PartialEq)]
pub enum Program {
    Exe(PathBuf),
    Node { node: PathBuf, script: PathBuf },
}

impl Program {
    /// The program to start, and the arguments that come before Nimbra's own.
    pub fn command(&self) -> (PathBuf, Vec<OsString>) {
        match self {
            Self::Exe(exe) => (exe.clone(), Vec::new()),
            Self::Node { node, script } => (node.clone(), vec![script.clone().into_os_string()]),
        }
    }
}

/// Where to look, and for what.
pub struct Search<'a> {
    /// The program's name without extension ("claude").
    pub name: &'a str,
    /// The path the user set in Settings: only it is used when set.
    pub configured: Option<&'a Path>,
    /// The `PATH` to search.
    pub path: Option<OsString>,
    /// Places the program's own installer puts it, tried after `PATH`.
    pub known: Vec<PathBuf>,
}

impl Search<'_> {
    pub fn find(&self) -> Result<Program, AiError> {
        if let Some(path) = self.configured {
            return if path.is_absolute() && path.is_file() {
                program_at(path, self.path.as_ref())
            } else {
                Err(AiError::NotFound)
            };
        }
        let exe = format!("{}.exe", self.name);
        let dirs = path_dirs(self.path.as_ref());
        if let Some(found) = dirs.iter().map(|dir| dir.join(&exe)).find(|p| p.is_file()) {
            return Ok(Program::Exe(found));
        }
        if let Some(found) = self.known.iter().find(|p| p.is_absolute() && p.is_file()) {
            return Ok(Program::Exe(found.clone()));
        }
        let cmd = format!("{}.cmd", self.name);
        match dirs.iter().map(|dir| dir.join(&cmd)).find(|p| p.is_file()) {
            Some(shim) => program_at(&shim, self.path.as_ref()),
            None => Err(AiError::NotFound),
        }
    }
}

/// The absolute folders of a `PATH`: empty and relative entries (the current folder) skipped.
fn path_dirs(path: Option<&OsString>) -> Vec<PathBuf> {
    path.map(|path| {
        std::env::split_paths(path)
            .filter(|dir| dir.is_absolute())
            .collect()
    })
    .unwrap_or_default()
}

/// A program at a known path: an `.exe` as it is, an npm `.cmd` followed to what it starts.
fn program_at(path: &Path, search_path: Option<&OsString>) -> Result<Program, AiError> {
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    match extension.as_deref() {
        Some("exe") => Ok(Program::Exe(path.to_path_buf())),
        Some("cmd") => {
            let text = std::fs::read(path).map_err(|_| AiError::NpmShim)?;
            follow_shim(path, &String::from_utf8_lossy(&text), search_path)
        }
        _ => Err(AiError::NotFound),
    }
}

/// What an npm shim starts. npm writes it as `"%dp0%\node_modules\…\cli.js" %*` (or `.exe`),
/// with `%dp0%` its own folder; the program must be inside that folder.
fn follow_shim(
    shim: &Path,
    text: &str,
    search_path: Option<&OsString>,
) -> Result<Program, AiError> {
    let dir = shim.parent().ok_or(AiError::NpmShim)?;
    let target = text
        .split('"')
        .filter_map(|part| {
            part.strip_prefix("%dp0%\\")
                .or_else(|| part.strip_prefix("%~dp0\\"))
        })
        .find(|part| {
            let lower = part.to_ascii_lowercase();
            lower.starts_with("node_modules\\")
                && (lower.ends_with(".js") || lower.ends_with(".exe"))
        })
        .ok_or(AiError::NpmShim)?;
    if target
        .split('\\')
        .any(|part| part == ".." || part.contains('%'))
    {
        return Err(AiError::NpmShim);
    }
    let target = dir.join(target);
    if !target.is_file() {
        return Err(AiError::NpmShim);
    }
    if target
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return Ok(Program::Exe(target));
    }
    let beside = dir.join("node.exe");
    let node = if beside.is_file() {
        beside
    } else {
        path_dirs(search_path)
            .into_iter()
            .map(|d| d.join("node.exe"))
            .find(|p| p.is_file())
            .ok_or(AiError::NpmShim)?
    };
    Ok(Program::Node {
        node,
        script: target,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of fake files for one test.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("nimbra-ai-locate-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self, relative: &str, text: &str) -> PathBuf {
            let path = self.0.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }

        fn sub(&self, relative: &str) -> PathBuf {
            let path = self.0.join(relative);
            std::fs::create_dir_all(&path).unwrap();
            path
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn joined(dirs: &[&Path]) -> OsString {
        std::env::join_paths(dirs).unwrap()
    }

    fn search<'a>(path: Option<OsString>, known: Vec<PathBuf>) -> Search<'a> {
        Search {
            name: "claude",
            configured: None,
            path,
            known,
        }
    }

    const SHIM: &str = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\n\
        SETLOCAL\r\nCALL :find_dp0\r\n\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) \
        ELSE (\r\n  SET \"_prog=node\"\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \
        \"%_prog%\"  \"%dp0%\\node_modules\\@anthropic-ai\\claude-code\\cli.js\" %*\r\n";

    #[test]
    fn finds_the_exe_on_path_in_order() {
        let dir = Dir::new("order");
        let first = dir.sub("first");
        let second = dir.sub("second");
        let exe = dir.file("second/claude.exe", "");
        dir.file("third/claude.exe", "");
        let found = search(
            Some(joined(&[&first, &second, &dir.0.join("third")])),
            vec![],
        )
        .find();
        assert_eq!(found, Ok(Program::Exe(exe)));
    }

    #[test]
    fn skips_relative_and_empty_path_entries() {
        let dir = Dir::new("relative");
        dir.file("claude.exe", "");
        let path = OsString::from(format!(".;;relative;{}", dir.sub("empty").display()));
        assert_eq!(search(Some(path), vec![]).find(), Err(AiError::NotFound));
    }

    #[test]
    fn tries_known_places_after_path() {
        let dir = Dir::new("known");
        let known = dir.file("home/.local/bin/claude.exe", "");
        let found = search(Some(joined(&[&dir.sub("empty")])), vec![known.clone()]).find();
        assert_eq!(found, Ok(Program::Exe(known)));
    }

    #[test]
    fn the_configured_path_is_the_only_one_used() {
        let dir = Dir::new("configured");
        let on_path = dir.file("bin/claude.exe", "");
        let chosen = dir.file("tools/claude.exe", "");
        let mut s = search(Some(joined(&[on_path.parent().unwrap()])), vec![]);
        s.configured = Some(&chosen);
        assert_eq!(s.find(), Ok(Program::Exe(chosen.clone())));
        let missing = dir.0.join("nowhere/claude.exe");
        s.configured = Some(&missing);
        assert_eq!(s.find(), Err(AiError::NotFound));
        let relative = PathBuf::from("claude.exe");
        s.configured = Some(&relative);
        assert_eq!(s.find(), Err(AiError::NotFound));
    }

    #[test]
    fn follows_an_npm_shim_to_node_and_its_script() {
        let dir = Dir::new("npm");
        let npm = dir.sub("npm");
        dir.file("npm/claude.cmd", SHIM);
        let script = dir.file("npm/node_modules/@anthropic-ai/claude-code/cli.js", "");
        let node = dir.file("nodejs/node.exe", "");
        let found = search(Some(joined(&[&npm, node.parent().unwrap()])), vec![]).find();
        assert_eq!(found, Ok(Program::Node { node, script }));
    }

    #[test]
    fn prefers_node_beside_the_shim() {
        let dir = Dir::new("beside");
        let npm = dir.sub("npm");
        dir.file("npm/claude.cmd", SHIM);
        let script = dir.file("npm/node_modules/@anthropic-ai/claude-code/cli.js", "");
        let node = dir.file("npm/node.exe", "");
        dir.file("nodejs/node.exe", "");
        let found = search(Some(joined(&[&npm, &dir.0.join("nodejs")])), vec![]).find();
        assert_eq!(found, Ok(Program::Node { node, script }));
    }

    #[test]
    fn an_exe_beats_a_shim() {
        let dir = Dir::new("exe-first");
        let npm = dir.sub("npm");
        dir.file("npm/claude.cmd", SHIM);
        let exe = dir.file("native/claude.exe", "");
        let found = search(Some(joined(&[&npm, exe.parent().unwrap()])), vec![]).find();
        assert_eq!(found, Ok(Program::Exe(exe)));
    }

    #[test]
    fn a_shim_that_cannot_be_followed_is_refused() {
        let dir = Dir::new("bad-shim");
        let npm = dir.sub("npm");
        let path = Some(joined(&[&npm]));
        // Its script is missing.
        dir.file("npm/claude.cmd", SHIM);
        assert_eq!(search(path.clone(), vec![]).find(), Err(AiError::NpmShim));
        // It points outside its folder.
        dir.file(
            "npm/claude.cmd",
            "\"%_prog%\" \"%dp0%\\node_modules\\..\\..\\evil.js\" %*",
        );
        assert_eq!(search(path.clone(), vec![]).find(), Err(AiError::NpmShim));
        // It names no script at all.
        dir.file("npm/claude.cmd", "@echo off\r\nstart calc.exe\r\n");
        assert_eq!(search(path, vec![]).find(), Err(AiError::NpmShim));
    }

    #[test]
    fn nothing_found_is_not_found() {
        let dir = Dir::new("none");
        assert_eq!(
            search(Some(joined(&[&dir.0])), vec![dir.0.join("claude.exe")]).find(),
            Err(AiError::NotFound)
        );
        assert_eq!(search(None, vec![]).find(), Err(AiError::NotFound));
    }
}
