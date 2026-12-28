part of 'report_viewer_page.dart';

/// The parameters of the report: the form, the links between them, the names of
/// what is chosen.
extension _ReportParams on _ReportViewerState {
  /// Sets parameter [name] of [frame] (and its representation) as the
  /// editor reported it; a committed change asks the server which
  /// dependent parameters to clear or fill.
  void _setParam(
    ReportFrame frame,
    ReportMeta meta,
    FieldMeta p,
    Object? value,
    String? repr, {
    required bool commit,
  }) {
    final previous = frame.params[p.name];
    _update(() {
      if (value == null) {
        frame.params.remove(p.name);
      } else {
        frame.params[p.name] = value;
      }
      // A name the parameter already carries is updated to the new value (an
      // account of a saved variant), as in a catalog card.
      if (p.kind.hasRepresentation || frame.params.containsKey(p.reprKey)) {
        frame.params[p.reprKey] = repr;
      }
    });
    if (commit && previous != value) unawaited(_link(frame, meta, p.name));
  }

  void _clearParams(ReportFrame frame, Iterable<String> names) {
    for (final n in names) {
      if (!frame.params.containsKey(n) && !frame.params.containsKey('$n\$')) {
        continue;
      }
      frame.params
        ..remove(n)
        ..remove('$n\$');
    }
  }

  /// Calls `choice.links.calculate` after [changed] changes: the server clears
  /// parameters that no longer match and fills those with a single candidate;
  /// its notices are shown in a snack bar. A register's groupings follow the
  /// register on the client. With an older server, the client clears the
  /// dependent parameters itself.
  Future<void> _link(ReportFrame frame, ReportMeta meta, String changed) async {
    _update(() => _clearParams(frame, localDependents(meta.params, changed)));
    final seq = ++frame.linkSeq;
    final asked = (frame.unlinked..add(changed)).toList();
    ChoiceLinks links;
    try {
      links = await ref
          .read(apiProvider)
          .choiceLinks(
            reportChoiceRequest(frame.code, changed, frame.params),
            asked,
          );
    } on Object catch (e) {
      if (!mounted || seq != frame.linkSeq) return;
      frame.unlinked.removeAll(asked);
      // No `choice.links.calculate` (older server) or it failed: the structural
      // dependents (subconto of an account) must not keep stale values.
      _update(
        () => _clearParams(
          frame,
          asked
              .expand(
                (name) => localDependents(meta.params, name, structural: true),
              )
              .where((name) => !asked.contains(name)),
        ),
      );
      if (e is RpcException && e.code != RpcErrorCode.methodNotFound) {
        showErrorSnack(context, e);
      }
      return;
    }
    if (!mounted || seq != frame.linkSeq) return;
    frame.unlinked.removeAll(asked);
    _update(() {
      for (final c in links.changes) {
        if (asked.contains(c.path)) continue;
        if (c.value == null) {
          _clearParams(frame, [c.path]);
        } else {
          frame.params[c.path] = c.value;
          if (c.repr != null) frame.params['${c.path}\$'] = c.repr;
        }
      }
    });
    if (links.notices.isNotEmpty) {
      showInfoSnack(context, links.notices.map((n) => n.message).join('\n'));
    }
  }

  /// Fetches names for references set without one: a drill-down or a link from
  /// another screen (a document's postings panel) passes only the ids of
  /// `sub1…sub3`, `document`, `org`. The editor would show the raw id, so the
  /// name is read once from `catalog.get` / `doc.get`.
  void _ensureReprs(ReportFrame frame, List<FieldMeta> fields) {
    for (final f in fields) {
      if (f.kind != FieldKind.ref) continue;
      final id = frame.params[f.name]?.toString();
      final type = f.refType;
      if (id == null || id.isEmpty || type == null) continue;
      final repr = frame.params[f.reprKey]?.toString();
      if (repr != null && repr.isNotEmpty) continue;
      if (!frame.reprAsked.add('${f.name}=$id')) continue;
      unawaited(_fetchRepr(frame, f, type, id));
    }
  }

  Future<void> _fetchRepr(
    ReportFrame frame,
    FieldMeta f,
    String type,
    String id,
  ) async {
    final api = ref.read(apiProvider);
    String? name;
    try {
      if (f.isDocumentRef) {
        final doc = await api.docGet(id);
        if (!mounted) return;
        final types = await ref.read(documentTypesProvider.future);
        final label =
            types.where((t) => t.code == doc.type).firstOrNull?.label ??
            doc.type;
        name = documentDisplay(label, doc.number ?? '', doc.date);
      } else {
        name = (await api.catalogGet(type, id)).display;
      }
    } on Object {
      return; // The id stays visible; forming the report still works.
    }
    if (!mounted || frame.params[f.name]?.toString() != id) return;
    _update(() => frame.params[f.reprKey] = name);
  }

  /// The analytic types of the report's organization on the report date
  /// (`analytics.field.list`), for a report with an analytic-types field (the
  /// trial balance detail by the analytics of a posting, «Вид аналітики» of
  /// «Картка аналітики»); none while they load or for any other report.
  List<AnalyticsField> _orgAnalyticFields(
    ReportMeta meta,
    JsonMap params,
    String? activeOrg,
  ) {
    if (!meta.params.any((p) => p.analyticTypes)) return const [];
    final org = params['org']?.toString() ?? activeOrg;
    if (org == null || org.isEmpty) return const [];
    final asked = (params['to'] ?? params['date'])?.toString() ?? '';
    final String date = asked.isNotEmpty
        ? asked
        : ref.watch(businessTodayProvider);
    return ref
            .watch(
              analyticsFieldsProvider((org: org, date: date, docType: null)),
            )
            .value ??
        const [];
  }

  /// All analytics types in the database, code → name, for a report with an
  /// analytic-types field: supplies the name of a type the organization does
  /// not keep on the report date (opened from the card of its value); none
  /// while they load or for any other report.
  Map<String, String> _analyticTypeNames(ReportMeta meta) {
    if (!meta.params.any((p) => p.analyticTypes)) return const {};
    return {
      for (final t
          in ref.watch(analyticTypesProvider).value ?? const <CatalogItem>[])
        t.code: t.display,
    };
  }

  Widget _paramsForm(BuildContext context, ReportFrame frame, ReportMeta meta) {
    final org = ref.watch(activeOrgIdProvider);
    final dependent = meta.params.any(
      (p) => p.isDependent || p.subcontoKindsOf != null,
    );
    final registers = meta.params.any((p) => p.dimOf != null)
        ? (ref.watch(registersMetaProvider).value ??
              const <String, RegisterMeta>{})
        : const <String, RegisterMeta>{};
    final types = _orgAnalyticFields(meta, frame.params, org);
    final fields = reportFormFields(
      meta.params,
      frame.params,
      ReportFormContext(
        accounts: dependent
            ? (ref.watch(accountsProvider).value ??
                  const <String, AccountMeta>{})
            : const {},
        kinds: dependent
            ? (ref.watch(subcontoKindsProvider).value ??
                  const <String, SubcontoKind>{})
            : const {},
        registers: registers,
        analyticTypes: {for (final t in types) t.type: t.label},
        analyticValues: {for (final t in types) t.type: t.values},
        typeNames: _analyticTypeNames(meta),
      ),
    );
    _ensureReprs(frame, fields);
    final techParams = _techParams(frame.code);
    final filters = [
      for (final f in hiddenFilters(meta.params, frame.params))
        if (!techParams.contains(f.name)) f,
    ];
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 12, 16, 8),
      child: FocusTraversalGroup(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            FormBuilder(
              // A new frame or an applied variant rebuilds the form.
              key: ValueKey(
                'params:${frame.code}:${_stack.length}:$_paramsGeneration',
              ),
              fields: fields,
              values: frame.params,
              // «Початок — Кінець періоду» is a single «Період» field.
              periods: true,
              org: org,
              choice: (p) =>
                  reportChoiceRequest(frame.code, p.name, frame.params),
              onChanged: (name, v, {repr, required commit}) => _setParam(
                frame,
                meta,
                fields.firstWhere((f) => f.name == name),
                v,
                repr,
                commit: commit,
              ),
            ),
            if (filters.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Wrap(
                  spacing: 8,
                  runSpacing: 4,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    const Text('Відбір:'),
                    // `status:report-filter-<param>`: a filter the report
                    // was opened with
                    for (final f in filters)
                      withSemanticsId(
                        'status:report-filter-${f.name}',
                        InputChip(
                          key: Key('report-filter-${f.name}'),
                          label: Text('${f.label}: ${f.value}'),
                          deleteButtonTooltipMessage: 'Зняти відбір',
                          onDeleted: () =>
                              _update(() => _clearParams(frame, [f.name])),
                        ),
                      ),
                  ],
                ),
              ),
          ],
        ),
      ),
    );
  }
}
