// The pieces of Dart text that the generators of the client write
// (tool/server_enums.dart, tool/server_api.dart).
library;

/// The width of a line of `dart format`.
const dartWidth = 80;

/// A Dart string literal of [s] in single quotes.
String dartString(String s) =>
    "'${s.replaceAll(r'\', r'\\').replaceAll("'", r"\'").replaceAll(r'$', r'\$').replaceAll('\n', r'\n')}'";

/// [head]`(`[args]`)`[tail] at [indent]: on one line if it fits, otherwise one
/// argument per line with a trailing comma, as `dart format` writes it.
String dartCall(String indent, String head, List<String> args, String tail) {
  final line = '$indent$head(${args.join(', ')})$tail';
  if (line.length <= dartWidth) return '$line\n';
  final inner = '$indent  ';
  return '$indent$head(\n${args.map((a) => '$inner$a,\n').join()}$indent)$tail\n';
}

/// A doc comment of [text] wrapped at the width, at [indent].
String dartDoc(String indent, String text) {
  final out = StringBuffer();
  // A line break in the server's comment becomes a space; a blank line starts a
  // new paragraph.
  final paragraphs = text
      .split(RegExp(r'\n\s*\n'))
      .map((p) => p.replaceAll(RegExp(r'\s*\n\s*'), ' ').trim());
  for (final (i, paragraph) in paragraphs.indexed) {
    if (i > 0) out.writeln('$indent///');
    var line = '$indent///';
    for (final word in paragraph.split(' ').where((w) => w.isNotEmpty)) {
      if (line.length + 1 + word.length > dartWidth && line != '$indent///') {
        out.writeln(line);
        line = '$indent///';
      }
      line += ' $word';
    }
    out.writeln(line);
  }
  return out.toString();
}
