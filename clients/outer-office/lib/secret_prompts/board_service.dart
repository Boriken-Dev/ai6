import 'dart:convert';

import '../main.dart' show MissionBoard, MissionBoardBoardRoster;
import 'chain.dart';
import 'device_store.dart';
import 'service.dart';

final _services = Expando<PromptService>('secret-prompt services');

/// What the gateway answers, as the words of its refusal and no more.
String refusalText(String body) {
  try {
    final wire = jsonDecode(body);
    if (wire is Map && wire['error'] is String) return wire['error'] as String;
  } on FormatException {
    // The gateway's plain refusals have no JSON body.
  }
  return body.length < 300 && body.isNotEmpty
      ? body
      : 'The gateway refused it.';
}

/// The secret-prompt service of the signed-in [board]: its device key and trust store are this
/// device's, its calls carry the person's own session.
PromptService promptServiceFor(
  MissionBoard board,
) => _services[board] ??= PromptService(
  exchange: (method, path, {body}) async {
    final response = await board.secretPromptRequest(method, path, body: body);
    if (response.statusCode < 200 || response.statusCode >= 300) {
      throw PromptHttpRefused(response.statusCode, refusalText(response.body));
    }
    return response.body.isEmpty ? null : readWire(response.body);
  },
  store: PromptTrustStore(
    platformPromptDeviceStore(
      ai6ctlFromPath: board.limits.agents.ai6ctlFromPath,
    ),
    board.limits.secretPromptRoots,
  ),
  person: () {
    final person = board.userSession?.personId;
    if (person == null) throw const ChainRefused('Sign in first.');
    return person;
  },
);
