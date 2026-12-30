package deskhelper.companion;

import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.service.notification.NotificationListenerService;
import android.service.notification.StatusBarNotification;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Bound by the system while notification access is on (the PC turns it on with
 * {@code cmd notification allow_listener}). {@link Commands} reads and acts on notifications through it.
 *
 * <p>It also listens on the abstract socket {@code deskhelper.companion}, which the PC reaches with
 * {@code adb forward tcp:0 localabstract:deskhelper.companion}. Only the adb shell (uid 2000) and root may
 * connect. Each change to the notifications sends the line {@code changed}; the PC then reads the list
 * through {@link Commands}, so no notification data goes over the socket.
 */
public final class Listener extends NotificationListenerService {
    static volatile Listener current;

    static final String SOCKET = "deskhelper.companion";
    private static final int SHELL_UID = 2000;

    private static final List<LocalSocket> clients = new CopyOnWriteArrayList<>();
    private static final ExecutorService writer = Executors.newSingleThreadExecutor();
    private static Thread acceptor;

    @Override
    public void onListenerConnected() {
        current = this;
        startServer();
    }

    @Override
    public void onListenerDisconnected() {
        current = null;
    }

    @Override
    public void onNotificationPosted(StatusBarNotification sbn) {
        tell();
    }

    @Override
    public void onNotificationRemoved(StatusBarNotification sbn) {
        tell();
    }

    /** One server per process; it lives as long as the system keeps the listener bound. */
    private static synchronized void startServer() {
        if (acceptor != null) {
            return;
        }
        acceptor = new Thread(() -> {
            try (LocalServerSocket server = new LocalServerSocket(SOCKET)) {
                while (true) {
                    LocalSocket client = server.accept();
                    try {
                        int uid = client.getPeerCredentials().getUid();
                        if (uid == SHELL_UID || uid == 0) {
                            OutputStream out = client.getOutputStream();
                            out.write("ready\n".getBytes(StandardCharsets.US_ASCII));
                            out.flush();
                            clients.add(client);
                        } else {
                            client.close();
                        }
                    } catch (IOException ignored) {
                        try {
                            client.close();
                        } catch (IOException ignored2) {
                            // Already gone.
                        }
                    }
                }
            } catch (IOException e) {
                synchronized (Listener.class) {
                    acceptor = null;
                }
            }
        }, "companion-socket");
        acceptor.setDaemon(true);
        acceptor.start();
    }

    private static void tell() {
        announce("changed");
    }

    /**
     * Sends {@code line} to every PC that listens, dropping the ones that went away. Returns whether
     * any PC was connected. Lines: {@code changed} (notifications), {@code shared} (see {@link Share}).
     */
    static boolean announce(String line) {
        if (clients.isEmpty()) {
            return false;
        }
        byte[] bytes = (line + "\n").getBytes(StandardCharsets.US_ASCII);
        writer.execute(() -> {
            for (LocalSocket client : clients) {
                try {
                    OutputStream out = client.getOutputStream();
                    out.write(bytes);
                    out.flush();
                } catch (IOException e) {
                    clients.remove(client);
                    try {
                        client.close();
                    } catch (IOException ignored) {
                        // Already gone.
                    }
                }
            }
        });
        return true;
    }
}
