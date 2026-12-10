use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const MAX_DEPTH: usize = 4;
pub const MAX_RESULTS: usize = 10;
pub const TIME_BUDGET: Duration = Duration::from_millis(1_500);

pub fn search_roots() -> Vec<PathBuf> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    ["Documents", "Desktop", "Projects", "Code", "pros"]
        .iter()
        .map(|name| home.join(name))
        .filter(|path| path.is_dir())
        .collect()
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

pub fn discover() -> Vec<PathBuf> {
    let mut results = Vec::new();
    let started = Instant::now();

    for root in search_roots() {
        let mut stack = vec![(root.clone(), 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            if started.elapsed() > TIME_BUDGET || results.len() >= MAX_RESULTS {
                return results;
            }
            if depth > MAX_DEPTH {
                continue;
            }
            if dir.join("project.pros").is_file() {
                results.push(dir.clone());
                if results.len() >= MAX_RESULTS {
                    return results;
                }
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }

                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with('.') || name == "build" || name == "node_modules" {
                    continue;
                }
                stack.push((path, depth + 1));
            }
        }
    }

    results
}

pub fn validate(dir: &Path) -> Result<PathBuf, String> {
    let path = expand(dir)?;
    if !path.exists() {
        return Err(format!("path does not exist: {}", path.display()));
    }
    if !path.is_dir() {
        return Err(format!("path is not a directory: {}", path.display()));
    }
    Ok(path)
}

fn expand(dir: &Path) -> Result<PathBuf, String> {
    let text = dir.to_string_lossy().to_string();
    let expanded = if let Some(rest) = text.strip_prefix("~/") {
        match home_dir() {
            Some(home) => home.join(rest),
            None => dir.to_path_buf(),
        }
    } else {
        dir.to_path_buf()
    };
    expanded.canonicalize().or(Ok::<PathBuf, String>(expanded))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_directories() {
        let error = validate(Path::new("definitely/not/here")).unwrap_err();
        assert!(error.contains("does not exist"), "{error}");
    }

    #[test]
    fn accepts_an_existing_directory() {
        let temp = std::env::temp_dir();
        assert!(validate(&temp).is_ok());
    }
}
