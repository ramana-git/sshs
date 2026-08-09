use anyhow::{Context, Result, bail};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::HostOrigin;

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewHost {
    pub alias: String,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub port: Option<String>,
    pub proxy_jump: Option<String>,
    pub proxy_command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldEdit {
    Keep,
    Set(String),
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostEdits {
    pub hostname: FieldEdit,
    pub user: FieldEdit,
    pub port: FieldEdit,
    pub proxy_jump: FieldEdit,
    pub proxy_command: FieldEdit,
}

#[must_use]
pub fn resolve_path(path: &str) -> PathBuf {
    PathBuf::from(shellexpand::tilde(path).into_owned())
}

pub fn append_host(path: &Path, host: &NewHost) -> Result<()> {
    validate_new_host(host)?;
    let path = writable_path(path)?;
    let existing = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            return Err(error).with_context(|| format!("failed to read {}", path.display()));
        }
    };
    let newline = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with(['\n', '\r']) {
        updated.push_str(newline);
    }
    if !updated.is_empty() && !updated.ends_with(&format!("{newline}{newline}")) {
        updated.push_str(newline);
    }
    updated.push_str(&format_new_host(host, newline));

    durable_replace(&path, updated.as_bytes())
}

pub fn update_host(origin: &HostOrigin, edits: &HostEdits) -> Result<()> {
    validate_edits(edits)?;
    let path = writable_path(origin.path())?;
    let original =
        fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
    let uses_crlf = original.contains("\r\n");
    let had_trailing_newline = original.ends_with('\n');
    let normalized = original.replace("\r\n", "\n");
    let mut lines: Vec<String> = normalized.lines().map(str::to_string).collect();
    let start = origin
        .line()
        .checked_sub(1)
        .context("host declaration has an invalid line number")?;
    if start >= lines.len()
        || directive_name(&lines[start]) != Some("host")
        || lines[start].trim() != origin.declaration()
    {
        bail!(
            "{} changed since it was loaded; reload before editing",
            path.display()
        );
    }

    apply_field_edit(&mut lines, start, "HostName", &edits.hostname);
    apply_field_edit(&mut lines, start, "User", &edits.user);
    apply_field_edit(&mut lines, start, "Port", &edits.port);
    apply_field_edit(&mut lines, start, "ProxyJump", &edits.proxy_jump);
    apply_field_edit(&mut lines, start, "ProxyCommand", &edits.proxy_command);

    let newline = if uses_crlf { "\r\n" } else { "\n" };
    let mut updated = lines.join(newline);
    if had_trailing_newline {
        updated.push_str(newline);
    }
    durable_replace(&path, updated.as_bytes())
}

fn validate_new_host(host: &NewHost) -> Result<()> {
    if host.alias.is_empty()
        || host.alias.starts_with('-')
        || host
            .alias
            .chars()
            .any(|character| character.is_control() || "#*?!\"".contains(character))
    {
        bail!(
            "host alias must be a concrete, non-option name without quotes or pattern characters"
        );
    }
    validate_value("HostName", host.hostname.as_deref())?;
    validate_value("User", host.user.as_deref())?;
    validate_port(host.port.as_deref())?;
    validate_value("ProxyJump", host.proxy_jump.as_deref())?;
    validate_value("ProxyCommand", host.proxy_command.as_deref())?;
    if host.proxy_jump.is_some() && host.proxy_command.is_some() {
        bail!("ProxyJump and ProxyCommand are mutually exclusive");
    }
    Ok(())
}

fn validate_edits(edits: &HostEdits) -> Result<()> {
    validate_edit_value("HostName", &edits.hostname)?;
    validate_edit_value("User", &edits.user)?;
    match &edits.port {
        FieldEdit::Set(value) => validate_port(Some(value))?,
        FieldEdit::Keep | FieldEdit::Remove => {}
    }
    validate_edit_value("ProxyJump", &edits.proxy_jump)?;
    validate_edit_value("ProxyCommand", &edits.proxy_command)?;
    if matches!(edits.proxy_jump, FieldEdit::Set(_))
        && matches!(edits.proxy_command, FieldEdit::Set(_))
    {
        bail!("ProxyJump and ProxyCommand are mutually exclusive");
    }
    Ok(())
}

fn validate_edit_value(name: &str, edit: &FieldEdit) -> Result<()> {
    match edit {
        FieldEdit::Set(value) => validate_value(name, Some(value)),
        FieldEdit::Keep | FieldEdit::Remove => Ok(()),
    }
}

fn validate_value(name: &str, value: Option<&str>) -> Result<()> {
    if value.is_some_and(|value| value.contains(['\r', '\n', '\0'])) {
        bail!("{name} cannot contain line breaks or NUL characters");
    }
    Ok(())
}

fn validate_port(port: Option<&str>) -> Result<()> {
    let Some(port) = port else {
        return Ok(());
    };
    let port_number: u16 = port.parse().context("Port must be an integer")?;
    if port_number == 0 {
        bail!("Port must be between 1 and 65535");
    }
    Ok(())
}

fn format_new_host(host: &NewHost, newline: &str) -> String {
    let alias = if host.alias.chars().any(char::is_whitespace) {
        format!("\"{}\"", host.alias)
    } else {
        host.alias.clone()
    };
    let mut lines = vec![format!("Host {alias}")];
    push_optional(&mut lines, "HostName", host.hostname.as_deref());
    push_optional(&mut lines, "User", host.user.as_deref());
    push_optional(&mut lines, "Port", host.port.as_deref());
    push_optional(&mut lines, "ProxyJump", host.proxy_jump.as_deref());
    push_optional(&mut lines, "ProxyCommand", host.proxy_command.as_deref());
    format!("{}{newline}", lines.join(newline))
}

fn push_optional(lines: &mut Vec<String>, name: &str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        lines.push(format!("  {name} {value}"));
    }
}

fn apply_field_edit(lines: &mut Vec<String>, start: usize, name: &str, edit: &FieldEdit) {
    if matches!(edit, FieldEdit::Keep) {
        return;
    }
    let end = block_end(lines, start);
    let positions: Vec<usize> = (start + 1..end)
        .filter(|index| {
            directive_name(&lines[*index])
                .is_some_and(|directive| directive.eq_ignore_ascii_case(name))
        })
        .collect();

    match edit {
        FieldEdit::Keep => {}
        FieldEdit::Set(value) => {
            if let Some(first) = positions.first().copied() {
                lines[first] = format!("  {name} {value}");
            } else {
                lines.insert(end, format!("  {name} {value}"));
            }
        }
        FieldEdit::Remove => {
            for position in positions.into_iter().rev() {
                lines.remove(position);
            }
        }
    }
}

fn block_end(lines: &[String], start: usize) -> usize {
    (start + 1..lines.len())
        .find(|index| matches!(directive_name(&lines[*index]), Some("host" | "match")))
        .unwrap_or(lines.len())
}

fn directive_name(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    trimmed
        .split_once(|character: char| character.is_whitespace() || character == '=')
        .map_or(Some(trimmed), |(name, _)| Some(name))
        .map(|name| {
            if name.eq_ignore_ascii_case("host") {
                "host"
            } else if name.eq_ignore_ascii_case("match") {
                "match"
            } else {
                name
            }
        })
}

fn writable_path(path: &Path) -> Result<PathBuf> {
    match fs::canonicalize(path) {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(path.to_path_buf()),
        Err(error) => Err(error).with_context(|| format!("failed to resolve {}", path.display())),
    }
}

fn durable_replace(path: &Path, contents: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent_was_missing = !parent.exists();
    fs::create_dir_all(parent).with_context(|| format!("failed to create {}", parent.display()))?;
    set_private_directory_permissions(parent, parent_was_missing)?;

    let existing_permissions = fs::metadata(path)
        .ok()
        .map(|metadata| metadata.permissions());
    let (temporary_path, mut temporary_file) = create_temporary_file(path)?;
    let result = (|| -> Result<()> {
        temporary_file.write_all(contents)?;
        temporary_file.sync_all()?;
        if let Some(permissions) = existing_permissions {
            fs::set_permissions(&temporary_path, permissions)?;
        } else {
            set_private_file_permissions(&temporary_path)?;
        }
        drop(temporary_file);
        replace_file(&temporary_path, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary_path);
    }
    result.with_context(|| format!("failed to update {}", path.display()))
}

fn create_temporary_file(path: &Path) -> Result<(PathBuf, File)> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("config");
    for _ in 0..100 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary_path = parent.join(format!(
            ".{file_name}.sshs-{}-{sequence}.tmp",
            std::process::id()
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary_path)
        {
            Ok(file) => return Ok((temporary_path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    bail!("could not allocate a temporary config file")
}

#[cfg(not(windows))]
fn replace_file(temporary_path: &Path, path: &Path) -> std::io::Result<()> {
    fs::rename(temporary_path, path)
}

#[cfg(windows)]
fn replace_file(temporary_path: &Path, path: &Path) -> std::io::Result<()> {
    let backup = path.with_file_name(format!(
        ".{}.sshs-backup",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("config")
    ));
    if path.exists() {
        fs::copy(path, &backup)?;
        fs::remove_file(path)?;
    }
    match fs::rename(temporary_path, path) {
        Ok(()) => {
            let _ = fs::remove_file(backup);
            Ok(())
        }
        Err(error) => {
            if backup.exists() {
                let _ = fs::rename(backup, path);
            }
            Err(error)
        }
    }
}

#[cfg(unix)]
fn set_private_directory_permissions(path: &Path, created: bool) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if created {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn set_private_directory_permissions(_path: &Path, _created: bool) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn set_private_file_permissions(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_private_file_permissions(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh_config::Parser;

    fn test_directory(name: &str) -> PathBuf {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "sshs-editor-{name}-{}-{sequence}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn keep_edits() -> HostEdits {
        HostEdits {
            hostname: FieldEdit::Keep,
            user: FieldEdit::Keep,
            port: FieldEdit::Keep,
            proxy_jump: FieldEdit::Keep,
            proxy_command: FieldEdit::Keep,
        }
    }

    #[test]
    fn append_host_creates_a_parseable_private_block() {
        let directory = test_directory("append");
        let path = directory.join("config");
        let host = NewHost {
            alias: "production api".to_string(),
            hostname: Some("api.example.com".to_string()),
            user: Some("deploy".to_string()),
            port: Some("2222".to_string()),
            proxy_jump: Some("gateway.example.com".to_string()),
            proxy_command: None,
        };

        append_host(&path, &host).unwrap();
        let contents = fs::read_to_string(&path).unwrap();
        let parsed = Parser::new().parse_file(&path).unwrap();

        assert!(contents.starts_with("Host \"production api\""));
        assert!(contents.contains("  ProxyJump gateway.example.com"));
        assert_eq!(parsed[0].get_patterns(), &["production api".to_string()]);
        assert_eq!(
            parsed[0].get(&crate::ssh_config::EntryType::ProxyJump),
            Some("gateway.example.com".to_string())
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn update_host_preserves_comments_unknown_directives_and_match_blocks() {
        let directory = test_directory("update");
        let path = directory.join("config");
        fs::write(
            &path,
            "# keep this\nHost target\n  HostName old.example.com\n  IdentityFile ~/.ssh/id_target\n  ProxyCommand nc %h %p\n# host comment\nMatch all\n  User global\n",
        )
        .unwrap();
        let parsed = Parser::new().parse_file(&path).unwrap();
        let origin = parsed[0].origins()[0].clone();
        let mut edits = keep_edits();
        edits.hostname = FieldEdit::Set("new.example.com".to_string());
        edits.user = FieldEdit::Set("deploy".to_string());
        edits.proxy_jump = FieldEdit::Set("bastion".to_string());
        edits.proxy_command = FieldEdit::Remove;

        update_host(&origin, &edits).unwrap();
        let contents = fs::read_to_string(&path).unwrap();

        assert!(contents.contains("# keep this"));
        assert!(contents.contains("  HostName new.example.com"));
        assert!(contents.contains("  IdentityFile ~/.ssh/id_target"));
        assert!(contents.contains("# host comment"));
        assert!(contents.contains("  User deploy"));
        assert!(contents.contains("  ProxyJump bastion"));
        assert!(!contents.contains("ProxyCommand"));
        assert!(contents.contains("Match all\n  User global"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn append_rejects_conflicting_proxy_options_without_creating_a_file() {
        let directory = test_directory("proxy-conflict");
        let path = directory.join("config");
        let host = NewHost {
            alias: "target".to_string(),
            hostname: None,
            user: None,
            port: None,
            proxy_jump: Some("bastion".to_string()),
            proxy_command: Some("connect-proxy %h %p".to_string()),
        };

        let error = append_host(&path, &host).unwrap_err().to_string();

        assert!(error.contains("mutually exclusive"));
        assert!(!path.exists());
        fs::remove_dir_all(directory).unwrap();
    }
}
