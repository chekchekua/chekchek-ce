//! `module_sdk_ledger::receipt!` in a crate that has the contract and no `engine`: the derives of
//! the receipt name serde through the contract.

use module_sdk_ledger::usecase::Notices;

module_sdk_ledger::receipt! {
    /// A row.
    pub struct Row {
        pub row_id: i64,
        #[serde(default)]
        pub done: bool,
    }
}

module_sdk_ledger::receipt! {
    /// A receipt with receipts inside.
    pub struct Whole {
        pub first_row: Row,
        pub all_rows: Vec<Row>,
        pub notices: Notices,
    }
}

#[test]
fn a_nested_receipt_is_written_and_read_back() {
    let row = Row {
        row_id: 7,
        done: true,
    };
    let whole = Whole {
        first_row: row.clone(),
        all_rows: vec![row],
        notices: Notices::default(),
    };
    let json = serde_json::to_value(&whole).unwrap();
    assert_eq!(json["firstRow"]["rowId"], 7);
    assert_eq!(json["allRows"][0]["done"], true);
    let back: Whole = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&back).unwrap(), json);
}
