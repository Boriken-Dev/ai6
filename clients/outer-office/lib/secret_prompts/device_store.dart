import 'device.dart';
import 'device_store_io.dart'
    if (dart.library.js_interop) 'device_store_web.dart'
    as platform;

PromptDeviceStore platformPromptDeviceStore({bool ai6ctlFromPath = false}) =>
    platform.createStore(ai6ctlFromPath: ai6ctlFromPath);
