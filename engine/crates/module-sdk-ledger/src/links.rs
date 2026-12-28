//! Links between documents

// surface: Зведена ПН → її джерела
pub use engine::links::Consolidates;
// surface: Декрет → декрет; поновлення відсторонення; інвентаризація → попередня
pub use engine::links::Continues;
// surface: РК → ПН; коригування реалізації чи надходження; зняття дисциплінарного стягнення
pub use engine::links::Corrects;
// surface: Вимога й випуск → виробниче замовлення; списання ПММ → подорожній лист; списання й лишки
// → інвентаризація; МД → надходження
pub use engine::links::Executes;
// surface: The kind of a link: how the referring document (the child in the tree) relates to the
// document it refers to (the parent)
pub use engine::links::LinkKind;
// surface: Ручна операція → партія; скарга → ПН
pub use engine::links::Mentions;
// surface: Надходження банку чи каси → рахунок на оплату; виплата → акт ЦПХ
pub use engine::links::Pays;
// surface: Повернення від покупця, постачальнику, з доставки; повернення за операцією виведення
// капіталу
pub use engine::links::Returns;
// surface: The source of a file of another object that is shown with the owner: the contract of the
// document
pub use engine::links::Source;
// surface: ПН → документ першої події; РК → підстава коригування; вхідна ПН → надходження
pub use engine::links::TaxDocument;

/// Links between documents
pub mod index {
    // surface: The documents that refer to `id` (its children in the tree), with the field and the
    // kind of each link
    pub use engine::links::index::referring;
}
