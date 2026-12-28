//! The history of a cost address that a card keeps in its table part `expenseHistory`: one
//! mechanism for every card whose address the monthly closing reads (the depreciation of a fixed
//! asset, the rent of an operating lease).
//!
//! A change of the address of a card with expenses already accrued applies from the first month not
//! accrued yet: the months accrued keep the address they were accrued by, even when such a month is
//! reclosed. A card is not a primary document of a closed month, and editing it is no correction of
//! an error of that month (Закон № 996-XIV ст. 9 ч. 1; Положення № 88 п. 4.1, 4.11). To correct the
//! address of a closed month, the accountant reopens the month and enters the change again (the
//! address before it, then the new one); the change then applies from the first reopened month. A
//! card saved with the same address changes no month, whatever was reopened.
//!
//! The history of a card saved by a version without it is empty: its address applies to every
//! month, until the first change records the address before it.

use kernel::{Date, Period};

use crate::analytics::CostAddress;
use crate::kinds::{Division, ExpenseItem, Item};
use crate::meta::FieldMeta;
use crate::prelude::*;
use crate::typed::{DataTables, DocFields, FieldSet, TableId, TypedRow};

/// The key of the table part in the data of a card.
pub const ADDRESS_HISTORY: &str = "expenseHistory";

/// The table part as the reads and the writes of this file address it. The label belongs to the
/// card that declares the table.
const TABLE: TableId<AddressRow> = TableId::new(ADDRESS_HISTORY, || "Зміни рахунку витрат");

/// A row of the history (read-only, written by the server): the address in effect from `validFrom`.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct AddressRow {
    #[field(
        label = "Діє з місяця",
        read_only,
        hint = "Порожньо — первісна адреса; зміна діє з першого місяця, за який витрати ще не нараховано"
    )]
    pub valid_from: Option<Date>,
    #[field(label = "Рахунок витрат", read_only, meta = address_parts)]
    pub expense: Option<CostAddress>,
}

/// The analytics of an address that the history shows.
fn address_parts(f: FieldMeta) -> FieldMeta {
    f.address_part::<ExpenseItem>("Стаття витрат", |p| p)
        .address_part::<Division>("Підрозділ", |p| p)
        .address_part::<Item>("Продукція", |p| p)
}

/// One entry of the history: the address in effect from the month `from` (from the start if
/// `None`). `expense` is `None` where the card left the account to the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressRevision {
    pub from: Option<Period>,
    pub expense: Option<CostAddress>,
}

impl AddressRevision {
    /// The row of the table (the original address keeps `validFrom: null`).
    fn to_row(&self) -> Row {
        let mut r = Row::new();
        if self.from.is_none() {
            r.insert(AddressRow::F.valid_from.name().into(), Value::Null);
        }

        AddressRow {
            valid_from: self.from.map(Period::first_day),
            expense: self.expense.clone(),
        }
        .write(&mut r);
        r
    }
}

/// The history of the address of a card: empty when the address never changed after expenses were
/// accrued by it, otherwise the original address and every change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AddressHistory(Vec<AddressRevision>);

impl AddressHistory {
    /// The history in the data of a card. The server writes it, so an unreadable row means a
    /// damaged card: an error, never expenses on another account.
    pub fn parse(data: &Row) -> Result<AddressHistory> {
        let f = AddressRow::F;
        let mut revisions = Vec::new();
        for row in data.table_rows(TABLE) {
            revisions.push(AddressRevision {
                from: row.read(f.valid_from)?.map(Period::of),
                expense: row.read(f.expense)?,
            });
        }

        Ok(AddressHistory(revisions))
    }

    /// The revision in force in `period`: the latest one that applies from it or earlier. `None`
    /// without a history: the address of the card applies.
    pub fn in_force(&self, period: Period) -> Option<&AddressRevision> {
        self.0
            .iter()
            .rev()
            .find(|r| r.from.is_none_or(|from| from <= period))
    }

    /// The history after the address `old` was changed to `new`, with the expenses accrued through
    /// the month `last`. The change is recorded from the next month and replaces the changes
    /// recorded from that month on (they applied to months reopened since). Without expenses
    /// accrued there is no history: the address applies from the start.
    fn changed(
        mut self,
        old: Option<CostAddress>,
        new: Option<CostAddress>,
        last: Option<Period>,
    ) -> AddressHistory {
        let Some(last) = last else {
            return AddressHistory::default();
        };
        let from = last.next();
        if self.0.is_empty() {
            self.0.push(AddressRevision {
                from: None,
                expense: old,
            });
        }

        self.0.retain(|r| r.from.is_none_or(|f| f < from));
        if self.0.last().map(|r| &r.expense) != Some(&new) {
            self.0.push(AddressRevision {
                from: Some(from),
                expense: new,
            });
        }

        if self.0.len() == 1 {
            return AddressHistory::default();
        }
        self
    }

    /// The rows of the table part, `None` for a card without a history.
    pub fn rows(&self) -> Option<Vec<Row>> {
        (!self.0.is_empty()).then(|| self.0.iter().map(AddressRevision::to_row).collect())
    }

    /// The note for a card whose last change of the address is not accrued yet, with the expenses
    /// accrued through `last`; `what` names them in the accusative («амортизацію», «оренду»).
    pub fn change_note(&self, last: Option<Period>, what: &str) -> Option<String> {
        let from = self.0.last()?.from?;
        if last.is_some_and(|last| last >= from) {
            return None;
        }

        Some(format!(
            "Нова адреса витрат діє з місяця «{}»: {what} попередніх місяців уже нараховано за попередньою адресою, і перезакриття їх не змінює. Щоб виправити адресу закритого місяця, відкрийте його, запишіть картку з попередньою адресою, а потім — з новою",
            from.label_ua()
        ))
    }
}

/// The cost address of a card before and after a save.
#[derive(Debug, Clone, PartialEq)]
pub struct AddressChange {
    pub old: Option<CostAddress>,
    pub new: Option<CostAddress>,
}

/// The history of a card being saved. It always comes from the stored card `stored` (the client
/// cannot rewrite it); a changed address is recorded in it. `last` reads the last month with
/// expenses accrued by the card, and is called only for a changed address.
pub fn track(
    stored: &Row,
    change: AddressChange,
    last: impl FnOnce() -> Result<Option<Period>>,
) -> Result<AddressHistory> {
    let history = AddressHistory::parse(stored)?;
    if change.old == change.new {
        return Ok(history);
    }

    Ok(history.changed(change.old, change.new, last()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analytics::Analytics;
    use crate::typed::Account;

    fn month(s: &str) -> Period {
        s.parse().unwrap()
    }

    fn on(account: &str) -> Option<CostAddress> {
        Some(CostAddress::new(
            Account::stored(account),
            Analytics::default(),
        ))
    }

    fn change(old: &str, new: &str) -> AddressChange {
        AddressChange {
            old: on(old),
            new: on(new),
        }
    }

    fn data(rows: Vec<Row>) -> Row {
        let mut data = Row::new();
        data.set_table_rows(TABLE, rows);
        data
    }

    /// The accrued months keep the address, the change applies from the next one, and the rows
    /// read back as written.
    #[test]
    fn a_change_applies_from_the_first_month_not_accrued() {
        let last = Some(month("2026-02"));
        let h = track(&Row::new(), change("92", "91"), || Ok(last)).unwrap();
        assert_eq!(h.in_force(month("2026-02")).unwrap().expense, on("92"));
        assert_eq!(h.in_force(month("2026-03")).unwrap().expense, on("91"));

        let stored = data(h.rows().unwrap());
        assert_eq!(AddressHistory::parse(&stored).unwrap(), h);
        assert!(h.change_note(last, "оренду").is_some());
        assert!(h.change_note(Some(month("2026-03")), "оренду").is_none());
    }

    /// A second change before the month is accrued replaces the first one; the address changed back
    /// leaves no history.
    #[test]
    fn a_second_change_of_the_same_month_replaces_the_first() {
        let last = Some(month("2026-02"));
        let first = track(&Row::new(), change("92", "91"), || Ok(last)).unwrap();
        let stored = data(first.rows().unwrap());
        let second = track(&stored, change("91", "93"), || Ok(last)).unwrap();
        assert_eq!(second.rows().unwrap().len(), 2);
        assert_eq!(second.in_force(month("2026-03")).unwrap().expense, on("93"));

        let back = track(&stored, change("91", "92"), || Ok(last)).unwrap();
        assert_eq!(back.rows(), None);
    }

    /// The way the note gives to correct a closed month: the month reopened, the address before
    /// the change saved and then the new one. The same address saved again moves nothing.
    #[test]
    fn a_change_entered_again_applies_from_the_reopened_month() {
        let stored = |h: &AddressHistory| data(h.rows().unwrap_or_default());
        let (closed, reopened) = (Some(month("2026-02")), Some(month("2026-01")));
        let first = track(&Row::new(), change("92", "91"), || Ok(closed)).unwrap();

        let same = track(&stored(&first), change("91", "91"), || Ok(reopened)).unwrap();
        assert_eq!(same, first);

        let back = track(&stored(&first), change("91", "92"), || Ok(reopened)).unwrap();
        let again = track(&stored(&back), change("92", "91"), || Ok(reopened)).unwrap();
        assert_eq!(again.in_force(month("2026-01")).unwrap().expense, on("92"));
        assert_eq!(again.in_force(month("2026-02")).unwrap().expense, on("91"));
    }

    /// Without expenses accrued the address applies from the start.
    #[test]
    fn a_card_never_accrued_keeps_no_history() {
        let h = track(&Row::new(), change("92", "91"), || Ok(None)).unwrap();
        assert_eq!(h, AddressHistory::default());
        assert_eq!(h.in_force(month("2026-01")), None);
    }

    /// The server writes the history, so an unreadable row means a damaged card, never expenses on
    /// the account of another address.
    #[test]
    fn a_row_that_does_not_read_is_an_error() {
        let mut row = Row::new();
        row.insert(
            AddressRow::F.valid_from.name().into(),
            Value::from("колись"),
        );
        assert!(AddressHistory::parse(&data(vec![row])).is_err());
    }
}
