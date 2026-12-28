// fop_goods_stock_form — «Форма ведення обліку товарних запасів» (report fop.goods_stock).
// Додаток до Порядку ведення обліку товарних запасів для ФОП (наказ Мінфіну від 03.09.2021 № 496).
// Data: mod_fop::reports::fop_goods_stock::print. Blocks: /lib.typ.
#import "/lib.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#doc-title(d.title, subtitle: d.subtitle)
#info(..d.info.map(i => (i.at(0), i.at(1))))
#v(4pt)
#data-table(d.lines)
#keep({
  v(6pt)
  signatures(d.signatures, columns: 1)
})
