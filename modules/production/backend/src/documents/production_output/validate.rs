//! Checks «Звіт виробництва» (all errors at once, 1001): products and by-products, services, the
//! warehouses, the backflush materials and the returnable waste.

use module_sdk_ledger::analytics::object::{AnalyticObject, cost_object_card};
use module_sdk_ledger::core_catalogs::ItemKind;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, DocInvariants, Ref, TableId, TypedRow};

use super::model::{
    BackflushLine, ProductLine, ProductLineDraft, ProductionOutput, ProductionOutputHeader,
    ServiceLine, WasteLine,
};
use super::{MATERIALS, PRODUCTS, SERVICES, WASTE, main_product, material_keys};
use crate::documents::common::{
    MaterialLine, check_division, check_materials, check_product, path, row_msg,
};
use crate::model::catalogs::prod_bom::BomData;
use crate::model::fields;

/// The invariants of «Звіт виробництва» (`module_sdk_ledger::typed::DocInvariants`): they report
/// every error of the document at once.
impl DocInvariants for ProductionOutput {
    type Reading = DocDraft<ProductionOutput>;

    fn check_reads(
        draft: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        draft.strict_problems()?;
        let field = ProductionOutputHeader::F.division.name();
        check_division(ctx, &draft.doc, field, draft.header.division, errors)?;
        if draft.tables.products.is_empty() && draft.tables.services.is_empty() {
            errors.push(FieldError::new(
                PRODUCTS.name(),
                "Додайте випущену продукцію або виконані роботи (послуги)",
            ));
        }
        if let Some(text) = not_a_cost_object(ctx, draft.header.job_object)? {
            let field = ProductionOutputHeader::F.job_object.name();
            errors.push(FieldError::new(field, text));
        }
        check_products(draft, ctx, errors)?;
        check_services(draft, ctx, errors)?;
        check_warehouses(draft, errors);
        check_backflush(draft, ctx, errors)?;
        check_waste(draft, ctx, errors)
    }
}

/// An error of a field of a table row, with the row named in the message.
fn row_error<R, O>(table: TableId<R, O>, row: usize, field: &str, message: &str) -> FieldError {
    FieldError::new(
        path(table.name(), row, field),
        row_msg(table.label(), row, message),
    )
}

fn check_products(
    draft: &DocDraft<ProductionOutput>,
    ctx: &dyn PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = ProductLine::F;
    for (i, row) in draft.tables.products.iter().enumerate() {
        let by_product = row.by_product == Some(true);
        check_product(
            ctx,
            &path(PRODUCTS.name(), i, f.item.name()),
            Some((PRODUCTS.label(), i)),
            row.item,
            if by_product {
                fields::BYPRODUCT_KINDS
            } else {
                fields::PRODUCT_KINDS
            },
            errors,
        )?;
        if !row.qty.is_some_and(|qty| qty.is_positive()) {
            errors.push(row_error(
                PRODUCTS,
                i,
                f.qty.name(),
                "кількість має бути більшою за нуль",
            ));
        }
        if by_product {
            check_by_product(draft, i, row, errors);
        } else if row.by_product_value.is_some_and(|value| !value.is_zero()) {
            errors.push(row_error(
                PRODUCTS,
                i,
                f.by_product_value.name(),
                "оцінку заповнюють лише для супутньої продукції",
            ));
        }
        if let Some(bom) = row.bom
            && let Some(spec) = ctx.catalog_item_opt(&bom.id())?
            && spec.data.read(BomData::F.product)? != row.item
        {
            errors.push(row_error(
                PRODUCTS,
                i,
                f.bom.name(),
                &format!("специфікація «{}» складена для іншого продукту", spec.name),
            ));
        }
    }
    Ok(())
}

/// A by-product has a value and reduces the cost of another product.
fn check_by_product(
    draft: &DocDraft<ProductionOutput>,
    i: usize,
    row: &ProductLineDraft,
    errors: &mut Vec<FieldError>,
) {
    let f = ProductLine::F;
    if !row
        .by_product_value
        .is_some_and(|value| value.is_positive())
    {
        errors.push(row_error(
            PRODUCTS,
            i,
            f.by_product_value.name(),
            "оцініть супутню продукцію: сума має бути більшою за нуль (НП(С)БО 16 п. 11)",
        ));
    }
    match main_product(&draft.tables.products, row.main_product) {
        None => errors.push(row_error(
            PRODUCTS,
            i,
            f.main_product.name(),
            "вкажіть основний продукт, собівартість якого зменшує супутня продукція",
        )),
        Some(main) if Some(main) == row.item => errors.push(row_error(
            PRODUCTS,
            i,
            f.main_product.name(),
            "супутня продукція не може зменшувати собівартість самої себе",
        )),
        Some(_) => {}
    }
}

fn check_services(
    draft: &DocDraft<ProductionOutput>,
    ctx: &dyn PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = ServiceLine::F;
    for (i, row) in draft.tables.services.iter().enumerate() {
        check_product(
            ctx,
            &path(SERVICES.name(), i, f.item.name()),
            Some((SERVICES.label(), i)),
            row.item,
            &[ItemKind::Service],
            errors,
        )?;
        if !row.qty.is_some_and(|qty| qty.is_positive()) {
            errors.push(row_error(
                SERVICES,
                i,
                f.qty.name(),
                "кількість має бути більшою за нуль",
            ));
        }
        if let Some(text) = not_a_cost_object(ctx, row.cost_object)? {
            errors.push(row_error(SERVICES, i, f.cost_object.name(), &text));
        }
    }
    Ok(())
}

/// Why `object` cannot collect costs; `None` when it can or none is chosen.
fn not_a_cost_object(
    ctx: &dyn PostingReads,
    object: Option<Ref<AnalyticObject>>,
) -> Result<Option<String>> {
    let Some(object) = object else {
        return Ok(None);
    };
    Ok(cost_object_card(ctx, object)?
        .filter(|card| !card.may_be_cost_object)
        .map(|card| {
            format!(
                "«{}» не може бути об'єктом витрат: у його виді аналітики немає позначки «Може бути об'єктом витрат»",
                card.name
            )
        }))
}

fn check_warehouses(draft: &DocDraft<ProductionOutput>, errors: &mut Vec<FieldError>) {
    let (header, tables) = (&draft.header, &draft.tables);
    let f = ProductionOutputHeader::F;
    let receives = !tables.products.is_empty() || !tables.waste.is_empty();
    if receives && header.warehouse.is_none() {
        errors.push(FieldError::new(
            f.warehouse.name(),
            "Вкажіть склад, на який надходить продукція (відходи)",
        ));
    }
    if tables.materials.is_empty() {
        return;
    }
    if header.backflush != Some(true) {
        errors.push(FieldError::new(
            f.backflush.name(),
            "Таблицю «Списано матеріалів за нормами» заповнено: увімкніть списання матеріалів у цьому документі або очистьте таблицю",
        ));
    }
    if header.materials_warehouse.is_none() {
        errors.push(FieldError::new(
            f.materials_warehouse.name(),
            "Вкажіть склад, з якого списуються матеріали",
        ));
    }
}

fn check_backflush(
    draft: &DocDraft<ProductionOutput>,
    ctx: &dyn PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let materials = &draft.tables.materials;
    let lines: Vec<MaterialLine> = materials.iter().map(MaterialLine::from).collect();
    check_materials(
        ctx,
        &lines,
        MATERIALS.name(),
        MATERIALS.label(),
        material_keys(),
        None,
        errors,
    )?;
    for (i, row) in materials.iter().enumerate() {
        if main_product(&draft.tables.products, row.product).is_none() {
            errors.push(row_error(
                MATERIALS,
                i,
                BackflushLine::F.product.name(),
                "вкажіть продукт, на який списано матеріал",
            ));
        }
    }
    Ok(())
}

fn check_waste(
    draft: &DocDraft<ProductionOutput>,
    ctx: &dyn PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = WasteLine::F;
    for (i, row) in draft.tables.waste.iter().enumerate() {
        check_product(
            ctx,
            &path(WASTE.name(), i, f.item.name()),
            Some((WASTE.label(), i)),
            row.item,
            fields::WASTE_KINDS,
            errors,
        )?;
        if !row.qty.is_some_and(|qty| qty.is_positive()) {
            errors.push(row_error(
                WASTE,
                i,
                f.qty.name(),
                "кількість має бути більшою за нуль",
            ));
        }
        if row.price.is_some_and(|price| price.is_negative()) {
            errors.push(row_error(
                WASTE,
                i,
                f.price.name(),
                "ціна не може бути від'ємною",
            ));
        }
        if main_product(&draft.tables.products, row.product).is_none() {
            errors.push(row_error(
                WASTE,
                i,
                f.product.name(),
                "вкажіть продукт, від якого отримано відходи",
            ));
        }
    }
    Ok(())
}
