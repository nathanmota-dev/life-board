//! The texts of `desktop/src/locale.ts` that the resident process shows by itself, and the
//! language they use. The window reports the language picked in Settings; this process keeps it
//! in `resident-settings.json`, so the menu has the right one right after login.

use std::fmt::Display;
use std::path::Path;

use life_board_api::services::pomodoro::timer::{Phase, State, Status};
use serde::{Deserialize, Serialize};

const SETTINGS_FILE: &str = "resident-settings.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    En,
    Pt,
}

impl Language {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "en" => Some(Self::En),
            "pt" => Some(Self::Pt),
            _ => None,
        }
    }

    /// `pt_BR.UTF-8` and the like pick Portuguese; anything else is English.
    pub fn from_locale(locale: &str) -> Self {
        if locale.starts_with("pt") { Self::Pt } else { Self::En }
    }

    /// The first of `LC_ALL`, `LC_MESSAGES` and `LANG` that is set, like the system's own choice.
    pub fn of_system() -> Self {
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()));
        locale.as_deref().map_or(Self::En, Self::from_locale)
    }
}

/// Key, English, Portuguese. The keys and texts are the ones of `locale.ts`.
const MESSAGES: &[(&str, &str, &str)] = &[
    ("phase.focus", "Focus", "Foco"),
    ("phase.shortBreak", "Short break", "Pausa curta"),
    ("phase.longBreak", "Long break", "Pausa longa"),
    ("tray.running", "{{phase}} — {{time}} left", "{{phase}} — faltam {{time}}"),
    ("tray.paused", "{{phase}} paused — {{time}} left", "{{phase}} pausado — faltam {{time}}"),
    ("tray.menuRunning", "{{phase}} — {{minutes}} min left", "{{phase}} — faltam {{minutes}} min"),
    ("tray.idle", "Pomodoro — {{time}}", "Pomodoro — {{time}}"),
    ("tray.start", "Start", "Iniciar"),
    ("tray.pause", "Pause", "Pausar"),
    ("tray.resume", "Resume", "Retomar"),
    ("tray.skip", "Skip to next", "Pular para o próximo"),
    ("tray.reset", "Reset timer", "Reiniciar timer"),
    ("tray.openPomodoro", "Open Pomodoro", "Abrir Pomodoro"),
    ("tray.open", "Open Life Board", "Abrir Life Board"),
    ("tray.quit", "Quit", "Sair"),
    ("notify.focusDone", "Focus session complete", "Sessão de foco concluída"),
    ("notify.takeBreak", "Time for a {{minutes}} min {{phase}}.", "Hora de uma {{phase}} de {{minutes}} min."),
    ("notify.noBreak", "Nice work! Ready for the next one?", "Bom trabalho! Pronto para a próxima?"),
    ("notify.breakDone", "Break's over", "Pausa encerrada"),
    ("notify.backToFocus", "Back to focus — {{minutes}} min.", "Hora de voltar ao foco — {{minutes}} min."),
    ("notify.autoStarted", "The timer is already running.", "O timer já está rodando."),
    ("notify.updateTitle", "Life Board update available", "Atualização do Life Board disponível"),
    (
        "notify.updateBody",
        "Version {{version}} is available. Open Settings → Updates to download it.",
        "A versão {{version}} está disponível. Abra Configurações → Atualizações para baixar.",
    ),
    ("resident.alreadyRunning", "Life Board is already running", "O Life Board já está em execução"),
    (
        "resident.alreadyRunningDetail",
        "Quit the previous version of Life Board from the tray before opening this one.",
        "Feche a versão anterior do Life Board pela bandeja antes de abrir esta.",
    ),
];

/// `locale.ts`'s `t`: the text for `key`, with each `{{name}}` replaced. Unknown names become empty.
pub fn t(language: Language, key: &str, values: &[(&str, &dyn Display)]) -> String {
    let Some(&(_, en, pt)) = MESSAGES.iter().find(|(name, ..)| *name == key) else { return key.to_owned() };
    let template = if language == Language::Pt { pt } else { en };
    let mut text = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        text.push_str(&rest[..start]);
        let Some(end) = rest[start..].find("}}") else { break };
        let name = &rest[start + 2..start + end];
        if let Some((_, value)) = values.iter().find(|(candidate, _)| *candidate == name) {
            text.push_str(&value.to_string());
        }
        rest = &rest[start + end + 2..];
    }
    text.push_str(rest);
    text
}

pub fn phase_name(language: Language, phase: Phase) -> String {
    let key = match phase {
        Phase::Focus => "phase.focus",
        Phase::ShortBreak => "phase.shortBreak",
        Phase::LongBreak => "phase.longBreak",
    };
    t(language, key, &[])
}

/// The title and body of the notification for the end of `finished`; `next` is the state that
/// follows it. Like `completionMessage` in `desktop/src/pomodoro.ts`.
pub fn completion(language: Language, finished: Phase, next: &State) -> (String, String) {
    let minutes = (next.duration_ms + 30_000).div_euclid(60_000);
    let auto_started = if next.status == Status::Running {
        format!(" {}", t(language, "notify.autoStarted", &[]))
    } else {
        String::new()
    };
    let (title, body) = if finished != Phase::Focus {
        ("notify.breakDone", t(language, "notify.backToFocus", &[("minutes", &minutes)]))
    } else if next.phase == Phase::Focus {
        ("notify.focusDone", t(language, "notify.noBreak", &[]))
    } else {
        let phase = phase_name(language, next.phase).to_lowercase();
        ("notify.focusDone", t(language, "notify.takeBreak", &[("minutes", &minutes), ("phase", &phase)]))
    };
    (t(language, title, &[]), body + &auto_started)
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Settings {
    language: Option<Language>,
}

/// The language saved by an earlier run, if any. A missing or broken file is no language.
pub fn load(profile: &Path) -> Option<Language> {
    let text = std::fs::read_to_string(profile.join(SETTINGS_FILE)).ok()?;
    serde_json::from_str::<Settings>(&text).ok()?.language
}

pub fn save(profile: &Path, language: Language) -> std::io::Result<()> {
    let text = serde_json::to_string(&Settings { language: Some(language) }).unwrap_or_default();
    let file = profile.join(SETTINGS_FILE);
    let temporary = profile.join(format!("{SETTINGS_FILE}.tmp"));
    std::fs::write(&temporary, text)?;
    std::fs::rename(temporary, file)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use life_board_api::services::pomodoro::timer::{Command, Settings, apply_command, create_state, empty_day};

    use super::*;

    const LOCALE_TS: &str = include_str!("../../../../../desktop/src/locale.ts");

    /// The `"key": "value"` lines of the `en` or `pt` object of `locale.ts`.
    fn locale_ts(object: &str) -> Vec<(String, String)> {
        let start = LOCALE_TS.find(&format!("const {object}")).expect("object");
        let body = &LOCALE_TS[start..];
        let body = &body[..body.find("\n}\n").expect("end of object")];
        let line = |line: &str| {
            let (key, value) = line.trim().split_once("\": \"")?;
            Some((key.strip_prefix('"')?.to_owned(), value.strip_suffix("\",")?.replace("\\\"", "\"")))
        };
        body.lines().filter_map(line).collect()
    }

    fn state(settings: Settings, commands: &[Command]) -> State {
        commands
            .iter()
            .fold(create_state(settings, empty_day(0), 0), |state, command| apply_command(state, *command, 0))
    }

    #[test]
    fn every_text_exists_in_both_languages_and_matches_the_window() {
        let (english, portuguese) = (locale_ts("en"), locale_ts("pt"));
        assert!(english.len() > MESSAGES.len() && portuguese.len() > MESSAGES.len());
        for &(key, en, pt) in MESSAGES {
            for (texts, text, language) in [(&english, en, "en"), (&portuguese, pt, "pt")] {
                let expected = texts.iter().find(|(name, _)| name == key).map(|(_, value)| value.as_str());
                assert!(!text.is_empty(), "{key} in {language}");
                assert_eq!(Some(text), expected, "{key} in {language}");
            }
        }
    }

    #[test]
    fn fills_the_placeholders() {
        assert_eq!(
            t(Language::En, "tray.paused", &[("phase", &"Focus"), ("time", &"10:00")]),
            "Focus paused — 10:00 left"
        );
        assert_eq!(t(Language::Pt, "tray.menuRunning", &[("phase", &"Foco"), ("minutes", &7)]), "Foco — faltam 7 min");
        assert_eq!(t(Language::En, "notify.takeBreak", &[]), "Time for a  min .");
        assert_eq!(t(Language::En, "tray.start", &[]), "Start");
        assert_eq!(t(Language::En, "nothing", &[]), "nothing");
        assert_eq!(phase_name(Language::Pt, Phase::LongBreak), "Pausa longa");
        assert_eq!(phase_name(Language::En, Phase::ShortBreak), "Short break");
        assert_eq!(phase_name(Language::En, Phase::Focus), "Focus");
    }

    #[test]
    fn picks_the_language_from_the_locale() {
        assert_eq!(Language::from_locale("pt_BR.UTF-8"), Language::Pt);
        assert_eq!(Language::from_locale("en_US.UTF-8"), Language::En);
        assert_eq!(Language::from_locale(""), Language::En);
        assert_eq!(
            (Language::parse("pt"), Language::parse("en"), Language::parse("fr")),
            (Some(Language::Pt), Some(Language::En), None)
        );
    }

    #[test]
    fn writes_the_completion_like_the_window() {
        let breaks = Settings { breaks_enabled: true, ..Settings::default() };
        let to_break = state(breaks, &[Command::Skip]);
        assert_eq!(
            completion(Language::En, Phase::Focus, &to_break),
            ("Focus session complete".into(), "Time for a 5 min short break.".into())
        );
        assert_eq!(
            completion(Language::Pt, Phase::Focus, &to_break),
            ("Sessão de foco concluída".into(), "Hora de uma pausa curta de 5 min.".into())
        );
        let to_focus = state(Settings::default(), &[]);
        assert_eq!(
            completion(Language::En, Phase::ShortBreak, &to_focus),
            ("Break's over".into(), "Back to focus — 25 min.".into())
        );
        let no_break = state(Settings::default(), &[]);
        assert_eq!(
            completion(Language::En, Phase::Focus, &no_break),
            ("Focus session complete".into(), "Nice work! Ready for the next one?".into())
        );
        let running = state(Settings::default(), &[Command::Start]);
        assert_eq!(
            completion(Language::Pt, Phase::ShortBreak, &running),
            ("Pausa encerrada".into(), "Hora de voltar ao foco — 25 min. O timer já está rodando.".into())
        );
    }

    #[test]
    fn keeps_the_language_in_the_profile() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(load(dir.path()), None);
        save(dir.path(), Language::Pt).expect("save");
        assert_eq!(load(dir.path()), Some(Language::Pt));
        assert_eq!(std::fs::read_to_string(dir.path().join(SETTINGS_FILE)).expect("file"), r#"{"language":"pt"}"#);
        std::fs::write(dir.path().join(SETTINGS_FILE), "{broken").expect("broken file");
        assert_eq!(load(dir.path()), None);
        std::fs::write(dir.path().join(SETTINGS_FILE), r#"{"language":"fr"}"#).expect("unknown language");
        assert_eq!(load(dir.path()), None);
    }
}
