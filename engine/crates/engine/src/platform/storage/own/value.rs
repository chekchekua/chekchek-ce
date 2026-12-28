//! The values that go into a statement over a module's own tables and come back in its rows. Each
//! type is stored as the core stores it (the tests compare them with the driver's conversions).

use std::borrow::Cow;

use kernel::{Amount, Date, Id, Period, Price, Qty, Rate};
use rusqlite::types::{ToSqlOutput, ValueRef};

use crate::error::Error;

/// A stored value. The tables of a module hold no fractional numbers and no binary data: money and
/// quantities are scaled integers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value<'a> {
    Null,
    Integer(i64),
    Text(Cow<'a, str>),
}

/// The column holds a value of another type. It carries nothing: the row names the column and what
/// must be there ([`FromValue::WHAT`]), and the value itself is not for a log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OtherType;

impl<'a> Value<'a> {
    /// The value of a column; an error for a fractional number, binary data and broken text.
    pub(super) fn of_column(value: ValueRef<'a>) -> Result<Value<'a>, OtherType> {
        match value {
            ValueRef::Null => Ok(Value::Null),
            ValueRef::Integer(n) => Ok(Value::Integer(n)),
            ValueRef::Text(bytes) => std::str::from_utf8(bytes)
                .map(|s| Value::Text(Cow::Borrowed(s)))
                .map_err(|_| OtherType),
            ValueRef::Real(_) | ValueRef::Blob(_) => Err(OtherType),
        }
    }

    fn integer(self) -> Result<i64, OtherType> {
        match self {
            Value::Integer(n) => Ok(n),
            Value::Null | Value::Text(_) => Err(OtherType),
        }
    }

    fn text(self) -> Result<Cow<'a, str>, OtherType> {
        match self {
            Value::Text(s) => Ok(s),
            Value::Null | Value::Integer(_) => Err(OtherType),
        }
    }
}

impl rusqlite::ToSql for Value<'_> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::Borrowed(match self {
            Value::Null => ValueRef::Null,
            Value::Integer(n) => ValueRef::Integer(*n),
            Value::Text(s) => ValueRef::Text(s.as_bytes()),
        }))
    }
}

/// A type that is a parameter of a statement.
pub trait ToValue {
    /// The stored value; an error if it does not fit the storage (an amount out of range).
    fn to_value(&self) -> crate::Result<Value<'_>>;
}

/// A type that a column holds.
pub trait FromValue: Sized {
    /// What the column must hold, for the error of a damaged row: «ціле число», «дата».
    const WHAT: &'static str;

    /// The value of the column; an error if it is not of this type.
    fn from_value(value: Value<'_>) -> Result<Self, OtherType>;
}

impl<T: ToValue + ?Sized> ToValue for &T {
    fn to_value(&self) -> crate::Result<Value<'_>> {
        (**self).to_value()
    }
}

/// `None` is `NULL`.
impl<T: ToValue> ToValue for Option<T> {
    fn to_value(&self) -> crate::Result<Value<'_>> {
        match self {
            None => Ok(Value::Null),
            Some(v) => v.to_value(),
        }
    }
}

impl<T: FromValue> FromValue for Option<T> {
    const WHAT: &'static str = T::WHAT;

    fn from_value(value: Value<'_>) -> Result<Self, OtherType> {
        match value {
            Value::Null => Ok(None),
            present @ (Value::Integer(_) | Value::Text(_)) => T::from_value(present).map(Some),
        }
    }
}

impl ToValue for str {
    fn to_value(&self) -> crate::Result<Value<'_>> {
        Ok(Value::Text(Cow::Borrowed(self)))
    }
}

impl ToValue for String {
    fn to_value(&self) -> crate::Result<Value<'_>> {
        self.as_str().to_value()
    }
}

impl FromValue for String {
    const WHAT: &'static str = "текст";

    fn from_value(value: Value<'_>) -> Result<Self, OtherType> {
        value.text().map(Cow::into_owned)
    }
}

/// Stored as 0 or 1.
impl ToValue for bool {
    fn to_value(&self) -> crate::Result<Value<'_>> {
        Ok(Value::Integer(i64::from(*self)))
    }
}

impl FromValue for bool {
    const WHAT: &'static str = "0 або 1";

    fn from_value(value: Value<'_>) -> Result<Self, OtherType> {
        match value.integer()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(OtherType),
        }
    }
}

macro_rules! integers {
    ($($t:ty),*) => {$(
        impl ToValue for $t {
            fn to_value(&self) -> crate::Result<Value<'_>> {
                Ok(Value::Integer(i64::from(*self)))
            }
        }

        impl FromValue for $t {
            const WHAT: &'static str = "ціле число";

            fn from_value(value: Value<'_>) -> Result<Self, OtherType> {
                <$t>::try_from(value.integer()?).map_err(|_| OtherType)
            }
        }
    )*};
}

integers!(i64, i32, u32, u16, u8);

/// Money, quantities and rates are scaled integers.
macro_rules! scaled {
    ($($t:ty => $what:literal),*) => {$(
        impl ToValue for $t {
            fn to_value(&self) -> crate::Result<Value<'_>> {
                self.try_to_scaled().map(Value::Integer).map_err(Error::internal)
            }
        }

        impl FromValue for $t {
            const WHAT: &'static str = $what;

            fn from_value(value: Value<'_>) -> Result<Self, OtherType> {
                value.integer().map(<$t>::from_scaled)
            }
        }
    )*};
}

scaled!(Amount => "сума", Qty => "кількість", Rate => "курс");

/// The types stored as their text.
macro_rules! texts {
    ($($t:ty => $what:literal),*) => {$(
        impl ToValue for $t {
            fn to_value(&self) -> crate::Result<Value<'_>> {
                Ok(Value::Text(Cow::Owned(self.to_string())))
            }
        }

        impl FromValue for $t {
            const WHAT: &'static str = $what;

            fn from_value(value: Value<'_>) -> Result<Self, OtherType> {
                value.text()?.parse().map_err(|_| OtherType)
            }
        }
    )*};
}

texts!(Id => "ідентифікатор", Price => "ціна", Period => "місяць");

/// A date is `РРРР-ММ-ДД`.
impl ToValue for Date {
    fn to_value(&self) -> crate::Result<Value<'_>> {
        Ok(Value::Text(Cow::Owned(self.format("%F").to_string())))
    }
}

impl FromValue for Date {
    const WHAT: &'static str = "дата";

    fn from_value(value: Value<'_>) -> Result<Self, OtherType> {
        Date::parse_from_str(&value.text()?, "%F").map_err(|_| OtherType)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::types::FromSql;

    /// What the driver binds for `v`; whether it borrows the value or owns it does not matter.
    fn bound(v: &dyn rusqlite::ToSql) -> rusqlite::types::Value {
        match v.to_sql().unwrap() {
            ToSqlOutput::Borrowed(v) => v.try_into().unwrap(),
            ToSqlOutput::Owned(v) => v,
            other => panic!("not a plain value: {other:?}"),
        }
    }

    /// `v` is written as the driver's conversion writes it, and read back the same by both.
    #[track_caller]
    fn stored_as_the_core_stores<T>(v: T)
    where
        T: ToValue + FromValue + rusqlite::ToSql + FromSql + PartialEq + std::fmt::Debug,
    {
        let stored = bound(&v.to_value().unwrap());
        assert_eq!(stored, bound(&v));

        let column = ValueRef::from(&stored);
        assert_eq!(T::column_result(column).unwrap(), v);
        assert_eq!(Value::of_column(column).and_then(T::from_value), Ok(v));
    }

    #[test]
    fn every_type_is_stored_as_the_core_stores_it() {
        stored_as_the_core_stores(-42_i64);
        stored_as_the_core_stores(2026_i32);
        stored_as_the_core_stores(12_u32);
        stored_as_the_core_stores(12_u16);
        stored_as_the_core_stores(3_u8);
        stored_as_the_core_stores(true);
        stored_as_the_core_stores("текст".to_string());
        stored_as_the_core_stores(Some(7_i64));
        stored_as_the_core_stores(None::<String>);
        stored_as_the_core_stores(Id::from_u128(7));
        stored_as_the_core_stores(Amount::from_scaled(12_345));
        stored_as_the_core_stores(Qty::from_scaled(1_500));
        stored_as_the_core_stores(Rate::from_scaled(413_000));
        stored_as_the_core_stores("12.3456".parse::<Price>().unwrap());
        stored_as_the_core_stores(Period::new(2026, 3).unwrap());
        stored_as_the_core_stores(Date::from_ymd_opt(2026, 3, 9).unwrap());
    }

    #[test]
    fn a_value_of_another_type_is_not_read() {
        assert_eq!(
            Amount::from_value(Value::Null),
            Err(OtherType),
            "NULL is not zero"
        );
        assert_eq!(i64::from_value(Value::Text("1".into())), Err(OtherType));
        assert_eq!(u8::from_value(Value::Integer(300)), Err(OtherType));
        assert_eq!(bool::from_value(Value::Integer(2)), Err(OtherType));
        assert_eq!(
            Date::from_value(Value::Text("09.03.2026".into())),
            Err(OtherType)
        );
        assert_eq!(Value::of_column(ValueRef::Real(1.5)), Err(OtherType));
        assert_eq!(Value::of_column(ValueRef::Blob(&[1])), Err(OtherType));
    }
}
