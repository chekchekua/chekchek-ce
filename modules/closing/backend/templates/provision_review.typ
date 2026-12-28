// provision_review_act — «Акт перегляду забезпечень» of the document closing.provision_review
// (НП(С)БО 11 п. 17). Data: mod_closing::documents::provision_review::print. Blocks: /lib.typ.
#import "/lib.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#org-line(d.org)
#doc-title(d.title, number: d.number, date: d.date)
#info(..d.info.map(i => (i.at(0), i.at(1))))

#section("Забезпечення майбутніх витрат")
#data-table(d.provisions)

#keep({
  note(d.note)
  signatures(d.signatures, columns: 2)
})
