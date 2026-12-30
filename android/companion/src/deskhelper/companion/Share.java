package deskhelper.companion;

import android.app.Activity;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.util.Log;
import android.webkit.MimeTypeMap;
import android.widget.Toast;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;

/**
 * "Send to PC" in the phone's share sheet. Copies what is shared into
 * {@code Android/data/deskhelper.companion/files/shared/<time>-<nanos>/}, then tells the PC over the
 * {@link Listener} socket with the line {@code shared}. The PC pulls the files into its Downloads
 * folder and deletes them here; shared text arrives as the file {@code .text}, which the PC puts on
 * its clipboard. If no PC listens, the files wait until one connects.
 */
public final class Share extends Activity {
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        Intent intent = getIntent();
        List<Uri> uris = new ArrayList<>();
        if (Intent.ACTION_SEND.equals(intent.getAction())) {
            Object extra = intent.getParcelableExtra(Intent.EXTRA_STREAM);
            if (extra instanceof Uri) {
                uris.add((Uri) extra);
            }
        } else if (Intent.ACTION_SEND_MULTIPLE.equals(intent.getAction())) {
            ArrayList<?> list = intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
            if (list != null) {
                for (Object item : list) {
                    if (item instanceof Uri) {
                        uris.add((Uri) item);
                    }
                }
            }
        }
        sendFrom(this, uris, uris.isEmpty() ? intent.getCharSequenceExtra(Intent.EXTRA_TEXT) : null);
    }

    static void sendFrom(Activity activity, List<Uri> uris, CharSequence text) {
        if (text == null && uris.isEmpty()) {
            Toast.makeText(activity.getApplicationContext(), "Nothing to send", Toast.LENGTH_SHORT).show();
            activity.finish();
            return;
        }
        // The copy runs off the main thread; the read grant on the URIs lasts while this activity does.
        new Thread(() -> {
            String message;
            try {
                File root = activity.getExternalFilesDir(null);
                if (root == null) {
                    throw new IOException("external storage unavailable");
                }
                File dir = new File(root, "shared/" + System.currentTimeMillis() + "-" + System.nanoTime());
                if (!dir.isDirectory() && !dir.mkdirs()) {
                    throw new IOException("cannot create " + dir);
                }
                if (text != null) {
                    write(new File(dir, ".text"), text.toString().getBytes(StandardCharsets.UTF_8));
                }
                for (Uri uri : uris) {
                    copy(activity, uri, free(dir, nameOf(activity, uri)));
                }
                if (Listener.announce("shared")) {
                    message = "Sent to the PC";
                } else {
                    message = "Saved; the PC takes it when it connects";
                }
            } catch (IOException | SecurityException e) {
                Log.w("companion", "share failed", e);
                message = "Could not send: " + e.getMessage();
            }
            String shown = message;
            activity.runOnUiThread(() -> {
                Toast.makeText(activity.getApplicationContext(), shown, Toast.LENGTH_SHORT).show();
                activity.finish();
            });
        }, "companion-share").start();
    }

    private static String nameOf(Activity activity, Uri uri) {
        String name = null;
        try (Cursor c = activity.getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                name = c.getString(0);
            }
        } catch (RuntimeException ignored) {
            // Some providers refuse queries; the path still names the file.
        }
        if (name == null || name.isEmpty()) {
            name = uri.getLastPathSegment();
        }
        if (name == null) {
            name = "";
        }
        name = name.replaceAll("[\\x00-\\x1F\\\\/:*?\"<>|]", "_").replaceAll("\\.{2,}", "_").trim();
        if (name.isEmpty() || ".".equals(name) || "..".equals(name)) {
            name = "file";
        }
        if (!name.contains(".")) {
            String ext = MimeTypeMap.getSingleton().getExtensionFromMimeType(activity.getContentResolver().getType(uri));
            if (ext == null) {
                ext = MimeTypeMap.getSingleton().getExtensionFromMimeType(activity.getIntent().getType());
            }
            if (ext != null) {
                name = name + "." + ext;
            }
        }
        // A leading dot would hide the file, and `.text` is taken by shared text.
        if (name.startsWith(".")) {
            name = "_" + name;
        }
        // `.part` files are skipped as incomplete by the PC.
        if (name.endsWith(".part")) {
            name = name + "_";
        }
        return name;
    }

    /** {@code name}, or {@code 2-name}, {@code 3-name}… when two shared files have the same name. */
    private static File free(File dir, String name) {
        File file = new File(dir, name);
        for (int n = 2; file.exists(); n++) {
            file = new File(dir, n + "-" + name);
        }
        return file;
    }

    /** Writes to {@code <name>.part} first: the PC skips those, so it never takes half a file. */
    private static void copy(Activity activity, Uri uri, File target) throws IOException {
        File part = new File(target.getPath() + ".part");
        boolean renamed = false;
        try {
            try (InputStream in = activity.getContentResolver().openInputStream(uri);
                    OutputStream out = new FileOutputStream(part)) {
                if (in == null) {
                    throw new IOException("cannot read " + uri);
                }
                byte[] buffer = new byte[64 * 1024];
                for (int n; (n = in.read(buffer)) > 0; ) {
                    out.write(buffer, 0, n);
                }
            }
            if (!part.renameTo(target)) {
                throw new IOException("cannot rename " + part);
            }
            renamed = true;
        } finally {
            if (!renamed) {
                part.delete();
            }
        }
    }

    private static void write(File target, byte[] bytes) throws IOException {
        File part = new File(target.getPath() + ".part");
        boolean renamed = false;
        try {
            try (OutputStream out = new FileOutputStream(part)) {
                out.write(bytes);
            }
            if (!part.renameTo(target)) {
                throw new IOException("cannot rename " + part);
            }
            renamed = true;
        } finally {
            if (!renamed) {
                part.delete();
            }
        }
    }
}
