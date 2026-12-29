import 'dart:convert';

import 'package:a2ui_core/a2ui_core.dart';
import 'package:a2ui_flutter/a2ui_flutter.dart';
import 'package:flutter/widgets.dart';

import '../wire/view_catalog.g.dart';

/// The A2UI v1.0 catalog the gateway checks Moneypenny's views against, as
/// `GET /v1/user/view-catalog` serves it, and the app's widgets paired with it.
///
/// A component the catalog has and the app has no widget for is drawn by what the caller gives
/// for it: the gateway may be newer than the app.
class ViewsCatalog {
  ViewsCatalog._(this._text, this.api);

  /// The catalog [document] describes; a [FormatException] when it describes none.
  factory ViewsCatalog.parse(Object? document) {
    if (document is! Map) {
      throw const FormatException('the views catalog is an object');
    }
    final id = document['catalogId'];
    if (id is! String || id.isEmpty) {
      throw const FormatException('the views catalog names its catalogId');
    }
    try {
      return ViewsCatalog._(
        jsonEncode(document),
        Catalog.fromJson(
          document.cast<String, Object?>(),
          expectedCatalogId: id,
        ),
      );
    } on A2uiError catch (error) {
      throw FormatException(error.message);
    }
  }

  /// The catalog of the version the app was built with.
  static final bundled = ViewsCatalog.parse(jsonDecode(bundledViewCatalogJson));

  /// The catalog in force: the board's gateway's while a person is signed in to it, and the
  /// bundled one in demo mode or with a gateway that serves none.
  static final inForce = ValueNotifier<ViewsCatalog>(bundled);

  static ViewsCatalog get current => inForce.value;

  /// Puts [catalog] in force, unless it says what the one in force does: a drawn view stays.
  static void use(ViewsCatalog catalog) {
    if (catalog._text != current._text) inForce.value = catalog;
  }

  final String _text;
  final CatalogApi api;

  String get id => api.id;

  /// The catalog's helper functions the app has: pure, and only the renderer's to call.
  late final List<FunctionImplementation> functions = [
    for (final function in BasicCatalog.v1_0().functions.values)
      if (api.functions.containsKey(function.name)) function,
  ];

  /// The catalog with nothing drawn, to check a view against.
  late final CatalogImplementation undrawn = drawnBy(
    const {},
    otherwise: (_, _, _, _) => const SizedBox.shrink(),
  );

  /// The catalog with each component drawn by its builder in [builders], or by [otherwise].
  CatalogImplementation drawnBy(
    Map<String, ComponentWidgetBuilder> builders, {
    required ComponentWidgetBuilder otherwise,
  }) => CatalogImplementation(
    id: api.id,
    components: [
      for (final component in api.components.values)
        ComponentImplementation(
          name: component.name,
          schema: component.schema,
          allowedParents: component.allowedParents,
          allowedChildren: component.allowedChildren,
          builder: builders[component.name] ?? otherwise,
        ),
    ],
    functions: functions,
    schemaDialect: api.schemaDialect,
    schemaId: api.schemaId,
    title: api.title,
    description: api.description,
    protocolVersion: api.protocolVersion,
    instructions: api.instructions,
    definitions: api.definitions,
  );
}
