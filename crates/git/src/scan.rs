//! The commit and push scanner: file names that must never be committed and
//! text that looks like a secret.
//!
//! Findings name the file, the line and the rule, never the matched text, so
//! a secret is not copied into the UI, logs or error messages.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

/// Files larger than this are not read for secrets; the finding says so.
pub const MAX_SCAN_BYTES: usize = 5 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub path: String,
    /// 1-based line, when the finding is about the content.
    pub line: Option<u32>,
    pub rule: String,
    pub message: String,
    /// Blocking findings stop the commit or push. The others are shown and
    /// need the person's confirmation.
    pub blocking: bool,
}

struct PathRule {
    name: &'static str,
    matches: fn(&str) -> bool,
    message: &'static str,
}

const PATH_RULES: &[PathRule] = &[
    PathRule {
        name: "credential-vault",
        matches: |f| f == "credentials.vault.json" || f == ".git-credentials",
        message: "a credential store must never be committed",
    },
    PathRule {
        name: "env-file",
        matches: |f| {
            (f == ".env" || f.starts_with(".env."))
                && !f.ends_with(".example")
                && !f.ends_with(".sample")
                && !f.ends_with(".template")
        },
        message: "environment files usually hold secrets; commit a .env.example instead",
    },
    PathRule {
        name: "private-key-file",
        matches: |f| {
            matches!(f, "id_rsa" | "id_dsa" | "id_ecdsa" | "id_ed25519")
                || [".key", ".p12", ".pfx", ".jks", ".keystore", ".kdbx"]
                    .iter()
                    .any(|ext| f.ends_with(ext))
        },
        message: "private keys and key stores must never be committed",
    },
    PathRule {
        name: "project-database",
        matches: |f| {
            f == "metadata.sqlite"
                || f.starts_with("metadata.sqlite-")
                || f.starts_with("metadata.sqlite.")
        },
        message: "the project database holds this computer's history and approvals; it must not \
                  be shared (it is in the default .gitignore)",
    },
    PathRule {
        name: "password-file",
        matches: |f| matches!(f, ".netrc" | "_netrc" | ".pgpass" | ".my.cnf"),
        message: "this file stores passwords for other tools",
    },
];

struct ContentRule {
    name: &'static str,
    regex: &'static LazyLock<Regex>,
    message: &'static str,
    blocking: bool,
}

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| {
            #[allow(clippy::unwrap_used)]
            Regex::new($pattern).unwrap()
        });
    };
}

re!(
    PRIVATE_KEY,
    r"-----BEGIN (?:[A-Z]+ )?PRIVATE KEY(?: BLOCK)?-----"
);
re!(AWS_KEY, r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b");
re!(
    GITHUB_TOKEN,
    r"\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{60,})\b"
);
re!(SLACK_TOKEN, r"\bxox[abposr]-[A-Za-z0-9-]{10,}");
re!(GOOGLE_KEY, r"\bAIza[0-9A-Za-z_\-]{35}\b");
re!(STRIPE_KEY, r"\b[sr]k_live_[0-9A-Za-z]{20,}\b");
re!(
    URL_PASSWORD,
    r"\b[a-zA-Z][a-zA-Z0-9+.\-]*://[^/\s:@]+:[^/\s@]+@[^\s/]+"
);
re!(
    ASSIGNED_SECRET,
    r#"(?i)\b(?:password|passwd|pwd|secret|api[_-]?key|access[_-]?token|auth[_-]?token)\b["']?\s*[:=]\s*["'][^"'\s]{6,}["']"#
);

static CONTENT_RULES: &[ContentRule] = &[
    ContentRule {
        name: "private-key",
        regex: &PRIVATE_KEY,
        message: "a private key",
        blocking: true,
    },
    ContentRule {
        name: "aws-access-key",
        regex: &AWS_KEY,
        message: "an AWS access key id",
        blocking: true,
    },
    ContentRule {
        name: "github-token",
        regex: &GITHUB_TOKEN,
        message: "a GitHub token",
        blocking: true,
    },
    ContentRule {
        name: "slack-token",
        regex: &SLACK_TOKEN,
        message: "a Slack token",
        blocking: true,
    },
    ContentRule {
        name: "google-api-key",
        regex: &GOOGLE_KEY,
        message: "a Google API key",
        blocking: true,
    },
    ContentRule {
        name: "stripe-key",
        regex: &STRIPE_KEY,
        message: "a live Stripe key",
        blocking: true,
    },
    ContentRule {
        name: "url-with-password",
        regex: &URL_PASSWORD,
        message: "a URL with a user name and password in it",
        blocking: false,
    },
    ContentRule {
        name: "assigned-secret",
        regex: &ASSIGNED_SECRET,
        message: "a value assigned to a password, secret, key or token",
        blocking: false,
    },
];

/// Whether the bytes look like a binary file (a NUL in the first 8 KiB).
pub fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|b| *b == 0)
}

/// UTF-16 text with a byte-order mark (as Windows tools often write it),
/// which [`is_binary`] would take for binary because of its NUL bytes.
fn utf16_text(bytes: &[u8]) -> Option<String> {
    let le = match bytes {
        [0xFF, 0xFE, ..] => true,
        [0xFE, 0xFF, ..] => false,
        _ => return None,
    };
    let units = bytes[2..].chunks_exact(2).map(|c| {
        if le {
            u16::from_le_bytes([c[0], c[1]])
        } else {
            u16::from_be_bytes([c[0], c[1]])
        }
    });
    Some(
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect(),
    )
}

/// Check one file: its name, then (for text files) its content.
pub fn scan_file(path: &str, content: Option<&[u8]>) -> Vec<Finding> {
    let mut out = Vec::new();
    // Names are compared in lower case: `.ENV` and `ID_RSA` are the same
    // files on Windows and macOS.
    let file = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    for r in PATH_RULES {
        if (r.matches)(&file) {
            out.push(Finding {
                path: path.to_string(),
                line: None,
                rule: r.name.to_string(),
                message: r.message.to_string(),
                blocking: true,
            });
        }
    }
    let Some(bytes) = content else {
        return out;
    };
    if bytes.len() > MAX_SCAN_BYTES {
        out.push(Finding {
            path: path.to_string(),
            line: None,
            rule: "not-scanned".into(),
            message: "too large to scan for secrets; check it yourself".into(),
            blocking: false,
        });
        return out;
    }
    let text = match utf16_text(bytes) {
        Some(text) => std::borrow::Cow::Owned(text),
        None if is_binary(bytes) => return out,
        None => String::from_utf8_lossy(bytes),
    };
    for (n, line) in text.lines().enumerate() {
        for r in CONTENT_RULES {
            if r.regex.is_match(line) {
                out.push(Finding {
                    path: path.to_string(),
                    line: u32::try_from(n + 1).ok(),
                    rule: r.name.to_string(),
                    message: format!("looks like {}", r.message),
                    blocking: r.blocking,
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(path: &str, text: &str) -> Vec<(String, Option<u32>, bool)> {
        scan_file(path, Some(text.as_bytes()))
            .into_iter()
            .map(|f| (f.rule, f.line, f.blocking))
            .collect()
    }

    #[test]
    fn prohibited_files_are_blocked_by_name() {
        for p in [
            ".env",
            "config/.env.production",
            "keys/id_rsa",
            "certs/server.key",
            "store.p12",
            ".pgpass",
            "credentials.vault.json",
        ] {
            let f = scan_file(p, None);
            assert!(f.iter().any(|x| x.blocking), "{p} not blocked");
        }
        for p in [
            ".env.example",
            "id_rsa.pub",
            "models/sales.json",
            "notes.md",
        ] {
            assert!(scan_file(p, None).is_empty(), "{p} flagged");
        }
    }

    #[test]
    fn secrets_are_found_by_line_without_echoing_them() {
        let token = format!("ghp_{}", "a".repeat(36));
        let text = format!(
            "first\nkey = \"{token}\"\nAKIAABCDEFGHIJKLMNOP\npostgres://bob:hunter22@db:5432/x\npassword: \"correct horse\"\n-----BEGIN OPENSSH PRIVATE KEY-----\n"
        );
        let found = rules("settings.yaml", &text);
        assert!(found.contains(&("github-token".into(), Some(2), true)));
        assert!(found.contains(&("aws-access-key".into(), Some(3), true)));
        assert!(found.contains(&("url-with-password".into(), Some(4), false)));
        assert!(found.contains(&("private-key".into(), Some(6), true)));
        let all = scan_file("settings.yaml", Some(text.as_bytes()));
        for f in &all {
            assert!(!f.message.contains(&token) && !f.message.contains("hunter22"));
        }
        // "password: \"correct horse\"" has a space, so it is not taken as a value.
        assert!(!found.iter().any(|f| f.1 == Some(5)));
        assert!(rules("a.py", "api_key = 'abcdef123456'").contains(&(
            "assigned-secret".into(),
            Some(1),
            false
        )));
    }

    #[test]
    fn binary_files_are_not_read_and_huge_files_are_reported() {
        let mut bin = b"AKIAABCDEFGHIJKLMNOP".to_vec();
        bin.push(0);
        assert!(scan_file("blob.bin", Some(&bin)).is_empty());
        let big = vec![b'a'; MAX_SCAN_BYTES + 1];
        let f = scan_file("big.csv", Some(&big));
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].rule, "not-scanned");
        assert!(!f[0].blocking);
    }
}
