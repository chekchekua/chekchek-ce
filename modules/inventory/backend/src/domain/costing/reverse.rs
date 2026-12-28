//! Reversals in red that a costing request asks for: the return of goods given free of charge in
//! the year of the transfer (the expense entry with a minus), and the return of goods received free
//! of charge in the year of the receipt (the income entry with a minus, up to the income of the
//! returned units). Інструкція № 291 has no entry that credits 93 to 28, so the correspondence of
//! the original entry stays and its amount is negative.

use module_sdk_ledger::fields::value;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocFields, FieldSet};

/// Attribute of a request that takes goods back at the cost of their issue (`returnOf`): `true`
/// books the entry of the issue with a minus instead of the opposite entry.
pub const RED_ENTRY: &str = "redEntry";
/// The label of [`RED_ENTRY`] in the error about a damaged mark.
const RED_ENTRY_LABEL: &str = "Червоне сторно собівартості";
/// Attribute of an issue that reverses the income its goods were received at.
const REVERSE_INCOME: &str = "reverseIncome";

/// Whether the request books its return in red ([`RED_ENTRY`]).
pub fn is_red(req: &CostingRequest) -> Result<bool> {
    let mark = req.attrs.as_ref().and_then(|a| a.get(RED_ENTRY));
    Ok(value::boolean(RED_ENTRY, RED_ENTRY_LABEL, mark)? == Some(true))
}

/// The income that an issue reverses in red: Дт (the stock account) Кт `account` with a minus, for
/// the cost of the issue but not above `limit`. The cost above the limit goes to the debit of the
/// request.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ReverseIncome {
    /// The income account of the receipt (718).
    #[field(no_meta)]
    pub account: String,
    /// Its income item.
    #[field(no_meta)]
    pub sub: Option<String>,
    /// The income recognized on the units that leave.
    #[field(no_meta)]
    pub limit: Amount,
}

impl ReverseIncome {
    /// `request` with this reversal.
    pub fn on(&self, request: CostingRequest) -> CostingRequest {
        let mut spec = Row::new();
        self.write(&mut spec);
        request.attr_value(REVERSE_INCOME, Value::Object(spec))
    }

    /// The reversal that a stored request asks for. A malformed attribute means a damaged database
    /// and is an error.
    pub fn of(req: &CostingRequest) -> Result<Option<Self>> {
        let Some(spec) = req.attrs.as_ref().and_then(|a| a.get(REVERSE_INCOME)) else {
            return Ok(None);
        };
        let spec = spec.as_object().ok_or_else(|| {
            Error::internal("запит собівартості: дохід, що сторнується, не читається")
        })?;
        Self::read(spec).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn request() -> CostingRequest {
        CostingRequest::new(
            module_sdk_ledger::typed::Ref::new(Id::new()),
            module_sdk_ledger::typed::Ref::new(Id::new()),
            Qty::from_int(1),
            "949",
        )
    }

    #[test]
    fn a_reversal_is_read_as_it_was_written() {
        let spec = ReverseIncome {
            account: "718".into(),
            sub: None,
            limit: Amount::from_int(250),
        };
        assert_eq!(ReverseIncome::of(&spec.on(request())).unwrap(), Some(spec));
        assert_eq!(ReverseIncome::of(&request()).unwrap(), None);
    }

    #[test]
    fn a_damaged_reversal_is_an_error() {
        let damaged = request().attr_value(REVERSE_INCOME, json!("718"));
        assert!(ReverseIncome::of(&damaged).is_err());
    }

    #[test]
    fn a_request_is_red_only_by_its_mark() {
        assert!(!is_red(&request()).unwrap());
        assert!(is_red(&request().attr_value(RED_ENTRY, json!(true))).unwrap());
    }
}
