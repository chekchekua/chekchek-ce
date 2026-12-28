//! A list of codes: an `enum` without fields whose values are stored and sent as codes. The trait
//! is implemented by `#[derive(CodeEnum)]` and `#[derive(FieldEnum)]` of `engine-macros`; what a
//! closed and an open list are, and how a column of each is declared, is in `store::codes`.

/// A list of codes: the values of an `enum` without fields and the code each is stored as.
pub trait CodeEnum: Sized + Copy + 'static {
    /// All codes, in the order of the enum.
    const CODES: &'static [&'static str];
    /// Whether the list is closed, that is, fixed by the law or the model, so that its column has a
    /// `CHECK` of [`CodeEnum::CODES`].
    const CLOSED: bool;

    /// The code the value is stored as.
    fn code(self) -> &'static str;

    /// The value for a code; `None` if the code is not on the list.
    fn parse(code: &str) -> Option<Self>;

    /// The code as a parameter of SQL (`DocStatus::Posted.sql()`), never a literal in the text
    /// of a query (the lint `literal-codes`).
    fn sql(self) -> &'static str {
        self.code()
    }
}

/// Whether `codes` has no code twice (the derives check it in a `const`).
#[doc(hidden)]
#[must_use]
pub const fn unique_codes(codes: &[&str]) -> bool {
    let mut i = 0;
    while i < codes.len() {
        let mut j = i + 1;
        while j < codes.len() {
            if same(codes[i].as_bytes(), codes[j].as_bytes()) {
                return false;
            }
            j += 1;
        }
        i += 1;
    }
    true
}

/// Whether `a` and `b` are the same bytes (`==` of slices is not `const`).
const fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique_or_not() {
        assert!(unique_codes(&["A", "P", "AP"]));
        assert!(!unique_codes(&["A", "P", "A"]));
    }
}
