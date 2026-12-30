//! Helpers for creating real temporary Git repositories in integration tests.

use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

/// Temporary Git repository fixture managed by `tempfile::TempDir`.
#[derive(Debug)]
pub struct TempGitRepo {
    dir: TempDir,
}

impl TempGitRepo {
    /// Creates a new temporary directory initialized as a Git repository on branch `main`.
    ///
    /// # Panics
    ///
    /// Panics if creating the temporary directory or invoking `git init`/`git config` fails.
    #[must_use]
    pub fn new() -> Self {
        let dir = TempDir::new().expect("create temp git repo dir");
        let repo = Self { dir };
        repo.git(&["init", "-b", "main"]);
        repo.git(&["config", "user.name", "Doctree Test"]);
        repo.git(&["config", "user.email", "doctree-test@example.com"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo
    }

    /// Returns the filesystem root of the temporary repository.
    #[must_use]
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Writes UTF-8 content to a repository-relative path, creating parent directories.
    ///
    /// # Panics
    ///
    /// Panics if creating directories or writing the file fails.
    pub fn write_file(&self, rel_path: &str, content: &str) {
        let target = self.path().join(rel_path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(&target, content).expect("write fixture file");
    }

    /// Removes a repository-relative file if it exists.
    ///
    /// # Panics
    ///
    /// Panics if removing the file fails.
    pub fn remove_file(&self, rel_path: &str) {
        let target = self.path().join(rel_path);
        fs::remove_file(&target).expect("remove fixture file");
    }

    /// Copies a directory tree recursively into the repository under `dst_rel`
    /// (or into the repository root when `dst_rel` is `""`).
    ///
    /// # Panics
    ///
    /// Panics if reading or copying any file fails.
    pub fn copy_dir(&self, src: &Path, dst_rel: &str) {
        let dst = if dst_rel.is_empty() {
            self.path().to_path_buf()
        } else {
            self.path().join(dst_rel)
        };
        copy_dir_recursive(src, &dst);
    }

    /// Stages all changes and commits them, returning the full commit SHA.
    #[allow(clippy::must_use_candidate)]
    pub fn commit_all(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-m", message]);
        self.git(&["rev-parse", "HEAD"]).trim().to_owned()
    }

    /// Creates a lightweight Git tag pointing at `HEAD`.
    pub fn tag(&self, name: &str) {
        self.git(&["tag", name]);
    }

    /// Creates an annotated Git tag pointing at `HEAD`.
    pub fn annotated_tag(&self, name: &str, message: &str) {
        self.git(&["tag", "-a", name, "-m", message]);
    }

    /// Runs `git -C <repo>` with sanitized author/committer config and returns stdout.
    ///
    /// # Panics
    ///
    /// Panics if spawning `git` fails or it exits with a non-zero status.
    #[allow(clippy::must_use_candidate)]
    pub fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(self.path())
            .args(args)
            .env("GIT_AUTHOR_NAME", "Doctree Test")
            .env("GIT_AUTHOR_EMAIL", "doctree-test@example.com")
            .env("GIT_COMMITTER_NAME", "Doctree Test")
            .env("GIT_COMMITTER_EMAIL", "doctree-test@example.com")
            .output()
            .expect("spawn git command");
        assert!(
            output.status.success(),
            "git {args:?} failed ({}):\nstdout: {}\nstderr: {}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }
}

impl Default for TempGitRepo {
    fn default() -> Self {
        Self::new()
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create destination dir");
    for entry in fs::read_dir(src).expect("read source dir") {
        let entry = entry.expect("read dir entry");
        let file_type = entry.file_type().expect("read file type");
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&src_path, &dst_path);
        } else {
            fs::copy(&src_path, &dst_path).expect("copy fixture file");
        }
    }
}
