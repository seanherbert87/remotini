//! Remotini's entry in the desktop's app launcher, and what a desktop file needs. No GTK.
//!
//! The entry is opt-in: the connections page's menu adds and removes it ([`Launcher`]). While it is
//! there, it follows the saved connections: each one is an action of the entry, which desktops show
//! when the icon is right-clicked. The entry is named after the app id, so the desktop also uses its
//! icon for Remotini's windows.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::Context as _;

use crate::APP_ID;
use crate::profiles::Saved;

const ICON: &str = include_str!("../data/io.github.dpedigo.Remotini.svg");
/// Marks an entry Remotini wrote. One without it is the user's own and is left alone.
const MARKER: &str = "X-Remotini-Generated=true";
/// Desktops show the actions as a menu, which a long list makes unusable.
const MAX_ACTIONS: usize = 10;

/// The launcher entry in one data directory.
#[derive(Debug, Clone)]
pub struct Launcher {
    data: PathBuf,
}

impl Launcher {
    /// The user's own, in `$XDG_DATA_HOME`; `None` without a home directory.
    pub fn open_default() -> Option<Self> {
        crate::storage::data_home().map(|data| Self { data })
    }

    fn entry_path(&self) -> PathBuf {
        self.data
            .join("applications")
            .join(format!("{APP_ID}.desktop"))
    }

    fn icon_path(&self) -> PathBuf {
        self.data
            .join("icons/hicolor/scalable/apps")
            .join(format!("{APP_ID}.svg"))
    }

    /// Whether the entry is there and Remotini wrote it.
    pub fn is_installed(&self) -> bool {
        std::fs::read_to_string(self.entry_path()).is_ok_and(|entry| is_ours(&entry))
    }

    /// Writes the entry, which starts the running program file, with an action for each of
    /// `connections`. Files that are already right are not written again.
    ///
    /// # Errors
    ///
    /// The user has an entry of their own, the program file can't be named (see
    /// [`program_file`]), or a file can't be written.
    pub fn install(&self, connections: &[Saved]) -> anyhow::Result<()> {
        self.install_for(&program_file()?, connections)
    }

    fn install_for(&self, exe: &Path, connections: &[Saved]) -> anyhow::Result<()> {
        let path = self.entry_path();
        anyhow::ensure!(
            !path.exists() || self.is_installed(),
            "{} exists and wasn't made by Remotini",
            path.display()
        );
        write_if_changed(&self.icon_path(), ICON)?;
        write_if_changed(&path, &desktop_entry(exe, &self.icon_path(), connections)?)
    }

    /// Brings the entry up to date with `connections` and the running program file, if it is
    /// installed.
    ///
    /// # Errors
    ///
    /// As for [`Self::install`].
    pub fn refresh(&self, connections: &[Saved]) -> anyhow::Result<()> {
        if self.is_installed() {
            self.install(connections)?;
        }
        Ok(())
    }

    /// Removes the entry and its icon. An entry of the user's own stays, with the icon.
    ///
    /// # Errors
    ///
    /// A file can't be deleted.
    pub fn remove(&self) -> anyhow::Result<()> {
        if !self.is_installed() {
            return Ok(());
        }
        for path in [self.entry_path(), self.icon_path()] {
            match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error).with_context(|| format!("Deleting {}", path.display()));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn is_ours(entry: &str) -> bool {
    entry.lines().any(|line| line == MARKER)
}

fn write_if_changed(path: &Path, contents: &str) -> anyhow::Result<()> {
    if std::fs::read_to_string(path).ok().as_deref() == Some(contents) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("Creating {}", dir.display()))?;
    }
    crate::storage::write_atomic(path, contents.as_bytes())
}

/// The entry names the icon by its path. By name, a dock that is already running may not find it:
/// COSMIC's lists the icon folders once, when it starts, and remembers the icons it didn't find.
fn desktop_entry(exe: &Path, icon: &Path, connections: &[Saved]) -> anyhow::Result<String> {
    let exe = exec_path(exe)?;
    let icon = icon
        .to_str()
        .filter(|icon| !icon.contains(char::is_control))
        .map_or_else(|| APP_ID.to_owned(), escape);
    // (name, the argument that names it on the command line)
    let mut seen = HashSet::new();
    let actions: Vec<(&str, String)> = connections
        .iter()
        .map(|saved| saved.profile.name.as_str())
        .filter(|name| opens_by_name(name))
        // The command line opens the first of several with the same name.
        .filter(|name| seen.insert(name.to_lowercase()))
        .filter_map(|name| Some((name, exec_argument(name)?)))
        .take(MAX_ACTIONS)
        .collect();

    let mut entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Remotini\n\
         GenericName=Remote Desktop\n\
         Comment=Connect to remote computers over RDP\n\
         Exec={exe}\n\
         Icon={icon}\n\
         Categories=Network;RemoteAccess;GTK;\n\
         Keywords=rdp;remote;desktop;windows;\n\
         StartupNotify=true\n\
         Terminal=false\n\
         {MARKER}\n"
    );
    if !actions.is_empty() {
        entry.push_str("Actions=");
        for index in 1..=actions.len() {
            entry.push_str(&format!("connect-{index};"));
        }
        entry.push('\n');
    }
    for (index, (name, argument)) in actions.iter().enumerate() {
        entry.push_str(&format!(
            "\n[Desktop Action connect-{}]\n\
             Name=Connect to {}\n\
             Exec={exe} --connect -- {argument}\n",
            index + 1,
            escape(name),
        ));
    }
    Ok(entry)
}

/// The string escape of a desktop file's values, for text without control characters.
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
}

/// Whether `remotini --connect NAME` opens the saved connection `name`: the command line takes a
/// name ending in `.rdp` for a file.
fn opens_by_name(name: &str) -> bool {
    !name.trim().is_empty()
        && !Path::new(name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("rdp"))
}

/// The running program file, for a desktop file to start.
///
/// # Errors
///
/// It can't be found, or a rebuild or upgrade replaced it while running: a desktop file naming it
/// would start nothing.
pub fn program_file() -> anyhow::Result<PathBuf> {
    let exe = std::env::current_exe().context("Finding Remotini's own program file")?;
    anyhow::ensure!(
        exe.exists() && !exe.to_string_lossy().ends_with(" (deleted)"),
        "Remotini's program file was replaced while it runs"
    );
    Ok(exe)
}

/// [`exec_argument`] for a program file.
///
/// # Errors
///
/// A desktop file can't hold its name.
pub fn exec_path(path: &Path) -> anyhow::Result<String> {
    path.to_str()
        .and_then(exec_argument)
        .context("Remotini's program file has a name a desktop file can't hold")
}

/// `text` as one argument of a desktop file's `Exec` key: quoted, with the quoting rule's escapes,
/// then the string escape of the key's value, then `%` doubled (Desktop Entry Specification,
/// "The Exec key"). `None` with control characters, line breaks included.
fn exec_argument(text: &str) -> Option<String> {
    if text.contains(char::is_control) {
        return None;
    }
    let mut quoted = String::from("\"");
    for c in text.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    Some(quoted.replace('\\', "\\\\").replace('%', "%%"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::Profile;

    fn saved(names: &[&str]) -> Vec<Saved> {
        names
            .iter()
            .enumerate()
            .map(|(index, name)| Saved {
                id: format!("c{index}"),
                profile: Profile {
                    name: (*name).to_owned(),
                    ..Profile::default()
                },
            })
            .collect()
    }

    fn launcher() -> (tempfile::TempDir, Launcher) {
        let dir = tempfile::tempdir().unwrap();
        let launcher = Launcher {
            data: dir.path().to_owned(),
        };
        (dir, launcher)
    }

    #[test]
    fn the_exec_line_quotes_the_program() {
        assert_eq!(
            exec_path(Path::new("/opt/my apps/remotini")).unwrap(),
            r#""/opt/my apps/remotini""#
        );
        // `$` gets the quoting rule's backslash, which the string escape doubles; `%` is doubled.
        assert_eq!(exec_path(Path::new("/x/$y%z")).unwrap(), r#""/x/\\$y%%z""#);
        assert_eq!(exec_path(Path::new(r"/x\y")).unwrap(), r#""/x\\\\y""#);
        assert!(exec_path(Path::new("/x\ny")).is_err());
    }

    #[test]
    fn each_connection_is_an_action() {
        let entry = desktop_entry(
            Path::new("/opt/remotini"),
            Path::new("/data/icon.svg"),
            &saved(&["Office PC", r"50% \ $5"]),
        )
        .unwrap();
        assert!(entry.contains("\nExec=\"/opt/remotini\"\n"));
        assert!(entry.contains("\nIcon=/data/icon.svg\n"));
        assert!(entry.contains("\nActions=connect-1;connect-2;\n"));
        assert!(entry.contains(
            "\n[Desktop Action connect-1]\n\
             Name=Connect to Office PC\n\
             Exec=\"/opt/remotini\" --connect -- \"Office PC\"\n"
        ));
        assert!(entry.contains(
            r#"
Name=Connect to 50% \\ $5
Exec="/opt/remotini" --connect -- "50%% \\\\ \\$5"
"#
        ));
    }

    #[test]
    fn names_the_command_line_cannot_open_are_left_out() {
        let names = saved(&["home", "HOME", "work.rdp", "a\nExec=evil", " "]);
        let entry = desktop_entry(Path::new("/r"), Path::new("/i"), &names).unwrap();
        assert!(entry.contains("\nActions=connect-1;\n"));
        assert!(!entry.contains("evil") && !entry.contains("work.rdp"));
        assert!(
            !desktop_entry(Path::new("/r"), Path::new("/i"), &[])
                .unwrap()
                .contains("Action")
        );
    }

    #[test]
    fn an_icon_path_the_entry_cannot_hold_falls_back_to_the_name() {
        let entry = desktop_entry(Path::new("/r"), Path::new("/a\nb"), &[]).unwrap();
        assert!(entry.contains(&format!("\nIcon={APP_ID}\n")));
    }

    #[test]
    fn the_actions_are_limited() {
        let names: Vec<String> = (0..30).map(|n| format!("pc{n}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let entry = desktop_entry(Path::new("/r"), Path::new("/i"), &saved(&names)).unwrap();
        assert_eq!(entry.matches("[Desktop Action").count(), MAX_ACTIONS);
    }

    #[test]
    fn installs_follows_and_removes() {
        let (_dir, launcher) = launcher();
        // Not asked for: nothing is written.
        launcher.refresh(&saved(&["A"])).unwrap();
        assert!(!launcher.entry_path().exists() && !launcher.icon_path().exists());

        launcher.install(&saved(&["A"])).unwrap();
        assert!(launcher.is_installed() && launcher.icon_path().exists());
        launcher.refresh(&saved(&["B"])).unwrap();
        let entry = std::fs::read_to_string(launcher.entry_path()).unwrap();
        assert!(entry.contains("Connect to B\n") && !entry.contains("Connect to A\n"));

        launcher.remove().unwrap();
        assert!(!launcher.entry_path().exists() && !launcher.icon_path().exists());
        launcher.remove().unwrap();
    }

    #[test]
    fn an_entry_of_the_users_own_is_left_alone() {
        let (_dir, launcher) = launcher();
        let path = launcher.entry_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "[Desktop Entry]\nName=Mine\n").unwrap();
        assert!(!launcher.is_installed());
        assert!(launcher.install(&[]).is_err());
        launcher.refresh(&[]).unwrap();
        launcher.remove().unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[Desktop Entry]\nName=Mine\n"
        );
    }
}
