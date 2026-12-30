package deskhelper;

import android.app.Application;
import android.content.Context;
import android.content.ContextWrapper;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.drawable.Drawable;
import android.os.Build;
import android.os.Looper;
import java.io.File;
import java.io.FileOutputStream;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/**
 * Writes each launcher app's icon as {@code <out dir>/<package>.png} and its launcher name as a
 * {@code <package>\t<label>} line in {@code <out dir>/labels.tsv}.
 *
 * <pre>CLASSPATH=helper.jar app_process / deskhelper.Icons OUT_DIR SIZE [PACKAGE...]</pre>
 *
 * Runs as the adb shell user, so nothing is installed on the phone. Without packages it writes every app
 * that has a launcher entry. Prints {@code icons N} when done.
 */
public final class Icons {
    public static void main(String[] args) throws Exception {
        File out = new File(args[0]);
        int size = Integer.parseInt(args[1]);
        Set<String> only = new HashSet<>(Arrays.asList(args).subList(2, args.length));
        out.mkdirs();

        PackageManager pm = systemContext().getPackageManager();
        Intent launcher = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER);
        List<ResolveInfo> entries = pm.queryIntentActivities(launcher, 0);
        Set<String> seen = new HashSet<>();
        StringBuilder labels = new StringBuilder();
        int icons = 0;
        Bitmap bitmap = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(bitmap);
        try {
            for (ResolveInfo entry : entries) {
                String pkg = entry.activityInfo.packageName;
                if ((!only.isEmpty() && !only.contains(pkg)) || !seen.add(pkg)) {
                    continue;
                }
                try {
                    // The launcher's name for the app; tabs and line breaks would break the TSV.
                    String label = String.valueOf(entry.loadLabel(pm)).replaceAll("[\\t\\r\\n]+", " ").trim();
                    labels.append(pkg).append('\t').append(label).append('\n');
                    Drawable icon = entry.loadIcon(pm);
                    if (icon != null) {
                        write(icon, bitmap, canvas, size, new File(out, pkg + ".png"));
                        icons++;
                    }
                } catch (Throwable t) {
                    System.err.println(pkg + ": " + t);
                }
            }
        } finally {
            bitmap.recycle();
        }
        try (FileOutputStream stream = new FileOutputStream(new File(out, "labels.tsv"))) {
            stream.write(labels.toString().getBytes(StandardCharsets.UTF_8));
        }
        System.out.println("icons " + icons);
        System.exit(0);
    }

    /** Draws the whole icon (no launcher mask: the PC rounds the corners). */
    private static void write(Drawable icon, Bitmap bitmap, Canvas canvas, int size, File file) throws Exception {
        bitmap.eraseColor(0);
        icon.setBounds(0, 0, size, size);
        icon.draw(canvas);
        try (FileOutputStream stream = new FileOutputStream(file)) {
            bitmap.compress(Bitmap.CompressFormat.PNG, 100, stream);
        }
    }

    /**
     * A shell process has no application around it, and resource loading (app icons) needs one. Build a
     * minimal ActivityThread with a configuration controller and app info, as scrcpy's Workarounds do
     * (Apache-2.0, Genymobile; seen through another's port, MIT).
     */
    private static Context systemContext() throws Exception {
        Looper.prepareMainLooper();
        Class<?> threadClass = Class.forName("android.app.ActivityThread");
        Object thread = newInstance(threadClass);
        set(threadClass, "sCurrentActivityThread", null, thread);
        if (Build.VERSION.SDK_INT >= 31) {
            try {
                Class<?> controllerClass = Class.forName("android.app.ConfigurationController");
                Class<?> internal = Class.forName("android.app.ActivityThreadInternal");
                Constructor<?> c = controllerClass.getDeclaredConstructor(internal);
                c.setAccessible(true);
                set(threadClass, "mConfigurationController", thread, c.newInstance(thread));
            } catch (Exception e) {
                System.err.println("configuration: " + e);
            }
        }
        try {
            Class<?> bindClass = Class.forName("android.app.ActivityThread$AppBindData");
            Object bind = newInstance(bindClass);
            ApplicationInfo info = new ApplicationInfo();
            info.packageName = "com.android.shell";
            set(bindClass, "appInfo", bind, info);
            set(threadClass, "mBoundApplication", thread, bind);
        } catch (Exception e) {
            System.err.println("app info: " + e);
        }
        Context system = (Context) threadClass.getDeclaredMethod("getSystemContext").invoke(thread);
        // AdaptiveIconDrawable reads ActivityThread.currentApplication().getResources().
        Application app = new Application();
        set(ContextWrapper.class, "mBase", app, system);
        set(threadClass, "mInitialApplication", thread, app);
        return system;
    }

    private static Object newInstance(Class<?> type) throws Exception {
        Constructor<?> c = type.getDeclaredConstructor();
        c.setAccessible(true);
        return c.newInstance();
    }

    private static void set(Class<?> type, String name, Object target, Object value) throws Exception {
        Field field = type.getDeclaredField(name);
        field.setAccessible(true);
        field.set(target, value);
    }
}
