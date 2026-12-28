part of 'shell_dock_area.dart';

/// What lies over the page inside the shell: the layers a panel opens and the
/// Back button.
extension _DockLayers on ShellDockAreaState {
  /// Opens or closes the panel's layer according to [want] (whether the panel
  /// is over the page), along with the layers of its content.
  void _syncLayer(bool want) {
    final has = _layer?.isOpen ?? false;
    if (want && !has) {
      _layer = BackLayers.open(onBack: close);
    } else if (!want && _layer != null) {
      // The panel stays beside the page (the window widened): the layers give
      // back their browser history entry, the router is notified of that
      // «назад», and the page may take the focus. The panel field gets it back,
      // along with what is typed meanwhile.
      final keep = FocusManager.instance.primaryFocus;
      if (has && isShown && keep != null && _scope.hasFocus) {
        _holdForPanel(keep);
      }
      _layer?.close();
      _layer = null;
    }
    _syncInner();
  }

  /// The layers of the content are open while the layer they are inside
  /// is: the panel over the page, or over a dialog.
  void _syncInner() {
    for (final inner in [..._inner]) {
      if (!inner._context.mounted) {
        inner.close();
        continue;
      }
      final within = inner._overDialog ? _overDialogLayer : _layer;
      final want = within != null && within.isOpen;
      final has = inner._layer?.isOpen ?? false;
      if (want && !has) {
        inner._layer = BackLayers.open(onBack: inner._back, within: within);
      } else if (!want && inner._layer != null) {
        inner._layer?.close();
        inner._layer = null;
      }
    }
  }

  DockLayer _openLayer(BuildContext context, VoidCallback onBack) {
    final overDialog =
        context.findAncestorWidgetOfExactType<_DockOverDialog>() != null;
    final layer = DockLayer._(this, context, onBack, overDialog);
    _inner.add(layer);
    _syncInner();
    return layer;
  }

  /// The catcher holds the keyboard while the router is notified of the layers'
  /// own «назад»; then [field] gets it back ([_releaseHold]).
  void _holdForPanel(FocusNode field) {
    _giveBackTo = field;
    _giveBackValue = EditorPause.editableOf(field)?.textEditingValue;
    _catchTyping();
    _giveBackTimer?.cancel();
    _giveBackTimer = Timer(const Duration(milliseconds: 600), _releaseHold);
  }

  /// After the router's news and the frames it brings.
  void _releaseHold() {
    _giveBackTimer?.cancel();
    _giveBackTimer = null;
    final field = _giveBackTo;
    final kept = _giveBackValue;
    _giveBackTo = null;
    _giveBackValue = null;
    if (field == null || !mounted) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_catcher.hasPrimaryFocus) return;
      if (field.context != null && field.canRequestFocus) {
        field.requestFocus();
        // After the focus is applied (and the field selected all), before
        // what is typed meanwhile goes in ([_onCatcherFocus]).
        scheduleMicrotask(() => EditorPause.restoreCaret(field, kept));
      } else {
        _focusFirst();
      }
    });
    WidgetsBinding.instance.scheduleFrame();
  }
}
