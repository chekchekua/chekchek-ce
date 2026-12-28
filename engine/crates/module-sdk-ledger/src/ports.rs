//! Ports: a module provides a service to other modules through a trait defined in the layer below
//! (the accounting core defines the traits of the shared concepts), so modules need no Cargo
//! dependency on each other

// surface: The key of a side of 23 or 24 (`[стаття витрат, підрозділ, номенклатура]`, the cost
// object)
pub use engine::ports::cost_object_key;
// surface: The key of a row of an inventory count: its «Об'єкт витрат», else its «Продукція,
// послуга», else the pool «без об'єкта»
pub use engine::ports::counted_object_key;
// surface: The key of a side of revenue (70, 701–703): the cost object, else the item sold
pub use engine::ports::revenue_object_key;
// surface: The reporting period of the profit tax return that ends with the month `end`, cumulative
// from 1 January (ПКУ п. 137.4: квартал, півріччя, три квартали, рік)
pub use engine::ports::year_to_date;
// surface: A long absence during which the employee keeps the job
pub use engine::ports::AbsenceKind;
// surface: The deadlines of an organization's advance reports
pub use engine::ports::AccountableDeadlines;
// surface: An asset of a document of purchase and the VAT of its rows
pub use engine::ports::AcquiredAsset;
// surface: The tax credit that a registration gives on an advance
pub use engine::ports::AdvanceCredit;
// surface: The report deadline of one advance to an accountable person
pub use engine::ports::AdvanceDeadline;
// surface: What a document disposes of
pub use engine::ports::AssetDisposalRequest;
// surface: The disposal of fixed assets for the documents of other modules
pub use engine::ports::AssetDisposals;
// surface: The state of a fixed asset as of a moment bound
pub use engine::ports::AssetState;
// surface: The figures of the assets of a tax group depreciated by п. 43-1 підрозд. 4 розд. XX ПКУ
pub use engine::ports::AcceleratedFigures;
// surface: The carrying amount and the tax base of one asset on the balance sheet
pub use engine::ports::AssetTaxBase;
// surface: The initial cost of the non-current assets for the taxes of their purchase
pub use engine::ports::AssetTaxCost;
// surface: The tax amounts of an organization's non-current assets
pub use engine::ports::AssetTaxes;
// surface: The usage of an organization's fixed assets
pub use engine::ports::AssetUsage;
// surface: The liabilities an assignment owes on the credit of one incoming tax invoice
pub use engine::ports::AssignedAdvanceCharge;
// surface: The assignments of the right to the goods of an advance paid to a supplier
pub use engine::ports::AssignedAdvances;
// surface: The payee of a payment of a tax the module settles itself (`tax` is the item of the
// payment's `tax` catalog)
pub use engine::ports::BudgetPayee;
// surface: How a tax joins the cost of an asset
pub use engine::ports::CapitalizedTax;
// surface: The cash flow statement method of the annual financial statements
pub use engine::ports::CashFlowMethod;
// surface: When the liabilities of п. 198.5 ПКУ of goods used in an untaxed supply before the tax
// invoice of their purchase was registered are charged (policy option
// `vat.compensatingLiabilityTiming`)
pub use engine::ports::CompensatingTiming;
// surface: The operations of the money received or paid under a contract
pub use engine::ports::ContractMoney;
// surface: The object of costs of a side: its cost object, else its item, else the pool «без
// об'єкта»
pub use engine::ports::CostObjectKey;
// surface: The work in progress of one object by a posted count
pub use engine::ports::CountedWip;
// surface: The current part of a long-term liability of a financial contract on a balance date the
// principal of the schedule payments due within 12 months after the date
pub use engine::ports::CurrentPortion;
// surface: The finance module's service (implemented by `mod-finance`)
pub use engine::ports::DebtSettlement;
// surface: The tax differences of depreciation of a period (пп. 138.1, 138.2 ПКУ)
pub use engine::ports::DepreciationDifferences;
// surface: The amounts of a disposal
pub use engine::ports::DisposedAsset;
// surface: A participant of a posted decision on dividends
pub use engine::ports::DividendDecisionRow;
// surface: The dividends a payment pays to one participant from one decision
pub use engine::ports::DividendPayment;
// surface: A bank payment seen through `DividendPaymentView`
pub use engine::ports::DividendPaymentBank;
// surface: A cash payment through `DividendPaymentView` (the dividends paid from the cash desk give
// the advance payment of the profit tax as well)
pub use engine::ports::DividendPaymentCash;
// surface: The operation of a bank payment as `DividendPaymentView` reads it: only «Виплата
// дивідендів»; any other operation of the payment reads as empty
pub use engine::ports::DividendPaymentOp;
// surface: What a module reads from a bank payment of dividends (`DividendPaymentBank`): whether it
// pays dividends, its amount and the participant paid
pub use engine::ports::DividendPaymentView;
// surface: Dividend payments
pub use engine::ports::DividendPayments;
// surface: What a posted dividend decision says about the profit it distributes (ПКУ абз. 2 п. 60
// підрозд. 4 розд
pub use engine::ports::DividendProfit;
// surface: The employer's ЄСВ that a document charges on one person's income (Закон № 2464-VI
pub use engine::ports::EmployerContribution;
// surface: What the depreciation of an asset of an entrepreneur starts from (пп. 177.4.7–177.4.9
// ПКУ)
pub use engine::ports::EntrepreneurAsset;
// surface: The group of an asset in the minimum terms of the depreciation of an entrepreneur on the
// general system (пп. 177.4.9 ПКУ — its own table, not the one of пп. 138.3.3)
pub use engine::ports::EntrepreneurGroup;
// surface: The VAT a module explains on the debit of 643 of one contract
pub use engine::ports::Explained643;
// surface: A money document's operation under a financial contract: the closed list that the money
// module maps its operations to and the finance module settles
pub use engine::ports::FinanceOperation;
// surface: A personnel order that starts or ends an employment
pub use engine::ports::HrEvent;
// surface: What a document did with the goods it moved: bought, sold, passed to an own shop, lost
pub use engine::ports::GoodsFlow;
// surface: The nature of the movements of goods, provided by the modules that own the documents
pub use engine::ports::GoodsFlows;
// surface: A contract of commission where the organization is the agent: the money, the reports and
// the transfers with their dates
pub use engine::ports::CommissionDeal;
// surface: A payment of a buyer under a contract of sale
pub use engine::ports::BuyerPayment;
// surface: The advances of the buyers of a commission agent
pub use engine::ports::BuyersMoney;
// surface: What the paid invoice told of an advance: the part for goods of committents and the fee
pub use engine::ports::AdvanceInvoice;
// surface: A part of an advance used up by a sale of our own or returned
pub use engine::ports::AdvanceUse;
// surface: An advance of a buyer as it stood when the money came
pub use engine::ports::BuyerAdvance;
// surface: A payment to or from a committent
pub use engine::ports::CommittentMoney;
// surface: The money of the goods of committents, for the income of a commission agent (п. 292.4 ПКУ)
pub use engine::ports::CommittentProceeds;
// surface: A report of the agent to the committent: the proceeds and the fee
pub use engine::ports::CommittentReportFee;
// surface: A part of a buyer's payment that pays for goods of a committent
pub use engine::ports::ProceedsPart;
// surface: The primary document of a movement of goods (Порядок № 496 for an entrepreneur)
pub use engine::ports::GoodsPaper;
// surface: A row of goods of a primary document, with VAT
pub use engine::ports::GoodsPaperLine;
// surface: The primary documents of goods, provided by the modules that own them
pub use engine::ports::GoodsPapers;
// surface: The VAT paid at customs of an organization
pub use engine::ports::ImportVat;
// surface: The VAT paid at customs by one declaration at one rate
pub use engine::ports::ImportVatMove;
// surface: The income statement of an organization
pub use engine::ports::IncomeStatementTotals;
// surface: The totals of the income statement (form № 2 / 2-м) for a period, without the closing
// entries against 79
pub use engine::ports::IncomeTotals;
// surface: The payments of an organization's invoices for payment
pub use engine::ports::InvoicePayments;
// surface: A tax invoice issued by the organization
pub use engine::ports::IssuedTaxInvoice;
// surface: The tax invoices of an organization
pub use engine::ports::IssuedTaxInvoices;
// surface: What a key names, for reading only (never for building one); see `CostObjectKey::of`
pub use engine::ports::KeyRef;
// surface: What an hour that is not for a cost object was spent on (a closed list of the core)
pub use engine::ports::LaborDirection;
// surface: The hours of the employees by cost object and by the timesheet П-5
pub use engine::ports::LaborHours;
// surface: A direct labour cost of the month on 23 without a cost object, by employee and side
pub use engine::ports::LaborCost;
// surface: A row of the posted «Облік часу за об'єктами витрат» of a month
pub use engine::ports::LaborHoursRow;
// surface: What the hours of a row belong to: a cost object, a direction or neither
pub use engine::ports::LaborTarget;
// surface: What the piece-work orders of a month say about the direct labour costs
pub use engine::ports::PieceWork;
// surface: A part of the month's pay of an employee on 23: of the orders for a product, or the rest
pub use engine::ports::PieceWorkPay;
// surface: A payment that gives returnable financial aid
pub use engine::ports::AidGiven;
// surface: The returnable financial aid given
pub use engine::ports::AidPayments;
// surface: The objects of the finance leases in which the organization is the lessee
pub use engine::ports::LeasedAssets;
// surface: the activities named in the dated tax status: the module of the single tax owns their
// table
pub use engine::ports::StatusActivities;
// surface: A posted long absence of an employee, inclusive dates
pub use engine::ports::LongAbsence;
// surface: What a norm of natural loss is a percentage of (the field «Вид бази» of the card)
pub use engine::ports::LossBase;
// surface: A natural loss norm in effect (a card of the norms catalog)
pub use engine::ports::LossNorm;
// surface: The floor of the minimum tax liability of a plot (п. 74 підрозд. 10 розд. XX ПКУ)
pub use engine::ports::MinimumTaxFloor;
// surface: The minimum tax liability of an organization (ст. 38-1 ПКУ)
pub use engine::ports::MinimumTaxLiability;
// surface: The minimum tax liability of one agricultural plot for a year
pub use engine::ports::MinimumTaxPlot;
// surface: The measures of work that the documents of other modules keep
pub use engine::ports::MeasuredWorks;
// surface: A measure of the work by one posted document
pub use engine::ports::MeasuredWork;
// surface: The rates of the payroll that pay for a measure of work
pub use engine::ports::PaidMeasures;
// surface: What a document measures: kilometres, trips, revenue
pub use engine::ports::WorkMeasure;
// surface: Whose work a measure is: an employee's or a shop's
pub use engine::ports::WorkOf;
// surface: The minimum tax liability of an organization for a year: the plots, the taxes counted as
// paid and the difference
pub use engine::ports::MinimumTaxYear;
// surface: The headcount of a month
pub use engine::ports::MonthHeadcount;
// surface: The goods sets of the enterprise: the items sold by their parts
pub use engine::ports::ItemSets;
// surface: The enterprise's norms of natural loss
pub use engine::ports::NaturalLossNorms;
// surface: A part of a goods set: how much of an item one set takes
pub use engine::ports::SetPart;
// surface: A module that distributes the overhead of 91 through its own closing steps
pub use engine::ports::OverheadDistributor;
// surface: A tax or an expense that the minimum tax liability is compared with
pub use engine::ports::PaidTax;
// surface: What was paid of one tax during the year and what of it is counted
pub use engine::ports::PaidTaxLine;
// surface: The nature of the money in each part of a payment under a financial contract (read by
// the income and expense books of a ФОП and of a single tax payer)
pub use engine::ports::PartNatures;
// surface: «Доходи фізичних осіб» outside the payroll
pub use engine::ports::PersonIncome;
// surface: A row of annex 4ДФ for one individual for a month (a counterparty of kind `PERSON` or
// `FOP` acting as an individual)
pub use engine::ports::PersonIncomeRow;
// surface: How the payer holds a plot of land
pub use engine::ports::PlotTenure;
// surface: The normative valuation the minimum tax liability of a plot is computed from
pub use engine::ports::PlotValuation;
// surface: The port for a module's data «до початку обліку» (`Many`)
pub use engine::ports::PreStartSource;
// surface: The goods a module supplies exempt with no marked costing request of `stock`
pub use engine::ports::ExemptGoods;
// surface: The goods of an item that one document supplied exempt
pub use engine::ports::ExemptGoodsUse;
// surface: The materials of the products of an organization
pub use engine::ports::ProductMaterials;
// surface: The year whose profit a dividend decision distributes, «за результатами податкового
// (звітного) періоду» of ПКУ абз. 2 п. 60 підрозд. 4 розд
pub use engine::ports::ProfitPeriod;
// surface: The profit tax return of an organization
pub use engine::ports::ProfitTaxReturn;
// surface: The parts of a period's return that the financial statements compare
pub use engine::ports::ProfitTaxReturnLines;
// surface: What the purchase of an asset is in the expenses of an entrepreneur on the general
// system (пп. 177.4.5, пп. 14.1.138 ПКУ)
pub use engine::ports::PurchaseCost;
// surface: The tax credit of a purchase (`PurchaseTaxInvoices::purchase_credit`)
pub use engine::ports::PurchaseCredit;
// surface: The supplier's tax invoices registered on a purchase, as the VAT module judges them for
// a return of its goods
pub use engine::ports::PurchaseTaxInvoices;
// surface: The tax differences of a period for the write-down and impairment of fixed and
// intangible assets and for their reversal (п. 138.1 абз. 3, п. 138.2 абз. 4, 5 ПКУ)
pub use engine::ports::RevaluationDifferences;
// surface: A period's reversals on one object (Кт 746: revaluation, Кт 742: impairment reversal)
// above the accounting limit or above the tax limit of п. 138.2 абз. 4, 5 ПКУ
pub use engine::ports::ReversalExcess;
// surface: A movement of goods in a shop at sale prices, at cost (Порядок № 496)
pub use engine::ports::ShopMove;
// surface: Whether a tax invoice of type 14 may be drawn up «на підставі» a document
pub use engine::ports::ReverseChargeStatus;
// surface: How a payment under a financial contract is posted
pub use engine::ports::Settlement;
// surface: One correspondence opposite the money holder
pub use engine::ports::SettlementLeg;
// surface: What a money document asks the finance module to settle
pub use engine::ports::SettlementRequest;
// surface: The personnel records of an organization
pub use engine::ports::Staffing;
// surface: A bank payment seen through `SupplierPaymentView`: whether it pays a supplier
pub use engine::ports::SupplierPaymentBank;
// surface: A cash payment seen through `SupplierPaymentView`
pub use engine::ports::SupplierPaymentCash;
// surface: The operation of a payment as `SupplierPaymentView` reads it: only «Оплата
// постачальнику»; any other operation reads as blank
pub use engine::ports::SupplierPaymentOp;
// surface: Whether a payment pays a supplier
pub use engine::ports::SupplierPaymentView;
// surface: The tax amounts of one tax group of ПКУ пп. 138.3.3 (fixed assets and other non-current
// assets) or п. 138.3.4 (intangible assets) for a period
pub use engine::ports::TaxGroupFigures;
// surface: A tax that is not recoverable, to be added to the cost of an asset
pub use engine::ports::TaxPart;
// surface: Payee details of a tax payment
pub use engine::ports::TaxPayee;
// surface: A bank payment seen through `TaxPaymentView`: the target of the extension of a module
// that settles the taxes it pays (`mod-localtax`: the community of a local tax)
pub use engine::ports::TaxPaymentBank;
// surface: A bank payment's operation as `TaxPaymentView` reads it: only «Сплата податків і
// зборів»; any other operation of the payment reads as blank
pub use engine::ports::TaxPaymentOp;
// surface: What a module that settles a tax reads from a bank payment (`TaxPaymentBank`)
pub use engine::ports::TaxPaymentView;
// surface: An advance report on a business trip abroad
pub use engine::ports::TripAbroad;
// surface: The debit balance of 643 a module explains
pub use engine::ports::VatLiabilityExplainer;
// surface: The roles of the VAT entries of a module's documents and calculators
pub use engine::ports::VatPostingRoles;
// surface: The VAT return of an organization
pub use engine::ports::VatReturn;
// surface: The VAT return of a month
pub use engine::ports::VatReturnFigures;
// surface: A line of the VAT return (`1.1`, `9`, `10.1`, `25` …)
pub use engine::ports::VatReturnLine;
// surface: The wage payments of the payroll
pub use engine::ports::WagePayments;
// surface: The income from services of the documents of a module
pub use engine::ports::ServiceIncome;
// surface: The income of a service row of a document, with its key and account
pub use engine::ports::ServiceIncomeRow;
// surface: The PDFO that a document of the payroll withheld, by the budget account it is paid to
pub use engine::ports::WithheldIncomeTax;
// surface: What one inventory count covers: the key of an object, the same for it and its counts
pub use engine::ports::CountKey;
// surface: An object on the books that is counted before the annual statements
pub use engine::ports::CountObject;
// surface: An inventory count: its document, what it covers, the shortage and the surplus
pub use engine::ports::CountRecord;
// surface: A kind of objects with a term of the count of its own (Положення № 879 розд. I п. 10)
pub use engine::ports::CountSubject;
// surface: The limitation period of the debts of the counterparties
pub use engine::ports::DebtLimitation;
// surface: The debt a question about the limitation period is about
pub use engine::ports::DebtQuery;
// surface: The part of a debt whose limitation period has passed
pub use engine::ports::ExpiredDebt;
// surface: A module's objects of the inventory counts and their counts
pub use engine::ports::InventoryCounts;
// surface: A source of work-in-progress counts
pub use engine::ports::WipCount;
// surface: Why a count writes off all of an object's work in progress to the cost of sales,
// regardless of the month's revenue
pub use engine::ports::WipWriteOff;
// surface: How a person works for an organization, as classified by the statistics of the number of
// employees (Інструкція зі статистики кількості працівників, наказ Держкомстату від 28.09.2005 №
// 286)
pub use engine::ports::WorkerKind;
// surface: One person of an organization in a month, for the statistical forms (the average number
// of workers, the full-time equivalent, the hours worked: № 1-підприємництво розд
pub use engine::ports::WorkerMonth;
// surface: The attribute of the `NOT_OBJECT_USE` event that a registration writes for the
// liabilities it charges on behalf of an assignment
pub use engine::ports::ASSIGNMENT_ATTR;

/// The port for the norms of natural loss: the norms of an item group in effect on a date, for a
/// module that writes off natural loss without owning the catalog of the norms
pub mod natural_loss {
    // surface: The norm that applies to an item: the norm of its deepest group (наказ № 88: a norm
    // is set for a group of goods)
    pub use engine::ports::natural_loss::norm_of_item;
    // surface: The code of the choice predicate `@lossNormOfItem ← item` over the norms of natural
    // loss: the norms whose item group is the item or one of its ancestors
    pub use engine::ports::natural_loss::LOSS_NORM_OF_ITEM;
    // surface: The choice parameter for `LOSS_NORM_OF_ITEM` (`ChoiceParam::field(…, "item")`)
    pub use engine::ports::natural_loss::LOSS_NORM_OF_ITEM_PARAM;
}

// surface: The choice of the accounting policy for the costs of 23 without a cost object
pub use engine::ports::UnassignedCosts;

// surface: The part of the wages on 23 that is not the basic wage, for the base of the overhead
pub use engine::ports::WageStructure;

/// The port of goods sets: an item that is sold by its parts
pub mod item_sets {
    // surface: Whether the cards of a set and of its part sell them under different VAT: another
    // rate or another ground of an exemption
    pub use engine::ports::item_sets::other_vat;
    // surface: The first of the parts whose card sells it under another VAT than the card of the set
    // (one line of a tax invoice has one rate)
    pub use engine::ports::item_sets::part_of_other_vat;
    // surface: The parts of one set of an item, through the port; empty if the item is not sold by
    // its parts or no module of the application keeps sets
    pub use engine::ports::item_sets::parts_of;
}
// surface: The period a payment of a payer's own tax settles
pub use engine::ports::OwnTaxDebt;
// surface: The quarter a payment of a payer's own tax is for, with its deadline
pub use engine::ports::TaxDebtPeriod;
