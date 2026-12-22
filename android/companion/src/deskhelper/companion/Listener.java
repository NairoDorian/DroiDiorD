package deskhelper.companion;

import android.service.notification.NotificationListenerService;

/**
 * Bound by the system while notification access is on (the PC turns it on with
 * {@code cmd notification allow_listener}). {@link Commands} reads and acts on notifications through it.
 */
public final class Listener extends NotificationListenerService {
    static volatile Listener current;

    @Override
    public void onListenerConnected() {
        current = this;
    }

    @Override
    public void onListenerDisconnected() {
        current = null;
    }
}
