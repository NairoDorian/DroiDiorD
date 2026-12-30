package deskhelper.companion;

import android.app.Notification;
import android.app.RemoteInput;
import android.content.BroadcastReceiver;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.os.Bundle;
import android.service.notification.StatusBarNotification;
import org.json.JSONArray;
import org.json.JSONObject;

/**
 * The PC's entry point, called over adb:
 *
 * <pre>am broadcast -f 32 -n PACKAGE/.Commands -a list|media|dismiss|action|reply|clip [--es key K] [--ei index I] [--es text T]</pre>
 *
 * The manifest guards it with {@code android.permission.DUMP}, which the adb shell holds and apps cannot get,
 * so other apps on the phone cannot read notifications through it. The answer is the broadcast result:
 * code 1 and the data (JSON for {@code list} and {@code media}), or code 0 and an error message.
 */
public final class Commands extends BroadcastReceiver {
    private static final int MAX_TEXT_CHARS = 4096;

    @Override
    public void onReceive(Context context, Intent intent) {
        try {
            setResult(1, run(context, intent), null);
        } catch (Exception e) {
            setResult(0, e.getMessage() != null ? e.getMessage() : e.toString(), null);
        }
    }

    private static String run(Context context, Intent intent) throws Exception {
        if ("clip".equals(intent.getAction())) {
            // Apps may set the clipboard from the background; only reading needs focus.
            if (!intent.hasExtra("text")) {
                throw new IllegalArgumentException("missing text");
            }
            String raw = intent.getStringExtra("text");
            String text = raw == null ? "" : raw;
            ClipboardManager clipboard = (ClipboardManager) context.getSystemService(Context.CLIPBOARD_SERVICE);
            if (clipboard == null) {
                throw new IllegalStateException("clipboard service unavailable");
            }
            clipboard.setPrimaryClip(ClipData.newPlainText("PC", text));
            return "ok";
        }
        Listener listener = Listener.current;
        if (listener == null) {
            throw new IllegalStateException("notification access is off");
        }
        String command = String.valueOf(intent.getAction());
        if (command.equals("list")) {
            return list(listener);
        }
        if (command.equals("media")) {
            return Media.now(context);
        }
        String key = intent.getStringExtra("key");
        if (key == null) {
            throw new IllegalArgumentException("that notification is gone");
        }
        StatusBarNotification[] found = listener.getActiveNotifications(new String[] {key});
        if (found == null || found.length == 0) {
            throw new IllegalArgumentException("that notification is gone");
        }
        Notification n = found[0].getNotification();
        switch (command) {
            case "dismiss":
                listener.cancelNotification(key);
                return "ok";
            case "action": {
                Notification.Action a = action(n, intent.getIntExtra("index", -1));
                if (a.actionIntent == null) {
                    throw new IllegalArgumentException("that action cannot be run");
                }
                a.actionIntent.send();
                return "ok";
            }
            case "reply":
                reply(context, n, intent.getIntExtra("index", -1), intent.getStringExtra("text"));
                return "ok";
            default:
                throw new IllegalArgumentException("unknown command " + command);
        }
    }

    private static Notification.Action action(Notification n, int index) {
        if (n.actions == null || index < 0 || index >= n.actions.length) {
            throw new IllegalArgumentException("no action " + index);
        }
        return n.actions[index];
    }

    /** Fills the action's text field and sends it, as a reply typed on the phone would. */
    private static void reply(Context context, Notification n, int index, String text) throws Exception {
        Notification.Action a = action(n, index);
        if (a.actionIntent == null) {
            throw new IllegalArgumentException("that action cannot be run");
        }
        RemoteInput[] inputs = a.getRemoteInputs();
        if (inputs == null || inputs.length == 0 || text == null) {
            throw new IllegalArgumentException("that action takes no reply");
        }
        Bundle results = new Bundle();
        for (RemoteInput input : inputs) {
            results.putCharSequence(input.getResultKey(), text);
        }
        Intent filled = new Intent();
        RemoteInput.addResultsToIntent(inputs, filled, results);
        a.actionIntent.send(context, 0, filled);
    }

    /** Same fields as the PC's {@code PhoneNotification}, plus the action buttons. */
    private static String list(Listener listener) throws Exception {
        JSONArray out = new JSONArray();
        StatusBarNotification[] active = listener.getActiveNotifications();
        for (StatusBarNotification sbn : active == null ? new StatusBarNotification[0] : active) {
            Notification n = sbn.getNotification();
            Bundle extras = n.extras == null ? Bundle.EMPTY : n.extras;
            CharSequence text = extras.getCharSequence(Notification.EXTRA_TEXT);
            if (text == null) {
                text = extras.getCharSequence(Notification.EXTRA_BIG_TEXT);
            }
            JSONObject o = new JSONObject();
            o.put("key", sbn.getKey());
            o.put("package", sbn.getPackageName());
            o.put("title", str(extras.getCharSequence(Notification.EXTRA_TITLE), MAX_TEXT_CHARS));
            o.put("text", str(text, MAX_TEXT_CHARS));
            if (n.when > 0) {
                o.put("whenMs", n.when);
            }
            o.put("ongoing", sbn.isOngoing());
            o.put("groupSummary", (n.flags & Notification.FLAG_GROUP_SUMMARY) != 0);
            JSONArray actions = new JSONArray();
            for (Notification.Action a : n.actions == null ? new Notification.Action[0] : n.actions) {
                RemoteInput[] inputs = a.getRemoteInputs();
                actions.put(new JSONObject()
                        .put("title", str(a.title, MAX_TEXT_CHARS))
                        .put("reply", inputs != null && inputs.length > 0));
            }
            o.put("actions", actions);
            out.put(o);
        }
        return out.toString();
    }

    private static String str(CharSequence s, int max) {
        if (s == null) {
            return "";
        }
        String text = s.toString();
        return text.length() <= max ? text : text.substring(0, max);
    }
}
