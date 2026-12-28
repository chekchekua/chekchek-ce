//! The year of № 1-підприємництво whose books started after 1 January: the form covers a calendar
//! year, and the program has only the months from the start. The totals of the earlier months
//! («Обороти до початку обліку») have no kinds of activity, products or workers, so the form does
//! not take them; the remarks say which figures to add and give the totals that are known.

use module_sdk_ledger::acc;
use module_sdk_ledger::format::money;
use module_sdk_ledger::kernel::format_date_ua;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::year_frame::{PreStartPart, YearFrame};

use crate::rules::notices::survey::SurveyNotice;

/// The costs of the operating activity by function: 90–94.
const OPERATING_COSTS: [&str; 5] = [
    acc::COST_OF_SALES.code(),
    acc::OVERHEADS.code(),
    acc::ADMINISTRATIVE_EXPENSES.code(),
    acc::SELLING_EXPENSES.code(),
    acc::OTHER_OPERATING_EXPENSES.code(),
];

/// The remarks on a year in two parts; none when the books cover the year.
pub(super) fn remarks(ctx: &ReadCtx<'_>, frame: &YearFrame) -> Result<Vec<Notice>> {
    let Some((first, before)) = frame.pre_start_range() else {
        return Ok(Vec::new());
    };
    let start = format_date_ua(frame.books_from());
    let (first, before) = (format_date_ua(first), format_date_ua(before));

    let pre = frame.pre_start(ctx)?;
    let known = if pre.has(&PreStartPart::Turnovers) {
        let (returned, sold) = pre.turnover(acc::SALES_REVENUE.code());
        let costs: Amount = OPERATING_COSTS
            .iter()
            .map(|account| {
                let (dr, cr) = pre.turnover(account);
                dr - cr
            })
            .sum();
        format!(
            "За документом «Обороти до початку обліку» дохід від реалізації за ці місяці — {}, витрати операційної діяльності (90–94) — {}",
            money(sold - returned),
            money(costs)
        )
    } else {
        "Підсумків за ці місяці теж немає: документ «Обороти до початку обліку» не внесено".into()
    };

    let remark = |text| Notice::new(SurveyNotice::Remark, text);
    Ok(vec![
        remark(format!(
            "Доходи, витрати, оплата праці, рух запасів і необоротних активів охоплюють не весь рік, а лише місяці з {start}, з початку обліку в програмі. {known}. Додайте до бланка показники за {first}–{before} за видами діяльності й продукції з попередньої програми",
        )),
        remark(format!(
            "Кількість відпрацьованих годин (ряд. 601): години штатних працівників і зовнішніх сумісників — лише з {start}, з початку обліку в програмі; за {first}–{before} їх у програмі немає. Додайте їх до рядка з попередніх облікових даних (табелів)",
        )),
        remark(format!(
            "Показники «на початок року» (розділ III гр. 11, 13, 15; розділ VII ряд. 700 гр. 1; розділ VIII первісна й залишкова вартість на початок року) взято з вступних залишків на {before} — це стан на день перед початком обліку в програмі, а не на {first}. Якщо до початку обліку був рух, виправте їх за даними попередньої програми",
        )),
    ])
}
