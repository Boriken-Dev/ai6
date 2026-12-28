package dev.boriken.caney;

import android.app.Activity;
import android.view.View;
import android.view.ViewGroup;
import androidx.annotation.NonNull;
import io.flutter.embedding.engine.plugins.FlutterPlugin;
import io.flutter.embedding.engine.plugins.activity.ActivityAware;
import io.flutter.embedding.engine.plugins.activity.ActivityPluginBinding;
import io.flutter.plugin.common.MethodCall;
import io.flutter.plugin.common.MethodChannel;

/**
 * What {@code KeepAwake} needs of Android (`lib/src/playback/android_awake.dart`): `hold` with whether the
 * screen is to stay on, and `active` back with whether the app's window asks for it.
 */
public final class CaneyPlugin
    implements FlutterPlugin, ActivityAware, MethodChannel.MethodCallHandler {
  private MethodChannel channel;
  private CaneyPlaying playing;
  private Activity activity;
  private boolean held;

  /**
   * An empty view in the window that asks for the screen, while held. Android counts it apart from the
   * window's own flag, which the app or another plug-in may set and clear.
   */
  private View asking;

  @Override
  public void onAttachedToEngine(@NonNull FlutterPluginBinding binding) {
    channel = new MethodChannel(binding.getBinaryMessenger(), "caney/awake");
    channel.setMethodCallHandler(this);
    playing = new CaneyPlaying(binding.getApplicationContext(), binding.getBinaryMessenger());
  }

  @Override
  public void onDetachedFromEngine(@NonNull FlutterPluginBinding binding) {
    channel.setMethodCallHandler(null);
    playing.dispose();
  }

  @Override
  public void onMethodCall(@NonNull MethodCall call, @NonNull MethodChannel.Result result) {
    if (!call.method.equals("hold")) {
      result.notImplemented();
      return;
    }
    held = Boolean.TRUE.equals(call.arguments);
    apply(held);
    result.success(null);
    tell();
  }

  private void apply(boolean on) {
    if (on && asking == null && activity != null) {
      asking = new View(activity);
      asking.setKeepScreenOn(true);
      ((ViewGroup) activity.getWindow().getDecorView()).addView(asking, 0, 0);
    } else if (!on && asking != null) {
      ((ViewGroup) asking.getParent()).removeView(asking);
      asking = null;
    }
  }

  private void tell() {
    channel.invokeMethod("active", held && activity != null);
  }

  private void attach(ActivityPluginBinding binding) {
    activity = binding.getActivity();
    playing.attach(activity);
    apply(held);
    if (held) tell();
  }

  private void detach() {
    apply(false);
    playing.attach(null);
    activity = null;
    if (held) tell();
  }

  @Override
  public void onAttachedToActivity(@NonNull ActivityPluginBinding binding) {
    attach(binding);
  }

  @Override
  public void onReattachedToActivityForConfigChanges(@NonNull ActivityPluginBinding binding) {
    attach(binding);
  }

  @Override
  public void onDetachedFromActivityForConfigChanges() {
    detach();
  }

  @Override
  public void onDetachedFromActivity() {
    detach();
  }
}
