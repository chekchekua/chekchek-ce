//! `engine.credited_overpayment_vat` (a document rule, a warning): the money of returned goods that a
//! «Ручна операція» credited to the next supply under the same contract has its VAT on the date of
//! the operation.
//!
//! **Basis.** ПКУ п. 187.1 «а»: money credited as the payment for goods still to be supplied is the
//! first event.
//!
//! **What is judged.** The program books this VAT itself
//! ([`crate::accounting::docs::manual_operation::credited`]), so the rule finds the operations
//! posted earlier. The money that was shipped or refunded by the end of the month of the operation
//! is not named: the return of that month already has its VAT. Neither is the VAT that the
//! accountant entered by hand, in the operation or in another one, nor the money that a later
//! operation credited once more, with its VAT.
//!
//! An operation posted again books its VAT; when another operation still has the same VAT entered by
//! hand, the VAT is charged twice, and the rule names that.

use std::collections::BTreeSet;

use kernel::dates::OPEN_END;
use kernel::{Amount, Id, MomentBound, Period};
use serde::Serialize;

use crate::accounting::docs::manual_operation::credited::{self, Credited, is_booked};
use crate::accounting::format::money;
use crate::accounting::rule_start::acts_on;
use crate::accounting::settlements::BuyerDeal;
use crate::accounting::vat::payment::OVERPAYMENT_CREDITED_BY_HAND;
use crate::accounting::vat::{self, cover, liability};
use crate::document::Document;
use crate::error::Result;
use crate::gl::EntryQuery;
use crate::platform::integrity::{
    Basis, CheckCtx, Cost, Finding, Gate, Invariant, InvariantKind, Level, Outcome, RecorderData,
    RuleMeta,
};
use crate::registers::RegKey;

/// The code of `engine.credited_overpayment_vat`.
pub const CREDITED_OVERPAYMENT_VAT: &str = "engine.credited_overpayment_vat";

const MANUAL_OPERATION: &str = "manual_operation";

/// The version of the ПКУ that the rule was checked against.
const PKU_REDACTION: kernel::trace::Redaction = (2026, 11, 28);

/// `engine.credited_overpayment_vat`.
pub struct CreditedOverpaymentVat;

#[derive(Serialize)]
struct Key {
    counterparty: Id,
    contract: Id,
}

#[derive(Serialize)]
struct Details {
    counterparty: Id,
    contract: Id,
    amount: Amount,
    vat: Amount,
}

impl Invariant for CreditedOverpaymentVat {
    fn code(&self) -> &str {
        CREDITED_OVERPAYMENT_VAT
    }

    fn label(&self) -> &str {
        "Переплату зараховано в оплату майбутньої поставки: ПДВ нараховано датою зарахування"
    }

    fn norm(&self) -> &str {
        "ПКУ пп. «а» п. 187.1 (перша подія — кошти в оплату товарів, що підлягають постачанню)"
    }

    fn kind(&self) -> InvariantKind {
        InvariantKind::Document
    }

    fn meta(&self) -> RuleMeta {
        let (y, m, d) = PKU_REDACTION;
        RuleMeta::of(self)
            .norm(Basis::verified(
                "Податковий кодекс України",
                "п. 187.1",
                y,
                m,
                d,
            ))
            .area("vat")
            .level(Level::L2)
            .gate(Gate::Commit)
            .outcome(Outcome::Warn)
            .since("0.24.4")
            .cost(Cost::PerRecorder)
            .registers(&[vat::VAT_EVENTS])
            // The operations posted earlier have no event: they are found by their entries.
            .accounts(&[
                crate::acc::CUSTOMERS.code(),
                crate::acc::OTHER_SETTLEMENTS.code(),
            ])
            .legal_paths(&[MANUAL_OPERATION])
    }

    fn check_document(
        &self,
        ctx: &CheckCtx<'_>,
        doc: &RecorderData,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        if doc.doc_type != MANUAL_OPERATION {
            return Ok(());
        }
        let Some(operation) = ctx.read.document_opt(&doc.id)? else {
            return Ok(());
        };
        for (c, _) in credited::of_operation(&ctx.read, &operation)? {
            out.extend(judged(ctx, &operation, c.deal)?);
        }
        Ok(())
    }
}

/// An operation that credits the money of a deal.
struct Crediting {
    doc: Document,
    c: Credited,
    /// The VAT that the accountant entered in the same operation.
    by_hand: Amount,
    /// The operation booked the VAT itself.
    booked: bool,
}

/// The finding of the operation `doc` for `deal`. An operation that enters the VAT apart belongs to
/// the crediting of its month with the same VAT; the rest goes to the creditings of the deal from
/// the earliest one, so one entry does not hide two of them.
fn judged(ctx: &CheckCtx<'_>, doc: &Document, deal: BuyerDeal) -> Result<Option<Finding>> {
    let creditings = creditings(ctx, &doc.org, deal)?;
    let (Some(first), Some(at)) = (
        creditings.first(),
        creditings.iter().position(|c| c.doc.id == doc.id),
    ) else {
        return Ok(None);
    };
    let mut apart = entered_apart(ctx, first.doc.date, &doc.org, deal)?;

    let mut judged = Vec::new();
    for (i, crediting) in creditings.iter().enumerate() {
        let (left, vat) = if crediting.booked {
            (None, crediting.c.vat)
        } else {
            let left = Uncharged::of(ctx, crediting, &creditings[i + 1..])?;
            let vat = left.vat(&crediting.c, left.amount);
            (Some(left), vat)
        };
        judged.push(Judged {
            left,
            vat: (vat - crediting.by_hand).max_of(Amount::ZERO),
            entered: Amount::ZERO,
            by: None,
        });
    }
    for (other, vat) in &mut apart {
        let of_month = judged.iter_mut().zip(&creditings).find(|(j, c)| {
            j.by.is_none() && j.vat == *vat && Period::of(c.doc.date) == Period::of(other.date)
        });
        if let Some((j, _)) = of_month.filter(|_| vat.is_positive()) {
            j.entered = std::mem::replace(vat, Amount::ZERO);
            j.by = Some(other.clone());
        }
    }
    for j in &mut judged {
        let (taken, by) = take(&mut apart, j.vat - j.entered);
        j.entered += taken;
        j.by = j.by.take().or(by);
    }

    let (crediting, j) = (&creditings[at], judged.swap_remove(at));
    match (j.left, j.by) {
        (None, by) => Ok(by.map(|by| charged_twice(&crediting.c, &by, j.entered))),
        (Some(left), _) if j.vat > j.entered => {
            not_charged(ctx, crediting, &left, crediting.by_hand + j.entered).map(Some)
        }
        (Some(_), _) => Ok(None),
    }
}

/// A crediting against the VAT entered apart.
struct Judged {
    /// `None` when the operation booked the VAT itself.
    left: Option<Uncharged>,
    /// The VAT of the crediting that its own rows do not enter.
    vat: Amount,
    /// What other operations entered of it, and the first of them.
    entered: Amount,
    by: Option<Document>,
}

/// Takes up to `vat` of the VAT entered apart, the earliest first: what was taken and the first
/// operation it was taken from.
fn take(apart: &mut [(Document, Amount)], vat: Amount) -> (Amount, Option<Document>) {
    let (mut taken, mut from) = (Amount::ZERO, None);
    for (doc, left) in apart {
        let part = (*left).min_of(vat - taken);
        if part.is_positive() {
            *left -= part;
            taken += part;
            from.get_or_insert_with(|| doc.clone());
        }
    }
    (taken, from)
}

/// The operations that credit the money of `deal`, in the order of the books.
fn creditings(ctx: &CheckCtx<'_>, org: &Id, deal: BuyerDeal) -> Result<Vec<Crediting>> {
    let key = RegKey::of(deal.counterparty.id())
        .eq("direction", vat::OUT)
        .eq("contract", deal.contract.id());
    let mut booked = BTreeSet::new();
    for m in ctx
        .read
        .key_movements(vat::VAT_EVENTS, org, &key, None, None)?
    {
        if is_booked(&m)? {
            booked.insert(m.recorder_id);
        }
    }

    let advances = EntrySides {
        of_deal: crate::acc::OTHER_SETTLEMENTS.code(),
        dr: None,
        cr: crate::acc::OTHER_SETTLEMENTS.code(),
    };
    let mut out = Vec::new();
    for doc in operations(ctx, org, None, advances, deal)? {
        for (c, by_hand) in credited::of_operation(&ctx.read, &doc)? {
            if c.deal == deal {
                out.push(Crediting {
                    booked: booked.contains(&doc.id),
                    doc: doc.clone(),
                    c,
                    by_hand,
                });
            }
        }
    }
    Ok(out)
}

/// The operations that enter the VAT of an advance of `deal` apart from its crediting, from the
/// month of the first crediting `since`.
fn entered_apart(
    ctx: &CheckCtx<'_>,
    since: kernel::Date,
    org: &Id,
    deal: BuyerDeal,
) -> Result<Vec<(Document, Amount)>> {
    let from = Period::of(since).first_day();
    let vat_of_advance = EntrySides {
        of_deal: liability::ADVANCE_VAT,
        dr: Some(liability::ADVANCE_VAT),
        cr: crate::acc::TAXES.code(),
    };
    let mut out = Vec::new();
    for doc in operations(ctx, org, Some(from), vat_of_advance, deal)? {
        let vat = credited::vat_apart(&ctx.read, &doc, deal)?;
        out.push((doc, vat));
    }
    Ok(out)
}

/// The accounts of an entry to look for.
struct EntrySides<'a> {
    /// The account that carries the deal.
    of_deal: &'a str,
    /// Any debit when `None`.
    dr: Option<&'a str>,
    cr: &'a str,
}

/// The manual operations with an entry of `deal` on the accounts `sides`, in the order of the books.
fn operations(
    ctx: &CheckCtx<'_>,
    org: &Id,
    from: Option<kernel::Date>,
    sides: EntrySides<'_>,
    deal: BuyerDeal,
) -> Result<Vec<Document>> {
    let entries = ctx.read.gl_entries(&EntryQuery {
        org: Some(*org),
        from,
        account: Some(sides.of_deal.to_string()),
        sub_filter: [
            Some(deal.counterparty.to_string()),
            Some(deal.contract.to_string()),
            None,
        ],
        dr: sides.dr.map(str::to_string),
        cr: Some(sides.cr.to_string()),
        ..Default::default()
    })?;
    let recorders: BTreeSet<Id> = entries.iter().map(|e| e.recorder_id).collect();
    let mut out = Vec::new();
    for id in recorders {
        if let Some(doc) = ctx.read.document_opt(&id)?
            && doc.doc_type == MANUAL_OPERATION
        {
            out.push(doc);
        }
    }
    out.sort_by_key(Document::moment);
    Ok(out)
}

/// The VAT that both the program and the operation `other` have charged.
fn charged_twice(c: &Credited, other: &Document, vat: Amount) -> Finding {
    let (counterparty, contract) = (c.deal.counterparty.id(), c.deal.contract.id());
    let of = format!(
        "«Ручна операція» {} від {}",
        other.number,
        kernel::format_date_ua(other.date)
    );
    Finding::new(format!(
        "ПДВ {} із зарахованої переплати нараховано двічі: датою зарахування і ще раз документом {of}",
        money(vat),
    ))
    .key(super::links::value(&Key { counterparty, contract }))
    .magnitude(vat.decimal())
    .cause("Програма тепер сама нараховує ПДВ датою зарахування, а раніше його вводили вручну")
    .fix(format!(
        "Якщо це той самий ПДВ, скасуйте проведення документа {of}"
    ))
    .details(super::links::value(&Details {
        counterparty,
        contract,
        amount: c.gross(),
        vat,
    }))
}

/// The credited money without its VAT.
struct Uncharged {
    /// What was neither shipped nor refunded by the end of the month of the crediting.
    amount: Amount,
    /// What is still owed now.
    open: Amount,
    /// A later operation credited money of the deal with its VAT.
    again: bool,
}

impl Uncharged {
    /// `later` are the creditings after it: a shipment, a refund and a new crediting take the
    /// earliest money first, so what is owed belongs to those without their VAT from the last one.
    fn of(ctx: &CheckCtx<'_>, crediting: &Crediting, later: &[Crediting]) -> Result<Self> {
        let again = later.iter().any(|l| l.booked);
        let later: Amount = later
            .iter()
            .filter(|l| !l.booked)
            .map(|l| l.c.gross())
            .sum();
        let (doc, deal) = (&crediting.doc, crediting.c.deal);
        let owed_at = |day: kernel::Date| -> Result<Amount> {
            Ok(cover::replay(
                &ctx.read,
                &doc.org,
                vat::OUT,
                deal.counterparty,
                deal.contract,
                MomentBound::end_of_day(day),
            )?
            .owed())
        };
        let amount = crediting
            .c
            .gross()
            .min_of(owed_at(Period::of(doc.date).last_day())?);
        let open = amount.min_of((owed_at(OPEN_END)? - later).max_of(Amount::ZERO));
        Ok(Uncharged {
            amount: if again { open } else { amount },
            open,
            again,
        })
    }

    fn vat(&self, c: &Credited, amount: Amount) -> Amount {
        liability::share(c.vat, amount, c.gross())
    }
}

/// The finding of a crediting whose VAT nobody charged on its date, less `entered` by hand.
fn not_charged(
    ctx: &CheckCtx<'_>,
    crediting: &Crediting,
    left: &Uncharged,
    entered: Amount,
) -> Result<Finding> {
    let (doc, c, deal) = (&crediting.doc, &crediting.c, crediting.c.deal);
    // The money whose VAT is not charged: 100.00 entered of 300.00 leave 1 200.00 of 1 800.00.
    let uncovered = |of: Amount| {
        let vat = left.vat(c, of) - entered;
        if entered.is_zero() || !vat.is_positive() {
            (of, vat)
        } else {
            (liability::share(c.gross(), vat, c.vat), vat)
        }
    };
    let (amount, sum) = uncovered(left.amount);
    let (open, open_vat) = uncovered(left.open);

    let fix = if acts_on(&ctx.read, &doc.org, &OVERPAYMENT_CREDITED_BY_HAND, doc.date)? {
        "Перепроведіть цю операцію й документи після неї: «Журнал документів» → «Перепровести за період…». Програма нарахує ПДВ датою операції, а відвантаження його вже не повторить".to_string()
    } else if open_vat.is_positive() {
        format!(
            "Місяць закрито або декларацію з ПДВ за нього подано, тому операція не змінюється. Проведіть у поточному місяці «Ручну операцію» Дт 681 Кт 681 на {} з тим самим покупцем і договором: програма нарахує ПДВ її датою. Дт 361 Кт 681 не повторюйте. Цей ПДВ має потрапити до декларацій один раз: якщо подаєте уточнюючий розрахунок за місяць зарахування (п. 50.1 ПКУ), зменште на нього місяць, у якому його нараховано{}",
            money(open),
            if left.again {
                ". Якщо саме цю переплату ви вже зарахували вдруге, більше нічого не робіть"
            } else {
                ""
            }
        )
    } else {
        "Переплату вже відвантажено або повернуто, тому проводок не треба: ПДВ поставки нараховано датою відвантаження. Перевірте, чи не потрібен уточнюючий розрахунок за місяць зарахування (п. 50.1 ПКУ)".to_string()
    };
    let (counterparty, contract) = (deal.counterparty.id(), deal.contract.id());
    Ok(
        Finding::new(format!(
            "Переплату {} покупця «{}» зараховано в оплату майбутньої поставки, а ПДВ {} датою зарахування не нараховано",
            money(amount),
            ctx.name(&counterparty.to_string()),
            money(sum),
        ))
        .key(super::links::value(&Key { counterparty, contract }))
        .magnitude(sum.decimal())
        .cause("Зарахована переплата стає авансом, тобто першою подією, а попередня версія програми нараховувала ПДВ лише датою відвантаження")
        .fix(fix)
        .details(super::links::value(&Details { counterparty, contract, amount, vat: sum })),
    )
}
