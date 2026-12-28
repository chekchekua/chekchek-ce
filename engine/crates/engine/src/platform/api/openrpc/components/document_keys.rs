//! The keys an answer adds to the stored shape of a document: the state of the form, the display
//! values and the messages. A client sends back what it read, so each of them is a known key of the
//! envelope too ([`super::Envelope`]).

use serde_json::{Value, json};

use super::component;

/// Declares [`DocumentKey`]: one line gives a key its name in the answer and its schema in the
/// `Document` component, so an answer has no key that the description lacks.
macro_rules! document_keys {
    ($($(#[$doc:meta])* $variant:ident $key:literal => $schema:expr;)+) => {
        /// A key an answer adds to the stored shape of a document.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum DocumentKey {
            $($(#[$doc])* $variant,)+
        }

        impl DocumentKey {
            pub(crate) const ALL: &'static [DocumentKey] = &[$(DocumentKey::$variant,)+];

            /// The key in the JSON of the answer.
            pub(crate) const fn key(self) -> &'static str {
                match self {
                    $(DocumentKey::$variant => $key,)+
                }
            }

            /// The schema of the value in the `Document` component.
            pub(crate) fn schema(self) -> Value {
                match self {
                    $(DocumentKey::$variant => $schema,)+
                }
            }
        }
    };
}

// A bare schema (`{}`, or the type alone) is within the budgets of `api.module` and `api.method`: a
// command answers with the whole envelope.
document_keys! {
    TypeLabel "typeLabel" => json!({"type": "string"});
    /// Set for a document in a foreign currency only.
    Currency "currency" => json!({"type": "string", "readOnly": true,
        "description": "Іноземна валюта сум і підсумків документа; немає — гривня"});
    AvailableActions "availableActions" => json!({"type": "array", "items": {"type": "object",
        "required": ["id", "enabled"],
        "properties": {"id": {"type": "string"}, "enabled": {"type": "boolean"}, "reason": {"type": "string"}}}});
    FieldStates "fieldStates" => json!({"type": "object"});
    AnalyticsDefaults "analyticsDefaults" => json!({"type": "object",
        "description": "Шлях типового значення «Аналітики» → {source: RULE | FIELD | COST_OBJECT, label}"});
    /// The numbers of the grid of the MATRIX tables by the table code.
    MatrixInfo "matrixInfo" => json!({"type": "object"});
    /// The parts of the split rows by the table («Розподілити рядок»), as the server splits them.
    SplitAmounts "splitAmounts" => json!({"type": "object"});
    /// The requisites of the parties that differ on the cards now from those the document prints
    /// (`RequisiteChange`; the whole of it is `doc.requisites.get`).
    ChangedRequisites "changedRequisites" => json!({"type": "array"});
    /// The warnings of the document, notices of the catalogues (`engine::notice`).
    Warnings "warnings" => json!({"type": "array", "items": component("FieldWarning")});
    /// What the links of the choice parameters cleared or filled (`doc.save` does not take it).
    ChoiceNotices "choiceNotices" => json!({"type": "array", "items": component("FieldWarning")});
    /// The filled parties of the document.
    Parties "parties" => super::doc_parties();
    /// The access of the references of the form.
    RefAccess "refAccess" => json!({});
    /// The state in the books.
    BusinessState "businessState" => json!({});
    /// The damaged stored values (`crate::document::damage`).
    Damaged "damaged" => json!({});
    /// The data of a module beyond the fields.
    Extra "extra" => json!({});
    /// What `doc.new` took of the base document.
    BasedOnTake "basedOnTake" => json!({});
    /// The summary of a command «Заповнити» of a module.
    Fill "fill" => json!({});
    CreatedBy "createdBy" => json!({});
    UpdatedBy "updatedBy" => json!({});
}

impl DocumentKey {
    /// Puts `value` under this key of the answer `json` (a JSON object).
    pub(crate) fn set(self, json: &mut Value, value: Value) {
        json[self.key()] = value;
    }
}
