//! Fails when a file in the repository contains something shaped like a real
//! bunny.net API key.
//!
//! A live account key was once pasted into redaction tests as an "example"
//! and shipped to GitHub and crates.io. GitHub's secret scanning does not know
//! bunny.net keys, so this test is the check that catches them.
//!
//! Need a key in a test or in the docs? Use one of [`FAKE_KEYS`]. Never add a
//! key to that list that bunny.net issued, even a deleted one.

use std::path::{Path, PathBuf};
use std::process::Command;

use regex::bytes::Regex;

/// Invented keys that tests may contain.
const FAKE_KEYS: &[&str] = &[
    "11111111-2222-4333-8444-55555555555566666666-7777-4888-9999-000000000000",
    "bnyscpd_aB3-dE6_gH9jK2mN5pQ8rS1tU4vW7xY0zA3bC6dE9fG2h",
];

/// Matches an account key (two concatenated UUIDs) or a scoped key. Scoped keys
/// have 45 characters after the prefix today; the lower limit leaves room for a
/// format change and still skips placeholders such as `bnyscpd_created`.
fn key_pattern() -> Regex {
    let uuid = "[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}";
    Regex::new(&format!("(?i:{uuid}{uuid})|bnyscpd_[A-Za-z0-9_-]{{30,}}")).unwrap()
}

/// Line numbers of all keys in `content` that are not in [`FAKE_KEYS`].
fn lines_with_keys(pattern: &Regex, content: &[u8]) -> Vec<usize> {
    pattern
        .find_iter(content)
        .filter(|m| !FAKE_KEYS.iter().any(|fake| fake.as_bytes() == m.as_bytes()))
        .map(|m| 1 + content[..m.start()].iter().filter(|b| **b == b'\n').count())
        .collect()
}

/// Tracked files plus new ones that are not ignored, so a key is found before
/// it is staged.
fn repository_files(root: &Path) -> Vec<PathBuf> {
    let output = Command::new("git")
        .args(["ls-files", "-z", "--cached", "--others"])
        .arg("--exclude-standard")
        .current_dir(root)
        .output()
        .expect("git must be installed to scan the repository for keys");
    assert!(
        output.status.success(),
        "git ls-files failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("file names in the repository are UTF-8")
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(PathBuf::from)
        .collect()
}

#[test]
fn repository_contains_no_real_bunny_keys() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join(".git").exists() {
        // The crate was unpacked from crates.io: there is no repository to scan.
        return;
    }

    let pattern = key_pattern();
    let mut scanned = 0;
    let mut found = Vec::new();
    for file in repository_files(&root) {
        let path = root.join(&file);
        // Skips files deleted but not yet staged, and links to directories.
        if !path.is_file() {
            continue;
        }
        let content =
            std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", file.display()));
        scanned += 1;
        for line in lines_with_keys(&pattern, &content) {
            found.push(format!("{}:{line}", file.display()));
        }
    }

    assert!(scanned > 100, "only {scanned} files scanned");
    // Name only the place: test output ends up in public CI logs.
    assert!(
        found.is_empty(),
        "possible bunny.net API key in:\n  {}\n\
         Use a key from FAKE_KEYS in {} instead. If the key is real and was \
         ever pushed, reset it in the bunny.net dashboard.",
        found.join("\n  "),
        file!()
    );
}

// The keys below are put together at run time, so that this file passes its
// own scan.

#[test]
fn finds_account_key_in_either_case() {
    let key = "0a1b2c3d-0a1b-4c3d-8e4f-0a1b2c3d4e5f".repeat(2);
    let pattern = key_pattern();
    for key in [key.clone(), key.to_uppercase()] {
        let content = format!("first line\nlet key = \"{key}\";\n");
        assert_eq!(lines_with_keys(&pattern, content.as_bytes()), [2]);
    }
}

#[test]
fn finds_scoped_key_inside_binary_data() {
    let mut content = vec![0xff, 0x00, b'\n', b'\n'];
    content.extend(format!("bnyscpd_{}", "Zz9-_".repeat(9)).bytes());
    assert_eq!(lines_with_keys(&key_pattern(), &content), [3]);
}

#[test]
fn fake_keys_match_the_pattern_and_are_allowed() {
    let pattern = key_pattern();
    for fake in FAKE_KEYS {
        assert!(pattern.is_match(fake.as_bytes()), "stale entry: {fake}");
        assert!(lines_with_keys(&pattern, fake.as_bytes()).is_empty());
    }
}

#[test]
fn longer_key_that_starts_with_a_fake_is_reported() {
    let content = format!("{}X", FAKE_KEYS[1]);
    assert_eq!(lines_with_keys(&key_pattern(), content.as_bytes()), [1]);
}

#[test]
fn single_uuid_and_placeholders_are_ignored() {
    let content = b"7ddb2cac-63f5-46c0-beed-f6566e0f6a07 bnyscpd_created bnyscpd_...";
    assert!(lines_with_keys(&key_pattern(), content).is_empty());
}
