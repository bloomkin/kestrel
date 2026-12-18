use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::json;
use tempfile::NamedTempFile;

const LABEL: &str = "com.github.timwedde.kestrel.raycast";

fn plist(home: &Path) -> PathBuf {
    home.join("Library/LaunchAgents")
        .join(format!("{LABEL}.plist"))
}

pub(super) fn installed(home: &Path) -> bool {
    plist(home).is_file()
}

fn domain() -> io::Result<String> {
    let uid = unsafe { libc::geteuid() };
    if uid == 0 {
        return Err(io::Error::other("Manage Raycast integration without sudo"));
    }
    Ok(format!("gui/{uid}"))
}

fn run(command: &mut Command) -> io::Result<()> {
    let output = command.output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "{command:?} failed ({}): {}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(())
}

fn unload(domain: &str) -> io::Result<()> {
    let service = format!("{domain}/{LABEL}");
    if Command::new("/bin/launchctl")
        .args(["print", &service])
        .output()?
        .status
        .success()
    {
        run(Command::new("/bin/launchctl").args(["bootout", &service]))?;
    }
    Ok(())
}

pub(super) fn install(home: &Path, opt: &Path) -> io::Result<()> {
    let domain = domain()?;
    let path = plist(home);
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let file = NamedTempFile::new_in(dir)?;
    // Homebrew replaces the opt symlink. Watch its parent and retry missed updates.
    let config = json!({
        "Label": LABEL,
        "ProgramArguments": [opt.join("bin/kestrel"), "raycast", "sync"],
        "RunAtLoad": true,
        "WatchPaths": [opt.parent().unwrap()],
        "StartInterval": 300,
        "ThrottleInterval": 30,
    });
    serde_json::to_writer(&file, &config)?;
    run(Command::new("/usr/bin/plutil")
        .args(["-convert", "xml1"])
        .arg(file.path()))?;
    unload(&domain)?;
    file.persist(&path)?;
    if let Err(error) = run(Command::new("/bin/launchctl")
        .args(["bootstrap", &domain])
        .arg(&path))
    {
        fs::remove_file(path)?;
        return Err(error);
    }
    Ok(())
}

pub(super) fn uninstall(home: &Path) -> io::Result<()> {
    unload(&domain()?)?;
    match fs::remove_file(plist(home)) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
