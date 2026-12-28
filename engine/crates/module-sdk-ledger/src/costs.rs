//! «Облік витрат»: by elements (class 8) and by functions (23 and class 9), as the policy says

// surface: The class 8 leaf account that an expense «Дт `debit` Кт `credit`» is written to
pub use engine::costs::class8_account;
// surface: Whether the organization writes class 8 off through 899 on the date
pub use engine::costs::class8_transit;
// surface: The element of a debit turnover of a function account by the corresponding credit
// account and the element named by the expense item (`costElement`, a class 8 account), if any
pub use engine::costs::cost_element;
// surface: how the policy keeps costs on a date: class 8, class 9 or both
pub use engine::costs::cost_scheme;
// surface: The cost address of an expense on class 8 of `org` on `date`, by its expense item and
// division (`None` if nothing maps it)
pub use engine::costs::function_account;
// surface: Whether «Дт `debit` Кт `credit`» is an operating expense by element
pub use engine::costs::is_expense_by_element;
// surface: The value of a subconto kind on one side of an entry (`None` if the account has no such
// kind or the value is empty)
pub use engine::costs::sub_of;
// surface: A class 8 leaf sub-account identified by the nature of an amount, which the credited
// resource alone does not determine
pub use engine::costs::Class8Element;
// surface: The element of an operating expense (the lines 2500–2520 of form № 2)
pub use engine::costs::CostElement;
// surface: The technical account that the class 8 write-off goes through
pub use engine::costs::TRANSIT_ACCOUNT;

/// The element of an operating expense (НП(С)БО 16 «Витрати» пп. 21–26
pub mod element {
    // surface: The function accounts whose expenses are not expenses by elements, so they are
    // posted straight to class 9, bypassing class 8
    pub use engine::costs::element::BYPASS_ACCOUNTS;
    // surface: Cost accounts whose debit turnovers are operating expenses by function
    pub use engine::costs::element::FUNCTION_ACCOUNTS;
}
