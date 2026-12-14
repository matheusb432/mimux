package com.mimux.android;

import android.Manifest;
import android.app.NativeActivity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Bundle;

/**
 * NativeActivity runs the Rust library's android_main; this subclass also lets the library update
 * the app and starts the wake relay.
 */
public final class MainActivity extends NativeActivity {
    private static final int NOTIFICATION_PERMISSION_REQUEST = 1;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        // Before android_main starts, so the home screen finds the update from its first frame.
        Updater.start(this);
        super.onCreate(savedInstanceState);
        startForegroundService(new Intent(this, RelayService.class));
        // From Android 13 the relay's notification shows only once the user allows notifications.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                        != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(
                    new String[] {Manifest.permission.POST_NOTIFICATIONS},
                    NOTIFICATION_PERMISSION_REQUEST);
        }
    }
}
