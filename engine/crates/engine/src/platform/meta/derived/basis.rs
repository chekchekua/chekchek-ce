//! Values that the program took on purpose instead of the rule of a derived field: the rate and the
//! price of the goods of the base document, «Ціни» of an invoice, a rate the recalculation takes
//! from the goods paid for.
//!
//! Such a value is neither the one of the rule nor typed by the accountant, so it has a record of
//! its own: the key [`BASIS`] of the map that holds the field, `{field: {value, from}}`, where
//! `from` holds the fields of the same map that the rule of the field reads, as they were when the
//! value was taken. While the value and `from` stay as they are, no rule writes over the value and
//! the form does not say «Змінено вручну». The record ends:
//!
//! * when a field of `from` changes (another item in the row): the value belongs to the former
//!   item, so the field follows its rule again;
//! * when the accountant types another value: the field becomes manual;
//! * when the field is cleared: the rule gives its value.
//!
//! A source outside the map (the date, the counterparty for a field of a row) does not end it: the
//! rate of an advance does not change with the date of the document that returns it.
//!
//! The record is written in two steps. A factory or a recalculation of a type [`take`]s a value
//! without `from`, because the fields of the row may be filled after it, and the end of the
//! recalculation of the document ([`seal`]) writes `from`. A value that a factory of «на підставі»
//! gave without a word on whether it is taken is [`propose`]d (`null` instead of a record): the
//! pass of the rules stamps it if it is the one of the rule and takes it otherwise.

use super::*;

/// The key of a map (header, row) with the values taken on purpose:
/// `{field: {"value": …, "from": {source: value}}}`.
pub const BASIS: &str = "basisValues";

const VALUE: &str = "value";
const FROM: &str = "from";

/// The record of the field in the map; `Null` for a value [`propose`]d.
fn record<'m>(map: &'m Row, key: &str) -> Option<&'m Value> {
    map.get(BASIS)
        .and_then(Value::as_object)
        .and_then(|o| o.get(key))
}

fn set_record(map: &mut Row, key: &str, record: Option<Value>) {
    let mut records = match map.get(BASIS) {
        Some(Value::Object(records)) => records.clone(),
        _ => Row::new(),
    };
    match record {
        Some(r) => {
            records.insert(key.to_string(), r);
        }
        None => {
            records.remove(key);
        }
    }
    if records.is_empty() {
        map.remove(BASIS);
    } else {
        map.insert(BASIS.to_string(), Value::Object(records));
    }
}

/// Ends the record of the field: its value is of the rule or of the accountant from now on.
pub(super) fn drop_record(map: &mut Row, key: &str) {
    if record(map, key).is_some() {
        set_record(map, key, None);
    }
}

/// Whether the value of the field was taken on purpose ([`take`]).
pub(super) fn is_taken(map: &Row, key: &str) -> bool {
    record(map, key).is_some()
}

/// Whether the pass has to decide on the value of the field ([`propose`]).
pub(super) fn is_proposed(map: &Row, key: &str) -> bool {
    record(map, key).is_some_and(Value::is_null)
}

/// Writes the record of `value`, the value the slot `key` holds, without its sources.
pub(super) fn take_slot(map: &mut Row, key: &str, value: Value) {
    set_manual(map, key, false);
    set_stamp(map, key, None);
    set_record(map, key, Some(serde_json::json!({ VALUE: value })));
}

/// Marks the value that the derived field `field` of the map holds as taken on purpose: no rule
/// writes over it while the fields it depends on stay as they are (see the module docs). A blank
/// field is left to its rule.
pub fn take(map: &mut Row, field: &str) {
    match map.get(field).filter(|v| !blank(v)).cloned() {
        Some(value) => take_slot(map, field, value),
        None => release(map, field),
    }
}

/// Writes a value of a derived field that a module takes on purpose (a copy from a base, the rate
/// of the goods paid for) and marks it so ([`take`]).
pub fn set_taken_value(map: &mut Row, field: &str, value: Value) {
    map.insert(field.to_string(), value);
    take(map, field);
}

/// Gives the derived field `field` of the map back to its rule: neither manual nor taken.
pub fn release(map: &mut Row, field: &str) {
    set_manual(map, field, false);
    drop_record(map, field);
}

/// Whether the rule of the derived field `field` leaves the value of the map alone: the accountant
/// typed it, or the program took it on purpose.
pub fn is_kept(map: &Row, field: &str) -> bool {
    is_manual(map, field) || is_taken(map, field)
}

/// [`is_kept`] of the slot of `f`.
pub fn is_kept_slot(map: &Row, f: &FieldMeta) -> bool {
    is_kept(map, &mark_key(f))
}

/// Proposes to the pass the values of the derived fields that a factory of «на підставі» wrote into
/// the map (see the module docs): those that differ from `before` (`None`: a new row).
pub(crate) fn propose(fields: &[FieldMeta], map: &mut Row, before: Option<&Row>) {
    for f in fields.iter().filter(|f| f.derive.is_some()) {
        let Some(value) = slot_value(map, f) else {
            continue;
        };
        let had = before.and_then(|b| slot_value(b, f));
        if !is_kept_slot(map, f) && !same(had, value) {
            set_record(map, &mark_key(f), Some(Value::Null));
        }
    }
}

/// Makes the values that the map marks manual taken ones: nobody has typed in a draft the program
/// has just made.
pub(crate) fn take_all(fields: &[FieldMeta], map: &mut Row) {
    for f in fields.iter().filter(|f| f.derive.is_some()) {
        let key = mark_key(f);
        if !is_manual(map, &key) {
            continue;
        }
        match slot_value(map, f).cloned() {
            Some(value) => take_slot(map, &key, value),
            None => release(map, &key),
        }
    }
    seal(fields, map);
}

/// Whether two values of a source are the same: blank is blank, a number in any form.
fn same_source(a: Option<&Value>, b: &Value) -> bool {
    same(a, b) || a.is_some_and(|a| same_number(a, b))
}

/// Ends the records of the map that no longer hold (see the module docs): a value typed over the
/// taken one is manual, a value whose sources have changed follows its rule.
pub(super) fn settle(fields: &[FieldMeta], map: &mut Row) {
    if !map.contains_key(BASIS) {
        return;
    }
    for f in fields.iter().filter(|f| f.derive.is_some()) {
        let key = mark_key(f);
        let Some(Value::Object(taken)) = record(map, &key).cloned() else {
            continue;
        };
        let Some(current) = slot_value(map, f) else {
            drop_record(map, &key);
            continue;
        };
        let Some(value) = taken.get(VALUE).cloned() else {
            drop_record(map, &key);
            continue;
        };
        if !same_source(Some(current), &value) {
            mark_typed(map, f);
            continue;
        }
        let moved = taken
            .get(FROM)
            .and_then(Value::as_object)
            .is_some_and(|from| {
                from.iter()
                    .any(|(src, was)| !same_source(map.get(src), was))
            });
        if moved {
            // As a value of the rule for the former sources: the pass replaces or removes it.
            drop_record(map, &key);
            set_stamp(map, &key, Some(&value));
        }
    }
}

/// Writes the sources of the values taken during the recalculation.
pub(crate) fn seal(fields: &[FieldMeta], map: &mut Row) {
    if !map.contains_key(BASIS) {
        return;
    }
    for f in fields {
        let Some(derive) = &f.derive else { continue };
        let key = mark_key(f);
        let Some(Value::Object(mut taken)) = record(map, &key).cloned() else {
            continue;
        };
        if taken.contains_key(FROM) {
            continue;
        }
        let from: serde_json::Map<String, Value> = derive
            .from
            .iter()
            .filter(|src| fields.iter().any(|o| o.name == **src))
            .map(|src| (src.clone(), serde_json::json!(map.get(src))))
            .collect();
        taken.insert(FROM.to_string(), Value::Object(from));
        set_record(map, &key, Some(Value::Object(taken)));
    }
}

/// Restores the record that the map lost (a client that does not send `basisValues`) while the
/// field holds the stored value.
pub(super) fn keep_stored(f: &FieldMeta, map: &mut Row, stored: &Row) {
    let key = mark_key(f);
    if is_kept(map, &key) {
        return;
    }
    if let Some(taken) = record(stored, &key).filter(|r| !r.is_null()).cloned() {
        set_record(map, &key, Some(taken));
    }
}

/// Applies `step` to every map of a document that has derived fields: the header and the rows.
pub(crate) fn each_map(
    meta: &crate::meta::DocumentTypeMeta,
    doc: &mut crate::document::Document,
    step: impl Fn(&[FieldMeta], &mut Row),
) {
    step(&meta.fields, &mut doc.header);
    for t in &meta.tables {
        for row in doc.tables.get_mut(&t.name).into_iter().flatten() {
            step(&t.fields, row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(v: Value) -> Row {
        v.as_object().cloned().unwrap_or_default()
    }

    fn fields() -> Vec<FieldMeta> {
        vec![
            FieldMeta::string("item", "Номенклатура"),
            FieldMeta::string("description", "Опис").derived("test.description", &["item", "date"]),
        ]
    }

    /// The row of an advance: the words of the payment for the goods, no item chosen yet.
    fn taken(item: Value) -> Row {
        let mut r = row(json!({"item": item, "description": "Аванс за товари"}));
        take(&mut r, "description");
        seal(&fields(), &mut r);
        r
    }

    #[test]
    fn a_taken_value_is_not_manual_and_is_kept() {
        let mut r = taken(json!("7"));
        assert!(!is_manual(&r, "description") && is_kept(&r, "description"));
        assert_eq!(
            r[BASIS],
            json!({"description": {"value": "Аванс за товари", "from": {"item": "7"}}})
        );
        let before = r.clone();
        settle(&fields(), &mut r);
        assert_eq!(r, before);
    }

    #[test]
    fn a_new_source_gives_the_field_back_to_its_rule() {
        let mut r = taken(Value::Null);
        r.insert("item".into(), json!("7"));
        settle(&fields(), &mut r);
        assert!(!is_kept(&r, "description"));
        assert!(untouched(&r, &fields()[1]));
    }

    #[test]
    fn a_typed_value_is_manual_and_a_cleared_one_is_of_the_rule() {
        let mut typed = taken(json!("7"));
        typed.insert("description".into(), json!("Смартфон"));
        settle(&fields(), &mut typed);
        assert!(is_manual(&typed, "description") && !typed.contains_key(BASIS));

        let mut cleared = taken(json!("7"));
        cleared.remove("description");
        settle(&fields(), &mut cleared);
        assert!(!is_kept(&cleared, "description"));
    }

    #[test]
    fn a_draft_of_the_program_has_nothing_typed() {
        let mut r = row(json!({"item": "7", "description": "Смартфон"}));
        set_manual(&mut r, "description", true);
        take_all(&fields(), &mut r);
        assert!(!r.contains_key(MANUAL) && is_kept(&r, "description"));
    }
}
