//! The checks of the chosen values when an object is saved.

use super::*;

#[expect(
    clippy::too_many_arguments,
    reason = "the separate inputs of one step; grouping them is a separate refactor"
)]
fn validate_fields(
    cache: &Cache<'_>,
    fields: &[FieldMeta],
    scope: &Scope<'_>,
    values: &Row,
    prefix: &str,
    row_label: Option<&str>,
    as_errors: bool,
    errors: &mut Vec<FieldError>,
    warnings: &mut Vec<FieldError>,
) -> Result<()> {
    for f in fields {
        // A cost address with its parts: the parts are the fields of the address (its account, its
        // values by kind), checked over the address as a separate row.
        if f.kind == FieldKind::CostAddress
            && !f.parts.is_empty()
            && !f.read_only
            && scope.visible(f)
        {
            let flat = address_row(&f.name, values);
            let inner = Scope {
                ctx: scope.ctx,
                header: scope.header,
                row: Some((&flat, &f.parts)),
                fields: &f.parts,
            };
            validate_fields(
                cache,
                &f.parts,
                &inner,
                &flat,
                &format!("{prefix}{}.", f.name),
                row_label,
                as_errors,
                errors,
                warnings,
            )?;
            continue;
        }
        // The module fills read-only fields from another field (the tax rows of payroll from the
        // accrual rows). The source is checked, so a second message would only repeat it, and the
        // accountant cannot change these fields anyway.
        if !matches!(f.kind, FieldKind::Ref | FieldKind::Account)
            || f.read_only
            || !scope.visible(f)
        {
            continue;
        }
        let Some(v) = values.get(&f.name).filter(|v| !blank(v)) else {
            continue;
        };
        if f.choice.is_empty() && f.kind == FieldKind::Account {
            continue;
        }
        for viol in violations(cache, f, scope, v, true)? {
            let message = match row_label {
                Some(l) => format!("{l}: {}", lowercase_first(&viol.message)),
                None => viol.message,
            };
            let path = format!("{prefix}{}", f.name);
            // A rejection is an error of the field; a warning is a notice from the platform notice
            // catalogue (there is no warning without a code).
            let (e, out) = if viol.strict && as_errors {
                (FieldError::new(path, message), &mut *errors)
            } else {
                (
                    crate::notice::Notice::new(
                        crate::platform::notices::PlatformNotice::ChoiceConditionUnmet,
                        message,
                    )
                    .at(path)
                    .into_field_error(),
                    &mut *warnings,
                )
            };
            if !out.iter().any(|o| o.field == e.field) {
                out.push(e);
            }
        }
    }
    Ok(())
}

/// The cost address `name` of `values` as a row of its parts: `account` and `analytics.<код виду>`
/// ([`crate::meta::address_part_name`]). A form of the client may give the parts flat
/// (`<name>.account`, `<name>.analytics.<код>`), and those are taken as well.
pub(super) fn address_row(name: &str, values: &Row) -> Row {
    let mut out = Row::new();
    if let Some(Value::Object(a)) = values.get(name) {
        if let Some(v) = a.get(crate::meta::ADDRESS_ACCOUNT) {
            out.insert(crate::meta::ADDRESS_ACCOUNT.to_string(), v.clone());
        }
        if let Some(Value::Object(block)) = a.get("analytics") {
            for (kind, v) in block {
                out.insert(crate::meta::address_part_name(kind), v.clone());
            }
        }
    }
    let flat = format!("{name}.");
    for (k, v) in values {
        if let Some(part) = k.strip_prefix(&flat) {
            out.insert(part.to_string(), v.clone());
        }
    }
    out
}

/// The address field and its part named by `name` (`expense.analytics.expense_item`) among
/// `fields`.
pub(super) fn address_part<'a>(
    fields: &'a [FieldMeta],
    name: &str,
) -> Option<(&'a FieldMeta, &'a FieldMeta)> {
    let (address, part) = name.split_once('.')?;
    let a = fields
        .iter()
        .find(|f| f.name == address && f.kind == FieldKind::CostAddress)?;
    a.parts.iter().find(|p| p.name == part).map(|p| (a, p))
}

/// Save-time checks: strict violations → `errors` when `as_errors`, else → `warnings`;
/// soft ones always → `warnings`. One message per field (the first broken condition).
pub fn validate_document(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    as_errors: bool,
    errors: &mut Vec<FieldError>,
    warnings: &mut Vec<FieldError>,
) -> Result<()> {
    let app = ctx.app();
    let Some(meta) = app.document_meta(&doc.doc_type) else {
        return Ok(());
    };
    let cache = Cache::new(ctx);
    let context = Context::of_document(doc);
    let scope = Scope {
        ctx: context,
        header: &doc.header,
        row: None,
        fields: &meta.fields,
    };
    validate_fields(
        &cache,
        &meta.fields,
        &scope,
        &doc.header,
        "",
        None,
        as_errors,
        errors,
        warnings,
    )?;
    for t in &meta.tables {
        for (i, row) in doc.rows(&t.name).iter().enumerate() {
            let scope = Scope {
                ctx: context,
                header: &doc.header,
                row: Some((row, &t.fields)),
                fields: &t.fields,
            };
            validate_fields(
                &cache,
                &t.fields,
                &scope,
                row,
                &format!("{}[{i}].", t.name),
                Some(&row_label(&t.label, i)),
                as_errors,
                errors,
                warnings,
            )?;
        }
    }
    Ok(())
}

/// Whether the header field `field` of `doc` is shown and `value` satisfies its strict conditions
/// (the soft ones are hints). A rule that fills a blank field itself checks this before it puts a
/// value (`crate::meta::FieldMeta::fill_on_save`), so that it never puts one that posting would
/// reject.
pub fn header_value_fits(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    field: &str,
    value: &Value,
) -> Result<bool> {
    let Some(meta) = ctx.app().document_meta(&doc.doc_type) else {
        return Ok(false);
    };
    let Some(f) = meta.fields.iter().find(|f| f.name == field) else {
        return Ok(false);
    };
    let cache = Cache::new(ctx);
    let scope = Scope {
        ctx: Context::of_document(doc),
        header: &doc.header,
        row: None,
        fields: &meta.fields,
    };
    if !scope.visible(f) {
        return Ok(false);
    }
    Ok(violations(&cache, f, &scope, value, true)?
        .iter()
        .all(|v| !v.strict))
}

/// Save-time checks of a catalog item (paths `data.<field>`, `data.<table>[i].<field>`):
/// strict violations are errors, soft ones warnings. Groups are not checked.
pub fn validate_catalog_item(
    ctx: &ReadCtx<'_>,
    item: &CatalogItem,
    errors: &mut Vec<FieldError>,
    warnings: &mut Vec<FieldError>,
) -> Result<()> {
    let app = ctx.app();
    if item.is_group {
        return Ok(());
    }
    // A card of a type no module of the build declares (a module over the books it lacks): read as
    // stored, no parameters of choice to check.
    if app.catalog_meta(&item.catalog_type).is_none() {
        return Ok(());
    }
    let form = form_meta(app, &ChoiceForm::Catalog(item.catalog_type.clone()))?;
    let cache = Cache::new(ctx);
    let mut header = item.data.clone();
    let tables = take_tables(&form, &mut header);
    let context = Context::of_catalog(&form, &header, item.org, app.today());
    let scope = Scope {
        ctx: context,
        header: &header,
        row: None,
        fields: form.header,
    };
    validate_fields(
        &cache,
        form.header,
        &scope,
        &header,
        "data.",
        None,
        true,
        errors,
        warnings,
    )?;
    for t in form.tables {
        for (i, row) in tables.get(&t.name).into_iter().flatten().enumerate() {
            let scope = Scope {
                ctx: context,
                header: &header,
                row: Some((row, &t.fields)),
                fields: &t.fields,
            };
            validate_fields(
                &cache,
                &t.fields,
                &scope,
                row,
                &format!("data.{}[{i}].", t.name),
                Some(&row_label(&t.label, i)),
                true,
                errors,
                warnings,
            )?;
        }
    }
    Ok(())
}

/// Strict violations of report params (paths `params.<name>`); soft ones are not reported.
pub fn validate_report_params(
    ctx: &ReadCtx<'_>,
    code: &str,
    params: &Value,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let app = ctx.app();
    let Some(meta) = app.report_meta(code) else {
        return Ok(());
    };
    let empty = Row::new();
    // saturate: params that are not an object are empty
    let values = params.as_object().unwrap_or(&empty);
    let cache = Cache::new(ctx);
    let scope = Scope {
        ctx: Context::of_report(values, None, None),
        header: values,
        row: None,
        fields: &meta.params,
    };
    let mut warnings = Vec::new();
    validate_fields(
        &cache,
        &meta.params,
        &scope,
        values,
        "params.",
        None,
        true,
        errors,
        &mut warnings,
    )
}

/// Strict violations of the choice conditions of the options of a section of the accounting policy
/// (`policy.set`; paths `<prefix>.<name>`). An account option that the postings go to must have no
/// subaccounts (`$leaf`): an account with subaccounts is rejected when the policy is written, not
/// when a document is posted. Only an option that declares its conditions is checked; an element of
/// a list (`FieldMeta::multiple`) is checked by the conditions of the field. Soft violations go to
/// `warnings`. `at` is the organization and the first day of the edition.
pub fn validate_policy_options(
    ctx: &ReadCtx<'_>,
    fields: &[FieldMeta],
    values: &Row,
    prefix: &str,
    at: (Id, NaiveDate),
    errors: &mut Vec<FieldError>,
    warnings: &mut Vec<FieldError>,
) -> Result<()> {
    let declared: Vec<FieldMeta> = fields
        .iter()
        .filter(|f| !f.choice.is_empty())
        .cloned()
        .collect();
    if declared.is_empty() {
        return Ok(());
    }
    let cache = Cache::new(ctx);
    let (org, date) = at;
    let scope = Scope {
        ctx: Context {
            org: Some(org),
            date: Some(date),
            period: Some(Period::of(date)),
            based_on: None,
        },
        header: values,
        row: None,
        fields,
    };
    for f in &declared {
        let items: Vec<&Value> = match values.get(&f.name) {
            Some(Value::Array(items)) if f.multiple => items.iter().collect(),
            Some(v) => vec![v],
            None => continue,
        };
        for v in items.into_iter().filter(|v| !blank(v)) {
            let mut one = Row::new();
            one.insert(f.name.clone(), v.clone());
            let mut single = f.clone();
            single.multiple = false;
            validate_fields(
                &cache,
                std::slice::from_ref(&single),
                &scope,
                &one,
                &format!("{prefix}."),
                None,
                true,
                errors,
                warnings,
            )?;
        }
    }
    Ok(())
}
