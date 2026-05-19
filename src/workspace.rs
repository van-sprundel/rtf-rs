use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

const IGNORED_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".obsidian",
    ".svn",
    ".bundle",
    ".cache",
    ".next",
    ".turbo",
    ".venv",
    ".yarn",
    "build",
    "coverage",
    "data",
    "dist",
    "generated",
    "log",
    "mysql",
    "node_modules",
    "storage",
    "sorbet",
    "tmp",
    "vendor",
];
const PROJECT_MARKERS: &[&str] = &[
    ".git",
    "Gemfile",
    "go.mod",
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
];

pub fn detect_projects(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut projects = Vec::new();
    walk_dirs(root, root, &mut |path| {
        if has_project_marker(path) {
            projects.push(path.to_path_buf());
        }
        Ok(())
    })?;
    if !projects.iter().any(|path| path == root) {
        projects.push(root.to_path_buf());
    }
    projects.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    Ok(projects)
}

pub fn source_files(root: &Path, supported_extensions: &[&str]) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    walk_dirs(root, root, &mut |path| {
        let entries = match fs::read_dir(path) {
            Ok(entries) => entries,
            Err(error) if is_skippable_io_error(&error) => return Ok(()),
            Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) if is_skippable_io_error(&error) => continue,
                Err(error) => return Err(error.to_string()),
            };
            let entry_path = entry.path();
            if entry_path.is_file() && is_supported_file(&entry_path, supported_extensions) {
                files.push(entry_path);
            }
        }
        Ok(())
    })?;
    Ok(files)
}

pub fn is_skippable_io_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::NotFound
            | std::io::ErrorKind::PermissionDenied
            | std::io::ErrorKind::InvalidData
    )
}

pub fn nearest_project(root: &Path, file: &Path, projects: &[PathBuf]) -> String {
    for project in projects {
        if file.starts_with(project) {
            return project
                .strip_prefix(root)
                .ok()
                .filter(|path| !path.as_os_str().is_empty())
                .map(posix_path)
                .unwrap_or_else(|| ".".to_string());
        }
    }
    ".".to_string()
}

pub fn posix_path(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn has_project_marker(path: &Path) -> bool {
    PROJECT_MARKERS
        .iter()
        .any(|marker| path.join(marker).exists())
}

fn walk_dirs<F>(root: &Path, current: &Path, callback: &mut F) -> Result<(), String>
where
    F: FnMut(&Path) -> Result<(), String>,
{
    callback(current)?;
    let entries = match fs::read_dir(current) {
        Ok(entries) => entries,
        Err(_) => return Ok(()),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let relative = path.strip_prefix(root).unwrap_or(&path);
        if is_ignored_dir(relative) {
            continue;
        }
        walk_dirs(root, &path, callback)?;
    }
    Ok(())
}

fn is_ignored_dir(relative: &Path) -> bool {
    relative.components().any(|component| {
        let part = component.as_os_str().to_string_lossy();
        IGNORED_DIRS.iter().any(|ignored| ignored == &part.as_ref())
    })
}

fn is_supported_file(path: &Path, supported_extensions: &[&str]) -> bool {
    if path.to_string_lossy().ends_with(".d.ts") {
        return false;
    }
    path.extension()
        .and_then(OsStr::to_str)
        .map(|extension| supported_extensions.contains(&extension))
        .unwrap_or(false)
}
