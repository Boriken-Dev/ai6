// TOML read. Loaded only as a TOML file is first shown.
import 'package:toml/toml.dart';

Object? readToml(String text) => TomlDocument.parse(text).toMap();
