import 'dart:async';

import 'package:design_system/design_system.dart';
import 'package:flutter/services.dart';
import 'package:flutter/foundation.dart' show defaultTargetPlatform;
import 'package:material_ui/material_ui.dart';

/// A user-invocable command, shared by menus, shortcuts and the palette.
class AppCommand {
  const AppCommand({
    required this.id,
    required this.label,
    required this.run,
    this.category = 'General',
    this.shortcut,
    this.enabled = true,
  });

  final String id;
  final String label;
  final String category;
  final SingleActivator? shortcut;
  final bool enabled;
  final FutureOr<void> Function() run;

  /// A copy whose [run] reports failures, synchronous or asynchronous, to
  /// [onError]. Menus, shortcuts and the palette never await commands, so
  /// without this an error would escape as an unhandled exception.
  AppCommand guarded(void Function(Object error) onError) {
    final action = run;
    return AppCommand(
      id: id,
      label: label,
      category: category,
      shortcut: shortcut,
      enabled: enabled,
      run: () => unawaited(Future<void>.sync(action).catchError(onError)),
    );
  }

  String get shortcutLabel {
    final s = shortcut;
    if (s == null) {
      return '';
    }
    final mac = defaultTargetPlatform == TargetPlatform.macOS;
    final parts = <String>[
      if (s.control) mac ? '⌃' : 'Ctrl',
      if (s.meta) mac ? '⌘' : 'Meta',
      if (s.alt) mac ? '⌥' : 'Alt',
      if (s.shift) mac ? '⇧' : 'Shift',
      _keyLabel(s.trigger),
    ];
    return parts.join(mac ? '' : '+');
  }

  static String _keyLabel(LogicalKeyboardKey k) {
    if (k == LogicalKeyboardKey.comma) {
      return ',';
    }
    if (k == LogicalKeyboardKey.enter) {
      return 'Enter';
    }
    return k.keyLabel.toUpperCase();
  }
}

/// Primary modifier: Cmd on macOS, Ctrl elsewhere.
SingleActivator primary(LogicalKeyboardKey key, {bool shift = false}) {
  final mac = defaultTargetPlatform == TargetPlatform.macOS;
  return SingleActivator(key, control: !mac, meta: mac, shift: shift);
}

/// Searchable command palette (Ctrl/Cmd+Shift+P).
Future<void> showCommandPalette(BuildContext context, List<AppCommand> commands) async {
  final chosen = await showDialog<AppCommand>(
    context: context,
    barrierColor: Colors.black26,
    builder: (BuildContext ctx) => _Palette(commands: commands.where((AppCommand c) => c.enabled).toList()),
  );
  await chosen?.run();
}

class _Palette extends StatefulWidget {
  const _Palette({required this.commands});

  final List<AppCommand> commands;

  @override
  State<_Palette> createState() => _PaletteState();
}

class _PaletteState extends State<_Palette> {
  String _query = '';
  int _index = 0;

  List<AppCommand> get _matches {
    final q = _query.toLowerCase().trim();
    if (q.isEmpty) {
      return widget.commands;
    }
    final words = q.split(RegExp(r'\s+'));
    return widget.commands.where((AppCommand c) {
      final hay = '${c.category} ${c.label}'.toLowerCase();
      return words.every(hay.contains);
    }).toList();
  }

  @override
  Widget build(BuildContext context) {
    final c = context.hds;
    final matches = _matches;
    _index = _index.clamp(0, matches.isEmpty ? 0 : matches.length - 1);
    return Align(
      key: const ValueKey<String>('command-palette'),
      alignment: const Alignment(0, -0.6),
      child: Material(
        color: c.panel,
        elevation: 8,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(6),
          side: BorderSide(color: c.border),
        ),
        child: SizedBox(
          width: 560,
          height: 380,
          child: CallbackShortcuts(
            bindings: <ShortcutActivator, VoidCallback>{
              const SingleActivator(LogicalKeyboardKey.arrowDown): () => setState(() => _index++),
              const SingleActivator(LogicalKeyboardKey.arrowUp): () => setState(() => _index = (_index - 1).clamp(0, 1 << 30)),
              const SingleActivator(LogicalKeyboardKey.enter): () {
                if (matches.isNotEmpty) {
                  Navigator.pop(context, matches[_index]);
                }
              },
            },
            child: Column(
              children: <Widget>[
                Padding(
                  padding: const EdgeInsets.all(HdsSpace.md),
                  child: TextField(
                    autofocus: true,
                    decoration: const InputDecoration(hintText: 'Type a command…', prefixIcon: Icon(Icons.search, size: 18)),
                    onChanged: (String v) => setState(() {
                      _query = v;
                      _index = 0;
                    }),
                  ),
                ),
                const Divider(),
                Expanded(
                  child: matches.isEmpty
                      ? Center(
                          child: Text('No matching commands', style: TextStyle(color: c.textMuted)),
                        )
                      : ListView.builder(
                          itemCount: matches.length,
                          itemExtent: 30,
                          itemBuilder: (BuildContext context, int i) {
                            final cmd = matches[i];
                            return InkWell(
                              onTap: () => Navigator.pop(context, cmd),
                              child: Container(
                                color: i == _index ? c.selection : null,
                                padding: const EdgeInsets.symmetric(horizontal: HdsSpace.lg),
                                child: Row(
                                  children: <Widget>[
                                    Text('${cmd.category}: ', style: TextStyle(color: c.textMuted)),
                                    Expanded(child: Text(cmd.label, overflow: TextOverflow.ellipsis)),
                                    Text(cmd.shortcutLabel, style: context.text.bodySmall?.copyWith(color: c.textMuted)),
                                  ],
                                ),
                              ),
                            );
                          },
                        ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
