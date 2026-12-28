//! The clarification of a quarterly return by its annexes (J0302006, J0800108): every annex sets its
//! tax against the same annex of the return being corrected («податкове зобов'язання, що
//! уточнюється», the increase, the decrease and the self-correction fine of п. 50.1 ПКУ), and the
//! main form sums the differences and the fines by the kind of the annex.

use chrono::NaiveDate;
use module_sdk_ledger::calendar::{FilingPeriod, NormCalendar, PaymentCount};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::forms::Dec2;
use module_sdk_ledger::xml::{DocState, FillRequest, PreviousForm};

use super::common::{SelfCorrectionFine, nonzero};

/// How an annex is recognized in the filed return.
pub struct Same<'a> {
    /// The tags and the values that name the object: the place, the permit.
    pub codes: &'a [(&'a str, &'a str)],
    /// The column of the table that names what is taxed, and its values in this annex.
    pub rows: Option<(&'a str, Vec<String>)>,
}

impl Same<'_> {
    /// How close the rows of the filed annex are to those of this one: 0 for the same rows, less
    /// by one for every row that only one of them has.
    fn likeness(&self, filed: &PreviousForm) -> i64 {
        let Some((tag, rows)) = &self.rows else {
            return 0;
        };
        let mut theirs: Vec<&str> = filed.column(tag).into_iter().map(|(_, v)| v).collect();
        let mut extra = 0;
        for row in rows {
            match theirs.iter().position(|v| *v == row.as_str()) {
                Some(place) => {
                    theirs.swap_remove(place);
                }
                None => extra += 1,
            }
        }
        -theirs.iter().fold(extra, |n, _| n + 1)
    }
}

/// What a clarifying return is compared with.
struct Filed<'a> {
    /// The annexes of the filed return not matched yet.
    left: Vec<&'a PreviousForm>,
    fine: SelfCorrectionFine,
    /// The payment deadline of the quarter: before it there is no underpayment to fine.
    due: NaiveDate,
}

/// The annexes of a quarterly return against those of the return it corrects. Empty unless the
/// return is a clarifying one and the journal has the file of the filed one.
pub struct QuarterCorrection<'a>(Option<Filed<'a>>);

/// The lines of an annex about the correction.
#[derive(Debug, Default)]
pub struct AnnexCorrection {
    /// «Податкове зобов'язання, що уточнюється».
    pub filed: Option<Dec2>,
    pub increase: Option<Dec2>,
    pub decrease: Option<Dec2>,
    /// «Розмір штрафу» as a decimal fraction.
    pub share: Option<Dec2>,
    pub fine: Option<Dec2>,
    pub totals: CorrectionTotals,
}

/// The lines of the main form for a kind of annex: «різниця» and «штраф».
#[derive(Debug, Clone, Copy, Default)]
pub struct CorrectionTotals {
    pub difference: Amount,
    pub fine: Amount,
}

impl std::ops::AddAssign for CorrectionTotals {
    fn add_assign(&mut self, other: Self) {
        self.difference += other.difference;
        self.fine += other.fine;
    }
}

impl<'a> QuarterCorrection<'a> {
    pub fn of(ctx: &ReadCtx<'_>, req: &'a FillRequest) -> Result<Self> {
        let previous = match &req.previous {
            Some(previous) if req.state == DocState::Clarifying => previous,
            Some(_) | None => return Ok(Self(None)),
        };
        let to = req.period.last_day();
        let count = PaymentCount::of_policy(&ctx.policy(&req.org, to)?)?;
        // The payment within 10 days after the last filing day (п. 57.1, 250.2, 257.5 ПКУ).
        let due = NormCalendar::load(ctx)?
            .declaration_deadlines(FilingPeriod::Quarter, to, count)?
            .pay;
        Ok(Self(Some(Filed {
            left: previous.forms.iter().collect(),
            fine: SelfCorrectionFine::of(ctx, req.state, req.today)?,
            due,
        })))
    }

    /// The tax `now` of the annex `number` of the form `code` against the filed annex with the same
    /// codes `same`. Of several with the same codes it is the one with the same rows, then the one
    /// with the most of them, then the one with the same tax, then the one with the same number: a
    /// source or a site gone since shifts the numbers. `total` is the tag of the tax. An object the filed return did not have
    /// is an increase from zero.
    pub fn compare(
        &mut self,
        code: &str,
        number: u32,
        same: &Same<'_>,
        total: &str,
        now: Amount,
    ) -> Result<AnnexCorrection> {
        let Some(filed) = &mut self.0 else {
            return Ok(AnnexCorrection::default());
        };
        let matches = |form: &PreviousForm| {
            form.code == code && same.codes.iter().all(|(tag, v)| form.text(tag) == Some(*v))
        };
        let number = number.to_string();
        let place = filed
            .left
            .iter()
            .enumerate()
            .filter(|(_, f)| matches(f))
            .max_by_key(|(place, f)| {
                (
                    same.likeness(f),
                    f.number(total).is_ok_and(|was| Amount::new(was) == now),
                    f.text("HNUM") == Some(number.as_str()),
                    std::cmp::Reverse(*place),
                )
            })
            .map(|(place, _)| place);
        let was = match place {
            Some(place) => filed_amount(filed.left.remove(place), total)?,
            None => Amount::ZERO,
        };
        Ok(filed.lines(was, now))
    }

    /// The filed annexes of the form `code` no annex of this return matched: their objects have no
    /// tax in the quarter any more, and the return shows the decrease to zero.
    pub fn dropped(
        &mut self,
        code: &str,
        total: &str,
    ) -> Result<Vec<(&'a PreviousForm, AnnexCorrection)>> {
        let Some(filed) = &mut self.0 else {
            return Ok(Vec::new());
        };
        let (dropped, left) = std::mem::take(&mut filed.left)
            .into_iter()
            .partition::<Vec<_>, _>(|f| f.code == code);
        filed.left = left;
        dropped
            .into_iter()
            .map(|form| Ok((form, filed.lines(filed_amount(form, total)?, Amount::ZERO))))
            .collect()
    }
}

impl Filed<'_> {
    fn lines(&self, was: Amount, now: Amount) -> AnnexCorrection {
        let difference = now - was;
        let increase = difference.max_of(Amount::ZERO);
        let share = self
            .fine
            .share_for(Some(self.due))
            .filter(|_| increase.is_positive());
        let fine = match share {
            Some(_) => self.fine.amount_of(increase),
            None => Amount::ZERO,
        };
        AnnexCorrection {
            filed: nonzero(was),
            increase: nonzero(increase),
            decrease: nonzero((-difference).max_of(Amount::ZERO)),
            share,
            fine: nonzero(fine),
            totals: CorrectionTotals { difference, fine },
        }
    }
}

fn filed_amount(form: &PreviousForm, tag: &str) -> Result<Amount> {
    form.number(tag)
        .map(Amount::new)
        .map_err(|e| Error::internal(format!("попередня декларація: {e}")))
}

/// The heading of a clarifying quarterly return and of its annexes: «податковий період, що
/// уточнюється» and the registration number of the filed return.
macro_rules! corrected_heading {
    ($form:ident, $number:ident, $req:expr) => {
        corrected_heading!($form, $number = $req.corrected_number(), $req)
    };
    ($form:ident, $number:ident = $value:expr, $req:expr) => {
        if $req.state == module_sdk_ledger::xml::DocState::Clarifying {
            let end = $req.period.last_day();
            $form.HZKVP = Some(module_sdk_ledger::xml::forms::Int::from(
                Period::of(end).quarter(),
            ));
            $form.HZYP = Some(module_sdk_ledger::xml::forms::Int::from(
                chrono::Datelike::year(&end),
            ));
            $form.$number = $value;
        }
    };
}
pub(super) use corrected_heading;
