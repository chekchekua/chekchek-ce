//! The balances of an asset against its state (level L3, `integrity.start`):
//!
//! * `assets.held_for_sale_matches_286`: an asset has a debit balance of 286 if and only if it is
//!   held for sale (`assets.held_for_sale` = 1; НП(С)БО 27, Інструкція № 291 субрах. 286);
//! * `assets.disposal_clears_balances`: after the disposal, 10–12, 13, 286 and the tax register of
//!   the asset are zero (НП(С)БО 7 п. 33–35);
//! * `assets.wear_within_depreciable`: the accumulated depreciation (wear) does not exceed the
//!   depreciable amount, cost − residual value (НП(С)БО 7 п. 4, 22); for a low-value asset
//!   depreciated 100 % at commissioning, it does not exceed the cost;
//! * `assets.tax_register_bounds`: 0 ≤ the accumulated tax depreciation ≤ the tax cost − the tax
//!   residual value (ПКУ пп. 138.3.1, 138.3.3);
//! * `assets.held_for_sale_tax_frozen`: the tax register of an asset held for sale does not move
//!   after its reclassification (no tax depreciation from the next month, and the tax residual
//!   value is not written off before the disposal), its second sum is the book residual value moved
//!   to 286, and an asset not held for sale has no such sum. So the rows 1.1.2 and 1.2.2 of the
//!   asset come once, in the month of its disposal from 286.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, RegisterRecord};
use module_sdk_ledger::{
    Area, CheckCtx, Cost, Finding, Gate, Invariant, InvariantKind, Level, Outcome,
};
use module_sdk_ledger::{Basis, RuleMeta};
use serde::Serialize;

use super::{SINCE, i291, json_of, moment, np7};
use crate::domain::text::fmt_uah;
use crate::model::{AssetCard, CATALOG};
use crate::queries::pending::Pending;
use crate::registers::{HeldRecord, InUseRecord, TaxOp, TaxRecord};

/// The key of a finding on an asset.
#[derive(Serialize)]
struct AssetKey {
    asset: Id,
}

/// The details of a balance of 286 against the state.
#[derive(Serialize)]
struct HeldDetails {
    asset: Id,
    balance: Amount,
    held: i64,
}

/// The details of the balances left after a disposal.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LeftDetails {
    asset: Id,
    cost: Amount,
    wear: Amount,
    held: Amount,
    tax_cost: Amount,
    tax_amount: Amount,
    tax_book: Amount,
}

impl LeftDetails {
    fn is_nothing(&self) -> bool {
        [
            self.cost,
            self.wear,
            self.held,
            self.tax_cost,
            self.tax_amount,
            self.tax_book,
        ]
        .iter()
        .all(|left| left.is_zero())
    }
}

/// The details of a tax register of an asset held for sale that moved or does not keep the book
/// residual value moved to 286.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FrozenDetails {
    asset: Id,
    /// The book residual value the register keeps (`book`).
    tax_book: Amount,
    /// The residual value moved to 286 by the reclassification (`None` if not held for sale).
    moved_to_286: Option<Amount>,
    /// The movements of the register after the reclassification.
    moves_after: usize,
}

/// The details of accumulated depreciation above the depreciable amount.
#[derive(Serialize)]
struct WearDetails {
    asset: Id,
    wear: Amount,
    cost: Amount,
    residual: Amount,
}

/// The details of accumulated tax depreciation outside its bounds.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TaxDetails {
    asset: Id,
    tax_amount: Amount,
    tax_cost: Amount,
    tax_residual: Amount,
}

/// The asset accounts read under the asset subconto: the cost (10–12), the wear (13), held for
/// sale (286).
const ROOTS: [&str; 5] = [
    acc::FIXED_ASSETS.code(),
    acc::OTHER_TANGIBLE_ASSETS.code(),
    acc::INTANGIBLE_ASSETS.code(),
    acc::DEPRECIATION.code(),
    acc::ASSETS_HELD_FOR_SALE.code(),
];

/// The balances and the state of one asset at a moment.
#[derive(Debug, Clone, Default)]
struct AssetRow {
    /// Debit balance of 10–12 (the cost), by leaf account.
    cost: BTreeMap<String, Amount>,
    /// Credit balance of 13 (the wear).
    wear: Amount,
    /// Debit balance of 286.
    held_balance: Amount,
    in_use: i64,
    held: i64,
    /// The asset has a movement of its state (it was put into use once).
    moved: bool,
    tax_cost: Amount,
    tax_amount: Amount,
    /// The book residual value of an asset held for sale in the tax register.
    tax_book: Amount,
}

impl AssetRow {
    fn cost_total(&self) -> Amount {
        self.cost.values().copied().sum()
    }
}

/// Every asset of the organization that has a balance or a state at `at`.
fn asset_rows(ctx: &ReadCtx<'_>, org: &Id, at: MomentBound) -> Result<BTreeMap<Id, AssetRow>> {
    let mut rows: BTreeMap<Id, AssetRow> = BTreeMap::new();
    let asset_of = |sub: &Option<String>| {
        module_sdk_ledger::stored_id(sub.as_deref(), "аналітика «Основний засіб» рахунку")
    };
    for root in ROOTS {
        for r in ctx.account_balance(org, &AccountQuery::new(root).by_subconto(1), at)? {
            let Some(asset) = asset_of(&r.sub[0])? else {
                continue;
            };
            if r.net().is_zero() {
                continue;
            }
            let row = rows.entry(asset).or_default();
            if acc::DEPRECIATION.is(root) {
                row.wear -= r.net();
            } else if acc::ASSETS_HELD_FOR_SALE.is(root) {
                row.held_balance += r.net();
            } else {
                *row.cost.entry(r.account.clone()).or_default() += r.net();
            }
        }
    }
    let by_asset = [InUseRecord::F.asset.name()];
    for r in ctx.balance(InUseRecord::CODE, org, at, &DimFilter::new(), &by_asset)? {
        let r = InUseRecord::from_reg_row(&r)?;
        rows.entry(r.asset.id()).or_default().in_use = r.count;
    }
    for r in ctx.balance(HeldRecord::CODE, org, at, &DimFilter::new(), &by_asset)? {
        let r = HeldRecord::from_reg_row(&r)?;
        rows.entry(r.asset.id()).or_default().held = r.count;
    }
    let moved: BTreeSet<Id> = ctx
        .movements(&MovementQuery::new(InUseRecord::CODE, *org).through(at))?
        .iter()
        .map(|m| InUseRecord::from_reg_row(&m.row))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .map(|r| r.asset.id())
        .collect();
    for asset in moved {
        rows.entry(asset).or_default().moved = true;
    }
    let f = TaxRecord::F;
    for r in ctx.balance(
        TaxRecord::CODE,
        org,
        at,
        &DimFilter::new(),
        &[f.asset.name()],
    )? {
        let Some(asset) = r.ref_id(f.asset)? else {
            continue;
        };
        let row = rows.entry(asset).or_default();
        row.tax_cost = r.amount(f.cost.name())?;
        row.tax_amount = r.amount(f.amount.name())?;
        row.tax_book = r.amount(f.book.name())?;
    }
    Ok(rows)
}

/// The rows of the check at the moment, for the rules of this file.
fn rows_of(ctx: &CheckCtx<'_>, org: &Id, at: MomentBound) -> Result<BTreeMap<Id, AssetRow>> {
    // Cheap enough to read per rule (one balance query per account group); no shared value.
    asset_rows(&ctx.read, org, at)
}

fn catalog_link(id: Id) -> Link {
    Link::Catalog {
        catalog_type: CATALOG.to_string(),
        id,
    }
}

/// Which of the four rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    HeldFor286,
    DisposalClears,
    WearWithin,
    TaxBounds,
    HeldTaxFrozen,
}

pub struct AssetState {
    kind: Kind,
}

/// Codes of the rules.
pub const HELD_FOR_SALE_MATCHES_286: &str = "assets.held_for_sale_matches_286";
pub const DISPOSAL_CLEARS_BALANCES: &str = "assets.disposal_clears_balances";
pub const WEAR_WITHIN_DEPRECIABLE: &str = "assets.wear_within_depreciable";
pub const TAX_REGISTER_BOUNDS: &str = "assets.tax_register_bounds";
pub const HELD_FOR_SALE_TAX_FROZEN: &str = "assets.held_for_sale_tax_frozen";

impl Invariant for AssetState {
    fn code(&self) -> &str {
        match self.kind {
            Kind::HeldFor286 => HELD_FOR_SALE_MATCHES_286,
            Kind::DisposalClears => DISPOSAL_CLEARS_BALANCES,
            Kind::WearWithin => WEAR_WITHIN_DEPRECIABLE,
            Kind::TaxBounds => TAX_REGISTER_BOUNDS,
            Kind::HeldTaxFrozen => HELD_FOR_SALE_TAX_FROZEN,
        }
    }

    fn label(&self) -> &str {
        match self.kind {
            Kind::HeldFor286 => {
                "Залишок субрахунку 286 є лише в об'єкта, утримуваного для продажу, і навпаки"
            }
            Kind::DisposalClears => {
                "Документ вибуття списує всі залишки об'єкта: рахунки 10–13, 286 і податковий облік"
            }
            Kind::WearWithin => {
                "Знос об'єкта не більший за вартість, що амортизується (первісна − ліквідаційна)"
            }
            Kind::TaxBounds => {
                "Податкова амортизація об'єкта не від'ємна і не більша за податкову вартість без ліквідаційної"
            }
            Kind::HeldTaxFrozen => {
                "Податковий облік об'єкта, утримуваного для продажу, після переведення не змінюється і зберігає залишкову вартість, перенесену на 286, до вибуття"
            }
        }
    }

    fn norm(&self) -> &str {
        match self.kind {
            Kind::HeldFor286 => {
                "Інструкція № 291 субрах. 286; НП(С)БО 27 «Необоротні активи, утримувані для продажу, та припинена діяльність» (норму ще звіряємо)"
            }
            Kind::DisposalClears => {
                "НП(С)БО 7 «Основні засоби», п. 33–35 (припинення визнання: вибуття, ліквідація); ПКУ пп. 138.3.1 (податкова вартість вибулого об'єкта)"
            }
            Kind::WearWithin => {
                "НП(С)БО 7, п. 4 (вартість, яка амортизується), п. 22, 29; Інструкція № 291 рах. 13"
            }
            Kind::TaxBounds => {
                "ПКУ пп. 138.3.1 (вартість, яка амортизується, — без ліквідаційної вартості), пп. 138.3.3"
            }
            Kind::HeldTaxFrozen => {
                "ПКУ п. 138.1 абз. 4, п. 138.2 абз. 3 (залишкова вартість — у разі ліквідації або продажу); НП(С)БО 27 розд. II п. 6 (амортизація не нараховується)"
            }
        }
    }

    fn kind(&self) -> InvariantKind {
        InvariantKind::State
    }

    fn meta(&self) -> RuleMeta {
        let m = RuleMeta::of(self);
        let m = match self.kind {
            Kind::HeldFor286 => m
                .norm(i291("субрах. 286"))
                .also(Basis::new("НП(С)БО 27", "п. 4, 7")),
            Kind::DisposalClears => m
                .norm(np7("п. 33–35"))
                .also(Basis::new("Податковий кодекс України", "пп. 138.3.1")),
            Kind::WearWithin => m.norm(np7("п. 4, 22, 29")).also(i291("рах. 13")),
            Kind::TaxBounds => m.norm(Basis::verified(
                "Податковий кодекс України",
                "пп. 138.3.1, 138.3.3",
                2026,
                11,
                1,
            )),
            Kind::HeldTaxFrozen => m
                .norm(Basis::verified(
                    "Податковий кодекс України",
                    "п. 138.1 абз. 4, п. 138.2 абз. 3",
                    2026,
                    11,
                    1,
                ))
                .also(Basis::new("НП(С)БО 27", "розд. II п. 6")),
        };
        let m = m
            .area("assets")
            .level(Level::L3)
            .gate(Gate::Integrity)
            .since(SINCE)
            .cost(Cost::PerOrgPeriod);
        match self.kind {
            // This is a defect in the posting of the disposal (the public API cannot produce it):
            // 1008-class.
            Kind::DisposalClears => m
                .outcome(Outcome::Bug)
                .legal_paths(&[crate::documents::DISPOSAL])
                .violation_test("modules/assets/backend/tests/it/rules.rs::a_disposal_that_leaves_the_cost_of_the_asset_is_reported"),
            Kind::HeldFor286 => m
                .outcome(Outcome::Warn),
            Kind::WearWithin | Kind::TaxBounds => m
                .outcome(Outcome::Warn),
            // This is a defect in the postings of the module (the public API cannot produce it).
            Kind::HeldTaxFrozen => m
                .outcome(Outcome::Bug)
                .legal_paths(&[crate::documents::HELD_FOR_SALE, crate::documents::DISPOSAL])
                .violation_test("modules/assets/backend/tests/it/rules.rs::a_tax_depreciation_of_an_asset_held_for_sale_is_reported"),
        }
    }

    fn check_state(
        &self,
        ctx: &CheckCtx<'_>,
        org: &Id,
        area: &Area,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        let at = moment(area);
        let names = ctx.read.names();
        for (asset, row) in rows_of(ctx, org, at)? {
            let checked = Checked {
                ctx,
                org,
                at,
                asset: Ref::new(asset),
                name: names.get(&asset.to_string()),
                row,
            };
            out.extend(match self.kind {
                Kind::HeldFor286 => checked.held_matches_286()?,
                Kind::DisposalClears => checked.disposal_left_balances()?,
                Kind::WearWithin => checked.wear_above_depreciable()?,
                Kind::TaxBounds => checked.tax_out_of_bounds()?,
                Kind::HeldTaxFrozen => checked.tax_moved_while_held()?,
            });
        }
        Ok(())
    }
}

/// One asset under a rule: what each rule finds wrong with it.
struct Checked<'a, 'c> {
    ctx: &'a CheckCtx<'c>,
    org: &'a Id,
    at: MomentBound,
    asset: Ref<FixedAsset>,
    name: String,
    row: AssetRow,
}

impl Checked<'_, '_> {
    fn finding(&self, text: String) -> Result<Finding> {
        let asset = self.asset.id();
        Ok(Finding::new(text)
            .link(catalog_link(asset))
            .key(json_of(AssetKey { asset })?))
    }

    /// The card with the estimates in effect at the moment, `None` when it is not valid.
    fn card(&self) -> Result<Option<AssetCard>> {
        Ok(card(self.ctx, &self.asset.id())?
            .map(|card| card.for_period(Period::of(at_date(self.at)))))
    }

    /// [`HELD_FOR_SALE_MATCHES_286`].
    fn held_matches_286(&self) -> Result<Option<Finding>> {
        let (name, row) = (&self.name, &self.row);
        let details = json_of(HeldDetails {
            asset: self.asset.id(),
            balance: row.held_balance,
            held: row.held,
        })?;
        let has_balance = row.held_balance.is_positive();
        if has_balance && row.held <= 0 {
            let finding = self
                .finding(format!(
                    "«{name}» має залишок {} на субрахунку 286, але не обліковується як утримуваний для продажу",
                    fmt_uah(row.held_balance)
                ))?
                .cause("Залишок субрахунку 286 введено ручною операцією або загальним документом, а не «Переведенням до утримуваних для продажу»")
                .fix("Сторнуйте цей запис і оформіть «Переведення до утримуваних для продажу» або «Вибуття необоротних активів»")
                .details(details);
            return Ok(Some(finding));
        }
        if !has_balance && row.held > 0 {
            let finding = self
                .finding(format!(
                    "«{name}» обліковується як утримуваний для продажу, але субрахунок 286 за ним не має залишку"
                ))?
                .cause("Балансову вартість об'єкта списано із субрахунку 286 не документом вибуття")
                .fix("Перевірте картку субрахунку 286 за об'єктом і оформіть продаж чи ліквідацію документом «Вибуття необоротних активів»")
                .details(details);
            return Ok(Some(finding));
        }
        Ok(None)
    }

    /// [`DISPOSAL_CLEARS_BALANCES`]: the balances right after the document that disposed of the
    /// asset, that is, what its posting left (a later manual entry on the asset is the other
    /// rules').
    fn disposal_left_balances(&self) -> Result<Option<Finding>> {
        let (name, row) = (&self.name, &self.row);
        if !row.moved || row.in_use > 0 || row.held > 0 {
            return Ok(None);
        }
        let read = &self.ctx.read;
        let Some((moment, document)) = disposal(read, self.org, self.asset, self.at)? else {
            return Ok(None);
        };
        let mut left = self.balances_left(MomentBound::Through(moment))?;
        // The document writes off the depreciation of the months before it that are not closed yet
        // too, and their closings accrue it later: until then it is not a balance left.
        if let Some(card) = card(self.ctx, &self.asset.id())? {
            let period = Period::of(at_date(MomentBound::Through(moment)));
            let pending = Pending::before(read, self.org, &card, period)?;
            let (accounting, tax) = pending.total();
            left.wear += accounting;
            left.tax_amount += tax;
        }
        if left.is_nothing() {
            return Ok(None);
        }

        let finding = self
            .finding(format!(
                "«{name}» вибув, але після документа вибуття має залишки: первісна вартість {}, знос {}, субрахунок 286 {}, податкова вартість {}, податкова амортизація {}, залишкова вартість на день переведення до утримуваних для продажу {}",
                fmt_uah(left.cost),
                fmt_uah(left.wear),
                fmt_uah(left.held),
                fmt_uah(left.tax_cost),
                fmt_uah(left.tax_amount),
                fmt_uah(left.tax_book)
            ))?
            .document(document)
            .cause("Документ вибуття мав списати первісну вартість, знос, балансову вартість на 286 і податкові показники об'єкта повністю")
            .fix("Повідомте про помилку програми (Ctrl+Shift+B) і перепроведіть документ вибуття")
            .details(json_of(left)?);
        Ok(Some(finding))
    }

    fn balances_left(&self, after: MomentBound) -> Result<LeftDetails> {
        let read = &self.ctx.read;
        let net = |account: &str| {
            read.account_net(
                self.org,
                &AccountQuery::new(account).sub(0, self.asset.id()),
                after,
            )
        };
        let cost = net(acc::FIXED_ASSETS.code())?
            + net(acc::OTHER_TANGIBLE_ASSETS.code())?
            + net(acc::INTANGIBLE_ASSETS.code())?;
        let wear = -net(acc::DEPRECIATION.code())?;
        let held = net(acc::ASSETS_HELD_FOR_SALE.code())?;
        let tax = read.balance_total(
            TaxRecord::CODE,
            self.org,
            after,
            &TaxRecord::filter(Some(self.asset), None),
        )?;
        let f = TaxRecord::F;
        Ok(LeftDetails {
            asset: self.asset.id(),
            cost,
            wear,
            held,
            tax_cost: tax.amount(f.cost.name())?,
            tax_amount: tax.amount(f.amount.name())?,
            tax_book: tax.amount(f.book.name())?,
        })
    }

    /// [`WEAR_WITHIN_DEPRECIABLE`].
    fn wear_above_depreciable(&self) -> Result<Option<Finding>> {
        let (name, row) = (&self.name, &self.row);
        if row.in_use <= 0 || row.wear.is_zero() {
            return Ok(None);
        }
        let Some(card) = self.card()? else {
            return Ok(None);
        };
        let cost = row.cost_total();
        let residual = if card.accounting_one_off() {
            Amount::ZERO
        } else {
            card.residual
        };
        let depreciable = (cost - residual).max_of(Amount::ZERO);
        if row.wear <= depreciable {
            return Ok(None);
        }

        let finding = self
            .finding(format!(
                "Знос «{name}» {} більший за вартість, що амортизується, {} (первісна {} − ліквідаційна {})",
                fmt_uah(row.wear),
                fmt_uah(depreciable),
                fmt_uah(cost),
                fmt_uah(residual)
            ))?
            .cause("Ліквідаційну вартість збільшено після нарахування зносу або знос введено залишками більшим за вартість, що амортизується")
            .fix("Перевірте ліквідаційну вартість у картці об'єкта і знос у документі введення залишків")
            .magnitude((row.wear - depreciable).into())
            .details(json_of(WearDetails {
                asset: self.asset.id(),
                wear: row.wear,
                cost,
                residual: card.residual,
            })?);
        Ok(Some(finding))
    }

    /// [`TAX_REGISTER_BOUNDS`].
    fn tax_out_of_bounds(&self) -> Result<Option<Finding>> {
        let (name, row) = (&self.name, &self.row);
        if row.in_use <= 0 && row.held <= 0 {
            return Ok(None);
        }
        let Some(card) = self.card()? else {
            return Ok(None);
        };
        let residual = if card.tax_one_off() {
            Amount::ZERO
        } else {
            card.tax_residual
        };
        let depreciable = (row.tax_cost - residual).max_of(Amount::ZERO);
        if !row.tax_amount.is_negative() && row.tax_amount <= depreciable {
            return Ok(None);
        }

        let finding = self
            .finding(format!(
                "Податкова амортизація «{name}» {} виходить за межі 0 … {} (податкова вартість {} − ліквідаційна {})",
                fmt_uah(row.tax_amount),
                fmt_uah(depreciable),
                fmt_uah(row.tax_cost),
                fmt_uah(residual)
            ))?
            .cause("Податкову амортизацію введено залишками або змінено податкову ліквідаційну вартість після нарахування")
            .fix("Перевірте податкову частину картки об'єкта і податкову амортизацію в документі введення залишків")
            .details(json_of(TaxDetails {
                asset: self.asset.id(),
                tax_amount: row.tax_amount,
                tax_cost: row.tax_cost,
                tax_residual: card.tax_residual,
            })?);
        Ok(Some(finding))
    }

    /// [`HELD_FOR_SALE_TAX_FROZEN`].
    fn tax_moved_while_held(&self) -> Result<Option<Finding>> {
        let (name, row) = (&self.name, &self.row);
        if row.held <= 0 {
            return self.tax_book_left();
        }
        let read = &self.ctx.read;
        let Some((moment, document)) = reclassification(read, self.org, self.asset, self.at)?
        else {
            return Ok(None);
        };
        let moved = moved_to_286(read, &document, self.asset)?;
        let moves = self.written_off_by(&document)? + self.tax_moves_after(moment)?;
        if moves == 0 && row.tax_book == moved {
            return Ok(None);
        }

        let finding = self
            .finding(format!(
                "«{name}» утримується для продажу, але його податковий облік після переведення змінився: рухів після переведення {moves}, залишкова вартість на день переведення {} замість перенесених на 286 {} — рядки 1.1.2 і 1.2.2 у місяці вибуття будуть хибні",
                fmt_uah(row.tax_book),
                fmt_uah(moved)
            ))?
            .document(document)
            .cause("Після переведення до утримуваних для продажу податкова амортизація не нараховується, а податкова вартість і залишкова вартість на день переведення чекають вибуття з 286 (ПКУ п. 138.2 абз. 3)")
            .fix("Повідомте про помилку програми (Ctrl+Shift+B) і перепроведіть документ переведення та документи об'єкта після нього")
            .magnitude((row.tax_book - moved).abs().into())
            .details(json_of(FrozenDetails {
                asset: self.asset.id(),
                tax_book: row.tax_book,
                moved_to_286: Some(moved),
                moves_after: moves,
            })?);
        Ok(Some(finding))
    }

    /// An asset not held for sale keeps no book value of the reclassification: it went out with the
    /// disposal from 286.
    fn tax_book_left(&self) -> Result<Option<Finding>> {
        let (name, tax_book) = (&self.name, self.row.tax_book);
        if tax_book.is_zero() {
            return Ok(None);
        }
        let finding = self
            .finding(format!(
                "«{name}» не утримується для продажу, але податковий облік зберігає за ним залишкову вартість на день переведення {} — рядок 1.1.2 податкових різниць її не отримає",
                fmt_uah(tax_book)
            ))?
            .cause("Суму, перенесену на 286, не списано документом вибуття з 286 або записано не документом переведення")
            .fix("Повідомте про помилку програми (Ctrl+Shift+B) і перепроведіть документи переведення й вибуття об'єкта")
            .magnitude(tax_book.abs().into())
            .details(json_of(FrozenDetails {
                asset: self.asset.id(),
                tax_book,
                moved_to_286: None,
                moves_after: 0,
            })?);
        Ok(Some(finding))
    }

    /// The write-offs of the tax register by the reclassification `document`, which must have none
    /// (the depreciation of its month, posted by the same document, is a receipt).
    fn written_off_by(&self, document: &Id) -> Result<usize> {
        let mut written_off = 0;
        for m in self.ctx.read.recorder_movements(document)? {
            if m.register == TaxRecord::CODE
                && m.sign < 0
                && m.row.ref_id(TaxRecord::F.asset)? == Some(self.asset.id())
                // The breach of п. 43-1 підрозд. 4 розд. XX ПКУ of the month is recorded with it.
                && TaxRecord::from_reg_row(&m.row)?.operation != TaxOp::AccelerationBreach
            {
                written_off += 1;
            }
        }
        Ok(written_off)
    }

    fn tax_moves_after(&self, moment: Moment) -> Result<usize> {
        Ok(self
            .ctx
            .read
            .movements(
                &MovementQuery::new(TaxRecord::CODE, *self.org)
                    .filter(TaxRecord::filter(Some(self.asset), None))
                    .after(MomentBound::Through(moment))
                    .through(self.at),
            )?
            .len())
    }
}

/// The moment and the document of the last movement that took the asset out of use or out of
/// the assets held for sale (its disposal), through `at`.
fn disposal(
    ctx: &ReadCtx<'_>,
    org: &Id,
    asset: Ref<FixedAsset>,
    at: MomentBound,
) -> Result<Option<(Moment, Id)>> {
    let mut last: Option<(Moment, Id)> = None;
    let filter = DimFilter::new().dim(InUseRecord::F.asset, &asset);
    for register in [InUseRecord::CODE, HeldRecord::CODE] {
        for m in ctx.movements(
            &MovementQuery::new(register, *org)
                .filter(filter.clone())
                .through(at),
        )? {
            // The reclassification (in use −1, held +1) is not the disposal: an asset held for sale
            // leaves with its sale or liquidation.
            let reclassified = register == InUseRecord::CODE
                && ctx
                    .recorder_movements(&m.recorder_id)?
                    .iter()
                    .any(|o| o.register == HeldRecord::CODE && o.sign > 0);
            if m.sign < 0 && !reclassified && last.is_none_or(|(t, _)| m.moment >= t) {
                last = Some((m.moment, m.recorder_id));
            }
        }
    }
    Ok(last)
}

/// The moment and the document of the reclassification of an asset to held for sale in force
/// at `at` (the last receipt of `assets.held_for_sale`).
fn reclassification(
    ctx: &ReadCtx<'_>,
    org: &Id,
    asset: Ref<FixedAsset>,
    at: MomentBound,
) -> Result<Option<(Moment, Id)>> {
    let filter = DimFilter::new().dim(HeldRecord::F.asset, &asset);
    Ok(ctx
        .movements(
            &MovementQuery::new(HeldRecord::CODE, *org)
                .filter(filter)
                .through(at),
        )?
        .iter()
        .filter(|m| m.sign > 0)
        .map(|m| (m.moment, m.recorder_id))
        .max_by_key(|(t, _)| *t))
}

/// The residual value a reclassification moved to 286 for an asset (Dt 286 Ct 10x–12x).
fn moved_to_286(ctx: &ReadCtx<'_>, document: &Id, asset: Ref<FixedAsset>) -> Result<Amount> {
    let sub = asset.to_string();
    Ok(ctx
        .recorder_entries(document)?
        .iter()
        .filter(|e| acc::ASSETS_HELD_FOR_SALE.is(&e.entry.dr))
        .filter(|e| crate::model::groups::asset_class(&e.entry.cr).is_some())
        .filter(|e| e.entry.dr_sub[0].as_deref() == Some(sub.as_str()))
        .map(|e| e.entry.amount)
        .sum())
}

/// The card of an asset, `None` when it is not valid (the closing reports an invalid card).
fn card(ctx: &CheckCtx<'_>, asset: &Id) -> Result<Option<AssetCard>> {
    let Some(item) = ctx.read.catalog_item_opt(asset)? else {
        return Ok(None);
    };
    // saturate: the closing reports an invalid card, and without a residual value there is no bound
    Ok(AssetCard::parse(&item).ok())
}

/// The date of a moment (for the far future of the whole database, its own date).
fn at_date(at: MomentBound) -> Date {
    at.moment().date
}

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    for kind in [
        Kind::HeldFor286,
        Kind::DisposalClears,
        Kind::WearWithin,
        Kind::TaxBounds,
        Kind::HeldTaxFrozen,
    ] {
        m.rule(AssetState { kind });
    }
}
