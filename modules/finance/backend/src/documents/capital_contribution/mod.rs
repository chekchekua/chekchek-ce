//! «Внесок майна до статутного капіталу» (`finance.capital_contribution`): fixed assets, intangible
//! assets and stock that a participant contributes, at the fair value the participants agreed (НП(С)БО
//! 7 п. 10 абз. 2; НП(С)БО 9 п. 11). A contribution in money is a bank or cash receipt (Дт 311 Кт 46).
//!
//! **Entries.** The property (Дт 152, 153, 154 by the account of the card; Дт 28, 20, 22 by the item)
//! goes against the debt of the participant, Кт 46 (line 4245 of form № 4). What is above the debt is
//! the other contributed capital, Кт 422 (4240), and only when the accountant says so. An asset is then
//! put into use by «Введення в експлуатацію»; its tax value is its accounting one (ПКУ пп. 138.3.1).
//!
//! **VAT.** A contribution of property is a supply (ПКУ пп. 14.1.191), and the recipient has a tax
//! credit by the registered tax invoice (пп. 198.1 «б», п. 198.6). Whether the agreed value includes the
//! VAT, the law does not say, so the document asks ([`Valuation`]). A recipient that is not a VAT payer
//! has the VAT in the cost.

pub mod print {
    pub mod capital_contribution_act;
}

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::resolve;
use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::assets::{FixedAsset, FixedAssetData};
use module_sdk_ledger::core_catalogs::{
    EquityMovement, ItemData, ItemKind, PURCHASE_CONTRACTS, item_accounts,
};
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::{GrossAmount, NetAmount};
use module_sdk_ledger::kinds::{Contract, Counterparty, Item, Warehouse};
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::StockMove;
use module_sdk_ledger::stock::register::STOCK;
use module_sdk_ledger::typed::{
    Account, DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldEnum, FieldSet, Kind,
    Ref, TypedRow,
};
use module_sdk_ledger::vat::{VatEvent, VatRates};

use crate::model::draft::{before, header_of, or_zero, rows_of};
use crate::queries::capital::{self, movement};

module_sdk_ledger::document_kind!(
    /// «Внесок майна до статутного капіталу».
    pub CapitalContribution = "finance.capital_contribution"
);
module_sdk_ledger::typed_document!(
    CapitalContribution => header = ContributionHeader, tables = ContributionTables, totals = ContributionTotals
);

/// Whether the agreed value includes the VAT.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Valuation {
    #[value(code = "WITH_VAT", label = "Вартість включає ПДВ")]
    WithVat,
    #[value(code = "WITHOUT_VAT", label = "ПДВ понад вартість")]
    WithoutVat,
}

/// The header of «Внесок майна до статутного капіталу».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ContributionHeader {
    #[field(label = "Учасник", party(role = PARTICIPANT, settles))]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Рішення учасників",
        hint = "Рішення учасників, яке затвердило вартість майна: номер і дата"
    )]
    pub decision: String,
    #[field(
        label = "Договір",
        ctor = module_sdk_ledger::core_catalogs::contract_ref(Self::F.counterparty.name(), PURCHASE_CONTRACTS),
        hint = "Потрібен, якщо учасник — платник ПДВ: за ним очікується податкова накладна"
    )]
    pub contract: Option<Ref<Contract>>,
    #[field(
        label = "ПДВ в оцінці",
        hint = "Якщо учасник — платник ПДВ: чи включає погоджена вартість ПДВ. Закон цього не визначає — вирішують учасники (внесок майна платником ПДВ — постачання, пп. 14.1.191 ПКУ)"
    )]
    pub valuation: Option<Valuation>,
    #[field(
        label = "Перевищення — додатковий вкладений капітал",
        hint = "Майно коштує більше за невнесену частку: різниця — на субрахунок 422, статутний капітал не змінюється"
    )]
    pub above_share: Option<bool>,
}

/// A row of «Необоротні активи».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct AssetRow {
    #[field(key, label = "Необоротний актив")]
    pub asset: Ref<FixedAsset>,
    #[field(label = "Погоджена вартість")]
    pub agreed_value: Amount,
}

/// The item of a row of «Запаси»: a service is not a contribution in kind (НП(С)БО 9 п. 11).
fn contributed_item(f: FieldMeta) -> FieldMeta {
    f.choice(
        ChoiceParam::values(ItemData::F.kind.name(), &[ItemKind::Service.code()])
            .negate()
            .message("«{value}» — послуга: до статутного капіталу вносять майно"),
    )
}

/// A row of «Запаси».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct StockRow {
    #[field(key, label = "Номенклатура", meta = contributed_item)]
    pub item: Ref<Item>,
    #[field(label = "Склад")]
    pub warehouse: Ref<Warehouse>,
    #[field(label = "Кількість")]
    pub qty: Qty,
    #[field(label = "Погоджена вартість")]
    pub agreed_value: Amount,
}

/// The table parts of the document.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct ContributionTables {
    #[table(label = "Необоротні активи")]
    pub assets: Vec<AssetRow>,
    #[table(label = "Запаси")]
    pub goods: Vec<StockRow>,
}

/// The totals under the form.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct ContributionTotals {
    #[field(label = "Сума без ПДВ")]
    pub amount: Option<Amount>,
    #[field(label = "ПДВ")]
    pub vat: Option<Amount>,
    #[field(label = "Усього")]
    pub total: Option<Amount>,
}

const TOTAL_LABELS: [(&str, &str); 3] =
    [total_labels::AMOUNT, total_labels::VAT, total_labels::TOTAL];

/// Registers the document type and its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(CapitalContribution)
        .print(print::capital_contribution_act::CapitalContributionAct)
        .typed::<CapitalContribution>()
        .invariants();
    m.menu(Menu::place(
        ItemRef::of::<CapitalContribution>(),
        Placement::new("closing", "documents", 47).visible(Visibility::legal_entity()),
    ));
}

/// Whether the participant charges the VAT on `on` (a nonresident and an individual never do).
fn charges_vat(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    participant: &Id,
    on: Date,
) -> Result<bool> {
    match ctx.catalog_item_opt(participant)? {
        Some(card) => module_sdk_ledger::vat::counterparty_vat_payer_on(&card.data, on),
        None => Ok(false),
    }
}

/// The value of a row without the VAT and its VAT at the standard rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Valued {
    net: Amount,
    vat: Amount,
}

impl Valued {
    fn gross(self) -> Amount {
        self.net + self.vat
    }
}

/// Splits an agreed value; without a [`Valuation`] there is no VAT in it.
fn split(rates: &VatRates, amount: Amount, valuation: Option<Valuation>) -> Result<Valued> {
    let split = match valuation {
        None => {
            return Ok(Valued {
                net: amount,
                vat: Amount::ZERO,
            });
        }
        Some(Valuation::WithVat) => {
            rates.in_gross(rates.standard()?, GrossAmount::from_amount(amount))
        }
        Some(Valuation::WithoutVat) => {
            rates.on_net(rates.standard()?, NetAmount::from_amount(amount))
        }
    };
    Ok(Valued {
        net: split.net().amount(),
        vat: split.vat(),
    })
}

/// The key of the card field «Рахунок капітальних інвестицій» of the fixed assets module: a card of
/// 102–109 may choose 151 or 152 itself.
const CAPITAL_ACCOUNT_KEY: &str = "capitalAccount";

/// The capital account of an asset, the one its commissioning takes the cost from: the choice of the
/// card, otherwise by its account (Інструкція № 291: 151 for 103, 152 for the other 10, 153 for 11,
/// 154 for 12).
fn capital_account(card: &CatalogItem) -> Result<String> {
    let chosen = card
        .data
        .get(CAPITAL_ACCOUNT_KEY)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|a| !a.is_empty());
    if let Some(chosen) = chosen {
        return Ok(chosen.to_string());
    }

    let account = card.data_draft::<FixedAssetData>().strict()?.account;
    let under = |group: &str| {
        account
            .as_ref()
            .is_some_and(|a| a.code().starts_with(group))
    };
    let of = if under(acc::BUILDINGS.code()) {
        acc::CAPITAL_CONSTRUCTION.code()
    } else if under(acc::OTHER_TANGIBLE_ASSETS.code()) {
        acc::OTHER_TANGIBLE_ASSET_ACQUISITION.code()
    } else if under(acc::INTANGIBLE_ASSETS.code()) {
        acc::INTANGIBLE_ASSET_ACQUISITION.code()
    } else {
        acc::FIXED_ASSET_ACQUISITION.code()
    };
    Ok(of.to_string())
}

impl DocInvariants for CapitalContribution {
    type Reading = DocDraft<CapitalContribution>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let f = ContributionHeader::F;
        let tables = ContributionTables::F;
        if doc.tables.assets.is_empty() && doc.tables.goods.is_empty() {
            errors.push(FieldError::new(
                tables.assets.name(),
                "Додайте майно, яке вносить учасник",
            ));
        }
        for (i, row) in doc.tables.assets.iter().enumerate() {
            if !row.agreed_value.is_some_and(Amount::is_positive) {
                errors.push(tables.assets.row_error(
                    i,
                    AssetRow::F.agreed_value,
                    "вартість має бути більшою за нуль",
                ));
            }
        }
        for (i, row) in doc.tables.goods.iter().enumerate() {
            if !row.agreed_value.is_some_and(Amount::is_positive) {
                errors.push(tables.goods.row_error(
                    i,
                    StockRow::F.agreed_value,
                    "вартість має бути більшою за нуль",
                ));
            }
            if !row.qty.is_some_and(Qty::is_positive) {
                errors.push(tables.goods.row_error(
                    i,
                    StockRow::F.qty,
                    "кількість має бути більшою за нуль",
                ));
            }
        }

        let Some(participant) = doc.header.counterparty else {
            return Ok(());
        };
        if charges_vat(ctx, &participant.id(), doc.doc.date)? {
            if doc.header.valuation.is_none() {
                errors.push(FieldError::new(
                    f.valuation.name(),
                    "Учасник — платник ПДВ: вкажіть, чи включає погоджена вартість ПДВ",
                ));
            }
            if doc.header.contract.is_none() {
                errors.push(FieldError::new(
                    f.contract.name(),
                    "Учасник — платник ПДВ: вкажіть договір, за яким очікується податкова накладна",
                ));
            }
        }

        check_share(doc, ctx, participant, errors)
    }
}

/// What is contributed is within the debt of the participant on 46, unless the accountant puts the
/// excess on 422.
fn check_share(
    doc: &DocDraft<CapitalContribution>,
    ctx: &dyn PostingReads,
    participant: Ref<Counterparty>,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = ContributionHeader::F;
    let at = before(&doc.doc);
    let owed = capital::of_participant(ctx, &doc.doc.org, capital::UNPAID, participant, at)?
        .max_of(Amount::ZERO);
    let total = or_zero(doc.totals.total);
    if total > owed && doc.header.above_share != Some(true) {
        errors.push(FieldError::new(
            f.above_share.name(),
            format!(
                "Внесок {} більший за невнесену частку учасника {} (рахунок 46): зареєструйте капітал документом «Зміна статутного капіталу» або позначте, що перевищення — додатковий вкладений капітал",
                kernel::format_amount_ua(total),
                kernel::format_amount_ua(owed)
            ),
        ));
    }
    Ok(())
}

impl DocumentType for CapitalContribution {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            CapitalContribution::CODE,
            "Внесок майна до статутного капіталу",
            "Внески майна до статутного капіталу",
        )
        .total_labels(&TOTAL_LABELS)
        .number_prefix("ВМК-")
        .moves(&[STOCK, module_sdk_ledger::vat::VAT_EVENTS])
        .totals_of::<ContributionTotals>()
        .header_of::<ContributionHeader>()
        .tables_of::<ContributionTables>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let h = header_of::<ContributionHeader>(&doc.header);
        let valuation = match h.counterparty {
            Some(cp) if charges_vat(ctx, &cp.id(), doc.date)? => h.valuation,
            _ => None,
        };
        let rates = VatRates::on(ctx, doc.date)?;
        let assets = rows_of(doc, ContributionTables::F.assets);
        let stock = rows_of(doc, ContributionTables::F.goods);
        let amounts = assets
            .iter()
            .filter_map(|r| r.agreed_value)
            .chain(stock.iter().filter_map(|r| r.agreed_value));
        let (mut net, mut vat) = (Amount::ZERO, Amount::ZERO);
        for amount in amounts {
            let v = split(&rates, amount, valuation)?;
            net += v.net;
            vat += v.vat;
        }
        let t = ContributionTotals::F;
        doc.totals = Row::new();
        doc.totals.write(t.amount, net);
        doc.totals.write(t.vat, vat);
        doc.totals.write(t.total, net + vat);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let mut c = Contribution::read(ctx, doc)?;
        for row in doc.table(ContributionTables::F.assets)? {
            c.asset(&row)?;
        }
        for row in doc.table(ContributionTables::F.goods)? {
            c.stock(&row)?;
        }
        c.vat()?;
        Ok(c.set)
    }
}

/// The posting of a contribution.
struct Contribution<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    chart: Chart,
    header: ContributionHeader,
    participant: Id,
    rates: VatRates,
    valuation: Option<Valuation>,
    /// The VAT is a tax credit; otherwise it is in the cost (НП(С)БО 7 п. 8, НП(С)БО 9 п. 9).
    credited: bool,
    /// What the participant still owes on 46.
    owed: Amount,
    vat: Amount,
    total: Amount,
    debt_repaid: Id,
    contributions: Id,
    set: MovementSet,
}

impl<'a, 'c> Contribution<'a, 'c> {
    fn read(ctx: &'a PostingCtx<'c>, doc: &'a Document) -> Result<Self> {
        let header = ContributionHeader::read(&doc.header)?;
        let participant = header.counterparty.id();
        let valuation = if charges_vat(ctx, &participant, doc.date)? {
            header.valuation
        } else {
            None
        };
        let line = |code: &str| -> Result<Id> {
            Ok(ctx.require_catalog_by_code(EquityMovement::CODE, code)?.id)
        };
        Ok(Contribution {
            chart: ctx.chart()?,
            participant,
            rates: VatRates::on(ctx, doc.date)?,
            valuation,
            credited: valuation.is_some() && ctx.is_vat_payer(&doc.org, doc.date)?,
            owed: capital::of_participant(
                ctx,
                &doc.org,
                capital::UNPAID,
                header.counterparty,
                ctx.at(),
            )?
            .max_of(Amount::ZERO),
            vat: Amount::ZERO,
            total: Amount::ZERO,
            debt_repaid: line(movement::DEBT_REPAID)?,
            contributions: line(movement::CONTRIBUTIONS)?,
            set: MovementSet::new(),
            ctx,
            doc,
            header,
        })
    }

    /// The cost of a row and its credit: the debt of the participant, then 422.
    fn value(&mut self, amount: Amount) -> Result<(Amount, Vec<(&'static str, Amount)>)> {
        let v = split(&self.rates, amount, self.valuation)?;
        self.total += v.gross();
        let cost = if self.credited {
            self.vat += v.vat;
            v.net
        } else {
            v.gross()
        };
        let share = cost.min_of(self.owed);
        self.owed -= share;
        let credits = [
            (capital::UNPAID, share),
            (acc::OTHER_CONTRIBUTED_CAPITAL.code(), cost - share),
        ];
        Ok((
            cost,
            credits
                .into_iter()
                .filter(|(_, a)| a.is_positive())
                .collect(),
        ))
    }

    fn subs(&self, account: &str, values: &[(&str, Option<Id>)]) -> Vec<String> {
        resolve::slots_of(&self.chart, account, values)
            .map(Option::unwrap_or_default)
            .to_vec()
    }

    /// The entry of a part of the property.
    fn received(
        &self,
        (account, values): (&str, &[(&str, Option<Id>)]),
        (credit, amount): (&str, Amount),
        content: String,
    ) -> Result<GlEntry> {
        let line = if credit == capital::UNPAID {
            self.debt_repaid
        } else {
            self.contributions
        };
        Ok(GlEntry::between(
            Account::parse(account, &self.chart)?,
            Account::parse(credit, &self.chart)?,
            amount,
        )
        .dr_subs(self.subs(account, values))
        .cr_subs(self.subs(
            credit,
            &[
                (Counterparty::CODE, Some(self.participant)),
                (EquityMovement::CODE, Some(line)),
            ],
        ))
        .content(content))
    }

    fn asset(&mut self, row: &AssetRow) -> Result<()> {
        let card = self.ctx.catalog_item(&row.asset.id())?;
        let account = capital_account(&card)?;
        let (_, credits) = self.value(row.agreed_value)?;
        for credit in credits {
            let entry = self.received(
                (&account, &[(FixedAsset::CODE, Some(card.id))]),
                credit,
                format!("Внесок до статутного капіталу: {}", card.name),
            )?;
            self.set.entry(entry);
        }
        Ok(())
    }

    fn stock(&mut self, row: &StockRow) -> Result<()> {
        let card = self.ctx.catalog_item(&row.item.id())?;
        let policy = self.ctx.policy()?;
        let Some(account) = item_accounts(&card, &policy)?.stock else {
            return Err(Error::field(
                ContributionTables::F.goods.name(),
                format!("«{}» не має рахунку обліку запасів", card.name),
            ));
        };
        let (cost, credits) = self.value(row.agreed_value)?;
        // The quantity goes with the first entry of the row.
        let mut qty = Some(row.qty);
        for credit in credits {
            let mut entry = self.received(
                (
                    account.code(),
                    &[
                        (Item::CODE, Some(card.id)),
                        (Warehouse::CODE, Some(row.warehouse.id())),
                    ],
                ),
                credit,
                format!("Внесок до статутного капіталу: {}", card.name),
            )?;
            if let Some(qty) = qty.take() {
                entry = entry.dr_qty(qty);
            }
            self.set.entry(entry);
        }
        self.set.movement(
            StockMove::receipt(row.warehouse.id(), row.item.id())
                .batch(self.doc.id)
                .qty(row.qty)
                .amount(cost)
                .movement(),
        );
        Ok(())
    }

    /// The tax credit awaiting the tax invoice, Дт 644 Кт 46; the part above the share goes to 422.
    fn vat(&mut self) -> Result<()> {
        let (true, Some(contract)) = (self.vat.is_positive(), self.header.contract) else {
            return Ok(());
        };
        let participant = self.participant;
        self.set.entry(
            GlEntry::between(
                acc::TAX_CREDIT.account(),
                Account::parse(capital::UNPAID, &self.chart)?,
                self.vat,
            )
            .dr_subs([participant, contract.id()])
            .cr_subs([participant, self.debt_repaid])
            .content("ПДВ (податковий кредит) у внеску до статутного капіталу"),
        );
        let above = self.vat - self.vat.min_of(self.owed);
        if above.is_positive() {
            self.set.entry(capital::entry(
                self.ctx,
                (capital::UNPAID, acc::OTHER_CONTRIBUTED_CAPITAL.code()),
                above,
                participant,
                movement::CONTRIBUTIONS,
                "Внесок понад частку: ПДВ".to_string(),
            )?);
        }
        self.set.movement(
            VatEvent::credit("SHIPMENT")
                .party(participant, contract.id())
                .amounts(self.total, self.vat)
                .rate(&self.rates, self.rates.standard()?.code())
                .movement(),
        );
        Ok(())
    }
}
