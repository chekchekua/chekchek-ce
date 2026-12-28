//! The checks of a write-off: the store (at sale prices), the count, the rows, the culpable person
//! and the amount to recover, and natural loss within the norms of the groups (п. 5–7 Інструкції до
//! наказу № 88).

use module_sdk_ledger::kernel::format_amount_ua;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, DocInvariants, FieldSet};

use super::natural_loss::{NormCalc, line_norm, natural_loss};
use super::{
    LossKind, OffLine, Reason, RetailWriteoff, WriteoffHeader, WriteoffLine, WriteoffTables,
    off_lines,
};
use crate::documents::common::{
    GOODS_LABEL, check_store_item, item_info, path, row_msg, store_field_name, store_for_validation,
};
use crate::documents::retail_inventory::InventoryHeader;
use crate::documents::retail_regrading_offset::shortage_left;
use crate::model::catalogs::Store;
use crate::model::policy::RetailPolicy;

/// A goods row as it is typed.
type LineDraft = <WriteoffLine as FieldSet>::Draft;

/// The invariants of «Списання товарів у роздробі» (`module_sdk_ledger::typed::DocInvariants`).
impl DocInvariants for RetailWriteoff {
    type Reading = DocDraft<RetailWriteoff>;

    fn check_reads(
        draft: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        draft.strict_problems()?;
        let doc = &draft.doc;
        let store = store_for_validation(ctx, doc, draft.header.store.store, errors)?;
        if let Some(store) = &store
            && let Err(Error::Validation { messages }) =
                store.require_sale_prices(store_field_name())
        {
            errors.extend(messages);
        }
        // The person who keeps the goods gives the receipt and signs apart (Положення № 879 розд. II
        // п. 2.4).
        module_sdk_ledger::people::check_commission(
            WriteoffTables::F.commission,
            &draft.tables.commission,
            store.as_ref().and_then(|store| store.responsible),
            errors,
        );
        let count = match draft.header.inventory {
            Some(count) => ctx.document_opt(&count.id())?,
            None => None,
        };
        if let Some(count) = &count {
            check_count(doc, count, store.as_ref(), errors);
        }

        let rows = &draft.tables.goods;
        if rows.is_empty() {
            errors.push(FieldError::new(
                WriteoffTables::F.goods.name(),
                "Додайте хоча б один рядок товарів",
            ));
        }
        let itemised = store.as_ref().is_none_or(|store| store.item_accounting);
        for (i, row) in rows.iter().enumerate() {
            if itemised {
                check_goods(ctx, i, row, errors)?;
            } else {
                check_value(i, row, errors);
            }
            check_recovery(i, row, errors);
            if row.kind == Some(LossKind::NaturalLoss) {
                check_natural_loss_row(i, count.is_some(), draft.header.reason, errors);
            }
        }
        if !errors.is_empty() {
            return Ok(());
        }

        let Some(store) = store else { return Ok(()) };
        // The quantity taken by a regrading offset of the count is not written off: natural loss
        // applies after the offset (Положення № 879, розд. IV п. 4 абз. 4).
        if let Some(count) = &count
            && store.item_accounting
        {
            offset_taken(ctx, count, &doc.id, &store, rows, errors)?;
        }
        // Collects all field errors together: a quantity over what is left of the shortage does not
        // hide the checks of a row's kind and of a group's norm.
        within_norms(ctx, doc, &store, errors)
    }
}

/// An error of a field of a goods row, with the row named in the message.
fn row_error(row: usize, field: impl AsRef<str>, message: &str) -> FieldError {
    FieldError::new(
        path(WriteoffTables::F.goods, row, field),
        row_msg(GOODS_LABEL, row, message),
    )
}

/// The count of the write-off: not later than it, and of the same store.
fn check_count(
    doc: &Document,
    count: &Document,
    store: Option<&Store>,
    errors: &mut Vec<FieldError>,
) {
    let field = WriteoffHeader::F.inventory.name();
    if count.date > doc.date {
        errors.push(FieldError::new(
            field,
            "Інвентаризація пізніша за дату списання",
        ));
    }
    if store.is_some_and(|store| {
        // saturate(input): `check_reads` reads a form, a card or a draft before it is saved; the
        // generic check on save reports a malformed field
        InventoryHeader::read_draft(&count.header).value.store.store != Some(store.id)
    }) {
        errors.push(FieldError::new(
            field,
            "Інвентаризацію проведено в іншому магазині",
        ));
    }
}

/// The goods and the quantity of a row of a store with item accounting.
fn check_goods(
    ctx: &dyn PostingReads,
    i: usize,
    row: &LineDraft,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = WriteoffLine::F;
    let goods = WriteoffTables::F.goods;
    match row.item {
        Some(item) => check_store_item(
            ctx,
            item,
            path(goods, i, f.item),
            |message| row_msg(GOODS_LABEL, i, message),
            errors,
        )?,
        None => errors.push(row_error(i, f.item, "не заповнено поле «Номенклатура»")),
    }
    if !row.qty.is_some_and(|qty| qty.is_positive()) {
        errors.push(row_error(i, f.qty, "кількість має бути більшою за нуль"));
    }
    Ok(())
}

/// The sales value of a row of a store without item accounting.
fn check_value(i: usize, row: &LineDraft, errors: &mut Vec<FieldError>) {
    if !row.sale.is_some_and(|sale| sale.is_positive()) {
        errors.push(row_error(
            i,
            WriteoffLine::F.sale,
            "вкажіть суму нестачі в цінах продажу",
        ));
    }
}

/// The culpable person and the amount to recover, by the kind of the loss.
fn check_recovery(i: usize, row: &LineDraft, errors: &mut Vec<FieldError>) {
    let f = WriteoffLine::F;
    // saturate: a blank amount to recover means none; only a negative one is rejected
    let recovery = row.recovery_amount.unwrap_or_default();
    if recovery.is_negative() {
        errors.push(row_error(
            i,
            f.recovery_amount,
            "сума до відшкодування не може бути від'ємною",
        ));
    }
    if row.kind == Some(LossKind::Culpable) && row.culpable_person.is_none() {
        errors.push(row_error(
            i,
            f.culpable_person,
            "для нестачі з вини працівника вкажіть винну особу",
        ));
    }
    let recovers = match row.kind {
        Some(LossKind::Culpable | LossKind::Spoilage) | None => true,
        Some(LossKind::NaturalLoss | LossKind::Unknown) => false,
    };
    if !recovers && recovery.is_positive() {
        errors.push(row_error(
            i,
            f.recovery_amount,
            "суму до відшкодування вказують лише для нестачі з вини працівника або для псування з винною особою",
        ));
    }
    if row.kind == Some(LossKind::Spoilage)
        && recovery.is_positive()
        && row.culpable_person.is_none()
    {
        errors.push(row_error(
            i,
            f.culpable_person,
            "для псування із сумою до відшкодування вкажіть винну особу",
        ));
    }
}

/// Natural loss is written off only for a shortage that a count found.
fn check_natural_loss_row(
    i: usize,
    counted: bool,
    reason: Option<Reason>,
    errors: &mut Vec<FieldError>,
) {
    let field = WriteoffLine::F.kind;
    if !counted {
        errors.push(row_error(
            i,
            field,
            "Природний убуток списується лише за результатами інвентаризації (п. 5 Інструкції № 88)",
        ));
    }
    if reason == Some(Reason::Spoilage) {
        errors.push(row_error(
            i,
            field,
            "природний убуток списують лише при нестачі, а не при псуванні",
        ));
    }
}

/// Natural loss must stay within the norms of the groups.
fn within_norms(
    ctx: &dyn PostingReads,
    doc: &Document,
    store: &Store,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
    let lines = off_lines(ctx, doc, store, &policy)?;
    let natural: Vec<&OffLine> = lines
        .iter()
        .filter(|line| line.kind == LossKind::NaturalLoss)
        .collect();
    if natural.is_empty() {
        return Ok(());
    }

    // saturate: a write-off without a count has no calculation; its rows of natural loss are
    // rejected above
    let calcs = natural_loss(ctx, doc, store, &lines)?.unwrap_or_default();
    let mut by_norm: Vec<Amount> = vec![Amount::ZERO; calcs.len()];
    for line in natural {
        match line_norm(ctx, &calcs, line)? {
            Some(norm) => by_norm[norm] += line.sale,
            None => {
                let packaged = match line.item {
                    Some(item) => item_info(ctx, item)?.packaged,
                    None => false,
                };
                errors.push(row_error(
                    line.row,
                    WriteoffLine::F.kind,
                    if packaged {
                        "штучні й фасовані товари не підлягають природному убутку (п. 7 Інструкції № 88)"
                    } else {
                        "для товару не встановлено норму природного убутку: він не входить у групу жодної норми"
                    },
                ));
            }
        }
    }
    for (calc, amount) in calcs.iter().zip(by_norm) {
        if amount > calc.applied {
            errors.push(FieldError::new(
                WriteoffTables::F.goods.name(),
                over_the_norm(ctx, calc, amount)?,
            ));
        }
    }
    Ok(())
}

fn over_the_norm(ctx: &dyn PostingReads, calc: &NormCalc, amount: Amount) -> Result<String> {
    let elsewhere = if calc.used_elsewhere.is_positive() {
        format!(
            ", уже списано іншими документами за цією інвентаризацією {}",
            format_amount_ua(calc.used_elsewhere)
        )
    } else {
        String::new()
    };
    Ok(format!(
        "Природний убуток групи «{}» ({}) більший за допустимий у межах норми ({}): \
         норма {} % від товарообороту {}, фактична нестача {}{elsewhere}. Скористайтеся «Розрахувати природний убуток»",
        ctx.repr(&calc.norm.group.to_string())?,
        format_amount_ua(amount),
        format_amount_ua(calc.applied),
        calc.norm
            .percent
            .value()
            .normalize()
            .to_string()
            .replace('.', ","),
        format_amount_ua(calc.turnover),
        format_amount_ua(calc.shortage),
    ))
}

/// Checks the rows of a count's write-off against the shortage left after the count's regrading
/// offsets and its other posted write-offs: writing off more of an item than that is an error on
/// the quantity of the item's first row.
fn offset_taken(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    count: &Document,
    doc_id: &Id,
    store: &crate::model::catalogs::Store,
    rows: &[<WriteoffLine as module_sdk_ledger::typed::FieldSet>::Draft],
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    // What the documents of the count took, of any date, this write-off aside.
    let took = module_sdk_ledger::typed::Taken::of(
        ctx,
        module_sdk_ledger::typed::AnyDocRef(count.id),
        doc_id,
    )?;
    let left = shortage_left(ctx, count, store, took.docs()?)?;
    let mut by_item: Vec<(
        module_sdk_ledger::typed::Ref<module_sdk_ledger::kinds::Item>,
        usize,
        Qty,
    )> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let Some(item) = row.item else { continue };
        // saturate: a row without a quantity is refused before this check
        let qty = row.qty.unwrap_or_default();
        match by_item.iter_mut().find(|(it, _, _)| *it == item) {
            Some(e) => e.2 += qty,
            None => by_item.push((item, i, qty)),
        }
    }
    let f = WriteoffLine::F;
    for (item, first, qty) in by_item {
        let Some(l) = left.get(&item) else { continue };
        if !(l.offset + l.written).is_positive() || qty <= l.rest {
            continue;
        }
        let name = ctx.repr(&item.id().to_string())?;
        // What took the shortage: the offset of the regrading and the write-offs already posted on
        // the count.
        let mut why: Vec<String> = Vec::new();
        if l.offset.is_positive() {
            why.push(format!(
                "{} зараховано заліком пересортиці (Положення № 879, розд. IV п. 4 абз. 4: природний убуток — після заліку)",
                module_sdk_ledger::format::qty(l.offset)
            ));
        }
        if l.written.is_positive() {
            why.push(format!(
                "{} уже списано іншими документами",
                module_sdk_ledger::format::qty(l.written)
            ));
        }
        errors.push(FieldError::new(
            path(WriteoffTables::F.goods, first, f.qty),
            row_msg(
                GOODS_LABEL,
                first,
                &format!(
                    "з нестачі «{name}» за інвентаризацією {}: {}; списати можна лише решту — {}",
                    count.number,
                    why.join(", "),
                    module_sdk_ledger::format::qty(l.rest)
                ),
            ),
        ));
    }
    Ok(())
}
