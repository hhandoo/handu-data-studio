import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import 'tokenizer.dart';

/// A [TextEditingController] that paints SQL syntax highlighting using the
/// active [HdsColors]. Works with a plain multi-line [TextField], so selection,
/// IME, undo and accessibility come from the framework.
class SqlEditingController extends TextEditingController {
  SqlEditingController({super.text, SqlDialect dialect = SqlDialect.generic})
    // A private field cannot be a named initializing formal.
    // ignore: prefer_initializing_formals
    : _dialect = dialect;

  SqlDialect _dialect;

  /// The dialect whose rules the highlighting follows, so that text the
  /// database runs is never painted as a comment or a string.
  SqlDialect get dialect => _dialect;
  set dialect(SqlDialect d) {
    if (d != _dialect) {
      _dialect = d;
      notifyListeners();
    }
  }

  /// The selected text, or the whole text when nothing is selected.
  String get selectionOrAll {
    final sel = selection;
    if (sel.isValid && !sel.isCollapsed) {
      return sel.textInside(text);
    }
    return text;
  }

  @override
  TextSpan buildTextSpan({required BuildContext context, TextStyle? style, required bool withComposing}) {
    final c = context.hds;
    final base = style ?? const TextStyle();
    if (withComposing && value.isComposingRangeValid) {
      // Keep IME composition rendering intact.
      return super.buildTextSpan(context: context, style: style, withComposing: withComposing);
    }
    final t = text;
    if (t.length > 200000) {
      return TextSpan(style: base, text: t); // avoid highlighting cost on huge scripts
    }
    final spans = <TextSpan>[];
    for (final tok in tokenizeSql(t, dialect: _dialect)) {
      final TextStyle? s = switch (tok.kind) {
        SqlTokenKind.keyword => base.copyWith(color: c.sqlKeyword, fontWeight: FontWeight.w600),
        SqlTokenKind.string => base.copyWith(color: c.sqlString),
        SqlTokenKind.number => base.copyWith(color: c.sqlNumber),
        SqlTokenKind.comment => base.copyWith(color: c.sqlComment, fontStyle: FontStyle.italic),
        SqlTokenKind.function => base.copyWith(color: c.sqlFunction),
        _ => null,
      };
      spans.add(TextSpan(text: t.substring(tok.start, tok.end), style: s));
    }
    return TextSpan(style: base, children: spans);
  }
}
