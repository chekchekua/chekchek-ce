// low_value_act — the forms of the low-value items in use: «Акт передачі МШП в експлуатацію»,
// «Акт переміщення МШП в експлуатації», «Акт списання МШП з експлуатації» and «Відомість МШП в
// експлуатації» for the comparison with the actual presence.
// Data: mod_inventory::print::low_value::ActData. Blocks: /lib.typ, /inventory.typ.
#import "/inventory.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#inv-head(d.org, approval: d.approval)
#doc-title(d.title, number: d.number, date: d.date)

#info(..d.info.map(i => (i.at(0), i.at(1))))

#statement(d.opening)

#data-table(d.lines)

#keep({
  [Усього найменувань: #d.count]
  if present(d.words) {
    totals(..d.totals.map(t => (t.at(0), t.at(1))))
    amount-words(d.words, label: "Усього списано на суму", vat: "без ПДВ (за собівартістю)")
  }
  if present(d.accounts) { info(("Кореспонденція рахунків", d.accounts)) }
  if present(d.comment) { info(("Примітка", d.comment)) }
  signatures(d.signatures, columns: 2)
})
