import 'package:flutter_test/flutter_test.dart';
import 'package:handu_data_studio/src/platform/links.dart';

void main() {
  test('only GitHub pages over HTTPS are opened', () {
    expect(isOpenableGithubPage('https://github.com/acme/studio/releases/tag/v1.0.0'), isTrue);
    for (final bad in <String>[
      'http://github.com/acme/studio/releases',
      'https://github.com.evil.example/acme/studio',
      'https://user@github.com/acme/studio',
      'https://github.com:8443/acme/studio',
      'file:///etc/passwd',
      'javascript:alert(1)',
      'ms-settings:privacy',
      '',
    ]) {
      expect(isOpenableGithubPage(bad), isFalse, reason: bad);
    }
  });
}
