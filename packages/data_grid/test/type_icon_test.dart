import 'package:data_grid/data_grid.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  test('column type names map to type-family icons', () {
    expect(gridTypeIcon('BIGINT'), Icons.tag);
    expect(gridTypeIcon('DECIMAL(18,2)'), Icons.tag);
    expect(gridTypeIcon('VARCHAR'), Icons.text_fields);
    expect(gridTypeIcon('DATE'), Icons.calendar_today_outlined);
    expect(gridTypeIcon('TIMESTAMP WITH TIME ZONE'), Icons.event_note_outlined);
    expect(gridTypeIcon('TIME'), Icons.schedule);
    expect(gridTypeIcon('BOOLEAN'), Icons.toggle_on_outlined);
    expect(gridTypeIcon('INTEGER[]'), Icons.data_object, reason: 'a list of numbers is a list');
    expect(gridTypeIcon('STRUCT(a INTEGER)'), Icons.data_object);
    expect(gridTypeIcon('MAP(VARCHAR, INTEGER)'), Icons.data_object);
    expect(gridTypeIcon('JSON'), Icons.data_object);
    expect(gridTypeIcon('BLOB'), Icons.memory);
    expect(gridTypeIcon('UUID'), Icons.fingerprint);
    expect(gridTypeIcon('geometry'), Icons.label_outline);
  });
}
