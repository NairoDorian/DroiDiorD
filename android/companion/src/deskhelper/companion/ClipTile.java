package deskhelper.companion;

import android.app.PendingIntent;
import android.content.Intent;
import android.os.Build;
import android.service.quicksettings.TileService;

/**
 * Quick Settings tile "Clipboard to PC". A tap opens {@link ClipActivity} for a moment: the phone lets
 * an app read the clipboard only while it has focus, so this works without an input method or root.
 */
public final class ClipTile extends TileService {
    @Override
    public void onClick() {
        unlockAndRun(() -> {
            Intent intent = new Intent(this, ClipActivity.class)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            if (Build.VERSION.SDK_INT >= 34) {
                startActivityAndCollapse(PendingIntent.getActivity(this, 0, intent, PendingIntent.FLAG_IMMUTABLE));
            } else {
                startActivityAndCollapse(intent);
            }
        });
    }
}
