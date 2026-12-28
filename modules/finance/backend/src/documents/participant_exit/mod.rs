//! «Вихід учасника» (`finance.participant_exit`): the stake of a participant who leaves the company
//! becomes a debt to it on 672, on the date of the state registration of the exit (Закон № 2275-VIII
//! ст. 24).
//!
//! **The registered capital after the exit** chooses the entries ([`Scheme`]), because the balance of
//! 401 is the capital in the register (Інструкція № 291):
//! * it became smaller by the stake (the common case): Дт 401 Кт 672 the nominal value; what is
//!   paid above it is a loss on the cancellation of an own equity instrument and goes to the share
//!   premium 421, then to the profit, Дт 443 Кт 672 (НП(С)БО 13 п. 28), not to the expenses; paid
//!   below it — Дт 401 Кт 421 the difference. Line 4275 of form № 4;
//! * it did not change (the company took the stake over with a reserve, ст. 25 ч. 1): Дт 452 Кт 672
//!   the whole price (4260) and the reserve Дт 443 Кт 43 (4210).
//!
//! The part of the stake not paid in is not paid out: Дт 401 Кт 46, and the price is in proportion to
//! the part paid (ст. 24 ч. 10).
//!
//! **Taxes.** Nothing is withheld from a resident individual: the income above the contribution is an
//! investment profit that the participant declares (ПКУ пп. 170.2.2, 170.2.9, 168.1.3); annex 4ДФ shows
//! the payment under ознака 112 ([`crate::queries::capital`]). The payment to a nonresident is another
//! norm (пп. 14.1.49) and is refused.

pub mod print {
    pub mod participant_exit_note;
}

use module_sdk_ledger::acc;
use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::core_catalogs::CounterpartyKind;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel;
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTotals, FieldSet, Kind, Ref, TypedRow,
};

use crate::model::draft::{before, header_of, or_zero};
use crate::queries::capital::{self, movement};
use crate::queries::dividends::{is_individual, special_on};
use crate::rules::notices::FinanceNotice;

module_sdk_ledger::document_kind!(
    /// «Вихід учасника».
    pub ParticipantExit = "finance.participant_exit"
);
module_sdk_ledger::typed_document!(ParticipantExit => header = ExitHeader, totals = ExitTotals);

/// The header of «Вихід учасника».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ExitHeader {
    #[field(label = "Учасник", party(role = PARTICIPANT, settles))]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Підстава",
        hint = "Заява учасника (рішення зборів): номер і дата. Дата документа — день державної реєстрації виходу"
    )]
    pub basis: String,
    #[field(
        label = "Номінальна вартість частки",
        read_only,
        hint = "Кредитовий залишок рахунку 401 за учасником на дату виходу"
    )]
    pub nominal: Option<Amount>,
    #[field(
        label = "З неї не внесено",
        read_only,
        hint = "Дебетовий залишок рахунку 46 за учасником: ця частина не виплачується"
    )]
    pub unpaid: Option<Amount>,
    #[field(
        label = "Вартість частки",
        hint = "Вартість усієї частки за оцінкою товариства на день, що передував дню подання заяви (Закон № 2275-VIII ст. 24 ч. 8)"
    )]
    pub share_value: Amount,
    #[field(
        label = "До виплати",
        read_only,
        hint = "Вартість частки пропорційно до внесеної частини (Закон № 2275-VIII ст. 24 ч. 10)"
    )]
    pub to_pay: Option<Amount>,
    #[field(
        label = "Статутний капітал після виходу",
        hint = "Зареєстрований розмір капіталу після виходу. Зменшився на номінал частки — частку вилучено з капіталу (401); не змінився — частка перейшла до товариства (452) з резервним капіталом"
    )]
    pub registered_capital: Amount,
    #[field(
        label = "Спершу зменшити субрахунок 422",
        hint = "Суму понад номінал віднести спершу на інший вкладений капітал (422), решту — на прибуток. Без позначки 422 не змінюється"
    )]
    pub use_contributed: Option<bool>,
}

/// The totals (not shown under the form).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct ExitTotals {
    #[field(no_meta)]
    pub total: Option<Amount>,
}

/// What the registered capital says about the stake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    /// The capital became smaller by the stake.
    Cancelled,
    /// The stake passed to the company.
    TakenOver,
}

/// The stake of the participant in the books.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stake {
    pub nominal: Amount,
    pub unpaid: Amount,
}

impl Stake {
    /// The stake at `at`.
    pub fn read(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        participant: Ref<Counterparty>,
        at: MomentBound,
    ) -> Result<Self> {
        Ok(Stake {
            nominal: -capital::of_participant(ctx, org, capital::CAPITAL, participant, at)?,
            unpaid: capital::of_participant(ctx, org, capital::UNPAID, participant, at)?
                .max_of(Amount::ZERO),
        })
    }

    /// The part of the nominal value paid in.
    pub fn paid(&self) -> Amount {
        self.nominal - self.unpaid
    }

    /// The price in proportion to the part paid in.
    pub fn payable(&self, share_value: Amount) -> Amount {
        if self.unpaid.is_zero() {
            return share_value;
        }
        // A stake with no nominal value has no part paid in; the checks refuse it.
        match (share_value.exact() * self.paid().exact()).checked_div(self.nominal.exact()) {
            Some(value) => value.round(kernel::Rounding::Kopeck),
            None => Amount::ZERO,
        }
    }

    /// The entries by the capital registered: `before` less the stake, or unchanged.
    pub fn scheme(&self, before: Amount, after: Amount) -> Option<Scheme> {
        if after == before - self.nominal {
            Some(Scheme::Cancelled)
        } else if after == before {
            Some(Scheme::TakenOver)
        } else {
            None
        }
    }
}

/// Registers the document type and its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(ParticipantExit)
        .print(print::participant_exit_note::ParticipantExitNote)
        .typed::<ParticipantExit>()
        .invariants();
    m.menu(Menu::place(
        ItemRef::of::<ParticipantExit>(),
        Placement::new("closing", "documents", 48).visible(Visibility::legal_entity()),
    ));
}

impl DocInvariants for ParticipantExit {
    type Reading = DocDraft<ParticipantExit>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let f = ExitHeader::F;
        if doc.header.share_value.is_some_and(|v| !v.is_positive()) {
            errors.push(FieldError::new(
                f.share_value.name(),
                "Вартість частки має бути більшою за нуль",
            ));
        }

        let Some(participant) = doc.header.counterparty else {
            return Ok(());
        };
        if capital::kind_of(ctx, &participant.id())? == Some(CounterpartyKind::Nonresident) {
            errors.push(FieldError::new(
                f.counterparty.name(),
                super::common::NONRESIDENT_STAKE,
            ));
        }

        let at = before(&doc.doc);
        let stake = Stake::read(ctx, &doc.doc.org, participant, at)?;
        if !stake.nominal.is_positive() {
            errors.push(FieldError::new(
                f.counterparty.name(),
                "За учасником немає частки на рахунку 401. Якщо капітал введено без розподілу між учасниками, розподіліть його «Ручною операцією»",
            ));
            return Ok(());
        }

        let Some(after) = doc.header.registered_capital else {
            return Ok(());
        };
        let before = capital::credit_of(ctx, &doc.doc.org, capital::CAPITAL, at)?;
        match stake.scheme(before, after) {
            Some(Scheme::Cancelled) => {}
            Some(Scheme::TakenOver) if stake.unpaid.is_zero() => {}
            Some(Scheme::TakenOver) => errors.push(FieldError::new(
                f.registered_capital.name(),
                "Частку внесено не повністю: спершу зменште капітал на невнесену частину документом «Зміна статутного капіталу»",
            )),
            None => errors.push(FieldError::new(
                f.registered_capital.name(),
                format!(
                    "Капітал після виходу має бути {} (зменшився на номінал частки) або {} (частка перейшла до товариства): на рахунку 401 зараз {}",
                    kernel::format_amount_ua(before - stake.nominal),
                    kernel::format_amount_ua(before),
                    kernel::format_amount_ua(before)
                ),
            )),
        }
        Ok(())
    }
}

impl DocumentType for ParticipantExit {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(ParticipantExit::CODE, "Вихід учасника", "Виходи учасників")
            .total_labels(&[total_labels::TOTAL])
            .number_prefix("ВУ-")
            .writes_entries()
            .header_of::<ExitHeader>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let f = ExitHeader::F;
        let h = header_of::<ExitHeader>(&doc.header);
        doc.totals = Row::new();
        let Some(participant) = h.counterparty else {
            return Ok(());
        };
        let at = before(doc);
        let stake = Stake::read(ctx, &doc.org, participant, at)?;
        doc.header.write(f.nominal, stake.nominal);
        doc.header.write(f.unpaid, stake.unpaid);
        let payable = stake.payable(or_zero(h.share_value));
        doc.header.write(f.to_pay, payable);
        doc.totals.write(ExitTotals::F.total, payable);
        Ok(())
    }

    /// Reminds a resident of Дія Сіті on the special conditions of the tax on withdrawn capital (ПКУ
    /// пп. 135.2.1.2: a payment above the contribution is its object). Its last paragraph excludes a
    /// payment to an individual that п. 170.2 takes into account, as it does an exit (пп. 170.2.2).
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        let h = header_of::<ExitHeader>(&doc.header);
        let above = match (h.to_pay, h.nominal, h.unpaid) {
            (Some(payable), Some(nominal), Some(unpaid)) => payable - (nominal - unpaid),
            _ => return Ok(()),
        };
        let Some(participant) = h.counterparty else {
            return Ok(());
        };
        let individual = capital::kind_of(ctx, &participant.id())?.is_some_and(is_individual);
        if above.is_positive() && !individual && special_on(ctx, &doc.org, doc.date)? {
            out.notice(
                Notice::new(
                    FinanceNotice::ExitWithdrawnCapital,
                    format!(
                        "Виплата понад внесок ({}) — об'єкт податку на виведений капітал, якщо учасник сам не резидент Дія Сіті на особливих умовах: на дату виплати введіть документ «Операція з виведення капіталу»",
                        kernel::format_amount_ua(above)
                    ),
                )
                .at(ExitHeader::F.share_value.name()),
            );
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = ExitHeader::read(&doc.header)?;
        let participant = h.counterparty.id();
        let stake = Stake::read(ctx, &doc.org, h.counterparty, ctx.at())?;
        let before = capital::credit_of(ctx, &doc.org, capital::CAPITAL, ctx.at())?;
        let Some(scheme) = stake.scheme(before, h.registered_capital) else {
            return Err(Error::field(
                ExitHeader::F.registered_capital.name(),
                "Капітал після виходу не відповідає частці учасника на рахунку 401",
            ));
        };
        let mut exit = Exit {
            ctx,
            participant,
            what: format!(
                "{} ({})",
                ctx.names().get(&participant.to_string()),
                h.basis
            ),
            set: MovementSet::new(),
        };
        let payable = stake.payable(h.share_value);
        match scheme {
            Scheme::Cancelled => {
                exit.cancel(doc, &stake, payable, h.use_contributed == Some(true))?;
            }
            Scheme::TakenOver => exit.take_over(payable)?,
        }
        Ok(exit.set)
    }
}

/// The posting of an exit.
struct Exit<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    participant: Id,
    what: String,
    set: MovementSet,
}

impl Exit<'_, '_> {
    fn entry(
        &mut self,
        accounts: (&str, &str),
        amount: Amount,
        movement: &str,
        content: &str,
    ) -> Result<()> {
        if amount.is_positive() {
            self.set.entry(capital::entry(
                self.ctx,
                accounts,
                amount,
                self.participant,
                movement,
                format!("{content}: {}", self.what),
            )?);
        }
        Ok(())
    }

    /// The stake leaves the registered capital.
    fn cancel(
        &mut self,
        doc: &Document,
        stake: &Stake,
        payable: Amount,
        use_contributed: bool,
    ) -> Result<()> {
        let premium = acc::SHARE_PREMIUM.code();
        let (capital, debt) = (capital::CAPITAL, capital::PAYABLE);
        self.entry(
            (capital, capital::UNPAID),
            stake.unpaid,
            movement::OTHER,
            "Невнесена частина частки",
        )?;

        let nominal = stake.paid().min_of(payable);
        self.entry(
            (capital, debt),
            nominal,
            movement::WITHDRAWAL,
            "Вихід учасника, номінал частки",
        )?;
        self.entry(
            (capital, premium),
            stake.paid() - nominal,
            movement::WITHDRAWAL,
            "Вихід учасника, виплата менша за номінал",
        )?;

        let mut above = payable - nominal;
        let mut sources = vec![premium];
        if use_contributed {
            sources.push(acc::OTHER_CONTRIBUTED_CAPITAL.code());
        }
        for source in sources {
            let has = capital::credit_of(self.ctx, &doc.org, source, self.ctx.at())?;
            let part = above.min_of(has.max_of(Amount::ZERO));
            self.entry(
                (source, debt),
                part,
                movement::WITHDRAWAL,
                "Вихід учасника, понад номінал за рахунок вкладеного капіталу",
            )?;
            above -= part;
        }
        self.entry(
            (acc::PROFIT_USED.code(), debt),
            above,
            movement::WITHDRAWAL,
            "Вихід учасника, понад номінал за рахунок прибутку",
        )
    }

    /// The stake passes to the company with a reserve in the amount of its price.
    fn take_over(&mut self, payable: Amount) -> Result<()> {
        self.entry(
            (acc::WITHDRAWN_CONTRIBUTIONS.code(), capital::PAYABLE),
            payable,
            movement::BUYBACK,
            "Частка учасника перейшла до товариства",
        )?;
        self.entry(
            (acc::PROFIT_USED.code(), acc::RESERVE_CAPITAL.code()),
            payable,
            movement::RESERVE,
            "Резервний капітал на вартість частки товариства",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    #[test]
    fn a_stake_paid_in_part_is_paid_out_in_proportion() {
        // Закон № 2275-VIII ст. 24 ч. 10: 260 000 × 150 000 / 200 000
        let stake = Stake {
            nominal: a("200000"),
            unpaid: a("50000"),
        };
        assert_eq!(stake.paid(), a("150000"));
        assert_eq!(stake.payable(a("260000")), a("195000"));
    }

    #[test]
    fn the_registered_capital_chooses_the_entries() {
        let stake = Stake {
            nominal: a("200000"),
            unpaid: Amount::ZERO,
        };
        let before = a("500000");
        assert_eq!(stake.scheme(before, a("300000")), Some(Scheme::Cancelled));
        assert_eq!(stake.scheme(before, before), Some(Scheme::TakenOver));
        assert_eq!(stake.scheme(before, a("400000")), None);
    }
}
