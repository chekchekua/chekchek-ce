//! A row that an old or damaged database keeps and the program cannot read stops the calculation
//! with an error that names it. It never counts as a hryvnia, a customer or a zero, because the
//! books would then hold a wrong number that nobody sees.

use engine::prelude::*;
use engine::testing::{FnDocument, TestApp};
use kernel::{CurAmount, Currency, Valued};
use pretty_assertions::assert_eq;

/// `test_usd_payment` pays 10 USD (410.00) of its bank account; `test_note` moves nothing.
fn app() -> TestApp {
    TestApp::builder()
        .configure(|m| {
            m.document(
                FnDocument::new(
                    DocumentTypeMeta::new("test_usd_payment", "Оплата", "Оплати", "test")
                        .moves(&["cash"])
                        .field(FieldMeta::reference("bank", "Рахунок", "bank_account")),
                    |_ctx, doc| {
                        let bank = doc.header.get_id("bank")?.unwrap();
                        let paid = CurAmount::new(Amount::from_int(10), Currency::USD);
                        let mut set = MovementSet::new();
                        set.regs.extend(
                            engine::cash::CashMove::of(
                                engine::cash::HolderKind::Bank,
                                Some(engine::cash::HolderRef::new(bank)),
                                Currency::USD,
                                engine::cash::MoneyNature::OtherExpense,
                            )
                            .sign(-1)
                            .valued(Valued::new(paid, Amount::from_int(410)).unwrap())?
                            .movements(),
                        );
                        set.entry(
                            GlEntry::new("949", "312", Amount::from_int(410))
                                .cr_subs([bank.to_string()])
                                .cr_cur(paid),
                        );
                        Ok(set)
                    },
                )
                .checked(),
            );
            m.document(FnDocument::new(
                DocumentTypeMeta::new("test_note", "Нотатка", "Нотатки", "test"),
                |_ctx, _doc| Ok(MovementSet::new()),
            ));
        })
        .build()
}

/// The code of the currency `code` as an old database keeps it: not an ISO 4217 code.
fn damage_currency(t: &TestApp, code: &str) {
    let changed = engine::testing::unguarded(|| {
        t.conn.execute(
            "UPDATE pri_core_catalog_items SET code = 'ЗЛТ' WHERE type = 'currency' AND code = ?1",
            [code],
        )
    })
    .unwrap();
    assert_eq!(changed, 1);
}

/// НП(С)БО 21 п. 5: a debt under a contract in a currency is kept in the currency. A contract whose
/// currency cannot be read is not a contract in hryvnias.
#[test]
fn a_contract_in_an_unreadable_currency_is_not_in_hryvnias() {
    let mut t = app();
    let org = t.org("ТОВ «Валюта»");
    let supplier = t.counterparty("Supplier Ltd.");
    let usd = t.currency("USD");
    let contract = t.catalog(
        "contract",
        "Import contract",
        json!({"org": org, "counterparty": supplier, "kind": "PURCHASE", "currency": usd}),
    );
    let currency = |t: &TestApp| {
        t.read(
            |ctx| Ok(engine::fx::contract_currency_of(ctx, &contract).map_err(|e| e.to_string())),
        )
    };
    assert_eq!(currency(&t), Ok(Currency::USD));

    damage_currency(&t, "USD");

    let err = currency(&t).unwrap_err();
    assert!(err.contains("ЗЛТ") && err.contains("«Валюти»"), "{err}");
}

/// The write-off of money from a currency account whose currency cannot be read is refused: without
/// the currency there is no exchange difference (НП(С)БО 21 п. 8), and the write-off would stay in
/// the books without it.
#[test]
fn a_write_off_from_an_account_in_an_unreadable_currency_is_refused() {
    let mut t = app();
    let org = t.org("ТОВ «Валюта»");
    let bank = t.bank_account(org, "Рахунок у доларах", "USD", json!({}));
    damage_currency(&t, "USD");

    let doc = t.doc_json(
        "test_usd_payment",
        org,
        "2026-03-10",
        json!({"bank": bank}),
        json!({}),
    );
    let err = t
        .call("doc.save", json!({"doc": doc, "post": true}))
        .unwrap_err();

    let text = format!("{} {}", err.message, err.data);
    assert!(text.contains("ЗЛТ"), "{text}");
}

/// A movement of settlements without its side is not a debt of a customer.
#[test]
fn a_settlement_without_its_side_is_not_a_debt_of_a_customer() {
    let mut t = app();
    let org = t.org("ТОВ «Розрахунки»");
    let supplier = t.counterparty("ТОВ «Постачальник»");
    let contract = t.contract(org, engine::typed::Ref::new(supplier), "PURCHASE");
    let note = t.write(|ctx| {
        let date = engine::testing::date("2026-03-10");
        ctx.save_document(Document::new("test_note", org, date), true)
    });
    let recorder = engine::testing::recorder(engine::typed::AnyDocRef(note.id), org, note.moment());
    let movement = RegMovement::receipt("settlements")
        .dim("counterparty", supplier)
        .dim("contract", contract)
        .amount("amount", Amount::from_int(1000))
        .amount("curAmount", Amount::from_int(1000));

    // The movement goes into the books behind the write API, and the balance reads it back.
    let result = t.try_write(|ctx| {
        engine::testing::raw(ctx).insert_movement(&recorder, "primary", &movement)?;
        engine::testing::call_read(
            &ctx.read(),
            "settlements.balance.list",
            json!({"org": org, "date": "2026-03-31"}),
        )
    });

    let err = result.unwrap_err().to_string();
    assert!(err.contains("без сторони розрахунків"), "{err}");
}
