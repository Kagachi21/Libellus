//! Imported model packs: a local directory with a `pack.json` manifest.
//!
//! Nothing is bundled and nothing is fetched. `discover` searches the roots
//! in order for a directory that is itself a pack or holds one, and reports
//! every searched path when none exists.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::AiRefusal;

/// The manifest file every pack carries.
pub const MANIFEST_FILE: &str = "pack.json";

/// The directory searched when no pack was named.
pub const PACK_DIR_NAME: &str = "ai-packs";

/// One source→target language pair the pack offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanguagePair {
    pub source: String,
    pub target: String,
}

impl LanguagePair {
    pub fn label(&self) -> String {
        format!("{}→{}", self.source, self.target)
    }
}

/// The contents of `pack.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackManifest {
    pub name: String,
    pub languages: Vec<LanguagePair>,
    /// Optional model weights file, relative to the pack directory.
    #[serde(default)]
    pub model: Option<String>,
    /// Optional lexicon file, relative to the pack directory.
    #[serde(default)]
    pub lexicon: Option<String>,
}

/// A pack found on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelPack {
    pub root: PathBuf,
    pub manifest: PackManifest,
}

impl ModelPack {
    /// What a report prints: the pack's name and its directory.
    pub fn display_name(&self) -> String {
        format!("{} ({})", self.manifest.name, self.root.display())
    }

    /// The pack's own language pairs, in manifest order.
    pub fn languages(&self) -> &[LanguagePair] {
        &self.manifest.languages
    }

    /// Reads the pack's lexicon, if it names one.
    pub fn lexicon(&self) -> Result<Option<BTreeMap<String, String>>, AiRefusal> {
        let Some(relative) = self.manifest.lexicon.as_deref() else {
            return Ok(None);
        };
        let path = self.root.join(relative);
        let text = std::fs::read_to_string(&path).map_err(|error| AiRefusal::ManifestInvalid {
            path: path.clone(),
            detail: error.to_string(),
        })?;
        let map: BTreeMap<String, String> =
            serde_json::from_str(&text).map_err(|error| AiRefusal::ManifestInvalid {
                path,
                detail: error.to_string(),
            })?;
        Ok(Some(map))
    }
}

/// The roots searched when no pack directory was named.
pub fn default_roots() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from(PACK_DIR_NAME)];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let beside = dir.join(PACK_DIR_NAME);
            if !roots.contains(&beside) {
                roots.push(beside);
            }
        }
    }
    roots
}

/// Loads the pack at `dir`, which must hold `pack.json`.
pub fn load(dir: &Path) -> Result<ModelPack, AiRefusal> {
    let manifest_path = dir.join(MANIFEST_FILE);
    if !manifest_path.is_file() {
        return Err(AiRefusal::ManifestMissing {
            dir: dir.to_path_buf(),
        });
    }
    let text = std::fs::read_to_string(&manifest_path).map_err(|error| {
        AiRefusal::ManifestInvalid {
            path: manifest_path.clone(),
            detail: error.to_string(),
        }
    })?;
    let manifest: PackManifest =
        serde_json::from_str(&text).map_err(|error| AiRefusal::ManifestInvalid {
            path: manifest_path,
            detail: error.to_string(),
        })?;
    if manifest.name.trim().is_empty() {
        return Err(AiRefusal::ManifestInvalid {
            path: dir.join(MANIFEST_FILE),
            detail: "the pack name is empty".to_string(),
        });
    }
    if manifest.languages.is_empty() {
        return Err(AiRefusal::ManifestInvalid {
            path: dir.join(MANIFEST_FILE),
            detail: "the pack names no language pairs".to_string(),
        });
    }
    Ok(ModelPack {
        root: dir.to_path_buf(),
        manifest,
    })
}

/// Finds the first pack under `roots`, in order.
///
/// A root may be a pack directory itself, or a directory holding pack
/// subdirectories. A root that is not there is skipped; when nothing is found
/// the refusal names every searched path.
pub fn discover(roots: &[PathBuf]) -> Result<ModelPack, AiRefusal> {
    let mut searched: Vec<PathBuf> = Vec::new();
    for root in roots {
        searched.push(root.clone());
        if root.join(MANIFEST_FILE).is_file() {
            return load(root);
        }
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.join(MANIFEST_FILE).is_file())
            .collect();
        children.sort();
        if let Some(first) = children.into_iter().next() {
            return load(&first);
        }
    }
    Err(AiRefusal::ModelMissing { searched })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn scratch_root() -> PathBuf {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "libellus-ai-pack-{}-{serial}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("scratch root");
        root
    }

    #[test]
    fn a_directory_with_a_manifest_loads_its_name_and_pairs() {
        let root = scratch_root();
        let pack = root.join("pack");
        std::fs::create_dir_all(&pack).expect("pack dir");
        std::fs::write(
            pack.join(MANIFEST_FILE),
            r#"{"name":"Demo","languages":[{"source":"en","target":"id"}],"lexicon":"lexicon.json"}"#,
        )
        .expect("manifest");
        std::fs::write(pack.join("lexicon.json"), r#"{"report":"laporan"}"#).expect("lexicon");

        let loaded = discover(&[root.clone()]).expect("found");
        assert_eq!(loaded.manifest.name, "Demo");
        assert_eq!(loaded.languages(), &[LanguagePair { source: "en".to_string(), target: "id".to_string() }]);
        let lexicon = loaded.lexicon().expect("lexicon").expect("some");
        assert_eq!(lexicon.get("report").map(String::as_str), Some("laporan"));

        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_directory_without_a_manifest_is_not_a_pack() {
        let root = scratch_root();
        let refusal = load(&root).expect_err("refused");
        assert_eq!(refusal.code(), "ai_manifest_missing");
        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_manifest_with_no_language_pairs_is_refused() {
        let root = scratch_root();
        std::fs::write(root.join(MANIFEST_FILE), r#"{"name":"Empty","languages":[]}"#)
            .expect("manifest");
        let refusal = load(&root).expect_err("refused");
        assert_eq!(refusal.code(), "ai_manifest_invalid");
        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_missing_pack_names_every_searched_root() {
        let roots = vec![PathBuf::from("no-such-root-a"), PathBuf::from("no-such-root-b")];
        let refusal = discover(&roots).expect_err("refused");
        let message = refusal.message();
        assert!(message.contains("no-such-root-a"));
        assert!(message.contains("no-such-root-b"));
    }
}
