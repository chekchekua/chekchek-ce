import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../tokens/ds_colors.dart';
import '../../tokens/ds_tokens.dart';

/// A scroll of text and plain tables (nothing in it takes the keyboard) that
/// the keyboard reads too: Tab stops on it, a ring shows it has the focus, and
/// ↑ ↓ PgUp PgDn Home End scroll it. [label] names the stop for a screen reader
/// («Показники»). [builder] gives the scroll view the controller.
class DsKeyScroll extends StatefulWidget {
  const DsKeyScroll({super.key, required this.label, required this.builder});

  final String label;
  final Widget Function(ScrollController controller) builder;

  /// How far an arrow scrolls: a few lines of text.
  static const double step = 3 * DsSpace.xl;

  @override
  State<DsKeyScroll> createState() => _DsKeyScrollState();
}

class _DsKeyScrollState extends State<DsKeyScroll> {
  final _scroll = ScrollController();
  bool _focused = false;

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    final keyboard = HardwareKeyboard.instance;
    if (event is KeyUpEvent ||
        !node.hasPrimaryFocus ||
        !_scroll.hasClients ||
        keyboard.isControlPressed ||
        keyboard.isAltPressed ||
        keyboard.isMetaPressed ||
        keyboard.isShiftPressed) {
      return KeyEventResult.ignored;
    }
    final at = _scroll.position;
    final page = math.max(
      DsKeyScroll.step,
      at.viewportDimension - DsKeyScroll.step,
    );
    final to = switch (event.logicalKey) {
      LogicalKeyboardKey.arrowDown => at.pixels + DsKeyScroll.step,
      LogicalKeyboardKey.arrowUp => at.pixels - DsKeyScroll.step,
      LogicalKeyboardKey.pageDown => at.pixels + page,
      LogicalKeyboardKey.pageUp => at.pixels - page,
      LogicalKeyboardKey.home => at.minScrollExtent,
      LogicalKeyboardKey.end => at.maxScrollExtent,
      _ => null,
    };
    if (to == null) return KeyEventResult.ignored;
    at.jumpTo(to.clamp(at.minScrollExtent, at.maxScrollExtent));
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) => Semantics(
    container: true,
    explicitChildNodes: true,
    label: widget.label,
    child: Focus(
      debugLabel: 'DsKeyScroll',
      onKeyEvent: _onKey,
      onFocusChange: (has) => setState(() => _focused = has),
      child: DecoratedBox(
        position: DecorationPosition.foreground,
        decoration: BoxDecoration(
          border: Border.all(
            color: _focused
                ? DsColors.of(context).focusRing
                : Colors.transparent,
            width: 2,
          ),
        ),
        child: widget.builder(_scroll),
      ),
    ),
  );
}
