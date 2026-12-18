use std::{
    env, fs,
    io::{self, Error},
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(super) fn running() -> bool {
    Command::new("/usr/bin/pgrep")
        .args([
            "-x",
            "-u",
            &unsafe { libc::geteuid() }.to_string(),
            "Raycast",
        ])
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub(super) fn register(source: &Path, node: &Path) -> io::Result<()> {
    build(source, node, true)
}

pub(super) fn refresh(source: &Path, node: &Path) -> io::Result<()> {
    build(source, node, false)
}

fn build(source: &Path, node: &Path, develop: bool) -> io::Result<()> {
    if !running() {
        return Err(Error::other("Open Raycast and try again"));
    }
    let installed = env::home_dir()
        .ok_or_else(|| Error::other("Cannot locate the home directory"))?
        .join(".config/raycast/extensions/kestrel");
    // ray develop forcibly stops any process recorded in this file.
    if installed.join("cli.pid").try_exists()? {
        return Err(Error::other(
            "Stop the Kestrel Raycast development session first",
        ));
    }
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(source.join("package.json"))?)?;
    if manifest["name"] != "kestrel" {
        return Err(Error::other("Expected the Kestrel Raycast extension"));
    }

    let bin = node
        .parent()
        .ok_or_else(|| Error::other("Missing Node path"))?;
    let path = env::join_paths(
        std::iter::once(bin.to_owned())
            .chain(env::split_paths(&env::var_os("PATH").unwrap_or_default())),
    )
    .map_err(Error::other)?;
    let log = tempfile::NamedTempFile::new()?;
    let args: &[&str] = if develop {
        &["develop", "-I"]
    } else {
        &["build", "-e", "dist", "-I"]
    };
    let mut child = Command::new(node)
        .arg("node_modules/@raycast/api/bin/run.js")
        .args(args)
        .current_dir(source)
        .env("NO_COLOR", "1")
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(log.as_file().try_clone()?)
        .stderr(log.as_file().try_clone()?)
        .process_group(0)
        .spawn()
        .map_err(|e| {
            Error::other(format!(
                "Cannot run Raycast CLI with {}: {e}",
                node.display()
            ))
        })?;

    let result = wait_for_build(&mut child, log.path(), develop);
    if result.is_err() && child.try_wait().ok().flatten().is_none() {
        // Include the CLI's log stream and compiler subprocesses in cleanup.
        unsafe { libc::killpg(child.id() as _, libc::SIGTERM) };
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(100));
            if let Ok(Some(_)) = child.try_wait() {
                return result;
            }
        }
        unsafe { libc::killpg(child.id() as _, libc::SIGKILL) };
        let _ = child.wait();
    }
    result?;
    if !running() {
        return Err(Error::other("Raycast closed during the extension update"));
    }
    let commands = manifest["commands"]
        .as_array()
        .ok_or_else(|| Error::other("Missing Raycast commands"))?;
    if !installed.join("package.json").is_file()
        || commands.iter().any(|cmd| {
            cmd["name"]
                .as_str()
                .is_none_or(|name| !installed.join(format!("{name}.js")).is_file())
        })
    {
        return Err(Error::other("Raycast extension build is incomplete"));
    }
    Ok(())
}

fn wait_for_build(child: &mut Child, log: &Path, develop: bool) -> io::Result<()> {
    let mut deadline = Instant::now() + Duration::from_secs(60);
    let mut stopping = false;
    loop {
        let status = child.try_wait()?;
        let bytes = fs::read(log)?;
        let output = String::from_utf8_lossy(&bytes);
        let built = output.contains("built extension successfully");
        if output.contains("cannot notify Raycast") || output.contains("Raycast is not running") {
            return Err(Error::other(format!(
                "Raycast notification failed: {output}"
            )));
        }
        if output.contains("error  - ") {
            return Err(Error::other(format!("Raycast build failed: {output}")));
        }
        if let Some(status) = status {
            if status.success() && built {
                return Ok(());
            }
            return Err(Error::other(format!(
                "Raycast build failed ({status}): {output}"
            )));
        }
        if Instant::now() >= deadline {
            return Err(Error::other(format!("Raycast CLI timed out: {output}")));
        }
        if develop && built && !stopping {
            // ray develop debounces build-success for 300 ms. SIGTERM then
            // lets it notify Raycast of shutdown and remove its PID file.
            thread::sleep(Duration::from_millis(500));
            unsafe { libc::killpg(child.id() as _, libc::SIGTERM) };
            stopping = true;
            deadline = Instant::now() + Duration::from_secs(5);
        }
        thread::sleep(Duration::from_millis(100));
    }
}
