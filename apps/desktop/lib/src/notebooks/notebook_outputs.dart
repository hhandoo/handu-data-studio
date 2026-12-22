import 'dart:convert';

import 'package:design_system/design_system.dart';
import 'package:material_ui/material_ui.dart';

import '../platform/safe_image.dart';

/// ANSI colour codes, as in tracebacks.
final RegExp _ansi = RegExp(r'\x1B\[[0-9;]*[A-Za-z]');

String stripAnsi(String s) => s.replaceAll(_ansi, '');

String _text(Object? v) => switch (v) {
  final String s => s,
  final List<Object?> l => l.whereType<String>().join(),
  _ => '',
};

/// Rows of a table output shown at once.
const int _maxTableRows = 200;

/// The outputs of one cell. Following D9, HTML and JavaScript outputs are
/// never run or shown; tables, images, text, Markdown and errors are.
class CellOutputs extends StatelessWidget {
  const CellOutputs({super.key, required this.outputs});

  final List<Map<String, Object?>> outputs;

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        for (final o in outputs)
          Padding(
            padding: const EdgeInsets.only(top: HdsSpace.xs),
            child: _output(context, o),
          ),
      ],
    );
  }

  Widget _output(BuildContext context, Map<String, Object?> o) {
    final c = context.hds;
    final mono = context.mono;
    switch (o['output_type']) {
      case 'stream':
        final err = o['name'] == 'stderr';
        return SelectableText(_text(o['text']).replaceAll(RegExp(r'\n$'), ''), style: mono.copyWith(color: err ? c.warning : null));
      case 'error':
        final tb = o['traceback'];
        final lines = tb is List ? tb.whereType<String>().map(stripAnsi).join('\n') : '';
        return Container(
          padding: const EdgeInsets.all(HdsSpace.sm),
          decoration: BoxDecoration(color: c.danger.withValues(alpha: 0.08), borderRadius: BorderRadius.circular(HdsRadius.sm)),
          child: SelectableText(lines.isNotEmpty ? lines : '${o['ename']}: ${o['evalue']}', style: mono.copyWith(color: c.danger)),
        );
      case 'display_data':
      case 'execute_result':
        final data = o['data'];
        if (data is Map) {
          return _bundle(context, data.cast<String, Object?>());
        }
    }
    return Text('Output of an unknown kind is not shown.', style: TextStyle(color: c.textMuted));
  }

  Widget _bundle(BuildContext context, Map<String, Object?> data) {
    final c = context.hds;
    final table = data['application/vnd.dataresource+json'];
    if (table is Map) {
      return ResourceTable(resource: table.cast<String, Object?>());
    }
    final png = data['image/png'];
    if (png is String) {
      try {
        final bytes = base64Decode(png.replaceAll(RegExp(r'\s'), ''));
        return Align(
          alignment: Alignment.centerLeft,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxHeight: 480),
            child: SafeImage.memory(bytes, fit: BoxFit.contain),
          ),
        );
      } on FormatException {
        return Text('This image could not be read.', style: TextStyle(color: c.danger));
      }
    }
    final md = data['text/markdown'];
    if (md != null) {
      return SimpleMarkdown(text: _text(md));
    }
    final plain = data['text/plain'];
    if (plain != null) {
      return SelectableText(_text(plain), style: context.mono);
    }
    final what = data.containsKey('text/html')
        ? 'HTML output is not shown: notebook outputs never run web content.'
        : data.containsKey('image/svg+xml')
        ? 'SVG images are not shown yet.'
        : 'This output (${data.keys.join(', ')}) is not shown.';
    return Text(
      what,
      style: TextStyle(color: c.textMuted, fontStyle: FontStyle.italic),
    );
  }
}

/// A Table Schema data resource (from SQL cells, or pandas with
/// `display.html.table_schema`), first rows only.
class ResourceTable extends StatelessWidget {
  const ResourceTable({super.key, required this.resource});

  final Map<String, Object?> resource;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final mono = context.mono;
    final schema = resource['schema'];
    final fieldsRaw = schema is Map ? schema['fields'] : null;
    final fields = <String>[
      if (fieldsRaw is List)
        for (final f in fieldsRaw)
          if (f is Map) '${f['name']}',
    ];
    final dataRaw = resource['data'];
    final rows = dataRaw is List ? dataRaw.whereType<Map<Object?, Object?>>().toList() : <Map<Object?, Object?>>[];
    final shown = rows.take(_maxTableRows).toList();
    Widget cell(String text, {bool header = false, bool isNull = false}) => Padding(
      padding: const EdgeInsets.symmetric(horizontal: HdsSpace.sm, vertical: 3),
      child: Text(
        text,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: mono.copyWith(
          fontWeight: header ? FontWeight.w600 : null,
          color: isNull ? c.nullValue : null,
          fontStyle: isNull ? FontStyle.italic : null,
        ),
      ),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 4000),
            child: Table(
              defaultColumnWidth: const IntrinsicColumnWidth(),
              border: TableBorder(
                horizontalInside: BorderSide(color: c.border, width: 0.5),
                bottom: BorderSide(color: c.border, width: 0.5),
              ),
              children: <TableRow>[
                TableRow(
                  decoration: BoxDecoration(color: c.gridHeader),
                  children: <Widget>[for (final f in fields) cell(f, header: true)],
                ),
                for (final r in shown)
                  TableRow(
                    children: <Widget>[
                      for (final f in fields)
                        r[f] == null ? cell('NULL', isNull: true) : cell(r[f] is String ? r[f]! as String : jsonEncode(r[f])),
                    ],
                  ),
              ],
            ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.only(top: HdsSpace.xs),
          child: Text(
            rows.length > shown.length ? '${rows.length} rows kept, first ${shown.length} shown' : '${rows.length} rows',
            style: TextStyle(color: c.textMuted, fontSize: HdsType.small),
          ),
        ),
      ],
    );
  }
}

final RegExp _inline = RegExp(r'\*\*(.+?)\*\*|\*([^*\s](?:[^*]*[^*\s])?)\*|`([^`]+)`|\[([^\]]+)\]\(([^)\s]+)\)');

/// Inline Markdown: `**bold**`, `*italic*`, `` `code` `` and links. A link
/// shows its text and then its address; it is never opened. Underscores are
/// left as written, so names like `snake_case` stay intact.
TextSpan markdownInline(String text, TextStyle? base, TextStyle mono, Color muted) {
  final spans = <InlineSpan>[];
  var at = 0;
  for (final m in _inline.allMatches(text)) {
    if (m.start > at) {
      spans.add(TextSpan(text: text.substring(at, m.start)));
    }
    if (m.group(1) != null) {
      spans.add(
        TextSpan(
          text: m.group(1),
          style: const TextStyle(fontWeight: FontWeight.w600),
        ),
      );
    } else if (m.group(2) != null) {
      spans.add(
        TextSpan(
          text: m.group(2),
          style: const TextStyle(fontStyle: FontStyle.italic),
        ),
      );
    } else if (m.group(3) != null) {
      spans.add(
        TextSpan(
          text: m.group(3),
          style: mono.copyWith(fontSize: (base?.fontSize ?? 14) * 0.92),
        ),
      );
    } else {
      spans
        ..add(
          TextSpan(
            text: m.group(4),
            style: const TextStyle(decoration: TextDecoration.underline),
          ),
        )
        ..add(
          TextSpan(
            text: ' (${m.group(5)})',
            style: TextStyle(color: muted),
          ),
        );
    }
    at = m.end;
  }
  if (at < text.length) {
    spans.add(TextSpan(text: text.substring(at)));
  }
  return TextSpan(style: base, children: spans);
}

/// Markdown cells and outputs: headings, lists, code blocks, paragraphs and
/// inline emphasis, code and links ([markdownInline]). Images and HTML are
/// shown as written.
class SimpleMarkdown extends StatelessWidget {
  const SimpleMarkdown({super.key, required this.text});

  final String text;

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final t = context.text;
    final blocks = <Widget>[];
    final para = <String>[];
    final code = <String>[];
    var inCode = false;
    TextSpan inline(String s, TextStyle? style) => markdownInline(s, style, context.mono, c.textMuted);
    void flushPara() {
      if (para.isNotEmpty) {
        blocks.add(SelectableText.rich(inline(para.join(' '), t.bodyMedium)));
        para.clear();
      }
    }

    for (final line in text.split('\n')) {
      if (line.trimLeft().startsWith('```')) {
        if (inCode) {
          blocks.add(
            Container(
              width: double.infinity,
              padding: const EdgeInsets.all(HdsSpace.sm),
              color: c.panelAlt,
              child: SelectableText(code.join('\n'), style: context.mono),
            ),
          );
          code.clear();
        } else {
          flushPara();
        }
        inCode = !inCode;
        continue;
      }
      if (inCode) {
        code.add(line);
        continue;
      }
      final h = RegExp(r'^(#{1,6})\s+(.*)$').firstMatch(line);
      final li = RegExp(r'^\s*([-*+]|\d+\.)\s+(.*)$').firstMatch(line);
      if (h != null) {
        flushPara();
        final level = h.group(1)!.length;
        blocks.add(
          Text(
            h.group(2)!,
            style:
                (level == 1
                        ? t.headlineSmall
                        : level == 2
                        ? t.titleLarge
                        : t.titleMedium)
                    ?.copyWith(fontWeight: FontWeight.w600),
          ),
        );
      } else if (li != null) {
        flushPara();
        final bullet = li.group(1)!.endsWith('.') ? li.group(1)! : '•';
        blocks.add(
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              SizedBox(width: 24, child: Text(bullet, style: t.bodyMedium)),
              Expanded(child: SelectableText.rich(inline(li.group(2)!, t.bodyMedium))),
            ],
          ),
        );
      } else if (line.trim().isEmpty) {
        flushPara();
      } else {
        para.add(line.trim());
      }
    }
    flushPara();
    if (inCode && code.isNotEmpty) {
      blocks.add(SelectableText(code.join('\n'), style: context.mono));
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        for (final b in blocks)
          Padding(
            padding: const EdgeInsets.only(bottom: HdsSpace.xs),
            child: b,
          ),
      ],
    );
  }
}
