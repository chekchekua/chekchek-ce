//! The warnings of a month's depreciation: what the closing step says about an asset that it cannot
//! depreciate, or depreciates with a remark. When each of them applies is decided in
//! [`super::period`].

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::kernel::words;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use super::period::{Accrual, PeriodAccruals};
use crate::domain::accelerated::Breach;
use crate::domain::estimates::{ChangeKind, Remark};
use crate::domain::term::Months;
use crate::domain::text::fmt_uah;
use crate::model::catalogs::fixed_asset::estimate_history::Correction;
use crate::model::catalogs::fixed_asset::{ResidualProblem, TermProblem};
use crate::model::{AssetCard, CATALOG};
use crate::rules::notices::AssetsNotice;

/// The card of an asset in use cannot be read.
pub(super) fn invalid_card(item: &CatalogItem, error: &Error) -> Diagnostic {
    Notice::new(
        AssetsNotice::CardInvalid,
        format!("Амортизацію «{}» не нараховано: {error}", item.name),
    )
    .cause("Картка необоротного активу заповнена не повністю або некоректно")
    .link(catalog_link(Ref::new(item.id)))
    .into()
}

/// The card breaches the conditions of the accelerated tax depreciation in the month.
pub(super) fn acceleration_ended(card: &AssetCard, period: Period, breach: &Breach) -> Diagnostic {
    Notice::new(
        AssetsNotice::AccelerationEnded,
        format!(
            "{}: за {} умови прискореної податкової амортизації порушено — нараховані за п. 43-1 підрозд. 4 розд. XX ПКУ {} збільшують фінансовий результат (рядок 4.1.17.1 додатка РІ), амортизація тих самих місяців за п. 138.3 ПКУ {} зменшує його (рядок 4.2.16.1)",
            card.title(),
            period.label_ua(),
            fmt_uah(breach.accelerated),
            fmt_uah(breach.regular)
        ),
    )
    .cause("У картці вказано дату, з якої об'єкт не використовується у власній господарській діяльності або прискореної амортизації більше не застосовують")
    .link(catalog_link(card.id))
    .into()
}

/// A remark on a revaluation or an impairment of the asset for the closing of `period`.
pub(super) fn value_changed(card: &AssetCard, period: Period, remark: Remark) -> Diagnostic {
    match remark {
        Remark::WithinMonth(date, kind) => value_changed_within(card, period, (date, kind)),
        Remark::ImpairedBeforeUpdate(date) => impaired_before_update(card, period, date),
    }
}

/// An impairment of `date` in a month closed by an earlier version of the program.
fn impaired_before_update(card: &AssetCard, period: Period, date: Date) -> Diagnostic {
    Notice::new(
        AssetsNotice::ImpairedBeforeUpdate,
        format!(
            "{}: після зменшення чи відновлення корисності {} попередня версія програми нараховувала амортизацію неправильно; з {} вона рахується від залишкової вартості на решту строку, закриті місяці не змінено",
            card.title(),
            module_sdk_ledger::kernel::format_date_ua(date),
            module_sdk_ledger::kernel::format_date_ua(period.first_day())
        ),
    )
    .cause("Попередня версія приймала суму втрати за нараховану амортизацію. Звірте амортизацію місяців після проводки; якщо різниця суттєва, виправте її бухгалтерською довідкою (НП(С)БО 6 п. 4)")
    .link(catalog_link(card.id))
    .into()
}

/// The value of the asset was changed on `date`, which is not the last day of `period`.
fn value_changed_within(
    card: &AssetCard,
    period: Period,
    (date, kind): (Date, ChangeKind),
) -> Diagnostic {
    let day = module_sdk_ledger::kernel::format_date_ua(date);
    let next = period.next().label_ua();
    let text = match kind {
        ChangeKind::Revaluation => format!(
            "{}: переоцінку проведено {day}, не останнім днем місяця. Переоцінку проводять на дату балансу (НП(С)БО 7 п. 16); амортизація від переоціненої вартості почнеться за {next}",
            card.title()
        ),
        ChangeKind::Impairment => format!(
            "{}: зменшення чи відновлення корисності проведено {day}, не останнім днем місяця; амортизація від нової залишкової вартості почнеться за {next}",
            card.title()
        ),
    };
    Notice::new(AssetsNotice::ValueChangedWithinMonth, text)
        .cause("Амортизація місяця проводки рахується від попередньої вартості. Якщо нова вартість визначена на кінець попереднього місяця, проведіть її останнім днем того місяця, до його закриття")
        .link(catalog_link(card.id))
        .into()
}

/// Accumulated depreciation on 114.
pub(super) fn not_depreciable(card: &AssetCard, accumulated: Amount) -> Diagnostic {
    Notice::new(
        AssetsNotice::NotDepreciableAccumulated,
        format!(
            "{}: на субрахунку 114 «Природні ресурси» накопичено знос {}, хоча вартість природних ресурсів не амортизується (НП(С)БО 7 «Основні засоби», п. 22); нового зносу не нараховано",
            card.title(),
            fmt_uah(accumulated)
        ),
    )
    .cause("Знос введено залишками або ручною операцією: програма природні ресурси не амортизує")
    .link(catalog_link(card.id))
    .into()
}

/// The month is not depreciated: the tax useful life is not the lawful one.
pub(super) fn tax_term(accrual: &Accrual, period: Period, problem: &TermProblem) -> Diagnostic {
    let Accrual {
        card,
        commissioned_on,
        ..
    } = accrual;
    let (code, cause, fix) = match problem {
        TermProblem::BelowMinimum(years) => (
            AssetsNotice::TaxTermBelowMinimum,
            "Податковий строк корисного використання не може бути меншим за мінімально допустимий строк податкової групи на дату введення в експлуатацію — і для об'єктів, введених на особливих умовах Дія Сіті (пп. 138.3.3 ПКУ)",
            format!(
                "Відкрийте картку і вкажіть податковий строк не менший за {} міс.: зміна діє з першого ненарахованого місяця. Потім повторіть закриття. {}",
                Months::of_years(*years),
                Correction::Term.advice()
            ),
        ),
        TermProblem::NotLawful(l) => (
            AssetsNotice::TaxTermNotLawful,
            "Податковий строк основного засобу визначає пп. 138.3.3 ПКУ: бухгалтерський строк, якщо він не менший за мінімально допустимий строк податкової групи на дату введення в експлуатацію, інакше — мінімальний",
            format!(
                "Відкрийте картку і запишіть її: податковий строк заповниться за нормою ({} міс.), зміна діє з першого ненарахованого місяця. Потім повторіть закриття. {}",
                l.months,
                Correction::Term.advice()
            ),
        ),
    };
    Notice::new(
        code,
        format!(
            "Амортизацію {} за {} не нараховано: {}",
            card.title(),
            period.label_ua(),
            problem.text_on(card, *commissioned_on)
        ),
    )
    .cause(format!("{cause}. {fix}"))
    .link(catalog_link(card.id))
    .into()
}

/// The month is not depreciated: the tax residual value is not the accounting one.
pub(super) fn tax_residual(
    card: &AssetCard,
    period: Period,
    problem: &ResidualProblem,
) -> Diagnostic {
    Notice::new(
        AssetsNotice::TaxResidualNotLawful,
        format!(
            "Амортизацію {} за {} не нараховано: {}. {}",
            card.title(),
            period.label_ua(),
            problem.text_on(card),
            Correction::Residual.advice()
        ),
    )
    .cause("Окремої податкової ліквідаційної вартості Податковий кодекс не встановлює: податкову амортизацію розраховують за НП(С)БО з тією самою ліквідаційною вартістю, що в бухгалтерському обліку (пп. 138.3.1 ПКУ, НП(С)БО 7 п. 4)")
    .link(catalog_link(card.id))
    .into()
}

/// The accumulated tax depreciation `entered` with the opening balances is `gap` less than the tax
/// plan on their date (more, if the gap is negative).
pub(super) fn tax_opening_gap(
    card: &AssetCard,
    period: Period,
    entered: Amount,
    gap: Amount,
) -> Diagnostic {
    Notice::new(
        AssetsNotice::TaxOpeningGap,
        format!(
            "{}: податковий знос у вступних залишках {} — {} за плановий на дату залишків {}; податкову амортизацію за {} нараховано лише за місяць, різниця {} лишається в податковій залишковій вартості",
            card.title(),
            fmt_uah(entered),
            if gap.is_positive() { "менший" } else { "більший" },
            fmt_uah(entered + gap),
            period.label_ua(),
            fmt_uah(gap.abs()),
        ),
    )
    .cause("Податкова амортизація місяця — це сума за місяць за податковим планом картки: амортизація податкових періодів до початку обліку в програмі належить тим періодам (ПКУ пп. 138.3.1, п. 50.1); недонараховану амортизацію минулих періодів відображають уточнюючим розрахунком (п. 50.1 ПКУ)")
    .link(catalog_link(card.id))
    .into()
}

/// The card has a method that НП(С)БО 7 п. 27 does not allow on its account.
pub(super) fn method_not_allowed(card: &AssetCard, problem: &str) -> Diagnostic {
    Notice::new(
        AssetsNotice::MethodNotAllowed,
        format!("{}: {problem}", card.title()),
    )
    .cause("Картку записано до перевірки методу амортизації інших необоротних матеріальних активів")
    .link(catalog_link(card.id))
    .into()
}

/// The production method without an output for the month.
pub(super) fn no_output(card: &AssetCard, period: Period) -> Diagnostic {
    Notice::new(
        AssetsNotice::ProductionNoOutput,
        format!(
            "{}: за {} не введено виробіток, амортизацію виробничим методом не нараховано",
            card.title(),
            period.label_ua()
        ),
    )
    .cause("Для виробничого методу сума амортизації залежить від фактичного обсягу продукції (робіт) за місяць")
    .link(catalog_link(card.id))
    .into()
}

/// An asset held for sale, on 286 at `carrying`, was not valued at the balance sheet date.
pub(super) fn held_not_valued(card: &AssetCard, carrying: Amount, date: Date) -> Diagnostic {
    Notice::new(
        AssetsNotice::HeldForSaleNotValued,
        format!(
            "{} (286, {}): на дату балансу {} немає оцінки за меншою з балансової вартості й чистої вартості реалізації (НП(С)БО 27 розд. II п. 9). Створіть документ «Оцінка утримуваних для продажу» на {}",
            card.title(),
            fmt_uah(carrying),
            module_sdk_ledger::kernel::format_date_ua(date),
            module_sdk_ledger::kernel::format_date_ua(date)
        ),
    )
    .cause("Необоротні активи, утримувані для продажу, на дату балансу відображаються за найменшою з двох величин: балансовою вартістю або чистою вартістю реалізації. Дата балансу — кінець року, а для підприємства, що складає проміжну фінансову звітність, — і кінець кварталу; мікропідприємству, яке подає лише річну звітність, укажіть категорію «Мікропідприємство» в картці організації")
    .link(catalog_link(card.id))
    .into()
}

/// What is depreciated for the months `from..=to` (one month, unless the preview is asked for a
/// month after unclosed ones); `None` if nothing. A paused month with a breach of п. 43-1 has a row
/// and no depreciation.
pub(crate) fn accrued(accruals: &PeriodAccruals, from: Period, to: Period) -> Option<Diagnostic> {
    let depreciated = |a: &&Accrual| !(a.accounting.is_zero() && a.tax.is_zero());
    let n = accruals.rows.iter().filter(depreciated).count();
    let notice = Notice::new(
        AssetsNotice::DepreciationAccrued,
        format!(
            "Нараховано амортизацію за {}: {n} {}, {} (податкова — {})",
            months_text(from, to),
            objects_word(n),
            fmt_uah(accruals.total_accounting()),
            fmt_uah(accruals.total_tax())
        ),
    );
    (n > 0).then(|| notice.into())
}

/// The warning of the first closing after opening balances whose accumulated depreciation (with the
/// corrections made since) differs from the accounting plan by `gap`.
pub(super) fn opening_gap(
    card: &AssetCard,
    period: Period,
    (entered, planned): (Amount, Amount),
    gap: Amount,
) -> Diagnostic {
    let rest = if gap.is_positive() {
        "не донараховується: після строку корисного використання нарахування триває тією самою місячною сумою, доки залишкова вартість не дорівнюватиме ліквідаційній"
    } else {
        "не сторнується: нарахування завершиться раніше, щойно залишкова вартість дорівнюватиме ліквідаційній"
    };
    Notice::new(
        AssetsNotice::OpeningGap,
        format!(
            "{}: знос у вступних залишках {} — {} за плановий на дату залишків {}; амортизацію за {} нараховано лише за місяць за первісними параметрами картки, різниця {} {rest}",
            card.title(),
            fmt_uah(entered),
            if entered < planned { "менший" } else { "більший" },
            fmt_uah(planned),
            period.label_ua(),
            fmt_uah(gap.abs()),
        ),
    )
    .cause(format!(
        "Накопичений знос у вступних залишках — історичний факт: програма не донараховує пропущену амортизацію і не перераховує місячну суму (НП(С)БО 7 «Основні засоби», п. 26, 29). Помилку минулих років виправляють окремою операцією через нерозподілений прибуток (Дт 441 Кт {} за об'єктом, НП(С)БО 6 п. 4); якщо змінився очікуваний строк використання — перегляньте строк у картці (НП(С)БО 7 п. 25)",
        card.class.depreciation_account
    ))
    .link(catalog_link(card.id))
    .into()
}

/// The warning of a preview of `to` whose amounts include the depreciation of the unclosed months
/// from `from` on: the plan catches them up.
pub(crate) fn unclosed_months(from: Period, to: Period) -> Diagnostic {
    let n = from.through(to).count();
    let unclosed = months_text(from, to.prev());
    Notice::new(
        AssetsNotice::DepreciationOfUnclosedMonths,
        format!(
            "Суми — за {n} {}: {} ще не закрито, тож його амортизацію додано до амортизації за {}",
            words::plural(n, ["місяць", "місяці", "місяців"]),
            unclosed,
            to.label_ua(),
        ),
    )
    .into()
}

/// «січень 2027», «грудень 2026 – січень 2027».
fn months_text(from: Period, to: Period) -> String {
    if from == to {
        return to.label_ua();
    }
    format!("{} – {}", from.label_ua(), to.label_ua())
}

fn objects_word(n: usize) -> &'static str {
    words::plural(n, ["об'єкт", "об'єкти", "об'єктів"])
}

fn catalog_link(asset: Ref<FixedAsset>) -> Link {
    Link::Catalog {
        catalog_type: CATALOG.to_string(),
        id: asset.id(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plural_forms() {
        assert_eq!(objects_word(1), "об'єкт");
        assert_eq!(objects_word(3), "об'єкти");
        assert_eq!(objects_word(5), "об'єктів");
        assert_eq!(objects_word(11), "об'єктів");
        assert_eq!(objects_word(12), "об'єктів");
        assert_eq!(objects_word(21), "об'єкт");
        assert_eq!(objects_word(22), "об'єкти");
    }
}
