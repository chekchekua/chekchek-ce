//! A document type's automatic number prefix is unique in the application: «ПВ-000001» names one
//! kind of document, so a message like «уже оформлено документом ПВ-000001», a journal of all
//! documents and a search by number are unambiguous. Without this, «ПВ-000001» could be both a
//! return to a supplier and a single tax exemption, and «НА-000001» both a receipt of a machine
//! tool and the first half of a month.
//!
//! Each type declares its prefix on its own (`DocumentTypeMeta::number_prefix`), so the check runs
//! over the assembled application: [`findings`] is one of [`crate::start_findings`], so the server
//! does not start with a repeated prefix, and by the full-set test below. Numbers already assigned keep
//! their prefixes, because the prefix is read when a new number is assigned.

use std::collections::BTreeMap;

use engine::meta::DocumentTypeMeta;

/// The document types in `app` that share a number prefix, one line per prefix naming every type
/// (`code` «label»). Types without a prefix (numbers without letters) are ignored.
pub fn findings(app: &engine::App) -> Vec<String> {
    repeated(app.document_metas())
}

/// [`findings`] over the types themselves.
fn repeated<'a>(types: impl Iterator<Item = &'a DocumentTypeMeta>) -> Vec<String> {
    let mut by_prefix: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for meta in types {
        if meta.number_prefix.is_empty() {
            continue;
        }
        by_prefix
            .entry(meta.number_prefix.as_str())
            .or_default()
            .push(format!("{} «{}»", meta.code, meta.label));
    }
    by_prefix
        .into_iter()
        .filter(|(_, types)| types.len() > 1)
        .map(|(prefix, mut types)| {
            types.sort();
            format!(
                "префікс номера «{prefix}» мають кілька видів документів: {}",
                types.join(", ")
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use engine::meta::DocumentTypeMeta;

    /// The message names the prefix and every type that has it, so the author sees both documents.
    #[test]
    fn a_repeated_prefix_names_every_type_that_has_it() {
        let of = |code: &str, label: &str, prefix: &str| {
            let mut meta = DocumentTypeMeta::of(code, label, label);
            meta.number_prefix = prefix.to_string();
            meta
        };
        let types = [
            of("a.second", "Другий документ", "АА-"),
            of("a.first", "Перший документ", "АА-"),
            of("a.other", "Інший документ", "ББ-"),
            of("a.none", "Без префікса", ""),
            of("a.none_too", "Теж без префікса", ""),
        ];
        assert_eq!(
            super::repeated(types.iter()),
            [
                "префікс номера «АА-» мають кілька видів документів: a.first «Перший документ», a.second «Другий документ»"
            ]
        );
    }

    /// Every document type in the full application has its own prefix: the same check as on
    /// assembly ([`crate::build_app`]), listing any repeats.
    #[test]
    fn number_prefixes_unique() {
        let app = crate::app_builder_of(&edition_community::EDITION)
            .build()
            .expect("the full set builds");
        let found = super::findings(&app);
        assert!(found.is_empty(), "{}", found.join("\n"));
    }
}
