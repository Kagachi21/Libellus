//! `spell --pack <dir> --text "…"` or `--file <pdf>` against a pack the user supplies.
//!
//! The invariant this module protects: **the pack is named, never discovered.**
//! There is no default dictionary, no environment variable and no lookup in a
//! home directory. A checker that picks a dictionary the user did not choose
//! produces answers they cannot explain, and the first such answer costs the
//! feature its credibility. So a run either reads the pack named on the command
//! line or fails saying which path it looked at.
//!
//! Two refusals are deliberate rather than incidental:
//!
//! - A directory holding no `.aff` is an engine `SourceMissing`, not a usage
//!   error: the command line was well formed and the pack is not there.
//! - A directory holding more than one `.aff` is a **usage** error that lists
//!   them. Choosing one by sort order would be a silent decision about which
//!   language the user is writing in, and the fix (name the file) is a change to
//!   the argument.
//!
//! Nothing here writes, so a run has no collision policy and no `--force`.

use std::path::{Path, PathBuf};

use libellus_core::error::{CoreError, ErrorCode};
use libellus_core::source::SourceKey;
use libellus_core::spell::{check_document, Dictionary, SpellOrigin};
use libellus_core::traits::TextProvider;
use libellus_render::Renderer;

use crate::args::SpellArgs;
use crate::cmd::{parse, parse_page_spec, read_bytes, render_unavailable_error};
use crate::output::{
    self, Failure, MisspellingReport, SpellOriginReport, SpellReport,
};
use crate::{count_as_u32, CommandResult};

/// Candidates offered per misspelling under `--suggest`. The menu a person reads
/// holds five; more would be a list to study rather than a choice to make.
const SUGGEST_LIMIT: usize = 5;

pub fn run(args: &SpellArgs) -> CommandResult {
    let (aff, dic) = resolve_pack(&args.pack)?;
    let dictionary = Dictionary::load(&aff, &dic)?;
    let mut words_checked = 0usize;
    let mut misspellings = Vec::new();

    if !args.text.is_empty() {
        words_checked += dictionary.words(&args.text).len();
        misspellings.extend(
            dictionary
                .check(&args.text)
                .into_iter()
                .map(|found| report_finding(&dictionary, args.suggest, found, None)),
        );
    }

    let (source, pages) = match &args.file {
        Some(path) => {
            let bytes = read_bytes(path)?;
            let context = parse(&bytes)?;
            let renderer = Renderer::new()
                .map_err(|reason| Failure::engine(render_unavailable_error(reason)))?;
            let key = SourceKey::of_path(path);
            renderer.open_source(key.clone(), &bytes, None)?;

            let indices = match &args.pages {
                Some(spec) => parse_page_spec(spec, count_as_u32(context.page_count()))?,
                None => (0..count_as_u32(context.page_count())).collect(),
            };
            let result = check_document(&dictionary, &key, &context, &renderer, &indices)?;
            words_checked += result.words_checked;
            misspellings.extend(result.findings.into_iter().map(|finding| {
                report_finding(
                    &dictionary,
                    args.suggest,
                    finding.misspelling,
                    Some(origin_of(finding.origin)),
                )
            }));

            (
                Some(path.display().to_string()),
                indices
                    .iter()
                    .map(|index| index.saturating_add(1))
                    .collect::<Vec<_>>(),
            )
        }
        None => (None, Vec::new()),
    };

    let report = SpellReport {
        schema_version: output::REPORT_SCHEMA_VERSION,
        pack: aff.display().to_string(),
        source,
        pages,
        words_checked: count_as_u32(words_checked),
        misspellings,
    };

    if args.json {
        output::emit_json(&report)
    } else {
        output::emit_text(&report.human())
    }
}

fn report_finding(
    dictionary: &Dictionary,
    suggest: bool,
    found: libellus_core::spell::Misspelling,
    origin: Option<SpellOriginReport>,
) -> MisspellingReport {
    MisspellingReport {
        suggestions: if suggest {
            dictionary.suggest(&found.word, SUGGEST_LIMIT)
        } else {
            Vec::new()
        },
        word: found.word,
        start: count_as_u32(found.start),
        end: count_as_u32(found.end),
        origin,
    }
}

fn origin_of(origin: SpellOrigin) -> SpellOriginReport {
    match origin {
        SpellOrigin::Argument => SpellOriginReport {
            page: 0,
            kind: "argument".to_string(),
            name: None,
            subtype: None,
        },
        SpellOrigin::PageText { page } => SpellOriginReport {
            page,
            kind: "text".to_string(),
            name: None,
            subtype: None,
        },
        SpellOrigin::Annotation {
            page,
            name,
            subtype,
        } => SpellOriginReport {
            page,
            kind: "annotation".to_string(),
            name: Some(name),
            subtype: Some(subtype),
        },
    }
}

/// The `.aff` and `.dic` paths a `--pack` argument names.
///
/// A missing `.dic` is left to [`Dictionary::load`], which reports the exact path
/// it could not read. Resolving names here and opening files there keeps one
/// place responsible for "the file is not there".
fn resolve_pack(pack: &Path) -> Result<(PathBuf, PathBuf), Failure> {
    if pack.is_dir() {
        let mut candidates: Vec<PathBuf> = Vec::new();
        for entry in std::fs::read_dir(pack)? {
            let path = entry?.path();
            if has_extension(&path, "aff") {
                candidates.push(path);
            }
        }
        candidates.sort();

        return match candidates.len() {
            0 => Err(Failure::engine(
                CoreError::new(ErrorCode::SourceMissing).with_message(format!(
                    "{} holds no .aff file, so there is no spelling pack to read.",
                    pack.display()
                )),
            )),
            1 => {
                let aff = candidates.remove(0);
                let dic = aff.with_extension("dic");
                Ok((aff, dic))
            }
            count => Err(Failure::usage(format!(
                "{} holds {count} spelling packs. Name one by its .aff file instead: {}",
                pack.display(),
                candidates
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        };
    }

    if has_extension(pack, "aff") {
        return Ok((pack.to_path_buf(), pack.with_extension("dic")));
    }

    Err(Failure::usage(format!(
        "--pack takes a directory or a .aff file, and {} is neither.",
        pack.display()
    )))
}

fn has_extension(path: &Path, wanted: &str) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(wanted))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("libellus-cli-spell-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temp dir");
        dir
    }

    #[test]
    fn an_annotation_origin_carries_its_page_name_and_subtype() {
        let report = origin_of(SpellOrigin::Annotation {
            page: 3,
            name: "libellus:3".to_string(),
            subtype: "FreeText".to_string(),
        });
        assert_eq!(report.kind, "annotation");
        assert_eq!(report.page, 3);
        assert_eq!(report.name.as_deref(), Some("libellus:3"));
        assert_eq!(report.subtype.as_deref(), Some("FreeText"));
    }

    #[test]
    fn a_directory_with_one_pack_resolves_to_its_aff_and_dic() {
        let dir = temp_dir("one");
        std::fs::write(dir.join("en_US.aff"), "SET UTF-8\n").expect("aff");
        std::fs::write(dir.join("en_US.dic"), "0\n").expect("dic");

        let (aff, dic) = resolve_pack(&dir).expect("one pack resolves");
        assert_eq!(aff, dir.join("en_US.aff"));
        assert_eq!(dic, dir.join("en_US.dic"));
    }

    #[test]
    fn a_directory_with_no_pack_is_a_missing_input_and_not_a_usage_error() {
        let dir = temp_dir("empty");
        let failure = resolve_pack(&dir).err().expect("refused");
        assert_eq!(failure.exit_code(), output::EXIT_MISSING_INPUT);
    }

    #[test]
    fn two_packs_in_one_directory_are_refused_rather_than_chosen_between() {
        let dir = temp_dir("two");
        std::fs::write(dir.join("en_US.aff"), "SET UTF-8\n").expect("aff");
        std::fs::write(dir.join("id_ID.aff"), "SET UTF-8\n").expect("aff");

        let failure = resolve_pack(&dir).err().expect("refused");
        assert_eq!(failure.exit_code(), output::EXIT_USAGE);
        match failure {
            Failure::Usage(text) => {
                assert!(text.contains("id_ID.aff"), "the candidates are listed: {text}");
            }
            other => panic!("expected a usage failure, got {other:?}"),
        }
    }

    #[test]
    fn an_aff_path_resolves_to_its_sibling_dic() {
        let dir = temp_dir("path");
        let aff = dir.join("en_GB.aff");
        std::fs::write(&aff, "SET UTF-8\n").expect("aff");

        let (resolved_aff, resolved_dic) = resolve_pack(&aff).expect("an aff path resolves");
        assert_eq!(resolved_aff, aff);
        assert_eq!(resolved_dic, dir.join("en_GB.dic"));
    }

    #[test]
    fn a_pdf_path_is_refused_with_the_argument_named() {
        let failure = resolve_pack(Path::new("report.pdf"))
            .err()
            .expect("refused");
        assert_eq!(failure.exit_code(), output::EXIT_USAGE);
    }
}
