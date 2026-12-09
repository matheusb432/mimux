package com.mimux.android;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.IBinder;
import java.io.File;

/**
 * The foreground service that keeps the wake relay's listener, which lives in the Rust library, up
 * with the screen off and no activity open, and holds Wi-Fi awake for it.
 */
public final class RelayService extends Service {
    private static final String CHANNEL_ID = "relay";
    private static final int NOTIFICATION_ID = 1;

    static {
        System.loadLibrary("mimux_android");
    }

    private WifiManager.WifiLock wifiLock;

    /**
     * Starts the relay once per process, reading the computer list in listDirectory, or none, and
     * keeping its certificates in internalDirectory.
     */
    private static native void startRelay(String listDirectory, String internalDirectory);

    @Override
    public void onCreate() {
        super.onCreate();
        Notification notification = notification();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(
                    NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
        } else {
            startForeground(NOTIFICATION_ID, notification);
        }
        holdWifi();
        File listDirectory = getExternalFilesDir(null);
        startRelay(
                listDirectory == null ? null : listDirectory.getAbsolutePath(),
                getFilesDir().getAbsolutePath());
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        return START_STICKY;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public void onDestroy() {
        if (wifiLock != null && wifiLock.isHeld()) {
            wifiLock.release();
        }
        super.onDestroy();
    }

    // Android 14 deprecates the high-performance lock, which keeps Wi-Fi awake on the older
    // Androids the app also runs on; gradle.properties sets the app's minimum.
    @SuppressWarnings("deprecation")
    private void holdWifi() {
        WifiManager wifi = getApplicationContext().getSystemService(WifiManager.class);
        if (wifi == null) {
            return;
        }
        wifiLock = wifi.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "mimux:relay");
        wifiLock.setReferenceCounted(false);
        wifiLock.acquire();
    }

    private Notification notification() {
        NotificationChannel channel =
                new NotificationChannel(
                        CHANNEL_ID,
                        getString(R.string.relay_channel),
                        NotificationManager.IMPORTANCE_LOW);
        channel.setDescription(getString(R.string.relay_channel_description));
        channel.setShowBadge(false);
        getSystemService(NotificationManager.class).createNotificationChannel(channel);
        PendingIntent openApp =
                PendingIntent.getActivity(
                        this,
                        0,
                        new Intent(this, MainActivity.class),
                        PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(this, CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_relay)
                .setContentTitle(getString(R.string.relay_notification_title))
                .setContentText(getString(R.string.relay_notification_text))
                .setStyle(
                        new Notification.BigTextStyle()
                                .bigText(getString(R.string.relay_notification_text)))
                .setContentIntent(openApp)
                .setOngoing(true)
                .setShowWhen(false)
                .setCategory(Notification.CATEGORY_SERVICE)
                .build();
    }
}
