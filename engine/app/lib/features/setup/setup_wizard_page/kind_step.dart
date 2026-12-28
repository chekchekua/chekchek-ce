part of 'setup_wizard_page.dart';

/// Step «Вид суб'єкта».
extension _KindStep on _SetupWizardPageState {
  /// All the kinds are shown at once, as radio buttons: `field:legalForm` with
  /// the variants `option:<code>`. The step opens on the chosen kind, ↑ / ↓
  /// change it, and Enter goes to «Далі».
  Widget _kindStep() => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      FieldEditor(
        meta: FieldMeta(
          name: 'legalForm',
          // The step names the choice.
          label: '',
          kind: FieldKind.enum_,
          required: true,
          enumValues: [
            for (final (code, label, _) in legalForms)
              EnumValue(value: code, label: label),
          ],
        ),
        value: d.legalForm,
        enumAsRadio: true,
        onChanged: (v, _, {required commit}) {
          if (v is! String) return;
          final wasFop = d.isFop;
          d.set('legalForm', v);
          if (wasFop != d.isFop) {
            // Codes differ (ЄДРПОУ / РНОКПП): the old one cannot be reused.
            d.set('requisites.code', null);
            // The profile flags of the new kind are its typical ones
            // (`setup.profileDefault.get`), so the page fills them again.
            for (final f in OrgProfile.profileFlags) {
              d.set('profile.$f', null);
            }
            _profileOfNewKind = true;
            // «Загальна система» of a ТОВ is not the choice of an
            // entrepreneur: the single tax is offered first, and he may choose
            // the general system on its step.
            if (d.isFop && onGeneralSystem(d)) {
              d.set('tax.taxSystem', OrgTaxSystem.single3.wire);
            }
          }
          // The systems of the new kind are the server's:
          // [SetupDraft.normalize] keeps one it offers
          // (`setup.taxOption.list`).
          _changed();
        },
      ),
      _note(
        'ФОП не веде бухгалтерський облік за Законом № 996-XIV (закон '
        'поширюється на юридичних осіб, ст. 2): для ФОП програма не питає '
        'облікову політику й план рахунків, а фінансову звітність '
        'приховує. Облік доходів ФОП — за ПКУ ст. 296 (єдиний податок) чи '
        'доходів і витрат — за ст. 177 (загальна система).',
      ),
    ],
  );
}
