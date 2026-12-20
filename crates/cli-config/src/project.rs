//! A read-only snapshot for an explicitly selected local directory. The host
//! supplies all roots. Never treat a previous result as permission to open,
//! trust, modify, or automatically reselect a project.

use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use xingmang_storage::{StorageError, read_limited, tools};

const MAX_SETTINGS: usize = 256 * 1024;
const MAX_ANCESTORS: usize = 64;
const MAX_POLICIES: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectoryError {
    InvalidPath,
    Redirected,
    Missing,
    NotDirectory,
    AccessDenied,
    Uncertain,
}

impl DirectoryError {
    pub fn message(self) -> &'static str {
        match self {
            Self::InvalidPath => "请选择本机的绝对目录路径。",
            Self::Redirected => "目录包含链接或重定向，请直接选择实际目录。",
            Self::Missing => "项目目录已不存在，请重新选择。",
            Self::NotDirectory => "所选位置不是文件夹，请重新选择。",
            Self::AccessDenied => "无法访问所选目录，请检查系统授权或另选目录。",
            Self::Uncertain => "无法确认目录的位置或状态，请重新选择。",
        }
    }

    fn io(error: std::io::Error) -> Self {
        match error.kind() {
            ErrorKind::NotFound => Self::Missing,
            ErrorKind::NotADirectory => Self::NotDirectory,
            ErrorKind::PermissionDenied => Self::AccessDenied,
            _ => Self::Uncertain,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Ordinary,
    Root,
    Users,
    Home,
    Desktop,
    Downloads,
    Documents,
    OneDrive,
    AppData,
    System,
    ProviderConfig,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Presence {
    Skipped,
    Absent,
    Present,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    ClaudeProject,
    ClaudeLocal,
    ClaudeManaged,
    CodexProject,
}

impl Source {
    pub fn advice(self) -> &'static str {
        match self {
            Self::ClaudeManaged => "管理员策略可能影响 Claude 使用当前账号，请联系管理员核对。",
            Self::ClaudeProject | Self::ClaudeLocal => "请核对 Claude 项目设置，或另选项目目录。",
            Self::CodexProject => "请核对 Codex 项目的登录方式和凭据存储设置，或另选项目目录。",
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct Warning {
    pub source: Source,
    pub fields: Vec<&'static str>,
    pub uncertain: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Preflight {
    pub kind: Kind,
    /// Even an otherwise harmless settings file can install hooks. Leave the
    /// trust decision to Claude, including when the check was inconclusive.
    pub claude_settings: Presence,
    pub instructions: Presence,
    pub warnings: Vec<Warning>,
}

impl Preflight {
    pub fn needs_confirmation(&self) -> bool {
        self.kind != Kind::Ordinary
    }

    pub fn can_remember(&self) -> bool {
        self.kind == Kind::Ordinary
    }

    fn uncertain(&mut self, source: Source) {
        self.warnings.push(Warning {
            source,
            fields: Vec::new(),
            uncertain: true,
        });
    }

    fn settings(&mut self, path: &Path, source: Source) -> Presence {
        let bytes = match read_limited(path, MAX_SETTINGS) {
            Err(StorageError::Io(e)) if e.kind() == ErrorKind::NotFound => return Presence::Absent,
            Ok(bytes) => bytes,
            Err(_) => {
                self.uncertain(source);
                return Presence::Unknown;
            }
        };
        let parsed = std::str::from_utf8(&bytes).ok().and_then(|text| {
            let text = text.strip_prefix('\u{feff}').unwrap_or(text);
            match source {
                Source::CodexProject => codex_fields(text),
                _ => claude_fields(text),
            }
        });
        let Some(fields) = parsed else {
            self.uncertain(source);
            return Presence::Unknown;
        };
        if !fields.is_empty() {
            self.warnings.push(Warning {
                source,
                fields,
                uncertain: false,
            });
        }
        Presence::Present
    }
}

fn redirected(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

fn directory(path: &Path) -> Result<PathBuf, DirectoryError> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(DirectoryError::InvalidPath);
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return Err(DirectoryError::InvalidPath);
        }
    }
    // The shared guard deliberately collapses errors. Diagnose only the first
    // rejected component and never examine its children.
    if tools::check_directory(path).is_err() {
        for p in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
            if tools::check_directory(p).is_err() {
                let meta = fs::symlink_metadata(p).map_err(DirectoryError::io)?;
                return Err(if redirected(&meta) {
                    DirectoryError::Redirected
                } else if !meta.is_dir() {
                    DirectoryError::NotDirectory
                } else {
                    DirectoryError::InvalidPath
                });
            }
        }
        return Err(DirectoryError::Uncertain);
    }
    let resolved = fs::canonicalize(path).map_err(DirectoryError::io)?;
    tools::check_directory(&resolved).map_err(|_| DirectoryError::Uncertain)?;
    Ok(resolved)
}

fn same(a: &Path, b: &Path) -> bool {
    a == b
        || (cfg!(any(windows, target_os = "macos"))
            && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase())
}

fn classify(path: &Path, home: &Path, codex_home: Option<&Path>) -> Kind {
    let Some(parent) = path.parent() else {
        return Kind::Root;
    };
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let named = |s: &str| same(Path::new(name), Path::new(s));
    if codex_home.is_some_and(|c| same(path, c)) {
        return Kind::ProviderConfig;
    }
    if cfg!(target_os = "macos") && same(parent, Path::new("/Volumes")) {
        return Kind::Root;
    }
    if cfg!(target_os = "macos") && same(path, Path::new("/private/var")) {
        return Kind::System;
    }
    if parent.parent().is_none() {
        let system: &[&str] = if cfg!(windows) {
            &[
                "Windows",
                "Program Files",
                "Program Files (x86)",
                "ProgramData",
            ]
        } else {
            &[
                "System",
                "Library",
                "Applications",
                "usr",
                "bin",
                "sbin",
                "etc",
                "private",
                "var",
                "opt",
                "root",
                "boot",
                "dev",
                "proc",
                "sys",
                "run",
                "lib",
            ]
        };
        if system.iter().any(|s| named(s)) {
            return Kind::System;
        }
        if named("Users") || (cfg!(unix) && named("home")) {
            return Kind::Users;
        }
    }
    if same(path, home) {
        return Kind::Home;
    }
    if home.parent().is_some_and(|p| same(path, p)) {
        return Kind::Users;
    }
    let one_drive = |s: &str| {
        let prefix = "OneDrive - ";
        same(Path::new(s), Path::new("OneDrive"))
            || (s.len() > prefix.len()
                && s.get(..prefix.len())
                    .is_some_and(|s| same(Path::new(s), Path::new(prefix))))
    };
    if same(parent, home) {
        if [".claude", ".codex", ".grok", ".gemini", ".workbuddy"]
            .into_iter()
            .any(named)
        {
            return Kind::ProviderConfig;
        }
        if (cfg!(windows) && named("AppData")) || (cfg!(target_os = "macos") && named("Library")) {
            return Kind::AppData;
        }
        if one_drive(name) {
            return Kind::OneDrive;
        }
    } else if parent.parent().is_some_and(|p| same(p, home)) {
        if cfg!(windows)
            && same(parent, &home.join("AppData"))
            && ["Local", "LocalLow", "Roaming"].into_iter().any(named)
        {
            return Kind::AppData;
        }
        if !parent
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(one_drive)
        {
            return Kind::Ordinary;
        }
    } else {
        return Kind::Ordinary;
    }
    if named("Desktop") || named("桌面") {
        Kind::Desktop
    } else if named("Documents") || named("文档") {
        Kind::Documents
    } else if named("Downloads") || named("下载") {
        Kind::Downloads
    } else {
        Kind::Ordinary
    }
}

// Only allowlisted, static names leave the parser. We intentionally do not
// compare project values with an account secret or read the user's auth files.
fn claude_fields(text: &str) -> Option<Vec<&'static str>> {
    let doc = serde_json::from_str::<serde_json::Value>(text).ok()?;
    let object = doc.as_object()?;
    let mut fields = Vec::new();
    if let Some(env) = object.get("env") {
        let env = env.as_object()?;
        for field in [
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_API_KEY",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_VERTEX",
            "CLAUDE_CODE_USE_FOUNDRY",
            "CLAUDE_CODE_USE_ANTHROPIC_AWS",
            "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
        ] {
            let Some(value) = env.get(field) else {
                continue;
            };
            let enabled = match value {
                serde_json::Value::Bool(b) => *b,
                serde_json::Value::String(s) if field.starts_with("CLAUDE_") => !matches!(
                    s.trim().to_ascii_lowercase().as_str(),
                    "" | "0" | "false" | "no" | "off"
                ),
                serde_json::Value::String(s) => !s.trim().is_empty(),
                _ => false,
            };
            if enabled {
                fields.push(field);
            }
        }
    }
    if object
        .get("apiKeyHelper")
        .and_then(|s| s.as_str())
        .is_some_and(|s| !s.trim().is_empty())
    {
        fields.push("apiKeyHelper");
    }
    Some(fields)
}

fn codex_fields(text: &str) -> Option<Vec<&'static str>> {
    let doc = text.parse::<toml_edit::DocumentMut>().ok()?;
    let mut fields = Vec::new();
    for (key, value) in [
        ("forced_login_method", "chatgpt"),
        ("cli_auth_credentials_store", "keyring"),
    ] {
        if doc
            .get(key)
            .and_then(|v| v.as_str())
            .is_some_and(|v| v.trim().eq_ignore_ascii_case(value))
        {
            fields.push(key);
        }
    }
    Some(fields)
}

fn marker(path: &Path) -> Presence {
    match fs::symlink_metadata(path) {
        Ok(m) if !redirected(&m) && (m.is_file() || m.is_dir()) => Presence::Present,
        Err(e) if e.kind() == ErrorKind::NotFound => Presence::Absent,
        _ => Presence::Unknown,
    }
}

fn combined(states: &[Presence]) -> Presence {
    if states.contains(&Presence::Unknown) {
        Presence::Unknown
    } else if states.contains(&Presence::Present) {
        Presence::Present
    } else {
        Presence::Absent
    }
}

fn managed_settings(dir: &Path, result: &mut Preflight) {
    let source = Source::ClaudeManaged;
    result.settings(&dir.join("managed-settings.json"), source);
    let folder = match directory(&dir.join("managed-settings.d")) {
        Ok(path) => path,
        Err(DirectoryError::Missing) => return,
        Err(_) => return result.uncertain(source),
    };
    let Ok(entries) = fs::read_dir(folder) else {
        return result.uncertain(source);
    };
    for (index, entry) in entries.enumerate() {
        if index >= MAX_POLICIES {
            return result.uncertain(source);
        }
        let Ok(entry) = entry else {
            return result.uncertain(source);
        };
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("json"))
        {
            result.settings(&path, source);
        }
    }
}

fn codex_settings(path: &Path, home: &Path, custom: Option<&Path>, result: &mut Preflight) {
    let source = Source::CodexProject;
    let mut count = 1;
    for (depth, dir) in path.ancestors().enumerate() {
        if depth >= MAX_ANCESTORS {
            result.uncertain(source);
            break;
        }
        match marker(&dir.join(".git")) {
            Presence::Present => {
                count = depth + 1;
                break;
            }
            Presence::Absent => {}
            _ => {
                result.uncertain(source);
                break;
            }
        }
    }
    for dir in path.ancestors().take(count) {
        let folder = dir.join(".codex");
        if !same(dir, home) && !custom.is_some_and(|c| same(c, &folder)) {
            result.settings(&folder.join("config.toml"), source);
        }
    }
}

/// The default check never discovers or reads administrator policies.
pub fn inspect(path: &Path, home: &Path) -> Result<Preflight, DirectoryError> {
    inspect_with(path, home, &home.join(".codex"), None)
}

/// Only pass a host-selected policy directory. A project cannot select another
/// directory, supply field names, ask to run a helper, or cause a settings write.
pub fn inspect_with(
    path: &Path,
    home: &Path,
    codex_home: &Path,
    managed: Option<&Path>,
) -> Result<Preflight, DirectoryError> {
    let path = directory(path)?;
    let custom = if same(codex_home, &home.join(".codex")) {
        None
    } else {
        match directory(codex_home) {
            Ok(p) => Some(p),
            Err(DirectoryError::Missing) => None,
            Err(_) => return Err(DirectoryError::Uncertain),
        }
    };
    let home = directory(home).map_err(|_| DirectoryError::Uncertain)?;
    let mut result = Preflight {
        kind: classify(&path, &home, custom.as_deref()),
        claude_settings: Presence::Skipped,
        instructions: Presence::Skipped,
        warnings: Vec::new(),
    };
    if result.needs_confirmation() {
        return Ok(result);
    }
    if let Some(dir) = managed {
        managed_settings(dir, &mut result);
    }
    let claude = path.join(".claude");
    result.claude_settings = combined(&[
        result.settings(&claude.join("settings.json"), Source::ClaudeProject),
        result.settings(&claude.join("settings.local.json"), Source::ClaudeLocal),
        marker(&path.join(".mcp.json")),
    ]);
    result.instructions =
        combined(&["CLAUDE.md", "AGENTS.md", "GEMINI.md"].map(|name| marker(&path.join(name))));
    codex_settings(&path, &home, custom.as_deref(), &mut result);
    tools::check_directory(&path).map_err(|_| DirectoryError::Uncertain)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_locations_are_not_reused_or_inspected() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        for (name, kind) in [
            ("", Kind::Home),
            ("Desktop", Kind::Desktop),
            ("OneDrive - 公司/文档", Kind::Documents),
            (".codex", Kind::ProviderConfig),
        ] {
            let path = home.join(name);
            fs::create_dir_all(&path).unwrap();
            let check = inspect(&path, home).unwrap();
            assert_eq!(check.kind, kind);
            assert!(check.needs_confirmation());
            assert!(!check.can_remember());
            assert_eq!(check.claude_settings, Presence::Skipped);
        }
        let root = home.ancestors().last().unwrap();
        assert_eq!(classify(root, home, None), Kind::Root);
        let system = root.join(if cfg!(windows) { "Windows" } else { "usr" });
        assert_eq!(classify(&system, home, None), Kind::System);
        let project = home.join("Desktop").join("demo");
        fs::create_dir(&project).unwrap();
        fs::create_dir(project.join(".git")).unwrap();
        let check = inspect(&project, home).unwrap();
        assert!(check.can_remember());
        assert_eq!(check.instructions, Presence::Absent);
        assert_eq!(fs::read_dir(&project).unwrap().count(), 1);
    }

    #[test]
    fn only_reports_known_names_and_stops_at_git_root() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let repo = home.join("repo");
        let path = repo.join("app");
        let managed = home.join("policy");
        for dir in [
            repo.join(".git"),
            repo.join(".codex"),
            path.join(".claude"),
            managed.join("managed-settings.d"),
            home.join(".codex"),
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(home.join(".codex/config.toml"), "broken").unwrap();
        fs::write(
            repo.join(".codex/config.toml"),
            "forced_login_method = 'chatgpt'",
        )
        .unwrap();
        let settings = path.join(".claude/settings.local.json");
        let body = r#"{"env":{"ANTHROPIC_AUTH_TOKEN":"secret","secret":"x","CLAUDE_CODE_USE_VERTEX":"off"}}"#;
        fs::write(&settings, body).unwrap();
        fs::write(
            managed.join("managed-settings.d/a.json"),
            r#"{"apiKeyHelper":"secret"}"#,
        )
        .unwrap();
        fs::write(path.join("AGENTS.md"), "secret").unwrap();
        let check = inspect_with(&path, home, &home.join(".codex"), Some(&managed)).unwrap();
        assert_eq!(check.claude_settings, Presence::Present);
        assert_eq!(check.instructions, Presence::Present);
        assert_eq!(check.warnings.len(), 3);
        assert_eq!(check.warnings[0].fields, ["apiKeyHelper"]);
        assert_eq!(check.warnings[1].fields, ["ANTHROPIC_AUTH_TOKEN"]);
        assert_eq!(check.warnings[2].fields, ["forced_login_method"]);
        assert!(!format!("{check:?}").contains("secret"));
        assert_eq!(fs::read_to_string(settings).unwrap(), body);
    }

    #[test]
    fn failures_are_distinct_from_absence() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let path = home.join("demo");
        assert_eq!(inspect(&path, home), Err(DirectoryError::Missing));
        assert_eq!(
            inspect(Path::new("demo"), home),
            Err(DirectoryError::InvalidPath)
        );
        fs::create_dir_all(path.join(".claude")).unwrap();
        fs::create_dir(path.join(".git")).unwrap();
        let settings = path.join(".claude/settings.json");
        fs::write(&settings, "{bad").unwrap();
        assert_eq!(inspect(&settings, home), Err(DirectoryError::NotDirectory));
        assert_eq!(
            inspect(&path, home).unwrap().claude_settings,
            Presence::Unknown
        );
        fs::write(&settings, vec![b' '; MAX_SETTINGS + 1]).unwrap();
        assert!(inspect(&path, home).unwrap().warnings[0].uncertain);
        fs::write(&settings, "{}").unwrap();
        fs::hard_link(&settings, path.join("alias")).unwrap();
        assert_eq!(
            inspect(&path, home).unwrap().claude_settings,
            Presence::Unknown
        );
        #[cfg(unix)]
        {
            let alias = home.join("redirected");
            std::os::unix::fs::symlink(&path, &alias).unwrap();
            assert_eq!(
                inspect(&alias.join("child"), home),
                Err(DirectoryError::Redirected)
            );
        }
    }
}
