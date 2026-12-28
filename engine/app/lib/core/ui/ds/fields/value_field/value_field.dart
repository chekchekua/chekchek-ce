import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../tokens/ds_shape.dart';
import '../field_button/field_button.dart';
import '../field_text/field_text.dart';

/// A field that shows a value it does not let the user type: a choice made
/// elsewhere (a picker behind [onChoose], [actions] or [onTap]) or a read-only
/// value.
///
/// With [onChoose] it has the keys of a reference field: Tab stops on it, F4
/// opens the choice, Shift+F4 clears it ([onClear]), Enter goes on.
class DsValueField extends StatefulWidget {
  const DsValueField({
    super.key,
    required this.label,
    required this.text,
    this.hint,
    this.errorText,
    this.readOnly = false,
    this.actions = const [],
    this.onTap,
    this.onChoose,
    this.onClear,
    this.textAlign,
  }) : assert(onTap == null || onChoose == null);

  final String label;
  final String text;
  final String? hint;
  final String? errorText;

  /// Shown filled, like every read-only field.
  final bool readOnly;

  /// [DsFieldButton]s at the end of the field.
  final List<Widget> actions;

  /// Click and Enter / Space on the focused field.
  final VoidCallback? onTap;

  /// Opens the choice of the value: F4, a click.
  final VoidCallback? onChoose;

  /// Clears the chosen value: Shift+F4.
  final VoidCallback? onClear;
  final TextAlign? textAlign;

  /// F4 opens the choice.
  static const chooseKey = SingleActivator(LogicalKeyboardKey.f4);

  /// Shift+F4 clears the value.
  static const clearKey = SingleActivator(LogicalKeyboardKey.f4, shift: true);

  @override
  State<DsValueField> createState() => _DsValueFieldState();
}

class _DsValueFieldState extends State<DsValueField> {
  bool _focused = false;

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent || !node.hasPrimaryFocus) {
      return KeyEventResult.ignored;
    }
    final keyboard = HardwareKeyboard.instance;
    if (DsValueField.chooseKey.accepts(event, keyboard)) {
      widget.onChoose?.call();
      return KeyEventResult.handled;
    }
    if (DsValueField.clearKey.accepts(event, keyboard)) {
      widget.onClear?.call();
      return KeyEventResult.handled;
    }
    const enter = SingleActivator(LogicalKeyboardKey.enter);
    const numpad = SingleActivator(LogicalKeyboardKey.numpadEnter);
    if (enter.accepts(event, keyboard) || numpad.accepts(event, keyboard)) {
      node.nextFocus();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  @override
  Widget build(BuildContext context) {
    final actions = widget.actions;
    final field = InputDecorator(
      isEmpty: widget.text.isEmpty,
      isFocused: _focused,
      decoration: InputDecoration(
        labelText: widget.label,
        hintText: widget.hint,
        errorText: widget.errorText,
        filled: widget.readOnly,
        suffixIcon: actions.isEmpty ? null : DsFieldActions(children: actions),
      ),
      child: DsFieldText(widget.text, textAlign: widget.textAlign),
    );
    if (widget.onChoose case final choose?) {
      return Focus(
        debugLabel: 'DsValueField',
        onKeyEvent: _onKey,
        onFocusChange: (has) => setState(() => _focused = has),
        child: InkWell(
          onTap: choose,
          canRequestFocus: false,
          borderRadius: BorderRadius.circular(
            DsShape.of(context).radiusControl,
          ),
          child: field,
        ),
      );
    }
    if (widget.onTap == null) return field;
    return InkWell(
      onTap: widget.onTap,
      borderRadius: BorderRadius.circular(DsShape.of(context).radiusControl),
      child: field,
    );
  }
}
