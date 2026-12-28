part of 'help_reader.dart';

/// The keyboard of the page: the scroll, the ring from one link to the next, the
/// wide tables, the copying.
extension _HelpReaderKeys on HelpReaderState {
  ScrollPosition? get _position =>
      widget.controller.hasClients ? widget.controller.position : null;

  void _by(double delta) {
    final p = _position;
    if (p == null) return;
    p.jumpTo((p.pixels + delta).clamp(p.minScrollExtent, p.maxScrollExtent));
    _byHand();
    _forgetIfAway();
  }

  void _screen(int sign) {
    final p = _position;
    if (p == null) return;
    _by(
      sign * math.max(HelpReader.line, p.viewportDimension - HelpReader.line),
    );
  }

  void _edge(bool end) {
    final p = _position;
    if (p == null) return;
    p.jumpTo(end ? p.maxScrollExtent : p.minScrollExtent);
    // A lazy list knows its end only when the last items are built, so the
    // extent grows after the jump; the jump is repeated until the extent stops
    // changing.
    if (end) unawaited(_toEnd(p.maxScrollExtent, 8));
    _byHand();
    _forgetIfAway();
  }

  Future<void> _toEnd(double was, int left) async {
    await WidgetsBinding.instance.endOfFrame;
    final p = _position;
    if (p == null || left == 0) return;
    if (p.maxScrollExtent == was && p.pixels == was) return;
    p.jumpTo(p.maxScrollExtent);
    await _toEnd(p.maxScrollExtent, left - 1);
  }

  /// Whether a target lies after the current one (before it with [back]): if
  /// so, the key is the reader's, otherwise the keyboard moves on.
  ///
  /// Without a current place, Tab starts at the first target in view and
  /// Shift+Tab at the last one in view (or the last one above it: after End,
  /// where the end of a page has no link, the last link of the page).
  bool _hasMore({required bool back}) {
    final pieces = widget.pieces;
    if (_piece == null) {
      if (back) {
        for (var i = pieces.lastInView(); i >= 0; i--) {
          if (pieces.mayHaveTargets(i)) return true;
        }
      } else {
        for (var i = pieces.firstInView(); i < pieces.length; i++) {
          if (pieces.mayHaveTargets(i)) return true;
        }
      }
      return false;
    }
    final from = _piece!;
    final ctx = pieces.contextOf(from);
    if (ctx != null) {
      final n = _targetsOf(from, ctx).length;
      if (back ? _ordinal > 0 : _ordinal + 1 < n) return true;
    }
    if (back) {
      for (var i = from - 1; i >= 0; i--) {
        if (pieces.mayHaveTargets(i)) return true;
      }
    } else {
      for (var i = from + 1; i < pieces.length; i++) {
        if (pieces.mayHaveTargets(i)) return true;
      }
    }
    return false;
  }

  Future<void> _step({required bool back}) async {
    final pieces = widget.pieces;
    final fresh = _piece == null;
    var i = _piece ?? (back ? pieces.lastInView() : pieces.firstInView());
    var k = fresh ? (back ? 1 << 30 : -1) : _ordinal;
    final view = fresh ? _view : null;
    while (i >= 0 && i < pieces.length) {
      if (pieces.mayHaveTargets(i)) {
        final ctx = pieces.contextOf(i) ?? await pieces.bring(i);
        if (!mounted) return;
        if (ctx != null && ctx.mounted) {
          final targets = _targetsOf(i, ctx);
          var next = back ? math.min(k, targets.length) - 1 : k + 1;
          // Starts from the view: a target of the first (last) piece that lies
          // above (below) the view is not the first (last) one in view.
          if (view != null) {
            while (next >= 0 && next < targets.length) {
              final r = _onScreen(targets[next]);
              final outside =
                  r != null &&
                  (back ? r.top >= view.bottom : r.bottom <= view.top);
              if (!outside) break;
              next += back ? -1 : 1;
            }
          }
          if (next >= 0 && next < targets.length) {
            _piece = i;
            _ordinal = next;
            _show(targets[next]);
            return;
          }
        }
      }
      i += back ? -1 : 1;
      k = back ? 1 << 30 : -1;
    }
    // There is nothing more, so the keyboard moves on, as Tab would.
    reset();
    if (back) {
      widget.focusNode.previousFocus();
    } else {
      widget.focusNode.nextFocus();
    }
  }

  /// Puts the frame on [t]; the page scrolls only when [t] is not fully in
  /// view, and does so immediately (animating every press would cost frames of
  /// work).
  void _show(_Target t) {
    _ring.value = t;
    final view = _view;
    final r = _onScreen(t);
    if (view != null &&
        r != null &&
        r.top >= view.top + 8 &&
        r.bottom <= view.bottom - 8) {
      return;
    }
    // The target is out of view, so the page moves by a large step, leaving the
    // target a quarter from the edge it came in at. The next Tabs then stay in
    // view instead of scrolling a row at each press through a table of links
    // (each scroll is a frame of layout).
    final viewport = _pageViewportOver(t.box);
    final p = _position;
    if (viewport != null && p != null && r != null && view != null) {
      final down = r.top >= view.top;
      final to = viewport
          .getOffsetToReveal(t.box, down ? 0.25 : 0.75, rect: t.rect)
          .offset;
      p.jumpTo(to.clamp(p.minScrollExtent, p.maxScrollExtent));
      return;
    }
    t.box.showOnScreen(rect: t.rect.inflate(24));
  }

  /// The viewport of the page's scroll view (the lazy list of a book page, the
  /// scroll view of a «Можливості програми» page). It is found from the
  /// position of [HelpReader.controller], so that a table that scrolls sideways
  /// (its own `SingleChildScrollView`) is never mistaken for it; `null` if the
  /// page is not laid out.
  RenderAbstractViewport? get _pageViewport {
    final root = _position?.context.notificationContext?.findRenderObject();
    if (root == null) return null;
    RenderAbstractViewport? found;
    void visit(RenderObject o) {
      if (found != null) return;
      if (o is RenderAbstractViewport) {
        found = o;
        return;
      }
      o.visitChildren(visit);
    }

    visit(root);
    return found;
  }

  /// The page's viewport if [box] lies in it; `null` otherwise.
  RenderAbstractViewport? _pageViewportOver(RenderObject box) {
    final page = _pageViewport;
    if (page == null) return null;
    RenderObject? at = box;
    while (at != null) {
      final v = RenderAbstractViewport.maybeOf(at);
      if (v == null) return null;
      if (identical(v, page)) return v;
      at = (v as RenderObject).parent;
    }
    return null;
  }

  /// After a key scrolls the page, forgets a place that went out of view, so
  /// the next Tab starts in view and does not take the page back to where the
  /// reader left (PgDn, PgUp, End …).
  void _forgetIfAway() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || _piece == null) return;
      final t = _current;
      final view = _view;
      // Its piece is no longer even built: it is far out of view.
      if (t == null) return reset();
      if (view == null) return;
      final r = _onScreen(t);
      if (r == null || r.bottom <= view.top || r.top >= view.bottom) reset();
    });
  }

  _Target? get _current {
    final piece = _piece;
    if (piece == null) return null;
    final ctx = widget.pieces.contextOf(piece);
    if (ctx == null) return null;
    final targets = _targetsOf(piece, ctx);
    return _ordinal >= 0 && _ordinal < targets.length
        ? targets[_ordinal]
        : null;
  }

  // ---- tables sideways ---------------------------------------------------

  bool _sideways(int sign) {
    final own = context.findRenderObject();
    if (own is! RenderBox || !own.hasSize) return false;
    final view = own.localToGlobal(Offset.zero) & own.size;
    final ringBox = _ring.value?.box;
    ScrollableState? best;
    var bestTop = double.infinity;
    void visit(Element e) {
      if (e is StatefulElement && e.state is ScrollableState) {
        final s = e.state as ScrollableState;
        if (s.position.axis == Axis.horizontal &&
            s.position.maxScrollExtent > 0) {
          final box = e.findRenderObject();
          if (box is RenderBox && box.hasSize) {
            final r = box.localToGlobal(Offset.zero) & box.size;
            if (r.overlaps(view)) {
              // The table that holds the keyboard frame wins.
              final holds =
                  ringBox != null &&
                  r.contains(ringBox.localToGlobal(Offset.zero));
              final top = holds ? -1.0 : math.max(r.top, view.top);
              if (top < bestTop) {
                bestTop = top;
                best = s;
              }
            }
          }
        }
      }
      e.visitChildren(visit);
    }

    context.visitChildElements(visit);
    final s = best;
    if (s == null) return false;
    final p = s.position;
    p.jumpTo(
      (p.pixels + sign * HelpReader.sideways).clamp(
        p.minScrollExtent,
        p.maxScrollExtent,
      ),
    );
    return true;
  }

  // ---- copying -----------------------------------------------------------

  Future<void> _copy(({String text, String what})? what) async {
    if (what == null || what.text.isEmpty) return;
    await Clipboard.setData(ClipboardData(text: what.text));
    if (mounted) {
      // The new message replaces the previous one; otherwise it would be queued
      // after it.
      showSnack(context, 'Скопійовано ${what.what}', replace: true);
    }
  }

  // ---- keys --------------------------------------------------------------

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    // The search field keeps its own keys (a space, the arrows): the bar
    // handles its Enter, F3 and Esc itself.
    if (_findFocus.hasFocus) return KeyEventResult.ignored;
    final k = HardwareKeyboard.instance;
    final ctrl = k.isControlPressed || k.isMetaPressed;
    final shift = k.isShiftPressed;
    final alt = k.isAltPressed;
    final key = event.logicalKey;
    if (alt) return KeyEventResult.ignored;
    KeyEventResult done(void Function() f) {
      f();
      return KeyEventResult.handled;
    }

    // The search on the page, while it is open: F3 / Shift+F3 walk its
    // matches from the text too, Esc closes it (before «Назад»).
    if (_findOpen && !ctrl) {
      if (key == LogicalKeyboardKey.f3) {
        return done(() => _findStep(back: shift));
      }
      if (key == LogicalKeyboardKey.escape && event is KeyDownEvent) {
        return done(closeFind);
      }
    }

    if (ctrl) {
      if (key == LogicalKeyboardKey.keyA && !shift) {
        _all = true;
        // On to the selection of the text: what is shown is selected.
        return KeyEventResult.ignored;
      }
      if (key == LogicalKeyboardKey.keyC && shift) {
        final piece = _current == null ? null : _piece;
        return done(() => unawaited(_copy(widget.copySection?.call(piece))));
      }
      if (key == LogicalKeyboardKey.keyC && _all) {
        return done(() => unawaited(_copy(widget.copyAll())));
      }
      if (key == LogicalKeyboardKey.home) return done(() => _edge(false));
      if (key == LogicalKeyboardKey.end) return done(() => _edge(true));
      return KeyEventResult.ignored;
    }
    if (key == LogicalKeyboardKey.tab) {
      if (!_hasMore(back: shift)) {
        reset();
        return KeyEventResult.ignored;
      }
      return done(() => unawaited(_step(back: shift)));
    }
    if (shift) {
      if (key == LogicalKeyboardKey.space) return done(() => _screen(-1));
      return KeyEventResult.ignored;
    }
    if (key == LogicalKeyboardKey.enter ||
        key == LogicalKeyboardKey.numpadEnter) {
      final t = _current;
      if (t == null) return KeyEventResult.ignored;
      return done(t.activate);
    }
    if (key == LogicalKeyboardKey.arrowUp) {
      return done(() => _by(-HelpReader.line));
    }
    if (key == LogicalKeyboardKey.arrowDown) {
      return done(() => _by(HelpReader.line));
    }
    if (key == LogicalKeyboardKey.arrowLeft) {
      return _sideways(-1) ? KeyEventResult.handled : KeyEventResult.ignored;
    }
    if (key == LogicalKeyboardKey.arrowRight) {
      return _sideways(1) ? KeyEventResult.handled : KeyEventResult.ignored;
    }
    if (key == LogicalKeyboardKey.pageUp) return done(() => _screen(-1));
    if (key == LogicalKeyboardKey.pageDown || key == LogicalKeyboardKey.space) {
      return done(() => _screen(1));
    }
    if (key == LogicalKeyboardKey.home) return done(() => _edge(false));
    if (key == LogicalKeyboardKey.end) return done(() => _edge(true));
    return KeyEventResult.ignored;
  }
}
