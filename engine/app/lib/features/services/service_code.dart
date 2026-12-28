/// The code of a connected service: Latin lowercase letters, digits and `_`,
/// from a letter, 2 to 32 characters (`ext.service.create`).
library;

const _longest = 32;

const _latin = {
  'а': 'a', 'б': 'b', 'в': 'v', 'г': 'h', 'ґ': 'g', 'д': 'd', 'е': 'e', //
  'є': 'ie', 'ж': 'zh', 'з': 'z', 'и': 'y', 'і': 'i', 'ї': 'i', 'й': 'i', //
  'к': 'k', 'л': 'l', 'м': 'm', 'н': 'n', 'о': 'o', 'п': 'p', 'р': 'r', //
  'с': 's', 'т': 't', 'у': 'u', 'ф': 'f', 'х': 'kh', 'ц': 'ts', 'ч': 'ch', //
  'ш': 'sh', 'щ': 'shch', 'ю': 'iu', 'я': 'ia', 'ь': '', '\'': '', //
  '’': '', 'ʼ': '',
};

/// The code suggested for a service named [name] («Наша CRM» → `nasha_crm`),
/// not one of [taken]; empty while the name has no letter to begin with.
String suggestServiceCode(String name, Iterable<String> taken) {
  final text = StringBuffer();
  for (final rune in name.toLowerCase().runes) {
    final char = String.fromCharCode(rune);
    text.write(_latin[char] ?? char);
  }
  final code = _cut(
    text
        .toString()
        .replaceAll(RegExp('[^a-z0-9]+'), '_')
        .replaceFirst(RegExp('^[^a-z]+'), ''),
    _longest,
  );
  if (code.length < 2) return '';
  if (!taken.contains(code)) return code;
  for (var n = 2; ; n++) {
    final next = '${_cut(code, _longest - '_$n'.length)}_$n';
    if (!taken.contains(next)) return next;
  }
}

String _cut(String code, int length) =>
    (code.length > length ? code.substring(0, length) : code).replaceFirst(
      RegExp(r'_+$'),
      '',
    );
