import 'package:url_launcher/url_launcher.dart';

/// Whether [url] is a page the app may open in the browser: every link the
/// app offers is a GitHub release page, and links read from the network
/// (release lists) must not open anything else.
bool isOpenableGithubPage(String url) {
  final uri = Uri.tryParse(url);
  return uri != null && uri.scheme == 'https' && uri.host == 'github.com' && uri.userInfo.isEmpty && !uri.hasPort;
}

/// Opens [url] in the browser when [isOpenableGithubPage] allows it.
/// Returns false when it was refused or could not be opened.
Future<bool> openGithubPage(String url) async {
  if (!isOpenableGithubPage(url)) {
    return false;
  }
  return launchUrl(Uri.parse(url), mode: LaunchMode.externalApplication);
}
