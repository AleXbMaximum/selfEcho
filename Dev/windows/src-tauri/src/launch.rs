//! How this run was started, and where its device keeps its data and files.

use crate::device::THIS_PLATFORM;
use selfecho_core::api::Setup;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

/// Passed by start at login: the app starts in the notification area without a window.
pub const AT_LOGIN: &str = "--at-login";

/// A test run on a Mac keeps clear of the Mac app's own folder.
const FOLDER_NAME: &str = if cfg!(windows) { "selfEcho" } else { "selfEcho-Windows" };

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub at_login: bool,
    data_dir: Option<String>,
    folder: Option<String>,
    name: Option<String>,
}

impl Launch {
    /// `--at-login`, and in a debug build `--data-dir <path>`, `--folder <path>` and
    /// `--name <name>`. Anything else is left alone.
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut launch = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let slot = match arg.as_str() {
                AT_LOGIN => {
                    launch.at_login = true;
                    continue;
                }
                "--data-dir" if cfg!(debug_assertions) => &mut launch.data_dir,
                "--folder" if cfg!(debug_assertions) => &mut launch.folder,
                "--name" if cfg!(debug_assertions) => &mut launch.name,
                _ => continue,
            };
            *slot = Some(args.next().ok_or_else(|| format!("{arg} needs a value."))?);
        }
        Ok(launch)
    }

    /// Two test runs, each with its own data, may run side by side.
    pub fn single_instance(&self) -> bool {
        self.data_dir.is_none()
    }

    /// Named by the identifier, beside WebView2's data, so the uninstaller's "Delete app data"
    /// takes all of it. Not `%LOCALAPPDATA%\selfEcho`, where a per-user install puts the program.
    pub fn data_dir(&self, app: &AppHandle) -> Result<PathBuf, String> {
        if let Some(dir) = &self.data_dir {
            return Ok(dir.into());
        }
        app.path()
            .app_local_data_dir()
            .map_err(|e| format!("Could not find the folder for app data: {e}"))
    }

    pub fn setup(&self, app: &AppHandle) -> Result<Setup, String> {
        let paths = app.path();
        let data_dir = text(self.data_dir(app)?)?;
        let folder = match &self.folder {
            Some(folder) => folder.clone(),
            None => {
                let home = paths
                    .home_dir()
                    .map_err(|e| format!("Could not find your home folder: {e}"))?;
                text(home.join(FOLDER_NAME))?
            }
        };
        let name = match &self.name {
            Some(name) => name.clone(),
            None => crate::system::computer_name()?,
        };
        Ok(Setup { data_dir, folder, name, platform: THIS_PLATFORM })
    }
}

pub fn text(path: PathBuf) -> Result<String, String> {
    path.into_os_string().into_string().map_err(|path| {
        format!("selfEcho cannot use the path {}: it is not valid Unicode.", path.to_string_lossy())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_options() {
        let launch =
            |at_login, data_dir: Option<&str>, folder: Option<&str>, name: Option<&str>| Launch {
                at_login,
                data_dir: data_dir.map(Into::into),
                folder: folder.map(Into::into),
                name: name.map(Into::into),
            };
        let cases: [(&str, &[&str], Result<Launch, String>); 5] = [
            ("nothing", &[], Ok(Launch::default())),
            ("at login", &["--at-login"], Ok(launch(true, None, None, None))),
            (
                "test run",
                &["--data-dir", "/d", "--folder", "/f", "--name", "Test PC", "--at-login"],
                Ok(launch(true, Some("/d"), Some("/f"), Some("Test PC"))),
            ),
            ("unknown arguments", &["-psn_0_1", "--demo"], Ok(Launch::default())),
            ("a value missing", &["--name"], Err("--name needs a value.".into())),
        ];
        for (label, args, expected) in cases {
            let parsed = Launch::parse(args.iter().map(|arg| arg.to_string()));
            assert_eq!(parsed, expected, "{label}");
        }
        assert!(Launch::default().single_instance(), "one instance");
        assert!(!launch(false, Some("/d"), None, None).single_instance(), "test runs side by side");
    }
}
