// Tests that the check of a card before saving requires what the server's state
// of the item requires (`fieldStates`), not the static `required` of the
// metadata.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/models/models.dart';
import 'package:oblik/features/catalogs/catalog_item_page/catalog_item_data.dart';

final _meta = CatalogTypeMeta.fromJson({
  'code': 'counterparty',
  'label': 'Контрагент',
  'labelPlural': 'Контрагенти',
  'fields': [
    {'name': 'edrpou', 'label': 'ЄДРПОУ', 'kind': 'STRING', 'required': true},
    {'name': 'iban', 'label': 'IBAN', 'kind': 'STRING'},
  ],
});

CatalogItem _item(Map<String, Object?> states) => CatalogItem(
  name: 'ТОВ «Тест»',
  data: const {},
  fieldStates: FieldStates.fromJson(states),
);

List<String?> _fields(CatalogItem item) => [
  for (final m in validateCatalogCard(_meta, item)) m.field,
];

void main() {
  test('without a state the metadata decides', () {
    expect(_fields(_item(const {})), ['data.edrpou']);
  });

  test('a field the server makes optional is not asked for', () {
    expect(
      _fields(
        _item({
          'edrpou': {'required': false},
        }),
      ),
      isEmpty,
    );
  });

  test('a field the server requires is asked for; a hidden one is not', () {
    expect(
      _fields(
        _item({
          'iban': {'required': true},
          'edrpou': {'visible': false},
        }),
      ),
      ['data.iban'],
    );
  });

  // The rules of the type and the check of the table parts both see a blank
  // required cell: the card names it once, by its table part, row and label.
  test('a blank required cell of a table part is named once', () {
    final meta = CatalogTypeMeta.fromJson({
      'code': 'person',
      'label': 'Фізична особа',
      'labelPlural': 'Фізичні особи',
      'fields': <Object?>[],
      'tables': [
        {
          'name': 'pdNotices',
          'label': 'Персональні дані',
          'fields': [
            {'name': 'kind', 'label': 'Вид', 'kind': 'ENUM', 'required': true},
            {'name': 'date', 'label': 'Дата', 'kind': 'DATE', 'required': true},
          ],
        },
      ],
      'livr': {
        'item': {
          'data': {
            'nested_object': {
              'pdNotices': {
                'list_of_objects': {
                  'kind': ['required', 'string'],
                  'date': ['required', 'iso_date'],
                },
              },
            },
          },
        },
      },
    });
    String messages(JsonMap row) => [
      for (final m in validateCatalogCard(
        meta,
        CatalogItem(
          name: 'Климчук Н. С.',
          data: {
            'pdNotices': [row],
          },
        ),
      ))
        m.message,
    ].join('; ');

    expect(
      messages({'date': '2026-12-01'}),
      'Персональні дані, рядок 1: не заповнено поле «Вид»',
    );
    // A format error of a cell is named the same way.
    expect(
      messages({'kind': 'NOTICE', 'date': '01/12'}),
      startsWith('Персональні дані, рядок 1: поле «Дата»: '),
    );
  });

  test('a name the server composes is not asked for', () {
    final meta = CatalogTypeMeta.fromJson({
      'code': 'person',
      'label': 'Фізична особа',
      'labelPlural': 'Фізичні особи',
      'nameComputed': true,
      'fields': <Object?>[],
    });
    expect(validateCatalogCard(meta, CatalogItem(name: '')), isEmpty);
  });

  // The server composes a name such as «Гіг-контракт № 12 від 01.11.2026» when
  // it is left blank.
  test('a name the server composes when blank is not asked for; a '
      'required one is', () {
    final optional = CatalogTypeMeta.fromJson({
      'code': 'payroll.gph_contract',
      'label': 'Договір ЦПД / гіг-контракт',
      'labelPlural': 'Договори ЦПД і гіг-контракти',
      'nameOptional': true,
      'nameHint': 'Не заповнено — складеться з виду, номера й дати договору',
      'fields': <Object?>[],
    });
    expect(optional.nameOptional, isTrue);
    expect(validateCatalogCard(optional, CatalogItem(name: '')), isEmpty);
    expect([
      for (final m in validateCatalogCard(_meta, CatalogItem(name: '')))
        m.field,
    ], contains('name'));
  });
}
