//! `desktop/src/startup-settings.ts` and the Linux part of `desktop/src/login-item.ts`: the two
//! options of Settings → General, kept in `startup-settings.json`, and the autostart entry that
//! `dev.nathanmota.lifeboard.desktop` shares with the Electron shell.

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

const SETTINGS_FILE: &str = "startup-settings.json";
const AUTOSTART_FILE: &str = "dev.nathanmota.lifeboard.desktop";
/// Chromium flags that only work from the first launch, so the autostart entry keeps them.
const KEPT_FLAGS: [&str; 2] = ["--no-sandbox", "--no-zygote"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub start_on_login: bool,
    pub keep_in_background: bool,
}

/// Takes the booleans of `input` and the rest from `base`; anything else is ignored.
fn sanitize(input: &Value, base: Settings) -> Settings {
    let flag = |name: &str, fallback: bool| input.get(name).and_then(Value::as_bool).unwrap_or(fallback);
    Settings {
        start_on_login: flag("startOnLogin", base.start_on_login),
        keep_in_background: flag("keepInBackground", base.keep_in_background),
    }
}

/// The autostart entry of the desktop session.
pub struct Autostart {
    path: PathBuf,
    executable: String,
    flags: Vec<&'static str>,
}

impl Autostart {
    /// `config` is `XDG_CONFIG_HOME`, used only when absolute. `appimage` is `APPIMAGE`: its path
    /// outlives the temporary mount that `executable` points into. `args` are this process's.
    pub fn new(
        config: Option<&Path>,
        home: &Path,
        appimage: Option<&Path>,
        executable: &Path,
        args: &[String],
    ) -> Self {
        let directory =
            config.filter(|path| path.is_absolute()).map_or_else(|| home.join(".config"), Path::to_path_buf);
        let program = appimage.filter(|path| !path.as_os_str().is_empty()).unwrap_or(executable);
        Self {
            path: directory.join("autostart").join(AUTOSTART_FILE),
            executable: program.to_string_lossy().into_owned(),
            flags: KEPT_FLAGS.into_iter().filter(|flag| args.iter().any(|arg| arg == flag)).collect(),
        }
    }

    /// Whether the session would start the app: a valid entry that nothing disabled.
    pub fn is_enabled(&self) -> std::io::Result<bool> {
        let contents = match std::fs::read_to_string(&self.path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        let section = desktop_entry(&contents);
        let has = |line: &str| section.lines().any(|candidate| candidate.trim_end() == line);
        let has_exec = section.lines().any(|line| {
            line.strip_prefix("Exec=")
                .is_some_and(|exec| exec.chars().count() >= 2 && !exec.starts_with(char::is_whitespace))
        });
        Ok(has("Type=Application") && has_exec && !has("Hidden=true") && !has("X-GNOME-Autostart-enabled=false"))
    }

    pub fn set_enabled(&self, enabled: bool) -> std::io::Result<()> {
        if !enabled {
            return match std::fs::remove_file(&self.path) {
                Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        let parent = self.path.parent().ok_or_else(|| Error::other("the autostart folder has no parent"))?;
        std::fs::create_dir_all(parent)?;
        write_private(&self.path, &self.entry())
    }

    fn entry(&self) -> String {
        // GLib checks the executable before expanding %% field codes. Let env resolve
        // paths containing a percent sign after that expansion has happened.
        let mut command = if self.executable.contains('%') {
            vec!["/usr/bin/env".to_owned(), self.executable.clone()]
        } else {
            vec![self.executable.clone()]
        };
        command.extend(self.flags.iter().map(|flag| (*flag).to_owned()));
        command.push("--hidden".to_owned());
        let exec = command.iter().map(|argument| quote(argument)).collect::<Vec<_>>().join(" ");
        [
            "[Desktop Entry]",
            "Type=Application",
            "Name=Life Board",
            &format!("Exec={exec}"),
            "Icon=life-board-app",
            "Terminal=false",
            "StartupNotify=false",
            "X-GNOME-Autostart-enabled=true",
            "",
        ]
        .join("\n")
    }
}

/// The lines of the `[Desktop Entry]` group.
fn desktop_entry(contents: &str) -> String {
    let mut inside = false;
    let mut section = Vec::new();
    for line in contents.lines() {
        if line.trim_end() == "[Desktop Entry]" {
            inside = true;
        } else if line.starts_with('[') {
            inside = false;
        } else if inside {
            section.push(line);
        }
    }
    section.join("\n")
}

/// Desktop entries apply string escaping before command-line unquoting.
fn quote(value: &str) -> String {
    let mut quoted = String::from('"');
    for character in value.chars() {
        match character {
            '\\' => quoted.push_str("\\\\\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str("\\\\");
                quoted.push(character);
            }
            '%' => quoted.push_str("%%"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

fn write_private(path: &Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    file.write_all(contents.as_bytes())
}

/// The saved options, plus the autostart entry that backs `start_on_login`.
pub struct Startup {
    file: PathBuf,
    autostart: Autostart,
    keep_in_background: bool,
}

impl Startup {
    /// Reads `startup-settings.json` in `profile`; a missing or broken file means the defaults.
    pub fn load(profile: &Path, autostart: Autostart) -> Self {
        let file = profile.join(SETTINGS_FILE);
        let saved = std::fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let settings = sanitize(&saved.unwrap_or(Value::Null), Settings::default());
        Self { file, autostart, keep_in_background: settings.keep_in_background }
    }

    pub fn keep_in_background(&self) -> bool {
        self.keep_in_background
    }

    /// `start_on_login` always comes from the session: the user may have disabled it there.
    pub fn get(&self) -> std::io::Result<Settings> {
        Ok(Settings { start_on_login: self.autostart.is_enabled()?, keep_in_background: self.keep_in_background })
    }

    /// Applies `patch` (anything that is not a boolean option is ignored) and saves the result.
    pub fn update(&mut self, patch: &Value) -> std::io::Result<Settings> {
        let mut next = sanitize(patch, self.get()?);
        if next.start_on_login != self.autostart.is_enabled()? {
            self.autostart.set_enabled(next.start_on_login)?;
        }
        next.start_on_login = self.autostart.is_enabled()?;
        let text = serde_json::to_string(&next).map_err(Error::other)?;
        std::fs::write(&self.file, text)?;
        self.keep_in_background = next.keep_in_background;
        self.get()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use serde_json::json;

    use super::*;

    const EXECUTABLE: &str = "/opt/Life Board/life-board-app";

    struct Fixture {
        dir: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            Self { dir: tempfile::tempdir().expect("temp dir") }
        }

        fn entry(&self) -> PathBuf {
            self.dir.path().join("autostart").join(AUTOSTART_FILE)
        }

        fn autostart(&self, appimage: Option<&str>, args: &[&str]) -> Autostart {
            let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
            Autostart::new(
                Some(self.dir.path()),
                self.dir.path(),
                appimage.map(Path::new),
                Path::new(EXECUTABLE),
                &args,
            )
        }

        fn startup(&self) -> Startup {
            Startup::load(self.dir.path(), self.autostart(None, &[]))
        }

        fn exec(&self) -> String {
            let text = std::fs::read_to_string(self.entry()).expect("entry");
            text.lines().find_map(|line| line.strip_prefix("Exec=")).expect("Exec line").to_owned()
        }
    }

    #[test]
    fn registers_a_hidden_launch_and_reflects_external_deletion() {
        let fixture = Fixture::new();
        let autostart = fixture.autostart(None, &[]);
        assert!(!autostart.is_enabled().expect("read"));
        autostart.set_enabled(true).expect("enable");
        assert!(autostart.is_enabled().expect("read"));
        assert_eq!(fixture.exec(), r#""/opt/Life Board/life-board-app" "--hidden""#);
        let text = std::fs::read_to_string(fixture.entry()).expect("entry");
        assert!(text.starts_with("[Desktop Entry]\nType=Application\nName=Life Board\nExec="));
        assert!(
            text.ends_with(
                "Icon=life-board-app\nTerminal=false\nStartupNotify=false\nX-GNOME-Autostart-enabled=true\n"
            )
        );
        assert_eq!(std::fs::metadata(fixture.entry()).expect("entry").permissions().mode() & 0o777, 0o600);
        std::fs::remove_file(fixture.entry()).expect("deleted by the user");
        assert!(!autostart.is_enabled().expect("read"));
        autostart.set_enabled(false).expect("nothing to remove");
    }

    #[test]
    fn unregisters_without_touching_other_applications() {
        let fixture = Fixture::new();
        let autostart = fixture.autostart(None, &[]);
        autostart.set_enabled(true).expect("enable");
        let other = fixture.dir.path().join("autostart/other.desktop");
        std::fs::write(&other, "other").expect("other entry");
        autostart.set_enabled(false).expect("disable");
        assert!(!autostart.is_enabled().expect("read"));
        assert_eq!(std::fs::read_to_string(other).expect("other entry"), "other");
    }

    #[test]
    fn reflects_an_entry_that_the_session_disabled() {
        for flag in ["Hidden=true", "X-GNOME-Autostart-enabled=false"] {
            let fixture = Fixture::new();
            let autostart = fixture.autostart(None, &[]);
            autostart.set_enabled(true).expect("enable");
            let original = std::fs::read_to_string(fixture.entry())
                .expect("entry")
                .replace("X-GNOME-Autostart-enabled=true\n", "");
            std::fs::write(fixture.entry(), format!("{original}{flag}\n")).expect("disabled");
            assert!(!autostart.is_enabled().expect("read"), "{flag}");
        }
    }

    #[test]
    fn does_not_treat_a_malformed_entry_as_registered() {
        let fixture = Fixture::new();
        let autostart = fixture.autostart(None, &[]);
        autostart.set_enabled(true).expect("enable");
        for text in [
            "[Other Section]\nType=Application\nExec=other\n",
            "[Desktop Entry]\nExec=other\n",
            "[Desktop Entry]\nType=Application\n",
            "[Desktop Entry]\nType=Application\nExec=\n",
            "[Desktop Entry]\nType=Application\nExec= x\n",
            "[Desktop Entry]\nType=Application\nExec=xy\n[Other]\nHidden=false\n",
        ] {
            std::fs::write(fixture.entry(), text).expect("entry");
            assert_eq!(autostart.is_enabled().expect("read"), text.ends_with("Hidden=false\n"), "{text:?}");
        }
        std::fs::remove_file(fixture.entry()).expect("remove");
        std::fs::create_dir(fixture.entry()).expect("a folder in its place");
        assert!(autostart.is_enabled().is_err());
    }

    #[test]
    fn prefers_the_appimage_and_keeps_the_flags_that_cannot_be_set_later() {
        let fixture = Fixture::new();
        let image = "/home/user/Apps/Life Board.AppImage";
        fixture.autostart(Some(image), &["--no-sandbox"]).set_enabled(true).expect("enable");
        assert_eq!(fixture.exec(), r#""/home/user/Apps/Life Board.AppImage" "--no-sandbox" "--hidden""#);
        fixture.autostart(Some(image), &["--no-zygote", "--other", "--no-sandbox"]).set_enabled(true).expect("enable");
        assert_eq!(fixture.exec(), r#""/home/user/Apps/Life Board.AppImage" "--no-sandbox" "--no-zygote" "--hidden""#);
        fixture.autostart(Some(""), &[]).set_enabled(true).expect("enable");
        assert_eq!(fixture.exec(), r#""/opt/Life Board/life-board-app" "--hidden""#);
    }

    #[test]
    fn falls_back_to_the_config_folder_of_the_home() {
        let dir = tempfile::tempdir().expect("temp dir");
        let args = Vec::new();
        for config in [None, Some(Path::new("relative"))] {
            let autostart = Autostart::new(config, dir.path(), None, Path::new(EXECUTABLE), &args);
            autostart.set_enabled(true).expect("enable");
            assert!(autostart.is_enabled().expect("read"));
            assert!(dir.path().join(".config/autostart").join(AUTOSTART_FILE).exists());
        }
    }

    #[test]
    fn escapes_the_characters_that_desktop_entries_reserve() {
        let fixture = Fixture::new();
        fixture.autostart(Some(r#"/apps/Life "Board" $`\ 100%.AppImage"#), &[]).set_enabled(true).expect("enable");
        let exec = fixture.exec();
        assert!(exec.starts_with(r#""/usr/bin/env" "#), "{exec}");
        assert!(exec.contains(r#"\\"Board\\""#), "{exec}");
        assert!(exec.contains("100%%.AppImage"), "{exec}");
        assert!(exec.contains(r"\\\\ 100"), "{exec}");
        assert_eq!(quote("a\nb\rc\td"), r#""a\nb\rc\td""#);
    }

    #[test]
    fn defaults_both_options_to_off() {
        let fixture = Fixture::new();
        let startup = fixture.startup();
        assert_eq!(startup.get().expect("settings"), Settings { start_on_login: false, keep_in_background: false });
        assert!(!startup.keep_in_background());
    }

    #[test]
    fn persists_both_options_and_reloads_the_background_preference() {
        let fixture = Fixture::new();
        let mut startup = fixture.startup();
        let both = json!({"startOnLogin": true, "keepInBackground": true});
        assert_eq!(startup.update(&both).expect("update"), Settings { start_on_login: true, keep_in_background: true });
        let saved = std::fs::read_to_string(fixture.dir.path().join(SETTINGS_FILE)).expect("file");
        assert_eq!(saved, r#"{"startOnLogin":true,"keepInBackground":true}"#);
        assert!(fixture.entry().exists());
        assert!(fixture.startup().keep_in_background());
        startup.update(&json!({"keepInBackground": false})).expect("update");
        assert!(!startup.keep_in_background());
        assert!(fixture.entry().exists(), "the login item stays as it was");
    }

    #[test]
    fn respects_the_removal_of_the_login_item_by_the_user() {
        let fixture = Fixture::new();
        let mut startup = fixture.startup();
        startup.update(&json!({"startOnLogin": true})).expect("update");
        std::fs::remove_file(fixture.entry()).expect("removed in the session");
        assert!(!startup.get().expect("settings").start_on_login);
        assert!(!fixture.startup().get().expect("settings").start_on_login);
        startup.update(&json!({"keepInBackground": true})).expect("update");
        assert!(!fixture.entry().exists(), "never registers a saved preference again");
    }

    #[test]
    fn ignores_broken_files_and_untrusted_fields() {
        let fixture = Fixture::new();
        let file = fixture.dir.path().join(SETTINGS_FILE);
        for text in ["null", "{broken", r#"{"keepInBackground":"yes"}"#, "[]"] {
            std::fs::write(&file, text).expect("file");
            assert!(!fixture.startup().keep_in_background(), "{text}");
        }
        std::fs::write(&file, r#"{"keepInBackground":true,"extra":1}"#).expect("file");
        assert!(fixture.startup().keep_in_background());
        let mut startup = fixture.startup();
        let untrusted = json!({"startOnLogin": "true", "keepInBackground": 1, "extra": true});
        assert_eq!(
            startup.update(&untrusted).expect("update"),
            Settings { start_on_login: false, keep_in_background: true }
        );
        assert_eq!(
            startup.update(&Value::Null).expect("update"),
            Settings { start_on_login: false, keep_in_background: true }
        );
    }

    #[test]
    fn rejects_failed_changes_without_keeping_them() {
        let fixture = Fixture::new();
        // The session refuses the change: a file where the autostart folder should be.
        std::fs::write(fixture.dir.path().join("autostart"), "not a folder").expect("blocker");
        let mut startup = fixture.startup();
        assert!(startup.update(&json!({"startOnLogin": true, "keepInBackground": true})).is_err());
        assert!(!startup.keep_in_background());
        // The settings cannot be saved: the profile is gone.
        let mut lost = Startup::load(&fixture.dir.path().join("gone"), fixture.autostart(None, &[]));
        assert!(lost.update(&json!({"keepInBackground": true})).is_err());
        assert!(!lost.keep_in_background());
    }

    #[test]
    fn reads_the_autostart_error_instead_of_guessing() {
        let fixture = Fixture::new();
        std::fs::create_dir_all(fixture.entry()).expect("a folder in the place of the entry");
        assert!(fixture.startup().get().is_err());
    }
}
