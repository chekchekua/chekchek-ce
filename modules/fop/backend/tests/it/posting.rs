//! What the module posts, with numbers computed by hand from the norm: the records of the income book
//! and the taxes of a quarter of the 3rd group.

use mod_fop::FopModule;
use mod_fop::registers::INCOME_SRC;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::TestApp;
use pretty_assertions::assert_eq;

struct World {
    t: TestApp,
    org: Id,
    buyer: Id,
}

/// An entrepreneur of the 3rd group at 5 % (without VAT) from 01.01.2026.
fn world() -> World {
    let mut t = TestApp::builder()
        .platform(module_sdk_ledger::print::PrintModule)
        .module(FopModule)
        .build();
    let org = t.catalog(
        "organization",
        "ФОП Прикладна Г. П.",
        json!({"kind": "FOP", "edrpou": "3111111111", "taxSystem": "SINGLE_3", "vatPayer": false}),
    );
    let buyer = t.counterparty("ТОВ «Покупець»");
    let kved = t.by_code("kved", "62.01");
    t.post_doc(
        "tax_status",
        org,
        "2026-01-01",
        json!({"reason": "INITIAL", "system": "SINGLE", "group": "3", "rate": "WITHOUT_VAT", "vatPayer": false}),
        json!({"kveds": [{"kved": kved, "main": true}]}),
    );
    World { t, org, buyer }
}

impl World {
    fn income(&mut self, date: &str, kind: &str, amount: &str) -> Id {
        let buyer = self.buyer;
        self.t.post_doc(
            "fop.income_entry",
            self.org,
            date,
            json!({"kind": kind, "counterparty": buyer, "amount": amount, "basis": "Акт № 1"}),
            json!({}),
        )
    }

    /// `(sign, kind, amount, the mark of a violation)` of the records of an income entry.
    fn records(&self, doc: Id) -> Vec<(i8, String, Amount, bool)> {
        self.t
            .read(|ctx| ctx.recorder_movements(&doc))
            .into_iter()
            .filter(|m| m.register == INCOME_SRC)
            .map(|m| {
                let text = |name: &str| m.row.dim(name).unwrap_or_default().to_string();
                (
                    m.sign,
                    text("kind"),
                    m.row.amount("amount").unwrap(),
                    text("violation") == "1",
                )
            })
            .collect()
    }

    /// `(Дт, Кт, amount)` of the closing document of a month.
    fn close(&mut self, period: &str) -> Vec<(String, String, Amount)> {
        let result = self
            .t
            .close_month(json!({"org": self.org, "period": period}));
        let doc = Id::parse(result["docId"].as_str().expect("the closing document")).unwrap();
        self.t.entry_triples(doc)
    }
}

fn a(s: &str) -> Amount {
    s.parse().unwrap()
}

fn entry(dr: &str, cr: &str, amount: &str) -> (String, String, Amount) {
    (dr.to_string(), cr.to_string(), a(amount))
}

/// п. 291.6, пп. 3 п. 293.4 ПКУ: the income received not in money is a violation of the conditions,
/// so it is marked for the rate of 15 %. A negative correction and a refund reduce the income.
#[test]
fn an_income_entry_writes_one_record_of_the_book() {
    let mut w = world();
    let manual = w.income("2026-02-10", "MANUAL_INCOME", "100");
    let barter = w.income("2026-02-11", "NON_MONETARY", "250.50");
    let less = w.income("2026-02-12", "CORRECTION", "-40");
    let refund = w.income("2026-02-13", "MANUAL_REFUND", "10");

    let record = |sign: i8, kind: &str, amount: &str, violation: bool| {
        vec![(sign, kind.to_string(), a(amount), violation)]
    };
    assert_eq!(w.records(manual), record(1, "MANUAL", "100.00", false));
    assert_eq!(w.records(barter), record(1, "NON_MONETARY", "250.50", true));
    assert_eq!(w.records(less), record(-1, "MANUAL", "40.00", false));
    assert_eq!(w.records(refund), record(-1, "REFUND", "10.00", false));
    assert_eq!(w.t.entry_triples(manual), vec![]);
}

/// The 3rd group at 5 % (п. 293.3 ПКУ): the income of the quarter 123 456,79 gives the single tax
/// 123 456,79 × 5 % = 6 172,8395 → 6 172,84 and the levy of 1 % (п. 16¹ підрозд. 10 розд. XX ПКУ)
/// 1 234,5679 → 1 234,57. ЄСВ за себе is the minimum of each month: the minimum wage of 2026
/// 8 647,00 × 22 % = 1 902,34 (ст. 8 Закону № 2464-VI). The expenses of a month
/// go to the result (Дт 791) by their items: each tax is an item of its own.
#[test]
fn the_taxes_of_a_quarter_of_the_3rd_group() {
    let mut w = world();
    w.income("2026-01-20", "MANUAL_INCOME", "100000");
    w.income("2026-03-25", "MANUAL_INCOME", "23456.79");

    let esv = entry("949", "651", "1902.34");
    let month = vec![esv.clone(), entry("791", "949", "1902.34")];
    assert_eq!(w.close("2026-01"), month);
    assert_eq!(w.close("2026-02"), month);

    let mut march = w.close("2026-03");
    march.sort();
    assert_eq!(
        march,
        vec![
            entry("791", "949", "1234.57"),
            entry("791", "949", "1902.34"),
            entry("791", "949", "6172.84"),
            entry("949", "641", "6172.84"),
            entry("949", "642", "1234.57"),
            esv,
        ]
    );
}
