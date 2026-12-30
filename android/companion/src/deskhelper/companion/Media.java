package deskhelper.companion;

import android.content.ComponentName;
import android.content.Context;
import android.graphics.Bitmap;
import android.media.MediaDescription;
import android.media.MediaMetadata;
import android.media.session.MediaController;
import android.media.session.MediaSessionManager;
import android.media.session.PlaybackState;
import android.os.Build;
import android.util.Log;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.Arrays;
import org.json.JSONObject;

/**
 * What the phone plays, for {@link Commands} ({@code media}): the playing session, else the first one with a
 * title, in the fields of the PC's {@code MediaSession}. Reading other apps' sessions needs notification access.
 *
 * <p>The cover goes to {@code files/art/<hash>.png}, where the adb shell can read it. The name comes from its
 * pixels, so the PC copies each cover only once; the previous cover is deleted after the new one is saved.
 */
final class Media {
    /** Covers are scaled down to this many pixels on their longer side. */
    private static final int ART_SIZE = 256;

    static String now(Context context) throws Exception {
        MediaSessionManager manager = (MediaSessionManager) context.getSystemService(Context.MEDIA_SESSION_SERVICE);
        if (manager == null) {
            return "null";
        }
        MediaController pick = null;
        MediaMetadata pickMetadata = null;
        for (MediaController c : manager.getActiveSessions(new ComponentName(context, Listener.class))) {
            MediaMetadata md = c.getMetadata();
            if (state(c.getPlaybackState()).equals("PLAYING")) {
                pick = c;
                pickMetadata = md;
                break;
            }
            if (pick == null && md != null && md.getDescription().getTitle() != null) {
                pick = c;
                pickMetadata = md;
            }
        }
        if (pick == null) {
            return "null";
        }
        MediaDescription d = pickMetadata == null ? null : pickMetadata.getDescription();
        File art = null;
        if (d != null) {
            try {
                art = save(context, d.getIconBitmap());
            } catch (Exception | OutOfMemoryError e) {
                Log.w("companion", "cover save failed", e);
            }
        }
        return new JSONObject()
                .put("package", pick.getPackageName())
                .put("active", true)
                .put("state", state(pick.getPlaybackState()))
                .put("title", d == null || d.getTitle() == null ? "" : d.getTitle().toString())
                .put("artist", d == null || d.getSubtitle() == null ? "" : d.getSubtitle().toString())
                .put("art", art == null ? "" : art.getAbsolutePath())
                .toString();
    }

    /** The names `dumpsys media_session` uses, which the PC reads without the companion. */
    private static String state(PlaybackState s) {
        switch (s == null ? PlaybackState.STATE_NONE : s.getState()) {
            case PlaybackState.STATE_PLAYING:
                return "PLAYING";
            case PlaybackState.STATE_PAUSED:
                return "PAUSED";
            case PlaybackState.STATE_STOPPED:
                return "STOPPED";
            case PlaybackState.STATE_BUFFERING:
                return "BUFFERING";
            default:
                return "NONE";
        }
    }

    private static File save(Context context, Bitmap cover) throws IOException {
        if (cover == null || cover.isRecycled()) {
            return null;
        }
        Bitmap copied = null;
        Bitmap tiny = null;
        Bitmap small = null;
        try {
            Bitmap src = cover;
            if (Build.VERSION.SDK_INT >= 26 && cover.getConfig() == Bitmap.Config.HARDWARE) {
                copied = cover.copy(Bitmap.Config.ARGB_8888, false);
                if (copied == null) {
                    return null;
                }
                src = copied;
            }
            if (src.getWidth() <= 0 || src.getHeight() <= 0) {
                return null;
            }
            int[] pixels = new int[16 * 16];
            tiny = Bitmap.createScaledBitmap(src, 16, 16, true);
            tiny.getPixels(pixels, 0, 16, 0, 0, 16, 16);
            File dir = context.getExternalFilesDir("art");
            if (dir == null) {
                return null;
            }
            if (!dir.isDirectory() && !dir.mkdirs()) {
                return null;
            }
            File file = new File(dir, Integer.toHexString(Arrays.hashCode(pixels)) + ".png");
            if (file.exists()) {
                return file;
            }
            float scale = Math.min(1f, (float) ART_SIZE / Math.max(src.getWidth(), src.getHeight()));
            small = scale < 1f
                    ? Bitmap.createScaledBitmap(
                            src,
                            Math.max(1, Math.round(src.getWidth() * scale)),
                            Math.max(1, Math.round(src.getHeight() * scale)),
                            true)
                    : src;
            // Written aside and renamed, so the PC never copies half a cover.
            File part = new File(dir, file.getName() + ".part");
            boolean renamed = false;
            try {
                try (FileOutputStream out = new FileOutputStream(part)) {
                    small.compress(Bitmap.CompressFormat.PNG, 100, out);
                }
                if (!part.renameTo(file)) {
                    throw new IOException("could not save the cover");
                }
                renamed = true;
            } finally {
                if (!renamed) {
                    part.delete();
                }
            }
            File[] old = dir.listFiles();
            for (File f : old == null ? new File[0] : old) {
                if (!f.equals(file) && f.getName().endsWith(".png")) {
                    f.delete();
                }
            }
            return file;
        } finally {
            if (tiny != null && tiny != cover && tiny != copied) {
                tiny.recycle();
            }
            if (small != null && small != cover && small != copied) {
                small.recycle();
            }
            if (copied != null) {
                copied.recycle();
            }
        }
    }
}
