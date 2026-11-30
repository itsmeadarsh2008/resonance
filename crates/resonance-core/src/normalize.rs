//! Normalization rules engine (SPEC §6.4).
//!
//! Ordered, user- and instance-level rules evaluated at ingest and
//! re-runnable retroactively. Each rule matches one field against a regex
//! and either replaces the match or rewrites the field and appends the
//! captured text elsewhere (e.g. splitting `feat.` artists).

use regex::Regex;
use thiserror::Error;

/// Which field a rule reads (and usually rewrites).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleField {
    Artist,
    Track,
    Album,
}

/// What a rule does when its regex matches.
#[derive(Debug, Clone)]
pub enum RuleAction {
    /// Replace the regex match inside the field with `replacement`.
    ReplaceMatch { replacement: String },
    /// Set the field to `value`, expanding `$1`-style capture references.
    SetField { value: String },
}

/// One ordered normalization rule.
pub struct Rule {
    name: String,
    field: RuleField,
    matcher: Regex,
    action: RuleAction,
}

/// Errors compiling or applying a rule.
#[derive(Debug, Error)]
pub enum RuleError {
    #[error("invalid regex in rule '{0}': {1}")]
    BadRegex(String, String),
}

impl Rule {
    /// Compile a rule from a name, field, regex pattern and action.
    pub fn compile(
        name: impl Into<String>,
        field: RuleField,
        pattern: &str,
        action: RuleAction,
    ) -> Result<Self, RuleError> {
        let name = name.into();
        let matcher =
            Regex::new(pattern).map_err(|e| RuleError::BadRegex(name.clone(), e.to_string()))?;
        Ok(Self {
            name,
            field,
            matcher,
            action,
        })
    }

    /// SPEC §6.4 example: strip ` (Remastered 2011)`-style suffixes.
    pub fn strip_remaster() -> Result<Self, RuleError> {
        Self::compile(
            "strip-remaster",
            RuleField::Track,
            r"(?i)\s*[-(\[]\s*(\d{4}\s*)?(remaster(ed)?|mono|stereo)( \d{4})?[)\]]?$",
            RuleAction::ReplaceMatch {
                replacement: String::new(),
            },
        )
    }
}

/// Fields a rule can read and write.
#[derive(Debug, Clone, Default)]
pub struct NormalizableFields {
    pub artist: String,
    pub track: String,
    pub album: Option<String>,
    /// Side channel for captures moved out of a field (e.g. featured artists).
    pub extra: Vec<String>,
}

impl NormalizableFields {
    fn get(&self, field: RuleField) -> &str {
        match field {
            RuleField::Artist => &self.artist,
            RuleField::Track => &self.track,
            RuleField::Album => self.album.as_deref().unwrap_or(""),
        }
    }

    fn set(&mut self, field: RuleField, value: String) {
        match field {
            RuleField::Artist => self.artist = value,
            RuleField::Track => self.track = value,
            RuleField::Album => self.album = Some(value),
        }
    }
}

/// Apply ordered rules in place. Returns the names of rules that fired.
pub fn apply_rules(fields: &mut NormalizableFields, rules: &[Rule]) -> Vec<String> {
    let mut fired = Vec::new();
    for rule in rules {
        let current = fields.get(rule.field).to_string();
        let matched = rule.matcher.is_match(&current);
        if !matched {
            continue;
        }
        match &rule.action {
            RuleAction::ReplaceMatch { replacement } => {
                let updated = rule
                    .matcher
                    .replace(&current, replacement.as_str())
                    .to_string();
                fields.set(rule.field, updated);
                fired.push(rule.name.clone());
            }
            RuleAction::SetField { value } => {
                if let Some(caps) = rule.matcher.captures(&current) {
                    let mut expanded = value.clone();
                    for i in 1..caps.len() {
                        if let Some(m) = caps.get(i) {
                            expanded = expanded.replace(&format!("${i}"), m.as_str());
                        }
                    }
                    fields.extra.push(expanded.clone());
                    let updated = rule
                        .matcher
                        .replace(&current, expanded.as_str())
                        .to_string();
                    fields.set(rule.field, updated);
                    fired.push(rule.name.clone());
                }
            }
        }
    }
    fired
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_remaster_suffix() {
        let rule = Rule::strip_remaster().unwrap();
        let mut fields = NormalizableFields {
            artist: "Oasis".to_string(),
            track: "Wonderwall (Remastered 2011)".to_string(),
            album: None,
            extra: vec![],
        };
        let fired = apply_rules(&mut fields, &[rule]);
        assert_eq!(fired, vec!["strip-remaster"]);
        assert_eq!(fields.track, "Wonderwall");
    }

    #[test]
    fn non_matching_rule_does_not_fire() {
        let rule = Rule::strip_remaster().unwrap();
        let mut fields = NormalizableFields {
            artist: "Oasis".to_string(),
            track: "Wonderwall".to_string(),
            album: None,
            extra: vec![],
        };
        assert!(apply_rules(&mut fields, &[rule]).is_empty());
        assert_eq!(fields.track, "Wonderwall");
    }

    #[test]
    fn bad_regex_is_an_error() {
        assert!(Rule::compile(
            "x",
            RuleField::Track,
            "(",
            RuleAction::ReplaceMatch {
                replacement: String::new()
            }
        )
        .is_err());
    }
}
