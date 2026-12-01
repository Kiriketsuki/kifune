//! The spec check "No built-in identity" as a test: a case-insensitive
//! search of `src/` for the owner's names and the old account id finds
//! nothing. The test lives outside `src/`, so its own pattern does not
//! match itself. The names are split, so a grep of this file for the full
//! names finds nothing either.

use std::path::Path;

fn needles() -> Vec<String> {
    [
        ["kiri", "ketsuki"],
        ["kid", "riel"],
        ["jov", "ian"],
        ["de1b", "122c"],
    ]
    .iter()
    .map(|p| p.concat())
    .collect()
}

fn walk(dir: &Path, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(&path, out);
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let lower = text.to_lowercase();
        for needle in needles() {
            for (n, line) in lower.lines().enumerate() {
                if line.contains(&needle) {
                    out.push(format!("{}:{}: {needle}", path.display(), n + 1));
                }
            }
        }
    }
}

#[test]
fn src_names_no_person_or_account() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut hits = Vec::new();
    walk(&src, &mut hits);
    assert!(
        hits.is_empty(),
        "personal names in src/:\n{}",
        hits.join("\n")
    );
}
