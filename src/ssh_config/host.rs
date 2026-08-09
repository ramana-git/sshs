use regex::Regex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::EntryType;

pub(crate) type Entry = (EntryType, String);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HostOrigin {
    path: PathBuf,
    line: usize,
    declaration: String,
}

impl HostOrigin {
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn line(&self) -> usize {
        self.line
    }

    pub(crate) fn declaration(&self) -> &str {
        &self.declaration
    }
}

#[derive(Debug, Clone)]
pub struct Host {
    patterns: Vec<String>,
    entries: HashMap<EntryType, String>,
    origins: Vec<HostOrigin>,
}

impl Host {
    #[must_use]
    pub fn new(patterns: Vec<String>) -> Host {
        Host {
            patterns,
            entries: HashMap::new(),
            origins: Vec::new(),
        }
    }

    pub(crate) fn with_origin(
        patterns: Vec<String>,
        path: &Path,
        line: usize,
        declaration: String,
    ) -> Host {
        Host {
            patterns,
            entries: HashMap::new(),
            origins: vec![HostOrigin {
                path: path.to_path_buf(),
                line,
                declaration,
            }],
        }
    }

    pub fn update(&mut self, entry: Entry) {
        self.entries.insert(entry.0, entry.1);
    }

    pub(crate) fn extend_patterns(&mut self, host: &Host) {
        self.patterns.extend(host.patterns.clone());
        for origin in &host.origins {
            if !self.origins.contains(origin) {
                self.origins.push(origin.clone());
            }
        }
    }

    pub(crate) fn extend_entries(&mut self, host: &Host) {
        self.entries.extend(host.entries.clone());
    }

    pub(crate) fn extend_if_not_contained(&mut self, host: &Host) {
        for (key, value) in &host.entries {
            if !self.entries.contains_key(key) {
                self.entries.insert(key.clone(), value.clone());
            }
        }
    }

    /// Does `HostName` expand differently for each pattern?
    fn hostname_depends_on_pattern(&self) -> bool {
        self.entries
            .get(&EntryType::Hostname)
            .is_some_and(|hostname| hostname.contains("%h") || hostname.contains("%n"))
    }

    #[allow(clippy::must_use_candidate)]
    pub fn get_patterns(&self) -> &Vec<String> {
        &self.patterns
    }

    #[allow(clippy::must_use_candidate)]
    pub fn origins(&self) -> &[HostOrigin] {
        &self.origins
    }

    /// # Panics
    ///
    /// Will panic if the regex cannot be compiled.
    #[allow(clippy::must_use_candidate)]
    pub fn matching_pattern_regexes(&self) -> Vec<(Regex, bool)> {
        let is_pattern_block = self.patterns.iter().any(|pattern| {
            pattern.starts_with('!') || pattern.contains('*') || pattern.contains('?')
        });
        if !is_pattern_block {
            return Vec::new();
        }

        self.patterns
            .iter()
            .map(|pattern| {
                let (is_negated, pattern) = match pattern.strip_prefix('!') {
                    Some(pattern) => (true, pattern),
                    None => (false, pattern.as_str()),
                };
                let pattern = regex::escape(pattern)
                    .replace(r"\*", ".*")
                    .replace(r"\?", ".");
                let pattern = format!("^{pattern}$");
                let regex =
                    Regex::new(&pattern).expect("escaped SSH pattern should be valid regex");
                (regex, is_negated)
            })
            .collect()
    }

    fn matches_pattern(&self, host: &str) -> bool {
        let mut matched_positive = false;

        for (regex, is_negated) in self.matching_pattern_regexes() {
            if !regex.is_match(host) {
                continue;
            }
            if is_negated {
                return false;
            }
            matched_positive = true;
        }

        matched_positive
    }

    #[allow(clippy::must_use_candidate)]
    pub fn get(&self, entry: &EntryType) -> Option<String> {
        self.entries.get(entry).cloned()
    }

    #[allow(clippy::must_use_candidate)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[allow(clippy::module_name_repetitions)]
pub trait HostVecExt {
    /// Apply the name entry to the hostname entry if the hostname entry is empty.
    #[must_use]
    fn apply_name_to_empty_hostname(&self) -> Self;

    /// Merges the hosts with the same entries into one host.
    #[must_use]
    fn merge_same_hosts(&self) -> Self;

    /// Spreads literal aliases into individual hosts while preserving grouped
    /// wildcard/negated patterns as a single matching rule.
    #[must_use]
    fn spread(&self) -> Self;

    /// Apply patterns entries to non-pattern hosts and remove the pattern hosts.
    #[must_use]
    fn apply_patterns(&self) -> Self;
}

impl HostVecExt for Vec<Host> {
    fn apply_name_to_empty_hostname(&self) -> Self {
        let mut hosts = self.clone();

        for host in &mut hosts {
            if host.get(&EntryType::Hostname).is_none()
                && let Some(name) = host.patterns.first().cloned()
            {
                host.update((EntryType::Hostname, name));
            }
        }

        hosts
    }

    fn merge_same_hosts(&self) -> Self {
        let mut hosts = self.clone();

        for i in (0..hosts.len()).rev() {
            let (left, right) = hosts.split_at_mut(i); // Split into left and right parts

            let current_host = &right[0];

            for j in (0..i).rev() {
                let target_host = &mut left[j];

                if current_host.entries != target_host.entries {
                    continue;
                }

                if current_host.hostname_depends_on_pattern() {
                    continue;
                }

                target_host.extend_patterns(current_host);
                target_host.extend_entries(current_host);
                hosts.remove(i);
                break;
            }
        }

        hosts
    }

    fn spread(&self) -> Vec<Host> {
        let mut hosts = Vec::new();

        for host in self {
            let patterns = host.get_patterns();
            if patterns.is_empty() {
                hosts.push(host.clone());
                continue;
            }
            if !host.matching_pattern_regexes().is_empty() {
                hosts.push(host.clone());
                continue;
            }

            for pattern in patterns {
                let mut new_host = host.clone();
                new_host.patterns = vec![pattern.clone()];
                hosts.push(new_host);
            }
        }

        hosts
    }

    /// Apply patterns entries to non-pattern hosts and remove the pattern hosts.
    ///
    /// You might want to call [`HostVecExt::merge_same_hosts`] after this.
    fn apply_patterns(&self) -> Self {
        let mut hosts = self.spread();
        let mut pattern_indexes = Vec::new();

        for i in 0..hosts.len() {
            if hosts[i].matching_pattern_regexes().is_empty() {
                continue;
            }

            pattern_indexes.push(i);

            for j in 0..hosts.len() {
                if i == j {
                    continue;
                }

                if !hosts[j].matching_pattern_regexes().is_empty() {
                    continue;
                }

                if hosts[i].matches_pattern(&hosts[j].patterns[0]) {
                    let host = hosts[i].clone();
                    hosts[j].extend_if_not_contained(&host);
                }
            }
        }

        for i in pattern_indexes.into_iter().rev() {
            hosts.remove(i);
        }

        hosts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_apply_name_to_empty_hostname_skips_host_with_no_patterns() {
        let hosts = vec![Host::new(vec![])];

        let hosts = hosts.apply_name_to_empty_hostname();

        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].get(&EntryType::Hostname), None);
    }

    #[test]
    fn test_apply_patterns() {
        let mut hosts = Vec::new();

        let mut host = Host::new(vec!["*".to_string()]);
        host.update((EntryType::Hostname, "example.com".to_string()));
        hosts.push(host);

        let mut host = Host::new(vec!["*".to_string(), "!example.com".to_string()]);
        host.update((EntryType::User, "hello".to_string()));
        hosts.push(host);

        let mut host = Host::new(vec!["example.com".to_string()]);
        host.update((EntryType::Port, "22".to_string()));
        hosts.push(host);

        let mut host = Host::new(vec!["hello.com".to_string()]);
        host.update((EntryType::Port, "22".to_string()));
        hosts.push(host);

        let hosts = hosts.apply_patterns();

        assert_eq!(hosts.len(), 2);

        assert_eq!(hosts[0].patterns.len(), 1);
        assert_eq!(hosts[0].patterns[0], "example.com");
        assert_eq!(hosts[0].entries.len(), 2);
        assert_eq!(hosts[0].entries[&EntryType::Hostname], "example.com");
        assert_eq!(hosts[0].entries[&EntryType::Port], "22");

        assert_eq!(hosts[1].patterns.len(), 1);
        assert_eq!(hosts[1].patterns[0], "hello.com");
        assert_eq!(hosts[1].entries.len(), 3);
        assert_eq!(hosts[1].entries[&EntryType::Hostname], "example.com");
        assert_eq!(hosts[1].entries[&EntryType::User], "hello");
        assert_eq!(hosts[1].entries[&EntryType::Port], "22");
    }

    #[test]
    fn test_combined_positive_and_negative_patterns_stay_grouped() {
        let mut hosts = Vec::new();

        let mut rule = Host::new(vec![
            "*.example.com".to_string(),
            "!blocked.example.com".to_string(),
        ]);
        rule.update((EntryType::User, "matched".to_string()));
        hosts.push(rule);

        for name in ["good.example.com", "blocked.example.com", "other.net"] {
            hosts.push(Host::new(vec![name.to_string()]));
        }

        let hosts = hosts.apply_patterns();

        assert_eq!(hosts[0].get(&EntryType::User).as_deref(), Some("matched"));
        assert_eq!(hosts[1].get(&EntryType::User), None);
        assert_eq!(hosts[2].get(&EntryType::User), None);
    }

    #[test]
    fn test_pattern_regex_escapes_regex_metacharacters() {
        let host = Host::new(vec!["server[1]*".to_string()]);

        assert!(host.matches_pattern("server[1].example"));
        assert!(!host.matches_pattern("server11.example"));
    }

    #[test]
    fn test_spread() {
        let mut hosts = Vec::new();

        let mut host = Host::new(vec!["example.com".to_string()]);
        host.update((EntryType::Port, "22".to_string()));
        hosts.push(host);

        let mut host = Host::new(vec!["hello.com".to_string(), "world.com".to_string()]);
        host.update((EntryType::Port, "22".to_string()));
        hosts.push(host);

        let hosts = hosts.spread();

        assert_eq!(hosts.len(), 3);

        assert_eq!(hosts[0].patterns.len(), 1);
        assert_eq!(hosts[0].patterns[0], "example.com");
        assert_eq!(hosts[0].entries.len(), 1);
        assert_eq!(hosts[0].entries[&EntryType::Port], "22");

        assert_eq!(hosts[1].patterns.len(), 1);
        assert_eq!(hosts[1].patterns[0], "hello.com");
        assert_eq!(hosts[1].entries.len(), 1);
        assert_eq!(hosts[1].entries[&EntryType::Port], "22");

        assert_eq!(hosts[2].patterns.len(), 1);
        assert_eq!(hosts[2].patterns[0], "world.com");
        assert_eq!(hosts[2].entries.len(), 1);
        assert_eq!(hosts[2].entries[&EntryType::Port], "22");
    }

    #[test]
    fn test_merge_same_hosts() {
        let mut hosts = Vec::new();

        let mut host = Host::new(vec!["same1.com".to_string()]);
        host.update((EntryType::Port, "22".to_string()));
        hosts.push(host);

        let mut host = Host::new(vec!["same2.com".to_string()]);
        host.update((EntryType::Port, "22".to_string()));
        hosts.push(host);

        let mut host = Host::new(vec!["hostentry1".to_string()]);
        host.update((EntryType::Hostname, "%h.com".to_string()));
        hosts.push(host);

        let mut host = Host::new(vec!["hostentry2".to_string()]);
        host.update((EntryType::Hostname, "%h.com".to_string()));
        hosts.push(host);

        let hosts = hosts.merge_same_hosts();

        assert_eq!(hosts.len(), 3);

        assert_eq!(hosts[0].patterns.len(), 2);
        assert_eq!(hosts[0].patterns[0], "same1.com");
        assert_eq!(hosts[0].entries.len(), 1);
        assert_eq!(hosts[0].entries[&EntryType::Port], "22");

        assert_eq!(hosts[1].patterns.len(), 1);
        assert_eq!(hosts[1].patterns[0], "hostentry1");
        assert_eq!(hosts[1].entries.len(), 1);
        assert_eq!(hosts[1].entries[&EntryType::Hostname], "%h.com");

        assert_eq!(hosts[2].patterns.len(), 1);
        assert_eq!(hosts[2].patterns[0], "hostentry2");
        assert_eq!(hosts[2].entries.len(), 1);
        assert_eq!(hosts[2].entries[&EntryType::Hostname], "%h.com");
    }

    #[test]
    fn test_merge_same_hosts_with_literal_hostname_and_control_path() {
        let mut hosts = Vec::new();

        let mut host = Host::new(vec!["example.com".to_string()]);
        host.update((EntryType::Hostname, "example.com".to_string()));
        host.update((EntryType::User, "user".to_string()));
        host.update((
            EntryType::ControlPath,
            "~/.ssh/control/%r@%h:%p".to_string(),
        ));
        hosts.push(host);

        let mut host = Host::new(vec!["example".to_string()]);
        host.update((EntryType::Hostname, "example.com".to_string()));
        host.update((EntryType::User, "user".to_string()));
        host.update((
            EntryType::ControlPath,
            "~/.ssh/control/%r@%h:%p".to_string(),
        ));
        hosts.push(host);

        let hosts = hosts.merge_same_hosts();

        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].patterns.len(), 2);
        assert_eq!(hosts[0].patterns[0], "example.com");
        assert_eq!(hosts[0].patterns[1], "example");
        assert_eq!(hosts[0].entries.len(), 3);
        assert_eq!(hosts[0].entries[&EntryType::Hostname], "example.com");
        assert_eq!(hosts[0].entries[&EntryType::User], "user");
        assert_eq!(
            hosts[0].entries[&EntryType::ControlPath],
            "~/.ssh/control/%r@%h:%p"
        );
    }

    #[test]
    fn test_merge_same_hosts_with_h_in_hostname_still_blocks() {
        let mut hosts = Vec::new();

        let mut host = Host::new(vec!["s1".to_string()]);
        host.update((EntryType::Hostname, "%h.example.com".to_string()));
        hosts.push(host);

        let mut host = Host::new(vec!["s2".to_string()]);
        host.update((EntryType::Hostname, "%h.example.com".to_string()));
        hosts.push(host);

        let hosts = hosts.merge_same_hosts();

        assert_eq!(hosts.len(), 2);
    }

    #[test]
    fn test_merge_same_hosts_with_n_in_hostname_still_blocks() {
        let mut hosts = Vec::new();

        let mut host = Host::new(vec!["s1".to_string()]);
        host.update((EntryType::Hostname, "%n.example.com".to_string()));
        hosts.push(host);

        let mut host = Host::new(vec!["s2".to_string()]);
        host.update((EntryType::Hostname, "%n.example.com".to_string()));
        hosts.push(host);

        let hosts = hosts.merge_same_hosts();

        assert_eq!(hosts.len(), 2);
    }
}
