import 'package:outer_office/assistant/chat_layout.dart';
import 'package:outer_office/settings/oo_config.dart';
import 'package:outer_office/settings/oo_schema.dart';

/// The settings records of several people, for widget tests that don't sign in to a gateway.
class ChatSettingsFixture {
  ChatSettingsFixture([Map<String, Map<String, Object?>> records = const {}])
    : records = Map.of(records);

  final Map<String, Map<String, Object?>> records;

  late final ChatPreferences preferences = ChatPreferences(
    (person) => OoConfig.fromDocument({'oo': records[person] ?? const {}}).chat,
    (person, changes) async {
      records[person] = OoSchema.overlay(records[person] ?? const {}, changes);
    },
  );
}
