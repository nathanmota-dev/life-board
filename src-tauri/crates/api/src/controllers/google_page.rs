//! The page the browser tab shows when Google redirects back to the API, in the
//! app's language. Everything is inline: the page's CSP allows no other resource.

use crate::dto::google::PageLanguage;

/// The Life Board mark: the app icon's LayoutDashboard on the accent square.
const LOGO: &str = concat!(
    "<svg width=\"28\" height=\"28\" viewBox=\"0 0 96 96\" aria-hidden=\"true\">",
    "<rect width=\"96\" height=\"96\" rx=\"24\" fill=\"#FF892B\"/>",
    "<g transform=\"translate(20 20) scale(2.3333333333)\" fill=\"none\" stroke=\"#fff\" stroke-width=\"2.2\" ",
    "stroke-linecap=\"round\" stroke-linejoin=\"round\">",
    "<rect width=\"7\" height=\"9\" x=\"3\" y=\"3\" rx=\"1\"/><rect width=\"7\" height=\"5\" x=\"14\" y=\"3\" rx=\"1\"/>",
    "<rect width=\"7\" height=\"9\" x=\"14\" y=\"12\" rx=\"1\"/><rect width=\"7\" height=\"5\" x=\"3\" y=\"16\" rx=\"1\"/>",
    "</g></svg>"
);

const CHECK: &str = concat!(
    "<svg width=\"28\" height=\"28\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2.5\" ",
    "stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"M20 6 9 17l-5-5\"/></svg>"
);

const CROSS: &str = concat!(
    "<svg width=\"28\" height=\"28\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2.5\" ",
    "stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"M18 6 6 18M6 6l12 12\"/></svg>"
);

const STYLE: &str = concat!(
    ":root{color-scheme:light dark;--bg:#f4f4f5;--card:#fff;--text:#18181b;--muted:#71717a;--border:#e4e4e7;",
    "--ok:#16a34a;--ok-bg:#dcfce7;--error:#dc2626;--error-bg:#fee2e2}",
    "@media (prefers-color-scheme:dark){:root{--bg:#09090b;--card:#18181b;--text:#fafafa;--muted:#a1a1aa;",
    "--border:#27272a;--ok:#4ade80;--ok-bg:#052e16;--error:#f87171;--error-bg:#450a0a}}",
    "*{box-sizing:border-box}",
    "body{margin:0;min-height:100vh;display:grid;place-items:center;padding:1.5rem;background:var(--bg);",
    "color:var(--text);font:16px/1.5 system-ui,-apple-system,\"Segoe UI\",Roboto,sans-serif}",
    "main{width:100%;max-width:26rem;padding:2rem;border:1px solid var(--border);border-radius:1rem;",
    "background:var(--card);text-align:center;box-shadow:0 12px 32px rgb(0 0 0/.08)}",
    ".brand{display:flex;align-items:center;justify-content:center;gap:.5rem;margin-bottom:1.75rem;",
    "font-size:.875rem;font-weight:600}",
    ".status{display:grid;place-items:center;width:3.5rem;height:3.5rem;margin:0 auto 1rem;border-radius:999px}",
    ".ok .status{background:var(--ok-bg);color:var(--ok)}.error .status{background:var(--error-bg);color:var(--error)}",
    "h1{margin:0 0 .5rem;font-size:1.25rem;line-height:1.3}p{margin:.25rem 0;color:var(--muted)}",
    "code{display:inline-block;margin-top:1.25rem;padding:.125rem .5rem;border-radius:.375rem;background:var(--bg);",
    "color:var(--muted);font-size:.75rem}"
);

struct Texts {
    title: &'static str,
    message: &'static str,
}

fn success_copy(language: PageLanguage) -> Texts {
    match language {
        PageLanguage::Pt => Texts {
            title: "Google Agenda conectado",
            message: "Você já pode fechar esta aba e voltar ao Life Board.",
        },
        PageLanguage::En => {
            Texts { title: "Google Calendar connected", message: "You can close this tab and go back to Life Board." }
        }
    }
}

fn error_copy(language: PageLanguage) -> Texts {
    match language {
        PageLanguage::Pt => Texts {
            title: "Não foi possível conectar o Google Agenda",
            message: "Volte ao Life Board e tente novamente.",
        },
        PageLanguage::En => {
            Texts { title: "Couldn’t connect Google Calendar", message: "Go back to Life Board and try again." }
        }
    }
}

/// What the error page adds for a code the user can't make sense of alone.
fn hint(language: PageLanguage, code: &str) -> Option<&'static str> {
    match (code, language) {
        ("google_email_unavailable", PageLanguage::Pt) => Some("O Google não confirmou o e-mail da conta escolhida."),
        ("google_email_unavailable", PageLanguage::En) => {
            Some("Google did not confirm the email of the chosen account.")
        }
        ("access_denied", PageLanguage::Pt) => {
            Some("O Life Board precisa da permissão para ver e editar os eventos da agenda.")
        }
        ("access_denied", PageLanguage::En) => {
            Some("Life Board needs the permission to view and edit calendar events.")
        }
        _ => None,
    }
}

fn render(language: PageLanguage, kind: &str, icon: &str, texts: &Texts, extra: &str) -> String {
    format!(
        "<!doctype html><html lang=\"{lang}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{title} · Life Board</title><style>{STYLE}</style></head><body>\
         <main class=\"{kind}\"><div class=\"brand\">{LOGO}<span>Life Board</span></div>\
         <div class=\"status\">{icon}</div><h1>{title}</h1><p>{message}</p>{extra}</main></body></html>",
        lang = if language == PageLanguage::Pt { "pt-BR" } else { "en" },
        title = texts.title,
        message = texts.message,
    )
}

pub fn success(language: PageLanguage) -> String {
    render(language, "ok", CHECK, &success_copy(language), "")
}

/// `code` must already be safe to print (see `safe_code`).
pub fn failure(language: PageLanguage, code: &str) -> String {
    let hint = hint(language, code).map(|text| format!("<p>{text}</p>")).unwrap_or_default();
    render(language, "error", CROSS, &error_copy(language), &format!("{hint}<code>{code}</code>"))
}
