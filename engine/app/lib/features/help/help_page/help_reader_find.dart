part of 'help_reader.dart';

/// «Знайти на сторінці»: the field, the count of the matches, the way to the next
/// one and what is lit.
extension HelpReaderFind on HelpReaderState {
  /// Opens the on-page search with the keyboard in its field and the field's
  /// text selected (pressing Ctrl+F again selects it again). The field appears
  /// with the next frame, so letters typed meanwhile wait for it.
  void openFind() {
    final wasOpen = _findOpen;
    void focus() {
      _findFocus.requestFocus();
      _findText.selection = TextSelection(
        baseOffset: 0,
        extentOffset: _findText.text.length,
      );
    }

    // The letters typed right after Ctrl+F go into the field, however fast:
    // its text is selected before they come.
    TypedIntoField.begin(_findFocus);
    if (wasOpen && _findFocus.context != null) {
      focus();
      return;
    }
    _update(() => _findOpen = true);
    if (!wasOpen && _findText.text.trim().isNotEmpty) {
      _count(keepCurrent: false);
      _hitsSoon();
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) focus();
    });
  }

  /// Closes the search: the highlights disappear and the keyboard goes back
  /// into the text.
  void closeFind() {
    if (!_findOpen) return;
    _update(() {
      _findOpen = false;
      _counts = const [];
      _total = 0;
      _match = -1;
      _hits.clear();
      _hitsRange = null;
    });
    _hitsChanged.value++;
    widget.focusNode.requestFocus();
  }

  void _onFindChanged(String text) {
    widget.handle?._lastQuery = text;
    _update(() => _count(keepCurrent: false));
    _hitsRange = null;
    _hits.clear();
    _hitsChanged.value++;
    if (_match >= 0) unawaited(_reveal());
  }

  /// Counts the matches of each piece; the current one is the first in or after
  /// the view, or with [keepCurrent] the same one, if it still exists.
  void _count({required bool keepCurrent}) {
    final pattern = _pattern = FindPattern(_findText.text);
    final pieces = widget.pieces;
    _counts = [
      for (var i = 0; i < pieces.length; i++)
        pattern.countInFolded(_foldedOf(i)),
    ];
    _total = _counts.fold(0, (a, b) => a + b);
    if (_total == 0) {
      _match = -1;
      return;
    }
    if (keepCurrent && _match >= 0) {
      _match = _match.clamp(0, _total - 1);
      return;
    }
    final first = pieces.firstInView();
    var before = 0;
    for (var i = 0; i < first && i < _counts.length; i++) {
      before += _counts[i];
    }
    _match = before < _total ? before : 0;
  }

  /// The text of piece [i] folded for the search, cached while the text stays
  /// the same.
  String _foldedOf(int i) {
    final text = widget.pieces.textOf(i);
    final kept = _folds[i];
    if (kept != null && kept.$1 == text) return kept.$2;
    final folded = foldForFind(text);
    _folds[i] = (text, folded);
    return folded;
  }

  /// The piece and the place in it of the match [index].
  (int, int)? _placeOf(int index) {
    var left = index;
    for (var i = 0; i < _counts.length; i++) {
      if (left < _counts[i]) return (i, left);
      left -= _counts[i];
    }
    return null;
  }

  /// Enter / F3 go to the next match, Shift+Enter / Shift+F3 to the previous
  /// one, wrapping around the end of the page.
  void _findStep({required bool back}) {
    if (_total == 0) return;
    _update(() {
      _match = ((_match < 0 ? 0 : _match) + (back ? -1 : 1)) % _total;
      if (_match < 0) _match += _total;
    });
    _hitsChanged.value++;
    unawaited(_reveal());
  }

  /// Brings the current match into view: its piece is built, and the page moves
  /// only when the match is not fully in sight (the search bar covers the top
  /// of the view), so that the match is a third from the top; a wide table
  /// scrolls sideways to it.
  ///
  /// Both move smoothly ([DsDuration.scroll], [DsMotion.standard]; immediately
  /// when the system asks for no animations). A motion never holds back the
  /// next key: F3 pressed during it turns the page to the next match from where
  /// it is, and whether that match is in sight is judged by where the page is
  /// going, not where it is passing.
  Future<void> _reveal() async {
    final place = _placeOf(_match);
    if (place == null) return;
    final (piece, at) = place;
    final pieces = widget.pieces;
    final ctx = pieces.contextOf(piece) ?? await pieces.bring(piece);
    if (!mounted || ctx == null || !ctx.mounted) return;
    _hits[piece] = _hitsIn(ctx, _pattern, _pageViewport);
    _hitsChanged.value++;
    final hits = _hits[piece]!;
    if (hits.isEmpty) return;
    final hit = hits[at.clamp(0, hits.length - 1)];
    final p = hit.paragraph;
    if (!p.attached) return;
    final rect = hit.rect;
    final duration = DsMotion.of(context, DsDuration.scroll);
    final viewport = _pageViewportOver(p);
    final position = _position;
    if (viewport != null && position != null) {
      // The offsets at which the match touches the top (bottom) of the view.
      final top = viewport.getOffsetToReveal(p, 0, rect: rect).offset;
      final bottom = viewport.getOffsetToReveal(p, 1, rect: rect).offset;
      final going = position.isScrollingNotifier.value ? _scrollingTo : null;
      final from = going ?? position.pixels;
      final seen =
          from <= top - helpFindClearance && from >= bottom + DsSpace.md;
      if (!seen) {
        final to = viewport
            .getOffsetToReveal(p, 1 / 3, rect: rect)
            .offset
            .clamp(position.minScrollExtent, position.maxScrollExtent);
        _glide(position, to, duration);
      }
    }
    // Scrolls a wide table sideways: only its own view, not the page.
    final table = hit.table;
    final clip = hit.clip;
    if (table != null && clip is RenderAbstractViewport) {
      RenderViewportBase.showInViewport(
        descendant: p,
        rect: rect.inflate(DsSpace.xl),
        viewport: clip as RenderAbstractViewport,
        offset: table,
        duration: duration,
        curve: DsMotion.standard,
      );
    }
    _byHand();
    _hitsSoon();
  }

  /// Moves the page to [to] smoothly over [duration] ([Duration.zero]:
  /// immediately).
  void _glide(ScrollPosition position, double to, Duration duration) {
    if (duration == Duration.zero) {
      position.jumpTo(to);
      return;
    }
    final run = ++_glides;
    _scrollingTo = to;
    unawaited(
      position
          .animateTo(to, duration: duration, curve: DsMotion.standard)
          .whenComplete(() {
            if (run == _glides) _scrollingTo = null;
          }),
    );
  }

  /// Finds the matches drawn near the view after the frame.
  void _hitsSoon() {
    if (_hitsQueued) return;
    _hitsQueued = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _hitsQueued = false;
      if (mounted) _collectHits();
    });
  }

  /// Collects the matches of the built pieces near the view; a range already
  /// collected is not walked again on every frame of a scroll.
  void _collectHits() {
    if (!_findOpen || _total == 0) return;
    final pieces = widget.pieces;
    final from = math.max(0, pieces.firstInView() - 1);
    final to = math.min(pieces.length - 1, pieces.lastInView() + 1);
    if (_hitsRange == (from, to)) return;
    _hitsRange = (from, to);
    final pattern = _pattern;
    final page = _pageViewport;
    final current = _placeOf(_match)?.$1;
    _hits.removeWhere((i, _) => (i < from || i > to) && i != current);
    for (var i = from; i <= to; i++) {
      if (i >= _counts.length || _counts[i] == 0) {
        _hits.remove(i);
        continue;
      }
      final ctx = pieces.contextOf(i);
      if (ctx != null && ctx.mounted) _hits[i] = _hitsIn(ctx, pattern, page);
    }
    _hitsChanged.value++;
  }

  /// The match the reader marks as current; `null` if none is drawn.
  _Hit? get _currentHit {
    final place = _placeOf(_match);
    if (place == null) return null;
    final hits = _hits[place.$1];
    if (hits == null || hits.isEmpty) return null;
    return hits[place.$2.clamp(0, hits.length - 1)];
  }

  /// The text of the current match and the number of matches on the page, for
  /// the harnesses; `null` if the search is closed.
  ({String? current, int at, int total})? get found => !_findOpen
      ? null
      : (
          current: switch (_currentHit) {
            null => null,
            final h => h.paragraph.text.toPlainText().substring(h.start, h.end),
          },
          at: _match + 1,
          total: _total,
        );

  /// The number of matches currently drawn highlighted.
  int get litMatches => _hits.values.fold(0, (a, h) => a + h.length);

  /// Whether the current match is fully in view, below the search bar.
  bool get currentInView {
    final h = _currentHit;
    final view = _view;
    if (h == null || view == null || !h.paragraph.attached) return false;
    final r = h.paragraph.localToGlobal(h.rect.topLeft) & h.rect.size;
    return r.top >= view.top && r.bottom <= view.bottom;
  }
}
