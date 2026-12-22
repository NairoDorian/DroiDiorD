//! AGENTS.md rules the gate checks mechanically. Each check has a test with a
//! planted violation, so a check that silently stops matching fails the gate.

use std::path::{Path, PathBuf};

/// Crates that must never depend on GPUI (AGENTS.md rule 3).
const UI_FREE_CRATES: &[&str] =
    &["crates/droidiord-core", "crates/droidiord-update", "crates/droidiord-mirror", "crates/brand"];

/// Rule 3: a UI-free crate's manifest names no GPUI crate.
pub fn layering_violations(root: &Path) -> Vec<String> {
    UI_FREE_CRATES
        .iter()
        .flat_map(|dir| {
            let manifest = root.join(dir).join("Cargo.toml");
            let text = std::fs::read_to_string(&manifest).unwrap_or_default();
            manifest_gpui_lines(&text).into_iter().map(move |(n, line)| format!("{dir}/Cargo.toml:{n}: {line}"))
        })
        .collect()
}

fn manifest_gpui_lines(text: &str) -> Vec<(usize, String)> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| {
            let code = line.split('#').next().unwrap_or("");
            code.contains("gpui")
        })
        .map(|(i, line)| (i + 1, line.trim().to_string()))
        .collect()
}

/// Rule 11: no string literal spells the product name or its variable prefix
/// (`brand` itself is the one place that may).
pub fn name_literal_violations(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    for top in ["apps", "crates", "xtask"] {
        collect_rs(&root.join(top), &mut files);
    }
    files
        .iter()
        .filter(|path| !path.starts_with(root.join("crates").join("brand")))
        .flat_map(|path| {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            let shown = path.strip_prefix(root).unwrap_or(path).display().to_string();
            name_literal_lines(&text).into_iter().map(move |(n, line)| format!("{shown}:{n}: {line}"))
        })
        .collect()
}

fn name_literal_lines(text: &str) -> Vec<(usize, String)> {
    let env_prefix = format!("{}_", brand::ENV_PREFIX);
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim_start().starts_with("//"))
        .filter(|(_, line)| {
            // Odd segments between quotes are string contents (escaped quotes and
            // raw strings are rare enough here to ignore).
            line.split('"')
                .skip(1)
                .step_by(2)
                .any(|literal| literal.contains(brand::NAME) || literal.contains(&env_prefix))
        })
        .map(|(i, line)| (i + 1, line.trim().to_string()))
        .collect()
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n != "target") {
                collect_rs(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The number of passed tests in `cargo test` output.
pub fn passed_tests(output: &str) -> usize {
    output
        .lines()
        .filter_map(|line| line.strip_prefix("test result: ok. "))
        .filter_map(|rest| rest.split_whitespace().next()?.parse::<usize>().ok())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planted_name_literal_is_caught() {
        let planted = format!(
            "let title = \"{name} rocks\";\nlet var = \"{prefix}_HOME\";\n// \"{name}\" in a comment\nlet ok = brand::NAME;",
            name = brand::NAME,
            prefix = brand::ENV_PREFIX
        );
        let hits: Vec<usize> = name_literal_lines(&planted).into_iter().map(|(n, _)| n).collect();
        assert_eq!(hits, [1, 2]);
    }

    #[test]
    fn planted_gpui_dependency_is_caught() {
        let planted = "[dependencies]\n# gpui is not allowed here\ngpui-kit.workspace = true\ntokio.workspace = true";
        let hits: Vec<usize> = manifest_gpui_lines(planted).into_iter().map(|(n, _)| n).collect();
        assert_eq!(hits, [3]);
    }

    #[test]
    fn the_workspace_follows_the_rules() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        assert_eq!(layering_violations(root), Vec::<String>::new());
        assert_eq!(name_literal_violations(root), Vec::<String>::new());
    }

    #[test]
    fn counts_passed_tests() {
        let out = "test result: ok. 3 passed; 0 failed\nnoise\ntest result: ok. 64 passed; 0 failed";
        assert_eq!(passed_tests(out), 67);
    }
}
