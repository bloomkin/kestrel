mod agent;
mod extension;

use clap::Subcommand;
use serde_json::json;
use std::{
    env, fs, io,
    os::unix::fs::{MetadataExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Subcommand, Clone, Copy, PartialEq)]
pub enum Action {
    /// Register the extension and enable updates for this macOS user
    Install,
    /// Check automatic updates and the installed build
    Status,
    /// Rebuild the extension now
    Update,
    /// Disable updates and remove the local sources
    Uninstall,
    #[command(hide = true)]
    Sync,
}

struct Package {
    opt: PathBuf,
    node: PathBuf,
    source: PathBuf,
    revision: String,
}

impl Package {
    fn locate() -> io::Result<Self> {
        let exe = env::current_exe()?.canonicalize()?;
        // Homebrew resolves bin/kestrel into Cellar/kestrel/<version>/bin/kestrel.
        let missing =
            || io::Error::other("Install Kestrel with Homebrew to use the Raycast extension.");
        let prefix = exe.ancestors().nth(5).ok_or_else(missing)?;
        let opt = prefix.join("opt/kestrel");
        if opt.join("bin/kestrel").canonicalize().ok().as_ref() != Some(&exe) {
            return Err(missing());
        }
        let source = opt
            .join("share/kestrel/raycast")
            .canonicalize()
            .map_err(|_| missing())?;
        let node = prefix.join("opt/node/bin/node");
        if !node.is_file() || !source.join("node_modules/.bin/ray").is_file() {
            return Err(io::Error::other(
                "Missing Raycast dependencies. Run brew reinstall timwedde/tap/kestrel.",
            ));
        }
        // A reinstall can replace the keg at the same path.
        let revision = format!("{}:{}", source.display(), source.metadata()?.ino());
        Ok(Self {
            opt,
            node,
            source,
            revision,
        })
    }

    fn current(&self, workspace: &Path) -> bool {
        fs::read_to_string(workspace.join(".revision")).is_ok_and(|v| v == self.revision)
    }

    fn build(&self, workspace: &Path, register: bool) -> io::Result<()> {
        // Raycast stores the source path on registration and writes generated
        // types there. Keep that path stable and the shared keg read-only.
        let temp = tempfile::tempdir_in(workspace.parent().unwrap())?;
        let staging = temp.path().join("new");
        fs::create_dir(&staging)?;
        let mut copy = Command::new("/bin/cp");
        copy.arg("-R");
        for name in ["src", "assets", "package.json", "tsconfig.json"] {
            copy.arg(self.source.join(name));
        }
        if !copy.arg(&staging).status()?.success() {
            return Err(io::Error::other("Could not stage the Raycast extension."));
        }
        symlink(
            self.source.join("node_modules"),
            staging.join("node_modules"),
        )?;
        fs::write(staging.join(".revision"), "")?;
        let previous = temp.path().join("previous");
        let replacing = managed_workspace(workspace)?;
        if replacing {
            fs::rename(workspace, &previous)?;
        }
        let result = fs::rename(&staging, workspace).and_then(|_| {
            if register {
                extension::register(workspace, &self.node)?;
            } else {
                extension::refresh(workspace, &self.node)?;
            }
            fs::write(workspace.join(".revision"), &self.revision)
        });
        if result.is_err() && replacing {
            if !staging.exists() {
                fs::rename(workspace, &staging)?;
            }
            fs::rename(previous, workspace)?;
        }
        result
    }
}

fn managed_workspace(path: &Path) -> io::Result<bool> {
    if !path.try_exists()? {
        return Ok(false);
    }
    if path.is_symlink() || !path.join(".revision").is_file() {
        return Err(io::Error::other(format!(
            "Refusing to replace unmanaged directory {}",
            path.display()
        )));
    }
    Ok(true)
}

pub fn run(action: Action, json: bool) -> io::Result<()> {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return Err(io::Error::other(
            "Run kestrel raycast as your login user without sudo.",
        ));
    }
    let home =
        env::home_dir().ok_or_else(|| io::Error::other("Cannot locate your home directory."))?;
    let root = home.join("Library/Application Support/Kestrel");
    let workspace = root.join("Raycast");
    let installed = agent::installed(&home);
    if action == Action::Status {
        let current = installed && Package::locate()?.current(&workspace);
        if json {
            println!(
                "{}",
                json!({"automatic_updates": installed, "current": current})
            );
        } else if !installed {
            println!("Automatic updates disabled. Run kestrel raycast install to enable them.");
        } else if current {
            println!("Raycast extension up to date. Automatic updates enabled.");
        } else {
            println!("Update pending. Open Raycast or run kestrel raycast update to retry.");
        }
        return Ok(());
    }

    if action == Action::Sync && !installed {
        return Ok(());
    }
    fs::create_dir_all(&root)?;
    let lock = fs::File::open(&root)?;
    match lock.try_lock() {
        Ok(()) => (),
        Err(fs::TryLockError::WouldBlock) if action == Action::Sync => return Ok(()),
        Err(fs::TryLockError::WouldBlock) => {
            return Err(io::Error::other(
                "Another Raycast installation or update is in progress.",
            ));
        }
        Err(fs::TryLockError::Error(error)) => return Err(error),
    }

    let message = if action == Action::Uninstall {
        agent::uninstall(&home)?;
        if managed_workspace(&workspace)? {
            fs::remove_dir_all(&workspace)?;
        }
        "Updates disabled. Remove Kestrel in Raycast Settings → Extensions to finish uninstalling."
    } else {
        if action == Action::Update && !installed {
            return Err(io::Error::other("Run kestrel raycast install first."));
        }
        let package = Package::locate()?;
        if action == Action::Sync && package.current(&workspace) {
            return Ok(());
        }
        if !extension::running() {
            if action == Action::Sync {
                return Ok(());
            }
            return Err(io::Error::other("Open Raycast and try again."));
        }
        package.build(&workspace, action == Action::Install)?;
        if action == Action::Install {
            agent::install(&home, &package.opt)?;
            "Kestrel installed in Raycast. Automatic updates enabled."
        } else {
            "Raycast extension updated."
        }
    };
    if json {
        println!("{}", json!({"ok":true, "message":message}));
    } else if action != Action::Sync {
        println!("{message}");
    }
    Ok(())
}
