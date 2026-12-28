//! The test application, the parties of a deal and what a test reads of a posted document.

use mod_trade::TradeModule;
use module_sdk_ledger::kernel::{CurAmount, Valued};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{Deal, SettlementMove, Side, load_deal};
use module_sdk_ledger::testing::{FnDocument, TestApp, amount};
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::vat::{Kind643, VatEvent, balance_kind, liability};

/// The test document of a buyer's payment.
const PAYMENT: &str = "test_payment";

/// An organization that pays VAT, a supplier and a buyer who pay it too, their contracts in
/// hryvnias (prices with VAT), a warehouse, goods and a service at 20 %.
pub struct World {
    pub t: TestApp,
    pub org: Id,
    pub supplier: Id,
    pub purchase: Id,
    pub buyer: Id,
    pub sale: Id,
    pub warehouse: Id,
    pub sugar: Id,
    pub delivery: Id,
}

pub fn world() -> World {
    world_of(true)
}

/// [`world`] of an organization that does not pay VAT.
pub fn world_without_vat() -> World {
    world_of(false)
}

fn world_of(vat_payer: bool) -> World {
    let mut t = TestApp::builder()
        .module(TradeModule)
        .configure(|m| {
            m.document(payment());
        })
        .build();
    let org = if vat_payer {
        t.org("ТОВ «Бакалія»")
    } else {
        t.catalog(
            "organization",
            "ТОВ «Бакалія»",
            json!({"edrpou": "30000001", "vatPayer": false, "taxSystem": "GENERAL"}),
        )
    };
    let supplier = vat_paying_party(&mut t, "ТОВ «Цукрозавод»", "42000008", "420000080001");
    let purchase = t.contract(org, Ref::new(supplier), "PURCHASE");
    let buyer = vat_paying_party(&mut t, "ТОВ «Кондитер»", "41000007", "410000070001");
    let sale = t.contract(org, Ref::new(buyer), "SALE");
    let warehouse = t.warehouse("Основний склад");
    let sugar = t.goods("Цукор");
    let delivery = t.service("Доставка");
    World {
        t,
        org,
        supplier,
        purchase,
        buyer,
        sale,
        warehouse,
        sugar,
        delivery,
    }
}

/// A supplier's tax credit needs a VAT payer (п. 198.6 ПКУ), so both parties are payers.
fn vat_paying_party(t: &mut TestApp, name: &str, edrpou: &str, ipn: &str) -> Id {
    t.catalog(
        "counterparty",
        name,
        json!({"kind": "LEGAL", "edrpou": edrpou, "ipn": ipn, "vatPayer": true}),
    )
}

impl World {
    /// Posts a document of the buyer's contract.
    #[track_caller]
    pub fn with_buyer(&mut self, doc_type: &str, date: &str, header: Value, tables: Value) -> Id {
        let base = json!({
            "counterparty": self.buyer, "contract": self.sale, "warehouse": self.warehouse,
        });
        self.t
            .post_doc(doc_type, self.org, date, merged(base, header), tables)
    }

    /// Posts a document of the supplier's contract.
    #[track_caller]
    pub fn with_supplier(
        &mut self,
        doc_type: &str,
        date: &str,
        header: Value,
        tables: Value,
    ) -> Id {
        let base = json!({
            "counterparty": self.supplier, "contract": self.purchase, "warehouse": self.warehouse,
        });
        self.t
            .post_doc(doc_type, self.org, date, merged(base, header), tables)
    }

    /// The payment of `sum` hryvnias by the buyer: the part above the debt is an advance.
    #[track_caller]
    pub fn paid_by_buyer(&mut self, date: &str, sum: &str) -> Id {
        self.t.post_doc(
            PAYMENT,
            self.org,
            date,
            json!({"counterparty": self.buyer, "contract": self.sale, "amount": sum}),
            json!({}),
        )
    }

    /// The document's own entries, `(debit, credit, amount)` in their order.
    pub fn entries(&self, doc: Id) -> Vec<(String, String, Amount)> {
        self.t.entry_triples(doc)
    }

    /// The goods the document writes off at cost, `(item, quantity, debit, credit)`: the requests the
    /// inventory module values.
    pub fn issues(&self, doc: Id) -> Vec<(Id, Qty, String, String)> {
        self.t
            .read(|ctx| ctx.recorder_costing_requests(&doc))
            .into_iter()
            .map(|r| {
                let r = r.request;
                (r.item, r.qty, r.dr_account, r.cr_account)
            })
            .collect()
    }

    /// The movements of the register `register` by a document, as `(sign, the named resources)`.
    pub fn movements(&self, doc: Id, register: &str, resources: &[&str]) -> Vec<(i8, Vec<Amount>)> {
        self.t
            .read(|ctx| ctx.recorder_movements(&doc))
            .into_iter()
            .filter(|m| m.register == register)
            .map(|m| {
                let sums = resources
                    .iter()
                    .map(|name| m.row.amount(name).expect("an amount of the register"))
                    .collect();
                (m.sign, sums)
            })
            .collect()
    }
}

fn merged(mut base: Value, extra: Value) -> Value {
    if let (Some(base), Value::Object(extra)) = (base.as_object_mut(), extra) {
        base.extend(extra);
    }
    base
}

/// The entries a test expects, written as in a posting sheet.
pub fn sheet(rows: &[(&str, &str, &str)]) -> Vec<(String, String, Amount)> {
    rows.iter()
        .map(|(dr, cr, sum)| (dr.to_string(), cr.to_string(), amount(sum)))
        .collect()
}

/// A buyer's payment as the money module books it: the debt is closed first (Дт 311 Кт 361), the
/// rest is an advance (Дт 311 Кт 681), whose VAT is a liability at once (Дт 643 Кт 641, п. 187.1
/// «а» ПКУ).
fn payment() -> FnDocument {
    FnDocument::new(
        DocumentTypeMeta::new(PAYMENT, "Оплата покупця (тест)", "Оплати", "test")
            .field(
                FieldMeta::reference("counterparty", "Контрагент", "counterparty")
                    .party(module_sdk_ledger::meta::PartyMeta::default().settles())
                    .required(),
            )
            .field(FieldMeta::reference("contract", "Договір", "contract").required())
            .field(FieldMeta::amount("amount", "Сума").required())
            .moves(&["settlements", "vat_events"]),
        |ctx, doc| {
            let deal = load_deal(ctx, doc, Side::Customer, "counterparty", "contract")?;
            let paid = doc.header.get_amount("amount")?;
            post_payment(ctx, doc, &deal, paid)
        },
    )
}

fn post_payment(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    deal: &Deal,
    paid: Amount,
) -> Result<MovementSet> {
    let debt = module_sdk_ledger::settlements::balance(
        ctx,
        Ref::new(deal.counterparty),
        Ref::new(deal.contract),
        Side::Customer,
    )?
    .debt()
    .min_of(paid);
    let advance = paid - debt;
    let one_sixth = |sum: Amount| liability::share(sum, amount("20"), amount("120"));

    let mut set = MovementSet::new();
    for (account, part) in [("361", debt), ("681", advance)] {
        if part.is_positive() {
            set.entry(GlEntry::new("311", account, part).cr_subs(deal.parties()));
        }
    }
    let kind = balance_kind::kind_id(ctx, Kind643::Advance)?;
    let tax = liability::vat_tax_id(ctx)?;
    if let Some(entry) = liability::advance(
        balance_kind::subs(deal.counterparty, deal.contract, &kind),
        one_sixth(advance),
        tax.as_deref(),
        "ПДВ з одержаного авансу".into(),
    ) {
        set.entry(entry);
    }

    let rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    set.movement(
        SettlementMove::of(deal, Side::Customer)
            .sign(-1)
            .valued(Valued::new(CurAmount::uah(paid), paid).expect("hryvnias"))
            .vat(one_sixth(paid))
            .movement(),
    );
    set.movement(
        VatEvent::out("PAYMENT")
            .party(deal.counterparty, deal.contract)
            .amounts(paid, one_sixth(paid))
            .rate(&rates, "20")
            .movement(),
    );
    Ok(set)
}
