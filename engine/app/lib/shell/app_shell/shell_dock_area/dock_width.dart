part of 'shell_dock_area.dart';

/// The width of a panel: the edge under the pointer and under the keys.
extension _DockWidth on ShellDockAreaState {
  /// Changes the share of the open dock beside the page by [delta].
  void _resizeBy(double delta) {
    final id = _open;
    if (id == null || _overlay || _area <= 0) return;
    final now = _sideWidth(id, _area);
    final next = _clampWidth(now + delta * _area, _area);
    // At the limit: nothing changes and nothing is written.
    if ((next - now).abs() < 0.5) return;
    _update(() {
      _touched = true;
      _fractions[id] = next / _area;
    });
    _saveLater(id);
  }

  double _clampWidth(double width, double area) => width.clamp(
    ShellDockArea.minWidth,
    math.max(
      ShellDockArea.minWidth,
      area - ShellDockArea.minMain - ShellDockArea.handleWidth,
    ),
  );

  /// The width of the dock [id] beside the page, for an area [area] wide.
  double _sideWidth(String id, double area) =>
      _clampWidth(fractionOf(id) * area, area);

  void _onDragStart(DragStartDetails d) {
    final box = context.findRenderObject() as RenderBox?;
    final id = _open;
    if (box != null && id != null) {
      final local = box.globalToLocal(d.globalPosition);
      final edge =
          box.size.width -
          _sideWidth(id, _area) -
          ShellDockArea.handleWidth / 2;
      _grab = local.dx - edge;
    } else {
      _grab = 0;
    }
    _update(() {
      _touched = true;
      _dragging = true;
    });
    _handleFocus.requestFocus();
  }

  void _onDragUpdate(DragUpdateDetails d) {
    final box = context.findRenderObject() as RenderBox?;
    final id = _open;
    if (box == null || id == null || _area <= 0) return;
    final local = box.globalToLocal(d.globalPosition);
    final width =
        box.size.width - (local.dx - _grab) - ShellDockArea.handleWidth / 2;
    _update(() => _fractions[id] = _clampWidth(width, _area) / _area);
  }

  void _onDragEnd([Object? _]) {
    _update(() => _dragging = false);
    if (_open case final id?) _saveLater(id);
  }

  KeyEventResult _onHandleKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    if (event.logicalKey == LogicalKeyboardKey.arrowLeft) {
      _resizeBy(ShellDockArea.step);
      return KeyEventResult.handled;
    }
    if (event.logicalKey == LogicalKeyboardKey.arrowRight) {
      _resizeBy(-ShellDockArea.step);
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  /// The edge of a panel beside the page: drag it, or click it and press ← →,
  /// like a form divider ([SplitPane]).
  Widget _edge() {
    final scheme = Theme.of(context).colorScheme;
    return ListenableBuilder(
      listenable: _handleFocus,
      builder: (context, _) {
        final active = _hover || _dragging || _handleFocus.hasFocus;
        return Semantics(
          label: 'Роздільник: перетягніть, щоб змінити ширину',
          child: Focus(
            focusNode: _handleFocus,
            onKeyEvent: _onHandleKey,
            child: MouseRegion(
              cursor: SystemMouseCursors.resizeColumn,
              onEnter: (_) => _update(() => _hover = true),
              onExit: (_) => _update(() => _hover = false),
              child: Tooltip(
                message:
                    'Перетягніть роздільник; ширина також — '
                    '${AppCommands.hint(ShellKeys.dockWider)} і '
                    '${AppCommands.hint(ShellKeys.dockNarrower)}',
                child: GestureDetector(
                  key: const Key('shell-dock-edge'),
                  behavior: HitTestBehavior.opaque,
                  dragStartBehavior: DragStartBehavior.down,
                  onTap: _handleFocus.requestFocus,
                  onHorizontalDragStart: _onDragStart,
                  onHorizontalDragUpdate: _onDragUpdate,
                  onHorizontalDragEnd: _onDragEnd,
                  onHorizontalDragCancel: _onDragEnd,
                  child: Container(
                    width: ShellDockArea.handleWidth,
                    color: active
                        ? scheme.primary.withValues(alpha: 0.10)
                        : Colors.transparent,
                    child: Stack(
                      alignment: Alignment.center,
                      children: [
                        Positioned.fill(
                          child: Center(
                            child: Container(
                              width: 1,
                              color: scheme.outlineVariant,
                            ),
                          ),
                        ),
                        Container(
                          width: 3,
                          height: 36,
                          decoration: BoxDecoration(
                            color: active ? scheme.primary : scheme.outline,
                            borderRadius: BorderRadius.circular(DsRadius.bar),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}
