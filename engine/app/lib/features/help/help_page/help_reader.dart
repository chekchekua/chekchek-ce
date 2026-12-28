import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../../core/ui/ds/ds.dart';
import '../../../core/ui/typed_ahead.dart';
import '../help_find.dart';
import '../help_models.dart';
import 'help_find_bar/help_find_bar.dart';
import '../../../core/ui/actions/app_commands.dart';

part 'help_reader_find.dart';
part 'help_reader_keys.dart';
part 'help_reader_targets.dart';

/// Ctrl+Shift+C copies the rule (the section) the reader is at, like «Копіювати
/// виклик» in «Опис API».
const helpCopySectionKey = PrimaryActivator(
  LogicalKeyboardKey.keyC,
  shift: true,
);

/// The first of [keys] (pieces in order) whose bottom is below the top of
/// [position]'s view; 0 if none is built.
int firstInViewOf(Map<int, GlobalKey> keys, ScrollPosition? position) {
  if (position == null) return 0;
  int? best;
  for (final MapEntry(key: i, value: key) in keys.entries) {
    final box = key.currentContext?.findRenderObject();
    if (box is! RenderBox || !box.hasSize || !box.attached) continue;
    final viewport = RenderAbstractViewport.maybeOf(box);
    if (viewport == null) continue;
    final top = viewport.getOffsetToReveal(box, 0).offset;
    if (top + box.size.height > position.pixels + 1 &&
        (best == null || i < best)) {
      best = i;
    }
  }
  return best ?? 0;
}

/// The last of [keys] whose top is above the bottom of [position]'s view; 0 if
/// none is built.
int lastInViewOf(Map<int, GlobalKey> keys, ScrollPosition? position) {
  if (position == null) return 0;
  int? best;
  for (final MapEntry(key: i, value: key) in keys.entries) {
    final box = key.currentContext?.findRenderObject();
    if (box is! RenderBox || !box.hasSize || !box.attached) continue;
    final viewport = RenderAbstractViewport.maybeOf(box);
    if (viewport == null) continue;
    final top = viewport.getOffsetToReveal(box, 0).offset;
    if (top < position.pixels + position.viewportDimension - 1 &&
        (best == null || i > best)) {
      best = i;
    }
  }
  return best ?? 0;
}

/// Whether a piece of Markdown has a link (a `[…](…)` or an address).
bool markdownHasLink(String markdown) =>
    markdown.contains('](') ||
    markdown.contains('http://') ||
    markdown.contains('https://') ||
    markdown.contains('www.');

/// The pieces of a page that the reader walks: the blocks of a «Можливості
/// програми» page (all built), or the items of the lazy list of a book page
/// (built only near the view).
abstract interface class ReaderPieces {
  int get length;

  /// Whether piece [i] may have a link or a button, checked without building
  /// it.
  bool mayHaveTargets(int i);

  /// The built piece [i]; `null` if it is not built.
  BuildContext? contextOf(int i);

  /// Brings piece [i] into view (building it); `null` if that was not possible.
  Future<BuildContext?> bring(int i);

  /// The first piece in the view.
  int firstInView();

  /// The last piece in the view.
  int lastInView();

  /// The heading that piece [i] starts with; `null` if it starts with text.
  HelpHeading? headingOf(int i);

  /// The text of piece [i] as it reads (its heading, then its text without
  /// Markdown marks). The page search counts its matches here, so the piece
  /// need not be built.
  String textOf(int i);
}

/// The help page's handle on the reader of its open page ([HelpReader.handle]):
/// the section the reader is in (for the contents) and the reader's search on
/// the page (Ctrl+F).
///
/// One handle lives as long as the help page; the reader of each page it shows
/// attaches to it.
class HelpReaderHandle {
  HelpReaderHandle();

  HelpReaderState? _reader;

  /// The anchor of the `##` / `###` heading of the section the reader is in:
  /// the last one that reached the top of the view, or the one chosen in the
  /// contents ([show]); `null` before the first one.
  ValueListenable<String?> get section => _section;
  final _section = ValueNotifier<String?>(null);

  /// The heading chosen in the contents or by a link, kept until the reader is
  /// scrolled by hand ([HelpReaderState]).
  String? _chosen;

  /// What was searched on the page last: the search of the next page opens
  /// with it.
  String _lastQuery = '';

  /// Whether a page with a reader is shown.
  bool get attached => _reader != null;

  /// Whether the search on the page is open.
  bool get findOpen => _reader?._findOpen ?? false;

  /// Opens the search on the page (again: the text in it is selected).
  void openFind() => _reader?.openFind();

  /// Heading [anchor] was chosen (a click in the contents, a link on the page):
  /// its section becomes current immediately, even when the end of the page
  /// does not let it reach the top, and stays current until the page is
  /// scrolled by hand.
  void show(String anchor) {
    _chosen = anchor;
    _reader?._sectionSoon();
  }

  /// The program moved the page to another place (its top): the section is
  /// again the one at the top of the view.
  void forget() {
    _chosen = null;
    _reader?._sectionSoon();
  }

  void dispose() => _section.dispose();
}

/// A button among the text the keyboard of the reader stops at, like a
/// link («Копіювати правило» at a heading of the book).
class ReaderAction extends StatelessWidget {
  const ReaderAction({
    super.key,
    required this.onActivate,
    required this.child,
  });

  final VoidCallback onActivate;
  final Widget child;

  @override
  Widget build(BuildContext context) => child;
}

/// The text of a page with a reader's keys:
///
/// * ↑ ↓ move by a line, PgUp PgDn (Space, Shift+Space) by a screen, Home End
///   (Ctrl+Home, Ctrl+End) to the start and the end;
/// * Tab / Shift+Tab go to the next / previous link or button of the text in
///   reading order, from the first one in view, with a frame around it; Enter
///   opens it. Past the last (before the first), the keyboard moves on to the
///   rest of the window;
/// * ← → scroll a wide table in view sideways;
/// * Ctrl+A, then Ctrl+C copy the whole page as plain text ([copyAll]: every
///   part, not only what is built; paragraphs apart, a table row per line, its
///   cells separated by a tab); Ctrl+Shift+C copies the rule (section) the
///   reader is at ([copySection]). A selection made with the mouse is copied by
///   Ctrl+C as is ([SelectionArea]);
/// * Ctrl+F (the help page requests it through [handle]) searches the page
///   ([HelpFindBar]): every match is highlighted, the current one stronger and
///   in view, «3 з 12»; F3 / Shift+F3 go to the next / previous match here too,
///   and Esc closes the search.
///
/// The reader also tells [handle] the section it is in: the last `##` / `###`
/// heading that reached the top of the view.
class HelpReader extends StatefulWidget {
  const HelpReader({
    super.key,
    required this.controller,
    required this.focusNode,
    required this.pieces,
    required this.copyAll,
    required this.child,
    this.copySection,
    this.handle,
  });

  /// The section and the search for the help page; `null` if there is none.
  final HelpReaderHandle? handle;

  final ScrollController controller;
  final FocusNode focusNode;
  final ReaderPieces pieces;

  /// The whole page as plain text and what to say about it.
  final ({String text, String what}) Function() copyAll;

  /// The section the reader is at: that of the piece holding the Tab frame (its
  /// index), otherwise that of the first piece in view (`null`); a `null`
  /// result means the page has none.
  final ({String text, String what})? Function(int? piece)? copySection;
  final Widget child;

  /// One step of ↑ ↓.
  static const double line = 48;

  /// One step of ← → in a table.
  static const double sideways = 120;

  @override
  State<HelpReader> createState() => HelpReaderState();
}

class HelpReaderState extends State<HelpReader> {
  final _paintKey = GlobalKey();
  final _ring = ValueNotifier<_Target?>(null);

  /// The piece, and the position in it, of the target the keyboard is on.
  int? _piece;
  int _ordinal = -1;

  /// Ctrl+A was pressed: Ctrl+C copies the whole page.
  bool _all = false;

  // ---- the search on the page: its state ---------------------------------

  bool _findOpen = false;
  late final _findText = TextEditingController(
    text: widget.handle?._lastQuery ?? '',
  );
  final _findFocus = FocusNode(debugLabel: 'help.find');

  /// The query as typed, made once ([FindPattern]).
  var _pattern = FindPattern('');

  /// The text of each piece folded for the search ([foldForFind]) and the
  /// text it was folded from: a letter typed folds no piece again.
  final _folds = <int, (String, String)>{};

  /// The matches of each piece, counted in its text ([ReaderPieces.textOf]).
  var _counts = const <int>[];
  int _total = 0;

  /// The current match among all of them (from 0); -1 if there is none.
  int _match = -1;

  /// The matches drawn: of the built pieces near the view, by piece.
  final _hits = <int, List<_Hit>>{};

  /// The pieces whose matches [_hits] holds.
  (int, int)? _hitsRange;

  /// Repaints the match highlights.
  final _hitsChanged = ValueNotifier<int>(0);

  /// The targets of each piece, found once while the piece stays built the same
  /// way: Tab does not walk the piece's tree again, so the cost of a key press
  /// does not grow with the page.
  final _cache = <int, (BuildContext, List<_Target>)>{};

  @override
  void initState() {
    super.initState();
    _attach(widget.handle);
    widget.controller.addListener(_onScroll);
    _sectionSoon();
  }

  void _attach(HelpReaderHandle? handle) {
    if (handle == null) return;
    handle._reader = this;
    handle._chosen = null;
  }

  void _detach(HelpReaderHandle? handle) {
    if (handle != null && handle._reader == this) handle._reader = null;
  }

  @override
  void didUpdateWidget(HelpReader oldWidget) {
    super.didUpdateWidget(oldWidget);
    // The text may have changed (a part came, the list of the book came).
    _cache.clear();
    if (oldWidget.handle != widget.handle) {
      _detach(oldWidget.handle);
      _attach(widget.handle);
    }
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.removeListener(_onScroll);
      widget.controller.addListener(_onScroll);
    }
    // A part of a book page has arrived, so its matches count too.
    if (_findOpen && _findText.text.trim().isNotEmpty) {
      _count(keepCurrent: true);
      _hitsRange = null;
      _hitsSoon();
    }
    _sectionSoon();
  }

  @override
  void dispose() {
    widget.controller.removeListener(_onScroll);
    _detach(widget.handle);
    _ring.dispose();
    _findText.dispose();
    _findFocus.dispose();
    _hitsChanged.dispose();
    super.dispose();
  }

  void _onScroll() {
    _sectionSoon();
    if (_findOpen && _total > 0) _hitsSoon();
  }

  // ---- the section the reader is in ----------------------

  bool _sectionQueued = false;

  /// Works out the section after the frame: the pieces are laid out then.
  void _sectionSoon() {
    if (_sectionQueued || widget.handle == null) return;
    _sectionQueued = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _sectionQueued = false;
      if (mounted) _updateSection();
    });
    // Requests a frame, because a choice in the contents comes without one.
    WidgetsBinding.instance.ensureVisualUpdate();
  }

  void _updateSection() {
    final handle = widget.handle;
    if (handle == null || handle._reader != this) return;
    final chosen = handle._chosen;
    final resolved = chosen == null ? null : _sectionOfAnchor(chosen);
    if (chosen != null && resolved == null) handle._chosen = null;
    handle._section.value = resolved ?? _sectionAtTop();
  }

  /// The anchor of the section heading (`##` / `###`) of piece [i].
  String? _sectionAnchorOf(int i) {
    final h = widget.pieces.headingOf(i);
    return h != null && h.level >= 2 && h.level <= 3 ? h.anchor : null;
  }

  /// The section that [anchor] is in: its own heading, or for a deeper heading
  /// the section above it; `null` if there is no such heading on the page.
  String? _sectionOfAnchor(String anchor) {
    final pieces = widget.pieces;
    for (var i = 0; i < pieces.length; i++) {
      if (pieces.headingOf(i)?.anchor != anchor) continue;
      for (var j = i; j >= 0; j--) {
        final s = _sectionAnchorOf(j);
        if (s != null) return s;
      }
      return null;
    }
    return null;
  }

  /// The last section heading that reached the top of the view (one a line
  /// below the top counts too, because the heading that a link or the contents
  /// put at the top is a few pixels under it); `null` if the view is above the
  /// first one.
  String? _sectionAtTop() {
    final p = _position;
    final pieces = widget.pieces;
    if (p == null || pieces.length == 0) return null;
    final first = pieces.firstInView();
    final top = p.pixels + HelpReader.line;
    String? found;
    for (var i = first; i < pieces.length; i++) {
      final box = pieces.contextOf(i)?.findRenderObject();
      if (box is! RenderBox || !box.attached || !box.hasSize) break;
      final viewport = RenderAbstractViewport.maybeOf(box);
      if (viewport == null) break;
      if (viewport.getOffsetToReveal(box, 0).offset > top) break;
      found = _sectionAnchorOf(i) ?? found;
    }
    if (found != null) return found;
    for (var i = math.min(first, pieces.length) - 1; i >= 0; i--) {
      final s = _sectionAnchorOf(i);
      if (s != null) return s;
    }
    return null;
  }

  /// The page was scrolled by hand (a key of the reader, the wheel, a finger,
  /// the scroll bar): the chosen section gives way to the one at the top.
  void _byHand() {
    final handle = widget.handle;
    if (handle == null || handle._chosen == null) return;
    handle._chosen = null;
    _sectionSoon();
  }

  // ---- the search on the page --------------------------------

  /// Where the page is currently gliding to ([_glide]); `null` if it is still.
  double? _scrollingTo;
  int _glides = 0;

  bool _hitsQueued = false;

  List<_Target> _targetsOf(int i, BuildContext ctx) {
    final kept = _cache[i];
    if (kept != null &&
        identical(kept.$1, ctx) &&
        kept.$2.every((t) => t.box.attached)) {
      return kept.$2;
    }
    final found = _targetsIn(ctx);
    _cache[i] = (ctx, found);
    return found;
  }

  /// The reader on the screen.
  Rect? get _view {
    final own = context.findRenderObject();
    if (own is! RenderBox || !own.hasSize || !own.attached) return null;
    return own.localToGlobal(Offset.zero) & own.size;
  }

  /// [t] on the screen.
  Rect? _onScreen(_Target t) {
    if (!t.box.attached) return null;
    final r = t.rect;
    return t.box.localToGlobal(r.topLeft) & r.size;
  }

  /// What the keyboard is on: the text of the link or the key of the button
  /// (`book-copy-<anchor>`); `null` if nothing.
  String? get standsOn {
    final t = _current;
    return switch (t) {
      null => null,
      final _LinkTarget l => l.paragraph.text.toPlainText().substring(
        l.start,
        l.end,
      ),
      final _ActionTarget a => _keyOfBox(a.box),
    };
  }

  /// The frame's rectangles (in the target's box), one per line.
  List<Rect> get frames => _current?.frames ?? const [];

  String? _keyOfBox(RenderBox box) {
    String? found;
    void visit(Element e) {
      if (found != null) return;
      if (e.widget is ReaderAction && e.findRenderObject() == box) {
        final k = e.widget.key;
        found = k is ValueKey<String> ? k.value : '$k';
        return;
      }
      e.visitChildren(visit);
    }

    context.visitChildElements(visit);
    return found;
  }

  /// Forgets the target (the page changed, a click).
  void reset() {
    _piece = null;
    _ordinal = -1;
    _ring.value = null;
  }

  // ---- links and buttons -------------------------------------------------

  bool _onPageScrolled(ScrollNotification n) {
    // The page itself, not a table moved sideways.
    if (n is UserScrollNotification &&
        n.depth == 0 &&
        n.direction != ScrollDirection.idle) {
      _byHand();
    }
    // When a table moves sideways (← →, the wheel, the search),
    // its match highlights move with it.
    if (n is ScrollUpdateNotification &&
        n.depth > 0 &&
        _findOpen &&
        _hits.isNotEmpty) {
      _hitsChanged.value++;
    }
    return false;
  }

  /// Rebuilds after [change]; the parts of the state call it ([setState] is for
  /// the class itself).
  void _update(VoidCallback change) => setState(change);

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final color = scheme.primary;
    final phone = DsBreakpoint.isPhone(MediaQuery.sizeOf(context).width);
    final query = _findText.text.trim();
    return Focus(
      canRequestFocus: false,
      skipTraversal: true,
      includeSemantics: false,
      onKeyEvent: _onKey,
      child: Listener(
        behavior: HitTestBehavior.translucent,
        onPointerDown: (_) {
          _all = false;
          reset();
        },
        child: Stack(
          children: [
            // The text and the frame paint apart: moving the frame does not
            // paint the page again.
            RepaintBoundary(
              child: NotificationListener<ScrollNotification>(
                onNotification: _onPageScrolled,
                child: SelectionArea(
                  focusNode: widget.focusNode,
                  child: widget.child,
                ),
              ),
            ),
            Positioned.fill(
              child: IgnorePointer(
                child: CustomPaint(
                  key: _findPaintKey,
                  painter: _FindPainter(
                    reader: this,
                    paintKey: _findPaintKey,
                    scheme: scheme,
                    repaint: Listenable.merge([
                      _hitsChanged,
                      widget.controller,
                    ]),
                  ),
                ),
              ),
            ),
            Positioned.fill(
              child: IgnorePointer(
                child: CustomPaint(
                  key: _paintKey,
                  painter: _RingPainter(
                    ring: _ring,
                    paintKey: _paintKey,
                    color: color,
                    focus: widget.focusNode,
                    repaint: Listenable.merge([
                      _ring,
                      widget.controller,
                      widget.focusNode,
                    ]),
                  ),
                ),
              ),
            ),
            if (_findOpen)
              Positioned(
                top: DsSpace.sm,
                right: phone ? DsPage.gutter : DsSpace.xl,
                left: phone ? DsPage.gutter : null,
                child: HelpFindBar(
                  controller: _findText,
                  focusNode: _findFocus,
                  found: query.isEmpty ? null : (at: _match + 1, total: _total),
                  onChanged: _onFindChanged,
                  onNext: () => _findStep(back: false),
                  onPrevious: () => _findStep(back: true),
                  onClose: closeFind,
                ),
              ),
          ],
        ),
      ),
    );
  }

  final _findPaintKey = GlobalKey();
}

/// How far below the top of the view a match must be to be seen, because the
/// search bar lies over the top of the text.
const double helpFindClearance = 56;
