// The mark of a sign-out in a browser's tab, which a page loaded again still finds.
@TestOn('browser')
library;

import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/sso/negotiator.dart';

void main() {
  test('the tab remembers a sign-out until the button is pressed', () {
    addTearDown(platformSignOutMark().clear);
    expect(platformSignOutMark().isSet, isFalse);
    platformSignOutMark().put();
    expect(platformSignOutMark().isSet, isTrue, reason: 'a page loaded again');
    platformSignOutMark().clear();
    expect(platformSignOutMark().isSet, isFalse);
  });

  test('the build for the web lets the browser answer', () {
    final browser = platformNegotiator();
    expect(browser, isA<BrowserNegotiator>());
    expect(browser.mayPrompt, isTrue);
  });
}
