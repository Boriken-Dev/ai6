package dev.boriken.caney;

import android.app.Activity;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.media.MediaMetadata;
import android.media.session.MediaController;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import androidx.annotation.NonNull;
import io.flutter.plugin.common.BinaryMessenger;
import io.flutter.plugin.common.MethodCall;
import io.flutter.plugin.common.MethodChannel;
import java.util.List;
import java.util.Map;

/**
 * What {@code NowPlaying} needs of Android (`lib/src/playback/android_playing.dart`): a media session, made at
 * the first `show` and given back at `clear`. `picture` has pictures as bytes, the best first, `show` the
 * words and the length, `state` where it is and the keys; each key pressed goes back by its name.
 */
final class CaneyPlaying implements MethodChannel.MethodCallHandler {
  /** The longer side of a picture given to the system, in pixels: it goes to other processes whole. */
  private static final int PICTURE = 512;

  private final Context context;
  private final MethodChannel channel;
  private final Handler main = new Handler(Looper.getMainLooper());

  private Activity activity;
  private MediaSession session;

  /** What the activity's window was told of the session. */
  private MediaController told;

  private Map<String, Object> shown;
  private Bitmap picture;

  /** Counts the pictures asked for: one decoded after another took its place is dropped. */
  private int decodes;

  CaneyPlaying(Context context, BinaryMessenger messenger) {
    this.context = context;
    channel = new MethodChannel(messenger, "caney/playing");
    channel.setMethodCallHandler(this);
  }

  /** The activity whose window has the keys while it is in front, or null. */
  void attach(Activity activity) {
    untell();
    this.activity = activity;
    tell();
  }

  /**
   * Has the window give the session the media keys that nothing in the app took. Flutter passes those back to
   * the window alone, so without this they end there while the app is in front.
   */
  private void tell() {
    if (activity == null || session == null || activity.getMediaController() != null) return;
    told = session.getController();
    activity.setMediaController(told);
  }

  /** One that the app set itself is left. */
  private void untell() {
    if (told != null && activity != null && activity.getMediaController() == told) {
      activity.setMediaController(null);
    }
    told = null;
  }

  void dispose() {
    channel.setMethodCallHandler(null);
    clear();
  }

  @Override
  public void onMethodCall(@NonNull MethodCall call, @NonNull MethodChannel.Result result) {
    switch (call.method) {
      case "show":
        shown = call.arguments();
        words();
        break;
      case "picture":
        decode(call.arguments());
        break;
      case "state":
        state(call);
        break;
      case "clear":
        clear();
        break;
      default:
        result.notImplemented();
        return;
    }
    result.success(null);
  }

  private MediaSession session() {
    if (session == null) {
      session = new MediaSession(context, "caney");
      if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
        // Later ones take every session to have both.
        session.setFlags(
            MediaSession.FLAG_HANDLES_MEDIA_BUTTONS | MediaSession.FLAG_HANDLES_TRANSPORT_CONTROLS);
      }
      session.setCallback(new Keys(), main);
      session.setActive(true);
    }
    // Each time: another's controller may have been in the way before.
    tell();
    return session;
  }

  private void words() {
    MediaMetadata.Builder about = new MediaMetadata.Builder();
    String title = (String) shown.get("title");
    about.putString(MediaMetadata.METADATA_KEY_TITLE, title);
    about.putString(MediaMetadata.METADATA_KEY_DISPLAY_TITLE, title);
    put(about, MediaMetadata.METADATA_KEY_ARTIST, "artist");
    put(about, MediaMetadata.METADATA_KEY_DISPLAY_SUBTITLE, "artist");
    put(about, MediaMetadata.METADATA_KEY_ALBUM, "collection");
    // Below zero says that there is no length: a live stream.
    about.putLong(
        MediaMetadata.METADATA_KEY_DURATION, ((Number) shown.get("length")).longValue());
    if (picture != null) about.putBitmap(MediaMetadata.METADATA_KEY_ART, picture);
    session().setMetadata(about.build());
  }

  private void put(MediaMetadata.Builder about, String key, String name) {
    String value = (String) shown.get(name);
    if (!value.isEmpty()) about.putString(key, value);
  }

  private void state(MethodCall call) {
    long at = call.<Number>argument("at").longValue();
    session()
        .setPlaybackState(
            new PlaybackState.Builder()
                .setActions(call.<Number>argument("actions").longValue())
                .setState(
                    call.<Integer>argument("state"),
                    at < 0 ? PlaybackState.PLAYBACK_POSITION_UNKNOWN : at,
                    call.<Double>argument("rate").floatValue())
                .build());
  }

  private void decode(List<byte[]> pictures) {
    int asked = ++decodes;
    // The words that go with it come right after.
    picture = null;
    if (pictures.isEmpty()) return;
    new Thread(
            () -> {
              Bitmap decoded = first(pictures);
              main.post(
                  () -> {
                    if (asked != decodes || shown == null || decoded == null) return;
                    picture = decoded;
                    words();
                  });
            },
            "caney picture")
        .start();
  }

  private static Bitmap first(List<byte[]> pictures) {
    for (byte[] bytes : pictures) {
      Bitmap decoded = small(bytes);
      if (decoded != null) return decoded;
    }
    return null;
  }

  /** The picture in {@code bytes} no larger than {@link #PICTURE}, or null where it is none. */
  private static Bitmap small(byte[] bytes) {
    BitmapFactory.Options options = new BitmapFactory.Options();
    options.inJustDecodeBounds = true;
    BitmapFactory.decodeByteArray(bytes, 0, bytes.length, options);
    int side = Math.max(options.outWidth, options.outHeight);
    if (side <= 0) return null;
    options.inJustDecodeBounds = false;
    // Halved while it stays larger than what is kept, so that a huge one is never in memory whole.
    for (options.inSampleSize = 1; side / (options.inSampleSize * 2) >= PICTURE; ) {
      options.inSampleSize *= 2;
    }
    Bitmap whole = BitmapFactory.decodeByteArray(bytes, 0, bytes.length, options);
    if (whole == null) return null;
    float scale = (float) PICTURE / Math.max(whole.getWidth(), whole.getHeight());
    if (scale >= 1) return whole;
    return Bitmap.createScaledBitmap(
        whole,
        Math.max(1, Math.round(whole.getWidth() * scale)),
        Math.max(1, Math.round(whole.getHeight() * scale)),
        true);
  }

  private void clear() {
    decodes++;
    shown = null;
    picture = null;
    if (session == null) return;
    untell();
    session.setActive(false);
    session.release();
    session = null;
  }

  private final class Keys extends MediaSession.Callback {
    @Override
    public void onPlay() {
      channel.invokeMethod("play", null);
    }

    @Override
    public void onPause() {
      channel.invokeMethod("pause", null);
    }

    @Override
    public void onStop() {
      channel.invokeMethod("stop", null);
    }

    @Override
    public void onSkipToNext() {
      channel.invokeMethod("next", null);
    }

    @Override
    public void onSkipToPrevious() {
      channel.invokeMethod("previous", null);
    }

    @Override
    public void onRewind() {
      channel.invokeMethod("back", null);
    }

    @Override
    public void onFastForward() {
      channel.invokeMethod("forward", null);
    }

    @Override
    public void onSeekTo(long to) {
      channel.invokeMethod("seek", to);
    }
  }
}
