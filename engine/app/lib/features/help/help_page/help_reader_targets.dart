part of 'help_reader.dart';

/// A place in the text that the keyboard is on.
sealed class _Target {
  const _Target();

  /// Its rectangle in its own box.
  Rect get rect;

  /// The rectangles the frame goes around: a link that wraps onto the next line
  /// has one per line, so the text before it is not framed.
  List<Rect> get frames => [rect];
  RenderBox get box;
  void activate();
}

final class _LinkTarget extends _Target {
  _LinkTarget(this.paragraph, this.start, this.end, this.onTap);

  final RenderParagraph paragraph;
  final int start;
  final int end;
  final VoidCallback onTap;

  @override
  RenderBox get box => paragraph;

  @override
  Rect get rect {
    final lines = frames;
    if (lines.isEmpty) return Rect.zero;
    return lines.reduce((a, b) => a.expandToInclude(b));
  }

  /// The boxes of the link's text, merged into one rectangle per line.
  @override
  List<Rect> get frames {
    final boxes = paragraph.getBoxesForSelection(
      TextSelection(baseOffset: start, extentOffset: end),
    );
    final lines = <Rect>[];
    for (final b in boxes.map((b) => b.toRect())) {
      final same = lines.indexWhere(
        (l) => (l.top - b.top).abs() < 1 && (l.bottom - b.bottom).abs() < 1,
      );
      if (same < 0) {
        lines.add(b);
      } else {
        lines[same] = lines[same].expandToInclude(b);
      }
    }
    return lines;
  }

  @override
  void activate() => onTap();
}

final class _ActionTarget extends _Target {
  _ActionTarget(this.box, this.onActivate);

  @override
  final RenderBox box;
  final VoidCallback onActivate;

  @override
  Rect get rect => Offset.zero & box.size;

  @override
  void activate() => onActivate();
}

/// The links of the RichTexts and the [ReaderAction]s under [context], in
/// the order of reading (the order of the tree).
List<_Target> _targetsIn(BuildContext context) {
  final out = <_Target>[];
  void visit(Element e) {
    final w = e.widget;
    if (w is ReaderAction) {
      final box = e.findRenderObject();
      if (box is RenderBox && box.hasSize) {
        out.add(_ActionTarget(box, w.onActivate));
      }
      return;
    }
    if (w is RichText) {
      final p = e.renderObject;
      if (p is RenderParagraph) {
        var at = 0;
        _LinkTarget? last;
        w.text.visitChildren((span) {
          final length = switch (span) {
            final TextSpan t => t.text?.length ?? 0,
            _ => 1,
          };
          final tap =
              span is TextSpan && span.recognizer is TapGestureRecognizer
              ? (span.recognizer! as TapGestureRecognizer).onTap
              : null;
          if (tap != null && length > 0) {
            // A link split by emphasis is one link.
            if (last != null && last!.end == at && last!.onTap == tap) {
              last = _LinkTarget(p, last!.start, at + length, tap);
              out[out.length - 1] = last!;
            } else {
              last = _LinkTarget(p, at, at + length, tap);
              out.add(last!);
            }
          } else {
            last = null;
          }
          at += length;
          return true;
        });
      }
      return;
    }
    e.visitChildren(visit);
  }

  context.visitChildElements(visit);
  return out;
}

/// A match drawn: its range in the text of [paragraph].
class _Hit {
  _Hit(this.paragraph, this.start, this.end, this.clip, this.table);

  final RenderParagraph paragraph;
  final int start;
  final int end;

  /// The viewport of the sideways-scrolling table around it, so that a match
  /// moved out of the table is not drawn over the page beside it.
  final RenderBox? clip;

  /// That table's horizontal scroll position: the search uses it to move to the
  /// match.
  final ScrollPosition? table;

  /// The boxes of its letters, merged into one rectangle per line.
  List<Rect> get lines {
    final out = <Rect>[];
    for (final b in paragraph.getBoxesForSelection(
      TextSelection(baseOffset: start, extentOffset: end),
    )) {
      final r = b.toRect();
      final same = out.indexWhere((l) => (l.top - r.top).abs() < 1);
      if (same < 0) {
        out.add(r);
      } else {
        out[same] = out[same].expandToInclude(r);
      }
    }
    return out;
  }

  /// Its rectangle in its paragraph.
  Rect get rect {
    final l = lines;
    return l.isEmpty ? Rect.zero : l.reduce((a, b) => a.expandToInclude(b));
  }
}

/// The matches of [pattern] in the text drawn under [context]: every paragraph
/// in reading order, without the buttons of the text ([ReaderAction]). A
/// paragraph in a sideways-scrolling table (a horizontal `Scrollable` inside
/// the viewport of page [page]) carries the table's viewport and position.
List<_Hit> _hitsIn(
  BuildContext context,
  FindPattern pattern,
  RenderAbstractViewport? page,
) {
  final out = <_Hit>[];
  void visit(Element e, ScrollPosition? table) {
    final w = e.widget;
    if (w is ReaderAction) return;
    if (e is StatefulElement && e.state is ScrollableState) {
      final position = (e.state as ScrollableState).position;
      if (position.axis == Axis.horizontal) table = position;
    }
    if (w is RichText) {
      final p = e.renderObject;
      if (p is RenderParagraph && p.attached) {
        final text = p.text.toPlainText(includeSemanticsLabels: false);
        final ranges = pattern.rangesIn(text);
        if (ranges.isNotEmpty) {
          final v = RenderAbstractViewport.maybeOf(p);
          final clip = table != null && v is RenderBox && !identical(v, page)
              ? v as RenderBox
              : null;
          for (final (a, b) in ranges) {
            out.add(_Hit(p, a, b, clip, clip == null ? null : table));
          }
        }
      }
      return;
    }
    e.visitChildren((c) => visit(c, table));
  }

  context.visitChildElements((c) => visit(c, null));
  return out;
}

/// Paints the highlights of the on-page search matches ([DsFind]).
class _FindPainter extends CustomPainter {
  _FindPainter({
    required this.reader,
    required this.paintKey,
    required this.scheme,
    required Listenable repaint,
  }) : super(repaint: repaint);

  final HelpReaderState reader;
  final GlobalKey paintKey;
  final ColorScheme scheme;

  @override
  void paint(Canvas canvas, Size size) {
    final own = paintKey.currentContext?.findRenderObject();
    if (!reader._findOpen || own is! RenderBox || !own.attached) return;
    final current = reader._currentHit;
    final fill = Paint()..color = DsFind.match(scheme);
    final strong = Paint()..color = DsFind.current(scheme);
    final edge = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = DsFind.currentEdge
      ..color = DsFind.currentFrame(scheme);
    final bounds = Offset.zero & size;
    for (final hits in reader._hits.values) {
      for (final h in hits) {
        if (!h.paragraph.attached) continue;
        var visible = bounds;
        final clip = h.clip;
        if (clip != null && clip.attached && clip.hasSize) {
          final topLeft = own.globalToLocal(clip.localToGlobal(Offset.zero));
          visible = visible.intersect(topLeft & clip.size);
        }
        if (visible.isEmpty) continue;
        final isCurrent = identical(h, current);
        for (final r in h.lines) {
          final topLeft = own.globalToLocal(
            h.paragraph.localToGlobal(r.topLeft),
          );
          final box = (topLeft & r.size).inflate(DsFind.pad);
          if (!box.overlaps(visible)) continue;
          canvas
            ..save()
            ..clipRect(visible);
          final rrect = RRect.fromRectAndRadius(
            box,
            const Radius.circular(DsSpace.xxs),
          );
          canvas.drawRRect(rrect, isCurrent ? strong : fill);
          if (isCurrent) canvas.drawRRect(rrect, edge);
          canvas.restore();
        }
      }
    }
  }

  @override
  bool shouldRepaint(_FindPainter old) => true;
}

/// The frame around the link or button that the keyboard is on.
class _RingPainter extends CustomPainter {
  _RingPainter({
    required this.ring,
    required this.paintKey,
    required this.color,
    required this.focus,
    required Listenable repaint,
  }) : super(repaint: repaint);

  /// The frame is drawn while the text has the keyboard. The place is kept when
  /// the keyboard goes elsewhere (a link followed and «Назад»).
  final FocusNode focus;
  final ValueNotifier<_Target?> ring;
  final GlobalKey paintKey;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final t = ring.value;
    final own = paintKey.currentContext?.findRenderObject();
    if (t == null ||
        !focus.hasFocus ||
        own is! RenderBox ||
        !t.box.attached ||
        !own.attached) {
      return;
    }
    final paint = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = 2
      ..color = color;
    // One frame a line of a link that wraps.
    for (final r in t.frames) {
      if (r.isEmpty) continue;
      final topLeft = own.globalToLocal(t.box.localToGlobal(r.topLeft));
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          (topLeft & r.size).inflate(3),
          const Radius.circular(DsSpace.xs),
        ),
        paint,
      );
    }
  }

  @override
  bool shouldRepaint(_RingPainter old) => true;
}
