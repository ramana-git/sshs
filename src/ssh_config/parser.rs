use glob::glob;
use std::collections::HashSet;
use std::fs::File;
use std::io::BufRead;
use std::io::BufReader;
use std::path::Path;
use std::path::PathBuf;
use std::str::FromStr;

use super::host::Entry;
use super::parser_error::InvalidIncludeError;
use super::parser_error::InvalidIncludeErrorDetails;
use super::parser_error::ParseError;
use super::parser_error::UnknownEntryError;
use super::{EntryType, Host};

#[derive(Debug)]
pub struct Parser {
    ignore_unknown_entries: bool,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    #[must_use]
    pub fn new() -> Parser {
        Parser {
            ignore_unknown_entries: true,
        }
    }

    /// # Errors
    ///
    /// Will return `Err` if the SSH configuration cannot be parsed.
    pub fn parse_file<P>(&self, path: P) -> Result<Vec<Host>, ParseError>
    where
        P: AsRef<Path>,
    {
        let path = std::fs::canonicalize(path)?;
        let mut included_paths = HashSet::from([path.clone()]);
        let mut reader = BufReader::new(File::open(&path)?);
        self.parse_with_includes(&mut reader, &mut included_paths, Some(&path))
    }

    /// # Errors
    ///
    /// Will return `Err` if the SSH configuration cannot be parsed.
    pub fn parse(&self, reader: &mut impl BufRead) -> Result<Vec<Host>, ParseError> {
        self.parse_with_includes(reader, &mut HashSet::new(), None)
    }

    fn parse_with_includes(
        &self,
        reader: &mut impl BufRead,
        included_paths: &mut HashSet<PathBuf>,
        source_path: Option<&Path>,
    ) -> Result<Vec<Host>, ParseError> {
        let (global_host, mut hosts) = self.parse_raw(reader, included_paths, source_path)?;

        if !global_host.is_empty() {
            for host in &mut hosts {
                host.extend_if_not_contained(&global_host);
            }
        }

        Ok(hosts)
    }

    fn parse_raw(
        &self,
        reader: &mut impl BufRead,
        included_paths: &mut HashSet<PathBuf>,
        source_path: Option<&Path>,
    ) -> Result<(Host, Vec<Host>), ParseError> {
        let mut parent_host = Host::new(Vec::new());
        let mut hosts = Vec::new();

        let mut line = String::new();
        let mut line_number = 0;
        while reader.read_line(&mut line)? > 0 {
            line_number += 1;
            // We separate parts that contain comments with #
            line = line.split('#').next().unwrap().trim().to_string();
            if line.is_empty() {
                continue;
            }

            let parsed_line = std::mem::take(&mut line);
            let entry = parse_line(&parsed_line)?;

            match entry.0 {
                EntryType::Unknown(_) => {
                    if !self.ignore_unknown_entries {
                        return Err(UnknownEntryError {
                            line: parsed_line,
                            entry: entry.0.to_string(),
                        }
                        .into());
                    }
                }
                EntryType::Host => {
                    let patterns = parse_patterns(&entry.1);
                    hosts.push(match source_path {
                        Some(path) => Host::with_origin(patterns, path, line_number, parsed_line),
                        None => Host::new(patterns),
                    });

                    continue;
                }
                EntryType::Include => {
                    let mut include_path = shellexpand::tilde(&entry.1).to_string();

                    if !Path::new(&include_path).is_absolute() {
                        let ssh_config_directory = shellexpand::tilde("~/.ssh").to_string();
                        include_path = format!("{ssh_config_directory}/{include_path}");
                    }

                    let paths = match glob(&include_path) {
                        Ok(paths) => paths,
                        Err(e) => {
                            return Err(InvalidIncludeError {
                                line: parsed_line,
                                details: InvalidIncludeErrorDetails::Pattern(e),
                            }
                            .into());
                        }
                    };

                    for path in paths {
                        let path = match path {
                            Ok(path) => path,
                            Err(e) => {
                                return Err(InvalidIncludeError {
                                    line: parsed_line.clone(),
                                    details: InvalidIncludeErrorDetails::Glob(e),
                                }
                                .into());
                            }
                        };

                        let path = std::fs::canonicalize(path)?;
                        if !included_paths.insert(path.clone()) {
                            return Err(ParseError::IncludeCycle(path));
                        }

                        let mut file = BufReader::new(File::open(&path)?);
                        let included_result =
                            self.parse_raw(&mut file, included_paths, Some(&path));
                        included_paths.remove(&path);
                        let (included_parent_host, included_hosts) = included_result?;

                        if hosts.is_empty() {
                            parent_host.extend_entries(&included_parent_host);
                        } else {
                            hosts
                                .last_mut()
                                .unwrap()
                                .extend_entries(&included_parent_host);
                        }

                        hosts.extend(included_hosts);
                    }

                    continue;
                }
                _ => {}
            }

            if hosts.is_empty() {
                parent_host.update(entry);
            } else {
                hosts.last_mut().unwrap().update(entry);
            }
        }

        Ok((parent_host, hosts))
    }
}

fn parse_line(line: &str) -> Result<Entry, ParseError> {
    let (mut key, mut value) = line
        .trim()
        .split_once([' ', '\t', '='])
        .map(|(k, v)| (k.trim_end(), v.trim_start()))
        .ok_or(ParseError::UnparseableLine(line.to_string()))?;

    // Format can be key=value with whitespaces around the equal sign, strip the equal sign and whitespaces
    if key.ends_with('=') {
        key = key.trim_end_matches('=').trim_end();
    }
    if value.starts_with('=') {
        value = value.trim_start_matches('=').trim_start();
    }

    let entry_type = EntryType::from_str(key).unwrap_or(EntryType::Unknown(key.to_string()));

    // A value fully wrapped in double quotes (e.g. to preserve spaces) should
    // have the quotes stripped, matching ssh_config's own behavior. Host
    // patterns are excluded: they can list multiple quoted patterns and are
    // unquoted individually by `parse_patterns`.
    if entry_type != EntryType::Host
        && value.len() >= 2
        && value.starts_with('"')
        && value.ends_with('"')
    {
        value = &value[1..value.len() - 1];
    }

    Ok((entry_type, value.to_string()))
}

fn parse_patterns(entry_value: &str) -> Vec<String> {
    let mut patterns = Vec::new();

    let mut pattern = String::new();
    let mut in_double_quotes = false;

    for c in entry_value.chars() {
        if c == '"' {
            if in_double_quotes {
                patterns.push(pattern.trim().to_string());
                pattern.clear();

                in_double_quotes = false;
            } else {
                in_double_quotes = true;
            }
        } else if c.is_whitespace() {
            if in_double_quotes {
                pattern.push(c);
            } else if !pattern.is_empty() {
                patterns.push(pattern.trim().to_string());
                pattern.clear();
            }
        } else {
            pattern.push(c);
        }
    }

    if !pattern.is_empty() {
        patterns.push(pattern.trim().to_string());
    }

    patterns
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::testdata;

    #[test]
    fn test_basic_host_parsing() {
        let parser = Parser::new();
        let result = parser.parse_file(testdata("basic.conf")).unwrap();

        assert_eq!(result.len(), 1);
        let patterns = result[0].get_patterns();
        assert!(patterns.contains(&"example".to_string()));
        assert_eq!(result[0].get(&EntryType::User).unwrap(), "testuser");
        assert_eq!(result[0].get(&EntryType::Port).unwrap(), "22");
    }

    #[test]
    fn test_global_settings_applied_to_all_hosts() {
        let parser = Parser::new();
        let result = parser.parse_file(testdata("global_settings.conf")).unwrap();

        assert_eq!(result.len(), 2);
        for host in result {
            assert_eq!(host.get(&EntryType::User).unwrap(), "globaluser");
        }
    }

    #[test]
    fn test_include_file_parsing() {
        let included_path = testdata("include/included.conf");
        let config = format!(
            "Include {}\nHost main\n  Port 22\n",
            included_path.display()
        );

        let mut reader = std::io::BufReader::new(config.as_bytes());
        let parser = Parser::new();
        let result = parser.parse(&mut reader).unwrap();

        assert_eq!(result.len(), 2);
        let all_patterns: Vec<String> = result
            .iter()
            .flat_map(Host::get_patterns)
            .cloned()
            .collect();
        assert!(all_patterns.contains(&"included".to_string()));
        assert!(all_patterns.contains(&"main".to_string()));
        let included = result
            .iter()
            .find(|host| host.get_patterns() == &["included".to_string()])
            .unwrap();
        assert_eq!(included.origins().len(), 1);
        assert_eq!(
            included.origins()[0].path(),
            std::fs::canonicalize(included_path).unwrap()
        );
        assert_eq!(included.origins()[0].line(), 1);
    }

    #[test]
    fn test_unknown_entry_error_when_not_ignored() {
        let mut parser = Parser::new();
        parser.ignore_unknown_entries = false;

        let result = parser.parse_file(testdata("unknown_entry.conf"));
        assert!(result.is_err());
        assert!(matches!(result.unwrap_err(), ParseError::UnknownEntry(_)));
    }

    #[test]
    fn test_unknown_entry_ignored_when_flag_set() {
        let parser = Parser::new();
        let result = parser.parse_file(testdata("unknown_entry.conf"));

        assert!(result.is_ok());
        assert_eq!(result.unwrap().len(), 1);
    }

    #[test]
    fn test_comment_lines_ignored() {
        let parser = Parser::new();
        let result = parser.parse_file(testdata("comments.conf")).unwrap();

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].get(&EntryType::User).unwrap(), "testuser");
    }

    #[test]
    fn test_unparseable_line_error() {
        let parser = Parser::new();
        let result = parser.parse_file(testdata("unparseable.conf"));

        assert!(matches!(
            result.unwrap_err(),
            ParseError::UnparseableLine(_)
        ));
    }

    #[test]
    fn test_parse_patterns_handles_quotes() {
        let patterns = parse_patterns(r#""host one" host2 "host three""#);
        assert_eq!(patterns, vec!["host one", "host2", "host three"]);
    }

    #[test]
    fn test_parse_file_from_path() {
        let parser = Parser::new();
        let result = parser.parse_file(testdata("basic.conf")).unwrap();

        assert_eq!(result.len(), 1);
        assert!(result[0].get_patterns().contains(&"example".to_string()));
    }

    #[test]
    fn test_identity_agent_with_quoted_path_with_spaces() {
        let parser = Parser::new();
        let result = parser
            .parse_file(testdata("identity_agent_with_spaces.conf"))
            .unwrap();

        assert_eq!(result.len(), 1);
        assert_eq!(
            result[0].get(&EntryType::IdentityAgent).unwrap(),
            "~/Library/My Agent Dir/agent.sock"
        );
    }

    #[test]
    fn test_host_with_spaces_in_name() {
        let parser = Parser::new();
        let result = parser.parse_file(testdata("spaces_in_name.conf")).unwrap();

        assert_eq!(result.len(), 1);
        let patterns = result[0].get_patterns();
        assert!(patterns.contains(&"my Lab".to_string()));
        assert_eq!(result[0].get(&EntryType::Hostname).unwrap(), "192.168.1.2");
        assert_eq!(result[0].get(&EntryType::User).unwrap(), "root");
        assert_eq!(result[0].get(&EntryType::Port).unwrap(), "22");
    }

    #[test]
    fn test_include_cycle_is_rejected() {
        let path =
            std::env::temp_dir().join(format!("sshs-include-cycle-{}.conf", std::process::id()));
        std::fs::write(&path, format!("Include \"{}\"\n", path.display()))
            .expect("failed to create cycle fixture");
        let canonical_path = std::fs::canonicalize(&path).expect("failed to canonicalize fixture");

        let result = Parser::new().parse_file(&path);
        std::fs::remove_file(&path).expect("failed to remove cycle fixture");

        assert!(
            matches!(result, Err(ParseError::IncludeCycle(ref cycle_path)) if cycle_path == &canonical_path),
            "expected include cycle error, got {result:?}"
        );
    }
}
