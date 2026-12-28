part of 'statements_page.dart';

// --- comparatives --------------------------------------------------------------

/// The comparatives typed on the page and not saved yet, by form (`form@to`)
/// and line. The page holds them, so another tab or another form does not drop
/// them, and while they differ from what the server keeps it asks before it
/// closes. What the server keeps comes from the response to the save or from
/// the first read of a form, never from a read that may be older than the save.
class ComparativesDraft extends ChangeNotifier {
  final _values = <String, Map<String, Object?>>{};
  final _saved = <String, Map<String, Object?>>{};
  final _rows = <String, Map<String, StatementsComparative>>{};

  /// Saves the form the tab shows (set while the tab is on screen): «Зберегти»
  /// of the question before leaving.
  Future<bool> Function()? save;

  /// Some typed value differs from the server's.
  bool get dirty => _values.keys.any(dirtyForm);

  /// The typed values of form [id] differ from the server's.
  bool dirtyForm(String id) {
    final typed = _values[id] ?? const {};
    final saved = _saved[id] ?? const {};
    return {
      ...typed.keys,
      ...saved.keys,
    }.any((code) => !_sameAmount(typed[code], saved[code]));
  }

  /// The value of line [code] of form [id].
  Object? value(String id, String code) => _values[id]?[code];

  /// What the server keeps of form [id], by line: the exact values typed before
  /// and the thousands of an imported statement.
  Map<String, StatementsComparative> rows(String id) => _rows[id] ?? const {};

  /// The lines of form [id] whose exact value the server keeps and whose field
  /// is empty now.
  List<String> cleared(String id) => [
    for (final MapEntry(key: code, value: v)
        in (_saved[id] ?? const <String, Object?>{}).entries)
      if (!_sameAmount(v, null) && _sameAmount(_values[id]?[code], null)) code,
  ];

  /// Takes the server's values of form [id] only if the form is not known yet:
  /// a read after a save may still return the values from before it.
  void load(String id, Map<String, StatementsComparative> server) {
    if (_saved.containsKey(id)) return;
    _take(id, server);
  }

  /// The fields show the exact values only: the thousands of an imported line
  /// are not a sum in hryvnias with kopecks.
  void _take(String id, Map<String, StatementsComparative> server) {
    final exact = {for (final c in server.values) c.line: c.exact?.toString()};
    _rows[id] = server;
    _saved[id] = {...exact};
    _values[id] = {...exact};
  }

  /// What the server keeps of form [id] after a save or an import: the
  /// fields show it.
  void stored(String id, Map<String, StatementsComparative> server) {
    _take(id, server);
    notifyListeners();
  }

  /// [sent] is on its way to the server: the baseline until the answer.
  /// Returns the baseline before, for [refused].
  Map<String, Object?> sending(String id, Map<String, Object?> sent) {
    final before = _saved[id] ?? const {};
    _saved[id] = {...sent};
    notifyListeners();
    return before;
  }

  /// Restores the previous baseline after the server rejects what was sent.
  void refused(String id, Map<String, Object?> before) {
    _saved[id] = {...before};
    notifyListeners();
  }

  void type(String id, String code, Object? v) {
    (_values[id] ??= {})[code] = v;
    notifyListeners();
  }

  /// Discards what was typed: the forms are re-read from the server.
  void drop() {
    _values.clear();
    _saved.clear();
    _rows.clear();
    notifyListeners();
  }

  /// Whether the page is gone: a response that comes later changes nothing
  /// here.
  bool _gone = false;

  @override
  void notifyListeners() {
    if (!_gone) super.notifyListeners();
  }

  @override
  void dispose() {
    _gone = true;
    super.dispose();
  }
}

/// Whether two amounts of a field are equal: empty equals absent, and `400000`
/// equals `400000.00`.
bool _sameAmount(Object? a, Object? b) {
  String text(Object? v) => '${v ?? ''}'
      .replaceAll(RegExp(r'[\s\u00a0\u202f]'), '')
      .replaceAll(',', '.');
  final (ta, tb) = (text(a), text(b));
  final (x, y) = (num.tryParse(ta), num.tryParse(tb));
  if (x != null && y != null) return x == y;
  return ta == tb;
}

/// Whether the server keeps of the line the thousands of a filed statement and
/// no exact sum.
bool _isImported(StatementsComparative c) =>
    c.exact == null && c.presented != null;

/// What the empty field of an imported line shows: «4 950,0 тис. грн».
String? _thousands(StatementsComparative? c) =>
    c != null && _isImported(c) ? '${Fmt.decimal(c.presented)} тис. грн' : null;

class _ComparativesTab extends ConsumerStatefulWidget {
  const _ComparativesTab({
    required this.org,
    required this.package,
    required this.draft,
  });

  final String org;
  final StatementsPackage package;
  final ComparativesDraft draft;

  @override
  ConsumerState<_ComparativesTab> createState() => _ComparativesTabState();
}

class _ComparativesTabState extends ConsumerState<_ComparativesTab> {
  String? _form;
  List<String> _errors = const [];

  StatementsPackage get p => widget.package;
  ComparativesDraft get _draft => widget.draft;

  List<StatementsFormView> get _forms => [
    for (final f in p.forms)
      if (f.acceptsComparatives) f,
  ];

  StatementsFormView get _shown =>
      _forms.where((f) => f.form == _form).firstOrNull ?? _forms.first;

  /// The form in the draft: its code, the period and the organization.
  String _id(StatementsFormView form) => '${widget.org}|${form.form}@${p.to}';

  /// What the server keeps of [form] by line, from [all].
  Map<String, StatementsComparative> _server(
    StatementsFormView form,
    List<StatementsComparative> all,
  ) => comparativesOf(all, form, p.period.to.month);

  /// The edition the stored lines of [form] were entered by, when the form is
  /// made by another one: the same code may mean another set of accounts.
  String? _otherEdition(StatementsFormView form) => _draft
      .rows(_id(form))
      .values
      .map((c) => c.edition)
      .where((e) => e != form.edition)
      .firstOrNull;

  /// Asks before the lines typed replace those of another edition: the two
  /// never stand in one column.
  Future<bool> _confirmReplacing(
    StatementsFormView form,
    String edition,
  ) => showConfirmDialog(
    context,
    title: 'Замінити показники іншого видання?',
    message:
        'Показники форми № ${form.form} внесено за виданням $edition '
        '(${counted(_draft.rows(_id(form)).length, 'рядок', 'рядки', 'рядків')}), '
        'а форма складається за виданням ${form.edition}. Запис прибере їх '
        'і залишить лише суми, які зараз у полях.',
    confirmLabel: 'Замінити',
    destructive: true,
    confirmKey: const Key('comparatives-replace'),
  );

  @override
  void initState() {
    super.initState();
    _draft.save = _saveShown;
  }

  @override
  void dispose() {
    if (_draft.save == _saveShown) _draft.save = null;
    super.dispose();
  }

  /// «Зберегти» of the question before leaving: the form shown.
  Future<bool> _saveShown() async {
    if (_forms.isEmpty) return true;
    try {
      return await _save(_shown) != null;
    } on Object catch (e) {
      if (mounted) showErrorSnack(context, e);
      return false;
    }
  }

  /// The comparatives and the package belong to the session (no autoDispose):
  /// what a save or an import changed is re-read even if the tab was closed
  /// while the server was responding.
  void _refreshComparatives(ProviderContainer session) {
    session.invalidate(
      comparativesProvider((org: widget.org, year: p.period.to.year)),
    );
    _refreshPackage(session, widget.org, p.to);
  }

  Future<String?> _save(StatementsFormView form, {bool clear = false}) async {
    final id = _id(form);
    final typed = {
      for (final l in form.valueLines)
        l.code: '${_draft.value(id, l.code) ?? ''}',
    };
    final r = clear
        ? (lines: <StatementsComparativesSetLines>[], errors: <String>[])
        : comparativeLines(form, typed);
    setState(() => _errors = r.errors);
    if (r.errors.isNotEmpty) return null;

    // With this list the server keeps every line it does not name: the
    // imported ones have no exact value and are not sent. Without it the lines
    // replace the whole column.
    List<String>? removed;
    final other = _otherEdition(form);
    if (!clear) {
      removed = _draft.cleared(id);
      if (r.lines.isEmpty && removed.isEmpty) {
        return 'Точних сум не внесено: порівняльні показники форми '
            '№ ${form.form} без змін';
      }
      if (other != null) {
        if (!await _confirmReplacing(form, other) || !mounted) return null;
        removed = null;
      }
    }

    final session = _session(context);
    // What is being sent no longer counts as «not saved», so leaving the page
    // while the server responds does not ask; a rejection puts it back.
    final before = _draft.sending(id, clear ? const {} : typed);
    final List<StatementsComparative> saved;
    try {
      saved = await ref
          .read(statementsServerProvider)
          .comparativesSet(
            org: widget.org,
            form: form.form,
            column: form.comparativeColumn,
            edition: form.edition,
            year: p.period.to.year,
            month: form.isBalance ? null : p.period.to.month,
            lines: r.lines,
            removed: removed,
          );
    } on Object {
      _draft.refused(id, before);
      rethrow;
    }
    _refreshComparatives(session);
    // The fields show what the server keeps now, not a read of the provider,
    // which may still be the one from before the save.
    _draft.stored(id, _server(form, saved));
    if (mounted) setState(() {});
    return clear
        ? 'Порівняльні показники форми № ${form.form} видалено'
        : 'Порівняльні показники форми № ${form.form} записано: '
              '${r.lines.length}';
  }

  /// Asks before an import replaces lines entered by hand; [counts] is the
  /// sentence of the server that counts them by form.
  Future<bool> _confirmImport(String counts) => showConfirmDialog(
    context,
    title: 'Замінити внесене вручну?',
    message:
        '$counts. Щоб зберегти уточнені суми, випишіть їх і внесіть знову '
        'після імпорту.',
    confirmLabel: 'Замінити',
    destructive: true,
    confirmKey: const Key('comparatives-import-replace'),
  );

  Future<String?> _import() async {
    final file = await ref.read(statementsXmlPickerProvider)();
    if (file == null || !mounted) return null;
    final session = _session(context);
    final api = ref.read(statementsServerProvider);
    final base64 = base64Encode(file.bytes);
    StatementsImported r;
    try {
      r = await api.comparativesImport(
        org: widget.org,
        base64: base64,
        replaceEntered: false,
      );
    } on RpcException catch (e) {
      final entered = ValidationErrors.of(e).fieldMessage('replaceEntered');
      if (entered == null || !mounted) rethrow;
      if (!await _confirmImport(entered)) return null;
      r = await api.comparativesImport(
        org: widget.org,
        base64: base64,
        replaceEntered: true,
      );
    }
    // The imported lines replace the fields of their forms: read after the
    // import, not the provider's read from before it.
    _refreshComparatives(session);
    final all = await api.comparativesGet(
      org: widget.org,
      year: p.period.to.year,
    );
    for (final f in _forms) {
      _draft.stored(_id(f), _server(f, all));
    }
    if (!mounted) return null;
    setState(() {});
    return 'Імпортовано з «${file.name}»: форма ${r.form}, '
        '${r.periodYear} рік, '
        '${counted(r.lines, 'рядок', 'рядки', 'рядків')}'
        '${r.replaced.isEmpty ? '' : '; замінено внесених вручну: ${r.replaced.length}'}';
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final forms = _forms;
    if (forms.isEmpty) {
      return const EmptyState(
        message: 'Форм для порівняльних показників немає',
      );
    }
    final form = _shown;
    final id = _id(form);
    final key = (org: widget.org, year: p.period.to.year);
    final stored = ref.watch(comparativesProvider(key));
    final column = form.columns
        .where((c) => c.key == form.comparativeColumn)
        .firstOrNull;
    return AsyncView<List<StatementsComparative>>(
      value: stored,
      onRetry: () => ref.invalidate(comparativesProvider(key)),
      data: (all) {
        _draft.load(id, _server(form, all));
        final rows = _draft.rows(id);
        final other = _otherEdition(form);
        // Without the right the commands say the reason of the server.
        final write = methodPermit(ref, StatementsMethods.comparativesSet);
        final import = methodPermit(ref, StatementsMethods.comparativesImport);
        return ActionHost(
          actions: [
            AppAction(
              id: 'import',
              label: 'Імпорт XML J09…',
              icon: Icons.upload_file_outlined,
              enabled: import.isAllowed,
              disabledReason: import.reason,
              confirm: _draft.dirty
                  ? 'Суми, внесені на цій вкладці й не записані, буде втрачено.'
                  : null,
              run: _import,
            ),
            AppAction(
              id: 'save',
              label: 'Записати',
              primary: true,
              // Ctrl+S, as in every form of the program and in BAS.
              shortcut: AppCommands.save,
              enabled: write.isAllowed,
              disabledReason: write.reason,
              run: () => _save(form),
            ),
            AppAction(
              id: 'clear',
              label: 'Видалити введені',
              destructive: true,
              // irreversible: the typed comparatives of the form go
              confirm:
                  'Введені й імпортовані порівняльні показники форми буде '
                  'видалено; у формі лишаться показники з обліку.',
              enabled: write.isAllowed && rows.isNotEmpty,
              disabledReason: write.reason ?? 'Введених показників форми немає',
              run: () => _save(form, clear: true),
            ),
          ],
          // A form of input: Enter and Tab go from «Форма» through the lines,
          // the buttons come after them.
          child: TabOrder.fieldsFirst(
            ListView(
              padding: DsPage.body,
              children: [
                Text(
                  'Для підприємства, що почало облік у програмі, показники '
                  'попереднього року вводяться вручну або імпортуються з XML '
                  'поданої звітності (J0901107, J0901205, J0900108, J0900207, '
                  'J0900904). Вони мають перевагу над даними обліку '
                  '(Закон № 996-XIV, ст. 11, 13; НП(С)БО 1, розд. II).',
                  style: theme.textTheme.bodySmall,
                ),
                const SizedBox(height: 12),
                Wrap(
                  spacing: 12,
                  runSpacing: 8,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    SizedBox(
                      width: 360,
                      child: DsDropdownField<String>(
                        key: const Key('comparatives-form'),
                        value: form.form,
                        label: 'Форма',
                        items: [
                          for (final f in forms)
                            DropdownMenuItem(
                              value: f.form,
                              child: Text(
                                f.display,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                        ],
                        onChanged: (v) => setState(() {
                          _form = v;
                          _errors = const [];
                        }),
                      ),
                    ),
                    Text(
                      'Графа: ${column?.label ?? form.comparativeColumn}',
                      key: const Key('comparatives-column'),
                    ),
                    const ActionButtons(only: ['import']),
                  ],
                ),
                if (other != null) ...[
                  const SizedBox(height: 8),
                  Text(
                    'Показники цієї графи внесено за виданням $other, а форма '
                    'складається за виданням ${form.edition}. Розкладіть їх за '
                    'новим виданням і запишіть разом: запис замінить усі '
                    'попередні.',
                    key: const Key('comparatives-edition'),
                  ),
                ] else if (rows.values.any(_isImported)) ...[
                  const SizedBox(height: 8),
                  const Text(
                    'Імпортовані показники видно в порожніх полях — у тисячах '
                    'гривень, як у поданому звіті. Внесіть точну суму в '
                    'гривнях: вона замінить показник цього рядка, решта рядків '
                    'лишиться. Якщо суми не було, внесіть 0,00.',
                    key: Key('comparatives-imported'),
                  ),
                ],
                const SizedBox(height: 12),
                for (final e in _errors)
                  Text(e, style: TextStyle(color: theme.colorScheme.error)),
                _statementTable(
                  fixed: 60 + 150 + 170,
                  SimpleTable(
                    key: const Key('comparatives-lines'),
                    columns: const [
                      SimpleColumn('Стаття'),
                      SimpleColumn('Код', width: _codeWidth),
                      SimpleColumn(
                        'Зараз у формі, грн',
                        width: FixedColumnWidth(150),
                        numeric: true,
                      ),
                      SimpleColumn(
                        'Порівняльний показник, грн',
                        width: FixedColumnWidth(170),
                        numeric: true,
                      ),
                    ],
                    rows: [
                      for (final l in form.valueLines)
                        [
                          SimpleCell(l.label),
                          SimpleCell(l.code),
                          SimpleCell(
                            Fmt.amount(l.exact?[form.comparativeColumn]),
                          ),
                          FieldEditor(
                            key: Key('comparative-${l.code}'),
                            meta: FieldMeta(
                              name: 'line${l.code}',
                              label: '',
                              kind: FieldKind.amount,
                              hint: _thousands(rows[l.code]),
                            ),
                            value: _draft.value(id, l.code),
                            // The field shows its [value] after it commits, so
                            // the tab is rebuilt with what was typed (otherwise
                            // the typed value would vanish on Enter).
                            onChanged: (v, _, {required commit}) =>
                                setState(() => _draft.type(id, l.code, v)),
                          ),
                        ],
                    ],
                  ),
                ),
                const SizedBox(height: 12),
                const ActionButtons(only: ['save', 'clear']),
              ],
            ),
          ),
        );
      },
    );
  }
}
