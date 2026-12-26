use std::path::Path;

use agam_core::AppCategory;

/// Derive a clean human-friendly app name from an executable path or fallback title.
pub fn infer_app_name(exe_path: Option<&str>, window_title: Option<&str>) -> String {
    if let Some(path) = exe_path
        && let Some(stem) = Path::new(path).file_stem().and_then(|s| s.to_str())
    {
        let trimmed = stem.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Some(title) = window_title {
        let trimmed = title.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "Unknown".to_string()
}

/// Classify a foreground application into an `AppCategory` using executable name,
/// window title, and optional browser URL.
pub fn classify_app(
    app_name: &str,
    exe_path: Option<&str>,
    window_title: Option<&str>,
    url: Option<&str>,
) -> AppCategory {
    let exe_stem = exe_path
        .and_then(|p| Path::new(p).file_stem().and_then(|s| s.to_str()))
        .unwrap_or("")
        .to_ascii_lowercase();
    let app = app_name.to_ascii_lowercase();
    let title = window_title.unwrap_or("").to_ascii_lowercase();
    let url_lower = url.unwrap_or("").to_ascii_lowercase();

    // 1. Check browser URL first when present so web apps classify accurately.
    if !url_lower.is_empty()
        && let Some(cat) = classify_url(&url_lower)
    {
        return cat;
    }

    // 2. Native executables (highest confidence).
    if is_any(
        &exe_stem,
        &app,
        &[
            "code",
            "code - insiders",
            "cursor",
            "windsurf",
            "zed",
            "devenv",
            "idea64",
            "idea",
            "pycharm64",
            "pycharm",
            "webstorm64",
            "webstorm",
            "rustrover64",
            "rustrover",
            "goland64",
            "goland",
            "clion64",
            "clion",
            "rider64",
            "rider",
            "neovim",
            "nvim",
            "nvim-qt",
            "sublime_text",
            "notepad++",
            "xcode",
            "android studio",
            "studio64",
            "helix",
            "hx",
        ],
    ) {
        return AppCategory::Ide;
    }

    if is_any(
        &exe_stem,
        &app,
        &[
            "windowsterminal",
            "wt",
            "powershell",
            "pwsh",
            "cmd",
            "conhost",
            "alacritty",
            "wezterm-gui",
            "wezterm",
            "kitty",
            "hyper",
            "mintty",
            "iterm2",
            "terminal",
            "gnome-terminal-server",
            "konsole",
            "warp",
            "ghostty",
            "foot",
            "rio",
            "tabby",
        ],
    ) {
        return AppCategory::Terminal;
    }

    if is_any(
        &exe_stem,
        &app,
        &[
            "outlook",
            "olk",
            "thunderbird",
            "mailspring",
            "spark",
            "hxoutlook",
            "postbox",
            "apple mail",
            "geary",
        ],
    ) {
        return AppCategory::Email;
    }

    if is_any(
        &exe_stem,
        &app,
        &[
            "slack",
            "discord",
            "telegram",
            "whatsapp",
            "signal",
            "element",
            "rocketchat",
            "mattermost",
            "messages",
            "skype",
            "zulip",
        ],
    ) {
        return AppCategory::Chat;
    }

    if is_any(
        &exe_stem,
        &app,
        &[
            "zoom",
            "cpthost",
            "teams",
            "ms-teams",
            "webex",
            "ciscocollabhost",
            "gotomeeting",
            "bluejeans",
            "loom",
            "facetime",
            "around",
            "tuple",
        ],
    ) {
        return AppCategory::Meeting;
    }

    if is_any(
        &exe_stem,
        &app,
        &[
            "winword",
            "word",
            "notepad",
            "wordpad",
            "notion",
            "obsidian",
            "logseq",
            "typora",
            "onenote",
            "evernote",
            "bear",
            "pages",
            "libreoffice",
            "soffice",
            "soffice.bin",
            "craft",
            "linear",
            "scrivener",
            "acrobat",
            "acrord32",
        ],
    ) {
        return AppCategory::Docs;
    }

    // 3. Browsers: inspect window title for web apps before returning Browser.
    let is_browser = is_any(
        &exe_stem,
        &app,
        &[
            "chrome",
            "msedge",
            "firefox",
            "brave",
            "vivaldi",
            "opera",
            "arc",
            "safari",
            "zen",
            "chromium",
            "waterfox",
            "librewolf",
            "thorium",
        ],
    );
    if is_browser {
        if let Some(cat) = classify_title_hint(&title) {
            return cat;
        }
        return AppCategory::Browser;
    }

    // 4. Fallback title hints for wrapped PWAs / Electron apps.
    if let Some(cat) = classify_title_hint(&title) {
        return cat;
    }

    AppCategory::Other
}

fn is_any(exe_stem: &str, app_name: &str, candidates: &[&str]) -> bool {
    candidates.iter().any(|c| exe_stem == *c || app_name == *c)
}

fn classify_url(url: &str) -> Option<AppCategory> {
    if contains_any(
        url,
        &[
            "mail.google.com",
            "outlook.office.com",
            "outlook.live.com",
            "mail.yahoo.com",
            "mail.proton.me",
            "app.fastmail.com",
            "app.superhuman.com",
        ],
    ) {
        return Some(AppCategory::Email);
    }
    if contains_any(
        url,
        &[
            "meet.google.com",
            "zoom.us/",
            "teams.microsoft.com",
            "teams.live.com",
            "whereby.com",
            "webex.com",
            "cal.com/video",
            "huddle",
        ],
    ) {
        return Some(AppCategory::Meeting);
    }
    if contains_any(
        url,
        &[
            "app.slack.com",
            "discord.com/channels",
            "web.whatsapp.com",
            "web.telegram.org",
            "messenger.com",
            "messages.google.com",
        ],
    ) {
        return Some(AppCategory::Chat);
    }
    if contains_any(
        url,
        &[
            "docs.google.com",
            "notion.so",
            "coda.io",
            "confluence",
            "dropbox.com/paper",
            "paper.dropbox.com",
            "overleaf.com",
            "word.cloud.microsoft",
            "linear.app",
            "atlassian.net/wiki",
        ],
    ) {
        return Some(AppCategory::Docs);
    }
    if contains_any(
        url,
        &[
            "github.dev",
            "vscode.dev",
            "codesandbox.io",
            "stackblitz.com",
            "replit.com",
            "colab.research.google.com",
        ],
    ) {
        return Some(AppCategory::Ide);
    }
    None
}

fn classify_title_hint(title: &str) -> Option<AppCategory> {
    if title.is_empty() {
        return None;
    }
    if contains_any(
        title,
        &[
            "gmail",
            "outlook",
            "proton mail",
            "fastmail",
            "superhuman",
            "yahoo mail",
        ],
    ) {
        return Some(AppCategory::Email);
    }
    if contains_any(
        title,
        &[
            "google meet",
            "zoom meeting",
            "microsoft teams",
            "webex meeting",
        ],
    ) {
        return Some(AppCategory::Meeting);
    }
    if contains_any(
        title,
        &["slack", "discord", "whatsapp", "telegram", "messenger"],
    ) {
        return Some(AppCategory::Chat);
    }
    if contains_any(
        title,
        &[
            "google docs",
            "notion",
            "confluence",
            "overleaf",
            "google sheets",
        ],
    ) {
        return Some(AppCategory::Docs);
    }
    if contains_any(title, &["visual studio code", "vscode.dev", "github.dev"]) {
        return Some(AppCategory::Ide);
    }
    None
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_ides() {
        assert_eq!(
            classify_app(
                "Code",
                Some(r"C:\Program Files\Microsoft VS Code\Code.exe"),
                Some("lib.rs - agam"),
                None
            ),
            AppCategory::Ide
        );
        assert_eq!(
            classify_app(
                "Cursor",
                Some(r"C:\Users\me\AppData\Local\Programs\cursor\Cursor.exe"),
                Some("main.rs"),
                None
            ),
            AppCategory::Ide
        );
        assert_eq!(
            classify_app(
                "rustrover64",
                Some(r"C:\JetBrains\rustrover64.exe"),
                None,
                None
            ),
            AppCategory::Ide
        );
    }

    #[test]
    fn classifies_email_and_gmail_in_chrome() {
        assert_eq!(
            classify_app(
                "OUTLOOK",
                Some(r"C:\Program Files\Microsoft Office\OUTLOOK.EXE"),
                Some("Inbox"),
                None
            ),
            AppCategory::Email
        );
        assert_eq!(
            classify_app(
                "chrome",
                Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
                Some("Inbox (3) - user@example.com - Gmail - Google Chrome"),
                Some("https://mail.google.com/mail/u/0/#inbox")
            ),
            AppCategory::Email
        );
        assert_eq!(
            classify_app(
                "chrome",
                Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
                Some("Inbox - Gmail - Google Chrome"),
                None
            ),
            AppCategory::Email
        );
    }

    #[test]
    fn classifies_chat_and_meetings() {
        assert_eq!(
            classify_app("slack", Some(r"C:\Slack\slack.exe"), Some("#general"), None),
            AppCategory::Chat
        );
        assert_eq!(
            classify_app(
                "Discord",
                Some(r"C:\Discord\Discord.exe"),
                Some("Voice"),
                None
            ),
            AppCategory::Chat
        );
        assert_eq!(
            classify_app(
                "Zoom",
                Some(r"C:\Zoom\Zoom.exe"),
                Some("Zoom Meeting"),
                None
            ),
            AppCategory::Meeting
        );
        assert_eq!(
            classify_app(
                "ms-teams",
                Some(r"C:\Teams\ms-teams.exe"),
                Some("Standup"),
                None
            ),
            AppCategory::Meeting
        );
        assert_eq!(
            classify_app(
                "msedge",
                Some(r"C:\Program Files\Microsoft\Edge\msedge.exe"),
                Some("Meet - abc-defg-hij"),
                Some("https://meet.google.com/abc-defg-hij")
            ),
            AppCategory::Meeting
        );
    }

    #[test]
    fn classifies_terminal_docs_browser_and_other() {
        assert_eq!(
            classify_app(
                "WindowsTerminal",
                Some(r"C:\Windows\WindowsTerminal.exe"),
                Some("PowerShell"),
                None
            ),
            AppCategory::Terminal
        );
        assert_eq!(
            classify_app(
                "pwsh",
                Some(r"C:\Program Files\PowerShell\7\pwsh.exe"),
                None,
                None
            ),
            AppCategory::Terminal
        );
        assert_eq!(
            classify_app(
                "notepad",
                Some(r"C:\Windows\System32\notepad.exe"),
                Some("notes.txt - Notepad"),
                None
            ),
            AppCategory::Docs
        );
        assert_eq!(
            classify_app(
                "WINWORD",
                Some(r"C:\Office\WINWORD.EXE"),
                Some("Document1 - Word"),
                None
            ),
            AppCategory::Docs
        );
        assert_eq!(
            classify_app(
                "chrome",
                Some(r"C:\Chrome\chrome.exe"),
                Some("Rust Programming Language - Google Chrome"),
                Some("https://www.rust-lang.org/")
            ),
            AppCategory::Browser
        );
        assert_eq!(
            classify_app(
                "calc",
                Some(r"C:\Windows\System32\calc.exe"),
                Some("Calculator"),
                None
            ),
            AppCategory::Other
        );
    }

    #[test]
    fn infer_app_name_falls_back_gracefully() {
        assert_eq!(
            infer_app_name(Some(r"C:\Program Files\VS Code\Code.exe"), Some("foo")),
            "Code"
        );
        assert_eq!(infer_app_name(None, Some("Untitled")), "Untitled");
        assert_eq!(infer_app_name(None, None), "Unknown");
    }
}
