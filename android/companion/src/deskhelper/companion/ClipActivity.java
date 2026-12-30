package deskhelper.companion;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.os.Bundle;
import java.util.ArrayList;

/**
 * Non-exported helper activity launched by {@link ClipTile}. Android 10+ lets an app read the
 * clipboard only while it has focus, so this translucent window waits for focus, grabs the text,
 * and hands it to {@link Share#sendFrom}.
 */
public final class ClipActivity extends Activity {
    private boolean started;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (!focused || started) {
            return;
        }
        started = true;
        ClipboardManager clipboard = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
        ClipData clip = clipboard == null ? null : clipboard.getPrimaryClip();
        CharSequence text = clip == null || clip.getItemCount() == 0 ? null : clip.getItemAt(0).coerceToText(this);
        Share.sendFrom(this, new ArrayList<>(), text == null || text.length() == 0 ? null : text);
    }
}
