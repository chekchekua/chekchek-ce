/// The new places of the rows of a table part after one is inserted, copied,
/// removed or moved, or after an answer of the server changed them. What a
/// form keeps about a row by its number (a changed value the server has not
/// answered yet, the mark of a filled cell, an error of a cell) follows the row
/// instead of staying with the number.
class RowShift {
  const RowShift._(this.table, this.placesOf);

  /// A new row at [at].
  RowShift.inserted(String table, int at)
    : this._(table, (row) => [row < at ? row : row + 1]);

  /// A copy of the row [source] right below it: what waits for the source
  /// waits for its copy too.
  RowShift.copied(String table, int source)
    : this._(
        table,
        (row) => [if (row <= source) row, if (row >= source) row + 1],
      );

  /// The row [at] is gone, with everything kept about it.
  RowShift.removed(String table, int at)
    : this._(table, (row) => [if (row < at) row, if (row > at) row - 1]);

  /// The row [from] is now [to].
  RowShift.moved(String table, int from, int to)
    : this._(
        table,
        (row) => [
          if (row == from)
            to
          else if (from < row && row <= to)
            row - 1
          else if (to <= row && row < from)
            row + 1
          else
            row,
        ],
      );

  /// The rows after an answer of the server: [places] has the former place of
  /// each, or `null` for a row it added (`matchRows`).
  RowShift.matched(String table, List<int?> places)
    : this._(
        table,
        (row) => [
          for (final (now, before) in places.indexed)
            if (before == row) now,
        ],
      );

  final String table;

  /// Where the row of a number is after the shift: nowhere when it is removed,
  /// and also at its copy when it is copied.
  final List<int> Function(int row) placesOf;

  static final _rowPath = RegExp(r'^(\w+)\[(\d+)\](.*)$');

  /// The [paths] (`counterparty`, `goods[2].item`) after the shift, in their
  /// order; a path of a field or of another table part stays as it is.
  List<String> follow(Iterable<String> paths) => [
    for (final path in paths)
      if (_rowPath.firstMatch(path) case final m? when m.group(1) == table)
        for (final row in placesOf(int.parse(m.group(2)!)))
          '$table[$row]${m.group(3)}'
      else
        path,
  ];

  /// The words of a message about the row [from] once the row is [to]: the
  /// server and the rules of the form name it as «Товари, рядок 3».
  static String renumbered(
    String message, {
    required int from,
    required int to,
  }) => message.replaceFirst(
    RegExp(', рядок ${from + 1}(?![0-9])'),
    ', рядок ${to + 1}',
  );
}
