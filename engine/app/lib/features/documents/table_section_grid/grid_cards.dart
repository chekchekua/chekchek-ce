part of 'table_section_grid.dart';

/// The rows as cards: the collapsed ones, the open one with the form of the row.
extension _GridCards on TableSectionGridState {
  /// A table column as a card sees it, from its metadata alone: the kind of its
  /// value, whether it is required (by the metadata or the state of the object)
  /// and `summary`. What a user types into a row (its numbers that the server
  /// does not compute) also describes the row: «кількість × ціна» on the second
  /// line.
  RowCardColumn _cardColumnOf(FieldMeta f) => RowCardColumn(
    label: f.label,
    id: f.name,
    kind: switch (f.kind) {
      FieldKind.ref || FieldKind.account => RowCardKind.reference,
      FieldKind.amount || FieldKind.price => RowCardKind.money,
      FieldKind.int_ ||
      FieldKind.decimal ||
      FieldKind.qty ||
      FieldKind.rate => RowCardKind.number,
      FieldKind.date || FieldKind.period => RowCardKind.date,
      FieldKind.string ||
      FieldKind.text ||
      FieldKind.bool_ ||
      FieldKind.enum_ ||
      FieldKind.composite ||
      FieldKind.analytics ||
      FieldKind.costAddress ||
      FieldKind.analyticsSplit => RowCardKind.text,
    },
    required: widget.editor.fieldStates.isColumnRequired(
      widget.table,
      f,
      widget.editor.formValues,
    ),
    summary: f.summary || (f.kind.isNumeric && !f.computed && !f.readOnly),
  );

  /// The text of the cell of row [r], column [c] on a collapsed card: as the
  /// table shows it, except that a checked check box shows its label.
  String _cardText(int r, int c, DocRow row) {
    final f = _fieldAt(r, c);
    if (!_visibleInRow(fields[c], r, row)) return '';
    if (f.kind == FieldKind.bool_) return row[f.name] == true ? f.label : '';
    return displayFieldValue(f, row);
  }

  /// Whether the row [r] has an error of the last check (a cell or the
  /// whole row).
  bool _rowHasError(int r, Map<String, String> errors) {
    final prefix = '$tableName[$r]';
    return errors.keys.any((k) => k == prefix || k.startsWith('$prefix.'));
  }

  /// Handles a tap on a collapsed card: its row becomes current and expands,
  /// and the cursor stays in the column it was in. No editor opens, so the
  /// screen keyboard does not come up by itself.
  void _openCard(int r) {
    if (r >= rows.length || _picking) return;
    if (_isCurrent(r) && _cardOpen) return;
    if (_editing) _commitEdit(refocus: false);
    _select(r, _col);
    _gridFocus.requestFocus();
  }

  GlobalKey _fieldKey(int c) =>
      _fieldKeys[c] ??= GlobalKey(debugLabel: 'table-card-field-$c');

  /// Keeps the card of row [r] and its current field in view. The cards above
  /// the current one are collapsed, so its card starts at [r] ×
  /// [RowCard.collapsedHeight]. The field is revealed once it is laid out, in
  /// the box of the cards or, when the cards are in the page scroll (a phone
  /// form), in that scroll. With [smooth], the scroll animates there (a card
  /// that appeared or opened); otherwise it jumps (the keys). While the card is
  /// still unfolding, the field is revealed again, smoothly, once it has
  /// unfolded.
  void _revealCard(int r, {bool smooth = false, bool settle = true}) {
    if (_cardsBounded && _vScroll.hasClients) {
      final pos = _vScroll.position;
      final top = r * RowCard.collapsedHeight;
      if (top < pos.pixels || top > pos.pixels + pos.viewportDimension) {
        // Far away: the card must be built first.
        _vScroll.jumpTo(math.min(top, pos.maxScrollExtent));
      }
    }
    final duration = smooth ? RowCardMotion.scrollTime(context) : Duration.zero;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_cards) return;
      final ctx = _fieldKeys[_col]?.currentContext;
      final box = ctx?.findRenderObject();
      if (ctx == null || box == null || !box.attached) return;
      final viewport = RenderAbstractViewport.maybeOf(box);
      final p = _cardsBounded
          ? (_vScroll.hasClients ? _vScroll.position : null)
          : Scrollable.maybeOf(ctx)?.position;
      if (viewport == null || p == null) return;
      final fieldTop = viewport.getOffsetToReveal(box, 0).offset;
      // The first field brings the header of its card (the commands of the row)
      // with it.
      final atTop = _col == 0 && _cardsBounded
          ? math.min(fieldTop, _row * RowCard.collapsedHeight)
          : fieldTop;
      final atBottom = viewport.getOffsetToReveal(box, 1).offset;
      final double? to = p.pixels > atTop
          ? atTop
          : (p.pixels < atBottom ? atBottom : null);
      if (to != null) {
        final target = to.clamp(p.minScrollExtent, p.maxScrollExtent);
        if (duration == Duration.zero) {
          p.jumpTo(target);
        } else {
          unawaited(
            p.animateTo(
              target,
              duration: duration,
              curve: RowCardMotion.scrollCurve,
            ),
          );
        }
      }
    });
    final unfold = RowCardMotion.unfoldTime(context);
    if (settle && unfold > Duration.zero) {
      _settleTimer?.cancel();
      _settleTimer = Timer(unfold, () {
        if (mounted && _cards && _row == r) {
          _revealCard(r, smooth: true, settle: false);
        }
      });
    }
  }

  Widget _cardsView(BuildContext context, Map<String, String> errors) {
    final active = _gridFocus.hasFocus || _editing;
    final style = GridStyle.of(context);
    return LayoutBuilder(
      builder: (context, box) {
        final bounded = box.hasBoundedHeight;
        _cardsBounded = bounded;
        _ids; // the ids of the rows of now
        // The card of a removed row folds away at its place, between the cards
        // of the rows (visual positions: the rows and that card).
        final leaving = _leaving;
        final ghostAt = leaving == null
            ? null
            : math.min(leaving.at, rows.length);
        final count = rows.length + (ghostAt == null ? 0 : 1);
        int? rowAt(int v) => ghostAt == null
            ? v
            : (v == ghostAt ? null : (v > ghostAt ? v - 1 : v));
        int placeOf(int r) => ghostAt != null && r >= ghostAt ? r + 1 : r;
        Key keyAt(int v) {
          final r = rowAt(v);
          return r == null
              ? ValueKey(('gone', leaving!.id))
              : ValueKey(('row', _rowIds[r]));
        }

        Widget itemAt(BuildContext context, int v) {
          final r = rowAt(v);
          return r == null
              ? _leavingCard(context, leaving!)
              : _movingCard(context, r, active, errors);
        }

        final arrivedRow = _arrived == null ? -1 : _rowIds.indexOf(_arrived!);
        final Widget list = rows.isEmpty && leaving == null
            ? GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTap: _gridFocus.requestFocus,
                child: Align(
                  alignment: Alignment.topLeft,
                  child: EmptyState(
                    key: const Key('table-empty-hint'),
                    message: _emptyText(context),
                    dense: true,
                  ),
                ),
              )
            : bounded
            ? ListView.builder(
                controller: _vScroll,
                itemCount: count,
                itemBuilder: (context, v) =>
                    KeyedSubtree(key: keyAt(v), child: itemAt(context, v)),
                // A card keeps its element when the cards around it move.
                findChildIndexCallback: (key) {
                  for (var v = 0; v < count; v++) {
                    if (keyAt(v) == key) return v;
                  }
                  return null;
                },
              )
            // In the single scroll of a phone form, only the cards near the
            // visible part are built (building 200 cards at once takes ≈ 2,4
            // s). The expanded card is always built, so its editors keep the
            // focus.
            : LazyColumn(
                itemCount: count,
                itemExtent: RowCard.collapsedHeight,
                keep: {
                  if (_cardOpen && _row < rows.length) placeOf(_row),
                  ?ghostAt,
                  if (arrivedRow >= 0) placeOf(arrivedRow),
                },
                itemKey: keyAt,
                itemBuilder: itemAt,
              );
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          mainAxisSize: bounded ? MainAxisSize.max : MainAxisSize.min,
          children: [
            if (bounded) Expanded(child: list) else list,
            _cardsBar(context, style),
          ],
        );
      },
    );
  }

  /// Under the cards: «+ Рядок» (Ins) and, at the end, «Таблиця / Картки»
  /// (also when the host owns the choice: the form lays its box out by it).
  Widget _cardsBar(BuildContext context, GridStyle style) => Container(
    decoration: BoxDecoration(border: Border(top: style.divider)),
    padding: const EdgeInsets.symmetric(
      horizontal: DsGrid.cellPaddingX,
      vertical: DsSpace.xxs,
    ),
    child: Row(
      children: [
        if (!widget.readOnly)
          withSemanticsId(
            'action:${TableSectionGridState.cardActionId('row-card-add', tableName)}',
            Tooltip(
              message: AppCommands.withKey(
                context,
                'Додати рядок',
                AppCommands.create,
              ),
              excludeFromSemantics: true,
              child: TextButton.icon(
                key: TableSectionGridState.cardsAddKeyOf(tableName),
                onPressed: addRow,
                icon: const Icon(Icons.add, size: DsSize.iconSm),
                label: const Text('Рядок'),
              ),
            ),
          ),
        const Spacer(),
        _layoutToggle(context),
      ],
    ),
  );

  /// The commands of the current row in the header of its card: the same as on
  /// the panel of the form, with the same keys.
  List<RowCardAction> _cardActions(BuildContext context) {
    if (widget.readOnly) return const [];
    String tip(String label, SingleActivator key) =>
        AppCommands.withKey(context, label, key);
    return [
      RowCardAction(
        id: TableSectionGridState.cardActionId('row-card-copy', tableName),
        tooltip: tip('Скопіювати рядок', AppCommands.copy),
        icon: Icons.content_copy_outlined,
        onPressed: copyRow,
      ),
      RowCardAction(
        id: TableSectionGridState.cardActionId('row-card-up', tableName),
        tooltip: tip('Перемістити вгору', TableSectionGridState._moveUpKey),
        icon: Icons.arrow_upward,
        onPressed: _row > 0 ? () => moveRow(-1) : null,
      ),
      RowCardAction(
        id: TableSectionGridState.cardActionId('row-card-down', tableName),
        tooltip: tip('Перемістити вниз', TableSectionGridState._moveDownKey),
        icon: Icons.arrow_downward,
        onPressed: _row < rows.length - 1 ? () => moveRow(1) : null,
      ),
      RowCardAction(
        id: TableSectionGridState.cardActionId('row-card-remove', tableName),
        tooltip: tip('Видалити рядок', AppCommands.markDeletion),
        icon: Icons.remove,
        onPressed: removeRow,
      ),
    ];
  }

  /// The card of row [r] with its motion: it grows in when the row was just
  /// added, its height follows its expanding and folding.
  Widget _movingCard(
    BuildContext context,
    int r,
    bool active,
    Map<String, String> errors,
  ) {
    final id = _rowIds[r];
    return RowCardMotion(
      appear: id == _arrived,
      onShown: () {
        if (_arrived == id) _arrived = null;
      },
      child: _cardOf(context, r, active, errors),
    );
  }

  /// The card of the row just removed, folding away: its texts as they
  /// were; no node of a cell (the row is gone) and no gestures.
  Widget _leavingCard(
    BuildContext context,
    ({int at, DocRow row, int id}) leaving,
  ) {
    String valueOf(int c) {
      if (c >= fields.length) return '';
      final f = fields[c];
      if (f.kind == FieldKind.bool_) {
        return leaving.row[f.name] == true ? f.label : '';
      }
      return displayFieldValue(f, leaving.row);
    }

    return IgnorePointer(
      child: ExcludeSemantics(
        child: RowCardMotion(
          key: TableSectionGridState.leavingKey,
          leave: true,
          onGone: () {
            if (mounted && _leaving?.id == leaving.id) {
              _update(() => _leaving = null);
            }
          },
          child: RowCard(
            spec: cardSpec,
            valueOf: valueOf,
            number: leaving.at + 1,
            position: leaving.at,
            cellId: (_) => null,
          ),
        ),
      ),
    );
  }

  /// The card of row [r]: collapsed or, for the current row, expanded into the
  /// form of the row.
  Widget _cardOf(
    BuildContext context,
    int r,
    bool active,
    Map<String, String> errors,
  ) {
    final row = rows[r];
    final spec = cardSpec;
    final error = _rowHasError(r, errors);
    final status = GridCellMarks.rowStatus(context, error: error);
    if (!_expandedNow(r)) {
      return RowCard(
        spec: spec,
        valueOf: (c) => _cardText(r, c, row),
        number: r + 1,
        status: status,
        position: r,
        selected: _isCurrent(r),
        focused: active,
        error: error,
        cellId: (c) => _cellId(r, c),
        onTap: () => _openCard(r),
        onLongPressStart: (d) => _cardCopyMenu(r, d.globalPosition),
      );
    }
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: DsSpace.xs),
      child: RowCard(
        spec: spec,
        valueOf: (c) => _cardText(r, c, row),
        number: r + 1,
        status: status,
        position: r,
        selected: true,
        focused: active,
        error: error,
        expanded: true,
        actions: _cardActions(context),
        // The cells of the form below are those nodes.
        cellId: (_) => null,
        onTap: _collapseCard,
        onLongPressStart: (d) => _cardCopyMenu(r, d.globalPosition),
        body: _cardForm(context, r, row, active, errors),
      ),
    );
  }

  /// The form of the current row: every column as a field under its label, in
  /// column order. Each field is the table cell itself, with its editor,
  /// conditions and recalculation; on a card as wide as a tablet, two fields
  /// sit side by side. A field the row hides is left out.
  Widget _cardForm(
    BuildContext context,
    int r,
    DocRow row,
    bool active,
    Map<String, String> errors,
  ) {
    final items = [
      for (var c = 0; c < fields.length; c++)
        // The field being typed stays, as its column does ([fields]).
        if (_visibleInRow(fields[c], r, row) ||
            _editing && _isCurrent(r) && c == _col)
          _cardField(context, r, c, row, active, errors),
    ];
    return LayoutBuilder(
      builder: (context, box) {
        if (!DsBreakpoint.isPhone(box.maxWidth) && items.length > 1) {
          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (var i = 0; i < items.length; i += 2)
                Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Expanded(child: items[i]),
                    const SizedBox(width: DsSpace.lg),
                    Expanded(
                      child: i + 1 < items.length
                          ? items[i + 1]
                          : const SizedBox.shrink(),
                    ),
                  ],
                ),
            ],
          );
        }
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: items,
        );
      },
    );
  }

  Widget _cardField(
    BuildContext context,
    int r,
    int c,
    DocRow row,
    bool active,
    Map<String, String> errors,
  ) {
    final style = GridStyle.of(context);
    final block = Padding(
      padding: const EdgeInsets.only(bottom: DsSpace.sm),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _headerTip(
            fields[c],
            Text(
              columnLabel(c),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: DsText.captionMuted(context),
            ),
          ),
          const SizedBox(height: DsSpace.xxs),
          DecoratedBox(
            decoration: BoxDecoration(
              border: Border.fromBorderSide(style.divider),
            ),
            child: _cell(context, r, c, row, double.infinity, active, errors),
          ),
          // Shows the error under the field, as under a header field, because a
          // finger has no hover for the tooltip. It comes after the cell, so
          // adding or removing it never rebuilds the editor.
          ?marksOf(r, c, active: active, errors: errors).message(context),
        ],
      ),
    );
    return KeyedSubtree(key: _fieldKey(c), child: block);
  }
}
