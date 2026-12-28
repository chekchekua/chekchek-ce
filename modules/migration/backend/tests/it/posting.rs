//! The balances of a file become the posted opening balances, to the kopeck.

use base64::Engine as _;
use mod_migration::MigrationModule;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::TestApp;
use pretty_assertions::assert_eq;

fn a(s: &str) -> Amount {
    s.parse().unwrap()
}

/// Two rows of the same account are one balance: the capital 10 000,00 + 5 000,50 = 15 000,50 on the
/// credit of 401 equals the cash of 15 000,50 on the debit of 301.
#[test]
fn the_balances_of_a_file_are_posted() {
    let mut t = TestApp::builder().module(MigrationModule).build();
    let org = t.org("ТОВ «Залишки»");
    let csv = "Рахунок;Сальдо Дт;Сальдо Кт\n\
               301;15 000,50;\n\
               401;;10 000,00\n\
               401;;5 000,50\n";
    let content = base64::engine::general_purpose::STANDARD.encode(csv);

    t.ok(
        "migration.import",
        json!({
            "org": org,
            "date": "2025-12-31",
            "files": [{"name": "balances.csv", "content": content}],
            "expectedHash": "",
        }),
    );

    assert_eq!(t.net(org, "301", "2025-12-31"), a("15000.50"));
    assert_eq!(t.net(org, "401", "2025-12-31"), a("-15000.50"));
    assert_eq!(t.net(org, "301", "2025-12-30"), Amount::ZERO);
}
