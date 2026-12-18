use crate::network::Status;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};
use tailscale::keys::PersistState;
use tempfile::NamedTempFile;
use tokio::sync::watch;

#[derive(Default, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub hostname: String,
    pub keys: PersistState,
    pub enabled: bool,
    #[serde(skip)]
    pub id: usize,
    #[serde(skip)]
    pub enrolled: bool,
    #[serde(skip)]
    pub status: Status,
    #[serde(skip)]
    pub peers: std::sync::Arc<[crate::peers::Peer]>,
    #[serde(skip)]
    pub refresh: Option<watch::Sender<()>>,
}

pub const ALREADY_RUNNING: &str = "Already running. Use `kestrel status` to check connections.";

pub struct Store {
    path: PathBuf,
    _lock: File,
}

impl Store {
    pub fn open(dir: &Path) -> io::Result<(Self, Vec<Profile>)> {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(dir)?;
        let meta = dir.symlink_metadata()?;
        // SAFETY: geteuid has no preconditions.
        if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
            return Err(io::Error::other(
                "Kestrel state must be a private directory owned by the daemon",
            ));
        }
        let lock = File::open(dir)?;
        lock.try_lock().map_err(|error| match error {
            fs::TryLockError::WouldBlock => {
                io::Error::new(io::ErrorKind::WouldBlock, ALREADY_RUNNING)
            }
            fs::TryLockError::Error(error) => error,
        })?;
        let path = dir.join("profiles.json");
        let mut profiles: Vec<Profile> = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Invalid profile data"))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        for profile in &mut profiles {
            profile.enrolled = true;
        }
        Ok((Self { path, _lock: lock }, profiles))
    }

    pub fn save(&self, profiles: &[Profile]) -> io::Result<()> {
        // Never restore abandoned browser logins. NamedTempFile creates a private
        // file in the same directory so replacement is atomic.
        let saved: Vec<_> = profiles.iter().filter(|p| p.enrolled).collect();
        let mut file = NamedTempFile::new_in(self.path.parent().unwrap())?;
        serde_json::to_writer(&mut file, &saved)?;
        file.as_file().sync_all()?;
        file.persist(&self.path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn restores_only_enrolled_devices_with_their_own_keys_and_connection_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        let (store, _) = Store::open(&state).unwrap();
        assert!(matches!(Store::open(&state), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
        let profiles = [
            Profile {
                name: "Personal".into(),
                hostname: "studio".into(),
                enrolled: true,
                enabled: true,
                ..Default::default()
            },
            Profile::default(),
            Profile {
                name: "work".into(),
                enrolled: true,
                ..Default::default()
            },
        ];
        store.save(&profiles).unwrap();
        assert_eq!(
            fs::metadata(&store.path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        drop(store);
        let (_, restored) = Store::open(&state).unwrap();
        assert_eq!(restored.len(), 2);
        for (loaded, original) in restored.iter().zip([&profiles[0], &profiles[2]]) {
            assert_eq!(loaded.enabled, original.enabled);
            assert_eq!(loaded.hostname, original.hostname);
            assert!(
                serde_json::to_vec(&loaded.keys).unwrap()
                    == serde_json::to_vec(&original.keys).unwrap()
            );
        }
    }
}
