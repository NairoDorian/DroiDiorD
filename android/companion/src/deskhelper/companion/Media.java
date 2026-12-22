package deskhelper.companion;

import android.content.ComponentName;
import android.content.Context;
import android.graphics.Bitmap;
import android.media.MediaDescription;
import android.media.MediaMetadata;
import android.media.session.MediaController;
import android.media.session.MediaSessionManager;
import android.media.session.PlaybackState;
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
 * pixels, so the PC copies each cover only once; the previous cover is deleted.
 */
final class Media {
    /** Covers are scaled down to this many pixels on their longer side. */
    private static final int ART_SIZE = 256;

    static String now(Context context) throws Exception {
        MediaSessionManager manager = (MediaSessionManager) context.getSystemService(Context.MEDIA_SESSION_SERVICE);
        MediaController pick = null;
        for (MediaController c : manager.getActiveSessions(new ComponentName(context, Listener.class))) {
            if (state(c.getPlaybackState()).equals("PLAYING")) {
                pick = c;
                break;
            }
            if (pick == null && c.getMetadata() != null && c.getMetadata().getDescription().getTitle() != null) {
                pick = c;
            }
        }
        if (pick == null) {
            return "null";
        }
        MediaMetadata metadata = pick.getMetadata();
        MediaDescription d = metadata == null ? null : metadata.getDescription();
        File art = d == null ? null : save(context, d.getIconBitmap());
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
        if (cover == null) {
            return null;
        }
        int[] pixels = new int[16 * 16];
        Bitmap.createScaledBitmap(cover, 16, 16, true).getPixels(pixels, 0, 16, 0, 0, 16, 16);
        File dir = context.getExternalFilesDir("art");
        if (dir == null) {
            return null;
        }
        File file = new File(dir, Integer.toHexString(Arrays.hashCode(pixels)) + ".png");
        if (file.exists()) {
            return file;
        }
        File[] old = dir.listFiles();
        for (File f : old == null ? new File[0] : old) {
            f.delete();
        }
        float scale = Math.min(1f, (float) ART_SIZE / Math.max(cover.getWidth(), cover.getHeight()));
        Bitmap small = scale < 1f
                ? Bitmap.createScaledBitmap(
                        cover, Math.round(cover.getWidth() * scale), Math.round(cover.getHeight() * scale), true)
                : cover;
        // Written aside and renamed, so the PC never copies half a cover.
        File part = new File(dir, file.getName() + ".part");
        try (FileOutputStream out = new FileOutputStream(part)) {
            small.compress(Bitmap.CompressFormat.PNG, 100, out);
        }
        if (!part.renameTo(file)) {
            throw new IOException("could not save the cover");
        }
        return file;
    }
}
