part of 'shell_dock_area.dart';

/// What the browser remembers of the panels: which is open and how wide.
extension _DockStore on ShellDockAreaState {
  String _key(String id) => UiPrefKeys.split(ShellDockArea.prefId(id));

  /// How the dock [d] opens by itself now; `null` if it does not.
  DockStart? _startOf(ShellDock d) => switch (d.start) {
    final start? => ref.read(start),
    null => null,
  };

  /// Restores the docks as the database (or, before it, the browser cache)
  /// keeps them: the first one saved as open is opened; without one, the first
  /// that opens by itself ([ShellDock.start]) and was not closed in this
  /// browser.
  void _restore() {
    final prefs = ref.read(layoutPrefsProvider.notifier);
    final store = ref.read(keyValueStoreProvider);
    final server = ref.read(serverUrlProvider).toString();
    String? open;
    String? itself;
    for (final d in widget.docks) {
      final start = _startOf(d);
      final stored = SplitPrefs.fromJson(
        start == null
            ? prefs.get(_key(d.id))
            : _decoded(store.getString(ShellDockArea.browserKey(d.id, server))),
      );
      if (stored != null) _fractions[d.id] = stored.fraction;
      if (start == null) {
        if (stored != null && !stored.collapsed) open ??= d.id;
        continue;
      }
      if (itself != null || !start.ready || (stored?.collapsed ?? false)) {
        continue;
      }
      // If this browser has it saved as open, it opens wherever there is room
      // beside the page; if nothing is saved, it follows the module, and never
      // opens on a phone or a tablet.
      if (stored == null && InputMode.initial == InputMode.touch) continue;
      itself = d.id;
      _itselfFrom = stored == null ? start.opensFrom : 0;
    }
    _open = open ?? itself;
    _byItself = open == null && itself != null;
  }

  /// Whether the dock [_byItself] has no room in a window [window] wide.
  bool _lacksRoom(double window, bool overlay) =>
      overlay || window < _itselfFrom;

  /// The module reports more about a self-opening dock (its service has
  /// responded): the dock comes in, as by its key but without focus, unless a
  /// panel is open or the user has already opened or closed one.
  void _onStart(DockStart? _, DockStart? _) {
    if (_touched || _open != null) return;
    _restore();
    if (_open == null) return;
    final window = MediaQuery.sizeOf(context).width;
    _update(() => _noRoom = _lacksRoom(window, _overlay));
    if (_noRoom) {
      _motion.value = 1;
    } else {
      _moveIn();
    }
  }

  /// Saves the dock [id]. The share of a dock opened for the first time
  /// ([ShellDockArea.initialWidth] of this area) is saved with it, so that the
  /// panel keeps that share when the window changes, as after a reload.
  ///
  /// Written only when it differs from the saved value (pressing the key again
  /// at the width limit writes nothing).
  void _saveNow(String id) {
    if (_pendingSave == id) {
      _saveTimer?.cancel();
      _saveTimer = null;
      _pendingSave = null;
    }
    final fraction = _fractions[id] = fractionOf(id);
    final value = SplitPrefs(
      fraction: fraction,
      collapsed: _open != id,
    ).toJson();
    _keeper()(id, value);
  }

  /// Saves the state of a dock if it differs from the saved one: in `ui.prefs`,
  /// or, for a self-opening dock ([ShellDock.start]), in browser storage. The
  /// returned function outlives the shell ([dispose]).
  void Function(String id, Map<String, Object?> value) _keeper() {
    final prefs = ref.read(layoutPrefsProvider.notifier);
    final store = ref.read(keyValueStoreProvider);
    final server = ref.read(serverUrlProvider).toString();
    final inBrowser = {
      for (final d in widget.docks)
        if (_startOf(d) != null) d.id,
    };
    return (id, value) {
      final text = jsonEncode(value);
      if (inBrowser.contains(id)) {
        final key = ShellDockArea.browserKey(id, server);
        if (store.getString(key) != text) unawaited(store.setString(key, text));
        return;
      }
      if (jsonEncode(prefs.get(_key(id))) != text) prefs.set(_key(id), value);
    };
  }

  /// A width changed by the keys or the mouse: written once it has been
  /// still for [ShellDockArea.saveDelay] (a key held down repeats).
  void _saveLater(String id) {
    _pendingSave = id;
    _saveTimer?.cancel();
    _saveTimer = Timer(ShellDockArea.saveDelay, () {
      _saveTimer = null;
      final pending = _pendingSave;
      _pendingSave = null;
      if (pending != null && mounted) _saveNow(pending);
    });
  }

  /// A value restored from the database after startup (the shell applies
  /// `ui.prefs.get`) opens, closes or resizes the docks, unless the user
  /// already has.
  void _onPrefs(Map<String, Object?>? before, Map<String, Object?> next) {
    if (_touched) return;
    final changed = widget.docks.any(
      (d) =>
          _startOf(d) == null &&
          jsonEncode(before?[_key(d.id)]) != jsonEncode(next[_key(d.id)]),
    );
    if (!changed) return;
    _update(() {
      _restore();
      _leaving = null;
    });
    _motion.value = _open == null ? 0 : 1;
  }
}

Object? _decoded(String? raw) {
  if (raw == null) return null;
  try {
    return jsonDecode(raw);
  } on FormatException {
    return null;
  }
}
