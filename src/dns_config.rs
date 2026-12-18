//! Split DNS for macOS. Never overwrite another resolver or change global DNS.
use std::{
    collections::BTreeSet,
    fs::{self, Permissions},
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const RESOLVER: &str = "# Managed by kestreld\nnameserver 100.100.100.100\n";
const SEARCH: &str = "# Managed by kestreld\nsearch kestrel.internal\n";
const SEARCH_FILE: &str = "search.kestrel";

pub struct Resolvers {
    dir: PathBuf,
}

impl Default for Resolvers {
    fn default() -> Self {
        Self {
            dir: "/etc/resolver".into(),
        }
    }
}

fn contents(name: &str) -> Option<&'static str> {
    match name {
        SEARCH_FILE => Some(SEARCH),
        "kestrel.internal" => Some(RESOLVER),
        _ => {
            let label = name.strip_suffix(".ts.net")?;
            crate::peers::valid_label(label).then_some(RESOLVER)
        }
    }
}

fn owned(path: &Path, expected: &str) -> io::Result<bool> {
    let meta = path.symlink_metadata()?;
    Ok(meta.is_file()
        && meta.len() == expected.len() as u64
        && fs::read(path)? == expected.as_bytes())
}

impl Resolvers {
    pub fn apply(&mut self, domains: &BTreeSet<String>) -> io::Result<()> {
        let mut wanted = domains.clone();
        if !domains.is_empty() {
            wanted.insert("kestrel.internal".into());
            wanted.insert(SEARCH_FILE.into());
            fs::create_dir_all(&self.dir)?;
        }
        for name in &wanted {
            let data = contents(name).ok_or(io::ErrorKind::InvalidInput)?;
            let path = self.dir.join(name);
            match owned(&path, data) {
                Ok(true) => continue,
                Ok(false) => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("Resolver conflict at {}", path.display()),
                    ));
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            let mut file = NamedTempFile::new_in(&self.dir)?;
            file.write_all(data.as_bytes())?;
            file.as_file()
                .set_permissions(Permissions::from_mode(0o644))?;
            file.persist_noclobber(path)?;
        }
        // Also remove stale files after a crash or a machine restart.
        let entries = match fs::read_dir(&self.dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            other => other?,
        };
        for entry in entries {
            let entry = entry?;
            if let Some(name) = entry.file_name().to_str()
                && !wanted.contains(name)
                && let Some(data) = contents(name)
                && owned(&entry.path(), data)?
            {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }
}

impl Drop for Resolvers {
    fn drop(&mut self) {
        if let Err(e) = self.apply(&BTreeSet::new()) {
            eprintln!("DNS cleanup failed: {e}");
        }
    }
}

#[test]
fn resolver_lifecycle_respects_foreign_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut resolvers = Resolvers {
        dir: dir.path().to_owned(),
    };
    let path = |name: &str| dir.path().join(name);
    fs::write(path("old.ts.net"), RESOLVER).unwrap();
    resolvers
        .apply(&BTreeSet::from(["test.ts.net".into()]))
        .unwrap();
    assert!(!path("old.ts.net").exists());
    assert!(path(SEARCH_FILE).exists());
    fs::write(path("test.ts.net"), "foreign").unwrap();
    assert!(
        resolvers
            .apply(&BTreeSet::from(["test.ts.net".into()]))
            .is_err()
    );
    assert!(
        resolvers
            .apply(&BTreeSet::from(["../bad.ts.net".into()]))
            .is_err()
    );
    drop(resolvers);
    assert_eq!(fs::read_to_string(path("test.ts.net")).unwrap(), "foreign");
    assert!(!path(SEARCH_FILE).exists());
}
