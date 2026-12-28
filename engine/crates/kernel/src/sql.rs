//! SQLite conversions (feature `sql`).

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};

use crate::{Amount, Id, Period, Price, Qty, Rate};

/// A scaled number: an INTEGER of its smallest unit. A NULL is not a zero: a required column that
/// holds one is damaged and fails the read, and a column that may be empty is read as an `Option`.
macro_rules! scaled_sql {
    ($name:ident) => {
        impl ToSql for $name {
            fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                let v = self
                    .try_to_scaled()
                    .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
                Ok(ToSqlOutput::from(v))
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                match value {
                    ValueRef::Integer(i) => Ok($name::from_scaled(i)),
                    ValueRef::Null | ValueRef::Real(_) | ValueRef::Text(_) | ValueRef::Blob(_) => {
                        Err(FromSqlError::InvalidType)
                    }
                }
            }
        }
    };
}

scaled_sql!(Amount);
scaled_sql!(Qty);
scaled_sql!(Rate);

impl ToSql for Price {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.to_string()))
    }
}

impl FromSql for Price {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let s = value.as_str()?;
        s.parse().map_err(|e| FromSqlError::Other(Box::new(e)))
    }
}

impl ToSql for Id {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.to_string()))
    }
}

impl FromSql for Id {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let s = value.as_str()?;
        Id::parse(s).map_err(|e| FromSqlError::Other(Box::new(e)))
    }
}

impl ToSql for Period {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.to_string()))
    }
}

impl FromSql for Period {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let s = value.as_str()?;
        s.parse().map_err(|e| FromSqlError::Other(Box::new(e)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read<T: FromSql>(value: &str) -> rusqlite::Result<T> {
        rusqlite::Connection::open_in_memory()?
            .query_row(&format!("SELECT {value}"), [], |r| r.get(0))
    }

    #[test]
    fn a_null_is_an_error_of_a_required_number() {
        assert!(read::<Amount>("NULL").is_err());
        assert!(read::<Qty>("NULL").is_err());
        assert!(read::<Rate>("NULL").is_err());
        assert_eq!(read::<Amount>("0"), Ok(Amount::ZERO));
        assert_eq!(read::<Amount>("12050"), Ok(Amount::from_scaled(12050)));
    }

    #[test]
    fn a_null_of_an_optional_number_is_none_and_not_zero() {
        assert_eq!(read::<Option<Amount>>("NULL"), Ok(None));
        assert_eq!(read::<Option<Qty>>("NULL"), Ok(None));
        assert_eq!(read::<Option<Rate>>("NULL"), Ok(None));
        assert_eq!(read::<Option<Amount>>("0"), Ok(Some(Amount::ZERO)));
    }

    #[test]
    fn a_number_that_is_not_an_integer_of_units_is_an_error() {
        assert!(read::<Amount>("120.5").is_err());
        assert!(read::<Amount>("'120'").is_err());
    }
}
