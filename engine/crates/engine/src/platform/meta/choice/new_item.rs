//! A new catalog item created from a picker.

use super::*;

/// A new item of a catalog created from a picker ([`new_item`]): its data and the values the
/// picker allows for its `enum` fields.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewItemTemplate {
    pub data: Row,
    /// `enum` field → the values the strict conditions of the picker allow, in the order of
    /// the field's metadata (`fieldStates.<field>.options` of `catalog.new`).
    pub options: IndexMap<String, Vec<String>>,
}

/// `data` of a new item of `catalog_type` created from a picker (`catalog.new`); nothing is
/// saved. See [`new_item`], which also gives the narrowed options of the `enum` fields.
pub fn new_item_data(
    ctx: &ReadCtx<'_>,
    catalog_type: &str,
    org: Option<Id>,
    req: Option<&ChoiceRequest>,
    is_group: bool,
) -> Result<Row> {
    new_item(ctx, catalog_type, org, req, is_group).map(|t| t.data)
}

/// A new item of `catalog_type` created from a picker (`catalog.new`, 1C «параметри вибору»);
/// nothing is saved. In this order:
/// 1. for an element, the defaults of the fields (`FieldMeta.default`); a default `enum` value that
///    the profile of the organization does not offer is dropped
///    ([`crate::meta::EnumValue::visible`]);
/// 2. the organization of an org-scoped type: from the conditions (`$org`), else `choice.org`, else
///    `org`;
/// 3. for an element, every **strict, non-negated** condition of the field of `req` on a data
///    field:
///    * exactly **one** value (`counterparty ← counterparty`, the implicit `$owner` of a subconto,
///      `currency ← bankAccount.currency`) becomes the value of that field;
///    * the values of an `enum` field, one or **several**
///      (`finKind ∈ {LEASE_IN_OPERATING, LEASE_IN_FINANCE}` of «Договір оренди»): the options of
///      the field are narrowed to them ([`NewItemTemplate::options`]), and a value outside them is
///      replaced by the first one that the organization is offered, in the order of the condition
///      (the declaring module puts the most common first);
///    * several values of another field fill nothing (the user chooses); a default that the
///      condition rejects is dropped, otherwise the new item could not be chosen in the field it
///      was created for;
/// 4. the [`crate::meta::EnumValue::sets`] of the filled `enum` values
///    (`finKind = LEASE_IN_OPERATING` → `kind = PURCHASE`), unless a condition of the picker on
///    that field rejects the value or the organization is not offered it.
///
/// 5. for an element, a data field that no strict condition names and whose value a **soft**
///    condition of the field of `req` does not admit gets the first value of that condition. The
///    filter of the list thus becomes the default of the new item, as a new element of a filtered
///    1C list gets the values of the filter (a new «Стаття витрат» from a row on 92 gets its
///    account). The declaring module puts the main value first (the account of the row:
///    `23 → [23, 92]`); an `enum` value that the organization is not offered is skipped.
///
/// Negated conditions only drop a default they reject. Conditions resolved for another kind of
/// value (a document, a blank subconto account) are ignored; a field of another catalog is an error
/// (1001 at `choice.field`).
pub fn new_item(
    ctx: &dyn crate::InteractiveReads,
    catalog_type: &str,
    org: Option<Id>,
    req: Option<&ChoiceRequest>,
    is_group: bool,
) -> Result<NewItemTemplate> {
    let ctx = crate::platform::api::interactive::platform_reads(ctx);
    let app = ctx.app();
    // The same rejection as in `App::catalog_type`: both read the single registry of catalogs.
    let meta = app.catalog_meta(catalog_type).ok_or_else(|| {
        Error::not_found(
            "catalogType",
            catalog_type,
            format!("Невідомий тип довідника «{catalog_type}»"),
        )
    })?;
    // The fields describe elements: a group gets only its organization.
    let mut data = Row::new();
    for f in meta.fields.iter().filter(|_| !is_group) {
        if let Some(v) = &f.default {
            data.insert(f.name.clone(), v.clone());
        }
    }
    let conds = match req {
        Some(r) if !is_group => {
            let c = list_conds(ctx, r, false)?;
            c.check_catalog_type(app, catalog_type)?;
            (c.catalog_type.as_deref() == Some(catalog_type) && !c.nothing).then_some(c)
        }
        _ => None,
    };
    let mut item_org = None;
    if meta.org_scoped {
        item_org = conds
            .as_ref()
            .and_then(|c| c.org)
            .or(req.and_then(|r| r.org))
            .or(org);
        if let Some(o) = item_org {
            data.insert("org".into(), Value::String(o.to_string()));
        }
    }
    // The profile of the organization, read only when a value of the type depends on it.
    let profiled = meta
        .fields
        .iter()
        .flat_map(|f| f.enum_values.iter().flatten())
        .any(|v| v.visible.is_some());
    let profile = match item_org {
        Some(o) if profiled => ctx.profile_facts(&o, ctx.today())?,
        _ => None,
    };
    let mut item = NewItem {
        meta,
        profile,
        data,
        options: IndexMap::new(),
    };
    item.drop_not_offered();
    if let Some(conds) = &conds {
        item.apply_strict(conds);
        // The soft conditions: the filter of the list is the default of what it names (5.)
        if let Some(r) = req {
            let soft = list_conds(ctx, r, true)?;
            if soft.catalog_type.as_deref() == Some(catalog_type) {
                item.apply_soft(conds, &soft);
            }
        }
        item.apply_implied(conds);
    }

    // The derived fields of the new card: values given on purpose stay and blank ones are derived,
    // also for a card created without a picker (`catalog.new` from a list). They follow what the
    // picker gave (the currency and the VAT mode of a contract from its counterparty).
    let data = if is_group {
        item.data
    } else {
        let mut card = crate::catalog::CatalogItem::new(catalog_type, "");
        card.org = org;
        card.data = item.data;
        crate::catalog::derive_card(ctx, meta, &mut card)?;
        card.data
    };
    Ok(NewItemTemplate {
        data,
        options: item.options,
    })
}

/// A new card being filled from the conditions of the picker ([`new_item`]).
struct NewItem<'a> {
    meta: &'a CatalogTypeMeta,
    /// The profile of its organization, if a value of the type depends on it.
    profile: Option<Box<dyn crate::meta::sections::ProfileFacts>>,
    data: Row,
    options: IndexMap<String, Vec<String>>,
}

fn contains(values: &[Value], v: &Value) -> bool {
    values.iter().any(|x| text(x) == text(v))
}

impl NewItem<'_> {
    fn is_data_field(&self, name: &str) -> bool {
        name != "org" && self.meta.fields.iter().any(|f| f.name == name)
    }

    fn is_enum(&self, name: &str) -> bool {
        self.meta
            .fields
            .iter()
            .any(|f| f.name == name && f.enum_values.is_some())
    }

    fn enum_value(&self, field: &str, v: &Value) -> Option<&EnumValue> {
        let f = self.meta.fields.iter().find(|f| f.name == field)?;
        option_of(f, v)
    }

    /// Whether the organization of the card is offered the value.
    fn offered(&self, field: &str, v: &Value) -> bool {
        self.enum_value(field, v)
            .is_none_or(|e| e.offered_to(self.profile.as_deref()))
    }

    fn drop_not_offered(&mut self) {
        let mut data = std::mem::take(&mut self.data);
        data.retain(|k, v| self.offered(k, v));
        self.data = data;
    }

    fn apply_strict(&mut self, conds: &ListConds) {
        for (field, values) in &conds.data_in {
            if !self.is_data_field(field) {
                continue;
            }
            match values.as_slice() {
                several if self.is_enum(field) && several.iter().any(|v| !blank(v)) => {
                    self.offer_allowed(field, several);
                }
                [one] if !blank(one) => {
                    self.data.insert(field.clone(), one.clone());
                }
                _ => {
                    if self.data.get(field).is_some_and(|v| !contains(values, v)) {
                        self.data.remove(field);
                    }
                }
            }
        }
        for (field, values) in &conds.data_not_in {
            if self.is_data_field(field)
                && self.data.get(field).is_some_and(|v| contains(values, v))
            {
                self.data.remove(field);
            }
        }
    }

    /// Offers the values of `several` that fit the organization, and picks one of them.
    fn offer_allowed(&mut self, field: &str, several: &[Value]) {
        let allowed: Vec<&Value> = several
            .iter()
            .filter(|v| !blank(v) && self.offered(field, v))
            .collect();
        let meta_order = self
            .meta
            .fields
            .iter()
            .find(|f| f.name == field)
            .and_then(|f| f.enum_values.as_ref())
            .map(|values| {
                values
                    .iter()
                    .filter(|e| allowed.iter().any(|a| text(a) == e.value))
                    .map(|e| e.value.clone())
                    .collect()
            })
            // saturate: no restrictions means none
            .unwrap_or_default();
        if !allowed.is_empty() {
            self.options.insert(field.to_string(), meta_order);
        }
        if !self.data.get(field).is_some_and(|v| contains(several, v)) {
            match allowed.first() {
                Some(first) => {
                    self.data.insert(field.to_string(), (*first).clone());
                }
                None => {
                    self.data.remove(field);
                }
            }
        }
    }

    /// Fills what the strict conditions `strict` do not name.
    fn apply_soft(&mut self, strict: &ListConds, soft: &ListConds) {
        for (field, values) in &soft.data_in {
            if !self.is_data_field(field)
                || strict.data_in.contains_key(field)
                || self.data.get(field).is_some_and(|v| contains(values, v))
            {
                continue;
            }
            let first = values
                .iter()
                .find(|v| !blank(v) && (!self.is_enum(field) || self.offered(field, v)));
            if let Some(v) = first {
                self.data.insert(field.clone(), v.clone());
            }
        }
    }

    /// Fills what the filled values imply (`EnumValue::sets`).
    fn apply_implied(&mut self, conds: &ListConds) {
        let mut implied: Vec<(String, Value)> = Vec::new();
        for f in &self.meta.fields {
            if let Some(e) = self
                .data
                .get(&f.name)
                .and_then(|v| self.enum_value(&f.name, v))
            {
                implied.extend(e.sets.iter().map(|(k, v)| (k.clone(), v.clone())));
            }
        }
        for (field, v) in implied {
            let fits = conds.data_in.get(&field).is_none_or(|vs| contains(vs, &v))
                && conds
                    .data_not_in
                    .get(&field)
                    .is_none_or(|vs| !contains(vs, &v));
            if fits && self.is_data_field(&field) && self.offered(&field, &v) {
                self.data.insert(field, v);
            }
        }
    }
}
