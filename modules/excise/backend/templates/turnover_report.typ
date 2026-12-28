// excise.turnover_report_form — «Звіт № 1-ОП» (наказ Мінфіну від 22.12.2025 № 641).
// Data: mod_excise::documents::turnover_report::print. Blocks: /lib.typ.
#import "/lib.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#doc-title(d.title, subtitle: d.subtitle)
#info(..d.info.map(i => (i.at(0), i.at(1))))
#section("Розділ I. Залишки й обіг")
#data-table(d.turnover)
#section("Розділ II. Отримання й відвантаження за контрагентами")
#data-table(d.parties)
#section("Розділ III. Залишки за місцями зберігання")
#data-table(d.places)
#note("Звіт подають до ДПС лише в електронній формі. Цей друк — для перевірки й для справи підприємства; файл для ДПС програма поки не вивантажує.")
#keep({
  v(6pt)
  signatures(d.signatures, columns: 2)
})
