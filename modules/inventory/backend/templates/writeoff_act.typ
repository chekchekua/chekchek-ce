// writeoff_act — «Акт списання запасів» (stock_writeoff).
// Data: mod_inventory::forms::WriteoffAct. Blocks: /lib.typ, /inventory.typ.
#import "/inventory.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#inv-head(d.org, approval: d.approval)
#doc-title(d.title, number: d.number, date: d.date)

#info(
  ("Склад", d.warehouse),
  ("Матеріально відповідальна особа", d.responsible),
  ("Причина списання", d.reason),
  ("Підстава", d.basis),
)

#statement(d.opening)

#data-table(d.lines)

#if present(d.naturalLoss) {
  section("Розрахунок природного убутку")
  data-table(d.naturalLoss)
}

#keep({
  totals(..d.totals.map(t => (t.at(0), t.at(1))))
  [Усього найменувань: #d.count]
  amount-words(d.words, label: "Усього списано на суму", vat: "без ПДВ (за собівартістю)")
  if present(d.recovery) {
    summary-lines("Відшкодування збитку винною особою", (
      ("Винна особа", d.recovery.person),
      ("Сума до відшкодування", d.recovery.amount),
    ))
  }
  if present(d.conditional) {
    summary-lines("Податкові зобов'язання з ПДВ (п. 198.5 ПКУ)", (
      ("База оподаткування", d.conditional.base),
      ("ПДВ", d.conditional.vat),
      ("Податкова накладна", d.conditional.invoice),
    ))
  }
  if d.entries.len() > 0 {
    summary-lines("Кореспонденція рахунків", d.entries.map(e => (e.at(0), e.at(1))))
  }
  if present(d.conclusion) { info((d.conclusionLabel, d.conclusion)) }
  signatures(d.signatures, columns: 2)
})
