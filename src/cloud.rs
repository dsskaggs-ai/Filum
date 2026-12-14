use std::{
    fs, io,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone)]
pub struct Remote {
    pub name: String,
    pub provider: String,
}

impl Remote {
    pub fn provider_name(&self) -> &str {
        match self.provider.as_str() {
            "drive" => "Google Drive",
            "onedrive" => "OneDrive",
            other => other,
        }
    }

    pub fn path(&self) -> PathBuf {
        let name = Path::new(&self.name);
        let key = if matches!(
            name.components().next(),
            Some(std::path::Component::Normal(_))
        ) && name.components().count() == 1
            && name.file_name() == Some(name.as_os_str())
        {
            self.name.clone()
        } else {
            let encoded = self
                .name
                .bytes()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            format!("remote-{encoded}")
        };
        // Keep existing mount paths valid for pinned folders and shelf entries.
        gtk::glib::user_data_dir()
            .join("stow")
            .join("mounts")
            .join(key)
    }

    pub fn mounted(&self) -> bool {
        let path = self.path();
        let path = path.canonicalize().unwrap_or(path);
        let escaped = path
            .to_string_lossy()
            .replace('\\', "\\134")
            .replace(' ', "\\040")
            .replace('\t', "\\011")
            .replace('\n', "\\012");
        fs::read_to_string("/proc/self/mountinfo").is_ok_and(|info| {
            info.lines()
                .any(|line| line.split_whitespace().nth(4) == Some(escaped.as_str()))
        })
    }
}

pub fn installed() -> bool {
    find_program("rclone").is_some()
}

pub fn remotes() -> Result<Vec<Remote>, String> {
    let output = Command::new("rclone")
        .args(["listremotes", "--long"])
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let mut remotes = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (name, provider) = line.trim().rsplit_once(char::is_whitespace)?;
            let name = name.trim_end().strip_suffix(':')?;
            Some(Remote {
                name: name.into(),
                provider: provider.into(),
            })
        })
        .collect::<Vec<_>>();
    remotes.sort_by_key(|remote| remote.name.to_lowercase());
    Ok(remotes)
}

pub fn mount(remote: &Remote) -> Result<PathBuf, String> {
    let path = remote.path();
    if remote.mounted() {
        return Ok(path);
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&path)
        .map_err(|error| error.to_string())?;
    let output = Command::new("rclone")
        .args(["mount", &format!("{}:", remote.name)])
        .arg(&path)
        .args([
            "--daemon",
            "--daemon-wait",
            "20s",
            "--vfs-cache-mode",
            "writes",
            "--vfs-write-back",
            "0s",
        ])
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Could not mount {}. {}",
            remote.name,
            message.trim()
        ));
    }
    if !remote.mounted() {
        return Err(format!(
            "{} did not appear in the system mount table.",
            remote.name
        ));
    }
    Ok(path)
}

pub fn unmount(remote: &Remote) -> Result<(), String> {
    if !remote.mounted() {
        return Ok(());
    }
    let tool = find_program("fusermount3")
        .or_else(|| find_program("fusermount"))
        .ok_or("Install fuse3 to disconnect mounted drives.")?;
    let output = Command::new(tool)
        .arg("-u")
        .arg(remote.path())
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

fn find_program(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|file| {
                use std::os::unix::fs::PermissionsExt;
                file.metadata()
                    .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            })
    })
}

pub fn configure(provider: &str, name: &str) -> Result<(), String> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
    {
        return Err(
            "Use letters, numbers, hyphens, and underscores for the connection name.".into(),
        );
    }
    if !matches!(provider, "drive" | "onedrive") {
        return Err("Choose Google Drive or OneDrive.".into());
    }
    if remotes()?
        .iter()
        .any(|remote| remote.name.eq_ignore_ascii_case(name))
    {
        return Err(
            "A connection with this name already exists. Use Refresh drives to see it.".into(),
        );
    }
    let terminals: &[(&str, &[&str])] = &[
        ("xdg-terminal-exec", &["--"]),
        ("ghostty", &["-e"]),
        ("alacritty", &["-e"]),
        ("kitty", &["-e"]),
        ("foot", &[]),
        ("kgx", &["--"]),
        ("gnome-terminal", &["--"]),
        ("xfce4-terminal", &["-x"]),
        ("xterm", &["-e"]),
    ];
    for (terminal, prefix) in terminals {
        if let Some(program) = find_program(terminal) {
            launch(
                &program,
                prefix,
                &["rclone", "config", "create", name, provider],
            )
            .map_err(|error| error.to_string())?;
            return Ok(());
        }
    }
    Err(format!(
        "In a terminal, run rclone config create {name} {provider}, then refresh drives."
    ))
}

fn launch(program: &Path, prefix: &[&str], args: &[&str]) -> io::Result<()> {
    let mut child = Command::new(program).args(prefix).args(args).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
