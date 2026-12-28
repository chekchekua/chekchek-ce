//! Д4 and Д5 of the clarifying calculation (Порядок № 21 розд. VI п. 8): tables 1 and 2 of Д4 and
//! table 2 of Д5 give only the rows that change, the filed row with the sign «−» and then the
//! correct one; tables 3 and 4 of Д4 and table 1 of Д5 give the correct indicators.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::FormData;
use module_sdk_ledger::xml::forms::{FormCode, J0215726, J0215726Code, J0299326, J0299326Code};

use super::d4::annex_d4;
use super::d5_share::annex_d5;
use crate::vat_return::domain::tables::{
    TableRow, TableSpec, column_sum, merged_rows, put_rows, storno,
};
use crate::vat_return::queries::declaration::ClarifiedPeriod;
use crate::vat_return::queries::filed::{D4_FORMS, D5_FORMS, Filed};
use crate::vat_return::share_recalc::d5_of;

/// The rows of a table with the cells of their totals, one per value column.
struct Table {
    spec: TableSpec,
    totals: &'static [&'static str],
}

/// Table 1 of Д4 (parts 1 and 2; their totals keep the kopecks) and table 2.
const NOT_OBJECT: Table = Table {
    spec: TableSpec {
        key: &[J0299326::T11RXXXXG2S.name(), J0299326::T11RXXXXG3S.name()],
        values: &[J0299326::T11RXXXXG4.name()],
    },
    totals: &[J0299326::R011G4.name()],
};
const SERVICES_ABROAD: Table = Table {
    spec: TableSpec {
        key: &[J0299326::T12RXXXXG2S.name(), J0299326::T12RXXXXG3S.name()],
        values: &[J0299326::T12RXXXXG4.name()],
    },
    totals: &[J0299326::R012G4.name()],
};
const RELIEFS: Table = Table {
    spec: TableSpec {
        key: &[J0299326::T2RXXXXG2S.name(), J0299326::T2RXXXXG3.name()],
        values: &[
            J0299326::T2RXXXXG4.name(),
            J0299326::T2RXXXXG5.name(),
            J0299326::T2RXXXXG6.name(),
            J0299326::T2RXXXXG7.name(),
            J0299326::T2RXXXXG8.name(),
            J0299326::T2RXXXXG9.name(),
        ],
    },
    totals: &[
        J0299326::R02G4.name(),
        J0299326::R02G5.name(),
        J0299326::R02G6.name(),
        J0299326::R02G7.name(),
        J0299326::R02G8.name(),
        J0299326::R02G9.name(),
    ],
};
/// Tables 3 and 4 of Д4.
const D4_INDICATORS: &[&str] = &[
    J0299326::R04G2.name(),
    J0299326::R05G2.name(),
    J0299326::R06G2.name(),
];

/// Table 2 of Д5: the adjustments of the annual recalculation.
const RECALCULATION: Table = Table {
    spec: TableSpec {
        key: &[
            J0215726::T2RXXXXG2D.name(),
            J0215726::T2RXXXXG3S.name(),
            J0215726::T2RXXXXG4D.name(),
            J0215726::T2RXXXXG5S.name(),
        ],
        values: &[
            J0215726::T2RXXXXG6.name(),
            J0215726::T2RXXXXG7.name(),
            J0215726::T2RXXXXG8.name(),
            J0215726::T2RXXXXG9.name(),
            J0215726::T2RXXXXG10.name(),
            J0215726::T2RXXXXG11.name(),
        ],
    },
    totals: &[
        J0215726::R02G6.name(),
        J0215726::R02G7.name(),
        J0215726::R02G8.name(),
        J0215726::R02G9.name(),
        J0215726::R02G10.name(),
        J0215726::R02G11.name(),
    ],
};
/// Table 1 of Д5: the shares of the year and of the first period.
const SHARES: &[&str] = &[
    J0215726::R011G4.name(),
    J0215726::R011G5.name(),
    J0215726::R011G6.name(),
    J0215726::R011G7.name(),
    J0215726::R012G4.name(),
    J0215726::R012G5.name(),
    J0215726::R012G6.name(),
    J0215726::R012G7.name(),
];

/// Writes the changed rows of a table with their totals and returns the rows.
fn put_changes(
    out: &mut FormData,
    table: &Table,
    filed: &[&FormData],
    corrected: &FormData,
) -> Result<Vec<TableRow>> {
    let before = merged_rows(filed.iter().copied(), table.spec)?;
    let now = merged_rows([corrected], table.spec)?;
    let rows = storno(&before, &now);
    put_rows(out, table.spec, &rows);
    Ok(rows)
}

/// Writes the total of the column `index` of the changed rows, in whole hryvnias.
fn put_total(out: &mut FormData, tag: &str, sum: Amount) {
    if !sum.is_zero() {
        out.set(tag, module_sdk_ledger::xml::round_amount_uah(sum));
    }
}

/// Copies the correct indicators.
fn put_indicators(out: &mut FormData, tags: &[&str], corrected: &FormData) {
    for tag in tags {
        if let Some(value) = corrected.get(tag) {
            out.set(tag, value.clone());
        }
    }
}

/// Д4 with the rows of line 5 that change; `None` when none does. The codes of the benefits are
/// those of the handbook on the day the return was filed, so that a newer handbook does not
/// change the rows that are correct.
pub(super) fn d4_of_changes(
    ctx: &ReadCtx<'_>,
    org: &Id,
    clarified: &ClarifiedPeriod,
    filed: &Filed,
    code: J0299326Code,
) -> Result<Option<FormData>> {
    let Some(revision) = filed.latest(clarified.month) else {
        return Ok(None);
    };
    let filed_on = revision.submission.d_fill;
    // The remarks of Д4 were given with the return.
    let mut remarks = Vec::new();
    let corrected = if clarified.taken_in {
        FormData::new(code.as_str())
    } else {
        annex_d4(ctx, org, filed_on, &clarified.span, code, &mut remarks)?
    };
    let before = filed.annexes_of(clarified.month, D4_FORMS, false);

    let mut out = FormData::new(code.as_str());
    let own = put_changes(&mut out, &NOT_OBJECT, &before, &corrected)?;
    let abroad = put_changes(&mut out, &SERVICES_ABROAD, &before, &corrected)?;
    for (table, rows) in [(&NOT_OBJECT, &own), (&SERVICES_ABROAD, &abroad)] {
        let sum = column_sum(rows, 0);
        if !sum.is_zero() {
            out.set(table.totals[0], sum);
        }
    }
    put_total(
        &mut out,
        J0299326::R01G4.name(),
        column_sum(&own, 0) + column_sum(&abroad, 0),
    );
    let reliefs = put_changes(&mut out, &RELIEFS, &before, &corrected)?;
    for (i, tag) in RELIEFS.totals.iter().enumerate() {
        put_total(&mut out, tag, column_sum(&reliefs, i));
    }
    if own.is_empty() && abroad.is_empty() && reliefs.is_empty() {
        return Ok(None);
    }
    put_indicators(&mut out, D4_INDICATORS, &corrected);
    Ok(Some(out))
}

/// Д5 when the shares or the annual recalculation change; `None` when neither does.
pub(super) fn d5_of_changes(
    ctx: &ReadCtx<'_>,
    org: &Id,
    clarified: &ClarifiedPeriod,
    filed: &Filed,
    code: J0215726Code,
) -> Result<Option<FormData>> {
    let before = filed.annexes_of(clarified.month, D5_FORMS, false);
    let of_books = match clarified.taken_in {
        true => None,
        false => d5_of(ctx, org, clarified.month)?,
    };
    let corrected = match of_books {
        Some(d5) => annex_d5(&d5, code)?,
        None if before.is_empty() => return Ok(None),
        None => FormData::new(code.as_str()),
    };
    let mut out = FormData::new(code.as_str());
    let rows = put_changes(&mut out, &RECALCULATION, &before, &corrected)?;
    for (i, tag) in RECALCULATION.totals.iter().enumerate() {
        put_total(&mut out, tag, column_sum(&rows, i));
    }
    // The latest file has the shares in force: every calculation gives them anew.
    let shares_change = SHARES.iter().any(|tag| match before.last() {
        Some(filed) => filed.number(tag) != corrected.number(tag),
        None => !corrected.number(tag).is_zero(),
    });
    if rows.is_empty() && !shares_change {
        return Ok(None);
    }
    put_indicators(&mut out, SHARES, &corrected);
    Ok(Some(out))
}
