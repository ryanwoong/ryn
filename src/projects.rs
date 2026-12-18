use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub fn load(config: &Path) -> io::Result<Vec<PathBuf>> {
    let data = match fs::read(config.join("projects.json")) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let paths: Vec<PathBuf> = serde_json::from_slice(&data)?;
    if paths.iter().any(|path| !path.is_absolute()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Expected absolute project paths",
        ));
    }
    Ok(paths)
}

fn save(config: &Path, projects: &[PathBuf]) -> io::Result<()> {
    fs::create_dir_all(config)?;
    gtk::glib::file_set_contents(
        config.join("projects.json"),
        &serde_json::to_vec_pretty(projects)?,
    )
    .map_err(io::Error::other)
}

pub fn add(config: &Path, folder: &Path) -> io::Result<PathBuf> {
    let path = folder.canonicalize()?;
    if !path.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            "Choose a project folder",
        ));
    }
    let mut projects = load(config)?;
    if !projects.contains(&path) {
        projects.push(path.clone());
        save(config, &projects)?;
    }
    Ok(path)
}

pub fn remove(config: &Path, folder: &Path) -> io::Result<()> {
    let mut projects = load(config)?;
    projects.retain(|p| p != folder);
    save(config, &projects)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_additions_persist_and_removing_keeps_files() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("config");
        let folder = root.path().join("my project");
        fs::create_dir(&folder).unwrap();
        let file = folder.join("source");
        fs::write(&file, "hello").unwrap();
        assert!(load(&config).unwrap().is_empty());
        assert!(add(&config, &file).is_err());
        assert!(!config.exists());
        let path = add(&config, &folder).unwrap();
        let alias = root.path().join("alias");
        std::os::unix::fs::symlink(&folder, &alias).unwrap();
        assert_eq!(add(&config, &alias).unwrap(), path);
        assert_eq!(load(&config).unwrap(), std::slice::from_ref(&path));
        remove(&config, &path).unwrap();
        assert!(load(&config).unwrap().is_empty());
        assert_eq!(fs::read_to_string(file).unwrap(), "hello");
    }

    #[test]
    fn invalid_registry_is_never_overwritten() {
        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("projects.json");
        fs::write(&registry, r#"["."]"#).unwrap();
        assert!(add(root.path(), root.path()).is_err());
        assert_eq!(fs::read_to_string(registry).unwrap(), r#"["."]"#);
    }
}
