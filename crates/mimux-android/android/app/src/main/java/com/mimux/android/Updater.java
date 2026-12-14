package com.mimux.android;

import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.SystemClock;
import android.provider.Settings;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.SocketTimeoutException;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.TimeUnit;

/**
 * Android's side of the app's update, which the Rust library drives: it reads a server's newest
 * build over HTTPS and hands a build's APK to Android's installer, which asks the user to confirm.
 */
final class Updater {
    /** The longest release description the library reads. */
    private static final int RELEASE_BYTES_MAX = 64 * 1024;
    /** The longest APK the app downloads. */
    private static final long APK_BYTES_MAX = 256L * 1024 * 1024;

    static {
        System.loadLibrary("mimux_android");
    }

    private Updater() {}

    /** Hands the library the application's context and the installed build's version code. */
    private static native void register(Context applicationContext, long versionCode);

    /** Tells the library how Android's installer finished, as a PackageInstaller status. */
    static native void installFinished(int status);

    /** Lets the library update the app, once per process. */
    static void start(Context context) {
        register(context.getApplicationContext(), installedVersionCode(context));
    }

    // PackageInfo.versionCode is the only version code before Android 9.
    @SuppressWarnings("deprecation")
    private static long installedVersionCode(Context context) {
        try {
            PackageInfo info =
                    context.getPackageManager().getPackageInfo(context.getPackageName(), 0);
            return Build.VERSION.SDK_INT >= Build.VERSION_CODES.P
                    ? info.getLongVersionCode()
                    : info.versionCode;
        } catch (PackageManager.NameNotFoundException e) {
            return 0;
        }
    }

    /**
     * The body of the server's answer to a GET of url, or null when it answers 404. The library
     * calls it on a thread of its own.
     */
    static String fetchText(String url, int timeoutMillis) throws IOException {
        HttpURLConnection connection = open(url, timeoutMillis);
        try {
            int status = connection.getResponseCode();
            if (status == HttpURLConnection.HTTP_NOT_FOUND) {
                return null;
            }
            if (status != HttpURLConnection.HTTP_OK) {
                throw new IOException(url + " answered " + status);
            }
            try (InputStream input = connection.getInputStream()) {
                ByteArrayOutputStream body = new ByteArrayOutputStream();
                copy(input, body, RELEASE_BYTES_MAX, timeoutMillis);
                return new String(body.toByteArray(), StandardCharsets.UTF_8);
            }
        } finally {
            connection.disconnect();
        }
    }

    /**
     * Downloads the APK at url into an install session and commits it, which has Android ask the
     * user to confirm through InstallReceiver. Returns false, having opened the setting, while the
     * user has not let the app install apps. The library calls it on a thread of its own.
     */
    static boolean install(Context context, String url, int timeoutMillis) throws IOException {
        PackageManager packageManager = context.getPackageManager();
        if (!packageManager.canRequestPackageInstalls()) {
            Intent setting =
                    new Intent(
                                    Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                                    Uri.parse("package:" + context.getPackageName()))
                            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            context.startActivity(setting);
            return false;
        }
        HttpURLConnection connection = open(url, timeoutMillis);
        try {
            int status = connection.getResponseCode();
            if (status != HttpURLConnection.HTTP_OK) {
                throw new IOException(url + " answered " + status);
            }
            long length = connection.getContentLengthLong();
            if (length > APK_BYTES_MAX) {
                throw new IOException(url + " is longer than " + APK_BYTES_MAX + " bytes");
            }
            PackageInstaller installer = packageManager.getPackageInstaller();
            PackageInstaller.SessionParams params =
                    new PackageInstaller.SessionParams(
                            PackageInstaller.SessionParams.MODE_FULL_INSTALL);
            params.setAppPackageName(context.getPackageName());
            if (length > 0) {
                params.setSize(length);
            }
            int sessionId = installer.createSession(params);
            boolean committed = false;
            try (PackageInstaller.Session session = installer.openSession(sessionId)) {
                try (InputStream input = connection.getInputStream();
                        OutputStream output = session.openWrite("mimux.apk", 0, length)) {
                    copy(input, output, APK_BYTES_MAX, TimeUnit.MINUTES.toMillis(5));
                    session.fsync(output);
                }
                session.commit(resultReceiver(context, sessionId).getIntentSender());
                committed = true;
            } finally {
                if (!committed) {
                    installer.abandonSession(sessionId);
                }
            }
            return true;
        } finally {
            connection.disconnect();
        }
    }

    private static PendingIntent resultReceiver(Context context, int sessionId) {
        // The installer adds its status to the intent, which Android 12 and later allow only to a
        // mutable one.
        int mutable =
                Build.VERSION.SDK_INT >= Build.VERSION_CODES.S ? PendingIntent.FLAG_MUTABLE : 0;
        return PendingIntent.getBroadcast(
                context,
                sessionId,
                new Intent(context, InstallReceiver.class),
                PendingIntent.FLAG_UPDATE_CURRENT | mutable);
    }

    private static HttpURLConnection open(String url, int timeoutMillis) throws IOException {
        HttpURLConnection connection = (HttpURLConnection) new URL(url).openConnection();
        connection.setConnectTimeout(timeoutMillis);
        connection.setReadTimeout(timeoutMillis);
        connection.setInstanceFollowRedirects(false);
        connection.setUseCaches(false);
        return connection;
    }

    private static void copy(
            InputStream input, OutputStream output, long bytesMax, long durationMaxMillis)
            throws IOException {
        // A peer can keep sending small chunks within the socket's per-read timeout.
        long started = SystemClock.elapsedRealtime();
        byte[] buffer = new byte[64 * 1024];
        long copied = 0;
        int read;
        while ((read = input.read(buffer)) != -1) {
            if (SystemClock.elapsedRealtime() - started >= durationMaxMillis) {
                throw new SocketTimeoutException("update transfer took too long");
            }
            copied += read;
            if (copied > bytesMax) {
                throw new IOException("the answer is longer than " + bytesMax + " bytes");
            }
            output.write(buffer, 0, read);
        }
    }
}
