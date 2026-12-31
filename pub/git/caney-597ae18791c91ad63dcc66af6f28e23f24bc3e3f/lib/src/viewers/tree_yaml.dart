// YAML read. Loaded only as a YAML file is first shown.
import 'package:yaml/yaml.dart';

/// The value of [text]: of one document, else the list of its documents.
Object? readYaml(String text) {
  final documents = loadYamlStream(text);
  return documents.length == 1 ? documents.first : List<Object?>.of(documents);
}
