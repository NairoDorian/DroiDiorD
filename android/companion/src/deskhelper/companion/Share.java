package deskhelper.companion;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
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
 * {@code Android/data/deskhelper.companion/files/shared/<time>/}, then tells the PC over the
 * {@link Listener} socket with the line {@code shared}. The PC pulls the files into its Downloads
 * folder and deletes them here; shared text arrives as the file {@code .text}, which the PC puts on
 * its clipboard. If no PC listens, the files wait until one connects. Started with {@link #CLIPBOARD}
 * (by {@link ClipTile}), it sends the phone's clipboard text the same way.
 */
public final class Share extends Activity {
    /** Sends the phone's clipboard as shared text ({@link ClipTile}). */
    static final String CLIPBOARD = "deskhelper.companion.CLIPBOARD";

    private boolean started;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        Intent intent = getIntent();
        if (CLIPBOARD.equals(intent.getAction())) {
            // Android 10+ lets an app read the clipboard only while it has focus: wait for it.
            return;
        }
        List<Uri> uris = new ArrayList<>();
        if (Intent.ACTION_SEND.equals(intent.getAction())) {
            Uri uri = intent.getParcelableExtra(Intent.EXTRA_STREAM);
            if (uri != null) {
                uris.add(uri);
            }
        } else if (Intent.ACTION_SEND_MULTIPLE.equals(intent.getAction())) {
            ArrayList<Uri> list = intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
            if (list != null) {
                uris.addAll(list);
            }
        }
        send(uris, uris.isEmpty() ? intent.getCharSequenceExtra(Intent.EXTRA_TEXT) : null);
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (!focused || started || !CLIPBOARD.equals(getIntent().getAction())) {
            return;
        }
        ClipboardManager clipboard = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
        ClipData clip = clipboard == null ? null : clipboard.getPrimaryClip();
        CharSequence text = clip == null || clip.getItemCount() == 0 ? null : clip.getItemAt(0).coerceToText(this);
        send(new ArrayList<>(), text == null || text.length() == 0 ? null : text);
    }

    private void send(List<Uri> uris, CharSequence text) {
        started = true;
        File dir = new File(getExternalFilesDir(null), "shared/" + System.currentTimeMillis());
        // The copy runs off the main thread; the read grant on the URIs lasts while this activity does.
        new Thread(() -> {
            String message;
            try {
                if (!dir.isDirectory() && !dir.mkdirs()) {
                    throw new IOException("cannot create " + dir);
                }
                if (text != null) {
                    write(new File(dir, ".text"), text.toString().getBytes(StandardCharsets.UTF_8));
                }
                for (Uri uri : uris) {
                    copy(uri, free(dir, nameOf(uri)));
                }
                if (text == null && uris.isEmpty()) {
                    message = "Nothing to send";
                } else if (Listener.announce("shared")) {
                    message = "Sent to the PC";
                } else {
                    message = "Saved; the PC takes it when it connects";
                }
            } catch (IOException | SecurityException e) {
                Log.w("companion", "share failed", e);
                message = "Could not send: " + e.getMessage();
            }
            String shown = message;
            runOnUiThread(() -> {
                Toast.makeText(this, shown, Toast.LENGTH_SHORT).show();
                finish();
            });
        }, "companion-share").start();
    }

    private String nameOf(Uri uri) {
        String name = null;
        try (Cursor c = getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                name = c.getString(0);
            }
        } catch (RuntimeException ignored) {
            // Some providers refuse queries; the path still names the file.
        }
        if (name == null || name.isEmpty()) {
            name = uri.getLastPathSegment();
        }
        if (name == null || name.isEmpty()) {
            name = "file";
        }
        name = name.replace('/', '_');
        if (!name.contains(".")) {
            String ext = MimeTypeMap.getSingleton().getExtensionFromMimeType(getContentResolver().getType(uri));
            if (ext == null) {
                ext = MimeTypeMap.getSingleton().getExtensionFromMimeType(getIntent().getType());
            }
            if (ext != null) {
                name = name + "." + ext;
            }
        }
        // A leading dot would hide the file, and `.text` is taken by shared text.
        return name.startsWith(".") ? "_" + name : name;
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
    private void copy(Uri uri, File target) throws IOException {
        File part = new File(target.getPath() + ".part");
        try (InputStream in = getContentResolver().openInputStream(uri);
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
    }

    private static void write(File target, byte[] bytes) throws IOException {
        File part = new File(target.getPath() + ".part");
        try (OutputStream out = new FileOutputStream(part)) {
            out.write(bytes);
        }
        if (!part.renameTo(target)) {
            throw new IOException("cannot rename " + part);
        }
    }
}
