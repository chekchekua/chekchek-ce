import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../../typed_ahead.dart';
import '../../tokens/ds_tokens.dart';
import '../field_button/field_button.dart';
import '../field_style.dart';
import '../../../actions/app_commands.dart';
import '../../dialogs/arrow_focus/arrow_focus.dart' show focusInText;

/// Search box of journals, catalogs, pickers and the command palette.
///
/// In a [DsSearchHost] (every page is one) a field without a [focusNode] of its
/// own is the search of the screen: Ctrl+F and a letter typed in the list lead
/// into it. A field with a [focusNode] is led to by its screen.
class DsSearchField extends StatefulWidget {
  const DsSearchField({
    super.key,
    this.controller,
    this.focusNode,
    this.label,
    this.hint,
    this.autofocus = false,
    this.onChanged,
    this.onSubmitted,
    this.onClear,
    this.selectAllOnFocus,
    this.list,
    this.tall = false,
  });

  final TextEditingController? controller;
  final FocusNode? focusNode;
  final String? label;
  final String? hint;
  final bool autofocus;

  /// `false` keeps the text and the caret when the field gets the focus, so a
  /// search that opens with letters already typed continues with the next one
  /// instead of replacing them (web and desktop select all by default). `null`
  /// means the platform default.
  final bool? selectAllOnFocus;
  final ValueChanged<String>? onChanged;
  final ValueChanged<String>? onSubmitted;

  /// Shows a clear button at the end.
  final VoidCallback? onClear;

  /// The focus of the list the field searches: ↓ and Enter (after
  /// [onSubmitted]) take the focus into it («Поле
  /// пошуку над списком»).
  final FocusNode? list;

  /// At least [DsSize.touchTarget] high: the search a finger opens at the
  /// top of a phone page (the workplace of a section).
  final bool tall;

  @override
  State<DsSearchField> createState() => _DsSearchFieldState();
}

class _DsSearchFieldState extends State<DsSearchField> {
  final _ownFocus = FocusNode(debugLabel: 'search');
  final _ownText = TextEditingController();
  _DsSearchHostState? _host;

  FocusNode get _focus => widget.focusNode ?? _ownFocus;
  TextEditingController get _text => widget.controller ?? _ownText;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final host = context
        .dependOnInheritedWidgetOfExactType<_SearchHostScope>()
        ?.host;
    if (identical(host, _host)) return;
    _host?._fields.remove(this);
    _host = host?.._fields.add(this);
  }

  @override
  void dispose() {
    _host?._fields.remove(this);
    _ownFocus.dispose();
    _ownText.dispose();
    super.dispose();
  }

  /// The field is on the screen and leaves the keys to the host.
  bool get _led {
    if (widget.focusNode != null || !TickerMode.valuesOf(context).enabled) {
      return false;
    }
    final box = context.findRenderObject();
    return box is RenderBox && box.attached && box.hasSize && !box.size.isEmpty;
  }

  @override
  Widget build(BuildContext context) {
    final list = widget.list;
    final field = _field(list);
    if (list == null) return field;
    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.arrowDown): list.requestFocus,
      },
      child: field,
    );
  }

  /// The field. Hovering shows in full what it searches, since a hint longer
  /// than a narrow field («Пошук: Код, назва, Повне найменування, Код ЄДРПОУ…»)
  /// is cut inside it.
  Widget _field(FocusNode? list) => switch (widget.hint) {
    final h? when h.isNotEmpty => Tooltip(
      message: h,
      excludeFromSemantics: true,
      child: _input(list),
    ),
    _ => _input(list),
  };

  Widget _input(FocusNode? list) => TextField(
    controller: _text,
    focusNode: _focus,
    autofocus: widget.autofocus,
    selectAllOnFocus: widget.selectAllOnFocus,
    // A phone keyboard shows «Пошук» on its Enter key.
    textInputAction: TextInputAction.search,
    onChanged: widget.onChanged,
    onSubmitted: list == null
        ? widget.onSubmitted
        : (text) {
            widget.onSubmitted?.call(text);
            list.requestFocus();
          },
    decoration: InputDecoration(
      // The dense theme makes a field DsSize.control high; a tall field gets
      // padding that brings its line up to finger height.
      contentPadding: widget.tall
          ? DsFieldStyle.contentPadding.copyWith(
              top: (DsSize.touchTarget - DsLineHeight.body) / 2,
              bottom: (DsSize.touchTarget - DsLineHeight.body) / 2,
            )
          : null,
      labelText: widget.label,
      hintText: widget.hint,
      prefixIcon: const Icon(Icons.search, size: DsSize.fieldIcon),
      suffixIcon: widget.onClear == null
          ? null
          : DsFieldButton(
              id: 'search-clear',
              icon: Icons.close,
              tooltip: 'Очистити',
              onPressed: widget.onClear,
            ),
    ),
  );
}

/// Ctrl+F anywhere in [child] moves the keyboard to the screen's search field
/// ([search] is the focus of its [DsSearchField]) and selects its text, so the
/// next letters replace the query («Поле пошуку над списком»). Letters typed
/// right after the shortcut are not lost, however fast they come
/// ([TypedIntoField]). A screen wraps its list and search field in it; the
/// browser's own search does not work over the Flutter canvas anyway.
class DsFindScope extends StatelessWidget {
  const DsFindScope({
    super.key,
    required this.search,
    required this.controller,
    required this.child,
  });

  /// The search shortcut.
  static const findKey = PrimaryActivator(LogicalKeyboardKey.keyF);

  final FocusNode search;

  /// The search text, selected in full when the shortcut is pressed.
  final TextEditingController controller;
  final Widget child;

  void _find() => _findIn(search, controller);

  @override
  Widget build(BuildContext context) =>
      CallbackShortcuts(bindings: {findKey: _find}, child: child);
}

/// Moves the keyboard into the search [field] with its text selected.
void _findIn(FocusNode field, TextEditingController text) {
  TypedIntoField.begin(field);
  field.requestFocus();
  text.selection = TextSelection(baseOffset: 0, extentOffset: text.text.length);
}

/// The keys of the search of a screen («Поле пошуку над списком»), one rule for
/// every list: Ctrl+F anywhere in [child] leads into its [DsSearchField] with
/// the text selected, and a letter or a digit that nothing else took starts the
/// search with it (a list has the keyboard, not a text field). Without a search
/// field on the screen the keys go on. A page is one (`PageFrame`); a pane of
/// a page with a search of its own wraps itself.
class DsSearchHost extends StatefulWidget {
  const DsSearchHost({super.key, required this.child});

  final Widget child;

  @override
  State<DsSearchHost> createState() => _DsSearchHostState();
}

class _DsSearchHostState extends State<DsSearchHost> {
  /// The search fields below, in the order they appeared.
  final _fields = <_DsSearchFieldState>[];

  KeyEventResult _onKey(FocusNode _, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    final field = _fields.where((f) => f._led).firstOrNull;
    if (field == null) return KeyEventResult.ignored;
    if (DsFindScope.findKey.accepts(event, HardwareKeyboard.instance)) {
      _findIn(field._focus, field._text);
      return KeyEventResult.handled;
    }
    final typed = _letterOf(event);
    if (typed == null || focusInText()) return KeyEventResult.ignored;
    TypedIntoField.begin(field._focus, typed: typed, atEnd: true);
    field._focus.requestFocus();
    return KeyEventResult.handled;
  }

  static final _letter = RegExp(r'^[\p{L}\p{N}]$', unicode: true);

  /// The letter or the digit of [event]; `null` for any other key and for a
  /// shortcut.
  static String? _letterOf(KeyEvent event) {
    final keyboard = HardwareKeyboard.instance;
    if (keyboard.isControlPressed ||
        keyboard.isAltPressed ||
        keyboard.isMetaPressed) {
      return null;
    }
    final typed = event.character;
    return typed != null && _letter.hasMatch(typed) ? typed : null;
  }

  @override
  Widget build(BuildContext context) => _SearchHostScope(
    host: this,
    child: Focus(
      canRequestFocus: false,
      skipTraversal: true,
      onKeyEvent: _onKey,
      child: widget.child,
    ),
  );
}

class _SearchHostScope extends InheritedWidget {
  const _SearchHostScope({required this.host, required super.child});

  final _DsSearchHostState host;

  @override
  bool updateShouldNotify(_SearchHostScope old) => !identical(host, old.host);
}
