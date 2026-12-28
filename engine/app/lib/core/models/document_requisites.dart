import '../json.dart';

/// A requisite of a party that the card now has different from the document
/// (`changedRequisites` of `doc.get`, `changes` of `doc.requisites.get`).
class RequisiteChange {
  const RequisiteChange({
    required this.cardName,
    required this.label,
    required this.printed,
    required this.current,
  });

  factory RequisiteChange.fromJson(JsonMap json) {
    final r = JsonReader(json);
    return RequisiteChange(
      cardName: r.stringOr('cardName', ''),
      label: r.stringOr('label', ''),
      printed: r.stringOr('printed', ''),
      current: r.stringOr('current', ''),
    );
  }

  static List<RequisiteChange> listFrom(Object? json) => [
    if (json is List)
      for (final c in json) RequisiteChange.fromJson(asJsonMap(c, 'changes')),
  ];

  /// The name of the card now: the organization or a party of the document.
  final String cardName;
  final String label;

  /// The value the document prints.
  final String printed;

  /// The value of the card now; for a refresh in the history, the value it
  /// brought.
  final String current;
}

/// One «Оновити реквізити з карток» in the history of a document.
class RequisitesRefresh {
  const RequisitesRefresh({
    required this.at,
    required this.changes,
    this.userName,
  });

  factory RequisitesRefresh.fromJson(JsonMap json) {
    final r = JsonReader(json);
    final user = r.optMap('user');
    return RequisitesRefresh(
      at: r.stringOr('at', ''),
      userName: user == null ? null : JsonReader(user).optString('name'),
      changes: RequisiteChange.listFrom(json['changes']),
    );
  }

  final String at;
  final String? userName;
  final List<RequisiteChange> changes;
}

/// `doc.requisites.get`: the requisites of the parties a document prints with,
/// against their cards.
class DocumentRequisites {
  const DocumentRequisites({
    this.takenAt,
    this.fixed = false,
    this.changes = const [],
    this.filled = const [],
    this.madeLater = const [],
    this.history = const [],
  });

  factory DocumentRequisites.fromJson(JsonMap json) {
    final r = JsonReader(json);
    return DocumentRequisites(
      takenAt: r.optString('takenAt'),
      fixed: r.boolOr('fixed', false),
      changes: RequisiteChange.listFrom(json['changes']),
      filled: RequisiteChange.listFrom(json['filled']),
      madeLater: [
        for (final c in r.mapList('madeLater'))
          (
            cardName: JsonReader(c).stringOr('cardName', ''),
            madeOn: JsonReader(c).stringOr('madeOn', ''),
          ),
      ],
      history: [
        for (final h in r.mapList('history')) RequisitesRefresh.fromJson(h),
      ],
    );
  }

  /// When the document took its requisites from the cards; `null` for a
  /// document that prints with the cards now.
  final String? takenAt;

  /// Whether the document keeps the requisites it was submitted with: no
  /// refresh from the cards changes them.
  final bool fixed;
  final List<RequisiteChange> changes;

  /// The details blank then that the print takes from the card now.
  final List<RequisiteChange> filled;

  /// The cards made after the date of the document.
  final List<({String cardName, String madeOn})> madeLater;

  /// The oldest first.
  final List<RequisitesRefresh> history;
}
