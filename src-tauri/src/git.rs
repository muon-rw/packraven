use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use anyhow::{bail, Result};

static PROGRAM: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Returns the git executable, which may sit outside PATH right after packraven installs it.
pub fn program() -> PathBuf {
    let mut cached = PROGRAM.lock().unwrap();
    if let Some(found) = cached.as_ref() {
        return found.clone();
    }
    match candidates().into_iter().find(|candidate| version_of(candidate).is_some()) {
        Some(found) => cached.insert(found).clone(),
        None => PathBuf::from("git"),
    }
}

pub fn version() -> Option<String> {
    version_of(&program())
}

fn version_of(program: &Path) -> Option<String> {
    let mut command = Command::new(program);
    command.arg("--version");
    apply_path(&mut command);
    crate::process::hide_window_std(&mut command);
    let output = command.output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&output.stdout).trim().trim_start_matches("git version ").to_string())
}

fn candidates() -> Vec<PathBuf> {
    let mut found = vec![PathBuf::from("git")];
    if cfg!(windows) {
        for (var, suffix) in [("ProgramW6432", "Git"), ("ProgramFiles", "Git"), ("LOCALAPPDATA", "Programs/Git")] {
            if let Some(base) = std::env::var_os(var) {
                found.push(PathBuf::from(base).join(suffix).join("cmd").join("git.exe"));
            }
        }
    } else if cfg!(target_os = "macos") {
        found.push(PathBuf::from("/opt/homebrew/bin/git"));
        found.push(PathBuf::from("/usr/local/bin/git"));
    }
    found
}

// macOS GUI apps inherit a minimal PATH (/usr/bin:/bin:/usr/sbin:/sbin) that omits Homebrew and
// other package managers, so git can't find git-lfs or credential helpers unless we append them.
fn extra_path_dirs() -> Vec<PathBuf> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let mut dirs = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/opt/local/bin"),
        PathBuf::from("/nix/var/nix/profiles/default/bin"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        dirs.push(home.join(".local/bin"));
        dirs.push(home.join(".nix-profile/bin"));
    }
    dirs
}

fn augmented_path(current: Option<&OsStr>, extras: &[PathBuf]) -> Option<OsString> {
    if extras.is_empty() {
        return None;
    }
    let mut dirs: Vec<PathBuf> = current.map(|path| std::env::split_paths(path).collect()).unwrap_or_default();
    let mut changed = false;
    for dir in extras {
        if !dirs.iter().any(|existing| existing == dir) {
            dirs.push(dir.clone());
            changed = true;
        }
    }
    if !changed {
        return None;
    }
    std::env::join_paths(dirs).ok()
}

fn apply_path(command: &mut Command) {
    if let Some(path) = augmented_path(std::env::var_os("PATH").as_deref(), &extra_path_dirs()) {
        command.env("PATH", path);
    }
}

// We poll `git status`, which otherwise takes index.lock to refresh the index and can make your
// own git commands fail with "index.lock: File exists". Required locks still apply.
pub fn command() -> Command {
    let mut command = Command::new(program());
    apply_path(&mut command);
    crate::process::hide_window_std(&mut command);
    command.env("GIT_OPTIONAL_LOCKS", "0");
    command
}

pub fn async_command() -> tokio::process::Command {
    tokio::process::Command::from(command())
}

pub fn run(dir: &Path, args: &[&str]) -> Result<String> {
    run_accepting(dir, args, &[0])
}

pub fn run_accepting(dir: &Path, args: &[&str], ok_codes: &[i32]) -> Result<String> {
    Ok(String::from_utf8_lossy(&run_raw(dir, args, ok_codes, None)?).into_owned())
}

pub fn run_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    run_raw(dir, args, &[0], None)
}

pub fn run_with_input(dir: &Path, args: &[&str], input: &str) -> Result<String> {
    Ok(String::from_utf8_lossy(&run_raw(dir, args, &[0], Some(input.as_bytes()))?).into_owned())
}

fn run_raw(dir: &Path, args: &[&str], ok_codes: &[i32], input: Option<&[u8]>) -> Result<Vec<u8>> {
    let mut command = command();
    command.current_dir(dir).args(args).env("GIT_TERMINAL_PROMPT", "0");
    let output = match input {
        None => command.output()?,
        Some(input) => {
            command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
            let mut child = command.spawn()?;
            child.stdin.take().expect("stdin is piped").write_all(input)?;
            child.wait_with_output()?
        }
    };
    if !output.status.code().is_some_and(|code| ok_codes.contains(&code)) {
        bail!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(output.stdout)
}

pub fn tracked_files(dir: &Path) -> Result<Vec<String>> {
    Ok(run(dir, &["ls-files", "-z"])?.split('\0').filter(|s| !s.is_empty()).map(String::from).collect())
}

pub fn show(dir: &Path, rev: &str, path: &str) -> Option<String> {
    run(dir, &["show", &format!("{rev}:{path}")]).ok()
}

pub fn last_release_tag(dir: &Path) -> Option<String> {
    run(dir, &["describe", "--tags", "--abbrev=0", "--match", "v*"]).ok().map(|s| s.trim().to_string())
}

pub fn branch(dir: &Path) -> Option<String> {
    run(dir, &["symbolic-ref", "--short", "HEAD"])
        .or_else(|_| run(dir, &["rev-parse", "--abbrev-ref", "HEAD"]))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn changed_files(dir: &Path) -> Vec<String> {
    run(dir, &["status", "--porcelain"])
        .map(|out| out.lines().map(|l| l.get(3..).unwrap_or_default().trim_matches('"').to_string()).collect())
        .unwrap_or_default()
}

pub fn ahead_behind(dir: &Path) -> Option<(u32, u32)> {
    let out = run(dir, &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"]).ok()?;
    let mut parts = out.split_whitespace().filter_map(|p| p.parse().ok());
    Some((parts.next()?, parts.next()?))
}

#[derive(Default, Clone)]
pub struct Identity {
    pub name: String,
    pub email: String,
}

impl Identity {
    // user.* sets both the author and the committer, and git config fills in any part left empty.
    pub fn config_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        for (key, value) in [("user.name", &self.name), ("user.email", &self.email)] {
            if !value.trim().is_empty() {
                args.push("-c".into());
                args.push(format!("{key}={}", value.trim()));
            }
        }
        args
    }

    pub fn is_usable(&self, dir: &Path) -> bool {
        let mut args = self.config_args();
        args.extend(["var", "GIT_COMMITTER_IDENT"].map(String::from));
        run(dir, &args.iter().map(String::as_str).collect::<Vec<_>>()).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn augmented_path_appends_only_missing_dirs() {
        let current = std::env::join_paths([Path::new("/usr/bin"), Path::new("/opt/homebrew/bin")]).unwrap();
        let extras = vec![PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin")];
        let updated = augmented_path(Some(&current), &extras).expect("should add /usr/local/bin");
        let parts: Vec<PathBuf> = std::env::split_paths(&updated).collect();
        assert_eq!(parts, vec![PathBuf::from("/usr/bin"), PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin")]);
    }

    #[test]
    fn augmented_path_skips_when_already_present() {
        let current = std::env::join_paths([Path::new("/opt/homebrew/bin"), Path::new("/usr/local/bin")]).unwrap();
        let extras = vec![PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin")];
        assert_eq!(augmented_path(Some(&current), &extras), None);
    }
}
