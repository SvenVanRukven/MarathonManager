//! Linux desktop entry so Wayland title bars and taskbars can find the app icon.
//!
//! winit 0.30 ignores window icons on Wayland. Compositors then look up
//! `<app id>.desktop`. The entry name, Wayland app id and `StartupWMClass`
//! all use [`APP_ID`].

/// Wayland app id and desktop-file id. Must match `marathon-manager.desktop`.
pub const APP_ID: &str = "marathon-manager";

/// Register the current folder so the running window gets the MarathonManager icon.
///
/// A failure is reported on stderr and does not stop the desk.
pub fn register_linux_desktop() {
    #[cfg(target_os = "linux")]
    if let Err(error) = linux::register() {
        eprintln!("Kon het vensterpictogram niet registreren: {error}");
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::APP_ID;

    pub fn register() -> Result<(), String> {
        let Some(root) = app_root() else {
            return Ok(());
        };
        let data_home = data_home()?;
        install_icons(&root, &data_home)?;
        let desktop = desktop_entry(&root)?;
        let applications = data_home.join("applications");
        fs::create_dir_all(&applications).map_err(|error| error.to_string())?;
        let desktop_file = applications.join(format!("{APP_ID}.desktop"));
        write_if_changed(&desktop_file, desktop.as_bytes())?;
        let _ = Command::new("update-desktop-database")
            .arg(&applications)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let icons = data_home.join("icons/hicolor");
        let _ = Command::new("gtk-update-icon-cache")
            .args(["-f", "-t"])
            .arg(&icons)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        Ok(())
    }

    fn app_root() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?;
        if dir.join("assets/marathon-manager.png").is_file() {
            return Some(dir.to_path_buf());
        }
        // `cargo run` starts the binary from target/debug or target/release.
        let repo = dir.parent()?.parent()?;
        if repo.join("assets/marathon-manager.png").is_file() && repo.join("Cargo.toml").is_file() {
            return Some(repo.to_path_buf());
        }
        None
    }

    fn data_home() -> Result<PathBuf, String> {
        if let Some(path) = std::env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
            return Ok(PathBuf::from(path));
        }
        let home = std::env::var_os("HOME").filter(|value| !value.is_empty());
        home.map(|home| PathBuf::from(home).join(".local/share"))
            .ok_or_else(|| "HOME ontbreekt.".to_string())
    }

    fn install_icons(root: &Path, data_home: &Path) -> Result<(), String> {
        for (size, name) in [
            ("48x48", "marathon-manager-48.png"),
            ("128x128", "marathon-manager-128.png"),
            ("256x256", "marathon-manager.png"),
        ] {
            let source = root.join("assets").join(name);
            if !source.is_file() {
                return Err(format!("Pictogram ontbreekt: {}", source.display()));
            }
            let directory = data_home.join("icons/hicolor").join(size).join("apps");
            fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
            let destination = directory.join("marathon-manager.png");
            let bytes = fs::read(&source).map_err(|error| error.to_string())?;
            write_if_changed(&destination, &bytes)?;
        }
        Ok(())
    }

    fn desktop_entry(root: &Path) -> Result<String, String> {
        let launcher = root.join("scripts/run.sh");
        let exec = if launcher.is_file() {
            launcher
        } else {
            std::env::current_exe().map_err(|error| error.to_string())?
        };
        let icon = root.join("assets/marathon-manager.png");
        Ok(format!(
            "[Desktop Entry]\n\
             Version=1.0\n\
             Type=Application\n\
             Name=MarathonManager\n\
             Comment=Wedstrijdbureau voor marathonschaatsen\n\
             Exec={}\n\
             Path={}\n\
             Icon={}\n\
             Terminal=false\n\
             Categories=Office;\n\
             StartupNotify=true\n\
             StartupWMClass={APP_ID}\n",
            desktop_quote(&exec),
            root.display(),
            icon.display(),
        ))
    }

    fn desktop_quote(path: &Path) -> String {
        let value = path.to_string_lossy();
        let mut quoted = String::from("\"");
        for ch in value.chars() {
            if matches!(ch, '\\' | '"' | '$' | '`') {
                quoted.push('\\');
            }
            quoted.push(ch);
        }
        quoted.push('"');
        quoted
    }

    fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<(), String> {
        if fs::read(path).ok().as_deref() == Some(bytes) {
            return Ok(());
        }
        fs::write(path, bytes).map_err(|error| format!("{}: {error}", path.display()))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn desktop_entry_matches_the_wayland_app_id() {
            let root =
                std::env::temp_dir().join(format!("mm-desktop-entry-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("scripts")).unwrap();
            fs::write(root.join("scripts/run.sh"), b"#!/bin/sh\n").unwrap();
            let entry = desktop_entry(&root).unwrap();
            let _ = fs::remove_dir_all(&root);
            assert!(entry.contains(&format!(
                "Exec={}",
                desktop_quote(&root.join("scripts/run.sh"))
            )));
            assert!(entry.contains(&format!(
                "Icon={}",
                root.join("assets/marathon-manager.png").display()
            )));
            assert!(entry.contains(&format!("Path={}\n", root.display())));
            assert!(entry.contains("StartupWMClass=marathon-manager\n"));
            assert_eq!(APP_ID, "marathon-manager");
        }

        #[test]
        fn quotes_desktop_paths_with_spaces_and_symbols() {
            assert_eq!(
                desktop_quote(Path::new("/tmp/Marathon Manager/run.sh")),
                "\"/tmp/Marathon Manager/run.sh\""
            );
            assert_eq!(desktop_quote(Path::new("/tmp/a\"b")), "\"/tmp/a\\\"b\"");
        }
    }
}
