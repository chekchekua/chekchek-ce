// free_return_act — «Акт повернення безоплатно переданих (отриманих) запасів» (free_transfer_return,
// free_receipt_return). Data: FreeTransferReturnAct, FreeReceiptReturnAct. Blocks: /lib.typ, /inventory.typ.
#import "/inventory.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#inv-head(d.org, approval: d.approval)
#doc-title(d.title, number: d.number, date: d.date)

#info(
  ("Склад", d.warehouse),
  ("Матеріально відповідальна особа", d.responsible),
  (d.party.at(0), d.party.at(1)),
  ("Повернення за документом", d.base),
  ("Підстава", d.basis),
)

#statement(d.opening)

#data-table(d.lines)

#keep({
  totals(..d.totals.map(t => (t.at(0), t.at(1))))
  [Усього найменувань: #d.count]
  amount-words(d.words, label: "Усього повернено на суму")
  info(("Кореспонденція рахунків", d.accounts), ("Примітка", d.comment))
  signatures(d.signatures, columns: 2)
})
