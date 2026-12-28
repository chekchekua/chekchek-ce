//! The check of the year-end closing «Інвентаризація перед річною звітністю» (Закон № 996-XIV
//! ст. 10 ч. 1; Положення про інвентаризацію № 879, розд. I п. 7, 10): it names the objects on the
//! books that no count of the program covers in its term. It is a reminder, never an error: the
//! count may be drawn up on paper, and on the territories of the combat actions it waits for a safe
//! access (розд. I п. 8).

use chrono::Datelike;
use module_sdk_ledger::closing::{YearCloseCheck, YearCloseChecks};
use module_sdk_ledger::kernel::format_date_ua;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::queries::annual_count::{in_words, uncounted};
use crate::rules::notices::ClosingNotice;

struct AnnualCounts;

impl YearCloseCheck for AnnualCounts {
    fn check(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        _from: Date,
        to: Date,
    ) -> Result<Vec<Diagnostic>> {
        let missing = uncounted(ctx, org, to, to)?;
        if missing.is_empty() {
            return Ok(Vec::new());
        }
        let text = format!(
            "Перед річною фінансовою звітністю на {} не проведено інвентаризацію: {}. Строки: запаси, необоротні активи й розрахунки — від 01.10.{year}, каса, кошти в банку й незавершене виробництво — від 01.11.{year}, нерухомість — раз на три роки (Положення № 879, розд. I п. 7, 10)",
            format_date_ua(to),
            in_words(ctx, &missing),
            year = to.year()
        );
        Ok(vec![
            Notice::new(ClosingNotice::AnnualCountMissing, text).into(),
        ])
    }
}

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<YearCloseChecks>(AnnualCounts);
}
