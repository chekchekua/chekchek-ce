//! «Акт приймання-передачі права вимоги», the default print form of «Відступлення права вимоги»
//! (`trade.claim_assignment`). In it the original creditor hands over to the new creditor the claim
//! against the debtor and the documents that certify it (ЦКУ ст. 517 ч. 1); it states the face
//! value of the claim, the price (ст. 656 ч. 3) and the agreement (ст. 513). This covers our claim
//! against a buyer, or against a supplier to deliver the goods for the advance we paid. When the
//! organization is the debtor (of a debt or of the goods for an advance), it is not a party to the
//! act: the form is then «Бухгалтерська довідка про заміну кредитора» on the notice it received
//! (ст. 516). The mandatory details are those of ст. 9 Закону № 996-XIV
//! (`crate::print::party_change`).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Col, Table};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::TypedRow;

use crate::documents::claim_assignment::{AssignmentRole, ClaimAssignmentHeader};
use crate::documents::codes::CLAIM_ASSIGNMENT;
use crate::print::common::{contract_text, printed_amount, printed_text, under_contract};
use crate::print::party_change::{Act, ActParty, build, full_name};

/// Code of the form.
pub const CLAIM_ASSIGNMENT_ACT: &str = "trade.claim_assignment_act";

/// «Акт приймання-передачі права вимоги».
pub struct ClaimAssignmentAct;

impl PrintForm for ClaimAssignmentAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(CLAIM_ASSIGNMENT_ACT, "Акт приймання-передачі права вимоги")
            .document(CLAIM_ASSIGNMENT)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "«Акт приймання-передачі права вимоги» друкується з документа",
            ));
        };
        let claim = Claim::of(ctx, doc)?;
        match claim.role {
            AssignmentRole::Debtor | AssignmentRole::AdvanceDebtor => {
                creditor_replaced(ctx, doc, claim)
            }
            AssignmentRole::Assignor
            | AssignmentRole::AdvanceAssignor
            | AssignmentRole::Assignee => claim_handed_over(ctx, doc, claim),
        }
    }
}

/// The claim as both forms name it.
struct Claim {
    role: AssignmentRole,
    amount: Amount,
    assignor: ActParty,
    assignee: ActParty,
    debtor: ActParty,
    /// The names of the assignor, the assignee and the debtor.
    names: [String; 3],
    /// The agreement of the assignment.
    agreement: String,
    /// « та договору відступлення …», blank without the agreement.
    under_agreement: String,
    /// « за договором …» of the obligation, blank when it is not in the books.
    obligation: String,
    table: Table,
}

/// What the claim for the goods of an advance adds to the name of the claim.
const TO_DELIVER_GOODS: &str = " поставити товар на суму сплаченого авансу";

impl Claim {
    fn of(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Self> {
        let f = ClaimAssignmentHeader::F;
        let role = doc.header.read_req(f.role)?;
        let cp = doc.header.read_req(f.counterparty)?.id();
        let new = doc.header.read_req(f.new_counterparty)?.id();
        let amount = printed_amount(doc, f.amount)?;
        let agreement = printed_text(doc, f.assignment_agreement)?;
        let (assignor, assignee, debtor) = match role {
            AssignmentRole::Assignor | AssignmentRole::AdvanceAssignor => (
                ActParty::Org("Первісний кредитор"),
                ActParty::Counterparty("Новий кредитор", new),
                ActParty::Counterparty("Боржник", cp),
            ),
            AssignmentRole::Debtor | AssignmentRole::AdvanceDebtor => (
                ActParty::Counterparty("Первісний кредитор", cp),
                ActParty::Counterparty("Новий кредитор", new),
                ActParty::Org("Боржник"),
            ),
            AssignmentRole::Assignee => (
                ActParty::Counterparty("Первісний кредитор", cp),
                ActParty::Org("Новий кредитор"),
                ActParty::Counterparty("Боржник", new),
            ),
        };
        let names = [
            full_name(ctx, doc, &assignor)?,
            full_name(ctx, doc, &assignee)?,
            full_name(ctx, doc, &debtor)?,
        ];

        // The contract the claim arose from, between the debtor and the original creditor: the
        // header's one for the assignor and the debtor; for the new creditor it is not in the
        // books.
        let contract = match role {
            AssignmentRole::Assignor
            | AssignmentRole::Debtor
            | AssignmentRole::AdvanceDebtor
            | AssignmentRole::AdvanceAssignor => contract_text(ctx, doc, f.contract.name())?,
            AssignmentRole::Assignee => String::new(),
        };
        let obligation = if contract.is_empty() {
            String::new()
        } else {
            format!(" {}", under_contract(&contract))
        };
        let under_agreement = if agreement.is_empty() {
            String::new()
        } else {
            format!(" та договору відступлення права вимоги {agreement}")
        };

        let mut table = Table::new(vec![
            Col::center("№"),
            Col::text("Право вимоги", 3),
            Col::text("Підстава (договір)", 2),
            Col::number("Сума вимоги, грн"),
        ]);
        // We assign our claim to the goods for the advance we paid the supplier.
        let goods = if role == AssignmentRole::AdvanceAssignor {
            TO_DELIVER_GOODS
        } else {
            ""
        };
        table.row(vec![
            "1".into(),
            format!("Вимога до {} (Боржник){goods}", names[2]),
            contract,
            format::amount(amount),
        ]);

        Ok(Claim {
            role,
            amount,
            assignor,
            assignee,
            debtor,
            names,
            agreement,
            under_agreement,
            obligation,
            table,
        })
    }
}

/// «Бухгалтерська довідка про заміну кредитора»: the organization is the debtor, not a party to the
/// assignment.
fn creditor_replaced(ctx: &PrintCtx<'_>, doc: &Document, claim: Claim) -> Result<PrintSource> {
    let [assignor, assignee, debtor] = &claim.names;
    let (amount, obligation, under_agreement) =
        (claim.amount, &claim.obligation, &claim.under_agreement);
    let advance = claim.role == AssignmentRole::AdvanceDebtor;
    let notice = printed_text(doc, ClaimAssignmentHeader::F.notice)?;
    let what = if advance { TO_DELIVER_GOODS } else { "" };
    let points = vec![
        format!(
            "{assignor} (Первісний кредитор) відступив {assignee} (Новий кредитор) право вимоги до {debtor} (Боржник){what}{obligation} у сумі {} грн ({}) відповідно до статей 512–519 Цивільного кодексу України{under_agreement}.",
            format::amount(amount),
            words::words_uah_lower(amount)
        ),
        if notice.is_empty() {
            "Письмового повідомлення про заміну кредитора не зазначено: до нього виконання Первісному кредиторові є належним (стаття 516 Цивільного кодексу України).".to_string()
        } else {
            format!(
                "Боржника повідомлено про заміну кредитора: {notice} (стаття 516 Цивільного кодексу України)."
            )
        },
        if advance {
            // The tax documents do not change.
            "Аванс, одержаний від Первісного кредитора, у тій самій сумі разом з податком на додану вартість переходить на розрахунки з Новим кредитором (стаття 514 Цивільного кодексу України). Податкова накладна на аванс лишається складеною на Первісного кредитора; розрахунок коригування до неї і податкова накладна на Нового кредитора на суму авансу не складаються (пункти 187.1, 192.1 Податкового кодексу України).".to_string()
        } else {
            "Заборгованість Боржника за договором переходить на розрахунки з Новим кредитором у тій самій сумі (стаття 514 Цивільного кодексу України).".to_string()
        },
    ];

    build(
        ctx,
        doc,
        Act {
            title: "Бухгалтерська довідка про заміну кредитора",
            subtitle: "(відступлення права вимоги)",
            // The organization signs its own statement alone; the text names the creditors.
            parties: vec![claim.debtor],
            basis: claim.agreement,
            preamble: String::new(),
            points,
            table: claim.table,
            total: ("Сума вимоги".to_string(), amount),
            words_label: "Сума вимоги",
        },
    )
}

/// «Акт приймання-передачі права вимоги» between the two creditors.
fn claim_handed_over(ctx: &PrintCtx<'_>, doc: &Document, claim: Claim) -> Result<PrintSource> {
    let [assignor, assignee, debtor] = &claim.names;
    let (amount, obligation, under_agreement) =
        (claim.amount, &claim.obligation, &claim.under_agreement);
    let price = printed_amount(doc, ClaimAssignmentHeader::F.price)?;
    let goods = if claim.role == AssignmentRole::AdvanceAssignor {
        TO_DELIVER_GOODS
    } else {
        ""
    };
    let points = vec![
        format!(
            "Відповідно до статей 512–519 Цивільного кодексу України{under_agreement} Первісний кредитор передає, а Новий кредитор приймає право вимоги до {debtor} (Боржник){goods}{obligation} у сумі {} грн ({}).",
            format::amount(amount),
            words::words_uah_lower(amount)
        ),
        "До Нового кредитора переходять права Первісного кредитора в обсязі і на умовах, що існували на момент переходу цих прав (стаття 514 Цивільного кодексу України). Разом з цим актом Первісний кредитор передає документи, що засвідчують права, які передаються (стаття 517).".to_string(),
        if price.is_positive() {
            format!(
                "Ціна відступлення права вимоги — {} грн ({}).",
                format::amount(price),
                words::words_uah_lower(price)
            )
        } else {
            "Право вимоги відступлено без компенсації.".to_string()
        },
        "Акт складено у двох примірниках, що мають однакову юридичну силу, по одному для кожної зі Сторін."
            .to_string(),
    ];
    let preamble = format!(
        "{assignor} (далі — Первісний кредитор) і {assignee} (далі — Новий кредитор) склали цей акт про таке:"
    );

    // The act is signed by the creditors; the debtor is named in its text.
    build(
        ctx,
        doc,
        Act {
            title: "Акт приймання-передачі права вимоги",
            subtitle: "(відступлення права вимоги)",
            parties: vec![claim.assignor, claim.assignee],
            basis: claim.agreement,
            preamble,
            points,
            table: claim.table,
            total: ("Сума вимоги".to_string(), amount),
            words_label: "Сума вимоги",
        },
    )
}
