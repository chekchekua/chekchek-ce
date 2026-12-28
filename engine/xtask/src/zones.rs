//! The zones of the lists that shrink piece by piece (`allow/<check>/<zone>.txt`): one file for a
//! crate, several for the two that more than one team changes at a time (`engine`, `mod-payroll`).
//!
//! The accepted places of the code shape are thousands, and many branches work on them at once,
//! each on its part of the program. With a file for each part their lists merge without a conflict.

/// The parts of a crate with a list of their own, by the start of the path. The longest one wins.
const PARTS: &[(&str, &str)] = &[
    ("engine/crates/engine/src/accounting/", "engine.accounting"),
    (
        "engine/crates/engine/src/accounting/vat/",
        "engine.accounting.vat",
    ),
    ("engine/crates/engine/src/platform/", "engine.platform"),
    (
        "engine/crates/engine/src/platform/events",
        "engine.platform.events",
    ),
    (
        "engine/crates/engine/src/platform/ext",
        "engine.platform.ext",
    ),
    (
        "engine/crates/engine/src/platform/modules_seen",
        "engine.platform.modules_seen",
    ),
    (
        "engine/crates/engine/src/platform/storage",
        "engine.platform.storage",
    ),
    (
        "modules/payroll/backend/src/payroll/",
        "mod-payroll.payroll",
    ),
];

/// The zone of a source file, by its path relative to `ce/`.
pub fn of_path(path: &str) -> String {
    let part = PARTS
        .iter()
        .filter(|(start, _)| path.starts_with(start))
        .max_by_key(|(start, _)| start.len());
    if let Some((_, zone)) = part {
        return (*zone).to_string();
    }

    let in_crate = crate::workspace::in_crates(path);
    let named = in_crate.as_deref().unwrap_or(path);
    let folder = named.split('/').find(|part| *part != "..");
    folder.unwrap_or(named).to_string()
}

/// The zone of a key of a list: the key starts with a path, or with the zone itself and a colon
/// (`mod-vat: a repeated text`).
pub fn of_key(key: &str) -> String {
    let first = key.split_whitespace().next().unwrap_or(key);
    match first.strip_suffix(':') {
        Some(zone) => zone.to_string(),
        None => of_path(first),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_belongs_to_the_narrowest_part() {
        for (path, zone) in [
            ("modules/vat/backend/src/lib.rs", "mod-vat"),
            ("modules/payroll/backend/src/hr/a.rs", "mod-payroll"),
            (
                "modules/payroll/backend/src/payroll/a.rs",
                "mod-payroll.payroll",
            ),
            ("engine/crates/engine/src/lib.rs", "engine"),
            (
                "engine/crates/engine/src/accounting/fx/a.rs",
                "engine.accounting",
            ),
            (
                "engine/crates/engine/src/accounting/vat/a.rs",
                "engine.accounting.vat",
            ),
            (
                "engine/crates/engine/src/platform/catalog.rs",
                "engine.platform",
            ),
            (
                "engine/crates/engine/src/platform/storage/a.rs",
                "engine.platform.storage",
            ),
            ("engine/crates/server/src/a.rs", "server"),
            ("engine/xtask/src/a.rs", "xtask"),
            ("edition/src/lib.rs", "edition"),
            ("../qa/crates/golden-tests/src/a.rs", "golden-tests"),
            ("../site/src/a.rs", "site"),
        ] {
            assert_eq!(of_path(path), zone, "{path}");
            assert_eq!(of_key(&format!("{path} >100")), zone, "{path}");
        }
        assert_eq!(
            of_key("engine.platform: a repeated text"),
            "engine.platform"
        );
    }
}
