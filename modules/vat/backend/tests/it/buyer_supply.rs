//! A base that `vat.buyer_supply` wrote before it counted equal rows: with two equal refunds the
//! return of the goods could keep one entry Дт 641 Кт 643 too many or too few. Reposting the return
//! rewrites its rows.

use module_sdk_ledger::acc;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::{FnDocument, amount};
use module_sdk_ledger::typed::{AnyDocRef, Ref};
use module_sdk_ledger::vat::attrs::VatEventAttrs;
use module_sdk_ledger::vat::balance_kind::kind_ref;
use module_sdk_ledger::vat::{Kind643, VatEvent, VatRateHistory};
use serde_json::json;

use crate::common::{World, app_with};

const SOURCE: &str = "vat.buyer_supply";
const REFUND: &str = "test_supplier_refund";
const BUYER_SUPPLY: &str = "test_buyer_supply";

/// A document of the purchase contract that writes one event of `amount` at 20 %.
fn event_document(code: &'static str, event: fn() -> VatEvent) -> FnDocument {
    FnDocument::new(
        DocumentTypeMeta::new(code, code, code, "test")
            .field(FieldMeta::reference("counterparty", "Контрагент", "counterparty").required())
            .field(FieldMeta::reference("contract", "Договір", "contract").required())
            .field(FieldMeta::amount("amount", "Сума").required()),
        move |ctx, doc| {
            let gross = doc.header.get_amount("amount")?;
            let vat = Amount::new(gross.decimal() / Decimal::from(6));
            let rates = VatRateHistory::read(ctx)?;
            let mut set = MovementSet::new();
            set.movement(
                event()
                    .party(
                        doc.header.req_id("counterparty", "Контрагент")?,
                        doc.header.get_id("contract")?,
                    )
                    .amounts(gross, vat)
                    .rate(&rates.on(doc.date)?, "20")
                    .movement(),
            );
            Ok(set)
        },
    )
}

/// The refund of the supplier, as the bank writes it, and the buyer's own supply, as the return of
/// goods older than 1095 days does.
fn register_documents(m: &mut ModuleBuilder<'_>) {
    m.document(event_document(REFUND, || {
        VatEvent::credit("PAYMENT").sign(-1)
    }));
    m.document(event_document(BUYER_SUPPLY, || {
        VatEvent::out("SHIPMENT").attrs(VatEventAttrs {
            buyer_supply: Some(true),
            ..VatEventAttrs::default()
        })
    }));
}

/// Two equal refunds of 1 500.00 (VAT 250.00 each) before a return of 3 000.00: returns the world,
/// the second refund and the return.
fn two_equal_refunds() -> (World, Id, Id) {
    let mut w = World::with_app(app_with("2026-12-10", register_documents));
    let sugar = w.sugar;
    w.buy("2023-10-02", &[(sugar, "100", "120")]);
    w.pay_supplier("2023-10-02", "12000");
    let mut post = |code: &str, on: &str, sum: &str| {
        let header = json!({"counterparty": w.supplier, "contract": w.purchase, "amount": sum});
        w.t.post_doc(code, w.org, on, header, json!({}))
    };
    post(REFUND, "2026-11-05", "1500");
    let second = post(REFUND, "2026-11-06", "1500");
    let returned = post(BUYER_SUPPLY, "2026-11-10", "3000");
    assert_eq!(advances_closed(&w, returned), 2);
    (w, second, returned)
}

/// How many entries Дт 641 Кт 643 of 250.00 the return has.
fn advances_closed(w: &World, returned: Id) -> usize {
    let entry = ("641".to_string(), "643".to_string(), amount("250"));
    let entries = crate::common::triples(&w.t, returned);
    entries.iter().filter(|e| **e == entry).count()
}

/// Leaves `count` entries of the calculator on the return, behind its back.
fn damage(w: &mut World, returned: Id, count: i64) {
    let doc = w.t.doc(returned);
    let recorder = module_sdk_ledger::testing::recorder(AnyDocRef(returned), doc.org, doc.moment());
    let (supplier, purchase) = (w.supplier, w.purchase);
    w.t.write(|ctx| {
        let chart = ctx.chart()?;
        let tax = ctx.require_catalog_by_code("tax", "vat")?.id;
        let parties = (
            Some(Ref::new(supplier)),
            Some(Ref::new(purchase)),
            kind_ref(ctx, Kind643::Advance)?,
        );
        let entry = acc::entry(
            acc::TAXES.with(Some(Ref::new(tax))),
            acc::TAX_LIABILITIES.with(parties),
            amount("250"),
        );
        let mut books = module_sdk_ledger::testing::raw(ctx);
        books.delete_gl_entries(&returned, Some(SOURCE), None)?;
        for line in 1..=count {
            books.insert_gl_entry(&recorder, SOURCE, &entry.clone().line(line), &chart)?;
        }
        Ok(())
    });
    assert_eq!(advances_closed(w, returned), count as usize);
}

fn repost(w: &mut World, doc: Id) {
    w.t.ok("doc.unpost", json!({"id": doc}));
    w.t.ok("doc.post", json!({"id": doc}));
}

/// The entry of a refund that was unposted: 250.00 − 2 × 250.00 = −250.00 on 643.
#[test]
fn reposting_the_return_removes_an_extra_entry() {
    let (mut w, second, returned) = two_equal_refunds();
    w.t.ok("doc.unpost", json!({"id": second}));
    damage(&mut w, returned, 2);
    assert_eq!(w.net("643", "2026-11-30"), amount("-250"));

    repost(&mut w, returned);

    assert_eq!(advances_closed(&w, returned), 1);
    assert_eq!(w.net("643", "2026-11-30"), Amount::ZERO);
}

/// The entry of a refund entered after the return: 2 × 250.00 − 250.00 = 250.00 on 643.
#[test]
fn reposting_the_return_adds_a_missing_entry() {
    let (mut w, _, returned) = two_equal_refunds();
    damage(&mut w, returned, 1);
    assert_eq!(w.net("643", "2026-11-30"), amount("250"));

    repost(&mut w, returned);

    assert_eq!(advances_closed(&w, returned), 2);
    assert_eq!(w.net("643", "2026-11-30"), Amount::ZERO);
}
